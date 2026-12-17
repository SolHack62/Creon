//! `recon journal tete` et `recon journal comparer` sur le vrai binaire : la tête notée hors de la base montre un
//! journal tronqué ou réécrit de façon cohérente, ce que le contrôle de la base seule ne voit pas.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use rc_store::Depot;
use serde_json::{json, Value};

fn temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-tete-{}-{nom}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

fn lire(commande: &str, piece: &str, base: &Path) {
    let piece = Path::new(env!("CARGO_MANIFEST_DIR")).join(piece);
    let (code, _, erreur) = recon(&[commande, piece.to_str().unwrap(), "--base", base.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{erreur}");
}

fn noter(base: &Path, fichier: &Path) -> (Option<i32>, Value, String) {
    recon(&["journal", "tete", "--base", base.to_str().unwrap(), "--vers", fichier.to_str().unwrap()])
}

fn comparer(base: &Path, fichier: &Path) -> (Option<i32>, Value, String) {
    recon(&["journal", "comparer", "--base", base.to_str().unwrap(), "--avec", fichier.to_str().unwrap()])
}

fn lignes(fichier: &Path) -> usize {
    std::fs::read_to_string(fichier).unwrap().lines().count()
}

/// Retire la dernière lecture, ses anomalies, sa pièce et sa ligne de journal, comme le ferait qui écrit dans le
/// fichier de la base, garde-fous retirés.
fn tronquer(base: &Path) {
    let directe = rusqlite::Connection::open(base).unwrap();
    let declencheurs: Vec<String> = directe
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")
        .unwrap()
        .query_map([], |ligne| ligne.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for declencheur in &declencheurs {
        directe.execute_batch(&format!("DROP TRIGGER {declencheur}")).unwrap();
    }
    directe
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             DELETE FROM anomalies WHERE lecture_id = 2;
             DELETE FROM lectures WHERE id = 2;
             DELETE FROM pieces WHERE sha256 NOT IN (SELECT piece_sha256 FROM lectures);
             DELETE FROM audit_events WHERE seq = 2;",
        )
        .unwrap();
}

#[test]
fn tete_notee_puis_journal_tronque_vu_par_la_comparaison_seule() {
    let (base, fichier) = (temporaire("base.sqlite"), temporaire("tetes.txt"));
    lire("lire-pdf", "../rc-ingest/tests/fixtures/pdf/parent_beac.pdf", &base);
    let (code, premiere, erreur) = noter(&base, &fichier);
    assert_eq!((code, &premiere["etat"], &premiere["tetes_notees"]), (Some(0), &json!("notee"), &json!(1)), "{erreur}");
    assert_eq!(premiere["tete"]["seq"], 1);
    // Notée deux fois de suite : une seule ligne
    let (code, rejouee, _) = noter(&base, &fichier);
    assert_eq!((code, &rejouee["etat"], lignes(&fichier)), (Some(0), &json!("deja_notee"), 1));
    // Le journal avance : l'ancienne tête concorde toujours, la nouvelle s'ajoute
    lire("lire-sygma", "tests/fixtures/rapprochement.xlsx", &base);
    let (code, etat, _) = comparer(&base, &fichier);
    assert_eq!((code, &etat["concorde"], &etat["tete"]["seq"]), (Some(0), &json!(true), &json!(2)));
    let (_, seconde, _) = noter(&base, &fichier);
    assert_eq!((&seconde["etat"], &seconde["tetes_notees"], lignes(&fichier)), (&json!("notee"), &json!(2), 2));
    // Dernière lecture retirée avec tout ce qu'elle a écrit : la ligne 2 notée n'est plus dans le journal
    tronquer(&base);
    let (code, etat, _) = comparer(&base, &fichier);
    assert_eq!((code, &etat["concorde"]), (Some(2), &json!(false)));
    assert_eq!(etat["ecarts"][0]["ligne_du_fichier"], 2);
    assert!(etat["ecarts"][0]["cause"].as_str().unwrap().starts_with("ligne de journal absente"), "{etat}");
    // Garde-fous reposés par une ouverture en écriture : la base seule se dit intègre, la comparaison non
    drop(Depot::ouvrir(&base).unwrap());
    let (code, seule, _) = recon(&["journal", "verifier", "--base", base.to_str().unwrap()]);
    assert_eq!((code, &seule["integre"]), (Some(0), &json!(true)), "{seule}");
    let (code, etat, _) = comparer(&base, &fichier);
    assert_eq!((code, &etat["concorde"], &etat["integre"]), (Some(2), &json!(false), &json!(true)));
    assert!(etat["ecarts"][0]["cause"].as_str().unwrap().starts_with("empreinte différente"), "{etat}");
    // Une note ne recouvre pas l'écart : refusée, le fichier reste tel quel
    let (code, refusee, _) = noter(&base, &fichier);
    assert_eq!((code, &refusee["etat"], lignes(&fichier)), (Some(2), &json!("refusee"), 2));
    assert_eq!(refusee["ecarts"].as_array().unwrap().len(), 1);
    std::fs::remove_file(&base).unwrap();
    std::fs::remove_file(&fichier).unwrap();
}

#[test]
fn base_en_defaut_non_notee_et_fichier_inutilisable_refuse() {
    let (base, fichier) = (temporaire("defaut.sqlite"), temporaire("defaut.txt"));
    lire("lire-pdf", "../rc-ingest/tests/fixtures/pdf/parent_beac.pdf", &base);
    // Fichier absent : rien à comparer
    let (code, _, erreur) = comparer(&base, &fichier);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("illisible"), "{erreur}");
    // Le fichier des têtes ne peut pas être la base
    let (code, _, erreur) = noter(&base, &base);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("c'est la base elle-même"), "{erreur}");
    // Ligne qui n'est pas une tête : fichier ni complété ni cru
    std::fs::write(&fichier, "{\"seq\":1,\"hash\":\"court\"}\n").unwrap();
    for (code, _, erreur) in [noter(&base, &fichier), comparer(&base, &fichier)] {
        assert_eq!(code, Some(1));
        assert!(erreur.contains("la ligne 1 n'est pas une tête notée"), "{erreur}");
    }
    assert_eq!(lignes(&fichier), 1);
    std::fs::write(&fichier, "\n").unwrap();
    let (code, _, erreur) = comparer(&base, &fichier);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("aucune tête notée"), "{erreur}");
    std::fs::remove_file(&fichier).unwrap();
    // Base en défaut (garde-fous retirés) : sa tête n'est pas notée, le fichier n'est pas créé
    let directe = rusqlite::Connection::open(&base).unwrap();
    directe.execute_batch("DROP TRIGGER lectures_no_update").unwrap();
    drop(directe);
    let (code, refusee, _) = noter(&base, &fichier);
    assert_eq!((code, &refusee["etat"], &refusee["integre"]), (Some(2), &json!("refusee"), &json!(false)));
    assert!(!fichier.exists());
    // Base absente
    let (code, _, erreur) = noter(&temporaire("absente.sqlite"), &fichier);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("introuvable"), "{erreur}");
    std::fs::remove_file(&base).unwrap();
}
