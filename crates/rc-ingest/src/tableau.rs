//! Première feuille d'un classeur sous forme de tableau, comme `pandas.read_excel(header=0, dtype=object)`.
//!
//! - La première ligne de la feuille (ligne 1, même vide) donne les en-têtes ; une cellule d'en-tête vide
//!   devient `Unnamed: i`, un doublon reçoit le suffixe `.1`, `.2`...
//! - Les lignes vides en fin de feuille sont ignorées ; une ligne plus courte que l'en-tête est complétée de vide.

use std::collections::HashMap;
use std::io::Cursor;

use calamine::{open_workbook_auto_from_rs, Data, DataType, Range, Reader};

use crate::cellule::Cellule;

/// Tableau : noms de colonnes et lignes de données.
#[derive(Debug, Clone, PartialEq)]
pub struct Tableau {
    /// Noms de colonnes, uniques.
    pub colonnes: Vec<String>,
    /// Lignes de données, chacune de la longueur de `colonnes`.
    pub lignes: Vec<Vec<Cellule>>,
}

fn cellule(donnee: &Data) -> Cellule {
    match donnee {
        Data::Empty | Data::Error(_) => Cellule::Vide,
        Data::String(t) => Cellule::texte(t),
        Data::Int(e) => Cellule::Entier(*e),
        Data::Float(f) => Cellule::nombre(*f),
        Data::Bool(b) => Cellule::Booleen(*b),
        Data::DateTime(_) | Data::DateTimeIso(_) => match donnee.as_datetime() {
            Some(d) => Cellule::DateHeure(d),
            None => Cellule::texte(&donnee.to_string()),
        },
        Data::DurationIso(t) => Cellule::texte(t),
    }
}

/// Noms de colonnes uniques à partir des en-têtes bruts (règles de pandas).
pub fn noms_de_colonnes(entetes: &[Cellule]) -> Vec<String> {
    let mut vus: HashMap<String, usize> = HashMap::new();
    entetes
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let base = if c.est_vide() { format!("Unnamed: {i}") } else { c.texte_py() };
            let mut nom = base.clone();
            while let Some(n) = vus.get(&nom).copied() {
                vus.insert(nom.clone(), n + 1);
                nom = format!("{base}.{}", n + 1);
            }
            vus.insert(nom.clone(), 0);
            nom
        })
        .collect()
}

impl Tableau {
    /// Tableau à partir de lignes brutes ; la première ligne donne les en-têtes.
    pub fn depuis_lignes(mut brutes: Vec<Vec<Cellule>>) -> Self {
        while brutes.last().is_some_and(|l| l.iter().all(Cellule::est_vide)) {
            brutes.pop();
        }
        if brutes.is_empty() {
            return Self { colonnes: Vec::new(), lignes: Vec::new() };
        }
        let largeur = brutes.iter().map(Vec::len).max().unwrap_or(0);
        let mut lignes: Vec<Vec<Cellule>> = brutes
            .into_iter()
            .map(|mut l| {
                l.resize(largeur, Cellule::Vide);
                l
            })
            .collect();
        let entetes = lignes.remove(0);
        Self { colonnes: noms_de_colonnes(&entetes), lignes }
    }

    fn depuis_feuille(feuille: &Range<Data>) -> Self {
        let (Some(_), Some((fin_ligne, fin_colonne))) = (feuille.start(), feuille.end()) else {
            return Self::depuis_lignes(Vec::new());
        };
        // Positions absolues depuis A1 : une feuille qui ne commence pas en A1 garde ses lignes et colonnes vides
        let brutes = (0..=fin_ligne)
            .map(|r| (0..=fin_colonne).map(|c| feuille.get_value((r, c)).map_or(Cellule::Vide, cellule)).collect())
            .collect();
        Self::depuis_lignes(brutes)
    }

    /// Première feuille d'un classeur xls, xlsx, xlsb ou ods.
    pub fn depuis_octets(octets: &[u8]) -> Result<Self, String> {
        let mut classeur = open_workbook_auto_from_rs(Cursor::new(octets)).map_err(|e| e.to_string())?;
        let feuille = classeur.worksheet_range_at(0).ok_or_else(|| "classeur sans feuille".to_owned())?;
        Ok(Self::depuis_feuille(&feuille.map_err(|e| e.to_string())?))
    }

    /// Cellule d'une ligne ; vide hors limites.
    pub fn cellule(&self, ligne: usize, colonne: usize) -> &Cellule {
        static VIDE: Cellule = Cellule::Vide;
        self.lignes.get(ligne).and_then(|l| l.get(colonne)).unwrap_or(&VIDE)
    }
}
