//! Jeux de règles utilisés et rapprochements rangés.
//!
//! - Un jeu de règles est rangé une fois, avec son texte exact et une ligne de journal ; une version déjà rangée
//!   avec un autre contenu est refusée (règle de la référence : toute modification change la version).
//! - Un rapprochement porte sur la dernière lecture d'un export et sur la dernière lecture de chaque relevé : une
//!   lecture dépassée, rejetée ou du mauvais format est refusée. Son résultat entier, ses anomalies classées, les
//!   relevés utilisés et sa ligne de journal sont écrits dans une seule transaction, ou rien ne l'est.
//! - Idempotence : si le dernier rapprochement rangé pour le même export a la même lecture d'export, les mêmes
//!   relevés, le même jeu, le même référentiel SVT, la même date de référence, le même résultat et les mêmes
//!   anomalies, rien n'est écrit.
//!   Tout autre cas est ajouté ; aucun rapprochement ancien n'est effacé.

use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use crate::erreur::ErreurStore;
use crate::integrite::{comptes_par_type, empreinte_des_anomalies};
use crate::journal::{ajouter, canonique, sans_nombre_non_entier, sha256_hex, Acte, JsonCanonique};
use crate::referentiels::referentiel_du_rapprochement;
use crate::{Acteur, Depot};

/// Formats de lecture qu'un rapprochement accepte pour son export : classeur SYGMA ou attendus en CSV générique, rangés
/// sous la même forme.
pub const FORMATS_EXPORT: [&str; 2] = ["sygma", "attendus"];

/// Lecture rangée d'une pièce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LectureRangee {
    /// Numéro de la lecture.
    pub id: i64,
    /// Empreinte de la pièce lue.
    pub piece_sha256: String,
    /// Format de la pièce.
    pub format: String,
    /// État : `lu` ou `rejete`.
    pub etat: String,
    /// Motif du rejet, s'il y en a un.
    pub motif: Option<String>,
    /// Résultat rangé de la lecture, en forme canonique : relu sans être analysé, son empreinte vérifiée. Le
    /// lecteur n'en analyse que ce qu'il lui faut, quand il le lui faut.
    pub resultat: JsonCanonique,
}

/// Anomalie d'un rapprochement, avec sa sévérité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnomalieClassee {
    /// Code du type d'anomalie.
    pub type_anomalie: String,
    /// Code de la sévérité donnée par le jeu de règles.
    pub severite: String,
    /// Contenu entier de l'anomalie.
    pub contenu: Value,
}

/// Rapprochement à enregistrer.
#[derive(Debug, Clone, Copy)]
pub struct NouveauRapprochement<'a> {
    /// Lecture de l'export rapproché : la dernière de sa pièce, au format `sygma`, lue.
    pub export_lecture_id: i64,
    /// Lectures des relevés utilisés, dans l'ordre : chacune la dernière de sa pièce, au format `pdf`, lue.
    pub releves: &'a [i64],
    /// Empreinte du jeu de règles appliqué, déjà rangé.
    pub jeu_sha256: &'a str,
    /// Enregistrement du référentiel SVT utilisé : le référentiel courant de la base ; `None` si la base n'en
    /// porte aucun.
    pub referentiel_id: Option<i64>,
    /// Date de référence des âges, telle qu'elle figure dans le résultat.
    pub date_reference: &'a str,
    /// Résultat entier du rapprochement, en forme canonique : il est rangé tel quel.
    pub resultat: &'a JsonCanonique,
    /// Anomalies du rapprochement, classées, dans l'ordre.
    pub anomalies: &'a [AnomalieClassee],
}

/// Ce que l'enregistrement d'un rapprochement a fait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RapprochementRange {
    /// Le rapprochement a été ajouté, avec sa ligne de journal.
    Nouveau {
        /// Numéro du rapprochement.
        rapprochement_id: i64,
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
    /// Le dernier rapprochement de cet export était déjà celui-ci : rien n'a été écrit.
    DejaEnregistre {
        /// Numéro du rapprochement déjà rangé.
        rapprochement_id: i64,
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
}

fn refus(cause: impl Into<String>) -> ErreurStore {
    ErreurStore::Integrite(cause.into())
}

/// Horodatage de la ligne `seq` du journal : c'est lui qui date ce que la ligne trace, pour que le contrôle
/// d'intégrité puisse comparer les deux.
pub(crate) fn horodatage(transaction: &Transaction<'_>, seq: i64) -> Result<String, ErreurStore> {
    Ok(transaction.query_row("SELECT ts_utc FROM audit_events WHERE seq = ?1", [seq], |ligne| ligne.get(0))?)
}

/// Forme canonique d'une anomalie classée, à partir de ce qui est rangé : c'est elle qui entre dans l'empreinte
/// des anomalies d'un rapprochement.
pub(crate) fn anomalie_classee_canonique(type_anomalie: &str, severite: &str, contenu_json: &str) -> String {
    let texte = |valeur: &str| Value::String(valeur.to_owned()).to_string();
    format!(r#"{{"contenu":{contenu_json},"severite":{},"type_anomalie":{}}}"#, texte(severite), texte(type_anomalie))
}

/// Empreinte de la pièce d'une lecture utilisable par un rapprochement : la lecture existe, a le format attendu,
/// est lue, et aucune lecture plus récente de la même pièce n'existe.
fn piece_de_la_lecture(
    transaction: &Transaction<'_>,
    id: i64,
    formats: &[&str],
    role: &str,
) -> Result<String, ErreurStore> {
    let lecture: Option<(String, String, String, i64)> = transaction
        .query_row(
            "SELECT piece_sha256, format, etat,
                    (SELECT max(id) FROM lectures plus_recente WHERE plus_recente.piece_sha256 = lectures.piece_sha256)
             FROM lectures WHERE id = ?1",
            [id],
            |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?, ligne.get(3)?)),
        )
        .optional()?;
    match lecture {
        None => Err(refus(format!("{role} : lecture {id} inconnue"))),
        Some((_, autre, _, _)) if !formats.contains(&autre.as_str()) => {
            Err(refus(format!("{role} : la lecture {id} est au format {autre}, {} attendu", formats.join(" ou "))))
        }
        Some((_, _, etat, _)) if etat != "lu" => Err(refus(format!("{role} : la lecture {id} est un rejet"))),
        Some((_, _, _, derniere)) if derniere != id => {
            Err(refus(format!("{role} : la lecture {id} est dépassée par la lecture {derniere} de la même pièce")))
        }
        Some((piece, _, _, _)) => Ok(piece),
    }
}

/// Dernier rapprochement rangé pour la pièce d'export `piece` : numéro et ligne de journal, s'il est exactement
/// `nouveau` (même clé d'idempotence) ; sinon son seul numéro.
fn dernier_rapprochement(
    transaction: &Transaction<'_>,
    piece: &str,
    nouveau: &NouveauRapprochement<'_>,
    resultat_sha256: &str,
    contenus: &[String],
) -> Result<Option<(i64, Option<i64>)>, ErreurStore> {
    let dernier: Option<(i64, i64, i64, String, String, String)> = transaction
        .query_row(
            "SELECT id, audit_seq, export_lecture_id, jeu_sha256, date_reference, resultat_sha256 FROM rapprochements
             WHERE export_lecture_id IN (SELECT id FROM lectures WHERE piece_sha256 = ?1) ORDER BY id DESC LIMIT 1",
            [piece],
            |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?, ligne.get(3)?, ligne.get(4)?, ligne.get(5)?)),
        )
        .optional()?;
    let Some((id, audit_seq, export, jeu, date, resultat)) = dernier else {
        return Ok(None);
    };
    let meme_tete = export == nouveau.export_lecture_id
        && jeu == nouveau.jeu_sha256
        && date == nouveau.date_reference
        && resultat == resultat_sha256;
    let releves = transaction
        .prepare("SELECT lecture_id FROM rapprochement_releves WHERE rapprochement_id = ?1 ORDER BY rang")?
        .query_map([id], |ligne| ligne.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let referentiel: Option<i64> = transaction
        .query_row("SELECT referentiel_id FROM rapprochement_referentiels WHERE rapprochement_id = ?1", [id], |ligne| {
            ligne.get(0)
        })
        .optional()?;
    // Les anomalies rangées ne sont relues que si tout le reste est le même
    let meme = meme_tete
        && releves == nouveau.releves
        && referentiel == nouveau.referentiel_id
        && anomalies_canoniques(transaction, id)?.into_iter().eq(canoniques_de(nouveau, contenus));
    Ok(Some((id, meme.then_some(audit_seq))))
}

/// Formes canoniques des anomalies d'un nouveau rapprochement, dans l'ordre, faites une à une à la demande.
fn canoniques_de<'a>(
    nouveau: &'a NouveauRapprochement<'_>,
    contenus: &'a [String],
) -> impl Iterator<Item = String> + 'a {
    nouveau
        .anomalies
        .iter()
        .zip(contenus)
        .map(|(anomalie, contenu)| anomalie_classee_canonique(&anomalie.type_anomalie, &anomalie.severite, contenu))
}

/// Formes canoniques des anomalies rangées d'un rapprochement, dans l'ordre.
pub(crate) fn anomalies_canoniques(connexion: &rusqlite::Connection, id: i64) -> Result<Vec<String>, ErreurStore> {
    let mut requete = connexion.prepare(
        "SELECT type_anomalie, severite, contenu_json FROM rapprochement_anomalies
         WHERE rapprochement_id = ?1 ORDER BY rang",
    )?;
    let lignes = requete.query_map([id], |ligne| {
        Ok((ligne.get::<_, String>(0)?, ligne.get::<_, String>(1)?, ligne.get::<_, String>(2)?))
    })?;
    let mut toutes = Vec::new();
    for ligne in lignes {
        let (type_anomalie, severite, contenu) = ligne?;
        toutes.push(anomalie_classee_canonique(&type_anomalie, &severite, &contenu));
    }
    Ok(toutes)
}

/// Cohérence du rapprochement avec lui-même, avant toute écriture.
fn controler(nouveau: &NouveauRapprochement<'_>) -> Result<(), ErreurStore> {
    if nouveau.date_reference.is_empty() {
        return Err(refus("date de référence absente"));
    }
    let mut vus = std::collections::BTreeSet::new();
    if let Some(double) = nouveau.releves.iter().find(|id| !vus.insert(**id)) {
        return Err(refus(format!("relevé donné deux fois : lecture {double}")));
    }
    for (rang, anomalie) in nouveau.anomalies.iter().enumerate() {
        if anomalie.type_anomalie.is_empty() || anomalie.severite.is_empty() {
            return Err(refus(format!("anomalie {rang} sans type ou sans sévérité")));
        }
        sans_nombre_non_entier(&anomalie.contenu, &format!("anomalies[{rang}]"))?;
    }
    Ok(())
}

impl Depot {
    /// Dernière lecture rangée d'une pièce, avec son résultat ; `None` si la pièce est inconnue. Un résultat dont
    /// le texte n'a plus l'empreinte rangée avec lui est refusé.
    pub fn derniere_lecture(&self, piece_sha256: &str) -> Result<Option<LectureRangee>, ErreurStore> {
        type Ligne = (i64, String, String, String, Option<String>, String, String);
        let lecture: Option<Ligne> = self
            .connexion
            .query_row(
                "SELECT id, piece_sha256, format, etat, motif, resultat_sha256, resultat_json FROM lectures
                 WHERE piece_sha256 = ?1 ORDER BY id DESC LIMIT 1",
                [piece_sha256],
                |l| Ok((l.get(0)?, l.get(1)?, l.get(2)?, l.get(3)?, l.get(4)?, l.get(5)?, l.get(6)?)),
            )
            .optional()?;
        lecture
            .map(|(id, piece_sha256, format, etat, motif, resultat_sha256, resultat_json)| {
                if sha256_hex(resultat_json.as_bytes()) != resultat_sha256 {
                    return Err(ErreurStore::Integrite(format!(
                        "lecture {id} : le résultat rangé n'a plus son empreinte"
                    )));
                }
                let resultat = JsonCanonique::rangee(resultat_json);
                Ok(LectureRangee { id, piece_sha256, format, etat, motif, resultat })
            })
            .transpose()
    }

    /// Range le jeu de règles utilisé, une fois, avec sa ligne de journal. Rend vrai s'il vient d'être rangé, faux
    /// s'il l'était déjà sous cette version. Refusés : une empreinte qui n'est pas le SHA-256 du contenu, une version
    /// déjà rangée avec un autre contenu, un contenu déjà rangé sous une autre version.
    pub fn enregistrer_jeu(
        &mut self,
        acteur: &Acteur<'_>,
        version: i64,
        sha256: &str,
        contenu: &str,
    ) -> Result<bool, ErreurStore> {
        // Le texte rangé est celui que l'empreinte nomme : sans cela, les règles lues plus tard dans la base
        // pourraient ne pas être celles qui ont été appliquées
        if sha256_hex(contenu.as_bytes()) != sha256 {
            return Err(refus("empreinte de jeu de règles qui n'est pas le SHA-256 de son contenu"));
        }
        let transaction = self.connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::instance::controler_l_acte(&transaction, acteur, self.mode_attendu)?;
        let deja: Option<i64> = transaction
            .query_row("SELECT version FROM jeux_regles WHERE sha256 = ?1", [sha256], |ligne| ligne.get(0))
            .optional()?;
        match deja {
            Some(rangee) if rangee == version => return Ok(false),
            Some(rangee) => {
                return Err(refus(format!(
                    "ce jeu de règles est déjà enregistré sous la version {rangee}, pas {version}"
                )));
            }
            None => {}
        }
        let autre: Option<String> = transaction
            .query_row("SELECT sha256 FROM jeux_regles WHERE version = ?1", [version], |ligne| ligne.get(0))
            .optional()?;
        if autre.is_some() {
            return Err(refus(format!(
                "la version {version} du jeu de règles est déjà enregistrée avec un autre contenu ; incrémenter la version"
            )));
        }
        let acte = Acte { action: "severite.regles_enregistrees", objet_type: "jeu_regles", objet_id: sha256 };
        let audit_seq = ajouter(&transaction, &self.masques, acteur, &acte, &json!({ "version": version }))?;
        transaction.execute(
            "INSERT INTO jeux_regles (sha256, version, contenu, enregistre_utc, audit_seq) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![sha256, version, contenu, horodatage(&transaction, audit_seq)?, audit_seq],
        )?;
        transaction.commit()?;
        Ok(true)
    }

    /// Enregistre un rapprochement : tout est écrit dans une transaction, ou rien. Voir les règles en tête de
    /// module.
    pub fn enregistrer_rapprochement(
        &mut self,
        acteur: &Acteur<'_>,
        nouveau: &NouveauRapprochement<'_>,
    ) -> Result<RapprochementRange, ErreurStore> {
        controler(nouveau)?;
        let resultat_json = nouveau.resultat.as_str();
        let resultat_sha256 = sha256_hex(resultat_json.as_bytes());
        let contenus: Vec<String> = nouveau.anomalies.iter().map(|anomalie| canonique(&anomalie.contenu)).collect();
        let transaction = self.connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::instance::controler_l_acte(&transaction, acteur, self.mode_attendu)?;
        let jeu_range: Option<i64> = transaction
            .query_row("SELECT version FROM jeux_regles WHERE sha256 = ?1", [nouveau.jeu_sha256], |l| l.get(0))
            .optional()?;
        if jeu_range.is_none() {
            return Err(refus("jeu de règles inconnu de la base : le ranger avant le rapprochement"));
        }
        let referentiel_sha256 = referentiel_du_rapprochement(&transaction, nouveau.referentiel_id)?;
        let piece = piece_de_la_lecture(&transaction, nouveau.export_lecture_id, &FORMATS_EXPORT, "export")?;
        for releve in nouveau.releves {
            piece_de_la_lecture(&transaction, *releve, &["pdf"], "relevé")?;
        }
        let precedent = match dernier_rapprochement(&transaction, &piece, nouveau, &resultat_sha256, &contenus)? {
            Some((rapprochement_id, Some(audit_seq))) => {
                return Ok(RapprochementRange::DejaEnregistre { rapprochement_id, audit_seq });
            }
            autre => autre.map(|(id, _)| id),
        };
        // Le verrou d'écriture est tenu : ce numéro ne peut pas être pris par une autre transaction
        let id: i64 =
            transaction.query_row("SELECT coalesce(max(id), 0) + 1 FROM rapprochements", [], |ligne| ligne.get(0))?;
        let charge = json!({
            "rapprochement_id": id,
            "rapprochement_precedent_id": precedent,
            "export_lecture_id": nouveau.export_lecture_id,
            "export_sha256": piece,
            "releves_lecture_ids": nouveau.releves,
            "jeu_sha256": nouveau.jeu_sha256,
            "referentiel_id": nouveau.referentiel_id,
            "referentiel_sha256": referentiel_sha256,
            "date_reference": nouveau.date_reference,
            "resultat_sha256": resultat_sha256,
            "anomalies_par_type": comptes_par_type(nouveau.anomalies.iter().map(|anomalie| anomalie.type_anomalie.as_str())),
            "anomalies_sha256": empreinte_des_anomalies(canoniques_de(nouveau, &contenus)),
        });
        let objet_id = id.to_string();
        let acte = Acte { action: "rapprochement.fait", objet_type: "rapprochement", objet_id: &objet_id };
        let audit_seq = ajouter(&transaction, &self.masques, acteur, &acte, &charge)?;
        transaction.execute(
            "INSERT INTO rapprochements
                 (id, export_lecture_id, jeu_sha256, date_reference, resultat_sha256, resultat_json, fait_utc, audit_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                nouveau.export_lecture_id,
                nouveau.jeu_sha256,
                nouveau.date_reference,
                resultat_sha256,
                resultat_json,
                horodatage(&transaction, audit_seq)?,
                audit_seq
            ],
        )?;
        if let Some(referentiel_id) = nouveau.referentiel_id {
            transaction.execute(
                "INSERT INTO rapprochement_referentiels (rapprochement_id, referentiel_id) VALUES (?1, ?2)",
                params![id, referentiel_id],
            )?;
        }
        for (rang, releve) in (1_i64..).zip(nouveau.releves) {
            transaction.execute(
                "INSERT INTO rapprochement_releves (rapprochement_id, rang, lecture_id) VALUES (?1, ?2, ?3)",
                params![id, rang, releve],
            )?;
        }
        for ((rang, anomalie), contenu) in (1_i64..).zip(nouveau.anomalies).zip(&contenus) {
            transaction.execute(
                "INSERT INTO rapprochement_anomalies (rapprochement_id, rang, type_anomalie, severite, contenu_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, rang, anomalie.type_anomalie, anomalie.severite, contenu],
            )?;
        }
        transaction.commit()?;
        Ok(RapprochementRange::Nouveau { rapprochement_id: id, audit_seq })
    }

    /// Anomalies classées d'un rapprochement, dans l'ordre où elles ont été rangées.
    pub fn anomalies_du_rapprochement(&self, rapprochement_id: i64) -> Result<Vec<AnomalieClassee>, ErreurStore> {
        let mut requete = self.connexion.prepare(
            "SELECT type_anomalie, severite, contenu_json FROM rapprochement_anomalies
             WHERE rapprochement_id = ?1 ORDER BY rang",
        )?;
        let lignes = requete.query_map([rapprochement_id], |ligne| {
            Ok((ligne.get::<_, String>(0)?, ligne.get::<_, String>(1)?, ligne.get::<_, String>(2)?))
        })?;
        let mut anomalies = Vec::new();
        for ligne in lignes {
            let (type_anomalie, severite, contenu_json) = ligne?;
            let contenu = serde_json::from_str(&contenu_json)
                .map_err(|erreur| refus(format!("anomalie rangée illisible : {erreur}")))?;
            anomalies.push(AnomalieClassee { type_anomalie, severite, contenu });
        }
        Ok(anomalies)
    }
}
