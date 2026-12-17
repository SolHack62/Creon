//! Écriture du classeur en mémoire : tout est contrôlé avant qu'un octet ne sorte.

use rust_xlsxwriter::{DocProperties, ExcelDateTime, Workbook, Worksheet};

use crate::cellule::{ecrire, Formats, Place};
use crate::vues::{vues, Vue};
use crate::{synthese, ErreurReport, Restitution, FEUILLES};

/// Largeur des colonnes, en caractères : fixe, pour que les octets ne dépendent que des valeurs.
const LARGEUR: f64 = 18.0;

/// Octets du classeur xlsx de la restitution, identiques à chaque génération.
pub fn classeur(restitution: &Restitution) -> Result<Vec<u8>, ErreurReport> {
    let resume = synthese(restitution)?;
    let formats = Formats::nouveaux();
    let mut classeur = Workbook::new();
    classeur.set_properties(&DocProperties::new().set_creation_datetime(&creation(&restitution.fait_utc)?));
    // La synthèse, première feuille, est remplie en dernier : un montant hors précision est refusé sur sa ligne
    // d'origine avant de l'être sur le total qui l'additionne
    let [synthese, autres @ ..] = vues(restitution, &resume)?;
    let mut feuilles = Vec::with_capacity(FEUILLES.len());
    for vue in autres {
        feuilles.push(feuille_remplie(vue, &formats)?);
    }
    feuilles.insert(0, feuille_remplie(synthese, &formats)?);
    for feuille in feuilles {
        classeur.push_worksheet(feuille);
    }
    classeur.save_to_buffer().map_err(xlsx)
}

fn feuille_remplie(vue: Vue<'_>, formats: &Formats) -> Result<Worksheet, ErreurReport> {
    let mut feuille = Worksheet::new();
    remplir(&mut feuille, vue, formats)?;
    Ok(feuille)
}

fn remplir(feuille: &mut Worksheet, vue: Vue<'_>, formats: &Formats) -> Result<(), ErreurReport> {
    feuille.set_name(vue.nom).map_err(xlsx)?;
    for (colonne, entete) in (1_u16..).zip(vue.entetes) {
        feuille.write_string_with_format(0, colonne - 1, *entete, &formats.entete).map_err(xlsx)?;
        feuille.set_column_width(colonne - 1, LARGEUR).map_err(xlsx)?;
    }
    for (ligne, cellules) in (2_u32..).zip(vue.lignes) {
        for ((colonne, entete), cellule) in (1_u16..).zip(vue.entetes).zip(&cellules?) {
            ecrire(feuille, Place { feuille: vue.nom, ligne, colonne, entete }, cellule, formats)?;
        }
    }
    let derniere_colonne =
        u16::try_from(vue.entetes.len()).map_err(|_| ErreurReport::Classeur("trop de colonnes".to_owned()))?;
    let derniere_ligne = u32::try_from(vue.nombre).map_err(|_| ErreurReport::Classeur("trop de lignes".to_owned()))?;
    feuille.set_freeze_panes(1, 0).map_err(xlsx)?;
    feuille.autofilter(0, 0, derniere_ligne, derniere_colonne - 1).map_err(xlsx)?;
    Ok(())
}

/// Date de création du document : l'horodatage du rapprochement, à la seconde.
fn creation(fait_utc: &str) -> Result<ExcelDateTime, ErreurReport> {
    let refus = || ErreurReport::Document(format!("horodatage du rapprochement illisible : {fait_utc}"));
    let partie = |debut: usize, fin: usize| {
        fait_utc
            .get(debut..fin)
            .filter(|texte| texte.bytes().all(|octet| octet.is_ascii_digit()))
            .and_then(|texte| texte.parse::<u16>().ok())
            .ok_or_else(refus)
    };
    let separateurs = fait_utc.get(4..5) == Some("-")
        && fait_utc.get(7..8) == Some("-")
        && fait_utc.get(10..11) == Some("T")
        && fait_utc.get(13..14) == Some(":")
        && fait_utc.get(16..17) == Some(":");
    if !separateurs {
        return Err(refus());
    }
    let octet =
        |debut: usize, fin: usize| partie(debut, fin).and_then(|valeur| u8::try_from(valeur).map_err(|_| refus()));
    let (annee, mois, jour) = (partie(0, 4)?, octet(5, 7)?, octet(8, 10)?);
    let (heure, minute, seconde) = (partie(11, 13)?, octet(14, 16)?, octet(17, 19)?);
    ExcelDateTime::from_ymd(annee, mois, jour)
        .and_then(|date| date.and_hms(heure, minute, seconde))
        .map_err(|_| refus())
}

fn xlsx(erreur: rust_xlsxwriter::XlsxError) -> ErreurReport {
    ErreurReport::Classeur(erreur.to_string())
}
