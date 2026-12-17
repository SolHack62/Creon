//! Montants (C5) : `Decimal` de bout en bout, jamais de nombre à virgule flottante binaire.
//!
//! Portage de `app/core/montants.py`. Règle de lecture, unique pour le XLS et le PDF :
//! - les blancs (dont espaces insécables et fines) et les apostrophes sont retirés ;
//! - vide, `-`, tiret demi-cadratin ou cadratin vaut 0, ou est illisible si le montant est obligatoire ;
//! - si `.` et `,` sont présents, le dernier des deux est le séparateur décimal, l'autre celui des milliers ;
//! - un seul type de séparateur : présent une fois, il est décimal ; plusieurs fois, il sépare les milliers ;
//!   présent une fois et suivi d'exactement 3 chiffres (`1.234`), il est ambigu : illisible ;
//! - les milliers sont des groupes de 3 chiffres ; tout autre texte est illisible.
//!
//! Un montant illisible donne [`MontantIllisible`] : l'appelant en fait une anomalie `MONTANT_ILLISIBLE`,
//! jamais 0. Le XAF n'a pas de sous-unité : l'affichage arrondit à l'unité selon [`ARRONDI_XAF`] (demi vers
//! le haut, en valeur absolue) ; les montants stockés et comparés restent exacts.
//!
//! Plafond de lecture (décision du 2026-12-12), unique pour tous les lecteurs : un montant lisible dont la
//! valeur absolue dépasse [`plafond_montant`] est refusé ([`MontantRefuse::HorsPlafond`]). Les écarts et les
//! sommes restent ainsi loin de la capacité de `rust_decimal` (environ 7,9e28) ; aucun montant XAF réel n'en
//! approche. Le refus donne une anomalie `MONTANT_ILLISIBLE` dont le motif vient de [`motif_illisible`] ou de
//! [`motif_hors_plafond`], que la pièce soit un classeur ou un relevé.
//!
//! Écarts connus avec la référence Python, documentés dans `rust/ECARTS_PARITE.md` : seuls les chiffres
//! ASCII sont acceptés, un montant hors de la capacité de `rust_decimal` (28 chiffres) est illisible, et le
//! plafond de lecture n'existe pas dans la référence.

use std::fmt;

use rust_decimal::{Decimal, RoundingStrategy};

/// Nom de la règle d'arrondi d'affichage, identique à la référence (`ROUND_HALF_UP`).
pub const ARRONDI_XAF: &str = "ROUND_HALF_UP";

/// Longueur maximale, en caractères, du texte brut conservé dans l'erreur.
const LONGUEUR_BRUT_MAX: usize = 60;

/// Exposant décimal du plafond de lecture : 10^18 XAF.
pub const EXPOSANT_PLAFOND: u32 = 18;

/// Plafond de lecture des montants, en valeur absolue (10^18 XAF), borne incluse.
pub fn plafond_montant() -> Decimal {
    Decimal::from(10_i64.pow(EXPOSANT_PLAFOND))
}

/// Texte brut tel qu'il est conservé dans un refus : 60 caractères au plus, comme la référence.
pub fn tronquer_brut(brut: &str) -> String {
    brut.chars().take(LONGUEUR_BRUT_MAX).collect()
}

/// Le texte ne représente pas un montant selon la règle de lecture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MontantIllisible {
    /// Texte d'origine, tronqué à 60 caractères.
    pub brut: String,
}

impl MontantIllisible {
    fn depuis(brut: &str) -> Self {
        Self { brut: tronquer_brut(brut) }
    }
}

impl fmt::Display for MontantIllisible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Montant illisible : '{}'", self.brut)
    }
}

impl std::error::Error for MontantIllisible {}

/// Caractère retiré avant lecture : blancs Unicode (comme `\s` en Python) et apostrophe.
fn est_retire(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c) || c == '\''
}

fn est_vide(texte: &str) -> bool {
    matches!(texte, "" | "-" | "\u{2013}" | "\u{2014}")
}

fn chiffres(texte: &str) -> bool {
    !texte.is_empty() && texte.bytes().all(|b| b.is_ascii_digit())
}

fn entier_avec_milliers(partie: &str, milliers: Option<char>) -> bool {
    match milliers {
        Some(sep) if partie.contains(sep) => {
            let groupes: Vec<&str> = partie.split(sep).collect();
            let tete = groupes[0].len();
            (1..=3).contains(&tete) && groupes.iter().all(|g| chiffres(g)) && groupes[1..].iter().all(|g| g.len() == 3)
        }
        _ => chiffres(partie),
    }
}

/// Séparateurs (décimal, milliers) déduits du texte, ou `Err` si le texte est ambigu.
fn separateurs(texte: &str) -> Result<(Option<char>, Option<char>), ()> {
    let point = texte.rfind('.');
    let virgule = texte.rfind(',');
    match (point, virgule) {
        (Some(p), Some(v)) => Ok(if p > v { (Some('.'), Some(',')) } else { (Some(','), Some('.')) }),
        (None, None) => Ok((None, None)),
        _ => {
            let sep = if point.is_some() { '.' } else { ',' };
            if texte.matches(sep).count() != 1 {
                return Ok((None, Some(sep)));
            }
            let fraction = texte.split(sep).nth(1).unwrap_or("");
            if fraction.chars().count() == 3 {
                return Err(()); // "1.234" : milliers ou décimales, on ne devine pas
            }
            Ok((Some(sep), None))
        }
    }
}

/// Montant exact depuis un texte. `obligatoire` rend illisible un texte vide ou un tiret seul.
pub fn parse_montant(brut: &str, obligatoire: bool) -> Result<Decimal, MontantIllisible> {
    let illisible = || MontantIllisible::depuis(brut);
    let nettoye: String = brut.chars().filter(|c| !est_retire(*c)).collect();
    if est_vide(&nettoye) {
        return if obligatoire { Err(illisible()) } else { Ok(Decimal::ZERO) };
    }
    let (negatif, texte) = match nettoye.chars().next() {
        Some('-') => (true, &nettoye[1..]),
        Some('+') => (false, &nettoye[1..]),
        _ => (false, nettoye.as_str()),
    };
    if texte.is_empty() || !texte.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b',') {
        return Err(illisible());
    }
    let (decimal_sep, milliers) = separateurs(texte).map_err(|()| illisible())?;
    let (entier, fraction) = match decimal_sep {
        Some(sep) => {
            if texte.matches(sep).count() != 1 {
                return Err(illisible());
            }
            let (e, f) = texte.split_once(sep).ok_or_else(illisible)?;
            if !chiffres(f) {
                return Err(illisible());
            }
            (e, f)
        }
        None => (texte, ""),
    };
    if !entier_avec_milliers(entier, milliers) {
        return Err(illisible());
    }
    let entier: String = match milliers {
        Some(sep) => entier.chars().filter(|c| *c != sep).collect(),
        None => entier.to_owned(),
    };
    let signe = if negatif { "-" } else { "" };
    let normalise =
        if fraction.is_empty() { format!("{signe}{entier}") } else { format!("{signe}{entier}.{fraction}") };
    // Lecture exacte : un dépassement de capacité ou une perte de précision rend le montant illisible
    Decimal::from_str_exact(&normalise).map_err(|_| illisible())
}

/// Montant refusé à la lecture : l'appelant en fait une anomalie `MONTANT_ILLISIBLE`, jamais une valeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MontantRefuse {
    /// Texte ou valeur qui ne représente pas un montant.
    Illisible(MontantIllisible),
    /// Montant lisible au-delà du plafond de lecture.
    HorsPlafond {
        /// Texte d'origine, tronqué à 60 caractères.
        brut: String,
    },
}

impl MontantRefuse {
    /// Refus d'un texte ou d'une valeur illisible, texte d'origine tronqué.
    pub fn illisible(brut: &str) -> Self {
        Self::Illisible(MontantIllisible::depuis(brut))
    }

    /// Texte d'origine, tronqué à 60 caractères.
    pub fn brut(&self) -> &str {
        match self {
            Self::Illisible(e) => &e.brut,
            Self::HorsPlafond { brut } => brut,
        }
    }

    /// Motif du refus pour le détail d'une anomalie, texte d'origine entre apostrophes.
    pub fn motif(&self) -> String {
        let cite = format!("'{}'", self.brut());
        match self {
            Self::Illisible(_) => motif_illisible(&cite),
            Self::HorsPlafond { .. } => motif_hors_plafond(&cite),
        }
    }
}

impl fmt::Display for MontantRefuse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Illisible(e) => e.fmt(f),
            Self::HorsPlafond { brut } => write!(f, "Montant hors plafond de lecture : '{brut}'"),
        }
    }
}

impl std::error::Error for MontantRefuse {}

impl From<MontantIllisible> for MontantRefuse {
    fn from(erreur: MontantIllisible) -> Self {
        Self::Illisible(erreur)
    }
}

/// Motif d'un montant illisible ; `cite` est le texte d'origine déjà entre guillemets.
pub fn motif_illisible(cite: &str) -> String {
    format!("montant illisible {cite}")
}

/// Motif d'un montant au-delà du plafond de lecture ; `cite` est le texte d'origine déjà entre guillemets.
pub fn motif_hors_plafond(cite: &str) -> String {
    format!("montant {cite} au-delà du plafond de lecture ({} XAF)", fmt_montant(plafond_montant()))
}

/// Contrôle de borne supérieure, unique pour tous les lecteurs : refuse `valeur` si sa valeur absolue dépasse
/// [`plafond_montant`]. `brut` est le texte d'origine, conservé tronqué dans le refus.
pub fn plafonner(valeur: Decimal, brut: &str) -> Result<Decimal, MontantRefuse> {
    if valeur.abs() > plafond_montant() {
        return Err(MontantRefuse::HorsPlafond { brut: tronquer_brut(brut) });
    }
    Ok(valeur)
}

/// Montant exact depuis un texte, refusé s'il est illisible ou au-delà du plafond de lecture.
pub fn parse_montant_plafonne(brut: &str, obligatoire: bool) -> Result<Decimal, MontantRefuse> {
    plafonner(parse_montant(brut, obligatoire)?, brut)
}

/// Texte décimal exact sans exposant ni zéros inutiles : `1000000`, `-7`, `0.2`, `0`.
pub fn fmt_montant(valeur: Decimal) -> String {
    if valeur.is_zero() {
        return "0".to_owned();
    }
    valeur.normalize().to_string()
}

/// Arrondi à l'unité XAF selon [`ARRONDI_XAF`] (demi vers le haut, en valeur absolue).
pub fn arrondi_xaf(valeur: Decimal) -> Decimal {
    valeur.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
}

/// Affichage XAF : unité arrondie, milliers séparés par une espace ; `zero` si l'arrondi est nul.
pub fn fmt_affichage_xaf(valeur: Decimal, zero: &str) -> String {
    let arrondi = arrondi_xaf(valeur);
    if arrondi.is_zero() {
        return zero.to_owned();
    }
    let texte = arrondi.normalize().to_string();
    let (signe, chiffres) = texte.strip_prefix('-').map_or(("", texte.as_str()), |c| ("-", c));
    let mut groupes: Vec<&str> = Vec::new();
    let mut fin = chiffres.len();
    while fin > 3 {
        groupes.push(&chiffres[fin - 3..fin]);
        fin -= 3;
    }
    groupes.push(&chiffres[..fin]);
    groupes.reverse();
    format!("{signe}{}", groupes.join(" "))
}
