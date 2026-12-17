//! Schéma de la base et garde-fous d'ajout seul.
//!
//! Version 1 : journal, pièces, lectures, anomalies. Version 2 : jeux de règles utilisés et rapprochements.
//! Version 3 : référentiels SVT enregistrés et référentiel de chaque rapprochement. Version 4 : mode démonstration
//! ou production de la base. Chaque version ne fait
//! qu'ajouter des tables. Une base à une version précédente est portée à la version courante à sa première
//! ouverture en écriture, et le journal le dit.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::json;

use crate::erreur::ErreurStore;
use crate::journal::{ajouter, Acte, Masques};
use crate::Acteur;

/// Marque des bases du produit (`PRAGMA application_id`) : « RCON » en ASCII.
const MARQUE: i64 = 0x5243_4F4E;
/// Version du schéma écrite par ce binaire (`PRAGMA user_version`).
const VERSION: i64 = 4;
/// Versions précédentes, portées à la version courante à l'ouverture en écriture.
const VERSION_1: i64 = 1;
const VERSION_2: i64 = 2;
const VERSION_3: i64 = 3;

/// Tables en ajout seul : ni modification ni suppression, par déclencheur.
const TABLES: [&str; 11] = [
    "audit_events",
    "pieces",
    "lectures",
    "anomalies",
    "jeux_regles",
    "rapprochements",
    "rapprochement_releves",
    "rapprochement_anomalies",
    "referentiels_svt",
    "rapprochement_referentiels",
    "instance",
];
/// Nombre de tables de la version 1, en tête de [`TABLES`].
const NOMBRE_DE_TABLES_V1: usize = 4;
/// Nombre de tables de la version 2, en tête de [`TABLES`].
const NOMBRE_DE_TABLES_V2: usize = 8;
/// Nombre de tables de la version 3, en tête de [`TABLES`].
const NOMBRE_DE_TABLES_V3: usize = 10;

/// Colonnes de `audit_events` : celles de la référence Python, pour qu'un journal écrit ici se vérifie par elle.
/// Une base créée par la référence n'est pas ouverte par ce binaire : elle ne porte pas la marque du produit.
const TABLES_V1: &str = "
CREATE TABLE audit_events (
    seq INTEGER PRIMARY KEY,
    ts_utc TEXT NOT NULL,
    actor TEXT NOT NULL,
    role TEXT NOT NULL,
    action TEXT NOT NULL,
    object_type TEXT NOT NULL,
    object_id TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    hash TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE pieces (
    sha256 TEXT PRIMARY KEY CHECK (length(sha256) = 64),
    taille INTEGER NOT NULL CHECK (taille >= 0),
    contenu BLOB CHECK (contenu IS NULL OR length(contenu) = taille),
    nom_initial TEXT NOT NULL,
    recue_utc TEXT NOT NULL
) STRICT;
CREATE TABLE lectures (
    id INTEGER PRIMARY KEY,
    piece_sha256 TEXT NOT NULL REFERENCES pieces (sha256),
    format TEXT NOT NULL CHECK (length(format) > 0),
    etat TEXT NOT NULL CHECK (etat IN ('lu', 'rejete')),
    motif TEXT CHECK ((etat = 'lu') = (motif IS NULL)),
    resultat_sha256 TEXT NOT NULL CHECK (length(resultat_sha256) = 64),
    resultat_json TEXT NOT NULL,
    lue_utc TEXT NOT NULL,
    audit_seq INTEGER NOT NULL UNIQUE REFERENCES audit_events (seq)
) STRICT;
CREATE INDEX lectures_par_piece ON lectures (piece_sha256, id);
CREATE TABLE anomalies (
    id INTEGER PRIMARY KEY,
    lecture_id INTEGER NOT NULL REFERENCES lectures (id),
    rang INTEGER NOT NULL,
    type_anomalie TEXT NOT NULL CHECK (length(type_anomalie) > 0),
    contenu_json TEXT NOT NULL,
    UNIQUE (lecture_id, rang)
) STRICT;
";

/// Tables ajoutées par la version 2 : jeux de règles utilisés, rapprochements, relevés et anomalies de chacun.
const TABLES_V2: &str = "
CREATE TABLE jeux_regles (
    sha256 TEXT PRIMARY KEY CHECK (length(sha256) = 64),
    version INTEGER NOT NULL UNIQUE,
    contenu TEXT NOT NULL,
    enregistre_utc TEXT NOT NULL,
    audit_seq INTEGER NOT NULL UNIQUE REFERENCES audit_events (seq)
) STRICT;
CREATE TABLE rapprochements (
    id INTEGER PRIMARY KEY,
    export_lecture_id INTEGER NOT NULL REFERENCES lectures (id),
    jeu_sha256 TEXT NOT NULL REFERENCES jeux_regles (sha256),
    date_reference TEXT NOT NULL CHECK (length(date_reference) > 0),
    resultat_sha256 TEXT NOT NULL CHECK (length(resultat_sha256) = 64),
    resultat_json TEXT NOT NULL,
    fait_utc TEXT NOT NULL,
    audit_seq INTEGER NOT NULL UNIQUE REFERENCES audit_events (seq)
) STRICT;
CREATE INDEX rapprochements_par_export ON rapprochements (export_lecture_id, id);
CREATE TABLE rapprochement_releves (
    id INTEGER PRIMARY KEY,
    rapprochement_id INTEGER NOT NULL REFERENCES rapprochements (id),
    rang INTEGER NOT NULL,
    lecture_id INTEGER NOT NULL REFERENCES lectures (id),
    UNIQUE (rapprochement_id, rang)
) STRICT;
CREATE TABLE rapprochement_anomalies (
    id INTEGER PRIMARY KEY,
    rapprochement_id INTEGER NOT NULL REFERENCES rapprochements (id),
    rang INTEGER NOT NULL,
    type_anomalie TEXT NOT NULL CHECK (length(type_anomalie) > 0),
    severite TEXT NOT NULL CHECK (length(severite) > 0),
    contenu_json TEXT NOT NULL,
    UNIQUE (rapprochement_id, rang)
) STRICT;
";

/// Tables ajoutées par la version 3 : référentiels SVT enregistrés, un par import qui change le référentiel
/// courant, et référentiel utilisé par un rapprochement (aucune ligne : rapprochement fait sans référentiel).
const TABLES_V3: &str = "
CREATE TABLE referentiels_svt (
    id INTEGER PRIMARY KEY,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    nombre INTEGER NOT NULL CHECK (nombre >= 0),
    contenu TEXT NOT NULL,
    enregistre_utc TEXT NOT NULL,
    audit_seq INTEGER NOT NULL UNIQUE REFERENCES audit_events (seq)
) STRICT;
CREATE TABLE rapprochement_referentiels (
    rapprochement_id INTEGER PRIMARY KEY REFERENCES rapprochements (id),
    referentiel_id INTEGER NOT NULL REFERENCES referentiels_svt (id)
) STRICT;
";

/// Table ajoutée par la version 4 : mode de la base, une seule ligne possible, déclarée une fois avec sa ligne de
/// journal (aucune ligne : mode non déclaré).
const TABLES_V4: &str = "
CREATE TABLE instance (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    mode TEXT NOT NULL CHECK (mode IN ('demo', 'production')),
    declare_utc TEXT NOT NULL,
    audit_seq INTEGER NOT NULL UNIQUE REFERENCES audit_events (seq)
) STRICT;
";

/// Condition sous laquelle une ligne ajoutée à `table` prendrait la place d'une ligne rangée : même clé primaire,
/// ou même valeur d'une colonne unique.
fn ligne_en_place(table: &str) -> &'static str {
    match table {
        "audit_events" => "seq = NEW.seq OR hash = NEW.hash",
        "pieces" => "sha256 = NEW.sha256",
        "lectures" | "rapprochements" | "referentiels_svt" | "instance" => "id = NEW.id OR audit_seq = NEW.audit_seq",
        "rapprochement_referentiels" => "rapprochement_id = NEW.rapprochement_id",
        "anomalies" => "id = NEW.id OR (lecture_id = NEW.lecture_id AND rang = NEW.rang)",
        "jeux_regles" => "sha256 = NEW.sha256 OR version = NEW.version OR audit_seq = NEW.audit_seq",
        _ => "id = NEW.id OR (rapprochement_id = NEW.rapprochement_id AND rang = NEW.rang)",
    }
}

/// Nom et texte des trois déclencheurs d'une table en ajout seul : ni modification, ni suppression, ni ajout qui
/// remplace une ligne en place (`INSERT OR REPLACE` efface sans passer par le déclencheur de suppression). Pour
/// `audit_events`, les deux premiers ont le texte de la référence Python.
fn declencheurs(table: &str) -> Vec<(String, String)> {
    let mut tous: Vec<(String, String)> = ["UPDATE", "DELETE"]
        .iter()
        .map(|acte| {
            let nom = format!("{table}_no_{}", acte.to_lowercase());
            let texte = format!(
                "CREATE TRIGGER {nom} BEFORE {acte} ON {table} BEGIN SELECT RAISE(ABORT, '{table} is append-only'); END"
            );
            (nom, texte)
        })
        .collect();
    let nom = format!("{table}_no_replace");
    let texte = format!(
        "CREATE TRIGGER {nom} BEFORE INSERT ON {table} WHEN EXISTS (SELECT 1 FROM {table} WHERE {}) \
         BEGIN SELECT RAISE(ABORT, '{table} is append-only'); END",
        ligne_en_place(table)
    );
    tous.push((nom, texte));
    tous
}

/// Type, nom, table et texte des tables, index et vues d'une base.
type Objets = Vec<(String, String, String, Option<String>)>;

fn objets(connexion: &Connection) -> Result<Objets, ErreurStore> {
    let mut requete = connexion.prepare(
        "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE type IN ('table', 'index', 'view') ORDER BY name",
    )?;
    let lignes = requete.query_map([], |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?, ligne.get(3)?)))?;
    Ok(lignes.collect::<Result<Vec<_>, _>>()?)
}

/// Refuse une base dont les tables et index ne sont pas exactement ceux de sa `version`, ou qui porte une vue ou
/// un déclencheur que ce binaire ne connaît pas : un objet étranger peut détourner ou perdre une écriture.
fn controler_les_objets(connexion: &Connection, version: i64) -> Result<(), ErreurStore> {
    let reference = Connection::open_in_memory()?;
    reference.execute_batch(TABLES_V1)?;
    if version >= VERSION_2 {
        reference.execute_batch(TABLES_V2)?;
    }
    if version >= VERSION_3 {
        reference.execute_batch(TABLES_V3)?;
    }
    if version >= VERSION {
        reference.execute_batch(TABLES_V4)?;
    }
    if objets(connexion)? != objets(&reference)? {
        return Err(ErreurStore::Schema(format!("ses tables ne sont pas celles de la version {version} du schéma")));
    }
    let connus: Vec<String> = TABLES.iter().flat_map(|table| declencheurs(table)).map(|(nom, _)| nom).collect();
    let mut requete = connexion.prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' ORDER BY name")?;
    let noms = requete.query_map([], |ligne| ligne.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    match noms.into_iter().find(|nom| !connus.contains(nom)) {
        Some(etranger) => Err(ErreurStore::Schema(format!("déclencheur étranger « {etranger} »"))),
        None => Ok(()),
    }
}

/// Noms des garde-fous absents, ou dont le texte n'est plus celui attendu. Ne change rien.
pub(crate) fn garde_fous_defaillants(connexion: &Connection) -> Result<Vec<String>, ErreurStore> {
    let mut defaillants = Vec::new();
    for table in TABLES {
        for (nom, texte) in declencheurs(table) {
            let en_place: Option<String> = connexion
                .query_row("SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1", [&nom], |ligne| {
                    ligne.get(0)
                })
                .optional()?;
            if en_place.as_deref() != Some(texte.as_str()) {
                defaillants.push(nom);
            }
        }
    }
    Ok(defaillants)
}

/// Pose les déclencheurs absents et remplace ceux dont le texte n'est plus celui attendu (affaiblis). Rend les
/// noms de ceux qui ont été posés.
fn poser_les_garde_fous(connexion: &Connection) -> Result<Vec<String>, ErreurStore> {
    let mut poses = Vec::new();
    for table in TABLES {
        for (nom, texte) in declencheurs(table) {
            let en_place: Option<String> = connexion
                .query_row("SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1", [&nom], |ligne| {
                    ligne.get(0)
                })
                .optional()?;
            if en_place.as_deref() == Some(texte.as_str()) {
                continue;
            }
            if en_place.is_some() {
                connexion.execute_batch(&format!("DROP TRIGGER {nom}"))?;
            }
            connexion.execute_batch(&texte)?;
            poses.push(nom);
        }
    }
    Ok(poses)
}

fn entier(connexion: &Connection, requete: &str) -> Result<i64, ErreurStore> {
    Ok(connexion.query_row(requete, [], |ligne| ligne.get(0))?)
}

/// Ce qu'est le fichier ouvert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reconnue {
    /// Fichier vide : base à créer.
    Neuve,
    /// Base du produit à la version de ce binaire.
    Courante,
    /// Base du produit à une version précédente, donnée ici, à porter à la version courante.
    AMigrer(i64),
}

/// Reconnaît la base ouverte, sans rien écrire. Une base du produit doit avoir les tables de sa version et aucun
/// objet étranger ; un fichier qui n'est pas une base du produit, ou d'une version inconnue, est refusé.
pub(crate) fn reconnaitre(connexion: &Connection) -> Result<Reconnue, ErreurStore> {
    let marque = entier(connexion, "PRAGMA application_id")?;
    let version = entier(connexion, "PRAGMA user_version")?;
    let objets = entier(connexion, "SELECT count(*) FROM sqlite_master")?;
    match (marque, version, objets) {
        (0, 0, 0) => Ok(Reconnue::Neuve),
        (MARQUE, VERSION, _) => controler_les_objets(connexion, VERSION).map(|()| Reconnue::Courante),
        (MARQUE, ancienne @ (VERSION_1 | VERSION_2 | VERSION_3), _) => {
            controler_les_objets(connexion, ancienne).map(|()| Reconnue::AMigrer(ancienne))
        }
        (MARQUE, autre, _) => {
            Err(ErreurStore::Schema(format!("version de schéma {autre}, ce binaire connaît la version {VERSION}")))
        }
        _ => Err(ErreurStore::Schema("ce fichier n'est pas une base de réconciliation".to_owned())),
    }
}

/// Prépare la base ouverte en écriture : schéma créé si le fichier est vide, refus si ce n'est pas une base du
/// produit ou si sa version n'est pas celle de ce binaire, garde-fous reposés dans tous les cas. Sur une base qui
/// existait, des garde-fous à reposer sont le signe d'une main étrangère : la repose est tracée au journal, dans
/// la même transaction.
pub(crate) fn preparer(connexion: &mut Connection, masques: &Masques) -> Result<(), ErreurStore> {
    let transaction = connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let reconnue = reconnaitre(&transaction)?;
    if reconnue == Reconnue::Neuve {
        transaction.execute_batch(TABLES_V1)?;
    }
    if matches!(reconnue, Reconnue::Neuve | Reconnue::AMigrer(VERSION_1)) {
        transaction.execute_batch(TABLES_V2)?;
    }
    if matches!(reconnue, Reconnue::Neuve | Reconnue::AMigrer(VERSION_1 | VERSION_2)) {
        transaction.execute_batch(TABLES_V3)?;
    }
    if reconnue != Reconnue::Courante {
        transaction.execute_batch(TABLES_V4)?;
        transaction.execute_batch(&format!("PRAGMA application_id = {MARQUE}; PRAGMA user_version = {VERSION};"))?;
    }
    let poses = poser_les_garde_fous(&transaction)?;
    let trace = |action: &str, charge: serde_json::Value| {
        let acte = Acte { action, objet_type: "base", objet_id: "schema" };
        ajouter(&transaction, masques, &Acteur::systeme(), &acte, &charge)
    };
    match reconnue {
        Reconnue::Neuve => {}
        Reconnue::Courante if poses.is_empty() => {}
        Reconnue::Courante => {
            trace("base.garde_fous_reposes", json!({ "declencheurs": poses }))?;
        }
        Reconnue::AMigrer(de) => {
            // Les garde-fous des tables neuves viennent d'être posés ; ceux des anciennes tables ne devaient pas
            // manquer : s'il a fallu en reposer, la ligne de migration le dit
            let nombre = match de {
                VERSION_1 => NOMBRE_DE_TABLES_V1,
                VERSION_2 => NOMBRE_DE_TABLES_V2,
                _ => NOMBRE_DE_TABLES_V3,
            };
            let anciennes = &TABLES[..nombre];
            let reposes: Vec<&String> = poses
                .iter()
                .filter(|nom| anciennes.iter().any(|table| nom.starts_with(&format!("{table}_no_"))))
                .collect();
            trace("base.schema_migre", json!({ "de": de, "a": VERSION, "declencheurs_reposes": reposes }))?;
        }
    }
    transaction.commit()?;
    Ok(())
}
