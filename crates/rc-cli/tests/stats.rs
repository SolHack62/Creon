//! `recon stats` sur le vrai binaire : document JSON versionné d'un mois ou d'une année, registre des mois chaîné
//! par empreintes, assiette de facturation en production seulement, refus d'une base qui a un défaut.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use rc_store::JsonCanonique;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const AU: &str = "20/03/2026";

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn releve(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-stats-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

/// Base où l'export et le relevé des fixtures sont lus puis rapprochés, avec les options d'opérateur `operateur`.
fn base_rapprochee(nom: &str, operateur: &[&str]) -> PathBuf {
    let base = temporaire(&format!("{nom}.sqlite"));
    let base_texte = base.to_str().unwrap().to_owned();
    let mut empreintes = Vec::new();
    for (commande, piece) in [("lire-sygma", fixture("rapprochement.xlsx")), ("lire-pdf", releve("parent_beac.pdf"))] {
        let mut arguments = vec![commande, piece.to_str().unwrap(), "--base", &base_texte];
        arguments.extend(operateur);
        let (_, document, erreur) = recon(&arguments);
        empreintes.push(document["sha256"].as_str().unwrap_or_else(|| panic!("pièce non lue : {erreur}")).to_owned());
    }
    let mut arguments =
        vec!["rapprocher", "--base", &base_texte, "--export", &empreintes[0], "--releve", &empreintes[1], "--au", AU];
    arguments.extend(operateur);
    let (code, _, erreur) = recon(&arguments);
    assert_eq!(code, Some(2), "{erreur}");
    base
}

fn stats(base: &Path, periode: &str) -> (Option<i32>, Value, String) {
    recon(&["stats", "--base", base.to_str().unwrap(), "--periode", periode])
}

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

/// Mois du rapprochement rangé (`AAAA-MM`), lu dans sa restitution.
fn mois_du_rapprochement(base: &Path) -> (String, Value) {
    let (code, rapport, erreur) = recon(&["rapport", "--base", base.to_str().unwrap(), "--rapprochement", "1"]);
    assert_eq!(code, Some(0), "{erreur}");
    let synthese = rapport["synthese"].clone();
    (synthese["fait_utc"].as_str().unwrap()[..7].to_owned(), synthese)
}

/// Empreinte de chaînage d'un mois : SHA-256 de sa forme canonique sans l'empreinte, empreinte précédente
/// comprise.
fn empreinte_attendue(mois: &Value) -> String {
    let mut sans = mois.clone();
    sans["chainage"].as_object_mut().unwrap().remove("empreinte");
    sha256(JsonCanonique::de(&sans, "mois").unwrap().as_str().as_bytes())
}

#[test]
fn statistiques_du_mois_et_de_l_annee_chainees() {
    let base = base_rapprochee("demo", &[]);
    let (mois, synthese) = mois_du_rapprochement(&base);
    let (code, document, erreur) = stats(&base, &mois);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!((&document["format"], &document["version"]), (&json!("recon.stats"), &json!(1)));
    assert_eq!((&document["periode"], &document["mode"]), (&json!(mois), &json!("non_declare")));
    let total = &document["total"];
    assert_eq!(total["nb_rapprochements"], 1);
    assert_eq!(total["nb_exports"], 1);
    // Mêmes nombres que la restitution du rapprochement
    for (cle, dans_synthese) in [("nb_lignes", "nb_lignes"), ("nb_rapprochees", "nb_rapprochees")] {
        assert_eq!(total[cle], synthese[dans_synthese], "{cle}");
    }
    assert_eq!(total["nb_bloquees"], synthese["nb_bloquees"]);
    assert_eq!(total["nb_anomalies"], synthese["nb_anomalies"]);
    assert_eq!(total["taux_rapprochement_nombre"], synthese["taux_rapprochement_nombre"]);
    assert_eq!(total["tete"]["seq"], synthese["journal_seq"]);
    assert_eq!(total["tete"]["empreinte"], synthese["journal_empreinte"]);
    assert_eq!(total["assiette"], Value::Null, "pas d'assiette hors production");
    let un = document["mois"].as_array().unwrap();
    assert_eq!(un.len(), 1);
    assert_eq!(un[0]["chainage"]["empreinte"], json!(empreinte_attendue(&un[0])));

    // L'année : douze mois chaînés, le total est celui de l'année
    let (code, annee, erreur) = stats(&base, &mois[..4]);
    assert_eq!(code, Some(0), "{erreur}");
    let douze = annee["mois"].as_array().unwrap();
    assert_eq!(douze.len(), 12);
    let mut precedente = Value::Null;
    for entree in douze {
        assert_eq!(entree["chainage"]["precedente"], precedente, "{}", entree["periode"]);
        assert_eq!(entree["chainage"]["empreinte"], json!(empreinte_attendue(entree)));
        precedente = entree["chainage"]["empreinte"].clone();
    }
    assert_eq!(annee["total"]["nb_rapprochements"], 1);
    // Chaîne ancrée au 1er janvier : un mois demandé seul porte la même entrée, empreinte comprise, que dans l'année
    for entree in douze {
        let (_, seul, _) = stats(&base, entree["periode"].as_str().unwrap());
        assert_eq!(seul["mois"], json!([entree]), "{}", entree["periode"]);
    }
    // Même base, même période : même document, octet pour octet
    assert_eq!(stats(&base, &mois[..4]).1, annee);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn assiette_de_facturation_en_production() {
    let base = base_rapprochee("production", &["--mode", "production", "--acteur", "a.mbarga"]);
    let (mois, synthese) = mois_du_rapprochement(&base);
    let (code, document, erreur) = stats(&base, &mois);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(document["mode"], "production");
    assert_eq!(
        document["total"]["assiette"],
        json!({ "nb_exports_factures": 1, "nb_lignes_facturees": synthese["nb_lignes"] })
    );
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn base_avec_un_defaut_refusee() {
    let base = base_rapprochee("defaut", &[]);
    {
        let directe = rusqlite::Connection::open(&base).unwrap();
        directe.execute_batch("DROP TRIGGER audit_events_no_update").unwrap();
        directe.execute("UPDATE audit_events SET actor = 'quelqu''un' WHERE seq = 1", []).unwrap();
    }
    let (code, document, erreur) = stats(&base, "2026");
    assert_eq!(
        (code, document["etat"].as_str(), document["integre"].as_bool()),
        (Some(2), Some("refusee"), Some(false)),
        "{erreur}"
    );
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn demande_invalide_refusee() {
    let absente = temporaire("absente.sqlite");
    let absente = absente.to_str().unwrap();
    for arguments in [
        vec!["stats", "--base", absente, "--periode", "2026-13"],
        vec!["stats", "--base", absente],
        vec!["stats", "--periode", "2026"],
        vec!["stats", "--base", absente, "--periode", "2026", "--periode", "2026"],
        vec!["stats", "--base", absente, "--periode", "2026"],
    ] {
        let (code, document, _) = recon(&arguments);
        assert_eq!((code, document), (Some(1), Value::Null), "{arguments:?}");
    }
    assert!(!Path::new(absente).exists(), "aucune base créée");
}
