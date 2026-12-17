//! `recon rapprocher` sur le vrai binaire : export et relevé lus dans la base, puis rapprochés depuis elle. Le
//! résultat est comparé à celui de la référence (`scripts/parity/rapprochement_fixtures.py`), hors les écarts
//! connus et nommés ; il est rangé avec ses anomalies classées et sa ligne de journal ; le rejouer n'écrit rien.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use rc_store::Depot;
use serde_json::{json, Value};

const AU: &str = "20/03/2026";

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn releve(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-rappro-{}-{nom}.sqlite", std::process::id()));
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

/// Lit une pièce dans la base ; rend son empreinte.
fn lire(commande: &str, piece: &Path, base: &Path) -> String {
    let (_, document, erreur) = recon(&[commande, piece.to_str().unwrap(), "--base", base.to_str().unwrap()]);
    document["sha256"].as_str().unwrap_or_else(|| panic!("pièce non lue : {erreur}")).to_owned()
}

/// Base où l'export et le relevé des fixtures sont lus ; rend la base et les deux empreintes.
fn base_prete(nom: &str) -> (PathBuf, String, String) {
    let base = temporaire(nom);
    let export = lire("lire-sygma", &fixture("rapprochement.xlsx"), &base);
    let releve = lire("lire-pdf", &releve("parent_beac.pdf"), &base);
    (base, export, releve)
}

fn rapprocher(base: &Path, export: &str, options: &[&str]) -> (Option<i32>, Value, String) {
    let mut arguments = vec!["rapprocher", "--base", base.to_str().unwrap(), "--export", export];
    arguments.extend(options);
    recon(&arguments)
}

fn attendu() -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixture("rapprochement_attendu.json")).unwrap()).unwrap()
}

/// Texte d'une valeur de la référence ou du document : les nombres et les booléens de l'une sont les textes de
/// l'autre (`True`, `2`).
fn ecrit(valeur: &Value) -> String {
    match valeur {
        Value::String(texte) => texte.to_lowercase(),
        autre => autre.to_string(),
    }
}

#[test]
fn rapprochement_conforme_a_la_reference_hors_ecarts_connus() {
    let (base, export, releve) = base_prete("parite");
    let (code, document, erreur) = rapprocher(&base, &export, &["--releve", &releve, "--au", AU]);
    assert_eq!(code, Some(2), "{erreur}");
    let reference = attendu();
    assert_eq!(document["date_reference"], reference["date_reference"]);
    assert_eq!(document["referentiel_svt"], json!({ "etat": "absent" }));
    assert_eq!(
        (&document["etat"], &document["svt_inconnus"], &document["feuilles_bloquees"]),
        (&json!("fait"), &json!([]), &json!([]))
    );
    // Lignes : mêmes champs de rapprochement que la référence ; le NRT d'une ligne non rapprochée est nul ici
    let (lignes, attendues) = (document["lignes"].as_array().unwrap(), reference["lignes"].as_array().unwrap());
    assert_eq!(lignes.len(), attendues.len());
    for (ligne, attendue) in lignes.iter().zip(attendues) {
        for champ in
            ["code_titre", "montant_cash", "reconcilie", "montant_pdf", "sens_pdf", "ecart", "regle", "tolerance"]
        {
            assert_eq!(ecrit(&ligne[champ]), ecrit(&attendue[champ]), "{champ} de {}", ligne["code_titre"]);
        }
        if ligne["reconcilie"] == true {
            assert_eq!(ligne["nrt"], attendue["nrt"]);
            // Même sévérité que la référence, bien que le jeu livré ici soit la version 3 et le sien la version 1
            assert_eq!(ligne["severite"], attendue["severite"]);
            assert_eq!(ligne["regle_severite"], attendue["regle_severite"]);
        } else {
            assert_eq!(ligne["nrt"], Value::Null);
            assert_eq!(ligne["severite"], Value::Null);
        }
    }
    for champ in ["nb_rapproches_exacts", "nb_rapproches_dans_tolerance", "somme_ecarts_absolus", "tolerance", "regle"]
    {
        assert_eq!(ecrit(&document["resume"][champ]), ecrit(&reference["resume"][champ]), "{champ}");
    }
    // Anomalies : mêmes, dans le même ordre, hors deux écarts connus sur la transaction R2472766/103, dont le
    // montant dépasse le plafond de lecture ici (montant refusé) alors que la référence le lit
    let (anomalies, attendues) =
        (document["anomalies"].as_array().unwrap(), reference["anomalies"].as_array().unwrap());
    assert_eq!(anomalies.len(), attendues.len());
    for (rang, (anomalie, attendue)) in anomalies.iter().zip(attendues).enumerate() {
        match rang {
            // Ligne 2003 : pas d'écart le plus proche, la seule autre transaction du compte a un montant refusé
            1 => {
                for champ in ["type_anomalie", "code_titre", "code_svt", "montant_xls", "date_operation"] {
                    assert_eq!(anomalie[champ], attendue[champ], "{champ}");
                }
                assert_eq!((&anomalie["montant_pdf"], &anomalie["nrt"]), (&Value::Null, &Value::Null));
            }
            // R2472766/103 : montant refusé ici, transaction sans ligne dans la référence
            6 => {
                assert_eq!(attendue["type_anomalie"], "ORPHELIN_PDF_IGNORE");
                assert_eq!(anomalie["type_anomalie"], "MONTANT_ILLISIBLE");
                assert_eq!(anomalie["nrt"], attendue["nrt"]);
                assert!(anomalie["detail"].as_str().unwrap().contains("2 000 000 000 000 000 000"), "{anomalie}");
            }
            _ => {
                for champ in [
                    "type_anomalie",
                    "code_titre",
                    "code_svt",
                    "bic_svt",
                    "montant_xls",
                    "montant_pdf",
                    "ecart",
                    "nrt",
                    "detail",
                    "date_operation",
                ] {
                    assert_eq!(anomalie[champ], attendue[champ], "{champ} de l'anomalie {rang}");
                }
            }
        }
        if rang == 6 {
            assert_eq!(
                (&anomalie["severite"], &anomalie["regle_severite"]),
                (&json!("CRITICAL"), &json!("S1_BLOCKING_TYPE"))
            );
        } else {
            assert_eq!(anomalie["severite"], attendue["severite"], "anomalie {rang}");
            assert_eq!(anomalie["regle_severite"], attendue["regle_severite"], "anomalie {rang}");
        }
    }
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn rapprochement_range_rejoue_sans_effet_et_autre_date_tracee() {
    let (base, export, releve) = base_prete("rejeu");
    let options = ["--releve", releve.as_str(), "--au", AU];
    let (_, premier, _) = rapprocher(&base, &export, &options);
    // Lectures 1 et 2, jeu de règles en ligne 3, rapprochement en ligne 4
    assert_eq!(premier["enregistrement"], json!({ "etat": "nouveau", "rapprochement_id": 1, "audit_seq": 4 }));
    assert_eq!(premier["export"], json!({ "sha256": export, "lecture_id": 1 }));
    assert_eq!(premier["releves"], json!([{ "sha256": releve, "lecture_id": 2, "pays": "CG" }]));
    assert_eq!(premier["regles"]["version"], 3);
    let (code, rejoue, _) = rapprocher(&base, &export, &options);
    assert_eq!(code, Some(2));
    assert_eq!(rejoue["enregistrement"], json!({ "etat": "deja_enregistre", "rapprochement_id": 1, "audit_seq": 4 }));
    assert_eq!(rejoue["anomalies"], premier["anomalies"]);
    // Autre date de référence : les âges changent, c'est un autre rapprochement, le premier reste
    let (_, autre, _) = rapprocher(&base, &export, &["--releve", &releve, "--au", "21/03/2026"]);
    assert_eq!(autre["enregistrement"], json!({ "etat": "nouveau", "rapprochement_id": 2, "audit_seq": 5 }));
    // Les anomalies sont rangées avec leur sévérité, celles des montants refusés comprises
    let depot = Depot::ouvrir_en_lecture(&base).unwrap();
    let rangees = depot.anomalies_du_rapprochement(1).unwrap();
    assert_eq!(rangees.len(), premier["anomalies"].as_array().unwrap().len());
    let illisibles: Vec<_> = rangees.iter().filter(|a| a.type_anomalie == "MONTANT_ILLISIBLE").collect();
    assert_eq!(illisibles.len(), 3);
    assert!(illisibles.iter().all(|a| a.severite == "CRITICAL" && a.contenu["nrt"].is_string()));
    drop(depot);
    let (code, etat, _) = recon(&["journal", "verifier", "--base", base.to_str().unwrap()]);
    assert_eq!((code, &etat["integre"], &etat["nombre"]), (Some(0), &json!(true), &json!(5)));
    let (_, comptes, _) = recon(&["base", "etat", "--base", base.to_str().unwrap()]);
    assert_eq!((&comptes["rapprochements"], &comptes["lectures"]), (&json!(2), &json!(2)));
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn sans_releve_chaque_ligne_signale_le_releve_manquant() {
    let (base, export, _) = base_prete("sans-releve");
    let (code, document, erreur) = rapprocher(&base, &export, &["--au", AU]);
    assert_eq!(code, Some(2), "{erreur}");
    let types: Vec<&str> =
        document["anomalies"].as_array().unwrap().iter().map(|a| a["type_anomalie"].as_str().unwrap()).collect();
    assert_eq!(types[0], "ERREUR_STATUS");
    assert!(types[1..].iter().all(|code| *code == "PDF_MANQUANT") && types.len() == 7, "{types:?}");
    assert!(document["lignes"].as_array().unwrap().iter().all(|ligne| ligne["reconcilie"] == false));
    assert_eq!(document["enregistrement"]["etat"], "nouveau");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn jour_de_releve_sans_ligne_compte_dans_le_document() {
    // Export d'un autre jour que le relevé : aucun jour du relevé n'est visé, chacun est compté avec ses refus
    let base = temporaire("hors-jour");
    let export = lire(
        "lire-sygma",
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/xls/aucsett.xlsx"),
        &base,
    );
    let releve = lire("lire-pdf", &releve("parent_beac.pdf"), &base);
    let (code, document, erreur) = rapprocher(&base, &export, &["--releve", &releve, "--au", AU]);
    assert!(code == Some(0) || code == Some(2), "{erreur}");
    let jours = document["jours_de_releve_sans_ligne"].as_array().unwrap();
    assert!(!jours.is_empty(), "{document}");
    for jour in jours {
        assert!(jour["transactions"].as_u64().unwrap() >= jour["montants_refuses"].as_u64().unwrap());
    }
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn piece_inconnue_rejetee_ou_du_mauvais_format_refusee_rien_n_est_range() {
    let (base, export, releve) = base_prete("refus");
    let image = lire("lire-pdf", &crate::releve("image_seule.pdf"), &base);
    let inconnue = "0".repeat(64);
    let refuse = |export: &str, options: &[&str], attendu: &str| {
        let (code, document, erreur) = rapprocher(&base, export, options);
        assert_eq!((code, &document), (Some(1), &Value::Null), "{erreur}");
        assert!(erreur.contains(attendu), "{erreur}");
    };
    refuse(&inconnue, &[], "inconnu de la base");
    refuse(&releve, &[], "pièce lue au format pdf, sygma ou attendus attendu");
    refuse(&export, &["--releve", &export], "pièce lue au format sygma, pdf attendu");
    refuse(&export, &["--releve", &inconnue], "inconnu de la base");
    refuse(&export, &["--releve", &image], "sa dernière lecture est un rejet");
    let (_, comptes, _) = recon(&["base", "etat", "--base", base.to_str().unwrap()]);
    assert_eq!(comptes["rapprochements"], 0);
    // Base absente : refusée, et non créée
    let absente = temporaire("absente");
    let (code, _, erreur) = rapprocher(&absente, &export, &[]);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("introuvable") && !absente.exists(), "{erreur}");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn jeu_de_regles_externe_versionne_range_et_trace() {
    let (base, export, releve) = base_prete("regles");
    let regles = std::env::temp_dir().join(format!("recon-regles-{}.toml", std::process::id()));
    let version_4 = rc_rules::JEU_LIVRE.replacen("version = 3", "version = 4", 1);
    std::fs::write(&regles, &version_4).unwrap();
    let options = ["--releve", releve.as_str(), "--au", AU, "--regles", regles.to_str().unwrap()];
    let (code, document, erreur) = rapprocher(&base, &export, &options);
    assert_eq!(code, Some(2), "{erreur}");
    assert_eq!(document["regles"]["version"], 4);
    assert_eq!(document["regles"]["sha256"], rc_rules::sha256_hex(version_4.replace("\r\n", "\n").as_bytes()));
    let depot = Depot::ouvrir_en_lecture(&base).unwrap();
    let evenements = depot.evenements().unwrap();
    assert!(evenements
        .iter()
        .any(|e| e.action == "severite.regles_enregistrees" && e.payload_json.contains("\"version\":4")));
    // Même version, autre contenu : refusé, il faut incrémenter la version
    std::fs::write(&regles, format!("# modifié\n{version_4}")).unwrap();
    let (code, _, erreur) = rapprocher(&base, &export, &options);
    assert_eq!(code, Some(1), "{erreur}");
    assert!(erreur.contains("incrémenter la version"), "{erreur}");
    // Fichier invalide : refusé avant tout calcul
    std::fs::write(&regles, "version = ").unwrap();
    let (code, _, erreur) = rapprocher(&base, &export, &options);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("jeu de règles") && erreur.contains("TOML"), "{erreur}");
    std::fs::remove_file(&regles).unwrap();
    drop(depot);
    std::fs::remove_file(&base).unwrap();
}
