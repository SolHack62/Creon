//! Hors de Windows, le plafond mémoire n'existe pas : `recon lire-pdf` le dit et ne lit rien, plutôt que de lire
//! sans borne. Non exécuté sur le poste de développement (Windows) ; à faire tourner sur la première machine Linux
//! ou macOS du projet.
#![cfg(not(windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command;

#[test]
fn lecture_refusee_sans_plafond_memoire() {
    let piece = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf/parent_beac.pdf");
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).arg("lire-pdf").arg(piece).output().unwrap();
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty());
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("plafond mémoire"));
}
