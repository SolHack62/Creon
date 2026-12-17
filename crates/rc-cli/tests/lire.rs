//! `recon lire` sur le vrai binaire : format reconnu aux premiers octets de la pièce, jamais à son extension ; relevé
//! PDF et classeur SYGMA lus comme par `lire-pdf` et `lire-sygma` ; attendus en CSV générique rangés puis rapprochés
//! comme un export SYGMA ; image, faux classeur HTML et pièce inconnue refusés sans rien écrire.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const AU: &str = "20/03/2026";

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn releve(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-lire-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

fn chemin(piece: &Path) -> &str {
    piece.to_str().unwrap()
}

/// Document sans le bloc `supervision`, dont les mesures changent d'une exécution à l'autre.
fn sans_mesures(mut document: Value) -> Value {
    document.as_object_mut().unwrap().remove("supervision");
    document
}

#[test]
fn pdf_et_classeur_reconnus_et_lus_comme_par_les_commandes_dediees() {
    for (piece, dediee, format) in [
        (releve("parent_beac.pdf"), "lire-pdf", "pdf"),
        (releve("image_seule.pdf"), "lire-pdf", "pdf"),
        (fixture("rapprochement.xlsx"), "lire-sygma", "sygma"),
    ] {
        let (code, mut document, erreur) = recon(&["lire", chemin(&piece)]);
        let (code_dedie, attendu, _) = recon(&[dediee, chemin(&piece)]);
        assert_eq!(code, code_dedie, "{erreur}");
        assert_eq!(document["format"], format, "{}", piece.display());
        document.as_object_mut().unwrap().remove("format");
        assert_eq!(sans_mesures(document), sans_mesures(attendu), "{}", piece.display());
    }
}

/// Attendus CSV portant les lignes que la lecture du classeur SYGMA a rangées, dans le même ordre.
fn attendus_du_classeur(lecture: &Value) -> String {
    let champ = |ligne: &Value, nom: &str| format!("\"{}\"", ligne[nom].as_str().unwrap().replace('"', "\"\""));
    let mut texte = String::from("Code titre;Date règlement;Montant cash;BIC SVT;Code SYGMA SVT\r\n");
    for ligne in lecture["lignes"].as_array().unwrap() {
        let champs: Vec<String> = ["code_titre", "date_reglement", "montant_cash", "bic_svt", "code_sygma_svt"]
            .iter()
            .map(|nom| champ(ligne, nom))
            .collect();
        texte.push_str(&champs.join(";"));
        texte.push_str("\r\n");
    }
    texte
}

#[test]
fn attendus_csv_ranges_puis_rapproches_comme_l_export_sygma() {
    let base = temporaire("attendus.sqlite");
    let b = chemin(&base);
    let (_, sygma, _) = recon(&["lire", chemin(&fixture("rapprochement.xlsx")), "--base", b]);
    let (_, pdf, _) = recon(&["lire", chemin(&releve("parent_beac.pdf")), "--base", b]);
    let csv = temporaire("attendus.csv");
    std::fs::write(&csv, attendus_du_classeur(&sygma["lecture"])).unwrap();
    let (code, lu, erreur) = recon(&["lire", chemin(&csv), "--base", b]);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!((&lu["format"], &lu["lecture"]["etat"]), (&Value::from("attendus"), &Value::from("lu")));
    assert_eq!(lu["enregistrement"]["etat"], "nouveau", "{lu}");
    let nb = sygma["lecture"]["lignes"].as_array().unwrap().len();
    assert_eq!(lu["lecture"]["lignes"].as_array().unwrap().len(), nb);

    let rapprocher = |export: &Value| {
        let sha = export["sha256"].as_str().unwrap();
        let releve = pdf["sha256"].as_str().unwrap();
        recon(&["rapprocher", "--base", b, "--export", sha, "--releve", releve, "--au", AU])
    };
    let (code_sygma, par_sygma, _) = rapprocher(&sygma);
    let (code_csv, par_csv, erreur) = rapprocher(&lu);
    assert_eq!(code_csv, code_sygma, "{erreur}");
    for champ in ["etat", "date_reference", "resume", "feuilles_bloquees", "svt_inconnus"] {
        assert_eq!(par_csv[champ], par_sygma[champ], "{champ}");
    }
    let projetees = |document: &Value| -> Vec<Value> {
        document["lignes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|ligne| {
                let champs = ["code_titre", "montant_cash", "reconcilie", "nrt", "ecart", "regle", "severite"];
                Value::from(champs.iter().map(|champ| ligne[*champ].clone()).collect::<Vec<_>>())
            })
            .collect()
    };
    assert_eq!(projetees(&par_csv), projetees(&par_sygma));
    // Les anomalies de lecture du classeur (statut, montant) n'existent pas pour les attendus : les autres sont les mêmes
    let de_lecture: Vec<&Value> = sygma["lecture"]["anomalies"].as_array().unwrap().iter().collect();
    let sans_lecture = |document: &Value| -> Vec<Value> {
        document["anomalies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|anomalie| {
                !de_lecture.iter().any(|lue| {
                    lue["type_anomalie"] == anomalie["type_anomalie"] && lue["code_titre"] == anomalie["code_titre"]
                })
            })
            .cloned()
            .collect()
    };
    assert_eq!(sans_lecture(&par_csv), sans_lecture(&par_sygma));
    assert_eq!(par_csv["anomalies"].as_array().unwrap().len(), sans_lecture(&par_sygma).len());
    for fichier in [&base, &csv] {
        std::fs::remove_file(fichier).unwrap();
    }
}

#[test]
fn attendus_csv_rejetes_avec_leur_cause_et_ranges_comme_rejet() {
    let base = temporaire("rejet.sqlite");
    let csv = temporaire("rejet.csv");
    std::fs::write(&csv, "code_titre;date_reglement;montant_cash;bic_svt;code_sygma_svt\nCM1;31/02/2026;1;B;8208\n")
        .unwrap();
    let (code, document, erreur) = recon(&["lire", chemin(&csv), "--base", chemin(&base)]);
    assert_eq!(code, Some(2), "{erreur}");
    assert_eq!((&document["lecture"]["etat"], &document["lecture"]["motif"]), (&"rejete".into(), &"contenu".into()));
    let message = document["lecture"]["message"].as_str().unwrap();
    assert!(message.contains("ligne 2") && message.contains("31/02/2026"), "{message}");
    assert_eq!(document["enregistrement"]["etat"], "nouveau");
    for fichier in [&base, &csv] {
        std::fs::remove_file(fichier).unwrap();
    }
}

#[test]
fn image_faux_classeur_html_et_piece_inconnue_refuses_sans_rien_ecrire() {
    for (nom, octets, cause) in [
        ("scan.pdf", &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], "OCR"),
        ("export.xls", &b"\xef\xbb\xbf  <html><table><tr><td>MATU</td></tr></table></html>"[..], "HTML"),
        ("inconnu.xlsx", &[0_u8, 1, 2, 0, 3][..], "format non reconnu"),
    ] {
        let piece = temporaire(nom);
        std::fs::write(&piece, octets).unwrap();
        let base = temporaire(&format!("{nom}.sqlite"));
        let (code, document, erreur) = recon(&["lire", chemin(&piece), "--base", chemin(&base)]);
        assert_eq!((code, &document), (Some(1), &Value::Null), "{nom} : {erreur}");
        assert!(erreur.contains(cause) && erreur.contains(nom), "{nom} : {erreur}");
        assert!(!base.exists(), "{nom} : base créée");
        std::fs::remove_file(&piece).unwrap();
    }
}

#[test]
fn rapprocher_refuse_un_releve_en_guise_d_export() {
    let base = temporaire("refus.sqlite");
    let (_, pdf, _) = recon(&["lire", chemin(&releve("parent_beac.pdf")), "--base", chemin(&base)]);
    let (code, _, erreur) =
        recon(&["rapprocher", "--base", chemin(&base), "--export", pdf["sha256"].as_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("pièce lue au format pdf, sygma ou attendus attendu"), "{erreur}");
    std::fs::remove_file(&base).unwrap();
}

const PROFIL: &str = "version = 1\ninstitution = \"Banque fictive\"\n\n[attendus.colonnes]\n\
code_titre = \"Réf. titre\"\ndate_reglement = \"Date valeur\"\nmontant_cash = \"Montant\"\nbic_svt = \"BIC\"\n\
code_sygma_svt = \"Compte\"\n";

#[test]
fn profil_d_institution_applique_et_nomme_dans_la_lecture_rangee() {
    let (profil, csv, base) = (temporaire("profil.toml"), temporaire("banque.csv"), temporaire("profil.sqlite"));
    std::fs::write(&profil, PROFIL).unwrap();
    std::fs::write(&csv, "Réf. titre;Date valeur;Montant;BIC;Compte\nCM1100001383;12/03/2026;1500;AFRICMCX;8208\n")
        .unwrap();
    let (code, document, erreur) = recon(&["lire", chemin(&csv), "--profil", chemin(&profil), "--base", chemin(&base)]);
    assert_eq!(code, Some(0), "{erreur}");
    let lecture = &document["lecture"];
    assert_eq!(lecture["lignes"][0]["code_sygma_svt"], "8208");
    assert_eq!(lecture["profil"]["institution"], "Banque fictive");
    assert_eq!(lecture["profil"]["version"], 1);
    assert_eq!(lecture["profil"]["sha256"], rc_rules::sha256_hex(PROFIL.as_bytes()));
    // Sans le profil, la même pièce n'a pas les colonnes canoniques : rejet rangé, autre lecture de la même pièce
    let (code, sans, _) = recon(&["lire", chemin(&csv), "--base", chemin(&base)]);
    assert_eq!((code, &sans["lecture"]["motif"]), (Some(2), &Value::from("contenu")));
    for fichier in [&profil, &csv, &base] {
        std::fs::remove_file(fichier).unwrap();
    }
}

#[test]
fn profil_invalide_ou_hors_attendus_refuse_sans_rien_ecrire() {
    let (profil, faux, csv) = (temporaire("p2.toml"), temporaire("faux.toml"), temporaire("p2.csv"));
    std::fs::write(&profil, PROFIL).unwrap();
    std::fs::write(&faux, "version = 1\ninstitution = \"B\"\n[attendus.colonnes]\nmontant = \"M\"\n").unwrap();
    std::fs::write(&csv, "a;b\n1;2\n").unwrap();
    for (piece, profil, cause) in [
        (releve("parent_beac.pdf"), &profil, "profil"),
        (csv.clone(), &faux, "montant"),
        (csv.clone(), &temporaire("absent.toml"), "profil"),
    ] {
        let base = temporaire("p2.sqlite");
        let (code, document, erreur) =
            recon(&["lire", chemin(&piece), "--profil", chemin(profil), "--base", chemin(&base)]);
        assert_eq!((code, &document), (Some(1), &Value::Null), "{erreur}");
        assert!(erreur.contains(cause) && !erreur.contains("option non reconnue"), "{erreur}");
        assert!(!base.exists());
    }
    for fichier in [&profil, &faux, &csv] {
        std::fs::remove_file(fichier).unwrap();
    }
}

#[test]
fn piece_qui_n_est_pas_un_fichier_ordinaire_refusee_avant_d_etre_ouverte() {
    // Un dossier tient lieu ici de tube ou de périphérique : rien ne doit l'ouvrir pour en lire la tête
    let dossier = std::env::temp_dir().join(format!("recon-lire-{}-dossier", std::process::id()));
    std::fs::create_dir_all(&dossier).unwrap();
    let base = temporaire("dossier.sqlite");
    let (code, document, erreur) = recon(&["lire", chemin(&dossier), "--base", chemin(&base)]);
    assert_eq!((code, &document), (Some(1), &Value::Null), "{erreur}");
    assert!(erreur.contains("fichier ordinaire"), "{erreur}");
    assert!(!base.exists(), "base créée");
    std::fs::remove_dir(&dossier).unwrap();
}
