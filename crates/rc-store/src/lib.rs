//! Stockage SQLite du produit : dépôt de pièces haché, lectures, anomalies et journal d'audit chaîné.
//!
//! Règles tenues ici :
//! - un acte et sa ligne de journal sont écrits dans la même transaction, ou aucun des deux ([`journal`]) ;
//! - rien ne se modifie ni ne s'efface : toutes les tables sont en ajout seul, par déclencheur, et les
//!   déclencheurs retirés ou affaiblis sont reposés à chaque ouverture en écriture, et la repose est tracée au
//!   journal ; une base qui porte un objet étranger (table, index, vue, déclencheur) est refusée ;
//! - une lecture rejouée à l'identique n'écrit rien, un changement d'état est toujours tracé ([`lectures`]).
//!
//! État : version 4 du schéma. Sont rangés les pièces, leurs lectures, les jeux de règles utilisés, les
//! rapprochements ([`rapprochements`]), les référentiels SVT ([`referentiels`]) et le mode démonstration ou
//! production de la base ([`instance`]) ; pas encore les lignes normalisées. L'auteur d'un acte est donné par
//! l'appelant : ce module ne l'authentifie pas.

pub mod consultation;
mod erreur;
pub mod instance;
mod integrite;
pub mod journal;
pub mod lectures;
pub mod rapprochements;
pub mod referentiels;
mod schema;
pub mod statistiques;

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

pub use consultation::{LectureLue, RapprochementLu};
pub use erreur::ErreurStore;
pub use instance::{Mode, ModeDeclare};
pub use integrite::{EtatBase, Tete};
pub use journal::{EtatJournal, Evenement, JsonCanonique};
pub use lectures::{AnomalieLue, Enregistrement, Etat, NouvelleLecture, Piece};
pub use rapprochements::{AnomalieClassee, LectureRangee, NouveauRapprochement, RapprochementRange, FORMATS_EXPORT};
pub use referentiels::{NouveauReferentiel, ReferentielEnregistre, ReferentielRange};
pub use statistiques::{Assiette, Periode, Statistiques};

/// Attente maximale d'un verrou tenu par un autre processus.
const ATTENTE_DU_VERROU: Duration = Duration::from_secs(5);

/// Auteur d'un acte tracé au journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Acteur<'a> {
    /// Nom de l'auteur.
    pub nom: &'a str,
    /// Rôle de l'auteur.
    pub role: &'a str,
}

impl Acteur<'static> {
    /// Acte fait par le produit lui-même, sans personne identifiée : `system`, comme dans la référence.
    pub fn systeme() -> Self {
        Self { nom: "system", role: "system" }
    }
}

/// Nombres de lignes des tables de la base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Comptes {
    /// Pièces rangées.
    pub pieces: u64,
    /// Lectures rangées.
    pub lectures: u64,
    /// Anomalies rangées.
    pub anomalies: u64,
    /// Lignes du journal.
    pub evenements: u64,
    /// Rapprochements rangés.
    pub rapprochements: u64,
    /// Référentiels SVT enregistrés.
    pub referentiels: u64,
    /// Octets des pièces rangées avec leur contenu : l'essentiel de la taille de la base.
    pub octets_des_pieces: u64,
}

/// Base ouverte.
#[derive(Debug)]
pub struct Depot {
    connexion: Connection,
    masques: journal::Masques,
    /// Mode attendu par l'appelant, contrôlé dans la transaction de chaque acte ([`Depot::attendre_mode`]).
    mode_attendu: Option<Mode>,
}

impl Depot {
    /// Ouvre la base du fichier `chemin`, créée avec son schéma si le fichier n'existe pas ou est vide.
    ///
    /// Un nom spécial de SQLite (`:memory:`, nom vide) ou une adresse `file:` est refusé : la base ouverte ne
    /// durerait pas, et un acte y serait dit rangé sans l'être.
    pub fn ouvrir(chemin: &Path) -> Result<Self, ErreurStore> {
        Self::refuser_un_nom_special(chemin)?;
        // Sans le drapeau des adresses : le chemin est toujours pris pour un nom de fichier
        let drapeaux =
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Self::preparer(Connection::open_with_flags(chemin, drapeaux)?)
    }

    /// Ouvre en lecture seule une base qui existe : rien n'est créé, rien n'est écrit, pas même les garde-fous
    /// retirés. C'est l'ouverture de qui vérifie ou compte : le fichier contrôlé reste tel qu'il a été trouvé. Un
    /// fichier vide est refusé : ce n'est pas une base, et le dire juste masquerait une base vidée.
    pub fn ouvrir_en_lecture(chemin: &Path) -> Result<Self, ErreurStore> {
        Self::refuser_un_nom_special(chemin)?;
        let drapeaux = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connexion = Connection::open_with_flags(chemin, drapeaux)?;
        connexion.busy_timeout(ATTENTE_DU_VERROU)?;
        match schema::reconnaitre(&connexion)? {
            schema::Reconnue::Courante => {}
            schema::Reconnue::Neuve => {
                return Err(ErreurStore::Schema("fichier vide, ce n'est pas une base de réconciliation".to_owned()));
            }
            schema::Reconnue::AMigrer(version) => {
                return Err(ErreurStore::Schema(format!(
                    "version de schéma {version} : une ouverture en écriture par ce binaire la porte à la version courante"
                )));
            }
        }
        Ok(Self { connexion, masques: journal::Masques::nouveau()?, mode_attendu: None })
    }

    fn refuser_un_nom_special(chemin: &Path) -> Result<(), ErreurStore> {
        let nom = chemin.to_string_lossy();
        if nom.is_empty() || nom.starts_with(':') || nom.starts_with("file:") {
            return Err(ErreurStore::Schema(format!("le chemin de base '{nom}' n'est pas un fichier")));
        }
        Ok(())
    }

    /// Base en mémoire, perdue à la fermeture : pour les essais.
    pub fn en_memoire() -> Result<Self, ErreurStore> {
        Self::preparer(Connection::open_in_memory()?)
    }

    fn preparer(mut connexion: Connection) -> Result<Self, ErreurStore> {
        connexion.busy_timeout(ATTENTE_DU_VERROU)?;
        connexion.pragma_update(None, "foreign_keys", true)?;
        // Chaque validation est écrite sur le disque avant de rendre la main
        connexion.pragma_update(None, "synchronous", "FULL")?;
        let masques = journal::Masques::nouveau()?;
        schema::preparer(&mut connexion, &masques)?;
        Ok(Self { connexion, masques, mode_attendu: None })
    }

    /// Nombres de lignes des tables et taille des pièces rangées, lus dans une seule transaction : ce sont ceux
    /// d'un même instant, même si un autre processus écrit pendant ce temps.
    pub fn compter(&self) -> Result<Comptes, ErreurStore> {
        let transaction = self.connexion.unchecked_transaction()?;
        let comptes = {
            let entier = |requete: &str| -> Result<u64, ErreurStore> {
                let nombre: i64 = transaction.query_row(requete, [], |ligne| ligne.get(0))?;
                Ok(u64::try_from(nombre).unwrap_or(0))
            };
            let compte = |table: &str| entier(&format!("SELECT count(*) FROM {table}"));
            Comptes {
                pieces: compte("pieces")?,
                lectures: compte("lectures")?,
                anomalies: compte("anomalies")?,
                evenements: compte("audit_events")?,
                rapprochements: compte("rapprochements")?,
                referentiels: compte("referentiels_svt")?,
                octets_des_pieces: entier("SELECT coalesce(sum(length(contenu)), 0) FROM pieces")?,
            }
        };
        transaction.commit()?;
        Ok(comptes)
    }
}
