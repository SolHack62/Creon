//! Restitution d'un rapprochement rangé : synthèse JSON et classeur xlsx en cinq feuilles fixes.
//!
//! Le classeur suit trois règles. Une feuille porte une ligne d'en-têtes puis une ligne par fait, sans
//! cellule fusionnée ni sous-total intercalé. Chaque cellule a son type : montants, compteurs et tailles
//! en nombres, drapeaux en booléens, dates `JJ/MM/AAAA` en dates, le reste en texte (jamais en formule). Une date
//! non vide qu'aucune cellule date ne rendrait (autre forme, date impossible, blancs autour, antérieure au
//! 01/03/1900) est écrite telle quelle en texte, et la synthèse compte ces dates (`nb_dates_en_texte`).
//! Les octets ne dépendent que de la restitution : aucune horloge n'y entre, la date de création du
//! document est celle du rapprochement.
//!
//! Ce qu'une cellule ne peut rendre fidèlement est refusé en nommant la feuille, la ligne et la colonne,
//! et aucun classeur n'est produit : montant de plus de quinze chiffres significatifs (voir [`montant`]),
//! texte de plus de 32 767 caractères. Exception : une somme de la synthèse (total de l'export, montant
//! rapproché, somme des écarts) au-delà de quinze chiffres est écrite en texte, chiffres exacts. Un document dont un champ attendu manque ou n'a pas son type est
//! refusé de même.

use std::fmt;

mod cellule;
mod document;
mod ecriture;
mod lecture;
mod mesure;
pub mod montant;
mod resume;
mod vues;

pub use document::DocumentRange;
pub use ecriture::classeur;
pub use mesure::{Mesure, TEMPS_MANUEL_REFERENCE_MS_PAR_LIGNE};
pub use resume::{synthese, synthese_mesuree};

/// Noms des feuilles, dans leur ordre.
pub const FEUILLES: [&str; 5] =
    ["Synthese", "Rapprochements", "Ecarts_Anomalies", "Journal_Piste_Audit", "Detail_Pieces"];

/// Ligne du journal d'audit, telle que la base la garde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneJournal {
    /// Rang dans la chaîne.
    pub seq: i64,
    /// Horodatage UTC de l'écriture.
    pub ts_utc: String,
    /// Auteur de l'acte.
    pub actor: String,
    /// Rôle de l'auteur.
    pub role: String,
    /// Acte journalisé.
    pub action: String,
    /// Nature de l'objet de l'acte.
    pub object_type: String,
    /// Identifiant de l'objet.
    pub object_id: String,
    /// Charge de l'acte, en JSON.
    pub payload_json: String,
    /// Empreinte de la ligne précédente.
    pub prev_hash: String,
    /// Empreinte de la ligne.
    pub hash: String,
}

/// Pièce lue dont le rapprochement s'est servi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceUtilisee {
    /// Rôle dans le rapprochement : `export` ou `releve`.
    pub role: String,
    /// Identifiant de la lecture.
    pub lecture_id: i64,
    /// Empreinte SHA-256 du contenu.
    pub sha256: String,
    /// Nom initial du fichier.
    pub nom: String,
    /// Taille en octets.
    pub taille: u64,
    /// Format reconnu.
    pub format: String,
    /// Issue de la lecture.
    pub etat: String,
    /// Horodatage UTC de la lecture.
    pub lue_utc: String,
    /// Ligne de journal de la lecture.
    pub audit_seq: i64,
}

/// Tout ce que la restitution d'un rapprochement montre.
#[derive(Debug, Clone, PartialEq)]
pub struct Restitution {
    /// Identifiant du rapprochement.
    pub rapprochement_id: i64,
    /// Horodatage UTC du rapprochement (`AAAA-MM-JJTHH:MM:SS…Z`).
    pub fait_utc: String,
    /// Ligne de journal du rapprochement.
    pub audit_seq: i64,
    /// Mode déclaré de la base, `None` s'il ne l'est pas.
    pub mode: Option<String>,
    /// Document du rapprochement, tel que rangé, ses lignes et ses anomalies gardées chacune dans son texte.
    pub document: DocumentRange,
    /// Pièces utilisées : l'export puis les relevés.
    pub pieces: Vec<PieceUtilisee>,
    /// Journal jusqu'à la ligne du rapprochement comprise.
    pub journal: Vec<LigneJournal>,
}

/// Refus de restituer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurReport {
    /// Le document ou la restitution n'a pas la forme attendue.
    Document(String),
    /// Montant ou nombre qu'une cellule numérique arrondirait.
    MontantHorsPrecision {
        /// Feuille.
        feuille: &'static str,
        /// Ligne Excel (1 : en-têtes).
        ligne: u32,
        /// En-tête de la colonne.
        colonne: &'static str,
        /// Valeur refusée.
        valeur: String,
    },
    /// Texte plus long que ce qu'une cellule garde (longueur en unités UTF-16, comme Excel la compte).
    TexteTropLong {
        /// Feuille.
        feuille: &'static str,
        /// Ligne Excel (1 : en-têtes).
        ligne: u32,
        /// En-tête de la colonne.
        colonne: &'static str,
        /// Longueur en caractères.
        longueur: usize,
    },
    /// Échec de l'écriture du classeur.
    Classeur(String),
}

impl fmt::Display for ErreurReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(motif) => write!(f, "restitution impossible : {motif} ; ni synthèse ni classeur produits"),
            Self::MontantHorsPrecision { feuille, ligne, colonne, valeur } => write!(
                f,
                "feuille {feuille}, ligne {ligne}, colonne {colonne} : {valeur} compte plus de {} chiffres \
                 significatifs, une cellule numérique l'arrondirait ; aucun classeur produit",
                montant::CHIFFRES_MAX
            ),
            Self::TexteTropLong { feuille, ligne, colonne, longueur } => write!(
                f,
                "feuille {feuille}, ligne {ligne}, colonne {colonne} : texte de {longueur} unités UTF-16, au-delà \
                 des {} qu'une cellule garde ; aucun classeur produit",
                cellule::TEXTE_MAX
            ),
            Self::Classeur(motif) => write!(f, "écriture du classeur : {motif} ; aucun classeur produit"),
        }
    }
}

impl std::error::Error for ErreurReport {}
