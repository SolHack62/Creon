//! Contrôle d'intégrité de la base contre son journal.
//!
//! La chaîne du journal ne protège que le journal. Ce contrôle la prolonge : chaque lecture doit avoir sa ligne de
//! journal et lui correspondre (pièce, numéro, état, empreinte du résultat, compte par type et empreinte des
//! anomalies ; les lignes écrites avant le compactage listent les types, une entrée par anomalie),
//! chaque ligne `piece.lecture` doit avoir sa lecture, le résultat rangé doit avoir l'empreinte annoncée, chaque
//! pièce rangée avec son contenu doit avoir l'empreinte qui la nomme, et les garde-fous d'ajout seul doivent être
//! en place. De même pour chaque jeu de règles, chaque référentiel SVT enregistré (contenu, nombre de fiches) et
//! chaque rapprochement (lecture d'export, relevés, jeu, référentiel, empreinte du résultat, compte par type et
//! empreinte des anomalies classées), et pour le mode déclaré de la base (mode, horodatage).
//!
//! Limites, que ce contrôle ne lève pas : le journal n'a ni clé secrète ni ancre extérieure. Qui peut écrire dans
//! le fichier peut retirer les dernières lignes avec leurs lectures, ou réécrire le journal entier de façon
//! cohérente, sans que rien ici le voie. La tête du journal (numéro et empreinte de la dernière ligne) est rendue
//! pour être notée ailleurs : c'est la comparaison avec cette note qui montre une troncature ou une réécriture.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::erreur::ErreurStore;
use crate::journal::{chaine, en_hexadecimal, sha256_hex, EtatJournal};
use crate::rapprochements::anomalies_canoniques;
use crate::{schema, Depot};

/// Nombre de défauts décrits ; les suivants sont seulement comptés.
const DEFAUTS_MAX: usize = 50;

/// Dernière ligne du journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tete {
    /// Numéro de la ligne.
    pub seq: i64,
    /// Empreinte de la ligne.
    pub hash: String,
}

/// Résultat du contrôle d'intégrité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtatBase {
    /// État de la chaîne du journal.
    pub journal: EtatJournal,
    /// Dernière ligne du journal, à noter hors de la base ; `None` si le journal est vide.
    pub tete: Option<Tete>,
    /// Défauts trouvés hors de la chaîne, décrits, dans l'ordre du contrôle.
    pub defauts: Vec<String>,
    /// Nombre de défauts trouvés au-delà de ceux décrits.
    pub defauts_tus: u64,
}

impl EtatBase {
    /// Vrai si la chaîne est juste et qu'aucun défaut n'a été trouvé.
    pub fn integre(&self) -> bool {
        self.journal.valide && self.defauts.is_empty()
    }
}

#[derive(Default)]
struct Constats {
    defauts: Vec<String>,
    tus: u64,
}

impl Constats {
    fn noter(&mut self, defaut: String) {
        if self.defauts.len() < DEFAUTS_MAX {
            self.defauts.push(defaut);
        } else {
            self.tus += 1;
        }
    }
}

/// Ce qu'une ligne de journal dit de son acte.
struct Trace {
    action: String,
    role: String,
    objet: String,
    ts_utc: String,
    charge: Value,
}

/// Anomalies rangées pour une lecture, dans l'ordre.
#[derive(Default)]
struct Anomalies {
    types: Vec<String>,
    contenus: Vec<String>,
}

struct Lecture {
    id: i64,
    piece: String,
    etat: String,
    resultat_sha256: String,
    resultat_json: String,
    audit_seq: i64,
}

/// Compte des anomalies par type, pour une ligne de journal : sa taille ne dépend que du nombre de types, pas du
/// nombre d'anomalies. L'ordre et le contenu des anomalies sont tenus par leur empreinte.
pub(crate) fn comptes_par_type<'a>(types: impl Iterator<Item = &'a str>) -> Value {
    let mut comptes: BTreeMap<&str, u64> = BTreeMap::new();
    for type_anomalie in types {
        *comptes.entry(type_anomalie).or_default() += 1;
    }
    Value::Object(
        comptes.into_iter().map(|(type_anomalie, compte)| (type_anomalie.to_owned(), compte.into())).collect(),
    )
}

/// Les types d'anomalies rangés sont-ils ceux que dit la ligne de journal ? Une ligne compactée les compte par
/// type ; une ligne écrite avant le compactage les liste, une entrée par anomalie, dans l'ordre.
fn memes_types<'a>(charge: &Value, types: impl Iterator<Item = &'a str>) -> bool {
    let types: Vec<&str> = types.collect();
    match (charge.get("anomalies_par_type"), charge.get("anomalies")) {
        (Some(comptes), _) => *comptes == comptes_par_type(types.into_iter()),
        (None, Some(Value::Array(liste))) => {
            liste.len() == types.len() && liste.iter().zip(types).all(|(trace, range)| trace.as_str() == Some(range))
        }
        _ => false,
    }
}

/// Empreinte des anomalies d'une lecture : SHA-256 de la liste JSON de leurs contenus canoniques, dans l'ordre.
/// Calculée au fil des contenus : la liste entière n'est jamais écrite en mémoire.
pub(crate) fn empreinte_des_anomalies<S: AsRef<str>>(canoniques: impl Iterator<Item = S>) -> String {
    let mut empreinte = Sha256::new();
    empreinte.update(b"[");
    for (rang, canonique) in canoniques.enumerate() {
        if rang > 0 {
            empreinte.update(b",");
        }
        empreinte.update(canonique.as_ref().as_bytes());
    }
    empreinte.update(b"]");
    en_hexadecimal(empreinte.finalize().as_slice())
}

fn traces(connexion: &Connection) -> Result<BTreeMap<i64, Trace>, ErreurStore> {
    let mut requete =
        connexion.prepare("SELECT seq, action, object_id, payload_json, ts_utc, role FROM audit_events")?;
    let lignes = requete.query_map([], |ligne| {
        Ok((
            ligne.get::<_, i64>(0)?,
            ligne.get::<_, String>(1)?,
            ligne.get::<_, String>(2)?,
            ligne.get::<_, String>(3)?,
            ligne.get::<_, String>(4)?,
            ligne.get::<_, String>(5)?,
        ))
    })?;
    let mut toutes = BTreeMap::new();
    for ligne in lignes {
        let (seq, action, objet, charge, ts_utc, role) = ligne?;
        // Une charge illisible ne correspond à aucune lecture : le défaut est noté par la lecture
        let charge = serde_json::from_str(&charge).unwrap_or(Value::Null);
        toutes.insert(seq, Trace { action, role, objet, ts_utc, charge });
    }
    Ok(toutes)
}

fn anomalies_par_lecture(connexion: &Connection) -> Result<BTreeMap<i64, Anomalies>, ErreurStore> {
    let mut requete =
        connexion.prepare("SELECT lecture_id, type_anomalie, contenu_json FROM anomalies ORDER BY lecture_id, rang")?;
    let lignes = requete
        .query_map([], |ligne| Ok((ligne.get::<_, i64>(0)?, ligne.get::<_, String>(1)?, ligne.get::<_, String>(2)?)))?;
    let mut toutes: BTreeMap<i64, Anomalies> = BTreeMap::new();
    for ligne in lignes {
        let (lecture_id, type_anomalie, contenu) = ligne?;
        let siennes = toutes.entry(lecture_id).or_default();
        siennes.types.push(type_anomalie);
        siennes.contenus.push(contenu);
    }
    Ok(toutes)
}

/// Compare une lecture à son résultat, à sa ligne de journal et à ses anomalies.
fn controler_une_lecture(lecture: &Lecture, anomalies: &Anomalies, trace: Option<&Trace>, constats: &mut Constats) {
    let (id, seq) = (lecture.id, lecture.audit_seq);
    if sha256_hex(lecture.resultat_json.as_bytes()) != lecture.resultat_sha256 {
        constats.noter(format!("lecture {id} : résultat différent de son empreinte"));
    }
    let Some(trace) = trace else {
        constats.noter(format!("lecture {id} : ligne de journal {seq} absente"));
        return;
    };
    let charge = &trace.charge;
    let conforme = trace.action == "piece.lecture"
        && trace.objet == lecture.piece
        && charge["lecture_id"].as_i64() == Some(id)
        && charge["etat"].as_str() == Some(lecture.etat.as_str())
        && charge["resultat_sha256"].as_str() == Some(lecture.resultat_sha256.as_str());
    if !conforme {
        constats.noter(format!("lecture {id} : différente de ce que dit sa ligne de journal {seq}"));
    }
    let memes_types = memes_types(charge, anomalies.types.iter().map(String::as_str));
    // Une ligne écrite avant l'empreinte des anomalies ne porte que leurs types
    let meme_contenu = charge["anomalies_sha256"]
        .as_str()
        .is_none_or(|tracee| tracee == empreinte_des_anomalies(anomalies.contenus.iter().map(String::as_str)));
    if !(memes_types && meme_contenu) {
        constats.noter(format!("lecture {id} : anomalies différentes de ce que dit sa ligne de journal {seq}"));
    }
}

fn controler_les_lectures(
    connexion: &Connection,
    traces: &BTreeMap<i64, Trace>,
    constats: &mut Constats,
) -> Result<(), ErreurStore> {
    let mut anomalies = anomalies_par_lecture(connexion)?;
    let mut tracees = BTreeSet::new();
    let mut requete = connexion.prepare(
        "SELECT id, piece_sha256, etat, resultat_sha256, resultat_json, audit_seq FROM lectures ORDER BY id",
    )?;
    let lignes = requete.query_map([], |ligne| {
        Ok(Lecture {
            id: ligne.get(0)?,
            piece: ligne.get(1)?,
            etat: ligne.get(2)?,
            resultat_sha256: ligne.get(3)?,
            resultat_json: ligne.get(4)?,
            audit_seq: ligne.get(5)?,
        })
    })?;
    let mut attendu = 1_i64;
    for ligne in lignes {
        let lecture = ligne?;
        if lecture.id != attendu {
            constats.noter(format!("lectures {attendu} à {} absentes", lecture.id - 1));
        }
        attendu = lecture.id + 1;
        let siennes = anomalies.remove(&lecture.id).unwrap_or_default();
        controler_une_lecture(&lecture, &siennes, traces.get(&lecture.audit_seq), constats);
        tracees.insert(lecture.audit_seq);
    }
    for lecture_id in anomalies.keys() {
        constats.noter(format!("anomalies rangées pour la lecture {lecture_id}, absente"));
    }
    for (seq, trace) in traces {
        if trace.action == "piece.lecture" && !tracees.contains(seq) {
            constats.noter(format!("ligne de journal {seq} : lecture absente"));
        }
    }
    Ok(())
}

fn controler_les_pieces(connexion: &Connection, constats: &mut Constats) -> Result<(), ErreurStore> {
    let mut requete = connexion.prepare(
        "SELECT sha256, taille, contenu, (SELECT count(*) FROM lectures WHERE piece_sha256 = pieces.sha256)
         FROM pieces ORDER BY sha256",
    )?;
    let lignes = requete.query_map([], |ligne| {
        Ok((
            ligne.get::<_, String>(0)?,
            ligne.get::<_, i64>(1)?,
            ligne.get::<_, Option<Vec<u8>>>(2)?,
            ligne.get::<_, i64>(3)?,
        ))
    })?;
    for ligne in lignes {
        let (sha256, taille, contenu, lectures) = ligne?;
        let court: String = sha256.chars().take(12).collect();
        if let Some(octets) = contenu {
            if sha256_hex(&octets) != sha256 || i64::try_from(octets.len()).ok() != Some(taille) {
                constats.noter(format!("pièce {court} : contenu différent de son empreinte"));
            }
        }
        if lectures == 0 {
            constats.noter(format!("pièce {court} : aucune lecture"));
        }
    }
    Ok(())
}

impl Depot {
    /// Recalcule la chaîne du journal et contrôle contre lui les lectures, leurs anomalies et les pièces, ainsi que
    /// les garde-fous d'ajout seul. Tout est lu dans une seule transaction. Voir les limites en tête de module.
    pub fn verifier_integrite(&self) -> Result<EtatBase, ErreurStore> {
        let transaction = self.connexion.unchecked_transaction()?;
        let (journal, tete) = chaine(&transaction)?;
        let mut constats = Constats::default();
        for nom in schema::garde_fous_defaillants(&transaction)? {
            constats.noter(format!("garde-fou absent ou affaibli : {nom}"));
        }
        let traces = traces(&transaction)?;
        controler_les_lectures(&transaction, &traces, &mut constats)?;
        controler_les_pieces(&transaction, &mut constats)?;
        controler_les_jeux(&transaction, &traces, &mut constats)?;
        controler_les_referentiels(&transaction, &traces, &mut constats)?;
        controler_les_rapprochements(&transaction, &traces, &mut constats)?;
        controler_l_instance(&transaction, &traces, &mut constats)?;
        transaction.commit()?;
        let tete = tete.map(|(seq, hash)| Tete { seq, hash });
        Ok(EtatBase { journal, tete, defauts: constats.defauts, defauts_tus: constats.tus })
    }
}

/// Chaque jeu de règles rangé a sa ligne de journal, et chaque ligne d'enregistrement de jeu a son jeu.
fn controler_les_jeux(
    connexion: &Connection,
    traces: &BTreeMap<i64, Trace>,
    constats: &mut Constats,
) -> Result<(), ErreurStore> {
    let mut requete = connexion
        .prepare("SELECT sha256, version, audit_seq, contenu, enregistre_utc FROM jeux_regles ORDER BY version")?;
    let lignes = requete.query_map([], |ligne| {
        Ok((
            ligne.get::<_, String>(0)?,
            ligne.get::<_, i64>(1)?,
            ligne.get::<_, i64>(2)?,
            ligne.get::<_, String>(3)?,
            ligne.get::<_, String>(4)?,
        ))
    })?;
    let mut tracees = BTreeSet::new();
    for ligne in lignes {
        let (sha256, version, seq, contenu, enregistre_utc) = ligne?;
        if sha256_hex(contenu.as_bytes()) != sha256 {
            constats.noter(format!("jeu de règles version {version} : contenu différent de son empreinte"));
        }
        let conforme = traces.get(&seq).is_some_and(|trace| {
            trace.action == "severite.regles_enregistrees"
                && trace.objet == sha256
                && trace.ts_utc == enregistre_utc
                && trace.charge["version"].as_i64() == Some(version)
        });
        if !conforme {
            constats.noter(format!("jeu de règles version {version} : sans sa ligne de journal {seq}, ou différent"));
        }
        tracees.insert(seq);
    }
    for (seq, trace) in traces {
        if trace.action == "severite.regles_enregistrees" && !tracees.contains(seq) {
            constats.noter(format!("ligne de journal {seq} : jeu de règles absent"));
        }
    }
    Ok(())
}

/// Actions du journal qui tracent un fait (pièce lue, jeu de règles, rapprochement, référentiel).
const ACTES_DES_FAITS: [&str; 4] =
    ["piece.lecture", "severite.regles_enregistrees", "rapprochement.fait", "svt.referentiel_enregistre"];

/// Le mode déclaré de la base a sa ligne de journal, qui dit le même mode au même instant, et chaque ligne de
/// déclaration du mode a son mode rangé. Aucun fait ne précède la déclaration ; en production, aucun fait qui la
/// suit n'est signé par le produit (rôle `system`).
fn controler_l_instance(
    connexion: &Connection,
    traces: &BTreeMap<i64, Trace>,
    constats: &mut Constats,
) -> Result<(), ErreurStore> {
    let rangee: Option<(String, String, i64)> = connexion
        .query_row("SELECT mode, declare_utc, audit_seq FROM instance WHERE id = 1", [], |ligne| {
            Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?))
        })
        .optional()?;
    if let Some((mode, declare_utc, seq)) = &rangee {
        let conforme = traces.get(seq).is_some_and(|trace| {
            trace.action == "base.mode_declare"
                && trace.objet == "instance"
                && trace.ts_utc == *declare_utc
                && trace.charge["mode"].as_str() == Some(mode.as_str())
        });
        if !conforme {
            constats.noter(format!("mode de l'instance : sans sa ligne de journal {seq}, ou différent"));
        }
        for (autre, trace) in traces.iter().filter(|(_, trace)| ACTES_DES_FAITS.contains(&trace.action.as_str())) {
            if autre < seq {
                constats
                    .noter(format!("ligne de journal {autre} : acte antérieur à la déclaration du mode (ligne {seq})"));
            } else if mode == "production" && trace.role == "system" {
                constats.noter(format!("ligne de journal {autre} : acte signé system dans une base en production"));
            }
        }
    }
    let tracee = rangee.map(|(_, _, seq)| seq);
    for (seq, trace) in traces {
        if trace.action == "base.mode_declare" && tracee != Some(*seq) {
            constats.noter(format!("ligne de journal {seq} : mode de l'instance absent"));
        }
    }
    Ok(())
}

/// Chaque référentiel SVT enregistré a sa ligne de journal et le contenu que son empreinte nomme, et chaque ligne
/// d'enregistrement de référentiel a son référentiel.
fn controler_les_referentiels(
    connexion: &Connection,
    traces: &BTreeMap<i64, Trace>,
    constats: &mut Constats,
) -> Result<(), ErreurStore> {
    let mut requete = connexion
        .prepare("SELECT id, sha256, nombre, contenu, enregistre_utc, audit_seq FROM referentiels_svt ORDER BY id")?;
    let lignes = requete.query_map([], |ligne| {
        Ok((
            ligne.get::<_, i64>(0)?,
            ligne.get::<_, String>(1)?,
            ligne.get::<_, i64>(2)?,
            ligne.get::<_, String>(3)?,
            ligne.get::<_, String>(4)?,
            ligne.get::<_, i64>(5)?,
        ))
    })?;
    let mut tracees = BTreeSet::new();
    let mut attendu = 1_i64;
    for ligne in lignes {
        let (id, sha256, nombre, contenu, enregistre_utc, seq) = ligne?;
        if id != attendu {
            constats.noter(format!("référentiels SVT {attendu} à {} absents", id - 1));
        }
        attendu = id + 1;
        if sha256_hex(contenu.as_bytes()) != sha256 {
            constats.noter(format!("référentiel SVT {id} : contenu différent de son empreinte"));
        }
        let conforme = traces.get(&seq).is_some_and(|trace| {
            trace.action == "svt.referentiel_enregistre"
                && trace.objet == sha256
                && trace.ts_utc == enregistre_utc
                && trace.charge["referentiel_id"].as_i64() == Some(id)
                && trace.charge["nombre"].as_i64() == Some(nombre)
        });
        if !conforme {
            constats.noter(format!("référentiel SVT {id} : sans sa ligne de journal {seq}, ou différent"));
        }
        tracees.insert(seq);
    }
    for (seq, trace) in traces {
        if trace.action == "svt.referentiel_enregistre" && !tracees.contains(seq) {
            constats.noter(format!("ligne de journal {seq} : référentiel SVT absent"));
        }
    }
    Ok(())
}

struct Rapprochement {
    id: i64,
    export_lecture_id: i64,
    jeu_sha256: String,
    date_reference: String,
    resultat_sha256: String,
    resultat_json: String,
    fait_utc: String,
    audit_seq: i64,
}

/// Vrai si les rangs rangés dans `table` pour le rapprochement vont de 1 à leur nombre, sans trou.
fn rangs_justes(connexion: &Connection, table: &str, id: i64) -> Result<bool, ErreurStore> {
    let (nombre, premier, dernier): (i64, i64, i64) = connexion.query_row(
        &format!(
            "SELECT count(*), coalesce(min(rang), 1), coalesce(max(rang), 0) FROM {table} WHERE rapprochement_id = ?1"
        ),
        [id],
        |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?)),
    )?;
    Ok(premier == 1 && dernier == nombre)
}

/// Compare un rapprochement à son résultat, à sa ligne de journal, à ses relevés et à ses anomalies.
fn controler_un_rapprochement(
    connexion: &Connection,
    rapprochement: &Rapprochement,
    trace: Option<&Trace>,
    constats: &mut Constats,
) -> Result<(), ErreurStore> {
    let (id, seq) = (rapprochement.id, rapprochement.audit_seq);
    if sha256_hex(rapprochement.resultat_json.as_bytes()) != rapprochement.resultat_sha256 {
        constats.noter(format!("rapprochement {id} : résultat différent de son empreinte"));
    }
    let Some(trace) = trace else {
        constats.noter(format!("rapprochement {id} : ligne de journal {seq} absente"));
        return Ok(());
    };
    let charge = &trace.charge;
    let releves = connexion
        .prepare("SELECT lecture_id FROM rapprochement_releves WHERE rapprochement_id = ?1 ORDER BY rang")?
        .query_map([id], |ligne| ligne.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let memes_releves = charge["releves_lecture_ids"]
        .as_array()
        .is_some_and(|traces| traces.iter().map(Value::as_i64).eq(releves.iter().map(|releve| Some(*releve))));
    // Référentiel lié au rapprochement, avec l'empreinte de son enregistrement ; aucun lien : fait sans référentiel
    let lien: Option<(i64, Option<String>)> = connexion
        .query_row(
            "SELECT referentiel_id, (SELECT sha256 FROM referentiels_svt WHERE id = lien.referentiel_id)
             FROM rapprochement_referentiels lien WHERE rapprochement_id = ?1",
            [id],
            |ligne| Ok((ligne.get(0)?, ligne.get(1)?)),
        )
        .optional()?;
    let meme_referentiel = match &lien {
        None => charge["referentiel_id"].is_null(),
        Some((referentiel, sha256)) => {
            charge["referentiel_id"].as_i64() == Some(*referentiel)
                && sha256.is_some()
                && charge["referentiel_sha256"].as_str() == sha256.as_deref()
        }
    };
    let conforme = trace.action == "rapprochement.fait"
        && trace.objet == id.to_string()
        && charge["rapprochement_id"].as_i64() == Some(id)
        && charge["export_lecture_id"].as_i64() == Some(rapprochement.export_lecture_id)
        && charge["jeu_sha256"].as_str() == Some(rapprochement.jeu_sha256.as_str())
        && charge["date_reference"].as_str() == Some(rapprochement.date_reference.as_str())
        && charge["resultat_sha256"].as_str() == Some(rapprochement.resultat_sha256.as_str())
        && trace.ts_utc == rapprochement.fait_utc
        && memes_releves
        && meme_referentiel;
    if !conforme {
        constats.noter(format!("rapprochement {id} : différent de ce que dit sa ligne de journal {seq}"));
    }
    if !(rangs_justes(connexion, "rapprochement_releves", id)?
        && rangs_justes(connexion, "rapprochement_anomalies", id)?)
    {
        constats.noter(format!(
            "rapprochement {id} : rangs des relevés ou des anomalies qui ne vont pas de 1 à leur nombre"
        ));
    }
    let anomalies = anomalies_canoniques(connexion, id)?;
    let empreinte = empreinte_des_anomalies(anomalies.iter().map(String::as_str));
    let types = connexion
        .prepare("SELECT type_anomalie FROM rapprochement_anomalies WHERE rapprochement_id = ?1 ORDER BY rang")?
        .query_map([id], |ligne| ligne.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if charge["anomalies_sha256"].as_str() != Some(empreinte.as_str())
        || !memes_types(charge, types.iter().map(String::as_str))
    {
        constats.noter(format!("rapprochement {id} : anomalies différentes de ce que dit sa ligne de journal {seq}"));
    }
    Ok(())
}

fn controler_les_rapprochements(
    connexion: &Connection,
    traces: &BTreeMap<i64, Trace>,
    constats: &mut Constats,
) -> Result<(), ErreurStore> {
    let mut requete = connexion.prepare(
        "SELECT id, export_lecture_id, jeu_sha256, resultat_sha256, resultat_json, audit_seq, date_reference, fait_utc
         FROM rapprochements ORDER BY id",
    )?;
    let lignes = requete.query_map([], |ligne| {
        Ok(Rapprochement {
            id: ligne.get(0)?,
            export_lecture_id: ligne.get(1)?,
            jeu_sha256: ligne.get(2)?,
            resultat_sha256: ligne.get(3)?,
            resultat_json: ligne.get(4)?,
            audit_seq: ligne.get(5)?,
            date_reference: ligne.get(6)?,
            fait_utc: ligne.get(7)?,
        })
    })?;
    let mut tracees = BTreeSet::new();
    let mut attendu = 1_i64;
    for ligne in lignes {
        let rapprochement = ligne?;
        if rapprochement.id != attendu {
            constats.noter(format!("rapprochements {attendu} à {} absents", rapprochement.id - 1));
        }
        attendu = rapprochement.id + 1;
        controler_un_rapprochement(connexion, &rapprochement, traces.get(&rapprochement.audit_seq), constats)?;
        tracees.insert(rapprochement.audit_seq);
    }
    for (seq, trace) in traces {
        if trace.action == "rapprochement.fait" && !tracees.contains(seq) {
            constats.noter(format!("ligne de journal {seq} : rapprochement absent"));
        }
    }
    let orphelines: i64 = connexion.query_row(
        "SELECT (SELECT count(*) FROM rapprochement_anomalies
                 WHERE rapprochement_id NOT IN (SELECT id FROM rapprochements))
              + (SELECT count(*) FROM rapprochement_releves
                 WHERE rapprochement_id NOT IN (SELECT id FROM rapprochements))",
        [],
        |ligne| ligne.get(0),
    )?;
    if orphelines > 0 {
        constats.noter(format!("{orphelines} anomalies ou relevés rangés pour un rapprochement absent"));
    }
    let liens: i64 = connexion.query_row(
        "SELECT count(*) FROM rapprochement_referentiels WHERE rapprochement_id NOT IN (SELECT id FROM rapprochements)",
        [],
        |ligne| ligne.get(0),
    )?;
    if liens > 0 {
        constats.noter(format!("{liens} référentiels SVT liés à un rapprochement absent"));
    }
    Ok(())
}
