//! Enregistrement de la lecture d'une pièce : la pièce, la lecture, ses anomalies et la ligne de journal sont
//! écrites dans une seule transaction, ou aucune ne l'est.
//!
//! Idempotence : la clé d'une lecture est l'empreinte de la pièce avec le format, l'état, le motif, l'empreinte du
//! résultat et les anomalies (type et contenu, dans l'ordre). Si la dernière lecture rangée pour cette pièce a
//! la même clé, rien n'est écrit : ni lecture, ni anomalie, ni ligne de journal. Sinon la lecture est ajoutée, y compris pour revenir à un état déjà vu : un
//! changement d'état n'est jamais masqué, et aucune lecture ancienne n'est effacée.

use std::borrow::Cow;

use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use crate::erreur::ErreurStore;
use crate::integrite::{comptes_par_type, empreinte_des_anomalies};
use crate::journal::{ajouter, canonique, maintenant_utc, sans_nombre_non_entier, sha256_hex, Acte};
use crate::{Acteur, Depot};

/// État d'une lecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etat {
    /// Pièce lue en entier.
    Lu,
    /// Pièce rejetée en entier, avec un motif.
    Rejete,
}

impl Etat {
    /// Code rangé en base et écrit au journal.
    pub fn code(self) -> &'static str {
        match self {
            Self::Lu => "lu",
            Self::Rejete => "rejete",
        }
    }
}

/// Pièce source, désignée par son empreinte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece<'a> {
    /// SHA-256 des octets de la pièce, 64 chiffres hexadécimaux minuscules.
    pub sha256: &'a str,
    /// Taille de la pièce, en octets.
    pub taille: u64,
    /// Octets de la pièce ; `None` quand elle n'est pas rangée (pièce trop grande pour être lue).
    pub contenu: Option<&'a [u8]>,
    /// Nom du fichier à sa réception, sans dossier.
    pub nom: &'a str,
}

/// Anomalie constatée à la lecture, rangée en entier. Son contenu est emprunté au document de lecture quand elle
/// est rangée, pour ne pas le recopier ; il est possédé quand elle est relue de la base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnomalieLue<'a> {
    /// Code du type d'anomalie, par exemple `PDF_IMAGE`.
    pub type_anomalie: String,
    /// Contenu entier de l'anomalie.
    pub contenu: Cow<'a, Value>,
}

/// Lecture à enregistrer.
#[derive(Debug, Clone, Copy)]
pub struct NouvelleLecture<'a> {
    /// Pièce lue.
    pub piece: Piece<'a>,
    /// Format de la pièce, par exemple `pdf`.
    pub format: &'a str,
    /// État de la lecture.
    pub etat: Etat,
    /// Motif du rejet ; présent si et seulement si la lecture est rejetée.
    pub motif: Option<&'a str>,
    /// Résultat de la lecture, rangé en JSON canonique ; son empreinte entre dans la clé d'idempotence.
    pub resultat: &'a Value,
    /// Anomalies de la lecture, dans l'ordre.
    pub anomalies: &'a [AnomalieLue<'a>],
}

/// Ce que l'enregistrement a fait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enregistrement {
    /// La lecture a été ajoutée, avec sa ligne de journal.
    Nouveau {
        /// Numéro de la lecture.
        lecture_id: i64,
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
    /// La dernière lecture de cette pièce avait déjà ce résultat : rien n'a été écrit.
    DejaEnregistre {
        /// Numéro de la lecture déjà rangée.
        lecture_id: i64,
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
}

/// Dernière lecture rangée pour une pièce.
struct Derniere {
    id: i64,
    audit_seq: i64,
    format: String,
    etat: String,
    motif: Option<String>,
    resultat_sha256: String,
}

fn refus(cause: impl Into<String>) -> ErreurStore {
    ErreurStore::Integrite(cause.into())
}

fn entier(valeur: u64) -> Result<i64, ErreurStore> {
    i64::try_from(valeur).map_err(|_| refus("taille hors de ce que la base sait ranger"))
}

/// Cohérence de la lecture avec elle-même, avant toute écriture.
fn controler(lecture: &NouvelleLecture<'_>) -> Result<(), ErreurStore> {
    let piece = &lecture.piece;
    let hexadecimal = piece.sha256.bytes().all(|octet| matches!(octet, b'0'..=b'9' | b'a'..=b'f'));
    if piece.sha256.len() != 64 || !hexadecimal {
        return Err(refus("empreinte de pièce qui n'est pas un SHA-256 en hexadécimal minuscule"));
    }
    if let Some(contenu) = piece.contenu {
        if u64::try_from(contenu.len()).ok() != Some(piece.taille) {
            return Err(refus("taille annoncée différente de celle du contenu de la pièce"));
        }
        if sha256_hex(contenu) != piece.sha256 {
            return Err(refus("empreinte annoncée différente de celle du contenu de la pièce"));
        }
    }
    match (lecture.etat, lecture.motif) {
        (Etat::Lu, None) => {}
        (Etat::Rejete, Some(motif)) if !motif.is_empty() => {}
        (Etat::Lu, Some(_)) => return Err(refus("une lecture réussie ne porte pas de motif de rejet")),
        (Etat::Rejete, _) => return Err(refus("une lecture rejetée porte un motif")),
    }
    if lecture.format.is_empty() {
        return Err(refus("format de pièce absent"));
    }
    sans_nombre_non_entier(lecture.resultat, "resultat")?;
    for (rang, anomalie) in lecture.anomalies.iter().enumerate() {
        sans_nombre_non_entier(&anomalie.contenu, &format!("anomalies[{rang}]"))?;
    }
    Ok(())
}

/// Range la pièce si elle ne l'est pas ; si elle l'est, sa taille doit être celle annoncée.
fn ranger_la_piece(transaction: &Transaction<'_>, piece: &Piece<'_>, recue_utc: &str) -> Result<(), ErreurStore> {
    let taille = entier(piece.taille)?;
    let rangee: Option<i64> = transaction
        .query_row("SELECT taille FROM pieces WHERE sha256 = ?1", [piece.sha256], |ligne| ligne.get(0))
        .optional()?;
    match rangee {
        Some(deja) if deja == taille => Ok(()),
        Some(deja) => {
            Err(refus(format!("pièce déjà rangée avec {deja} octets, {taille} annoncés pour la même empreinte")))
        }
        None => {
            transaction.execute(
                "INSERT INTO pieces (sha256, taille, contenu, nom_initial, recue_utc) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![piece.sha256, taille, piece.contenu, piece.nom, recue_utc],
            )?;
            Ok(())
        }
    }
}

fn derniere_lecture(transaction: &Transaction<'_>, sha256: &str) -> Result<Option<Derniere>, ErreurStore> {
    Ok(transaction
        .query_row(
            "SELECT id, audit_seq, format, etat, motif, resultat_sha256 FROM lectures
             WHERE piece_sha256 = ?1 ORDER BY id DESC LIMIT 1",
            [sha256],
            |ligne| {
                Ok(Derniere {
                    id: ligne.get(0)?,
                    audit_seq: ligne.get(1)?,
                    format: ligne.get(2)?,
                    etat: ligne.get(3)?,
                    motif: ligne.get(4)?,
                    resultat_sha256: ligne.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Vrai si les anomalies rangées pour la lecture `lecture_id` sont exactement `anomalies` : mêmes types et mêmes
/// contenus, dans le même ordre.
fn memes_anomalies(
    transaction: &Transaction<'_>,
    lecture_id: i64,
    anomalies: &[AnomalieLue<'_>],
) -> Result<bool, ErreurStore> {
    let mut requete =
        transaction.prepare("SELECT type_anomalie, contenu_json FROM anomalies WHERE lecture_id = ?1 ORDER BY rang")?;
    let rangees = requete
        .query_map([lecture_id], |ligne| Ok((ligne.get::<_, String>(0)?, ligne.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rangees.len() == anomalies.len()
        && rangees.iter().zip(anomalies).all(|((type_range, contenu_range), anomalie)| {
            *type_range == anomalie.type_anomalie && *contenu_range == canonique(&anomalie.contenu)
        }))
}

impl Depot {
    /// Enregistre la lecture d'une pièce : tout est écrit dans une transaction, ou rien. Voir la règle
    /// d'idempotence en tête de module.
    pub fn enregistrer_lecture(
        &mut self,
        acteur: &Acteur<'_>,
        lecture: &NouvelleLecture<'_>,
    ) -> Result<Enregistrement, ErreurStore> {
        controler(lecture)?;
        let resultat_json = canonique(lecture.resultat);
        let resultat_sha256 = sha256_hex(resultat_json.as_bytes());
        let maintenant = maintenant_utc();
        let transaction = self.connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::instance::controler_l_acte(&transaction, acteur, self.mode_attendu)?;
        ranger_la_piece(&transaction, &lecture.piece, &maintenant)?;
        let derniere = derniere_lecture(&transaction, lecture.piece.sha256)?;
        if let Some(deja) = &derniere {
            let meme = deja.format == lecture.format
                && deja.etat == lecture.etat.code()
                && deja.motif.as_deref() == lecture.motif
                && deja.resultat_sha256 == resultat_sha256
                && memes_anomalies(&transaction, deja.id, lecture.anomalies)?;
            if meme {
                // Rien à valider : la pièce était déjà rangée, puisqu'elle a une lecture
                return Ok(Enregistrement::DejaEnregistre { lecture_id: deja.id, audit_seq: deja.audit_seq });
            }
        }
        // Le verrou d'écriture est tenu : ce numéro ne peut pas être pris par une autre transaction
        let lecture_id: i64 =
            transaction.query_row("SELECT coalesce(max(id), 0) + 1 FROM lectures", [], |ligne| ligne.get(0))?;
        let anomalies_canoniques: Vec<String> =
            lecture.anomalies.iter().map(|anomalie| canonique(&anomalie.contenu)).collect();
        let charge = json!({
            "lecture_id": lecture_id,
            "lecture_precedente_id": derniere.map(|deja| deja.id),
            "etat": lecture.etat.code(),
            "motif": lecture.motif,
            "format": lecture.format,
            "taille": lecture.piece.taille,
            "nom": lecture.piece.nom,
            "resultat_sha256": resultat_sha256,
            "anomalies_par_type": comptes_par_type(lecture.anomalies.iter().map(|anomalie| anomalie.type_anomalie.as_str())),
            "anomalies_sha256": empreinte_des_anomalies(anomalies_canoniques.iter().map(String::as_str)),
        });
        let acte = Acte { action: "piece.lecture", objet_type: "piece", objet_id: lecture.piece.sha256 };
        let audit_seq = ajouter(&transaction, &self.masques, acteur, &acte, &charge)?;
        transaction.execute(
            "INSERT INTO lectures (id, piece_sha256, format, etat, motif, resultat_sha256, resultat_json, lue_utc, audit_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                lecture_id,
                lecture.piece.sha256,
                lecture.format,
                lecture.etat.code(),
                lecture.motif,
                resultat_sha256,
                resultat_json,
                maintenant,
                audit_seq
            ],
        )?;
        for ((rang, anomalie), contenu) in (1_i64..).zip(lecture.anomalies).zip(&anomalies_canoniques) {
            transaction.execute(
                "INSERT INTO anomalies (lecture_id, rang, type_anomalie, contenu_json) VALUES (?1, ?2, ?3, ?4)",
                params![lecture_id, rang, anomalie.type_anomalie, contenu],
            )?;
        }
        transaction.commit()?;
        Ok(Enregistrement::Nouveau { lecture_id, audit_seq })
    }

    /// Octets d'une pièce rangée ; `None` si elle est inconnue ou rangée sans son contenu.
    pub fn contenu_piece(&self, sha256: &str) -> Result<Option<Vec<u8>>, ErreurStore> {
        let contenu: Option<Option<Vec<u8>>> = self
            .connexion
            .query_row("SELECT contenu FROM pieces WHERE sha256 = ?1", [sha256], |ligne| ligne.get(0))
            .optional()?;
        Ok(contenu.flatten())
    }

    /// Anomalies d'une lecture, dans l'ordre où elles ont été rangées.
    pub fn anomalies_de(&self, lecture_id: i64) -> Result<Vec<AnomalieLue<'static>>, ErreurStore> {
        let mut requete = self
            .connexion
            .prepare("SELECT type_anomalie, contenu_json FROM anomalies WHERE lecture_id = ?1 ORDER BY rang")?;
        let lignes =
            requete.query_map([lecture_id], |ligne| Ok((ligne.get::<_, String>(0)?, ligne.get::<_, String>(1)?)))?;
        let mut anomalies = Vec::new();
        for ligne in lignes {
            let (type_anomalie, contenu_json) = ligne?;
            let contenu = serde_json::from_str(&contenu_json)
                .map_err(|erreur| ErreurStore::Integrite(format!("anomalie rangée illisible : {erreur}")))?;
            anomalies.push(AnomalieLue { type_anomalie, contenu: Cow::Owned(contenu) });
        }
        Ok(anomalies)
    }
}
