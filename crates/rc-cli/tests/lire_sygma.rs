//! `recon lire-sygma` sur le vrai binaire : classeur SYGMA lu dans le sous-processus surveillé, mêmes lignes et
//! mêmes anomalies que la référence, rejets nommés, rangement en base de la lecture et de chaque anomalie.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use rc_cli::commande::{lire_surveille, DemandeDeLecture, MIO};
use rc_cli::operateur::Operateur;
use rc_cli::ouvrier::Format;
use rc_store::Depot;
use serde_json::{json, Value};

fn fixtures(dossier: &str, nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures").join(dossier).join(nom)
}

fn recon(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé")
}

fn lire(commande: &str, piece: &Path, options: &[&str]) -> (Option<i32>, Value) {
    let mut arguments = vec![commande, piece.to_str().unwrap()];
    arguments.extend(options);
    let sortie = recon(&arguments);
    let document = serde_json::from_slice(&sortie.stdout)
        .unwrap_or_else(|e| panic!("document attendu ({e}) : {}", String::from_utf8_lossy(&sortie.stderr)));
    (sortie.status.code(), document)
}

fn attendu(cas: &str) -> Value {
    let texte = std::fs::read_to_string(fixtures("xls", "attendu.json")).unwrap();
    serde_json::from_str::<Value>(&texte).unwrap()[cas].clone()
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-sygma-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

const CHAMPS_DE_LIGNE: [&str; 14] = [
    "code_titre",
    "qty_titre",
    "date_reglement",
    "value",
    "montant_cash",
    "bic_svt",
    "code_sygma_svt",
    "status",
    "code_operation",
    "m_date",
    "pays",
    "famille",
    "serie",
    "num_emission",
];
const CHAMPS_D_ANOMALIE: [&str; 8] =
    ["type_anomalie", "code_titre", "code_svt", "bic_svt", "montant_xls", "nrt", "detail", "date_operation"];

#[test]
fn classeur_lu_comme_la_reference() {
    let (code, document) = lire("lire-sygma", &fixtures("xls", "aucsett.xlsx"), &[]);
    assert_eq!(code, Some(0), "{document}");
    assert_eq!(document["fichier"], "aucsett.xlsx");
    assert_eq!(document["sha256"].as_str().unwrap().len(), 64);
    let (lecture, reference) = (&document["lecture"], attendu("aucsett"));
    assert_eq!(lecture["etat"], "lu");
    let (lues, voulues) = (lecture["lignes"].as_array().unwrap(), reference["lignes"].as_array().unwrap());
    assert_eq!(lues.len(), voulues.len());
    for (lue, voulue) in lues.iter().zip(voulues) {
        for champ in CHAMPS_DE_LIGNE {
            assert_eq!(lue[champ], voulue[champ], "{champ}");
        }
    }
    assert_eq!(lecture["anomalies"], json!([]));
    assert!(document["supervision"]["memoire_pic_octets"].as_u64().unwrap() > 0);
}

#[test]
fn anomalies_de_lecture_rendues_en_entier_plafond_compris() {
    // Écart voulu avec la référence (E12) : la ligne au-delà du plafond de lecture est une anomalie, pas une ligne
    let (code, document) = lire("lire-sygma", &fixtures("xls", "matu_varie.xlsx"), &[]);
    assert_eq!(code, Some(0), "{document}");
    let (lecture, reference) = (&document["lecture"], attendu("matu_varie"));
    let (lignes, anomalies) = (lecture["lignes"].as_array().unwrap(), lecture["anomalies"].as_array().unwrap());
    let voulues = reference["anomalies"].as_array().unwrap();
    assert_eq!((lignes.len(), anomalies.len()), (reference["lignes"].as_array().unwrap().len() - 1, voulues.len() + 1));
    let (plafond, autres): (Vec<&Value>, Vec<&Value>) =
        anomalies.iter().partition(|anomalie| anomalie["detail"].as_str().unwrap().contains("plafond de lecture"));
    assert_eq!(plafond.len(), 1);
    assert_eq!(plafond[0]["type_anomalie"], "MONTANT_ILLISIBLE");
    for (lue, voulue) in autres.iter().zip(voulues) {
        for champ in CHAMPS_D_ANOMALIE {
            assert_eq!(lue[champ], voulue[champ], "{champ}");
        }
    }
}

#[test]
fn rejets_nommes_sans_aucune_ligne() {
    let sans_operation = fixtures("xls", "sans_operation.xlsx");
    let pas_un_classeur = fixtures("pdf", "parent_beac.pdf");
    for (piece, options, motif, extrait) in [
        (&sans_operation, &[][..], "operation", "sans_operation.xlsx"),
        (&pas_un_classeur, &[][..], "illisible", "parent_beac.pdf"),
        (&sans_operation, &["--delai-ms", "1"][..], "delai", "Classeur SYGMA rejeté 'sans_operation.xlsx'"),
    ] {
        let (code, document) = lire("lire-sygma", piece, options);
        assert_eq!(code, Some(2), "{document}");
        let lecture = &document["lecture"];
        assert_eq!((&lecture["etat"], &lecture["motif"]), (&json!("rejete"), &json!(motif)), "{lecture}");
        assert!(lecture["message"].as_str().unwrap().contains(extrait), "{lecture}");
        assert!(lecture.get("lignes").is_none() && lecture.get("anomalies").is_none(), "{lecture}");
    }
}

#[test]
fn ouvrier_sygma_lance_seul_rend_le_document_de_lecture() {
    let piece = fixtures("xls", "aucsett.xlsx");
    let sortie = recon(&["ouvrier-sygma", piece.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(0));
    let document: Value = serde_json::from_slice(&sortie.stdout).unwrap();
    assert_eq!(document["etat"], "lu");
    assert_eq!(document["lignes"].as_array().unwrap().len(), 2);
    assert_eq!(document["anomalies"], json!([]));
}

#[test]
fn lecture_et_chaque_anomalie_rangees_une_seule_fois() {
    let base = temporaire("base.sqlite");
    let piece = fixtures("xls", "matu_varie.xlsx");
    let options = ["--base", base.to_str().unwrap()];
    let (code, premier) = lire("lire-sygma", &piece, &options);
    assert_eq!(code, Some(0), "{premier}");
    assert_eq!(premier["enregistrement"], json!({ "etat": "nouveau", "lecture_id": 1, "audit_seq": 1 }));
    let (_, document) = lire("lire-sygma", &piece, &options);
    assert_eq!(document["enregistrement"], json!({ "etat": "deja_enregistre", "lecture_id": 1, "audit_seq": 1 }));
    // Un relevé PDF rangé dans la même base : deuxième pièce, deuxième lecture, même journal
    let (_, document) = lire("lire-pdf", &fixtures("pdf", "parent_beac.pdf"), &options);
    assert_eq!(document["enregistrement"], json!({ "etat": "nouveau", "lecture_id": 2, "audit_seq": 2 }));

    let depot = Depot::ouvrir(&base).unwrap();
    let comptes = depot.compter().unwrap();
    assert_eq!((comptes.pieces, comptes.lectures, comptes.anomalies, comptes.evenements), (2, 2, 6, 2));
    let rangees = depot.anomalies_de(1).unwrap();
    let rendues = premier["lecture"]["anomalies"].as_array().unwrap();
    assert_eq!(rangees.len(), rendues.len());
    for (rangee, rendue) in rangees.iter().zip(rendues) {
        assert_eq!(rangee.type_anomalie, rendue["type_anomalie"].as_str().unwrap());
        assert_eq!(rangee.contenu.as_ref(), rendue, "anomalie rangée en entier");
    }
    let evenements = depot.evenements().unwrap();
    let charge: Value = serde_json::from_str(&evenements[0].payload_json).unwrap();
    assert_eq!(charge["format"], "sygma");
    let comptes = charge["anomalies_par_type"].as_object().unwrap();
    assert_eq!(comptes.values().map(|compte| compte.as_u64().unwrap()).sum::<u64>(), 6);
    assert!(depot.verifier_journal().unwrap().valide);
    drop(depot);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn sortie_du_lecteur_au_dela_de_sa_borne_rejetee_et_rangee() {
    let base = temporaire("sortie_bornee.sqlite");
    let demande = DemandeDeLecture {
        format: Some(Format::Sygma),
        fichier: fixtures("xls", "aucsett.xlsx"),
        delai: Duration::from_secs(60),
        memoire_max: 1024 * MIO,
        sortie_max: 64,
        base: Some(base.clone()),
        profil: None,
    };
    let binaire = Path::new(env!("CARGO_BIN_EXE_recon"));
    let (document, code) = lire_surveille(binaire, &demande, &Operateur::default()).unwrap();
    assert_eq!(code, 2, "{document}");
    assert_eq!(document["lecture"]["motif"], "sortie");
    assert!(document["lecture"]["message"].as_str().unwrap().contains("plus de 64 octets"), "{document}");
    assert!(document["lecture"].get("lignes").is_none(), "un rejet ne rend aucune ligne");
    assert_eq!(document["enregistrement"]["etat"], "nouveau");
    // Même borne, même rejet : rien de nouveau n'est rangé
    let (rejoue, _) = lire_surveille(binaire, &demande, &Operateur::default()).unwrap();
    assert_eq!(rejoue["enregistrement"]["etat"], "deja_enregistre");
    // Une autre borne est un autre fait : le rejet est rangé avec sa limite
    let autre = DemandeDeLecture { sortie_max: 65, ..demande };
    let (autre, _) = lire_surveille(binaire, &autre, &Operateur::default()).unwrap();
    assert_eq!(autre["enregistrement"]["etat"], "nouveau");
    let _ = std::fs::remove_file(&base);
}
