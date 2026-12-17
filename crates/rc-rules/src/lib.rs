//! Jeux de règles de sévérité (C8) : lecture TOML, validation, empreinte SHA-256, contrôle des versions. Profils
//! d'institution externes ([`lire_profil`]) : identité versionnée et correspondance des colonnes des attendus.
//!
//! Portage de `lire_regles`, `charger_regles` et de la règle de version d'`enregistrer_jeu`
//! (`crct-backend/app/services/severity.py`), avec le format TOML à la place du YAML.
//!
//! - Un fichier invalide est refusé : il n'y a jamais de repli sur des valeurs par défaut.
//! - L'empreinte est calculée sur les octets aux fins de ligne normalisées (CRLF devient LF) : une copie
//!   Windows du même fichier garde la même empreinte.
//! - Les invariants du jeu (S1, S2, dernière règle) sont vérifiés par [`rc_core::severite::JeuRegles::nouveau`].

mod empreinte;
mod lecture;
mod profil;
mod registre;

pub use empreinte::{normaliser_fins_de_ligne, sha256_hex};
pub use lecture::{charger_regles, jeu_livre, lire_regles, JEU_LIVRE};
pub use profil::{charger_profil, lire_profil, ProfilInstitution, ProfilInvalide, PROFIL_MAX};
pub use rc_core::severite::{JeuRegles, JeuReglesInvalide};
pub use registre::{controler_version, Enregistrement};
