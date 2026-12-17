//! Référentiels SVT enregistrés.
//!
//! - Le référentiel courant de la base est le dernier enregistré. Enregistrer le référentiel déjà courant n'écrit
//!   rien ; tout autre contenu est ajouté avec sa ligne de journal, y compris un contenu déjà enregistré plus tôt :
//!   revenir à un ancien référentiel est un changement, et il est tracé comme tel. Rien n'est effacé.
//! - Le contenu rangé est celui que l'empreinte nomme : c'est lui qu'un rapprochement relit.
//! - L'appelant dit quel référentiel courant il a lu ; si un autre a été enregistré entre-temps, l'enregistrement
//!   est refusé : l'origine tracée (écarts avec le précédent) décrit toujours le changement réellement fait.
//! - Un rapprochement dit le référentiel qu'il a utilisé, et ce doit être le référentiel courant : un rapprochement
//!   fait sans référentiel est refusé dès que la base en porte un, comme celui qui en nomme un dépassé. Le
//!   référentiel entre dans la clé d'idempotence du rapprochement : après un changement de référentiel, le
//!   rapprochement suivant est un fait nouveau, et l'ancien reste lié au référentiel qu'il a utilisé.

use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use crate::erreur::ErreurStore;
use crate::journal::{ajouter, sans_nombre_non_entier, sha256_hex, Acte};
use crate::rapprochements::horodatage;
use crate::{Acteur, Depot};

/// Référentiel SVT à enregistrer.
#[derive(Debug, Clone, Copy)]
pub struct NouveauReferentiel<'a> {
    /// SHA-256 de `contenu`.
    pub sha256: &'a str,
    /// Nombre de fiches.
    pub nombre: u64,
    /// Contenu entier du référentiel, sous la forme que l'appelant sait relire.
    pub contenu: &'a str,
    /// Enregistrement courant que l'appelant a lu avant de décrire l'origine ; `None` s'il n'y en avait pas.
    /// S'il n'est plus le courant au moment d'écrire, l'enregistrement est refusé : les écarts décrits dans
    /// l'origine ne seraient plus ceux du changement tracé.
    pub precedent_id: Option<i64>,
    /// Origine du référentiel (fichier, écarts avec le précédent), tracée au journal.
    pub origine: &'a Value,
}

/// Ce que l'enregistrement d'un référentiel a fait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferentielRange {
    /// Le référentiel a été ajouté, avec sa ligne de journal : il est le référentiel courant.
    Nouveau {
        /// Numéro de l'enregistrement.
        referentiel_id: i64,
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
    /// Ce référentiel était déjà le référentiel courant : rien n'a été écrit.
    DejaCourant {
        /// Numéro de l'enregistrement courant.
        referentiel_id: i64,
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
}

/// Référentiel SVT enregistré.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferentielEnregistre {
    /// Numéro de l'enregistrement.
    pub id: i64,
    /// SHA-256 du contenu.
    pub sha256: String,
    /// Nombre de fiches.
    pub nombre: u64,
    /// Contenu entier.
    pub contenu: String,
    /// Horodatage de l'enregistrement, celui de sa ligne de journal.
    pub enregistre_utc: String,
}

fn refus(cause: impl Into<String>) -> ErreurStore {
    ErreurStore::Integrite(cause.into())
}

/// Numéro et empreinte du référentiel courant, s'il y en a un.
fn courant(transaction: &Transaction<'_>) -> Result<Option<(i64, String, i64)>, ErreurStore> {
    Ok(transaction
        .query_row("SELECT id, sha256, audit_seq FROM referentiels_svt ORDER BY id DESC LIMIT 1", [], |ligne| {
            Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?))
        })
        .optional()?)
}

/// Empreinte du référentiel qu'un rapprochement dit utiliser : ce doit être le référentiel courant de la base, ou
/// aucun si la base n'en porte pas.
pub(crate) fn referentiel_du_rapprochement(
    transaction: &Transaction<'_>,
    demande: Option<i64>,
) -> Result<Option<String>, ErreurStore> {
    // Un référentiel enregistré mais dépassé, ou apparu, depuis la lecture du courant par l'appelant est le signe
    // d'un import concurrent : le rapprochement est à relancer. Un référentiel jamais enregistré est refusé.
    let enregistre = |id: i64| -> Result<bool, ErreurStore> {
        Ok(transaction
            .query_row("SELECT count(*) FROM referentiels_svt WHERE id = ?1", [id], |ligne| ligne.get::<_, i64>(0))?
            > 0)
    };
    match (demande, courant(transaction)?) {
        (None, None) => Ok(None),
        (Some(id), Some((en_place, sha256, _))) if id == en_place => Ok(Some(sha256)),
        (None, Some((en_place, _, _))) => Err(ErreurStore::ARelancer(format!(
            "la base porte un référentiel SVT (enregistrement {en_place}) : un rapprochement doit l'utiliser ; \
             relancer le rapprochement"
        ))),
        (Some(id), Some((en_place, _, _))) if enregistre(id)? => Err(ErreurStore::ARelancer(format!(
            "référentiel SVT {id} : ce n'est pas le référentiel courant de la base (enregistrement {en_place}) ; \
             relancer le rapprochement"
        ))),
        (Some(id), _) => Err(refus(format!("référentiel SVT {id} inconnu de la base"))),
    }
}

impl Depot {
    /// Enregistre un référentiel SVT, avec sa ligne de journal, dans une transaction. Voir les règles en tête de
    /// module. Refusée : une empreinte qui n'est pas le SHA-256 du contenu.
    pub fn enregistrer_referentiel(
        &mut self,
        acteur: &Acteur<'_>,
        nouveau: &NouveauReferentiel<'_>,
    ) -> Result<ReferentielRange, ErreurStore> {
        if sha256_hex(nouveau.contenu.as_bytes()) != nouveau.sha256 {
            return Err(refus("empreinte de référentiel SVT qui n'est pas le SHA-256 de son contenu"));
        }
        sans_nombre_non_entier(nouveau.origine, "origine")?;
        let nombre = i64::try_from(nouveau.nombre).map_err(|_| refus("nombre de fiches hors limites"))?;
        let transaction = self.connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::instance::controler_l_acte(&transaction, acteur, self.mode_attendu)?;
        let precedent = match courant(&transaction)? {
            Some((referentiel_id, sha256, audit_seq)) if sha256 == nouveau.sha256 => {
                return Ok(ReferentielRange::DejaCourant { referentiel_id, audit_seq });
            }
            autre => autre.map(|(id, _, _)| id),
        };
        if precedent != nouveau.precedent_id {
            return Err(ErreurStore::ARelancer(
                "le référentiel SVT courant de la base n'est plus celui que l'import a lu : relancer l'import"
                    .to_owned(),
            ));
        }
        // Le verrou d'écriture est tenu : ce numéro ne peut pas être pris par une autre transaction
        let id: i64 =
            transaction.query_row("SELECT coalesce(max(id), 0) + 1 FROM referentiels_svt", [], |ligne| ligne.get(0))?;
        let charge = json!({
            "referentiel_id": id,
            "referentiel_precedent_id": precedent,
            "nombre": nombre,
            "origine": nouveau.origine,
        });
        let acte =
            Acte { action: "svt.referentiel_enregistre", objet_type: "referentiel_svt", objet_id: nouveau.sha256 };
        let audit_seq = ajouter(&transaction, &self.masques, acteur, &acte, &charge)?;
        transaction.execute(
            "INSERT INTO referentiels_svt (id, sha256, nombre, contenu, enregistre_utc, audit_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, nouveau.sha256, nombre, nouveau.contenu, horodatage(&transaction, audit_seq)?, audit_seq],
        )?;
        transaction.commit()?;
        Ok(ReferentielRange::Nouveau { referentiel_id: id, audit_seq })
    }

    /// Référentiel SVT courant de la base : le dernier enregistré ; `None` si la base n'en porte aucun.
    pub fn referentiel_courant(&self) -> Result<Option<ReferentielEnregistre>, ErreurStore> {
        let lu: Option<(i64, String, i64, String, String)> = self
            .connexion
            .query_row(
                "SELECT id, sha256, nombre, contenu, enregistre_utc FROM referentiels_svt ORDER BY id DESC LIMIT 1",
                [],
                |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?, ligne.get(3)?, ligne.get(4)?)),
            )
            .optional()?;
        lu.map(|(id, sha256, nombre, contenu, enregistre_utc)| {
            // Le contenu relu est celui que l'empreinte nomme, ou il ne sert pas
            if sha256_hex(contenu.as_bytes()) != sha256 {
                return Err(refus(format!("référentiel SVT {id} : contenu différent de son empreinte")));
            }
            let nombre = u64::try_from(nombre).map_err(|_| refus(format!("référentiel SVT {id} : nombre négatif")))?;
            Ok(ReferentielEnregistre { id, sha256, nombre, contenu, enregistre_utc })
        })
        .transpose()
    }
}
