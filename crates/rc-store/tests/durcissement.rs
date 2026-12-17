//! Durcissements issus de la relecture indépendante de `rc-store` : chaque essai tient un constat fermé.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use rc_store::journal::{canonique, empreinte_evenement, ChampsEvenement};
use rc_store::{Acteur, AnomalieLue, Depot, Enregistrement, Etat, NouvelleLecture, Piece};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn base_temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("rc-store-durci-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

/// Enregistre une lecture réussie de `contenu`, au format et avec le résultat et les anomalies donnés.
fn lire(
    depot: &mut Depot,
    contenu: &[u8],
    format: &str,
    resultat: &Value,
    anomalies: &[AnomalieLue],
) -> Enregistrement {
    let empreinte = sha256(contenu);
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom: "piece.pdf" };
    let lecture = NouvelleLecture { piece, format, etat: Etat::Lu, motif: None, resultat, anomalies };
    depot.enregistrer_lecture(&Acteur::systeme(), &lecture).unwrap()
}

fn anomalie(detail: &str) -> AnomalieLue<'static> {
    AnomalieLue { type_anomalie: "MONTANT_ILLISIBLE".to_owned(), contenu: Cow::Owned(json!({ "detail": detail })) }
}

#[test]
fn chemin_qui_n_est_pas_un_fichier_refuse() {
    // Une base en mémoire ou une adresse `file:` ne garderait rien : refusées, rien n'est créé
    for chemin in [":memory:", "", "file:relecture?mode=memory&cache=shared", "file::memory:"] {
        let erreur = Depot::ouvrir(Path::new(chemin)).err().unwrap_or_else(|| panic!("{chemin} accepté"));
        assert!(erreur.to_string().contains("n'est pas un fichier"), "{erreur}");
    }
}

#[test]
fn nombres_d_un_meme_instant_pendant_une_ecriture() {
    let chemin = base_temporaire("compter");
    drop(Depot::ouvrir(&chemin).unwrap());
    let ecrivain = {
        let chemin = chemin.clone();
        std::thread::spawn(move || {
            let mut depot = Depot::ouvrir(&chemin).unwrap();
            for rang in 0..60_u32 {
                // Une pièce, une lecture, une anomalie et une ligne de journal par transaction
                lire(&mut depot, format!("piece {rang}").as_bytes(), "pdf", &json!({ "etat": "lu" }), &[anomalie("a")]);
            }
        })
    };
    // Qui compte n'écrit pas : ouvert en lecture seule, il n'attend pas le verrou d'écriture que l'écrivain reprend
    // sans cesse
    let lecteur = Depot::ouvrir_en_lecture(&chemin).unwrap();
    while !ecrivain.is_finished() {
        let etat = lecteur.compter().unwrap();
        let nombres = [etat.pieces, etat.lectures, etat.anomalies, etat.evenements];
        assert!(nombres.iter().all(|nombre| *nombre == etat.pieces), "{etat:?}");
    }
    ecrivain.join().unwrap();
    assert_eq!(lecteur.compter().unwrap().lectures, 60);
    drop(lecteur);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn rejeu_avec_d_autres_anomalies_ou_un_autre_format_est_un_fait_nouveau() {
    let mut depot = Depot::en_memoire().unwrap();
    let resultat = json!({ "etat": "lu" });
    let nouveau = |lecture_id, audit_seq| Enregistrement::Nouveau { lecture_id, audit_seq };
    assert_eq!(lire(&mut depot, b"piece", "pdf", &resultat, &[anomalie("a")]), nouveau(1, 1));
    // Même pièce, même résultat, une anomalie de plus : elle n'est pas perdue
    assert_eq!(lire(&mut depot, b"piece", "pdf", &resultat, &[anomalie("a"), anomalie("b")]), nouveau(2, 2));
    assert_eq!(depot.anomalies_de(2).unwrap().len(), 2);
    // Même nombre d'anomalies, un contenu différent
    assert_eq!(lire(&mut depot, b"piece", "pdf", &resultat, &[anomalie("a"), anomalie("c")]), nouveau(3, 3));
    // Autre format
    assert_eq!(lire(&mut depot, b"piece", "sygma", &resultat, &[anomalie("a"), anomalie("c")]), nouveau(4, 4));
    // Tout pareil : rien n'est écrit
    assert_eq!(
        lire(&mut depot, b"piece", "sygma", &resultat, &[anomalie("a"), anomalie("c")]),
        Enregistrement::DejaEnregistre { lecture_id: 4, audit_seq: 4 }
    );
    let etat = depot.compter().unwrap();
    assert_eq!((etat.lectures, etat.anomalies, etat.evenements), (4, 7, 4));
}

#[test]
fn nombre_non_entier_refuse_rien_n_est_ecrit() {
    // Un nombre à virgule, ou un entier hors de 64 bits, ne s'écrit pas comme dans la référence : refusé partout
    // où une empreinte est calculée
    let mut depot = Depot::en_memoire().unwrap();
    let trop_grand: Value = serde_json::from_str("18446744073709551616").unwrap();
    for nombre in [json!(1.5e-7), json!(0.5), trop_grand] {
        let charge = json!({ "mesure": { "valeur": [nombre] } });
        let erreur = depot.journaliser(&Acteur::systeme(), "essai", "objet", "1", &charge).unwrap_err();
        assert!(erreur.to_string().contains("payload.mesure.valeur[0]"), "{erreur}");
        let empreinte = sha256(b"piece");
        let piece = Piece { sha256: &empreinte, taille: 5, contenu: Some(b"piece"), nom: "piece.pdf" };
        let lecture =
            NouvelleLecture { piece, format: "pdf", etat: Etat::Lu, motif: None, resultat: &charge, anomalies: &[] };
        assert!(depot.enregistrer_lecture(&Acteur::systeme(), &lecture).is_err());
        let fautive = [AnomalieLue { type_anomalie: "A".to_owned(), contenu: Cow::Owned(charge.clone()) }];
        let lecture = NouvelleLecture { resultat: &json!({}), anomalies: &fautive, ..lecture };
        assert!(depot.enregistrer_lecture(&Acteur::systeme(), &lecture).is_err());
    }
    let etat = depot.compter().unwrap();
    assert_eq!((etat.pieces, etat.lectures, etat.evenements), (0, 0, 0));
    // Les entiers de 64 bits passent
    let entiers = json!({ "a": u64::MAX, "b": i64::MIN });
    assert_eq!(depot.journaliser(&Acteur::systeme(), "essai", "objet", "1", &entiers).unwrap(), 1);
}

#[test]
fn jeton_masque_apres_un_separateur_de_controle() {
    // Les séparateurs U+001C à U+001F sont des espaces pour la référence : le jeton qui les suit est masqué
    let mut depot = Depot::en_memoire().unwrap();
    let charge = json!({ "note": "bearer\u{1c}tok12345 suite", "autre": "Bearer\u{1f}\u{1e}abc" });
    depot.journaliser(&Acteur::systeme(), "essai", "objet", "1", &charge).unwrap();
    let rangee: Value = serde_json::from_str(&depot.evenements().unwrap()[0].payload_json).unwrap();
    assert_eq!(rangee, json!({ "note": "Bearer [masqué] suite", "autre": "Bearer [masqué]" }));
}

#[test]
fn remplacement_de_ligne_refuse_sur_les_quatre_tables() {
    // `INSERT OR REPLACE` efface la ligne en place sans passer par le garde-fou de suppression : refusé lui aussi
    let chemin = base_temporaire("remplacement");
    let empreinte = sha256(b"piece");
    lire(&mut Depot::ouvrir(&chemin).unwrap(), b"piece", "pdf", &json!({ "etat": "lu" }), &[anomalie("a")]);
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    let essais = [
        "INSERT OR REPLACE INTO anomalies (id, lecture_id, rang, type_anomalie, contenu_json) VALUES (1, 1, 1, 'A', '{}')",
        "INSERT OR REPLACE INTO anomalies (lecture_id, rang, type_anomalie, contenu_json) VALUES (1, 1, 'A', '{}')",
        "INSERT OR REPLACE INTO lectures SELECT id, piece_sha256, format, etat, motif, resultat_sha256, '{}', lue_utc, audit_seq FROM lectures",
        "INSERT OR REPLACE INTO lectures SELECT 9, piece_sha256, format, etat, motif, resultat_sha256, '{}', lue_utc, audit_seq FROM lectures",
        "INSERT OR REPLACE INTO pieces SELECT sha256, 1, x'00', nom_initial, recue_utc FROM pieces",
        "INSERT OR REPLACE INTO audit_events SELECT seq, ts_utc, 'autre', role, action, object_type, object_id, payload_json, prev_hash, hash FROM audit_events",
        "INSERT OR REPLACE INTO audit_events SELECT 9, ts_utc, 'autre', role, action, object_type, object_id, payload_json, prev_hash, hash FROM audit_events",
    ];
    for essai in essais {
        let erreur = directe.execute(essai, []).err().unwrap_or_else(|| panic!("accepté : {essai}"));
        assert!(erreur.to_string().contains("append-only"), "{erreur}");
    }
    drop(directe);
    let depot = Depot::ouvrir(&chemin).unwrap();
    assert_eq!(depot.contenu_piece(&empreinte).unwrap().unwrap(), b"piece");
    assert_eq!(depot.anomalies_de(1).unwrap(), vec![anomalie("a")]);
    assert!(depot.verifier_journal().unwrap().valide);
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn ouverture_en_lecture_seule_n_ecrit_rien() {
    let chemin = base_temporaire("lecture-seule");
    lire(&mut Depot::ouvrir(&chemin).unwrap(), b"piece", "pdf", &json!({ "etat": "lu" }), &[]);
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe.execute_batch("DROP TRIGGER pieces_no_delete").unwrap();
    drop(directe);
    let avant = std::fs::read(&chemin).unwrap();
    let mut depot = Depot::ouvrir_en_lecture(&chemin).unwrap();
    assert!(depot.verifier_journal().unwrap().valide);
    assert_eq!(depot.compter().unwrap().lectures, 1);
    // Aucune écriture n'est possible par cette ouverture
    let empreinte = sha256(b"autre");
    let piece = Piece { sha256: &empreinte, taille: 5, contenu: Some(b"autre"), nom: "autre.pdf" };
    let lecture =
        NouvelleLecture { piece, format: "pdf", etat: Etat::Lu, motif: None, resultat: &json!({}), anomalies: &[] };
    assert!(depot.enregistrer_lecture(&Acteur::systeme(), &lecture).is_err());
    drop(depot);
    // Le fichier est le même, octet pour octet : le garde-fou retiré n'a pas été reposé en silence
    assert_eq!(std::fs::read(&chemin).unwrap(), avant);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn fichier_vide_ou_absent_refuse_en_lecture_seule() {
    // Une base vidée n'est pas une base neuve et juste : elle est refusée, et laissée comme elle est
    let vide = base_temporaire("vide");
    std::fs::write(&vide, b"").unwrap();
    let erreur = Depot::ouvrir_en_lecture(&vide).err().unwrap();
    assert!(erreur.to_string().contains("fichier vide"), "{erreur}");
    assert_eq!(std::fs::metadata(&vide).unwrap().len(), 0);
    std::fs::remove_file(&vide).unwrap();
    let absente = base_temporaire("absente");
    assert!(Depot::ouvrir_en_lecture(&absente).is_err());
    assert!(!absente.exists());
    assert!(Depot::ouvrir_en_lecture(Path::new(":memory:")).is_err());
}

#[test]
fn base_aux_objets_etrangers_refusee() {
    let alterations = [
        ("declencheur", "CREATE TRIGGER perdu BEFORE INSERT ON audit_events BEGIN SELECT RAISE(IGNORE); END"),
        ("colonne", "ALTER TABLE anomalies ADD COLUMN ajoutee TEXT"),
        ("vue", "CREATE VIEW vue_etrangere AS SELECT 1"),
        ("table", "CREATE TABLE autre (x)"),
        ("index", "CREATE UNIQUE INDEX gene ON pieces (taille)"),
    ];
    for (nom, alteration) in alterations {
        let chemin = base_temporaire(nom);
        drop(Depot::ouvrir(&chemin).unwrap());
        let directe = rusqlite::Connection::open(&chemin).unwrap();
        directe.execute_batch(alteration).unwrap();
        drop(directe);
        for ouverture in [Depot::ouvrir(&chemin), Depot::ouvrir_en_lecture(&chemin)] {
            let erreur = ouverture.err().unwrap_or_else(|| panic!("{nom} accepté"));
            assert!(erreur.to_string().contains("base non reconnue"), "{erreur}");
        }
        std::fs::remove_file(&chemin).unwrap();
    }
}

#[test]
fn garde_fou_repose_trace_au_journal() {
    let chemin = base_temporaire("repose");
    lire(&mut Depot::ouvrir(&chemin).unwrap(), b"piece", "pdf", &json!({ "etat": "lu" }), &[]);
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe.execute_batch("DROP TRIGGER anomalies_no_delete; DROP TRIGGER pieces_no_replace").unwrap();
    drop(directe);
    // L'ouverture en écriture repose les garde-fous retirés, et le dit au journal dans la même transaction
    let depot = Depot::ouvrir(&chemin).unwrap();
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements.len(), 2);
    assert_eq!((evenements[1].action.as_str(), evenements[1].actor.as_str()), ("base.garde_fous_reposes", "system"));
    let charge: Value = serde_json::from_str(&evenements[1].payload_json).unwrap();
    assert_eq!(charge, json!({ "declencheurs": ["pieces_no_replace", "anomalies_no_delete"] }));
    assert!(depot.verifier_journal().unwrap().valide);
    drop(depot);
    // Rien à reposer la fois suivante : aucune ligne de plus ; une base neuve n'en porte aucune
    assert_eq!(Depot::ouvrir(&chemin).unwrap().evenements().unwrap().len(), 2);
    std::fs::remove_file(&chemin).unwrap();
    assert!(Depot::en_memoire().unwrap().evenements().unwrap().is_empty());
}

/// Base de deux lectures (la seconde avec deux anomalies), puis `alteration` faite à la main, tous garde-fous
/// retirés. Rend l'état de la chaîne, les défauts autres que les garde-fous retirés, et le numéro de la tête.
fn controle_apres(nom: &str, alteration: &str) -> (bool, Vec<String>, i64) {
    let chemin = base_temporaire(nom);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        lire(&mut depot, b"premiere", "pdf", &json!({ "etat": "lu" }), &[]);
        lire(&mut depot, b"seconde", "sygma", &json!({ "etat": "lu", "lignes": [] }), &[anomalie("a"), anomalie("b")]);
    }
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    let declencheurs: Vec<String> = directe
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")
        .unwrap()
        .query_map([], |ligne| ligne.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(declencheurs.len(), 33);
    for declencheur in &declencheurs {
        directe.execute_batch(&format!("DROP TRIGGER {declencheur}")).unwrap();
    }
    directe.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    directe.execute_batch(alteration).unwrap();
    drop(directe);
    let etat = Depot::ouvrir_en_lecture(&chemin).unwrap().verifier_integrite().unwrap();
    std::fs::remove_file(&chemin).unwrap();
    assert!(!etat.integre());
    let (retires, autres): (Vec<String>, Vec<String>) =
        etat.defauts.into_iter().partition(|defaut| defaut.starts_with("garde-fou absent ou affaibli : "));
    assert_eq!(retires.len(), 33);
    (etat.journal.valide, autres, etat.tete.map_or(0, |tete| tete.seq))
}

#[test]
fn base_saine_integre_avec_sa_tete() {
    let mut depot = Depot::en_memoire().unwrap();
    assert_eq!(depot.verifier_integrite().unwrap().tete, None);
    lire(&mut depot, b"premiere", "pdf", &json!({ "etat": "lu" }), &[]);
    lire(&mut depot, b"seconde", "sygma", &json!({ "etat": "lu" }), &[anomalie("a"), anomalie("b")]);
    let etat = depot.verifier_integrite().unwrap();
    assert!(etat.integre(), "{etat:?}");
    assert_eq!((etat.journal.nombre, etat.defauts_tus), (2, 0));
    let derniere = depot.evenements().unwrap().pop().unwrap();
    let tete = etat.tete.unwrap();
    assert_eq!((tete.seq, tete.hash), (2, derniere.hash));
}

#[test]
fn anomalie_falsifiee_retiree_ou_retypee_vue_par_le_controle() {
    let attendu = vec!["lecture 2 : anomalies différentes de ce que dit sa ligne de journal 2".to_owned()];
    let alterations = [
        "UPDATE anomalies SET contenu_json = '{\"falsifie\":true}' WHERE rang = 2",
        "DELETE FROM anomalies WHERE rang = 2",
        "UPDATE anomalies SET type_anomalie = 'AUTRE' WHERE rang = 1",
        "UPDATE anomalies SET rang = rang + 10 WHERE rang = 1",
    ];
    for (rang, alteration) in alterations.into_iter().enumerate() {
        assert_eq!(controle_apres(&format!("anomalie-{rang}"), alteration), (true, attendu.clone(), 2), "{alteration}");
    }
}

#[test]
fn resultat_et_piece_falsifies_vus_par_le_controle() {
    let (chaine, defauts, _) = controle_apres("resultat", "UPDATE lectures SET resultat_json = '{}' WHERE id = 1");
    assert_eq!((chaine, defauts), (true, vec!["lecture 1 : résultat différent de son empreinte".to_owned()]));
    let (chaine, defauts, _) =
        controle_apres("piece", "UPDATE pieces SET contenu = x'0011223344556677' WHERE taille = 8");
    assert!(chaine);
    assert_eq!(defauts.len(), 1);
    assert!(defauts[0].ends_with(" : contenu différent de son empreinte"), "{defauts:?}");
    let (_, defauts, _) = controle_apres("etat", "UPDATE lectures SET etat = 'rejete', motif = 'image' WHERE id = 1");
    assert_eq!(defauts, vec!["lecture 1 : différente de ce que dit sa ligne de journal 1".to_owned()]);
}

#[test]
fn lecture_ou_ligne_de_journal_retiree_vue_par_le_controle() {
    let (chaine, defauts, _) =
        controle_apres("lecture", "DELETE FROM anomalies WHERE lecture_id = 2; DELETE FROM lectures WHERE id = 2");
    assert!(chaine);
    assert_eq!(defauts.len(), 2, "{defauts:?}");
    assert_eq!(defauts[0], "ligne de journal 2 : lecture absente");
    assert!(defauts[1].ends_with(" : aucune lecture"), "{defauts:?}");
    // La dernière ligne du journal retirée seule : la chaîne reste juste, la lecture n'a plus sa ligne
    let (chaine, defauts, tete) = controle_apres("ligne", "DELETE FROM audit_events WHERE seq = 2");
    assert_eq!((chaine, tete), (true, 1));
    assert_eq!(defauts, vec!["lecture 2 : ligne de journal 2 absente".to_owned()]);
    let (_, defauts, _) = controle_apres("premiere", "DELETE FROM lectures WHERE id = 1");
    assert_eq!(&defauts[..2], ["lectures 1 à 1 absentes", "ligne de journal 1 : lecture absente"]);
}

#[test]
fn troncature_coherente_de_la_queue_visible_seulement_par_la_tete() {
    // Limite connue : sans clé ni ancre extérieure, retirer ensemble la dernière ligne, sa lecture, ses anomalies
    // et sa pièce ne laisse aucun défaut. Seule la tête, notée ailleurs avant, montre le recul (2 devient 1).
    let troncature = "DELETE FROM anomalies WHERE lecture_id = 2; DELETE FROM lectures WHERE id = 2;
                      DELETE FROM audit_events WHERE seq = 2; DELETE FROM pieces WHERE taille = 7";
    assert_eq!(controle_apres("troncature", troncature), (true, vec![], 1));
}

/// Base de deux lectures (la seconde avec deux anomalies), puis la charge de la dernière ligne de journal changée
/// par `changer` et son empreinte recalculée : la chaîne reste juste. Rend les défauts du contrôle d'intégrité.
fn controle_avec_la_charge(nom: &str, changer: impl FnOnce(&mut Value)) -> Vec<String> {
    let chemin = base_temporaire(nom);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        lire(&mut depot, b"premiere", "pdf", &json!({ "etat": "lu" }), &[]);
        lire(&mut depot, b"seconde", "sygma", &json!({ "etat": "lu", "lignes": [] }), &[anomalie("a"), anomalie("b")]);
    }
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe.execute_batch("DROP TRIGGER audit_events_no_update").unwrap();
    let ligne: (String, String, String, String, String, String, String, String) = directe
        .query_row(
            "SELECT ts_utc, actor, role, action, object_type, object_id, payload_json, prev_hash
             FROM audit_events WHERE seq = 2",
            [],
            |l| Ok((l.get(0)?, l.get(1)?, l.get(2)?, l.get(3)?, l.get(4)?, l.get(5)?, l.get(6)?, l.get(7)?)),
        )
        .unwrap();
    let mut charge: Value = serde_json::from_str(&ligne.6).unwrap();
    changer(&mut charge);
    let charge_json = canonique(&charge);
    let hash = empreinte_evenement(&ChampsEvenement {
        seq: 2,
        ts_utc: &ligne.0,
        actor: &ligne.1,
        role: &ligne.2,
        action: &ligne.3,
        object_type: &ligne.4,
        object_id: &ligne.5,
        payload_json: &charge_json,
        prev_hash: &ligne.7,
    });
    directe
        .execute("UPDATE audit_events SET payload_json = ?1, hash = ?2 WHERE seq = 2", (&charge_json, &hash))
        .unwrap();
    drop(directe);
    let etat = Depot::ouvrir_en_lecture(&chemin).unwrap().verifier_integrite().unwrap();
    std::fs::remove_file(&chemin).unwrap();
    assert!(etat.journal.valide, "{etat:?}");
    etat.defauts.into_iter().filter(|defaut| !defaut.starts_with("garde-fou absent ou affaibli : ")).collect()
}

#[test]
fn ligne_de_journal_d_avant_le_compactage_reste_verifiee() {
    // Format d'avant le compactage : la liste des types, une entrée par anomalie, avec ou sans leur empreinte
    let ancienne = |charge: &mut Value| {
        let objet = charge.as_object_mut().unwrap();
        objet.remove("anomalies_par_type").unwrap();
        objet.insert("anomalies".to_owned(), json!(["MONTANT_ILLISIBLE", "MONTANT_ILLISIBLE"]));
    };
    assert_eq!(controle_avec_la_charge("ancienne", ancienne), Vec::<String>::new());
    let sans_empreinte = |charge: &mut Value| {
        ancienne(charge);
        charge.as_object_mut().unwrap().remove("anomalies_sha256").unwrap();
    };
    assert_eq!(controle_avec_la_charge("sans-empreinte", sans_empreinte), Vec::<String>::new());
    let attendu = vec!["lecture 2 : anomalies différentes de ce que dit sa ligne de journal 2".to_owned()];
    let fausse_liste = |charge: &mut Value| {
        ancienne(charge);
        charge["anomalies"] = json!(["MONTANT_ILLISIBLE"]);
    };
    assert_eq!(controle_avec_la_charge("fausse-liste", fausse_liste), attendu);
}

#[test]
fn compte_par_type_faux_ou_absent_vu_par_le_controle() {
    let attendu = vec!["lecture 2 : anomalies différentes de ce que dit sa ligne de journal 2".to_owned()];
    let faux = |charge: &mut Value| charge["anomalies_par_type"] = json!({ "MONTANT_ILLISIBLE": 3 });
    assert_eq!(controle_avec_la_charge("compte-faux", faux), attendu);
    let autre_type = |charge: &mut Value| charge["anomalies_par_type"] = json!({ "AUTRE": 2 });
    assert_eq!(controle_avec_la_charge("compte-autre-type", autre_type), attendu);
    let absent = |charge: &mut Value| {
        charge.as_object_mut().unwrap().remove("anomalies_par_type").unwrap();
    };
    assert_eq!(controle_avec_la_charge("compte-absent", absent), attendu);
}
