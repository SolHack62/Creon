//! Lecture stricte du document rangé : un champ attendu absent ou d'un autre type est un refus nommé.

use serde_json::{Map, Value};

use crate::ErreurReport;

/// Objet JSON dont on lit les champs, avec le chemin qui le nomme dans les refus.
pub(crate) struct Objet<'a> {
    champs: &'a Map<String, Value>,
    chemin: String,
}

impl<'a> Objet<'a> {
    /// `valeur` lue comme objet, nommée `chemin`.
    pub(crate) fn de(valeur: &'a Value, chemin: impl Into<String>) -> Result<Self, ErreurReport> {
        let chemin = chemin.into();
        match valeur {
            Value::Object(champs) => Ok(Self { champs, chemin }),
            _ => Err(refus(&chemin, "un objet")),
        }
    }

    fn champ(&self, nom: &str) -> Result<&'a Value, ErreurReport> {
        self.champs.get(nom).ok_or_else(|| ErreurReport::Document(format!("{}.{nom} absent", self.chemin)))
    }

    fn nom(&self, nom: &str) -> String {
        format!("{}.{nom}", self.chemin)
    }

    /// Sous-objet `nom`.
    pub(crate) fn objet(&self, nom: &str) -> Result<Objet<'a>, ErreurReport> {
        Objet::de(self.champ(nom)?, self.nom(nom))
    }

    /// Tableau `nom`.
    pub(crate) fn tableau(&self, nom: &str) -> Result<&'a [Value], ErreurReport> {
        match self.champ(nom)? {
            Value::Array(elements) => Ok(elements),
            _ => Err(refus(&self.nom(nom), "un tableau")),
        }
    }

    /// Texte `nom`, obligatoire.
    pub(crate) fn texte(&self, nom: &str) -> Result<&'a str, ErreurReport> {
        match self.champ(nom)? {
            Value::String(texte) => Ok(texte),
            _ => Err(refus(&self.nom(nom), "un texte")),
        }
    }

    /// Texte `nom` ou `null` ; le champ doit être présent.
    pub(crate) fn texte_ou_nul(&self, nom: &str) -> Result<Option<&'a str>, ErreurReport> {
        match self.champ(nom)? {
            Value::String(texte) => Ok(Some(texte)),
            Value::Null => Ok(None),
            _ => Err(refus(&self.nom(nom), "un texte ou null")),
        }
    }

    /// Booléen `nom`.
    pub(crate) fn booleen(&self, nom: &str) -> Result<bool, ErreurReport> {
        self.champ(nom)?.as_bool().ok_or_else(|| refus(&self.nom(nom), "un booléen"))
    }

    /// Entier `nom`.
    pub(crate) fn entier(&self, nom: &str) -> Result<i64, ErreurReport> {
        self.champ(nom)?.as_i64().ok_or_else(|| refus(&self.nom(nom), "un entier"))
    }
}

fn refus(chemin: &str, attendu: &str) -> ErreurReport {
    ErreurReport::Document(format!("{chemin} n'est pas {attendu}"))
}
