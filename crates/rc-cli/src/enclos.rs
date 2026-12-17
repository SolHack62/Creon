//! Rapprochement et restitution sous délai et plafond mémoire, comme les lecteurs.
//!
//! `recon rapprocher` et `recon rapport` relancent le même binaire en sous-processus (`recon enclos <commande>`,
//! mêmes arguments), enfermé dans le plafond mémoire de `rc-enclos` et arrêté passé le délai. Le sous-processus
//! fait tout le travail, base comprise ; le processus appelant ne fait que le surveiller et recopier le document
//! rendu, sans le relire.
//!
//! Protocole du sous-processus, sur sa sortie standard : une ligne d'en-tête JSON `{"code": N}` suivie du document
//! de la commande, ou la seule ligne `{"code": N, "erreur": "..."}` si la commande a échoué. Le code et le message
//! rendus à l'opérateur sont alors ceux de la commande elle-même, comme sans enclos.
//!
//! Au dépassement d'une borne, la commande est refusée avec le code [`CODE_BORNE`] et aucun document n'est rendu.
//! Une transaction de la base n'est jamais écrite à moitié : un rapprochement arrêté avant d'être rangé ne laisse
//! rien ; arrêté après, il est rangé, et relancer la commande le rend sans le ranger de nouveau. Une restitution
//! arrêtée ne publie jamais un classeur à moitié écrit ; elle peut laisser à côté de la cible un fichier
//! `<classeur>.partiel-<processus>`, sans valeur, à retirer.

use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};

use crate::commande::{CODE_BORNE, MIO};
use crate::document::{ajouter_le_champ, Document};
use crate::operateur::ErreurCommande;
use crate::supervision::{executer_mesure, Issue, Limites, Mesures};

/// Premier argument du sous-processus enfermé, non destiné à l'utilisateur.
pub const ARGUMENT_ENCLOS: &str = "enclos";
/// Taille maximale du document rendu par le sous-processus, en octets (1 Gio).
pub const DOCUMENT_ENCLOS_MAX: usize = 1 << 30;

/// Délai et plafond mémoire d'une commande enfermée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bornes {
    /// Durée maximale, du lancement du sous-processus à sa fin.
    pub delai: Duration,
    /// Mémoire engagée maximale du sous-processus, en octets.
    pub memoire_max: u64,
}

/// Travail enfermé : nom donné dans les messages, et ce qui reste d'une exécution arrêtée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Travail {
    /// Nom du travail dans les messages.
    pub nom: &'static str,
    /// Ce qui reste d'une exécution arrêtée, dit à l'opérateur.
    pub apres_arret: &'static str,
}

/// Rapprochement d'un export avec les relevés, rangé en base.
pub const RAPPROCHEMENT: Travail = Travail {
    nom: "rapprochement",
    apres_arret: "aucun document n'est rendu ; un rapprochement rangé avant l'arrêt est rendu sans être rangé de \
                  nouveau quand la commande est relancée",
};
/// Restitution d'un rapprochement rangé, avec son classeur.
pub const RESTITUTION: Travail = Travail {
    nom: "restitution",
    apres_arret: "aucun document n'est rendu ; le classeur n'est jamais publié à moitié écrit, un fichier \
                  <classeur>.partiel-<processus> resté à côté de la cible est sans valeur",
};

/// Ce que la commande écrit sur la sortie standard.
#[derive(Debug, Clone, PartialEq)]
pub enum Sortie {
    /// Document de la commande.
    Document(Document),
    /// Ligne d'en-tête du protocole du sous-processus, suivie du document s'il y en a un.
    Enveloppe {
        /// En-tête : code de la commande, et son message si elle a échoué.
        entete: Value,
        /// Document de la commande, si elle a réussi.
        document: Option<Document>,
    },
}

impl Sortie {
    /// Écrit la sortie, suivie d'un saut de ligne.
    pub fn ecrire(&self, flux: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Document(document) => document.ecrire(flux)?,
            Self::Enveloppe { entete, document } => {
                write!(flux, "{entete}")?;
                if let Some(document) = document {
                    writeln!(flux)?;
                    document.ecrire(flux)?;
                }
            }
        }
        writeln!(flux)
    }
}

/// Issue de la commande dans le sous-processus, mise en enveloppe : toujours rendue, avec le code de sortie 0.
pub fn enveloppe(issue: Result<(Document, u8), ErreurCommande>) -> Sortie {
    match issue {
        Ok((document, code)) => Sortie::Enveloppe { entete: json!({ "code": code }), document: Some(document) },
        Err(erreur) => {
            Sortie::Enveloppe { entete: json!({ "code": erreur.code, "erreur": erreur.message }), document: None }
        }
    }
}

/// Lance `binaire enclos <arguments>` dans les `bornes` ; rend le document recopié, avec son bloc `supervision`, et
/// le code de la commande.
pub fn executer_dans_l_enclos(
    binaire: &Path,
    arguments: &[String],
    bornes: Bornes,
    travail: Travail,
) -> Result<(Sortie, u8), ErreurCommande> {
    let Travail { nom, apres_arret } = travail;
    let limites =
        Limites { delai: bornes.delai, sortie_max: DOCUMENT_ENCLOS_MAX, memoire_max: Some(bornes.memoire_max) };
    let mut commande = Command::new(binaire);
    commande.arg(ARGUMENT_ENCLOS).args(arguments);
    let (issue, mesures) = executer_mesure(&mut commande, limites)
        .map_err(|erreur| format!("sous-processus de {nom} impossible à lancer, à plafonner ou à suivre : {erreur}"))?;
    let refus =
        |cause: String| ErreurCommande { code: CODE_BORNE, message: format!("{nom} : {cause} ; {apres_arret}") };
    match issue {
        Issue::Termine { code: Some(0), sortie } => deballer(sortie, &limites, &mesures, nom),
        Issue::Termine { code, .. } => {
            let code = code.map_or_else(|| "inconnu".to_owned(), |c| c.to_string());
            Err(format!("{nom} : le sous-processus s'est arrêté sans résultat (code {code}) ; {apres_arret}").into())
        }
        Issue::DelaiDepasse => Err(refus(format!(
            "sous-processus arrêté après {} ms, délai dépassé (--delai-ms)",
            bornes.delai.as_millis()
        ))),
        Issue::MemoireDepassee => Err(refus(format!(
            "sous-processus arrêté, plafond mémoire de {} Mio dépassé (--memoire-mio)",
            bornes.memoire_max / MIO
        ))),
        Issue::SortieTropLongue => {
            Err(refus(format!("sous-processus arrêté, document de plus de {DOCUMENT_ENCLOS_MAX} octets")))
        }
    }
}

/// Bloc `supervision` du document : bornes appliquées, durée et pic de mémoire mesurés.
fn supervision(limites: &Limites, mesures: &Mesures) -> Value {
    json!({
        "delai_ms": u64::try_from(limites.delai.as_millis()).unwrap_or(u64::MAX),
        "memoire_max_octets": limites.memoire_max,
        "duree_ms": u64::try_from(mesures.duree.as_millis()).unwrap_or(u64::MAX),
        "memoire_pic_octets": mesures.memoire_pic,
    })
}

/// Document et code tirés de la sortie du sous-processus, avec le bloc `supervision` ajouté au document. Seul
/// l'en-tête est relu ; tout écart au protocole est une erreur, sans document. Le document reste dans le tampon
/// lu : il n'est jamais copié en entier.
fn deballer(
    mut sortie: Vec<u8>,
    limites: &Limites,
    mesures: &Mesures,
    nom: &str,
) -> Result<(Sortie, u8), ErreurCommande> {
    let protocole = |cause: &str| ErreurCommande::from(format!("{nom} : sortie du sous-processus illisible ({cause})"));
    let fin = sortie.iter().position(|octet| *octet == b'\n').ok_or_else(|| protocole("en-tête"))?;
    let entete: Value = serde_json::from_slice(&sortie[..fin]).map_err(|_| protocole("en-tête"))?;
    let code = entete["code"].as_u64().and_then(|code| u8::try_from(code).ok()).ok_or_else(|| protocole("code"))?;
    if let Some(message) = entete.get("erreur") {
        let message = message.as_str().ok_or_else(|| protocole("message d'erreur"))?;
        return Err(ErreurCommande { code, message: message.to_owned() });
    }
    sortie.drain(..=fin);
    while sortie.last().is_some_and(u8::is_ascii_whitespace) {
        sortie.pop();
    }
    ajouter_le_champ(&mut sortie, "supervision", &supervision(limites, mesures)).map_err(|_| protocole("document"))?;
    Ok((Sortie::Document(Document::Ecrit(sortie)), code))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;

    const LIMITES: Limites =
        Limites { delai: Duration::from_millis(1500), sortie_max: 1 << 20, memoire_max: Some(64 * MIO) };
    const MESURES: Mesures = Mesures { duree: Duration::from_millis(12), memoire_pic: Some(5 * MIO) };

    fn deballe(sortie: &str) -> Result<(Sortie, u8), ErreurCommande> {
        deballer(sortie.as_bytes().to_vec(), &LIMITES, &MESURES, "essai")
    }

    fn recopie(sortie: &str) -> (Value, u8) {
        match deballe(sortie) {
            Ok((Sortie::Document(Document::Ecrit(octets)), code)) => (serde_json::from_slice(&octets).unwrap(), code),
            autre => panic!("recopie attendue : {autre:?}"),
        }
    }

    #[test]
    fn document_recopie_avec_son_code_et_le_bloc_supervision() {
        let (document, code) = recopie("{\"code\":2}\n{\"etat\":\"fait\",\"lignes\":[1,2]}\n");
        assert_eq!(code, 2);
        let supervision =
            json!({ "delai_ms": 1500, "memoire_max_octets": 64 * MIO, "duree_ms": 12, "memoire_pic_octets": 5 * MIO });
        assert_eq!(document, json!({ "etat": "fait", "lignes": [1, 2], "supervision": supervision }));
        assert_eq!(recopie("{\"code\":0}\n{}").0, json!({ "supervision": supervision }));
    }

    #[test]
    fn erreur_de_la_commande_rendue_avec_son_code_et_son_message() {
        let erreur = deballe("{\"code\":4,\"erreur\":\"verrou refusé\"}\n").unwrap_err();
        assert_eq!(erreur, ErreurCommande { code: 4, message: "verrou refusé".to_owned() });
    }

    #[test]
    fn sortie_hors_protocole_refusee_sans_document() {
        for sortie in [
            "",
            "{\"code\":0}",
            "pas du json\n{}",
            "{\"code\":300}\n{}",
            "{\"code\":-1}\n{}",
            "{\"etat\":\"fait\"}\n{}",
            "{\"code\":1,\"erreur\":7}\n",
            "{\"code\":0}\n",
            "{\"code\":0}\n[1]",
            "{\"code\":0}\n{\"etat\":\"fait\"",
            "{\"code\":0}\n}",
        ] {
            let erreur = deballe(sortie).unwrap_err();
            assert_eq!(erreur.code, crate::commande::CODE_USAGE, "{sortie:?}");
            assert!(erreur.message.contains("sortie du sous-processus illisible"), "{sortie:?} : {erreur}");
        }
    }

    #[test]
    fn enveloppe_ecrite_en_une_ligne_d_en_tete_puis_le_document() {
        let mut flux = Vec::new();
        enveloppe(Ok((Document::Valeur(json!({ "etat": "fait" })), 2))).ecrire(&mut flux).unwrap();
        assert_eq!(String::from_utf8(flux).unwrap(), "{\"code\":2}\n{\"etat\":\"fait\"}\n");
        let mut flux = Vec::new();
        enveloppe(Ok((Document::Ecrit(b"{\"etat\":\"fait\"}".to_vec()), 2))).ecrire(&mut flux).unwrap();
        assert_eq!(String::from_utf8(flux).unwrap(), "{\"code\":2}\n{\"etat\":\"fait\"}\n");
        let mut flux = Vec::new();
        enveloppe(Err(ErreurCommande { code: 1, message: "base\nintrouvable".to_owned() })).ecrire(&mut flux).unwrap();
        assert_eq!(String::from_utf8(flux).unwrap(), "{\"code\":1,\"erreur\":\"base\\nintrouvable\"}\n");
    }
}
