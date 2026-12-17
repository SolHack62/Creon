//! Relecture de ce qui est rangé, pour le restituer : un rapprochement et les lectures qu'il a utilisées.
//!
//! Rien n'est écrit. Un résultat rangé dont le texte n'a plus l'empreinte rangée avec lui est refusé : la
//! restitution ne montre que ce qui a été rangé.

use rusqlite::OptionalExtension;

use crate::erreur::ErreurStore;
use crate::journal::{sha256_hex, JsonCanonique};
use crate::Depot;

/// Rapprochement rangé, relu.
#[derive(Debug, Clone, PartialEq)]
pub struct RapprochementLu {
    /// Numéro du rapprochement.
    pub id: i64,
    /// Lecture de l'export rapproché.
    pub export_lecture_id: i64,
    /// Lectures des relevés, dans l'ordre où elles ont été données.
    pub releves: Vec<i64>,
    /// Référentiel SVT utilisé, s'il y en avait un.
    pub referentiel_id: Option<i64>,
    /// Date de référence `JJ/MM/AAAA`.
    pub date_reference: String,
    /// Résultat entier, tel que rangé, en forme canonique : relu sans être analysé, son empreinte vérifiée.
    pub resultat: JsonCanonique,
    /// Horodatage UTC du rapprochement (celui de sa ligne de journal).
    pub fait_utc: String,
    /// Ligne de journal du rapprochement.
    pub audit_seq: i64,
}

/// Lecture rangée, relue avec sa pièce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LectureLue {
    /// Numéro de la lecture.
    pub id: i64,
    /// Empreinte SHA-256 de la pièce.
    pub piece_sha256: String,
    /// Nom initial du fichier.
    pub nom_initial: String,
    /// Taille de la pièce en octets.
    pub taille: u64,
    /// Format reconnu.
    pub format: String,
    /// Issue : `lu` ou `rejete`.
    pub etat: String,
    /// Horodatage UTC de la lecture.
    pub lue_utc: String,
    /// Ligne de journal de la lecture.
    pub audit_seq: i64,
}

impl Depot {
    /// Rapprochement rangé `id`, `None` s'il n'existe pas.
    pub fn rapprochement(&self, id: i64) -> Result<Option<RapprochementLu>, ErreurStore> {
        let tete: Option<(i64, String, String, String, String, i64)> = self
            .connexion
            .query_row(
                "SELECT export_lecture_id, date_reference, resultat_sha256, resultat_json, fait_utc, audit_seq
                 FROM rapprochements WHERE id = ?1",
                [id],
                |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?, ligne.get(3)?, ligne.get(4)?, ligne.get(5)?)),
            )
            .optional()?;
        let Some((export_lecture_id, date_reference, resultat_sha256, resultat_json, fait_utc, audit_seq)) = tete
        else {
            return Ok(None);
        };
        if sha256_hex(resultat_json.as_bytes()) != resultat_sha256 {
            return Err(ErreurStore::Integrite(format!(
                "rapprochement {id} : le résultat rangé n'a plus son empreinte"
            )));
        }
        let resultat = JsonCanonique::rangee(resultat_json);
        let releves = self
            .connexion
            .prepare("SELECT lecture_id FROM rapprochement_releves WHERE rapprochement_id = ?1 ORDER BY rang")?
            .query_map([id], |ligne| ligne.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let referentiel_id = self
            .connexion
            .query_row("SELECT referentiel_id FROM rapprochement_referentiels WHERE rapprochement_id = ?1", [id], |l| {
                l.get(0)
            })
            .optional()?;
        Ok(Some(RapprochementLu {
            id,
            export_lecture_id,
            releves,
            referentiel_id,
            date_reference,
            resultat,
            fait_utc,
            audit_seq,
        }))
    }

    /// Lecture rangée `id` avec sa pièce, `None` si elle n'existe pas.
    pub fn lecture(&self, id: i64) -> Result<Option<LectureLue>, ErreurStore> {
        let lue: Option<(String, String, i64, String, String, String, i64)> = self
            .connexion
            .query_row(
                "SELECT lectures.piece_sha256, pieces.nom_initial, pieces.taille, lectures.format, lectures.etat,
                        lectures.lue_utc, lectures.audit_seq
                 FROM lectures JOIN pieces ON pieces.sha256 = lectures.piece_sha256 WHERE lectures.id = ?1",
                [id],
                |ligne| {
                    Ok((
                        ligne.get(0)?,
                        ligne.get(1)?,
                        ligne.get(2)?,
                        ligne.get(3)?,
                        ligne.get(4)?,
                        ligne.get(5)?,
                        ligne.get(6)?,
                    ))
                },
            )
            .optional()?;
        lue.map(|(piece_sha256, nom_initial, taille, format, etat, lue_utc, audit_seq)| {
            let taille = u64::try_from(taille)
                .map_err(|_| ErreurStore::Integrite(format!("lecture {id} : taille de pièce négative")))?;
            Ok(LectureLue { id, piece_sha256, nom_initial, taille, format, etat, lue_utc, audit_seq })
        })
        .transpose()
    }
}
