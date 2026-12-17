//! Dates de règlement `JJ/MM/AAAA` et âge en jours, base de la règle de sévérité S2 (C8).
//!
//! Portage de `severity.age_jours` (`datetime.strptime(..., "%d/%m/%Y")`) : jour et mois sur 1 ou 2
//! chiffres, année sur 4 chiffres, date réelle (pas de 30 février). Une date absente ou illisible donne un
//! âge inconnu, que la sévérité traite comme dépassé : jamais minoré faute de date.

use std::fmt;

/// Date civile du calendrier grégorien proleptique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    annee: i32,
    mois: u32,
    jour: u32,
}

impl Date {
    /// Date si elle existe dans le calendrier, sinon `None`.
    pub fn nouvelle(annee: i32, mois: u32, jour: u32) -> Option<Self> {
        let valide = annee >= 1 && (1..=12).contains(&mois) && jour >= 1 && jour <= jours_dans_mois(annee, mois);
        valide.then_some(Self { annee, mois, jour })
    }

    /// Lecture `JJ/MM/AAAA`, blancs de tête et de queue ignorés.
    pub fn depuis_jj_mm_aaaa(texte: &str) -> Option<Self> {
        let mut parties = texte.trim().split('/');
        let (j, m, a) = (parties.next()?, parties.next()?, parties.next()?);
        if parties.next().is_some() || !chiffres(j, 1, 2) || !chiffres(m, 1, 2) || !chiffres(a, 4, 4) {
            return None;
        }
        Self::nouvelle(a.parse().ok()?, m.parse().ok()?, j.parse().ok()?)
    }

    /// Nombre de jours depuis le 1970-01-01 (algorithme « days from civil » de H. Hinnant).
    pub fn jours_depuis_epoque(self) -> i64 {
        let a = i64::from(self.annee) - i64::from(self.mois <= 2);
        let ere = a.div_euclid(400);
        let annee_ere = a.rem_euclid(400);
        let m = i64::from(self.mois);
        let jour_annee = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.jour) - 1;
        let jour_ere = annee_ere * 365 + annee_ere / 4 - annee_ere / 100 + jour_annee;
        ere * 146_097 + jour_ere - 719_468
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}/{:02}/{:04}", self.jour, self.mois, self.annee)
    }
}

fn chiffres(texte: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&texte.len()) && texte.bytes().all(|b| b.is_ascii_digit())
}

fn bissextile(annee: i32) -> bool {
    (annee % 4 == 0 && annee % 100 != 0) || annee % 400 == 0
}

fn jours_dans_mois(annee: i32, mois: u32) -> u32 {
    match mois {
        2 if bissextile(annee) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Jours écoulés depuis la date de règlement ; `None` si la date est absente ou illisible.
///
/// Un âge négatif (date future) est rendu tel quel, comme la référence.
pub fn age_jours(date_operation: Option<&str>, aujourd_hui: Date) -> Option<i64> {
    let texte = date_operation.filter(|t| !t.is_empty())?;
    let date = Date::depuis_jj_mm_aaaa(texte)?;
    Some(aujourd_hui.jours_depuis_epoque() - date.jours_depuis_epoque())
}
