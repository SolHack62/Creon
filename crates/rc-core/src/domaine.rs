//! Types du domaine : ligne XLS, transaction du relevé PDF, anomalie.
//!
//! Portage des schémas `LigneXLS`, `TransactionPDF` (champs utilisés par le rapprochement) et `Anomalie`.
//! Les types sont des valeurs : le rapprochement rend de nouveaux objets, il ne modifie pas ses entrées.

use rust_decimal::Decimal;

use crate::severite::Niveau;

/// Codes des types d'anomalie, identiques à la référence.
pub mod types {
    /// Aucun PDF enfant pour le pays et la date de la ligne.
    pub const PDF_MANQUANT: &str = "PDF_MANQUANT";
    /// Ligne XLS sans transaction du relevé dans la tolérance.
    pub const NON_RECONCILIE: &str = "NON_RECONCILIE";
    /// Transaction du relevé sans ligne XLS, hors périmètre de l'opération traitée.
    pub const ORPHELIN_PDF_IGNORE: &str = "ORPHELIN_PDF_IGNORE";
    /// Montant illisible dans une pièce source (C5).
    pub const MONTANT_ILLISIBLE: &str = "MONTANT_ILLISIBLE";
    /// SVT absente du référentiel.
    pub const SVT_INCONNU: &str = "SVT_INCONNU";
    /// SVT inactive.
    pub const SVT_INACTIF: &str = "SVT_INACTIF";
    /// SVT incomplète dans le référentiel.
    pub const SVT_INCOMPLET: &str = "SVT_INCOMPLET";
    /// Statut de ligne XLS invalide.
    pub const ERREUR_STATUS: &str = "ERREUR_STATUS";
    /// Échec de génération d'un livrable.
    pub const ERREUR_GENERATION: &str = "ERREUR_GENERATION";
    /// Relevé PDF rejeté : pages image ou couche texte invisible, aucune lecture automatique (absent de la
    /// référence, décision D-PDF-3 du 2026-12-12).
    pub const PDF_IMAGE: &str = "PDF_IMAGE";

    /// Types bloquants que la règle S1 doit couvrir (C8).
    pub const BLOQUANTS: [&str; 9] = [
        PDF_MANQUANT,
        NON_RECONCILIE,
        SVT_INCONNU,
        SVT_INACTIF,
        SVT_INCOMPLET,
        ERREUR_STATUS,
        ERREUR_GENERATION,
        MONTANT_ILLISIBLE,
        PDF_IMAGE,
    ];
}

/// Ligne XLS au statut Traité, réduite aux champs utilisés par le rapprochement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneXls {
    /// Code du titre (ex. `CG1100001383`).
    pub code_titre: String,
    /// Date de règlement `JJ/MM/AAAA`.
    pub date_reglement: String,
    /// Montant cash attendu, exact.
    pub montant_cash: Decimal,
    /// BIC de la SVT.
    pub bic_svt: String,
    /// Code SYGMA de la SVT, compte cible du rapprochement.
    pub code_sygma_svt: String,
    /// Pays : 2 premiers caractères du code titre.
    pub pays: String,
}

/// Côté de la transaction du relevé retenu par le rapprochement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sens {
    /// Colonne débit.
    Debit,
    /// Colonne crédit.
    Credit,
}

impl Sens {
    /// Code texte de la référence : `debit` ou `credit`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        }
    }
}

/// Transaction d'un PDF enfant, après enrichissement du compte de contrepartie.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransactionPdf {
    /// Numéro de référence de transaction, consommable une seule fois.
    pub nrt: String,
    /// Compte de contrepartie (code SYGMA), vide si absent du relevé et non résolu.
    pub compte_contrepartie: String,
    /// Montant débit exact ; 0 si vide ou refusé à la lecture.
    pub montant_debit: Decimal,
    /// Montant crédit exact ; 0 si vide ou refusé à la lecture.
    pub montant_credit: Decimal,
    /// Textes bruts des montants illisibles : la transaction n'est alors jamais rapprochée (C5).
    pub montants_illisibles: Vec<String>,
    /// Textes bruts des montants au-delà du plafond de lecture : même traitement qu'un montant illisible.
    pub montants_hors_plafond: Vec<String>,
    /// Origine du compte (`pdf_direct`, `db_bic`, `db_libelle`, `non_resolu`...), absente si non renseignée.
    pub source_resolution: Option<String>,
}

impl TransactionPdf {
    /// Vrai si un montant de la transaction a été refusé à la lecture (illisible ou au-delà du plafond) :
    /// elle n'est alors jamais rapprochée et donne une anomalie `MONTANT_ILLISIBLE`.
    pub fn montant_refuse(&self) -> bool {
        !self.montants_illisibles.is_empty() || !self.montants_hors_plafond.is_empty()
    }
}

/// Anomalie enregistrée en entier, jamais effacée (C7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anomalie {
    /// Code du type (voir [`types`]).
    pub type_anomalie: String,
    /// Code du titre concerné.
    pub code_titre: Option<String>,
    /// Code SYGMA de la SVT concernée.
    pub code_svt: Option<String>,
    /// BIC de la SVT concernée.
    pub bic_svt: Option<String>,
    /// Montant côté XLS.
    pub montant_xls: Option<Decimal>,
    /// Montant côté relevé.
    pub montant_pdf: Option<Decimal>,
    /// Écart signé `montant_pdf - montant_xls`.
    pub ecart: Option<Decimal>,
    /// NRT concerné.
    pub nrt: Option<String>,
    /// Diagnostic lisible.
    pub detail: String,
    /// Date de règlement `JJ/MM/AAAA`, base de l'âge pour la sévérité.
    pub date_operation: Option<String>,
    /// Sévérité calculée par le jeu de règles (C8).
    pub severite: Option<Niveau>,
    /// Identifiant de la règle de sévérité appliquée.
    pub regle_severite: Option<String>,
}

impl Anomalie {
    /// Anomalie d'un type donné, sans autre champ que le diagnostic.
    pub fn nouvelle(type_anomalie: &str, detail: String) -> Self {
        Self {
            type_anomalie: type_anomalie.to_owned(),
            code_titre: None,
            code_svt: None,
            bic_svt: None,
            montant_xls: None,
            montant_pdf: None,
            ecart: None,
            nrt: None,
            detail,
            date_operation: None,
            severite: None,
            regle_severite: None,
        }
    }
}
