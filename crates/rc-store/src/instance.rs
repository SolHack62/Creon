//! Marqueur démonstration ou production de la base (schéma version 4).
//!
//! - Le mode est déclaré une fois, avec sa ligne de journal `base.mode_declare`, dans une transaction ; il ne
//!   change plus jamais : la table `instance` est en ajout seul et n'a qu'une ligne possible.
//! - Déclarer de nouveau le mode déjà déclaré n'écrit rien ; déclarer l'autre mode est refusé
//!   ([`ErreurStore::ModeEnConflit`]) : des données de démonstration et de production ne se mélangent pas dans une
//!   même base.
//! - Le mode ne se déclare qu'à la naissance de la base, avant tout fait (pièce, lecture, jeu de règles,
//!   rapprochement, référentiel) : des faits d'avant seraient d'une nature inconnue ([`ErreurStore::ModeTardif`]).
//!   Une base créée ou migrée n'a pas de mode tant que personne ne l'a déclaré.
//! - Contrôle fait dans la transaction de chaque acte qui écrit un fait, et de [`Depot::journaliser`] : dans une
//!   base en production, un acte signé par le produit (rôle `system`) est refusé ([`ErreurStore::AuteurRequis`]) ;
//!   si l'appelant a dit le mode qu'il attend ([`Depot::attendre_mode`]) et que la base en porte un autre, l'acte est
//!   refusé ([`ErreurStore::ModeEnConflit`]). Un mode déclaré par un autre processus après la vérification de
//!   l'appelant est donc vu par l'écriture même. Les actes du produit sur la base elle-même (création, migration,
//!   repose des garde-fous) ne sont pas des faits : ils restent signés `system`.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::json;

use crate::erreur::ErreurStore;
use crate::journal::{ajouter, Acte};
use crate::rapprochements::horodatage;
use crate::{Acteur, Depot};

/// Nature des données d'une base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Données fictives, pour montrer ou essayer le produit.
    Demo,
    /// Données réelles.
    Production,
}

impl Mode {
    /// Code écrit en base et dans le journal.
    pub fn code(self) -> &'static str {
        match self {
            Self::Demo => "demo",
            Self::Production => "production",
        }
    }

    /// Mode d'un code écrit exactement comme [`Mode::code`] le rend ; `None` pour tout autre texte.
    pub fn depuis_code(code: &str) -> Option<Self> {
        match code {
            "demo" => Some(Self::Demo),
            "production" => Some(Self::Production),
            _ => None,
        }
    }

    /// Nom du mode dans un message destiné à une personne.
    pub fn libelle(self) -> &'static str {
        match self {
            Self::Demo => "démonstration",
            Self::Production => "production",
        }
    }
}

/// Ce que la déclaration du mode a fait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeDeclare {
    /// Le mode a été déclaré, avec sa ligne de journal.
    Nouveau {
        /// Numéro de sa ligne de journal.
        audit_seq: i64,
    },
    /// Ce mode était déjà déclaré : rien n'a été écrit.
    DejaDeclare {
        /// Numéro de la ligne de journal de la déclaration.
        audit_seq: i64,
    },
}

/// Rôle des actes du produit lui-même.
const ROLE_SYSTEME: &str = "system";

/// Tables des faits : une base qui en porte un n'est plus à sa naissance.
const TABLES_DES_FAITS: [&str; 5] = ["pieces", "lectures", "jeux_regles", "rapprochements", "referentiels_svt"];

/// Mode et ligne de journal de la déclaration, s'il y en a une. Un mode rangé inconnu est un défaut de la base.
fn lire_le_mode(connexion: &Connection) -> Result<Option<(Mode, i64)>, ErreurStore> {
    let lu: Option<(String, i64)> = connexion
        .query_row("SELECT mode, audit_seq FROM instance WHERE id = 1", [], |ligne| Ok((ligne.get(0)?, ligne.get(1)?)))
        .optional()?;
    lu.map(|(code, audit_seq)| {
        Mode::depuis_code(&code)
            .map(|mode| (mode, audit_seq))
            .ok_or_else(|| ErreurStore::Integrite(format!("mode de l'instance inconnu « {code} »")))
    })
    .transpose()
}

/// Vrai si la base ne porte encore aucun fait.
fn a_sa_naissance(connexion: &Connection) -> Result<bool, ErreurStore> {
    for table in TABLES_DES_FAITS {
        let present: i64 = connexion.query_row(&format!("SELECT EXISTS (SELECT 1 FROM {table})"), [], |l| l.get(0))?;
        if present != 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Contrôle d'un acte, dans sa transaction, avant qu'il écrive : voir les règles en tête de module.
pub(crate) fn controler_l_acte(
    transaction: &Connection,
    acteur: &Acteur<'_>,
    attendu: Option<Mode>,
) -> Result<(), ErreurStore> {
    let en_place = lire_le_mode(transaction)?.map(|(mode, _)| mode);
    if let (Some(en_place), Some(demande)) = (en_place, attendu) {
        if en_place != demande {
            return Err(ErreurStore::ModeEnConflit { en_place, demande });
        }
    }
    if en_place == Some(Mode::Production) && acteur.role == ROLE_SYSTEME {
        return Err(ErreurStore::AuteurRequis);
    }
    Ok(())
}

impl Depot {
    /// Mode que l'appelant attend : chaque acte suivant est refusé si la base en porte un autre. `None` : aucune
    /// attente, la base garde le sien.
    pub fn attendre_mode(&mut self, mode: Option<Mode>) {
        self.mode_attendu = mode;
    }

    /// Vrai si le mode peut encore être déclaré : la base ne porte aucun fait et n'a pas de mode.
    pub fn peut_declarer_mode(&self) -> Result<bool, ErreurStore> {
        Ok(lire_le_mode(&self.connexion)?.is_none() && a_sa_naissance(&self.connexion)?)
    }

    /// Mode déclaré de la base ; `None` si personne ne l'a déclaré.
    pub fn mode(&self) -> Result<Option<Mode>, ErreurStore> {
        Ok(lire_le_mode(&self.connexion)?.map(|(mode, _)| mode))
    }

    /// Déclare le mode de la base, avec sa ligne de journal, dans une transaction. Voir les règles en tête de module.
    pub fn declarer_mode(&mut self, acteur: &Acteur<'_>, mode: Mode) -> Result<ModeDeclare, ErreurStore> {
        let transaction = self.connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match lire_le_mode(&transaction)? {
            Some((en_place, audit_seq)) if en_place == mode => return Ok(ModeDeclare::DejaDeclare { audit_seq }),
            Some((en_place, _)) => return Err(ErreurStore::ModeEnConflit { en_place, demande: mode }),
            None => {}
        }
        if !a_sa_naissance(&transaction)? {
            return Err(ErreurStore::ModeTardif);
        }
        let acte = Acte { action: "base.mode_declare", objet_type: "base", objet_id: "instance" };
        let audit_seq = ajouter(&transaction, &self.masques, acteur, &acte, &json!({ "mode": mode.code() }))?;
        transaction.execute(
            "INSERT INTO instance (id, mode, declare_utc, audit_seq) VALUES (1, ?1, ?2, ?3)",
            params![mode.code(), horodatage(&transaction, audit_seq)?, audit_seq],
        )?;
        transaction.commit()?;
        Ok(ModeDeclare::Nouveau { audit_seq })
    }
}
