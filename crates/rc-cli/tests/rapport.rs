//! `recon rapport` sur le vrai binaire : synthèse et classeur d'un rapprochement rangé, base ouverte en lecture
//! seule, refus d'une base qui a un défaut, fichier écrit d'un coup et jamais remplacé.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use calamine::{Reader, Xlsx};
use serde_json::Value;
use sha2::{Digest, Sha256};

const AU: &str = "20/03/2026";

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn releve(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-rapport-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

fn lire(commande: &str, piece: &Path, base: &Path) -> String {
    let (_, document, erreur) = recon(&[commande, piece.to_str().unwrap(), "--base", base.to_str().unwrap()]);
    document["sha256"].as_str().unwrap_or_else(|| panic!("pièce non lue : {erreur}")).to_owned()
}

/// Base où l'export et le relevé des fixtures sont lus puis rapprochés ; rend la base et le document du
/// rapprochement.
fn base_rapprochee(nom: &str) -> (PathBuf, Value) {
    let base = temporaire(&format!("{nom}.sqlite"));
    let export = lire("lire-sygma", &fixture("rapprochement.xlsx"), &base);
    let releve = lire("lire-pdf", &releve("parent_beac.pdf"), &base);
    let base_texte = base.to_str().unwrap();
    let (code, document, erreur) =
        recon(&["rapprocher", "--base", base_texte, "--export", &export, "--releve", &releve, "--au", AU]);
    assert_eq!(code, Some(2), "{erreur}");
    (base, document)
}

fn rapport(base: &Path, options: &[&str]) -> (Option<i32>, Value, String) {
    let mut arguments = vec!["rapport", "--base", base.to_str().unwrap()];
    arguments.extend(options);
    recon(&arguments)
}

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

#[test]
fn synthese_et_classeur_du_rapprochement_range() {
    let (base, rapprochement) = base_rapprochee("classeur");
    let fichier = temporaire("classeur.xlsx");
    let (code, document, erreur) = rapport(&base, &["--rapprochement", "1", "--vers", fichier.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{erreur}");
    let synthese = &document["synthese"];
    assert_eq!((synthese["rapprochement_id"].as_i64(), synthese["acteur"].as_str()), (Some(1), Some("system")));
    assert_eq!(synthese["mode"], "non_declare");
    let lignes = rapprochement["lignes"].as_array().unwrap().len();
    assert_eq!(synthese["nb_lignes"].as_u64(), Some(u64::try_from(lignes).unwrap()));
    assert_eq!(synthese["journal_seq"], rapprochement["enregistrement"]["audit_seq"]);
    let octets = std::fs::read(&fichier).unwrap();
    assert_eq!(document["classeur"]["etat"], "ecrit");
    let nom = fichier.file_name().unwrap().to_str().unwrap().to_owned();
    let partiels = std::fs::read_dir(fichier.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entree| entree.file_name().to_string_lossy().starts_with(&format!("{nom}.partiel")))
        .count();
    assert_eq!(partiels, 0, "aucun fichier partiel laissé");
    assert_eq!(document["classeur"]["sha256"].as_str(), Some(sha256(&octets).as_str()));
    assert_eq!(document["classeur"]["taille"].as_u64(), Some(u64::try_from(octets.len()).unwrap()));
    let mut lu = Xlsx::new(Cursor::new(octets)).unwrap();
    assert_eq!(lu.sheet_names().len(), 5);
    assert_eq!(lu.worksheet_range("Rapprochements").unwrap().rows().count(), lignes + 1);
    let journal = lu.worksheet_range("Journal_Piste_Audit").unwrap().rows().count();
    assert_eq!(Some(u64::try_from(journal - 1).unwrap()), synthese["journal_seq"].as_u64());
    std::fs::remove_file(&fichier).unwrap();
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn journal_restitue_arrete_a_la_ligne_du_rapprochement() {
    let (base, rapprochement) = base_rapprochee("arret");
    // Un acte postérieur au rapprochement n'entre pas dans sa restitution
    lire("lire-pdf", &releve("parent_beac.pdf"), &base);
    let (code, document, erreur) = rapport(&base, &["--rapprochement", "1"]);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(document["synthese"]["journal_seq"], rapprochement["enregistrement"]["audit_seq"]);
    assert!(document["classeur"].is_null(), "sans --vers, aucun classeur");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn fichier_identique_laisse_fichier_different_jamais_remplace() {
    let (base, _) = base_rapprochee("existant");
    let fichier = temporaire("existant.xlsx");
    let vers = ["--rapprochement", "1", "--vers", fichier.to_str().unwrap()];
    assert_eq!(rapport(&base, &vers).0, Some(0));
    let (code, document, erreur) = rapport(&base, &vers);
    assert_eq!((code, document["classeur"]["etat"].as_str()), (Some(0), Some("deja_ecrit")), "{erreur}");
    std::fs::write(&fichier, b"autre contenu").unwrap();
    let (code, document, erreur) = rapport(&base, &vers);
    assert_eq!((code, document), (Some(1), Value::Null));
    assert!(erreur.contains("existe déjà") && erreur.contains("rien n'est écrit"), "{erreur}");
    assert_eq!(std::fs::read(&fichier).unwrap(), b"autre contenu");
    let (code, _, erreur) = rapport(&base, &["--rapprochement", "1", "--vers", base.to_str().unwrap()]);
    assert_eq!(code, Some(1), "la base elle-même n'est jamais la cible : {erreur}");
    std::fs::remove_file(&fichier).unwrap();
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn base_avec_un_defaut_refusee_sans_classeur() {
    let (base, _) = base_rapprochee("defaut");
    {
        let directe = rusqlite::Connection::open(&base).unwrap();
        directe.execute_batch("DROP TRIGGER audit_events_no_update").unwrap();
        directe.execute("UPDATE audit_events SET actor = 'quelqu''un' WHERE seq = 1", []).unwrap();
    }
    let fichier = temporaire("defaut.xlsx");
    let (code, document, erreur) = rapport(&base, &["--rapprochement", "1", "--vers", fichier.to_str().unwrap()]);
    assert_eq!(
        (code, document["etat"].as_str(), document["integre"].as_bool()),
        (Some(2), Some("refusee"), Some(false)),
        "{erreur}"
    );
    assert!(!fichier.exists(), "aucun classeur d'une base qui a un défaut");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn demande_invalide_refusee() {
    let (base, _) = base_rapprochee("invalide");
    let base_texte = base.to_str().unwrap();
    let (code, _, erreur) = rapport(&base, &["--rapprochement", "7"]);
    assert!(code == Some(1) && erreur.contains("rapprochement 7 inconnu"), "{erreur}");
    for options in [
        &["--rapprochement", "0"][..],
        &["--rapprochement", "x"],
        &[],
        &["--rapprochement", "1", "--rapprochement", "1"],
    ] {
        assert_eq!(rapport(&base, options).0, Some(1), "{options:?}");
    }
    let (code, _, erreur) = recon(&["rapport", "--base", base_texte, "--rapprochement", "1", "--acteur", "a.mbarga"]);
    assert!(code == Some(1) && erreur.contains("sans effet"), "{erreur}");
    let absente = temporaire("absente.sqlite");
    assert_eq!(rapport(&absente, &["--rapprochement", "1"]).0, Some(1));
    assert!(!absente.exists(), "une base absente n'est pas créée");
    std::fs::remove_file(&base).unwrap();
}
