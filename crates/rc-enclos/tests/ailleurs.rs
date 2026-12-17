//! Hors de Windows, aucun plafond n'existe : la création le dit par une erreur. Non exécuté sur le poste de
//! développement (Windows) ; à faire tourner sur la première machine Linux ou macOS du projet.
#![cfg(not(windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_enclos::Plafond;

#[test]
fn creation_refusee_hors_de_windows() {
    assert_eq!(Plafond::nouveau(1 << 30).unwrap_err().kind(), std::io::ErrorKind::Unsupported);
}
