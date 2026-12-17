//! Rangement d'une lecture dans la base (`rc-store`) et vérification du journal.
//!
//! La pièce, la lecture, son anomalie et la ligne de journal sont écrites par `rc-store` en une transaction. Le
//! résultat rangé est le document de lecture sans son message (qui porte le nom du fichier) ; pour un rejet
//! `delai`, `memoire` ou `sortie`, il porte aussi la limite appliquée : le même rejet sous une autre limite est un
//! autre fait.
//!
//! L'auteur écrit au journal est celui que la commande donne (`--acteur`, voir [`crate::operateur`]), sinon
//! `system` ; il n'est pas authentifié.

use std::borrow::Cow;
use std::io::Read;
use std::path::Path;

use rc_store::{Acteur, AnomalieLue, Depot, Enregistrement, Etat, NouvelleLecture, Piece};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::operateur::mode_rendu;
use crate::ouvrier::Format;
use crate::supervision::Limites;

/// Pièce dont l'empreinte a été calculée par le processus appelant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceLue {
    /// Nom du fichier, sans dossier.
    pub nom: String,
    /// SHA-256 des octets de la pièce.
    pub sha256: String,
    /// Taille de la pièce, en octets.
    pub taille: u64,
    /// Octets de la pièce ; `None` quand ils ne sont pas gardés (pièce trop grande, ou aucune base demandée).
    pub contenu: Option<Vec<u8>>,
}

/// SHA-256 et taille d'un fichier lu par morceaux, sans le charger en entier.
pub fn empreinte_en_flux(fichier: &Path) -> std::io::Result<(String, u64)> {
    let mut lecteur = std::fs::File::open(fichier)?;
    let (mut condensat, mut taille, mut tampon) = (Sha256::new(), 0_u64, vec![0_u8; 1 << 16]);
    loop {
        let lus = lecteur.read(&mut tampon)?;
        if lus == 0 {
            break;
        }
        condensat.update(tampon.get(..lus).unwrap_or_default());
        taille = taille.saturating_add(u64::try_from(lus).unwrap_or(u64::MAX));
    }
    let hexadecimal = condensat.finalize().iter().map(|octet| format!("{octet:02x}")).collect();
    Ok((hexadecimal, taille))
}

/// Ouvre la base, créée si le fichier n'existe pas ; un fichier qui n'est pas une base du produit est refusé.
pub fn ouvrir(base: &Path) -> Result<Depot, String> {
    Depot::ouvrir(base).map_err(|erreur| format!("base '{}' inutilisable : {erreur}", base.display()))
}

/// Résultat rangé en base, dont l'empreinte dit si une lecture rejouée est la même que la précédente. Une lecture
/// sans message ni limite à porter (une lecture lue, la seule qui puisse être grosse) est rangée telle quelle,
/// empruntée ; seul un rejet, petit, est recopié pour être retouché.
pub fn resultat_a_ranger<'a>(lecture: &'a Value, limites: &Limites) -> Cow<'a, Value> {
    let limite = matches!(lecture["motif"].as_str(), Some("delai" | "memoire" | "sortie"));
    if lecture.get("message").is_none() && !limite {
        return Cow::Borrowed(lecture);
    }
    let mut resultat = lecture.clone();
    if let Some(champs) = resultat.as_object_mut() {
        champs.remove("message");
    }
    match lecture["motif"].as_str() {
        Some("delai") => {
            resultat["limite"] = json!({ "delai_ms": u64::try_from(limites.delai.as_millis()).unwrap_or(u64::MAX) });
        }
        Some("memoire") => resultat["limite"] = json!({ "memoire_max_octets": limites.memoire_max }),
        Some("sortie") => resultat["limite"] = json!({ "sortie_max_octets": limites.sortie_max }),
        _ => {}
    }
    Cow::Owned(resultat)
}

/// Anomalies portées par le document de lecture : celle d'un rejet de relevé (`anomalie`, type sous `type`) et
/// celles d'un classeur lu (`anomalies`, type sous `type_anomalie`), chacune rangée en entier, empruntée à la lecture
/// sans être recopiée.
fn anomalies_a_ranger(lecture: &Value) -> Vec<AnomalieLue<'_>> {
    let du_rejet = lecture["anomalie"]["type"]
        .as_str()
        .map(|code| AnomalieLue { type_anomalie: code.to_owned(), contenu: Cow::Borrowed(&lecture["anomalie"]) });
    let de_la_lecture = lecture["anomalies"].as_array().into_iter().flatten().map(|anomalie| AnomalieLue {
        type_anomalie: anomalie["type_anomalie"].as_str().unwrap_or_default().to_owned(),
        contenu: Cow::Borrowed(anomalie),
    });
    du_rejet.into_iter().chain(de_la_lecture).collect()
}

/// Range la lecture de `piece`, faite par `acteur`, et rend le bloc `enregistrement` du document de sortie.
pub fn enregistrer(
    depot: &mut Depot,
    acteur: &Acteur<'_>,
    format: Format,
    piece: &PieceLue,
    lecture: &Value,
    limites: &Limites,
) -> Result<Value, String> {
    let etat = if lecture["etat"] == "lu" { Etat::Lu } else { Etat::Rejete };
    let resultat = resultat_a_ranger(lecture, limites);
    let anomalies = anomalies_a_ranger(lecture);
    let nouvelle = NouvelleLecture {
        piece: Piece {
            sha256: &piece.sha256,
            taille: piece.taille,
            contenu: piece.contenu.as_deref(),
            nom: &piece.nom,
        },
        format: format.code(),
        etat,
        motif: lecture["motif"].as_str(),
        resultat: resultat.as_ref(),
        anomalies: &anomalies,
    };
    let (code, lecture_id, audit_seq) = match depot.enregistrer_lecture(acteur, &nouvelle) {
        Ok(Enregistrement::Nouveau { lecture_id, audit_seq }) => ("nouveau", lecture_id, audit_seq),
        Ok(Enregistrement::DejaEnregistre { lecture_id, audit_seq }) => ("deja_enregistre", lecture_id, audit_seq),
        Err(erreur) => return Err(format!("lecture non enregistrée, rien n'est retenu : {erreur}")),
    };
    Ok(json!({ "etat": code, "lecture_id": lecture_id, "audit_seq": audit_seq }))
}

/// Recalcule la chaîne du journal de la base et contrôle contre lui les pièces, les lectures et les anomalies, sans
/// rien écrire. Rend le document de sortie et vrai si la chaîne est juste et qu'aucun défaut n'est trouvé. Une
/// base absente ou vide est refusée : la vérifier ne doit ni la créer ni la changer.
///
/// `tete` est la dernière ligne du journal : notée hors de la base, elle seule montre qu'une base a été tronquée
/// ou réécrite de façon cohérente, ce que ce contrôle ne peut pas voir.
pub fn verifier_journal(base: &Path) -> Result<(Value, bool), String> {
    let etat = ouvrir_existante(base)?
        .verifier_integrite()
        .map_err(|erreur| format!("journal de la base '{}' illisible : {erreur}", base.display()))?;
    let document = json!({
        "valide": etat.journal.valide,
        "nombre": etat.journal.nombre,
        "premiere_ligne_fausse": etat.journal.premiere_ligne_fausse,
        "integre": etat.integre(),
        "defauts": etat.defauts,
        "defauts_tus": etat.defauts_tus,
        "tete": etat.tete.as_ref().map(|tete| json!({ "seq": tete.seq, "hash": tete.hash })),
    });
    Ok((document, etat.integre()))
}

/// Ouvre en lecture seule une base qui existe déjà : une base absente ou vide est refusée, rien n'est créé ni écrit.
pub(crate) fn ouvrir_existante(base: &Path) -> Result<Depot, String> {
    if !base.is_file() {
        return Err(format!("base '{}' introuvable", base.display()));
    }
    Depot::ouvrir_en_lecture(base).map_err(|erreur| format!("base '{}' inutilisable : {erreur}", base.display()))
}

/// Mode, nombres de lignes et tailles de la base `base` : les pièces sont rangées avec leur contenu, la base
/// grossit donc avec elles ; ce document permet de suivre cette croissance.
///
/// # Errors
///
/// Base absente, étrangère ou illisible.
pub fn etat_base(base: &Path) -> Result<Value, String> {
    let illisible = |cause: &dyn std::fmt::Display| format!("base '{}' illisible : {cause}", base.display());
    let depot = ouvrir_existante(base)?;
    let comptes = depot.compter().map_err(|erreur| illisible(&erreur))?;
    let mode = mode_rendu(&depot)?;
    let taille = std::fs::metadata(base).map_err(|erreur| illisible(&erreur))?.len();
    Ok(json!({
        "mode": mode,
        "pieces": comptes.pieces,
        "lectures": comptes.lectures,
        "anomalies": comptes.anomalies,
        "evenements": comptes.evenements,
        "rapprochements": comptes.rapprochements,
        "referentiels_svt": comptes.referentiels,
        "octets_des_pieces": comptes.octets_des_pieces,
        "taille_fichier_octets": taille,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::borrow::Cow;
    use std::time::Duration;

    use super::*;

    fn limites() -> Limites {
        Limites { delai: Duration::from_secs(60), sortie_max: 1, memoire_max: Some(1024) }
    }

    #[test]
    fn lecture_lue_rangee_sans_copie() {
        let lecture = json!({ "etat": "lu", "lignes": [{ "nrt": "R1" }], "anomalies": [] });
        let resultat = resultat_a_ranger(&lecture, &limites());
        assert!(matches!(resultat, Cow::Borrowed(_)), "une lecture lue n'a rien à retirer ni à ajouter");
        assert!(std::ptr::eq(resultat.as_ref(), &lecture));
    }

    #[test]
    fn rejet_range_sans_message_avec_sa_limite() {
        let lecture = json!({ "etat": "rejete", "motif": "delai", "message": "export.xlsx", "anomalie": null });
        let resultat = resultat_a_ranger(&lecture, &limites());
        assert_eq!(
            resultat.as_ref(),
            &json!({ "etat": "rejete", "motif": "delai", "anomalie": null, "limite": { "delai_ms": 60000 } })
        );
        assert_eq!(lecture["message"], "export.xlsx", "la lecture rendue garde son message");
    }

    #[test]
    fn rejet_sortie_range_avec_la_borne_de_sortie() {
        let lecture = json!({ "etat": "rejete", "motif": "sortie", "message": "export.xlsx", "anomalie": null });
        let resultat = resultat_a_ranger(&lecture, &limites());
        assert_eq!(resultat["limite"], json!({ "sortie_max_octets": 1 }));
        assert!(resultat.get("message").is_none());
    }

    #[test]
    fn anomalies_rangees_sans_copie() {
        let lecture = json!({ "etat": "lu", "lignes": [], "anomalies": [{ "type_anomalie": "MONTANT", "ligne": 2 }] });
        let anomalies = anomalies_a_ranger(&lecture);
        assert_eq!(anomalies.len(), 1);
        assert_eq!(anomalies[0].type_anomalie, "MONTANT");
        assert!(
            matches!(anomalies[0].contenu, Cow::Borrowed(contenu) if std::ptr::eq(contenu, &lecture["anomalies"][0]))
        );
        let rejet = json!({ "etat": "rejete", "motif": "image", "anomalie": { "type": "PDF_IMAGE", "pages": [2] } });
        let anomalies = anomalies_a_ranger(&rejet);
        assert_eq!(anomalies[0].type_anomalie, "PDF_IMAGE");
        assert!(matches!(anomalies[0].contenu, Cow::Borrowed(contenu) if std::ptr::eq(contenu, &rejet["anomalie"])));
    }
}
