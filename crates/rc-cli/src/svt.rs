//! Référentiel SVT : `recon svt importer`, et référentiel courant relu de la base pour un rapprochement.
//!
//! Le fichier est celui de l'export CSV de la référence. Il est lu en entier ou rejeté avec sa cause (`rc-ingest`) :
//! un fichier rejeté n'écrit rien, pas même une base neuve. Le référentiel lu est rangé sous une forme canonique
//! (liste JSON des fiches dans l'ordre du fichier, clés triées) dont le SHA-256 est son identité : deux fichiers
//! qui disent les mêmes fiches dans le même ordre sont le même référentiel, quels que soient leur séparateur, leur
//! codage ou leurs colonnes non lues.
//!
//! Le fichier est le référentiel entier : il remplace le précédent, il ne le complète pas. Une fiche absente du
//! fichier est retirée ; le document et le journal nomment les codes retirés (`ecarts.retires`), et le codage sous
//! lequel le fichier a été lu (`fichier.codage`). Un fichier sans fiche est rejeté.
//!
//! Le référentiel importé devient le référentiel courant de la base, celui que tout rapprochement suivant utilise.
//! Importer le référentiel déjà courant n'écrit rien. Tout autre import est ajouté avec sa ligne de journal, qui
//! porte le nom et l'empreinte du fichier et les codes ajoutés, retirés et modifiés par rapport au précédent.
//! Rien n'est effacé : un rapprochement déjà rangé reste lié au référentiel qu'il a utilisé.
//!
//! L'auteur écrit au journal et le mode de la base suivent les options de l'opérateur ([`crate::operateur`]). Un
//! import qui a lu un référentiel courant remplacé entre-temps sort avec le code [`CODE_A_RELANCER`].

use std::io::Read;
use std::path::Path;

use rc_core::svt::{Referentiel, Statut, Svt};
use rc_ingest::referentiel::{codage, lire_referentiel};
use rc_store::journal::canonique;
use rc_store::{Depot, NouveauReferentiel, ReferentielEnregistre, ReferentielRange};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[cfg(doc)]
use crate::commande::CODE_A_RELANCER;
use crate::commande::CODE_LU;
use crate::enregistrement::ouvrir;
use crate::operateur::{controler_avant_ouverture, erreur_du_store, verrouiller, ErreurCommande, Operateur};

/// Taille maximale du fichier d'un référentiel, en octets (16 Mio).
const FICHIER_MAX: u64 = 16 * 1024 * 1024;

/// Référentiel courant d'une base : son enregistrement et ses fiches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferentielCourant {
    /// Enregistrement dans la base.
    pub enregistre: ReferentielEnregistre,
    /// Fiches, dans l'ordre du fichier importé.
    pub fiches: Referentiel,
}

fn sha256_hex(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn fiche_rendue(fiche: &Svt) -> Value {
    json!({
        "code_sygma": fiche.code_sygma,
        "bic": fiche.bic,
        "nom_complet": fiche.nom_complet,
        "nom_court": fiche.nom_court,
        "ville": fiche.ville,
        "pays": fiche.pays,
        "statut": fiche.statut.code(),
    })
}

/// Forme canonique d'un référentiel : c'est elle qui est rangée, et son SHA-256 qui le nomme.
pub fn contenu_canonique(referentiel: &Referentiel) -> String {
    canonique(&Value::Array(referentiel.svts().iter().map(fiche_rendue).collect()))
}

/// Référentiel d'un contenu rangé. Un contenu qui n'a pas la forme écrite par [`contenu_canonique`] est refusé.
pub fn referentiel_du_contenu(contenu: &str) -> Result<Referentiel, String> {
    let mal_forme = || "contenu de référentiel SVT rangé mal formé".to_owned();
    let lu: Value = serde_json::from_str(contenu).map_err(|_| mal_forme())?;
    let texte = |fiche: &Value, champ: &str| fiche[champ].as_str().map(str::to_owned).ok_or_else(mal_forme);
    let facultatif = |fiche: &Value, champ: &str| match &fiche[champ] {
        Value::Null => Ok(None),
        Value::String(valeur) => Ok(Some(valeur.clone())),
        _ => Err(mal_forme()),
    };
    let fiches = lu
        .as_array()
        .ok_or_else(mal_forme)?
        .iter()
        .map(|fiche| {
            Ok(Svt {
                code_sygma: texte(fiche, "code_sygma")?,
                bic: facultatif(fiche, "bic")?,
                nom_complet: texte(fiche, "nom_complet")?,
                nom_court: facultatif(fiche, "nom_court")?,
                ville: texte(fiche, "ville")?,
                pays: facultatif(fiche, "pays")?,
                statut: Statut::depuis_code(&texte(fiche, "statut")?).ok_or_else(mal_forme)?,
            })
        })
        .collect::<Result<Vec<Svt>, String>>()?;
    Referentiel::nouveau(fiches).map_err(|cause| format!("{} : {cause}", mal_forme()))
}

/// Référentiel courant de la base, relu ; `None` si la base n'en porte aucun.
pub fn referentiel_courant(depot: &Depot) -> Result<Option<ReferentielCourant>, String> {
    let illisible = |cause: &dyn std::fmt::Display| format!("référentiel SVT de la base illisible : {cause}");
    depot
        .referentiel_courant()
        .map_err(|erreur| illisible(&erreur))?
        .map(|enregistre| {
            let fiches = referentiel_du_contenu(&enregistre.contenu).map_err(|cause| illisible(&cause))?;
            Ok(ReferentielCourant { enregistre, fiches })
        })
        .transpose()
}

/// Codes des fiches données, dans leur ordre.
fn codes<'a>(fiches: impl Iterator<Item = &'a Svt>) -> Vec<&'a str> {
    fiches.map(|fiche| fiche.code_sygma.as_str()).collect()
}

/// Codes ajoutés, retirés et modifiés de `ancien` à `nouveau`, chacun dans l'ordre de son référentiel.
fn ecarts(ancien: Option<&Referentiel>, nouveau: &Referentiel) -> Value {
    let avant = |code: &str| ancien.and_then(|ancien| ancien.trouver(code));
    let anciennes = ancien.map(Referentiel::svts).unwrap_or_default();
    let ajoutes = codes(nouveau.svts().iter().filter(|fiche| avant(&fiche.code_sygma).is_none()));
    let retires = codes(anciennes.iter().filter(|fiche| nouveau.trouver(&fiche.code_sygma).is_none()));
    let modifies = codes(
        nouveau.svts().iter().filter(|fiche| avant(&fiche.code_sygma).is_some_and(|ancienne| ancienne != *fiche)),
    );
    json!({ "ajoutes": ajoutes, "retires": retires, "modifies": modifies })
}

/// Écarts rendus dans le document : vides quand le contenu était déjà le référentiel courant. Un import concurrent
/// a pu enregistrer ce même contenu entre la lecture du courant et l'enregistrement ; les écarts calculés contre
/// l'ancien courant ne décriraient alors rien de ce que la base contient (rien n'est écrit, rien n'est journalisé).
fn ecarts_du_document(etat: &str, calcules: Value, referentiel: &Referentiel) -> Value {
    if etat == "deja_courant" {
        ecarts(Some(referentiel), referentiel)
    } else {
        calcules
    }
}

/// Octets du fichier, refusé au-delà de [`FICHIER_MAX`].
fn octets_du_fichier(fichier: &Path) -> Result<Vec<u8>, String> {
    let illisible = |cause: &dyn std::fmt::Display| format!("référentiel '{}' illisible : {cause}", fichier.display());
    let mut octets = Vec::new();
    std::fs::File::open(fichier)
        .map_err(|erreur| illisible(&erreur))?
        .take(FICHIER_MAX.saturating_add(1))
        .read_to_end(&mut octets)
        .map_err(|erreur| illisible(&erreur))?;
    if u64::try_from(octets.len()).unwrap_or(u64::MAX) > FICHIER_MAX {
        return Err(illisible(&format!("plus de {FICHIER_MAX} octets")));
    }
    Ok(octets)
}

fn nombre_au_statut(referentiel: &Referentiel, statut: Statut) -> usize {
    referentiel.svts().iter().filter(|fiche| fiche.statut == statut).count()
}

/// Importe le fichier CSV d'un référentiel SVT dans la base, créée si elle n'existe pas. Rend le document de sortie
/// et le code 0. L'erreur est celle d'un fichier illisible ou rejeté (avec sa cause et sa ligne), d'une base
/// inutilisable, d'un verrou de l'opérateur refusé ou d'une écriture concurrente : dans tous ces cas le référentiel
/// n'est pas écrit.
pub fn importer_referentiel(base: &Path, fichier: &Path, operateur: &Operateur) -> Result<(Value, u8), ErreurCommande> {
    let octets = octets_du_fichier(fichier)?;
    let referentiel = lire_referentiel(&octets)
        .map_err(|erreur| format!("référentiel '{}' rejeté, rien n'est enregistré : {erreur}", fichier.display()))?;
    let contenu = contenu_canonique(&referentiel);
    let sha256 = sha256_hex(contenu.as_bytes());
    let nom = fichier.file_name().map(|nom| nom.to_string_lossy().into_owned()).unwrap_or_default();
    controler_avant_ouverture(operateur)?;
    let mut depot = ouvrir(base)?;
    let instance = verrouiller(&mut depot, operateur)?;
    let precedent = referentiel_courant(&depot)?;
    let ecarts = ecarts(precedent.as_ref().map(|courant| &courant.fiches), &referentiel);
    let fichier_lu = json!({ "nom": nom, "sha256": sha256_hex(&octets), "codage": codage(&octets) });
    let origine = json!({ "fichier": fichier_lu, "ecarts": ecarts });
    let nombre = u64::try_from(referentiel.svts().len()).unwrap_or(u64::MAX);
    let precedent_id = precedent.as_ref().map(|courant| courant.enregistre.id);
    let nouveau = NouveauReferentiel { sha256: &sha256, nombre, contenu: &contenu, precedent_id, origine: &origine };
    instance.declarer(&mut depot)?;
    let (etat, referentiel_id, audit_seq) = match depot.enregistrer_referentiel(&instance.acteur(), &nouveau) {
        Ok(ReferentielRange::Nouveau { referentiel_id, audit_seq }) => ("nouveau", referentiel_id, audit_seq),
        Ok(ReferentielRange::DejaCourant { referentiel_id, audit_seq }) => ("deja_courant", referentiel_id, audit_seq),
        Err(erreur) => return Err(erreur_du_store("référentiel non enregistré, rien n'est retenu", &erreur)),
    };
    let ecarts = ecarts_du_document(etat, ecarts, &referentiel);
    let document = json!({
        "referentiel": {
            "sha256": sha256,
            "nombre": nombre,
            "actifs": nombre_au_statut(&referentiel, Statut::Actif),
            "a_completer": nombre_au_statut(&referentiel, Statut::ACompleter),
            "inactifs": nombre_au_statut(&referentiel, Statut::Inactif),
        },
        "fichier": fichier_lu,
        "ecarts": ecarts,
        "enregistrement": { "etat": etat, "referentiel_id": referentiel_id, "audit_seq": audit_seq },
        "instance": instance.bloc(),
    });
    Ok((document, CODE_LU))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn deja_courant_rend_des_ecarts_vides_meme_calcules_contre_un_courant_depasse() {
        let referentiel = lire_referentiel(include_bytes!("../tests/fixtures/referentiel_svt.csv")).unwrap();
        let contre_une_base_vide = ecarts(None, &referentiel);
        assert_ne!(contre_une_base_vide["ajoutes"], json!([]));
        let vide = json!({ "ajoutes": [], "retires": [], "modifies": [] });
        assert_eq!(ecarts_du_document("deja_courant", contre_une_base_vide.clone(), &referentiel), vide);
        assert_eq!(ecarts_du_document("nouveau", contre_une_base_vide.clone(), &referentiel), contre_une_base_vide);
    }
}
