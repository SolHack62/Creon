//! Marqueur démonstration ou production de la base (schéma version 4) : déclaré une fois, tracé au journal,
//! jamais changé ; une base à la version 3 est portée à la version 4 sans mode déclaré.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use rc_store::{Acteur, Depot, Enregistrement, ErreurStore, Etat, Mode, ModeDeclare, NouvelleLecture, Piece};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn base_temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("rc-store-instance-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

const OPERATRICE: Acteur<'static> = Acteur { nom: "a.mbarga", role: "operateur" };

/// Lecture réussie de `contenu`, faite par `acteur`.
fn lire(depot: &mut Depot, acteur: &Acteur<'_>, contenu: &[u8]) -> Result<Enregistrement, ErreurStore> {
    let empreinte: String = Sha256::digest(contenu).iter().map(|octet| format!("{octet:02x}")).collect();
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom: "piece.pdf" };
    let resultat = json!({ "etat": "lu" });
    let lecture =
        NouvelleLecture { piece, format: "pdf", etat: Etat::Lu, motif: None, resultat: &resultat, anomalies: &[] };
    depot.enregistrer_lecture(acteur, &lecture)
}

fn charge(depot: &Depot, rang: usize) -> Value {
    serde_json::from_str(&depot.evenements().unwrap()[rang].payload_json).unwrap()
}

#[test]
fn une_base_neuve_n_a_pas_de_mode_declare() {
    let depot = Depot::en_memoire().unwrap();
    assert_eq!(depot.mode().unwrap(), None);
    assert!(depot.evenements().unwrap().is_empty(), "créer la base ne déclare rien");
}

#[test]
fn les_codes_du_mode_sont_ceux_ecrits_en_base() {
    assert_eq!(Mode::Demo.code(), "demo");
    assert_eq!(Mode::Production.code(), "production");
    assert_eq!(Mode::depuis_code("demo"), Some(Mode::Demo));
    assert_eq!(Mode::depuis_code("production"), Some(Mode::Production));
    for inconnu in ["", "Demo", "PRODUCTION", "prod", "test", " demo"] {
        assert_eq!(Mode::depuis_code(inconnu), None, "{inconnu:?}");
    }
}

#[test]
fn declarer_le_mode_ecrit_une_ligne_de_journal_avec_son_auteur() {
    let mut depot = Depot::en_memoire().unwrap();
    assert_eq!(depot.declarer_mode(&OPERATRICE, Mode::Production).unwrap(), ModeDeclare::Nouveau { audit_seq: 1 });
    assert_eq!(depot.mode().unwrap(), Some(Mode::Production));
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements.len(), 1);
    assert_eq!(evenements[0].action, "base.mode_declare");
    assert_eq!(evenements[0].object_type, "base");
    assert_eq!(evenements[0].object_id, "instance");
    assert_eq!((evenements[0].actor.as_str(), evenements[0].role.as_str()), ("a.mbarga", "operateur"));
    assert_eq!(charge(&depot, 0), json!({ "mode": "production" }));
    assert!(depot.verifier_integrite().unwrap().integre());
}

#[test]
fn declarer_de_nouveau_le_meme_mode_n_ecrit_rien() {
    let mut depot = Depot::en_memoire().unwrap();
    depot.declarer_mode(&Acteur::systeme(), Mode::Demo).unwrap();
    assert_eq!(depot.declarer_mode(&OPERATRICE, Mode::Demo).unwrap(), ModeDeclare::DejaDeclare { audit_seq: 1 });
    assert_eq!(depot.evenements().unwrap().len(), 1);
}

#[test]
fn un_autre_mode_est_refuse_sans_rien_ecrire() {
    let mut depot = Depot::en_memoire().unwrap();
    depot.declarer_mode(&Acteur::systeme(), Mode::Demo).unwrap();
    let erreur = depot.declarer_mode(&OPERATRICE, Mode::Production).unwrap_err();
    assert!(
        matches!(erreur, ErreurStore::ModeEnConflit { en_place: Mode::Demo, demande: Mode::Production }),
        "{erreur:?}"
    );
    let message = erreur.to_string();
    assert!(message.contains("démonstration") && message.contains("production"), "{message}");
    assert_eq!(depot.mode().unwrap(), Some(Mode::Demo));
    assert_eq!(depot.evenements().unwrap().len(), 1);
}

#[test]
fn le_mode_range_ne_se_modifie_ni_ne_se_double() {
    let chemin = base_temporaire("ajout-seul");
    Depot::ouvrir(&chemin).unwrap().declarer_mode(&Acteur::systeme(), Mode::Demo).unwrap();
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    assert!(directe.execute("UPDATE instance SET mode = 'production'", []).is_err());
    assert!(directe.execute("DELETE FROM instance", []).is_err());
    let second = "INSERT INTO instance (id, mode, declare_utc, audit_seq) VALUES (2, 'production', 'x', 1)";
    assert!(directe.execute(second, []).is_err(), "une seule ligne de mode");
    let remplace =
        "INSERT OR REPLACE INTO instance (id, mode, declare_utc, audit_seq) VALUES (1, 'production', 'x', 1)";
    assert!(directe.execute(remplace, []).is_err());
    drop(directe);
    assert_eq!(Depot::ouvrir_en_lecture(&chemin).unwrap().mode().unwrap(), Some(Mode::Demo));
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn le_controle_voit_un_mode_change_ou_une_declaration_sans_mode() {
    let chemin = base_temporaire("falsifie");
    Depot::ouvrir(&chemin).unwrap().declarer_mode(&Acteur::systeme(), Mode::Demo).unwrap();
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe.execute_batch("DROP TRIGGER instance_no_update; UPDATE instance SET mode = 'production';").unwrap();
    drop(directe);
    let etat = Depot::ouvrir_en_lecture(&chemin).unwrap().verifier_integrite().unwrap();
    assert!(!etat.integre());
    assert!(etat.defauts.iter().any(|defaut| defaut.contains("garde-fou absent ou affaibli : instance_no_update")));
    assert!(
        etat.defauts.iter().any(|defaut| defaut == "mode de l'instance : sans sa ligne de journal 1, ou différent"),
        "{:?}",
        etat.defauts
    );
    std::fs::remove_file(&chemin).unwrap();

    let mut depot = Depot::en_memoire().unwrap();
    depot.journaliser(&Acteur::systeme(), "base.mode_declare", "base", "instance", &json!({ "mode": "demo" })).unwrap();
    let etat = depot.verifier_integrite().unwrap();
    assert_eq!(etat.defauts, vec!["ligne de journal 1 : mode de l'instance absent".to_owned()]);
}

#[test]
fn une_base_a_la_version_3_est_portee_a_la_version_4_sans_mode_declare() {
    let chemin = base_temporaire("migration-v3");
    Depot::ouvrir(&chemin).unwrap().journaliser(&Acteur::systeme(), "essai", "base", "x", &json!({})).unwrap();
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe.execute_batch("DROP TABLE instance; PRAGMA user_version = 3;").unwrap();
    drop(directe);
    let erreur = Depot::ouvrir_en_lecture(&chemin).err().unwrap();
    assert!(erreur.to_string().contains("version de schéma 3"), "{erreur}");
    let mut depot = Depot::ouvrir(&chemin).unwrap();
    assert_eq!(depot.evenements().unwrap()[1].action, "base.schema_migre");
    assert_eq!(charge(&depot, 1), json!({ "de": 3, "a": 4, "declencheurs_reposes": [] }));
    assert_eq!(depot.mode().unwrap(), None);
    depot.declarer_mode(&OPERATRICE, Mode::Demo).unwrap();
    assert!(depot.verifier_integrite().unwrap().integre());
    drop(depot);
    let relue = Depot::ouvrir_en_lecture(&chemin).unwrap();
    assert_eq!(relue.mode().unwrap(), Some(Mode::Demo));
    assert_eq!(relue.evenements().unwrap().len(), 3);
    drop(relue);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn en_production_un_acte_signe_system_est_refuse_dans_sa_transaction() {
    let mut depot = Depot::en_memoire().unwrap();
    depot.declarer_mode(&OPERATRICE, Mode::Production).unwrap();
    let erreur = lire(&mut depot, &Acteur::systeme(), b"piece").unwrap_err();
    assert!(matches!(erreur, ErreurStore::AuteurRequis), "{erreur:?}");
    let erreur = depot.journaliser(&Acteur::systeme(), "essai", "base", "x", &json!({})).unwrap_err();
    assert!(matches!(erreur, ErreurStore::AuteurRequis), "{erreur:?}");
    assert_eq!(depot.evenements().unwrap().len(), 1, "rien n'est écrit");
    assert!(matches!(lire(&mut depot, &OPERATRICE, b"piece"), Ok(Enregistrement::Nouveau { .. })));
}

#[test]
fn course_un_mode_declare_apres_la_verification_est_vu_par_l_ecriture() {
    // A ouvre une base sans mode ; B la déclare en production ; A écrit ensuite
    let chemin = base_temporaire("course");
    let mut a = Depot::ouvrir(&chemin).unwrap();
    assert_eq!(a.mode().unwrap(), None);
    Depot::ouvrir(&chemin).unwrap().declarer_mode(&OPERATRICE, Mode::Production).unwrap();
    let erreur = lire(&mut a, &Acteur::systeme(), b"piece").unwrap_err();
    assert!(matches!(erreur, ErreurStore::AuteurRequis), "{erreur:?}");
    // A attendait la démonstration : l'écriture est refusée, même avec un auteur
    a.attendre_mode(Some(Mode::Demo));
    let erreur = lire(&mut a, &OPERATRICE, b"piece").unwrap_err();
    assert!(
        matches!(erreur, ErreurStore::ModeEnConflit { en_place: Mode::Production, demande: Mode::Demo }),
        "{erreur:?}"
    );
    a.attendre_mode(Some(Mode::Production));
    assert!(lire(&mut a, &OPERATRICE, b"piece").is_ok());
    drop(a);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn le_mode_ne_se_declare_qu_a_la_naissance_de_la_base() {
    let mut depot = Depot::en_memoire().unwrap();
    assert!(depot.peut_declarer_mode().unwrap());
    // Un acte du produit sans fait métier (ici une ligne seule) ne compte pas
    depot.journaliser(&Acteur::systeme(), "essai", "base", "x", &json!({})).unwrap();
    assert!(depot.peut_declarer_mode().unwrap());
    lire(&mut depot, &Acteur::systeme(), b"piece").unwrap();
    assert!(!depot.peut_declarer_mode().unwrap());
    for mode in [Mode::Demo, Mode::Production] {
        let erreur = depot.declarer_mode(&OPERATRICE, mode).unwrap_err();
        assert!(matches!(erreur, ErreurStore::ModeTardif), "{erreur:?}");
    }
    assert_eq!(depot.mode().unwrap(), None);
    assert_eq!(depot.evenements().unwrap().len(), 2);
}

#[test]
fn le_controle_voit_un_acte_avant_la_declaration_ou_signe_system_apres() {
    // Déclaration forgée : ligne de journal écrite seule, puis mode rangé à la main, après une lecture
    let chemin = base_temporaire("forge");
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        lire(&mut depot, &Acteur::systeme(), b"avant").unwrap();
        depot
            .journaliser(&OPERATRICE, "base.mode_declare", "base", "instance", &json!({ "mode": "production" }))
            .unwrap();
        lire(&mut depot, &Acteur::systeme(), b"apres").unwrap();
    }
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe
        .execute_batch(
            "INSERT INTO instance (id, mode, declare_utc, audit_seq)
             SELECT 1, 'production', ts_utc, seq FROM audit_events WHERE seq = 2",
        )
        .unwrap();
    drop(directe);
    let etat = Depot::ouvrir_en_lecture(&chemin).unwrap().verifier_integrite().unwrap();
    assert_eq!(
        etat.defauts,
        vec![
            "ligne de journal 1 : acte antérieur à la déclaration du mode (ligne 2)".to_owned(),
            "ligne de journal 3 : acte signé system dans une base en production".to_owned(),
        ]
    );
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn une_base_tenue_par_un_autre_processus_se_dit_occupee() {
    let chemin = base_temporaire("occupee");
    let mut depot = Depot::ouvrir(&chemin).unwrap();
    let autre = rusqlite::Connection::open(&chemin).unwrap();
    autre.execute_batch("BEGIN IMMEDIATE").unwrap();
    let erreur = depot.declarer_mode(&OPERATRICE, Mode::Demo).unwrap_err();
    assert!(erreur.base_occupee(), "{erreur:?}");
    assert!(!ErreurStore::ModeTardif.base_occupee());
    autre.execute_batch("ROLLBACK").unwrap();
    drop(autre);
    assert!(depot.declarer_mode(&OPERATRICE, Mode::Demo).is_ok());
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}
