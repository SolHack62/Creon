//! Document du rapprochement à restituer, tenu en mémoire sans son arbre entier : ses lignes et ses anomalies, les
//! seuls tableaux qui grandissent avec le volume, restent chacune dans son texte JSON et sont analysées une à une
//! quand elles sont restituées ; le reste du document est analysé en entier.

use std::collections::BTreeMap;

use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::lecture::Objet;
use crate::ErreurReport;

/// Tableaux du document gardés élément par élément dans leur texte.
const EN_TEXTE: [&str; 2] = ["lignes", "anomalies"];

/// Document d'un rapprochement, tel que rangé.
#[derive(Debug, Clone)]
pub struct DocumentRange {
    /// Champs du document, hors des tableaux gardés en texte.
    champs: Value,
    /// Tableaux gardés en texte, élément par élément.
    tableaux: BTreeMap<&'static str, Vec<Box<RawValue>>>,
}

impl PartialEq for DocumentRange {
    fn eq(&self, autre: &Self) -> bool {
        let textes = |tableau: &[Box<RawValue>]| tableau.iter().map(|brut| brut.get().to_owned()).collect::<Vec<_>>();
        self.champs == autre.champs
            && self.tableaux.len() == autre.tableaux.len()
            && self
                .tableaux
                .iter()
                .zip(&autre.tableaux)
                .all(|((nom, a), (autre_nom, b))| nom == autre_nom && a.len() == b.len() && textes(a) == textes(b))
    }
}

impl DocumentRange {
    /// Document écrit en JSON : un objet. Seul son premier niveau est analysé en entier.
    pub fn depuis_texte(texte: &str) -> Result<Self, ErreurReport> {
        let bruts: BTreeMap<String, &RawValue> = serde_json::from_str(texte)
            .map_err(|erreur| ErreurReport::Document(format!("document n'est pas un objet JSON lisible : {erreur}")))?;
        let mut champs = Map::new();
        let mut tableaux = BTreeMap::new();
        for (nom, brut) in bruts {
            let en_texte = EN_TEXTE.into_iter().find(|tableau| *tableau == nom).and_then(|tableau| {
                serde_json::from_str::<Vec<Box<RawValue>>>(brut.get()).ok().map(|elements| (tableau, elements))
            });
            match en_texte {
                Some((tableau, elements)) => {
                    tableaux.insert(tableau, elements);
                }
                // Un tableau attendu d'un autre type reste un champ : la lecture stricte le refuse en le nommant
                None => {
                    let valeur = serde_json::from_str(brut.get())
                        .map_err(|erreur| ErreurReport::Document(format!("document.{nom} illisible : {erreur}")))?;
                    champs.insert(nom, valeur);
                }
            }
        }
        Ok(Self { champs: Value::Object(champs), tableaux })
    }

    /// Document en arbre JSON : un objet.
    pub fn depuis_valeur(document: &Value) -> Result<Self, ErreurReport> {
        match document {
            Value::Object(_) => Self::depuis_texte(&document.to_string()),
            _ => Err(ErreurReport::Document("document n'est pas un objet".to_owned())),
        }
    }

    /// Champs du document, hors des tableaux gardés en texte, à lire strictement.
    pub(crate) fn objet(&self) -> Result<Objet<'_>, ErreurReport> {
        Objet::de(&self.champs, "document")
    }

    /// Tableau `nom` du document (`lignes`, `anomalies`) ; absent ou d'un autre type : le refus de la lecture
    /// stricte.
    pub(crate) fn elements(&self, nom: &'static str) -> Result<Elements<'_>, ErreurReport> {
        match self.tableaux.get(nom) {
            Some(bruts) => Ok(Elements { bruts, nom }),
            None => Err(self.objet()?.tableau(nom).err().unwrap_or_else(|| {
                ErreurReport::Document(format!("document.{nom} n'est pas un tableau gardé en texte"))
            })),
        }
    }
}

/// Tableau du document gardé élément par élément dans son texte.
#[derive(Clone, Copy)]
pub(crate) struct Elements<'a> {
    bruts: &'a [Box<RawValue>],
    nom: &'static str,
}

impl<'a> Elements<'a> {
    /// Nombre d'éléments.
    pub(crate) fn len(&self) -> usize {
        self.bruts.len()
    }

    /// Éléments analysés un à un, dans l'ordre, chacun avec le chemin qui le nomme dans les refus.
    pub(crate) fn analyses(self) -> impl Iterator<Item = (String, Result<Value, ErreurReport>)> + 'a {
        let nom = self.nom;
        self.bruts.iter().enumerate().map(move |(rang, brut)| {
            let chemin = format!("document.{nom}[{rang}]");
            let valeur = serde_json::from_str(brut.get())
                .map_err(|erreur| ErreurReport::Document(format!("{chemin} illisible : {erreur}")));
            (chemin, valeur)
        })
    }
}
