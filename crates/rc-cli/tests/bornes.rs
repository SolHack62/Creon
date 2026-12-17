//! Délai et plafond mémoire de `recon rapprocher` et `recon rapport`, comme ceux des lecteurs : la commande tourne
//! dans un sous-processus enfermé (`rc-enclos`) ; au dépassement elle est arrêtée, refusée avec le code 5, et rien
//! n'est retenu de l'exécution.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use rc_store::Depot;
use serde_json::Value;

const AU: &str = "20/03/2026";
const CODE_BORNE: i32 = 5;

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn releve(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-bornes-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

/// Lance `recon` ; rend le code de sortie, le document de la sortie standard (nul s'il n'y en a pas) et la sortie
/// d'erreur.
fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

fn lire(commande: &str, piece: &Path, base: &Path) -> String {
    let (_, document, erreur) = recon(&[commande, piece.to_str().unwrap(), "--base", base.to_str().unwrap()]);
    document["sha256"].as_str().unwrap_or_else(|| panic!("pièce non lue : {erreur}")).to_owned()
}

/// Base où l'export et le relevé des fixtures sont lus ; rend la base et les deux empreintes.
fn base_prete(nom: &str) -> (PathBuf, String, String) {
    let base = temporaire(&format!("{nom}.sqlite"));
    let export = lire("lire-sygma", &fixture("rapprochement.xlsx"), &base);
    let releve = lire("lire-pdf", &releve("parent_beac.pdf"), &base);
    (base, export, releve)
}

fn rapprocher(base: &Path, export: &str, releve: &str, bornes: &[&str]) -> (Option<i32>, Value, String) {
    let mut arguments = vec!["rapprocher", "--base", base.to_str().unwrap(), "--export", export];
    arguments.extend(["--releve", releve, "--au", AU]);
    arguments.extend(bornes);
    recon(&arguments)
}

fn rapprochements(base: &Path) -> u64 {
    Depot::ouvrir_en_lecture(base).unwrap().compter().unwrap().rapprochements
}

#[test]
fn rapprochement_au_plafond_memoire_depasse_refuse_rien_n_est_range() {
    let (base, export, releve) = base_prete("rappro-memoire");
    // 1 Mio ne suffit pas au sous-processus pour démarrer
    let (code, document, erreur) = rapprocher(&base, &export, &releve, &["--memoire-mio", "1"]);
    assert_eq!((code, &document), (Some(CODE_BORNE), &Value::Null), "{erreur}");
    assert!(erreur.contains("plafond mémoire de 1 Mio"), "{erreur}");
    assert_eq!(rapprochements(&base), 0);
    // Sous les bornes par défaut, le même rapprochement est rangé
    let (code, document, erreur) = rapprocher(&base, &export, &releve, &[]);
    assert_eq!(code, Some(2), "{erreur}");
    assert_eq!(document["enregistrement"]["etat"], "nouveau");
    assert_eq!(rapprochements(&base), 1);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn rapprochement_au_delai_depasse_refuse_rien_n_est_range() {
    let (base, export, releve) = base_prete("rappro-delai");
    let (code, document, erreur) = rapprocher(&base, &export, &releve, &["--delai-ms", "1"]);
    assert_eq!((code, &document), (Some(CODE_BORNE), &Value::Null), "{erreur}");
    assert!(erreur.contains("après 1 ms"), "{erreur}");
    assert_eq!(rapprochements(&base), 0);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn rapprochement_sous_bornes_donnees_rend_le_meme_document() {
    let (base, export, releve) = base_prete("rappro-bornes");
    let (code, premier, erreur) = rapprocher(&base, &export, &releve, &["--delai-ms", "30000", "--memoire-mio", "512"]);
    assert_eq!(code, Some(2), "{erreur}");
    let (code, rejoue, erreur) = rapprocher(&base, &export, &releve, &[]);
    assert_eq!(code, Some(2), "{erreur}");
    assert_eq!(rejoue["enregistrement"]["etat"], "deja_enregistre");
    assert_eq!(rejoue["lignes"], premier["lignes"]);
    assert_eq!(rejoue["anomalies"], premier["anomalies"]);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn erreur_de_la_commande_rendue_avec_son_code_et_son_message() {
    // L'erreur vient du sous-processus : même code et même message que sans enclos
    let base = temporaire("absente.sqlite");
    let empreinte = "a".repeat(64);
    let (code, document, erreur) = rapprocher(&base, &empreinte, &empreinte, &[]);
    assert_eq!((code, &document), (Some(1), &Value::Null));
    assert!(erreur.contains("introuvable"), "{erreur}");
    let (base, _, releve) = base_prete("export-inconnu");
    let (code, _, erreur) = rapprocher(&base, &empreinte, &releve, &[]);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("inconnu de la base"), "{erreur}");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn restitution_au_plafond_memoire_depasse_refusee_aucun_classeur() {
    let (base, export, releve) = base_prete("rapport-memoire");
    let (code, _, erreur) = rapprocher(&base, &export, &releve, &[]);
    assert_eq!(code, Some(2), "{erreur}");
    let vers = temporaire("classeur.xlsx");
    let commun =
        ["rapport", "--base", base.to_str().unwrap(), "--rapprochement", "1", "--vers", vers.to_str().unwrap()];
    let mut arguments = commun.to_vec();
    arguments.extend(["--memoire-mio", "1"]);
    let (code, document, erreur) = recon(&arguments);
    assert_eq!((code, &document), (Some(CODE_BORNE), &Value::Null), "{erreur}");
    assert!(erreur.contains("plafond mémoire de 1 Mio"), "{erreur}");
    assert!(!vers.exists());
    let mut arguments = commun.to_vec();
    arguments.extend(["--delai-ms", "1"]);
    let (code, _, erreur) = recon(&arguments);
    assert_eq!(code, Some(CODE_BORNE), "{erreur}");
    assert!(!vers.exists());
    // Sous les bornes par défaut, le classeur est écrit
    let (code, document, erreur) = recon(&commun);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(document["classeur"]["etat"], "ecrit");
    std::fs::remove_file(&vers).unwrap();
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn bornes_mal_formees_ou_enclos_lance_seul_refuses() {
    for arguments in [
        &["rapprocher", "--base", "b", "--export", "e", "--delai-ms", "0"][..],
        &["rapprocher", "--base", "b", "--export", "e", "--memoire-mio"],
        &["rapport", "--base", "b", "--rapprochement", "1", "--memoire-mio", "0"],
        &["rapport", "--base", "b", "--rapprochement", "1", "--delai-ms", "1", "--delai-ms", "2"],
        // Le rôle du sous-processus n'existe que pour le rapprochement et la restitution
        &["enclos", "lire-pdf", "a.pdf"],
        &["enclos", "enclos", "rapport", "--base", "b", "--rapprochement", "1"],
        &["enclos"],
    ] {
        let (code, document, erreur) = recon(arguments);
        assert_eq!((code, &document), (Some(1), &Value::Null), "{arguments:?} : {erreur}");
    }
}
