//! `recon lire-pdf --base` et `recon journal verifier` sur le vrai binaire : la pièce, la lecture, l'anomalie et la
//! ligne de journal sont rangées ensemble ; rejouer la même pièce avec le même résultat n'écrit rien ; un
//! changement d'état est toujours tracé.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rc_store::Depot;
use serde_json::{json, Value};

fn corpus(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf").join(nom)
}

/// Fichier neuf dans le dossier temporaire, propre à ce test.
fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-base-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé")
}

/// Lance `recon lire-pdf <pièce> --base <base> <options>` ; rend le code de sortie et le document.
fn lire(piece: &Path, base: &Path, options: &[&str]) -> (Option<i32>, Value) {
    let mut arguments = vec!["lire-pdf", piece.to_str().unwrap(), "--base", base.to_str().unwrap()];
    arguments.extend(options);
    let sortie = recon(&arguments);
    let document = serde_json::from_slice(&sortie.stdout)
        .unwrap_or_else(|e| panic!("document attendu ({e}) : {}", String::from_utf8_lossy(&sortie.stderr)));
    (sortie.status.code(), document)
}

/// `recon journal verifier` : code de sortie et document entier.
fn verifier_en_entier(base: &Path) -> (Option<i32>, Value) {
    let sortie = recon(&["journal", "verifier", "--base", base.to_str().unwrap()]);
    (sortie.status.code(), serde_json::from_slice(&sortie.stdout).unwrap())
}

/// `recon journal verifier` : code de sortie et état de la chaîne seule.
fn verifier(base: &Path) -> (Option<i32>, Value) {
    let (code, document) = verifier_en_entier(base);
    let chaine = json!({
        "valide": document["valide"],
        "nombre": document["nombre"],
        "premiere_ligne_fausse": document["premiere_ligne_fausse"],
    });
    (code, chaine)
}

/// Nombres de pièces, de lectures, d'anomalies et de lignes de journal.
fn comptes(base: &Path) -> (u64, u64, u64, u64) {
    let etat = Depot::ouvrir(base).unwrap().compter().unwrap();
    (etat.pieces, etat.lectures, etat.anomalies, etat.evenements)
}

#[test]
fn releve_lu_range_puis_rejoue_sans_effet() {
    let base = temporaire("lu.sqlite");
    let piece = corpus("parent_beac.pdf");
    let (code, document) = lire(&piece, &base, &[]);
    assert_eq!(code, Some(0), "{document}");
    assert_eq!(document["enregistrement"], json!({ "etat": "nouveau", "lecture_id": 1, "audit_seq": 1 }));
    for _ in 0..2 {
        let (code, document) = lire(&piece, &base, &[]);
        assert_eq!(code, Some(0));
        assert_eq!(document["enregistrement"], json!({ "etat": "deja_enregistre", "lecture_id": 1, "audit_seq": 1 }));
        assert_eq!(document["lecture"]["etat"], "lu", "le document de lecture reste rendu en entier");
    }
    assert_eq!(comptes(&base), (1, 1, 0, 1));
    // La pièce rangée est la pièce lue, octet pour octet
    let rangee = Depot::ouvrir(&base).unwrap().contenu_piece(document_sha256(&piece).as_str()).unwrap().unwrap();
    assert_eq!(rangee, std::fs::read(&piece).unwrap());
    assert_eq!(verifier(&base), (Some(0), json!({ "valide": true, "nombre": 1, "premiere_ligne_fausse": null })));
    std::fs::remove_file(&base).unwrap();
}

fn document_sha256(piece: &Path) -> String {
    let sortie = recon(&["lire-pdf", piece.to_str().unwrap()]);
    let document: Value = serde_json::from_slice(&sortie.stdout).unwrap();
    document["sha256"].as_str().unwrap().to_owned()
}

#[test]
fn rejet_image_range_avec_son_anomalie_une_seule_fois() {
    let base = temporaire("image.sqlite");
    let (code, document) = lire(&corpus("mixte.pdf"), &base, &[]);
    assert_eq!(code, Some(2), "{document}");
    assert_eq!(document["enregistrement"]["etat"], "nouveau");
    let (code, document) = lire(&corpus("mixte.pdf"), &base, &[]);
    assert_eq!(code, Some(2));
    assert_eq!(document["enregistrement"]["etat"], "deja_enregistre");
    assert_eq!(comptes(&base), (1, 1, 1, 1));
    let anomalies = Depot::ouvrir(&base).unwrap().anomalies_de(1).unwrap();
    assert_eq!(anomalies[0].type_anomalie, "PDF_IMAGE");
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn rejet_memoire_puis_lecture_puis_rejet_chaque_changement_est_trace() {
    let base = temporaire("memoire.sqlite");
    let piece = corpus("parent_beac.pdf");
    let etats = |options: &[&str]| {
        let (code, document) = lire(&piece, &base, options);
        let motif = document["lecture"]["motif"].as_str().unwrap_or("").to_owned();
        (code, motif, document["enregistrement"].clone())
    };
    let nouveau = |numero: u64| json!({ "etat": "nouveau", "lecture_id": numero, "audit_seq": numero });
    assert_eq!(etats(&["--memoire-mio", "1"]), (Some(2), "memoire".to_owned(), nouveau(1)));
    // Même rejet, même plafond : rien de plus
    let deja = json!({ "etat": "deja_enregistre", "lecture_id": 1, "audit_seq": 1 });
    assert_eq!(etats(&["--memoire-mio", "1"]), (Some(2), "memoire".to_owned(), deja));
    // La lecture réussit sous le plafond par défaut, puis le rejet revient : deux changements, deux lignes
    assert_eq!(etats(&[]), (Some(0), String::new(), nouveau(2)));
    assert_eq!(etats(&["--memoire-mio", "1"]), (Some(2), "memoire".to_owned(), nouveau(3)));
    // Délai dépassé : autre motif ; puis le même motif sous un autre délai est un autre fait
    assert_eq!(etats(&["--delai-ms", "1"]), (Some(2), "delai".to_owned(), nouveau(4)));
    assert_eq!(etats(&["--delai-ms", "2"]), (Some(2), "delai".to_owned(), nouveau(5)));
    assert_eq!(comptes(&base), (1, 5, 0, 5));
    assert_eq!(verifier(&base).1["valide"], true);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn base_refusee_rien_n_est_lu_ni_rendu() {
    let etrangere = temporaire("etrangere.txt");
    std::fs::write(&etrangere, "ceci n'est pas une base").unwrap();
    let piece = corpus("parent_beac.pdf");
    let sortie = recon(&["lire-pdf", piece.to_str().unwrap(), "--base", etrangere.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty(), "aucun document sans enregistrement");
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("base"));
    assert_eq!(std::fs::read(&etrangere).unwrap(), b"ceci n'est pas une base");
    std::fs::remove_file(&etrangere).unwrap();
}

#[test]
fn journal_falsifie_signale_par_le_code_de_sortie() {
    let base = temporaire("falsifie.sqlite");
    lire(&corpus("parent_beac.pdf"), &base, &[]);
    lire(&corpus("mixte.pdf"), &base, &[]);
    let directe = rusqlite::Connection::open(&base).unwrap();
    directe.execute_batch("DROP TRIGGER audit_events_no_update").unwrap();
    directe.execute("UPDATE audit_events SET actor = 'autre' WHERE seq = 1", []).unwrap();
    drop(directe);
    assert_eq!(verifier(&base), (Some(2), json!({ "valide": false, "nombre": 2, "premiere_ligne_fausse": 1 })));
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn verification_d_une_base_absente_refusee_sans_la_creer() {
    let absente = temporaire("absente.sqlite");
    let sortie = recon(&["journal", "verifier", "--base", absente.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty());
    assert!(!absente.exists());
}

#[test]
fn piece_trop_grande_tracee_par_son_empreinte_sans_son_contenu() {
    let base = temporaire("grande.sqlite");
    let grande = temporaire("grande.pdf");
    let fichier = std::fs::File::create(&grande).unwrap();
    fichier.set_len((64 << 20) + 1).unwrap();
    drop(fichier);
    let (code, document) = lire(&grande, &base, &[]);
    assert_eq!(code, Some(2), "{document}");
    assert_eq!(document["lecture"]["motif"], "illisible");
    let sha256 = document["sha256"].as_str().unwrap().to_owned();
    assert_eq!(sha256.len(), 64);
    assert_eq!(document["enregistrement"]["etat"], "nouveau");
    assert_eq!(comptes(&base), (1, 1, 0, 1));
    assert_eq!(Depot::ouvrir(&base).unwrap().contenu_piece(&sha256).unwrap(), None);
    std::fs::remove_file(&grande).unwrap();
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn plusieurs_recon_en_meme_temps_sur_une_base() {
    let base = temporaire("ensemble.sqlite");
    // 7 processus lancés ensemble sur une base qui n'existe pas encore ; deux présentent la même pièce
    let noms = ["parent_beac.pdf", "enfant_crct.pdf", "image_seule.pdf", "mixte.pdf", "chiffre.pdf", "non_pdf.pdf"];
    let enfants: Vec<_> = noms
        .iter()
        .chain(&noms[..1])
        .map(|nom| {
            Command::new(env!("CARGO_BIN_EXE_recon"))
                .args(["lire-pdf", corpus(nom).to_str().unwrap(), "--base", base.to_str().unwrap()])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let etats: Vec<String> = enfants
        .into_iter()
        .map(|enfant| {
            let sortie = enfant.wait_with_output().unwrap();
            let document: Value = serde_json::from_slice(&sortie.stdout)
                .unwrap_or_else(|e| panic!("document attendu ({e}) : {}", String::from_utf8_lossy(&sortie.stderr)));
            document["enregistrement"]["etat"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(etats.iter().filter(|etat| *etat == "nouveau").count(), 6, "{etats:?}");
    assert_eq!(etats.iter().filter(|etat| *etat == "deja_enregistre").count(), 1, "{etats:?}");
    let (pieces, lectures, _anomalies, evenements) = comptes(&base);
    assert_eq!((pieces, lectures, evenements), (6, 6, 6));
    assert_eq!(verifier(&base), (Some(0), json!({ "valide": true, "nombre": 6, "premiere_ligne_fausse": null })));
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn etat_de_la_base_nombres_et_tailles() {
    let base = temporaire("etat.sqlite");
    let piece = corpus("parent_beac.pdf");
    assert_eq!(lire(&piece, &base, &[]).0, Some(0));
    let sortie = recon(&["base", "etat", "--base", base.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(0), "{}", String::from_utf8_lossy(&sortie.stderr));
    let document: Value = serde_json::from_slice(&sortie.stdout).unwrap();
    let taille_piece = std::fs::metadata(&piece).unwrap().len();
    let taille_base = std::fs::metadata(&base).unwrap().len();
    assert!(taille_base > taille_piece);
    assert_eq!(
        document,
        json!({
            "mode": "non_declare", "pieces": 1, "lectures": 1, "anomalies": 0, "evenements": 1, "rapprochements": 0, "referentiels_svt": 0,
            "octets_des_pieces": taille_piece, "taille_fichier_octets": taille_base,
        })
    );
    // Une base absente est refusée, pas créée
    let absente = temporaire("etat-absente.sqlite");
    let sortie = recon(&["base", "etat", "--base", absente.to_str().unwrap()]);
    assert_eq!(sortie.status.code(), Some(1));
    assert!(!absente.exists());
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn base_en_memoire_refusee_rien_n_est_dit_range() {
    let sortie = recon(&["lire-pdf", corpus("parent_beac.pdf").to_str().unwrap(), "--base", ":memory:"]);
    assert_eq!(sortie.status.code(), Some(1));
    assert!(sortie.stdout.is_empty());
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("n'est pas un fichier"));
}

#[test]
fn verifier_et_compter_ne_modifient_pas_la_base() {
    let base = temporaire("intacte.sqlite");
    assert_eq!(lire(&corpus("parent_beac.pdf"), &base, &[]).0, Some(0));
    let directe = rusqlite::Connection::open(&base).unwrap();
    directe.execute_batch("DROP TRIGGER lectures_no_update").unwrap();
    drop(directe);
    let avant = std::fs::read(&base).unwrap();
    for commande in [["journal", "verifier"], ["base", "etat"]] {
        let sortie = recon(&[commande[0], commande[1], "--base", base.to_str().unwrap()]);
        assert!(!sortie.stdout.is_empty(), "{}", String::from_utf8_lossy(&sortie.stderr));
        assert_eq!(std::fs::read(&base).unwrap(), avant, "{commande:?}");
    }
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn base_vide_refusee_par_la_verification_et_laissee_vide() {
    let vide = temporaire("vide.sqlite");
    std::fs::write(&vide, b"").unwrap();
    for commande in [["journal", "verifier"], ["base", "etat"]] {
        let sortie = recon(&[commande[0], commande[1], "--base", vide.to_str().unwrap()]);
        assert_eq!(sortie.status.code(), Some(1), "{commande:?}");
        assert!(sortie.stdout.is_empty());
        assert!(String::from_utf8_lossy(&sortie.stderr).contains("fichier vide"));
    }
    assert_eq!(std::fs::metadata(&vide).unwrap().len(), 0);
    std::fs::remove_file(&vide).unwrap();
}

#[test]
fn verification_controle_les_anomalies_contre_le_journal_et_rend_la_tete() {
    let base = temporaire("integrite.sqlite");
    assert_eq!(lire(&corpus("image_seule.pdf"), &base, &[]).0, Some(2));
    let (code, document) = verifier_en_entier(&base);
    assert_eq!(code, Some(0), "{document}");
    assert_eq!(
        (&document["integre"], &document["defauts"], &document["defauts_tus"]),
        (&json!(true), &json!([]), &json!(0))
    );
    assert_eq!(document["tete"]["seq"], 1);
    assert_eq!(document["tete"]["hash"].as_str().unwrap().len(), 64);
    // Anomalie réécrite à la main : la chaîne reste juste, le contrôle le voit, le code de sortie le dit
    let directe = rusqlite::Connection::open(&base).unwrap();
    directe.execute_batch("DROP TRIGGER anomalies_no_update; UPDATE anomalies SET contenu_json = '{}'").unwrap();
    drop(directe);
    let (code, document) = verifier_en_entier(&base);
    assert_eq!(code, Some(2), "{document}");
    assert_eq!((&document["valide"], &document["integre"]), (&json!(true), &json!(false)));
    assert_eq!(
        document["defauts"],
        json!([
            "garde-fou absent ou affaibli : anomalies_no_update",
            "lecture 1 : anomalies différentes de ce que dit sa ligne de journal 1",
        ])
    );
    std::fs::remove_file(&base).unwrap();
}
