//! Assemblage en ligne de commande : binaire `recon`.
//!
//! - [`supervision`] : exécution d'un sous-processus à durée et sortie bornées.
//! - [`ouvrier`] : lecture d'un relevé dans le sous-processus, document de lecture.
//! - [`commande`] : arguments, lecture surveillée, document et code de sortie.
//! - [`document`] : document JSON écrit sur la sortie standard, arbre ou objet déjà écrit.
//!
//! - [`enregistrement`] : rangement de la lecture dans la base et vérification du journal.
//! - [`tete`] : tête du journal notée dans un fichier hors de la base, et comparaison.
//! - [`rapprochement`] : rapprochement d'un export lu avec les relevés lus, depuis la base, rangé en base.
//! - [`svt`] : import du référentiel SVT dans la base, référentiel courant relu pour un rapprochement.
//! - [`operateur`] : auteur des actes, mode démonstration ou production, codes de sortie des refus.
//! - [`rapport`] : restitution d'un rapprochement rangé, synthèse JSON et classeur xlsx en cinq feuilles.
//! - [`enclos`] : rapprochement et restitution dans un sous-processus sous délai et plafond mémoire.
//!
//! État : lecture surveillée d'un relevé PDF ou d'un export SYGMA, rangée en base si `--base` est donné,
//! vérification du journal, import du référentiel SVT, rapprochement R1 avec le référentiel courant de la base,
//! restitution d'un rapprochement rangé en synthèse JSON et en classeur xlsx.

pub mod commande;
pub mod document;
pub mod enclos;
pub mod enregistrement;
pub mod operateur;
pub mod ouvrier;
pub mod rapport;
pub mod rapprochement;
pub mod stats;
pub mod supervision;
pub mod svt;
pub mod tete;
