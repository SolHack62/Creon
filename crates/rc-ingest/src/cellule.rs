//! Valeur d'une cellule telle que la référence la voit (`pandas.read_excel(..., dtype=object)`).
//!
//! - Un nombre entier est un entier (pandas convertit les flottants entiers en `int`).
//! - Une cellule vide, une cellule en erreur ou un texte parmi les valeurs manquantes de pandas (`NA`, `NULL`,
//!   `nan`...) est vide (`NaN`).
//! - [`Cellule::texte_py`] rend `str(valeur)` : `nan` pour le vide, `8108.5`, `1e+16`, `True`, `2026-03-12 00:00:00`.

use chrono::NaiveDateTime;

/// Textes lus comme valeur manquante par pandas (`na_values` par défaut).
const VALEURS_MANQUANTES: [&str; 19] = [
    "", "#N/A", "#N/A N/A", "#NA", "-1.#IND", "-1.#QNAN", "-NaN", "-nan", "1.#IND", "1.#QNAN", "<NA>", "N/A", "NA",
    "NULL", "NaN", "None", "n/a", "nan", "null",
];

/// Plus grand flottant converti en entier sans perte de représentation `i64`.
const ENTIER_MAX: f64 = 9.0e18;

/// Valeur d'une cellule.
#[derive(Debug, Clone, PartialEq)]
pub enum Cellule {
    /// Cellule vide, en erreur, ou valeur manquante (`NaN` pour la référence).
    Vide,
    /// Texte.
    Texte(String),
    /// Nombre entier.
    Entier(i64),
    /// Nombre non entier (ou entier hors de la plage `i64`), fini ou non.
    Nombre(f64),
    /// Booléen.
    Booleen(bool),
    /// Date et heure.
    DateHeure(NaiveDateTime),
}

impl Cellule {
    /// Texte lu : vide si c'est une valeur manquante pour pandas.
    pub fn texte(texte: &str) -> Self {
        if VALEURS_MANQUANTES.contains(&texte) {
            Self::Vide
        } else {
            Self::Texte(texte.to_owned())
        }
    }

    /// Nombre lu : entier s'il n'a pas de partie décimale et tient dans un `i64`.
    pub fn nombre(valeur: f64) -> Self {
        if valeur.is_finite() && valeur == valeur.trunc() && valeur.abs() < ENTIER_MAX {
            // Conversion exacte : valeur entière dans la plage
            #[allow(clippy::cast_possible_truncation)]
            return Self::Entier(valeur as i64);
        }
        Self::Nombre(valeur)
    }

    /// `true` pour une valeur manquante.
    pub fn est_vide(&self) -> bool {
        matches!(self, Self::Vide)
    }

    /// Vérité Python de la valeur (`if valeur:`) ; `NaN` est vrai.
    pub fn vraie_py(&self) -> bool {
        match self {
            Self::Vide | Self::DateHeure(_) => true,
            Self::Texte(t) => !t.is_empty(),
            Self::Entier(e) => *e != 0,
            Self::Nombre(n) => *n != 0.0,
            Self::Booleen(b) => *b,
        }
    }

    /// Rendu `str(valeur)` de la référence.
    pub fn texte_py(&self) -> String {
        match self {
            Self::Vide => "nan".to_owned(),
            Self::Texte(t) => t.clone(),
            Self::Entier(e) => e.to_string(),
            Self::Nombre(n) => repr_flottant(*n),
            Self::Booleen(true) => "True".to_owned(),
            Self::Booleen(false) => "False".to_owned(),
            Self::DateHeure(d) => d.format("%Y-%m-%d %H:%M:%S").to_string(),
        }
    }
}

/// Chiffres significatifs et exposant décimal d'un flottant fini : `valeur = d.ddd x 10^exposant`.
pub(crate) fn chiffres_et_exposant(valeur: f64) -> (bool, String, i32) {
    // `{:e}` rend la plus courte écriture qui relit le même flottant, comme `repr()` en Python
    let texte = format!("{valeur:e}");
    let (mantisse, exposant) = texte.split_once('e').unwrap_or((texte.as_str(), "0"));
    let negatif = mantisse.starts_with('-');
    let chiffres: String = mantisse.chars().filter(char::is_ascii_digit).collect();
    (negatif, chiffres, exposant.parse().unwrap_or(0))
}

/// Écriture décimale fixe d'un flottant fini, sans exposant : `0.0001`, `10000000000000000`.
pub(crate) fn ecriture_fixe(valeur: f64) -> String {
    let (negatif, chiffres, exposant) = chiffres_et_exposant(valeur);
    let signe = if negatif { "-" } else { "" };
    let corps = if exposant >= 0 {
        let entiers = usize::try_from(exposant).unwrap_or(0) + 1;
        if chiffres.len() <= entiers {
            format!("{chiffres}{}", "0".repeat(entiers - chiffres.len()))
        } else {
            format!("{}.{}", &chiffres[..entiers], &chiffres[entiers..])
        }
    } else {
        let zeros = usize::try_from(-exposant - 1).unwrap_or(0);
        format!("0.{}{chiffres}", "0".repeat(zeros))
    };
    format!("{signe}{corps}")
}

/// `repr()` Python d'un flottant : écriture fixe avec au moins une décimale si `-4 <= exposant < 16`, sinon
/// scientifique (`1e+16`, `1.5e-05`).
pub fn repr_flottant(valeur: f64) -> String {
    if valeur.is_nan() {
        return "nan".to_owned();
    }
    if valeur.is_infinite() {
        return if valeur > 0.0 { "inf".to_owned() } else { "-inf".to_owned() };
    }
    let (negatif, chiffres, exposant) = chiffres_et_exposant(valeur);
    let signe = if negatif { "-" } else { "" };
    if (-4..16).contains(&exposant) {
        let fixe = ecriture_fixe(valeur);
        return if fixe.contains('.') { fixe } else { format!("{fixe}.0") };
    }
    let mantisse = if chiffres.len() > 1 { format!("{}.{}", &chiffres[..1], &chiffres[1..]) } else { chiffres };
    let signe_exposant = if exposant < 0 { '-' } else { '+' };
    format!("{signe}{mantisse}e{signe_exposant}{:02}", exposant.unsigned_abs())
}
