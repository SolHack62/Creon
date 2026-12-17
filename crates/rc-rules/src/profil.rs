//! Profil d'institution : fichier TOML externe, versionné, qui décrit comment lire les pièces d'une institution
//! sans changer le code. Il porte aujourd'hui la correspondance entre les en-têtes de ses attendus CSV et les
//! colonnes canoniques ; ces noms canoniques sont contrôlés par le lecteur qui les applique (`rc-ingest`).
//!
//! ```toml
//! version = 1
//! institution = "Banque fictive"
//!
//! [attendus.colonnes]
//! code_titre = "Ref titre"
//! montant_cash = "Montant"
//! ```
//!
//! Son identité est le SHA-256 du contenu aux fins de ligne normalisées, comme un jeu de règles. Une clé inconnue
//! est refusée : une faute de frappe ne doit pas faire ignorer une correspondance en silence.

use std::io::Read;
use std::path::Path;

use toml::{Table, Value};

use crate::empreinte::{normaliser_fins_de_ligne, sha256_hex};

/// Longueur maximale du nom de l'institution, en caractères.
const INSTITUTION_MAX: usize = 128;

/// Profil refusé, avec sa cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilInvalide(pub String);

/// Profil d'institution validé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilInstitution {
    /// Nom de l'institution, sans blancs autour.
    pub institution: String,
    /// Version, entier >= 1.
    pub version: i64,
    /// SHA-256 du contenu aux fins de ligne normalisées.
    pub sha256: String,
    /// Correspondance des attendus : colonne canonique, en-tête de la pièce ; triée par colonne canonique.
    pub colonnes_attendus: Vec<(String, String)>,
}

fn refus<T>(cause: impl Into<String>) -> Result<T, ProfilInvalide> {
    Err(ProfilInvalide(cause.into()))
}

/// Refuse toute clé de `table` hors de `admises`.
fn cles_admises(table: &Table, admises: &[&str], ou: &str) -> Result<(), ProfilInvalide> {
    match table.keys().find(|cle| !admises.contains(&cle.as_str())) {
        Some(inconnue) => refus(format!("{ou} : clé inconnue « {inconnue} » (admises : {})", admises.join(", "))),
        None => Ok(()),
    }
}

fn table<'a>(valeur: &'a Value, ou: &str) -> Result<&'a Table, ProfilInvalide> {
    valeur.as_table().map_or_else(|| refus(format!("{ou} : table attendue")), Ok)
}

fn colonnes_attendus(donnees: &Table) -> Result<Vec<(String, String)>, ProfilInvalide> {
    let Some(attendus) = donnees.get("attendus") else {
        return Ok(Vec::new());
    };
    let attendus = table(attendus, "attendus")?;
    cles_admises(attendus, &["colonnes"], "attendus")?;
    let Some(colonnes) = attendus.get("colonnes") else {
        return Ok(Vec::new());
    };
    // Table TOML : clés triées, uniques
    table(colonnes, "attendus.colonnes")?
        .iter()
        .map(|(canonique, source)| match source.as_str().map(str::trim) {
            Some(source) if !source.is_empty() => Ok((canonique.clone(), source.to_owned())),
            _ => refus(format!("attendus.colonnes.{canonique} : en-tête non vide attendu")),
        })
        .collect()
}

/// Valide un profil TOML ; [`ProfilInvalide`] au moindre défaut.
pub fn lire_profil(contenu: &[u8]) -> Result<ProfilInstitution, ProfilInvalide> {
    let Ok(texte) = String::from_utf8(normaliser_fins_de_ligne(contenu)) else {
        return refus("profil illisible : encodage UTF-8 attendu");
    };
    let Ok(donnees) = toml::from_str::<Table>(&texte) else {
        return refus("profil illisible : TOML mal formé");
    };
    cles_admises(&donnees, &["version", "institution", "attendus"], "profil")?;
    let version = match donnees.get("version") {
        Some(Value::Integer(version)) if *version >= 1 => *version,
        _ => return refus("version : entier >= 1 attendu"),
    };
    let institution = match donnees.get("institution").and_then(Value::as_str).map(str::trim) {
        Some(nom) if !nom.is_empty() && nom.chars().count() <= INSTITUTION_MAX => nom.to_owned(),
        _ => return refus(format!("institution : texte non vide de {INSTITUTION_MAX} caractères au plus attendu")),
    };
    let colonnes_attendus = colonnes_attendus(&donnees)?;
    Ok(ProfilInstitution { institution, version, sha256: sha256_hex(texte.as_bytes()), colonnes_attendus })
}

/// Taille maximale d'un fichier de profil, en octets : un profil tient en quelques lignes.
pub const PROFIL_MAX: u64 = 64 * 1024;

/// Lit et valide le fichier ; un fichier absent ou illisible est refusé, de même un chemin qui n'est pas un
/// fichier ordinaire (jamais ouvert : un tube ou un périphérique pourrait bloquer) ou un fichier de plus de
/// [`PROFIL_MAX`] octets (jamais lu au-delà, même s'il grossit pendant la lecture).
pub fn charger_profil(chemin: &Path) -> Result<ProfilInstitution, ProfilInvalide> {
    let illisible =
        |erreur: std::io::Error| ProfilInvalide(format!("profil introuvable ou illisible ({:?})", erreur.kind()));
    if !std::fs::metadata(chemin).map_err(illisible)?.is_file() {
        return refus("profil refusé : ce n'est pas un fichier ordinaire");
    }
    let mut contenu = Vec::new();
    std::fs::File::open(chemin)
        .and_then(|fichier| fichier.take(PROFIL_MAX.saturating_add(1)).read_to_end(&mut contenu))
        .map_err(illisible)?;
    if u64::try_from(contenu.len()).unwrap_or(u64::MAX) > PROFIL_MAX {
        return refus(format!("profil refusé : plus de {PROFIL_MAX} octets"));
    }
    lire_profil(&contenu)
}
