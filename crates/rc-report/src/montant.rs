//! Montant écrit dans une cellule numérique : exact ou refusé, jamais arrondi.
//!
//! Une cellule numérique d'Excel est un double IEEE 754 : il rend exactement toute décimale d'au plus quinze
//! chiffres significatifs, pas au-delà. Le montant est donc accepté si sa mantisse décimale normalisée
//! (zéros de fin de la partie fractionnaire retirés) compte au plus [`CHIFFRES_MAX`] chiffres ; les zéros
//! de fin de la partie entière comptent, ce qui place le seuil sous 10^15 pour un entier, en deçà des
//! 9 x 10^15 où le double cesse de distinguer deux entiers voisins.

use std::str::FromStr;

use rc_core::Decimal;

/// Nombre de chiffres significatifs qu'une cellule numérique rend exactement.
pub const CHIFFRES_MAX: usize = 15;

/// Motif du refus d'un montant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusMontant {
    /// Le texte n'est pas une décimale simple : signe moins facultatif, chiffres, point et chiffres.
    Illisible,
    /// Plus de [`CHIFFRES_MAX`] chiffres significatifs : la cellule l'arrondirait.
    HorsPrecision,
}

/// Le double qui rend exactement la décimale `texte`, ou le motif du refus.
///
/// Le double rendu s'écrit, en sa forme la plus courte, avec les chiffres de la décimale normalisée.
pub fn nombre_exact(texte: &str) -> Result<f64, RefusMontant> {
    if !decimale_simple(texte) {
        return Err(RefusMontant::Illisible);
    }
    // Syntaxe valide mais trop de chiffres pour une décimale de 96 bits : a fortiori hors précision
    let decimale = Decimal::from_str_exact(texte).map_err(|_| RefusMontant::HorsPrecision)?.normalize();
    if decimale.mantissa().unsigned_abs().to_string().len() > CHIFFRES_MAX {
        return Err(RefusMontant::HorsPrecision);
    }
    // Un zéro écrit avec un signe moins reste le zéro : deux écritures du même nombre, mêmes octets
    if decimale.is_zero() {
        return Ok(0.0);
    }
    // Lecture d'au plus quinze chiffres : le double le plus proche les rend tous (DBL_DIG = 15)
    f64::from_str(&decimale.to_string()).map_err(|_| RefusMontant::Illisible)
}

/// `-?[0-9]+(\.[0-9]+)?`
fn decimale_simple(texte: &str) -> bool {
    let corps = texte.strip_prefix('-').unwrap_or(texte);
    let (entiere, fraction) = match corps.split_once('.') {
        Some((entiere, fraction)) => (entiere, Some(fraction)),
        None => (corps, None),
    };
    let chiffres = |partie: &str| !partie.is_empty() && partie.bytes().all(|octet| octet.is_ascii_digit());
    chiffres(entiere) && fraction.is_none_or(chiffres)
}
