//! Cellule typée et son écriture : exacte ou refusée en nommant sa place.

use rc_core::date::Date;
use rust_xlsxwriter::{Format, Worksheet};

use crate::montant::{nombre_exact, RefusMontant};
use crate::ErreurReport;

/// Unités UTF-16 qu'une cellule garde au plus (un caractère hors du plan de base en compte deux).
pub(crate) const TEXTE_MAX: usize = 32_767;

/// Numéro de série Excel du 1970-01-01.
const SERIE_EPOQUE: i64 = 25_569;

/// Premier numéro de série sûr : avant le 01/03/1900, Excel compte un 29/02/1900 qui n'a pas existé.
const SERIE_MIN: i64 = 61;

/// Valeur d'une cellule, avant écriture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cellule {
    /// Texte, écrit tel quel (jamais lu comme formule).
    Texte(String),
    /// Décimale, écrite en nombre si une cellule la rend exactement.
    Montant(String),
    /// Entier, écrit en nombre.
    Entier(i64),
    /// Drapeau.
    Booleen(bool),
    /// Date `JJ/MM/AAAA` qu'une cellule date rend exactement, écrite en date.
    Date(String),
    /// Valeur absente.
    Vide,
}

impl Cellule {
    /// Texte, ou cellule vide si absent.
    pub(crate) fn texte(valeur: Option<&str>) -> Self {
        valeur.map_or(Self::Vide, |texte| Self::Texte(texte.to_owned()))
    }

    /// Décimale, ou cellule vide si absente.
    pub(crate) fn montant(valeur: Option<&str>) -> Self {
        valeur.map_or(Self::Vide, |texte| Self::Montant(texte.to_owned()))
    }

    /// Somme de montants de la synthèse : en nombre si une cellule la rend exactement ; au-delà de quinze chiffres
    /// significatifs, en texte, chiffres exacts, plutôt que de refuser tout le classeur pour un total dont chaque
    /// terme tient dans une cellule. Un texte illisible reste refusé comme tout montant.
    pub(crate) fn total(valeur: Option<&str>) -> Self {
        match valeur {
            Some(texte) if nombre_exact(texte) == Err(RefusMontant::HorsPrecision) => Self::Texte(texte.to_owned()),
            autre => Self::montant(autre),
        }
    }

    /// Date `JJ/MM/AAAA` en cellule date ; cellule vide si absente ou vide ; tout autre texte écrit tel quel en
    /// texte, sans interprétation (voir [`date_en_texte`]).
    pub(crate) fn date(valeur: Option<&str>) -> Self {
        match valeur {
            None | Some("") => Self::Vide,
            Some(texte) if serie_excel(texte).is_some() => Self::Date(texte.to_owned()),
            Some(texte) => Self::Texte(texte.to_owned()),
        }
    }
}

/// Place d'une cellule : feuille, ligne et colonne Excel (1 : première), en-tête.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) feuille: &'static str,
    pub(crate) ligne: u32,
    pub(crate) colonne: u16,
    pub(crate) entete: &'static str,
}

/// Formats partagés du classeur.
pub(crate) struct Formats {
    pub(crate) entete: Format,
    pub(crate) date: Format,
}

impl Formats {
    pub(crate) fn nouveaux() -> Self {
        Self { entete: Format::new().set_bold(), date: Format::new().set_num_format("dd/mm/yyyy") }
    }
}

/// Écrit `cellule` à sa `place`, ou refuse ce qu'elle ne rendrait pas fidèlement.
pub(crate) fn ecrire(
    feuille: &mut Worksheet,
    place: Place,
    cellule: &Cellule,
    formats: &Formats,
) -> Result<(), ErreurReport> {
    let (ligne, colonne) = (place.ligne - 1, place.colonne - 1);
    let ecrit = match cellule {
        Cellule::Vide => return Ok(()),
        Cellule::Texte(texte) => {
            let longueur = texte.encode_utf16().count();
            if longueur > TEXTE_MAX {
                return Err(ErreurReport::TexteTropLong {
                    feuille: place.feuille,
                    ligne: place.ligne,
                    colonne: place.entete,
                    longueur,
                });
            }
            feuille.write_string(ligne, colonne, texte)
        }
        Cellule::Montant(texte) => feuille.write_number(ligne, colonne, nombre(place, texte)?),
        Cellule::Entier(entier) => feuille.write_number(ligne, colonne, nombre(place, &entier.to_string())?),
        Cellule::Booleen(drapeau) => feuille.write_boolean(ligne, colonne, *drapeau),
        Cellule::Date(texte) => feuille.write_number_with_format(ligne, colonne, serie(place, texte)?, &formats.date),
    };
    ecrit.map(|_| ()).map_err(|erreur| ErreurReport::Classeur(erreur.to_string()))
}

fn nombre(place: Place, texte: &str) -> Result<f64, ErreurReport> {
    nombre_exact(texte).map_err(|refus| match refus {
        RefusMontant::HorsPrecision => ErreurReport::MontantHorsPrecision {
            feuille: place.feuille,
            ligne: place.ligne,
            colonne: place.entete,
            valeur: texte.to_owned(),
        },
        RefusMontant::Illisible => ErreurReport::Document(format!(
            "feuille {}, ligne {}, colonne {} : « {texte} » n'est pas un montant décimal",
            place.feuille, place.ligne, place.entete
        )),
    })
}

/// Vrai si `valeur` est une date non vide qu'aucune cellule date ne rendrait : elle est écrite en texte.
pub(crate) fn date_en_texte(valeur: Option<&str>) -> bool {
    valeur.is_some_and(|texte| !texte.is_empty() && serie_excel(texte).is_none())
}

/// Numéro de série Excel de la date `JJ/MM/AAAA` écrite sans blanc autour, s'il la rend exactement : une date
/// antérieure au 01/03/1900 n'en a pas (Excel compte un 29/02/1900 qui n'a pas existé).
fn serie_excel(texte: &str) -> Option<f64> {
    let date = Date::depuis_jj_mm_aaaa(texte).filter(|_| texte.trim() == texte)?;
    let serie = date.jours_depuis_epoque() + SERIE_EPOQUE;
    if serie < SERIE_MIN {
        return None;
    }
    i32::try_from(serie).ok().map(f64::from)
}

/// Numéro de série de la date d'une cellule date, que [`Cellule::date`] n'a créée que si elle en a un.
fn serie(place: Place, texte: &str) -> Result<f64, ErreurReport> {
    serie_excel(texte).ok_or_else(|| {
        ErreurReport::Document(format!(
            "feuille {}, ligne {}, colonne {} : « {texte} » n'est pas une date JJ/MM/AAAA",
            place.feuille, place.ligne, place.entete
        ))
    })
}
