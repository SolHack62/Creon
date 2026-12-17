//! Erreurs du stockage. Toute erreur laisse la base dans l'état d'avant l'appel.

use std::fmt;

use crate::instance::Mode;

/// Erreur du stockage.
#[derive(Debug)]
pub enum ErreurStore {
    /// Erreur rendue par SQLite : fichier, verrou, contrainte.
    Sqlite(rusqlite::Error),
    /// Une clé de la charge d'un événement peut porter un secret : l'événement est refusé.
    Secret {
        /// Chemin de la clé dans la charge ; jamais sa valeur.
        cle: String,
    },
    /// Donnée incohérente avec elle-même ou avec ce qui est déjà rangé.
    Integrite(String),
    /// Le fichier n'est pas une base du produit, ou sa version de schéma n'est pas connue de ce binaire.
    Schema(String),
    /// Défaut interne du stockage.
    Interne(String),
    /// Une écriture concurrente a changé ce que l'acte avait lu : rien n'est écrit, l'acte est à relancer tel quel.
    ARelancer(String),
    /// Base en production : un acte signé par le produit (`system`) y est refusé, chaque acte doit nommer son
    /// auteur. Rien n'est écrit.
    AuteurRequis,
    /// Le mode ne se déclare qu'à la naissance de la base : celle-ci porte déjà des faits. Rien n'est écrit.
    ModeTardif,
    /// La base est déclarée dans un mode et l'acte en demande un autre : rien n'est écrit.
    ModeEnConflit {
        /// Mode déclaré de la base.
        en_place: Mode,
        /// Mode demandé par l'acte.
        demande: Mode,
    },
}

impl fmt::Display for ErreurStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(erreur) => write!(f, "base de données : {erreur}"),
            Self::Secret { cle } => write!(f, "journal : la clé « {cle} » peut porter un secret, événement refusé"),
            Self::Integrite(cause) => write!(f, "donnée refusée : {cause}"),
            Self::Schema(cause) => write!(f, "base non reconnue : {cause}"),
            Self::Interne(cause) => write!(f, "défaut interne du stockage : {cause}"),
            Self::ARelancer(cause) => write!(f, "écriture concurrente : {cause}"),
            Self::AuteurRequis => write!(
                f,
                "base en production : chaque acte du journal doit nommer son auteur, un acte signé system est refusé"
            ),
            Self::ModeTardif => write!(
                f,
                "le mode se déclare à la naissance de la base : celle-ci porte déjà des pièces, des règles, des \
                 rapprochements ou des référentiels"
            ),
            Self::ModeEnConflit { en_place, demande } => write!(
                f,
                "base déclarée en {}, acte demandé en {} : données de démonstration et de production ne se \
                 mélangent pas dans une même base",
                en_place.libelle(),
                demande.libelle()
            ),
        }
    }
}

impl ErreurStore {
    /// Vrai si la base est restée verrouillée par un autre processus au-delà de l'attente : l'acte n'a rien écrit
    /// et peut être relancé tel quel.
    pub fn base_occupee(&self) -> bool {
        matches!(self, Self::Sqlite(erreur) if erreur.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy))
    }
}

impl std::error::Error for ErreurStore {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(erreur) => Some(erreur),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for ErreurStore {
    fn from(erreur: rusqlite::Error) -> Self {
        Self::Sqlite(erreur)
    }
}
