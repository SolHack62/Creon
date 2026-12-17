//! Montant d'une cellule ou d'une transaction de relevé (C5), avec le plafond de lecture.
//!
//! La règle de lecture, le plafond (10^18 XAF), le type de refus et les motifs d'anomalie sont ceux de
//! `rc_core::montant`, uniques pour tous les lecteurs. Ce module n'ajoute que la lecture des valeurs propres
//! aux pièces :
//! - cellule de classeur : un entier est exact ; un flottant est lu depuis sa plus courte écriture décimale
//!   (comme `Decimal(str(valeur))`) ; un booléen ou une date est illisible ;
//! - transaction de relevé (PDF texte, plus tard XML) : débit et crédit en texte ; un côté refusé vaut 0 et
//!   est signalé, la transaction n'est alors jamais rapprochée.

use rc_core::montant::{parse_montant, parse_montant_plafonne, plafonner};
pub use rc_core::montant::{plafond_montant, MontantRefuse, EXPOSANT_PLAFOND};
use rust_decimal::Decimal;

use crate::cellule::{ecriture_fixe, Cellule};

/// Refus d'une valeur illisible, texte brut tronqué comme la référence.
pub fn illisible(brut: &str) -> MontantRefuse {
    MontantRefuse::illisible(brut)
}

fn valeur_brute(cellule: &Cellule, obligatoire: bool) -> Result<Decimal, MontantRefuse> {
    match cellule {
        Cellule::Vide => Ok(parse_montant("", obligatoire)?),
        Cellule::Texte(t) => Ok(parse_montant(t, obligatoire)?),
        Cellule::Entier(e) => Ok(Decimal::from(*e)),
        Cellule::Nombre(n) if n.is_finite() => {
            Decimal::from_str_exact(&ecriture_fixe(*n)).map_err(|_| illisible(&cellule.texte_py()))
        }
        Cellule::Nombre(_) | Cellule::Booleen(_) | Cellule::DateHeure(_) => Err(illisible(&cellule.texte_py())),
    }
}

/// Montant exact d'une cellule, refusé s'il est illisible ou au-delà du plafond de lecture.
pub fn montant_cellule(cellule: &Cellule, obligatoire: bool) -> Result<Decimal, MontantRefuse> {
    plafonner(valeur_brute(cellule, obligatoire)?, &cellule.texte_py())
}

/// Montants d'une transaction de relevé, avec les textes refusés à la lecture.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MontantsTransaction {
    /// Montant débit exact ; 0 si vide ou refusé.
    pub debit: Decimal,
    /// Montant crédit exact ; 0 si vide ou refusé.
    pub credit: Decimal,
    /// Textes bruts illisibles, débit puis crédit.
    pub illisibles: Vec<String>,
    /// Textes bruts au-delà du plafond de lecture, débit puis crédit.
    pub hors_plafond: Vec<String>,
}

/// Lit le débit et le crédit d'une transaction de relevé (portage de `_montants` de `pdf_parser.py`, plafond
/// en plus) : vide ou tiret vaut 0 ; un côté refusé vaut 0 et son texte est conservé pour l'anomalie.
pub fn montants_transaction(debit: &str, credit: &str) -> MontantsTransaction {
    let mut lus = MontantsTransaction::default();
    let mut lire = |brut: &str| match parse_montant_plafonne(brut, false) {
        Ok(valeur) => valeur,
        Err(MontantRefuse::Illisible(e)) => {
            lus.illisibles.push(e.brut);
            Decimal::ZERO
        }
        Err(MontantRefuse::HorsPlafond { brut }) => {
            lus.hors_plafond.push(brut);
            Decimal::ZERO
        }
    };
    let (valeur_debit, valeur_credit) = (lire(debit), lire(credit));
    MontantsTransaction { debit: valeur_debit, credit: valeur_credit, ..lus }
}
