//! Commande `recon lire-pdf` lancée comme un utilisateur la lance : binaire réel, fichiers fictifs du corpus de
//! `rc-ingest`. Le relevé est lu dans un sous-processus ; la sortie est un document JSON, le code de sortie dit
//! si le fichier est lu (0), rejeté (2) ou si la commande est mal formée (1).
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

fn corpus(nom: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

fn recon(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé")
}

fn lire(nom: &str, options: &[&str]) -> (Option<i32>, Value) {
    let chemin = corpus(nom);
    let mut arguments = vec!["lire-pdf", chemin.to_str().unwrap()];
    arguments.extend(options);
    let sortie = recon(&arguments);
    let texte = String::from_utf8(sortie.stdout).expect("sortie en UTF-8");
    let document = serde_json::from_str(&texte).unwrap_or_else(|e| panic!("sortie JSON attendue ({e}) : {texte}"));
    (sortie.status.code(), document)
}

fn attendu(cas: &str) -> Value {
    let texte = std::fs::read_to_string(corpus("attendu.json")).unwrap();
    serde_json::from_str::<Value>(&texte).unwrap()[cas].clone()
}

#[test]
fn releve_parent_lu_comme_la_reference() {
    let (code, document) = lire("parent_beac.pdf", &[]);
    assert_eq!(code, Some(0), "{document}");
    assert_eq!(document["fichier"], "parent_beac.pdf");
    assert_eq!(document["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(document["taille"], std::fs::metadata(corpus("parent_beac.pdf")).unwrap().len());
    let lecture = &document["lecture"];
    let reference = attendu("parent_beac");
    assert_eq!(lecture["etat"], "lu");
    assert_eq!((&lecture["pays"], &lecture["periode"]), (&reference["pays"], &reference["periode"]));
    let (lues, voulues) = (lecture["transactions"].as_array().unwrap(), reference["transactions"].as_array().unwrap());
    assert_eq!(lues.len(), voulues.len());
    let mut hors_plafond = 0;
    for (lue, voulue) in lues.iter().zip(voulues) {
        for champ in ["date", "nrt", "compte_contrepartie", "bic_brut", "libelle"] {
            assert_eq!(lue[champ], voulue[champ], "{champ}");
        }
        // Un montant au-delà du plafond de lecture vaut 0 et son texte est gardé : écart voulu avec la référence
        if lue["montants_hors_plafond"].as_array().unwrap().is_empty() {
            for champ in ["montant_debit", "montant_credit"] {
                assert_eq!(lue[champ], voulue[champ], "{champ}");
            }
        } else {
            hors_plafond += 1;
            assert_eq!((&lue["montant_debit"], &lue["montant_credit"]), (&Value::from("0"), &Value::from("0")));
        }
        assert_eq!(lue["source_pdf_format"], "parent_beac");
    }
    assert_eq!(hors_plafond, 1, "une seule ligne hors plafond dans ce relevé");
    assert_eq!(lecture["compte_rendu"]["pages"], 2);
    assert_eq!(lecture["compte_rendu"]["caracteres_doubles"], 0);
}

#[test]
fn releve_image_rejete_avec_son_anomalie_et_son_empreinte() {
    let (code, document) = lire("mixte.pdf", &[]);
    assert_eq!(code, Some(2), "{document}");
    let lecture = &document["lecture"];
    assert_eq!((&lecture["etat"], &lecture["motif"]), (&Value::from("rejete"), &Value::from("image")));
    assert_eq!(lecture["anomalie"]["type"], "PDF_IMAGE");
    assert!(!lecture["pages"].as_array().unwrap().is_empty());
    assert!(lecture["message"].as_str().unwrap().contains("mixte.pdf"));
    assert_eq!(document["sha256"].as_str().unwrap().len(), 64);
    assert!(lecture.get("transactions").is_none());
}

#[test]
fn rejets_de_structure_et_de_date_nommes() {
    for (fichier, motif, extrait) in [
        ("ligne_006_sans_date.pdf", "ligne", "sans date"),
        ("deux_jours_sur_une_page.pdf", "page", "dates différentes"),
        ("chiffre.pdf", "chiffre", "chiffré"),
        ("tronque.pdf", "illisible", "illisible"),
        ("zero_octet.pdf", "illisible", "illisible"),
    ] {
        let (code, document) = lire(fichier, &[]);
        let lecture = &document["lecture"];
        assert_eq!(code, Some(2), "{fichier} : {document}");
        assert_eq!((&lecture["etat"], &lecture["motif"]), (&Value::from("rejete"), &Value::from(motif)), "{fichier}");
        assert!(lecture["message"].as_str().unwrap().contains(extrait), "{fichier} : {}", lecture["message"]);
        assert!(lecture["anomalie"].is_null(), "{fichier}");
    }
}

#[test]
fn delai_depasse_rejete_jamais_lu_en_partie() {
    // Un délai nul en millisecondes est refusé ; le plus court délai permis ne laisse pas le lecteur finir
    let (code, document) = lire("parent_beac.pdf", &["--delai-ms", "1"]);
    assert_eq!(code, Some(2), "{document}");
    let lecture = &document["lecture"];
    assert_eq!((&lecture["etat"], &lecture["motif"]), (&Value::from("rejete"), &Value::from("delai")));
    assert!(lecture.get("transactions").is_none());
    assert_eq!(document["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn fichier_absent_ou_commande_mal_formee() {
    let sortie = recon(&["lire-pdf", "fichier-qui-n-existe-pas.pdf"]);
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty());
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("fichier-qui-n-existe-pas.pdf"));
    for arguments in [
        &[][..],
        &["inconnue"],
        &["lire-pdf"],
        &["lire-pdf", "a.pdf", "--delai-ms", "0"],
        &["lire-pdf", "a.pdf", "--delai-ms"],
        &["lire-pdf", "a.pdf", "--memoire-mio", "0"],
        &["lire-pdf", "a.pdf", "--memoire-mio"],
    ] {
        let sortie = recon(arguments);
        assert_eq!(sortie.status.code(), Some(1), "{arguments:?}");
        assert!(String::from_utf8_lossy(&sortie.stderr).contains("recon lire-pdf"), "{arguments:?}");
    }
}

#[test]
fn ouvrier_lance_seul_rend_le_document_de_lecture() {
    // Le sous-processus de lecture écrit le seul document de lecture ; il sort avec 0 même pour un rejet
    let chemin = corpus("image_seule.pdf");
    let sortie = recon(&["ouvrier-pdf", chemin.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(0));
    let document: Value = serde_json::from_slice(&sortie.stdout).unwrap();
    assert_eq!((&document["etat"], &document["motif"]), (&Value::from("rejete"), &Value::from("image")));
}

#[cfg(windows)]
#[test]
fn plafond_memoire_atteint_rejete_sans_transactions() {
    // 1 Mio ne suffit pas au lecteur pour démarrer : le système lui refuse la mémoire, le relevé est rejeté
    let (code, document) = lire("parent_beac.pdf", &["--memoire-mio", "1"]);
    assert_eq!(code, Some(2), "{document}");
    let lecture = &document["lecture"];
    assert_eq!((&lecture["etat"], &lecture["motif"]), (&Value::from("rejete"), &Value::from("memoire")));
    assert!(lecture["message"].as_str().unwrap().contains("1 Mio"), "{lecture}");
    assert!(lecture.get("transactions").is_none());
    assert_eq!(document["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn releve_lu_sous_un_plafond_memoire_donne() {
    let (code, document) = lire("parent_beac.pdf", &["--memoire-mio", "512", "--delai-ms", "30000"]);
    assert_eq!(code, Some(0), "{document}");
    assert_eq!(document["lecture"]["etat"], "lu");
    // Limites appliquées et mesures de l'exécution, pour régler les seuils sur des relevés réels
    let supervision = &document["supervision"];
    assert_eq!(
        (&supervision["delai_ms"], &supervision["memoire_max_octets"]),
        (&Value::from(30_000), &Value::from(512_u64 << 20))
    );
    assert!(supervision["duree_ms"].as_u64().unwrap() < 30_000, "{supervision}");
    let pic = supervision["memoire_pic_octets"].as_u64().unwrap();
    assert!(pic > 0 && pic < 512 << 20, "{supervision}");
}

#[test]
fn argument_non_unicode_refuse_proprement() {
    use std::os::windows::ffi::OsStringExt;
    // Windows admet un nom de fichier portant une demi-paire UTF-16 isolée : la commande le refuse, sans s'effondrer
    let fichier = std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x62, 0x2E, 0x70, 0x64, 0x66]);
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).arg("lire-pdf").arg(fichier).output().unwrap();
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty());
    let erreur = String::from_utf8_lossy(&sortie.stderr);
    assert!(erreur.starts_with("recon : argument 2 illisible"), "{erreur}");
}

#[test]
fn piece_qui_n_est_pas_un_fichier_ordinaire_refusee() {
    let dossier = std::env::temp_dir();
    let sortie = recon(&["lire-pdf", dossier.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty());
    let erreur = String::from_utf8_lossy(&sortie.stderr);
    assert!(erreur.contains("n'est pas un fichier ordinaire"), "{erreur}");
}
