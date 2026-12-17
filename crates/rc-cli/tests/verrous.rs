//! Verrous de l'opérateur sur le vrai binaire : auteur écrit au journal, mode démonstration ou production déclaré
//! et rendu, refus (code 4) sans rien écrire quand le mode demandé n'est pas celui de la base ou qu'un acte en
//! production ne nomme pas son auteur.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use rc_store::{Depot, Evenement, Mode};
use serde_json::{json, Value};

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-verrous-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

/// `recon svt importer` du référentiel des fixtures dans `base`, avec les options données.
fn importer(base: &Path, options: &[&str]) -> (Option<i32>, Value, String) {
    let referentiel = fixture("referentiel_svt.csv");
    let mut arguments = vec!["svt", "importer", referentiel.to_str().unwrap(), "--base", base.to_str().unwrap()];
    arguments.extend(options);
    recon(&arguments)
}

fn evenements(base: &Path) -> Vec<Evenement> {
    Depot::ouvrir_en_lecture(base).unwrap().evenements().unwrap()
}

fn auteurs(base: &Path) -> Vec<(String, String, String)> {
    evenements(base).into_iter().map(|evenement| (evenement.action, evenement.actor, evenement.role)).collect()
}

fn ligne(action: &str, nom: &str, role: &str) -> (String, String, String) {
    (action.to_owned(), nom.to_owned(), role.to_owned())
}

#[test]
fn mode_et_acteur_declares_puis_ecrits_au_journal_et_rendus() {
    let base = temporaire("declare");
    let (code, document, erreur) = importer(&base, &["--mode", "demo", "--acteur", "a.mbarga"]);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(document["instance"], json!({ "mode": "demo", "acteur": "a.mbarga" }));
    assert_eq!(
        auteurs(&base),
        vec![
            ligne("base.mode_declare", "a.mbarga", "operateur"),
            ligne("svt.referentiel_enregistre", "a.mbarga", "operateur")
        ]
    );
    // Sans --mode, le mode de la base vaut ; sans --acteur en démonstration, l'auteur est le produit
    let (code, document, _) = importer(&base, &[]);
    assert_eq!(code, Some(0));
    assert_eq!(document["instance"], json!({ "mode": "demo", "acteur": "system" }));
    let (_, etat, _) = recon(&["base", "etat", "--base", base.to_str().unwrap()]);
    assert_eq!(etat["mode"], "demo");
    assert_eq!(Depot::ouvrir_en_lecture(&base).unwrap().mode().unwrap(), Some(Mode::Demo));
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn autre_mode_que_celui_de_la_base_refuse_code_4_rien_n_est_ecrit() {
    let base = temporaire("conflit");
    assert_eq!(importer(&base, &["--mode", "demo"]).0, Some(0));
    let avant = evenements(&base).len();
    let (code, document, erreur) = importer(&base, &["--mode", "production", "--acteur", "a.mbarga"]);
    assert_eq!(code, Some(4), "{erreur}");
    assert_eq!(document, Value::Null, "aucun document n'est rendu");
    assert!(erreur.contains("démonstration") && erreur.contains("production"), "{erreur}");
    assert_eq!(evenements(&base).len(), avant);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn en_production_l_acteur_est_obligatoire_code_4() {
    // Base neuve demandée en production sans auteur : refusée avant d'être créée
    let neuve = temporaire("production-neuve");
    let (code, _, erreur) = importer(&neuve, &["--mode", "production"]);
    assert_eq!(code, Some(4), "{erreur}");
    assert!(erreur.contains("--acteur"), "{erreur}");
    assert!(!neuve.exists(), "aucune base n'est créée");
    // Base déclarée en production : tout acte sans auteur est refusé, même sans --mode
    let base = temporaire("production");
    assert_eq!(importer(&base, &["--mode", "production", "--acteur", "a.mbarga"]).0, Some(0));
    let avant = evenements(&base).len();
    let (code, _, erreur) = importer(&base, &[]);
    assert_eq!(code, Some(4), "{erreur}");
    assert_eq!(evenements(&base).len(), avant);
    let (code, document, _) = importer(&base, &["--acteur", "n.essomba"]);
    assert_eq!(code, Some(0));
    assert_eq!(document["instance"], json!({ "mode": "production", "acteur": "n.essomba" }));
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn base_sans_mode_declare_le_dit_et_le_journal_nomme_le_produit() {
    let base = temporaire("sans-mode");
    let (code, document, _) = importer(&base, &[]);
    assert_eq!(code, Some(0));
    assert_eq!(document["instance"], json!({ "mode": "non_declare", "acteur": "system" }));
    assert_eq!(auteurs(&base), vec![ligne("svt.referentiel_enregistre", "system", "system")]);
    let (_, etat, _) = recon(&["base", "etat", "--base", base.to_str().unwrap()]);
    assert_eq!(etat["mode"], "non_declare");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn options_d_operateur_refusees_ou_elles_seraient_sans_effet() {
    let base = temporaire("sans-effet");
    assert_eq!(importer(&base, &[]).0, Some(0));
    let chemin = base.to_str().unwrap();
    let piece = fixture("rapprochement.xlsx");
    for arguments in [
        vec!["base", "etat", "--base", chemin, "--acteur", "a.mbarga"],
        vec!["journal", "verifier", "--base", chemin, "--mode", "demo"],
        vec!["lire-sygma", piece.to_str().unwrap(), "--mode", "demo"],
    ] {
        let (code, _, erreur) = recon(&arguments);
        assert_eq!(code, Some(1), "{arguments:?}");
        assert!(erreur.contains("sans effet"), "{arguments:?} : {erreur}");
    }
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn lecture_et_rapprochement_ecrivent_l_auteur_donne() {
    let base = temporaire("chaine");
    let chemin = base.to_str().unwrap();
    let operateur = ["--mode", "demo", "--acteur", "a.mbarga"];
    let export = fixture("rapprochement.xlsx");
    let (code, document, erreur) =
        recon(&[&["lire-sygma", export.to_str().unwrap(), "--base", chemin], &operateur[..]].concat());
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(document["instance"], json!({ "mode": "demo", "acteur": "a.mbarga" }));
    let empreinte = document["sha256"].as_str().unwrap().to_owned();
    let arguments =
        ["rapprocher", "--base", chemin, "--export", &empreinte, "--au", "20/03/2026", "--acteur", "n.essomba"];
    let (code, document, erreur) = recon(&arguments);
    assert!(matches!(code, Some(0 | 2)), "{erreur}");
    assert_eq!(document["instance"], json!({ "mode": "demo", "acteur": "n.essomba" }));
    let actions: Vec<(String, String, String)> = auteurs(&base);
    assert_eq!(actions[0], ligne("base.mode_declare", "a.mbarga", "operateur"));
    assert_eq!(actions[1], ligne("piece.lecture", "a.mbarga", "operateur"));
    assert!(actions[2..].iter().all(|(_, nom, role)| nom == "n.essomba" && role == "operateur"), "{actions:?}");
    assert!(actions.iter().any(|(action, _, _)| action == "rapprochement.fait"), "{actions:?}");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn rapprocher_refuse_avant_d_ouvrir_une_base_qu_il_migrerait() {
    // Base portée à la version 3 : l'ouvrir en écriture la migrerait, donc écrirait
    let base = temporaire("rappro-v3");
    assert_eq!(importer(&base, &[]).0, Some(0));
    let directe = rusqlite::Connection::open(&base).unwrap();
    directe.execute_batch("DROP TABLE instance; PRAGMA user_version = 3;").unwrap();
    drop(directe);
    let export = "0".repeat(64);
    let arguments = ["rapprocher", "--base", base.to_str().unwrap(), "--export", &export, "--mode", "production"];
    let (code, _, erreur) = recon(&arguments);
    assert_eq!(code, Some(4), "{erreur}");
    let directe = rusqlite::Connection::open(&base).unwrap();
    let version: i64 = directe.query_row("PRAGMA user_version", [], |ligne| ligne.get(0)).unwrap();
    assert_eq!(version, 3, "la base n'a pas été migrée");
    drop(directe);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn le_mode_d_une_base_qui_porte_deja_des_faits_ne_se_declare_plus() {
    let base = temporaire("tardif");
    assert_eq!(importer(&base, &[]).0, Some(0));
    let avant = evenements(&base).len();
    for mode in ["demo", "production"] {
        let (code, document, erreur) = importer(&base, &["--mode", mode, "--acteur", "a.mbarga"]);
        assert_eq!(code, Some(4), "{mode} : {erreur}");
        assert_eq!(document, Value::Null);
        assert!(erreur.contains("naissance de la base"), "{erreur}");
    }
    assert_eq!(evenements(&base).len(), avant);
    assert_eq!(Depot::ouvrir_en_lecture(&base).unwrap().mode().unwrap(), None);
    std::fs::remove_file(&base).unwrap();
}
