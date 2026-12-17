//! Écritures simultanées et coupure en cours d'écriture, sur un vrai fichier de base.
//!
//! - Plusieurs connexions écrivent en même temps : chacune attend le verrou, aucune lecture n'est perdue ni
//!   doublée, le journal reste une chaîne sans trou.
//! - Un processus est arrêté de force au milieu d'une transaction déjà en partie écrite sur le disque : à la
//!   réouverture, la base est celle d'avant la transaction.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rc_store::{Acteur, Depot, Enregistrement, Etat, NouvelleLecture, Piece};
use serde_json::json;
use sha2::{Digest, Sha256};

/// Variable qui transforme `aide_transaction_jamais_validee` en processus d'essai.
const VARIABLE: &str = "RC_STORE_ESSAI_COUPURE";

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn base_temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("rc-store-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn enregistrer(depot: &mut Depot, contenu: &[u8]) -> Enregistrement {
    let empreinte = sha256(contenu);
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom: "piece.pdf" };
    let resultat = json!({ "etat": "lu" });
    let lecture =
        NouvelleLecture { piece, format: "pdf", etat: Etat::Lu, motif: None, resultat: &resultat, anomalies: &[] };
    depot.enregistrer_lecture(&Acteur::systeme(), &lecture).unwrap()
}

fn comptes(chemin: &Path) -> (u64, u64, u64) {
    let etat = Depot::ouvrir(chemin).unwrap().compter().unwrap();
    (etat.pieces, etat.lectures, etat.evenements)
}

#[test]
fn ecritures_simultanees_aucune_perdue_aucune_doublee() {
    let chemin = base_temporaire("simultanees");
    // 8 fils, chacun avec sa connexion ; 6 pièces distinctes, dont deux présentées par deux fils à la fois
    let fils: Vec<_> = (0..8_u8)
        .map(|rang| {
            let chemin = chemin.clone();
            std::thread::spawn(move || {
                let mut depot = Depot::ouvrir(&chemin).unwrap();
                enregistrer(&mut depot, format!("piece {}", rang % 6).as_bytes())
            })
        })
        .collect();
    let issues: Vec<Enregistrement> = fils.into_iter().map(|fil| fil.join().unwrap()).collect();
    let nouveaux = issues.iter().filter(|issue| matches!(issue, Enregistrement::Nouveau { .. })).count();
    assert_eq!(nouveaux, 6, "{issues:?}");
    assert_eq!(comptes(&chemin), (6, 6, 6));
    let depot = Depot::ouvrir(&chemin).unwrap();
    let etat = depot.verifier_journal().unwrap();
    assert_eq!((etat.valide, etat.nombre), (true, 6));
    let numeros: Vec<i64> = depot.evenements().unwrap().iter().map(|evenement| evenement.seq).collect();
    assert_eq!(numeros, vec![1, 2, 3, 4, 5, 6]);
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}

/// N'est un essai que lancé par `coupure_en_cours_d_ecriture_la_base_revient_a_l_etat_valide` : ouvre une
/// transaction, écrit assez pour que SQLite touche le fichier, le dit, puis attend d'être arrêté.
#[test]
fn aide_transaction_jamais_validee() {
    let Ok(chemin) = std::env::var(VARIABLE) else { return };
    let connexion = rusqlite::Connection::open(chemin).unwrap();
    // Cache d'une page : les pages modifiées partent tout de suite dans le fichier, sous la garde du journal
    connexion.execute_batch("PRAGMA cache_size = 1; BEGIN IMMEDIATE;").unwrap();
    let contenu = vec![7_u8; 4 << 20];
    connexion
        .execute(
            "INSERT INTO pieces (sha256, taille, contenu, nom_initial, recue_utc) VALUES (?1, ?2, ?3, 'coupee.pdf', 'x')",
            rusqlite::params![sha256(&contenu), contenu.len() as i64, contenu],
        )
        .unwrap();
    connexion
        .execute(
            "INSERT INTO audit_events VALUES (2, 'x', 'system', 'system', 'piece.lecture', 'piece', 'x', '{}', 'x', 'y')",
            [],
        )
        .unwrap();
    println!("ecrit");
    std::thread::sleep(std::time::Duration::from_secs(120));
}

#[test]
fn coupure_en_cours_d_ecriture_la_base_revient_a_l_etat_valide() {
    let chemin = base_temporaire("coupure");
    enregistrer(&mut Depot::ouvrir(&chemin).unwrap(), b"piece validee avant la coupure");
    let taille_avant = std::fs::metadata(&chemin).unwrap().len();

    let mut enfant = Command::new(std::env::current_exe().unwrap())
        .args(["aide_transaction_jamais_validee", "--exact", "--nocapture", "--test-threads", "1"])
        .env(VARIABLE, &chemin)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lignes = BufReader::new(enfant.stdout.take().unwrap()).lines();
    let pret = lignes.by_ref().map_while(Result::ok).any(|ligne| ligne.contains("ecrit"));
    assert!(pret, "le processus d'essai n'a pas atteint l'écriture");
    // La transaction a bien touché le disque : fichier grossi, journal de retour arrière présent
    let journal_de_retour = PathBuf::from(format!("{}-journal", chemin.display()));
    assert!(std::fs::metadata(&chemin).unwrap().len() > taille_avant + (1 << 20));
    assert!(journal_de_retour.exists());
    enfant.kill().unwrap();
    enfant.wait().unwrap();

    // Réouverture : la transaction coupée est défaite, rien d'elle ne reste
    let mut depot = Depot::ouvrir(&chemin).unwrap();
    let etat = depot.compter().unwrap();
    assert_eq!((etat.pieces, etat.lectures, etat.evenements), (1, 1, 1));
    assert!(depot.verifier_journal().unwrap().valide);
    // Et la base reprend son service au numéro suivant
    assert_eq!(enregistrer(&mut depot, b"piece d'apres"), Enregistrement::Nouveau { lecture_id: 2, audit_seq: 2 });
    drop(depot);
    assert!(!journal_de_retour.exists());
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn taille_des_pieces_rangees_comptee() {
    let mut depot = Depot::en_memoire().unwrap();
    assert_eq!(depot.compter().unwrap().octets_des_pieces, 0);
    enregistrer(&mut depot, &[1_u8; 1000]);
    enregistrer(&mut depot, &[2_u8; 234]);
    assert_eq!(depot.compter().unwrap().octets_des_pieces, 1234);
}
