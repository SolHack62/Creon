//! Jeux de règles et rapprochements rangés : écriture en une transaction, idempotence, refus des lectures qui ne
//! peuvent pas servir, contrôle d'intégrité, passage d'une base de la version 1 à la version courante.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use rc_store::{
    Acteur, AnomalieClassee, Depot, Enregistrement, Etat, JsonCanonique, NouveauRapprochement, NouvelleLecture, Piece,
    RapprochementRange,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// SHA-256 de `version = 3\n`.
const JEU: &str = "a6302849064e016e520e513a22aef99a2d874333e7fcbf0b2c2260cb6ffb42f6";
/// SHA-256 de `version = 4\n`.
const AUTRE_JEU: &str = "083791b01c1a67ae66aca99070c9ee48082d04307473d494376e6de7cf9a654a";
/// SHA-256 de `version = 3\nautre\n`.
const JEU_RETOUCHE: &str = "030139f1b6b57b0bca4e6788e4ffa021902c76e67a5c868a871a5ad4b35b0595";

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn base_temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("rc-store-rappro-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

/// Range une lecture de `contenu` ; rend son numéro.
fn lecture(depot: &mut Depot, contenu: &[u8], format: &str, etat: Etat, resultat: &Value) -> i64 {
    let empreinte = sha256(contenu);
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom: "piece" };
    let motif = (etat == Etat::Rejete).then_some("image");
    let nouvelle = NouvelleLecture { piece, format, etat, motif, resultat, anomalies: &[] };
    match depot.enregistrer_lecture(&Acteur::systeme(), &nouvelle).unwrap() {
        Enregistrement::Nouveau { lecture_id, .. } | Enregistrement::DejaEnregistre { lecture_id, .. } => lecture_id,
    }
}

/// Base avec un jeu de règles, un export lu (lecture 1) et un relevé lu (lecture 2).
fn base_prete(depot: &mut Depot) {
    assert!(depot.enregistrer_jeu(&Acteur::systeme(), 3, JEU, "version = 3\n").unwrap());
    assert_eq!(lecture(depot, b"export", "sygma", Etat::Lu, &json!({ "etat": "lu", "lignes": [] })), 1);
    assert_eq!(lecture(depot, b"releve", "pdf", Etat::Lu, &json!({ "etat": "lu", "transactions": [] })), 2);
}

fn anomalie(detail: &str, severite: &str) -> AnomalieClassee {
    AnomalieClassee {
        type_anomalie: "NON_RECONCILIE".to_owned(),
        severite: severite.to_owned(),
        contenu: json!({ "type_anomalie": "NON_RECONCILIE", "detail": detail, "severite": severite }),
    }
}

fn canonique(resultat: Value) -> JsonCanonique {
    JsonCanonique::de(&resultat, "resultat").unwrap()
}

fn rapprochement<'a>(resultat: &'a JsonCanonique, anomalies: &'a [AnomalieClassee]) -> NouveauRapprochement<'a> {
    NouveauRapprochement {
        export_lecture_id: 1,
        releves: &[2],
        jeu_sha256: JEU,
        referentiel_id: None,
        date_reference: "20/03/2026",
        resultat,
        anomalies,
    }
}

fn nouveau(rapprochement_id: i64, audit_seq: i64) -> RapprochementRange {
    RapprochementRange::Nouveau { rapprochement_id, audit_seq }
}

#[test]
fn jeu_de_regles_range_une_fois_et_version_reutilisee_refusee() {
    let mut depot = Depot::en_memoire().unwrap();
    let systeme = Acteur::systeme();
    assert!(depot.enregistrer_jeu(&systeme, 3, JEU, "version = 3\n").unwrap());
    assert!(!depot.enregistrer_jeu(&systeme, 3, JEU, "version = 3\n").unwrap());
    let erreur = depot.enregistrer_jeu(&systeme, 3, JEU_RETOUCHE, "version = 3\nautre\n").unwrap_err();
    assert!(erreur.to_string().contains("incrémenter la version"), "{erreur}");
    // Le texte rangé est celui que l'empreinte nomme, et un même texte n'a qu'une version
    let erreur = depot.enregistrer_jeu(&systeme, 4, AUTRE_JEU, "version = 99\n").unwrap_err();
    assert!(erreur.to_string().contains("n'est pas le SHA-256 de son contenu"), "{erreur}");
    let erreur = depot.enregistrer_jeu(&systeme, 7, JEU, "version = 3\n").unwrap_err();
    assert!(erreur.to_string().contains("déjà enregistré sous la version 3, pas 7"), "{erreur}");
    assert!(depot.enregistrer_jeu(&systeme, 4, AUTRE_JEU, "version = 4\n").unwrap());
    assert!(depot.enregistrer_jeu(&systeme, 5, "pas-une-empreinte", "x").is_err());
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements.len(), 2);
    assert_eq!(
        (evenements[0].action.as_str(), evenements[0].object_id.as_str()),
        ("severite.regles_enregistrees", JEU)
    );
    assert_eq!(evenements[0].payload_json, r#"{"version":3}"#);
    assert!(depot.verifier_integrite().unwrap().integre());
}

#[test]
fn rapprochement_range_en_entier_puis_rejoue_sans_effet() {
    let mut depot = Depot::en_memoire().unwrap();
    base_prete(&mut depot);
    let systeme = Acteur::systeme();
    let resultat = canonique(json!({ "etat": "fait", "lignes": [] }));
    let anomalies = [anomalie("a", "CRITICAL"), anomalie("b", "MINOR")];
    assert_eq!(
        depot.enregistrer_rapprochement(&systeme, &rapprochement(&resultat, &anomalies)).unwrap(),
        nouveau(1, 4)
    );
    assert_eq!(depot.anomalies_du_rapprochement(1).unwrap(), anomalies.to_vec());
    // Le même, rejoué : rien n'est écrit
    assert_eq!(
        depot.enregistrer_rapprochement(&systeme, &rapprochement(&resultat, &anomalies)).unwrap(),
        RapprochementRange::DejaEnregistre { rapprochement_id: 1, audit_seq: 4 }
    );
    let etat = depot.compter().unwrap();
    assert_eq!((etat.rapprochements, etat.evenements), (1, 4));
    let charge: Value = serde_json::from_str(&depot.evenements().unwrap()[3].payload_json).unwrap();
    assert_eq!(charge["releves_lecture_ids"], json!([2]));
    assert_eq!((&charge["export_lecture_id"], &charge["jeu_sha256"]), (&json!(1), &json!(JEU)));
    assert_eq!(charge["anomalies_par_type"], json!({ "NON_RECONCILIE": 2 }));
    assert!(charge.get("anomalies").is_none(), "{charge}");
    assert_eq!(charge["rapprochement_precedent_id"], Value::Null);
    assert!(depot.verifier_integrite().unwrap().integre());
}

/// Plafond d'une cellule de classeur, en unités UTF-16 : la ligne de journal y est rendue en entier.
const CELLULE_MAX: usize = 32_767;

#[test]
fn ligne_de_journal_bornee_quel_que_soit_le_nombre_d_anomalies() {
    let mut depot = Depot::en_memoire().unwrap();
    base_prete(&mut depot);
    let resultat = canonique(json!({ "etat": "fait", "lignes": [] }));
    let anomalies: Vec<AnomalieClassee> = (0..10_000).map(|rang| anomalie(&format!("écart {rang}"), "MINOR")).collect();
    assert_eq!(
        depot.enregistrer_rapprochement(&Acteur::systeme(), &rapprochement(&resultat, &anomalies)).unwrap(),
        nouveau(1, 4)
    );
    let ligne = depot.evenements().unwrap().pop().unwrap().payload_json;
    let charge: Value = serde_json::from_str(&ligne).unwrap();
    assert_eq!(charge["anomalies_par_type"], json!({ "NON_RECONCILIE": 10_000 }));
    // Une ligne par anomalie aurait passé 200 000 caractères ; compactée, elle tient largement dans une cellule
    assert!(ligne.encode_utf16().count() < CELLULE_MAX / 16, "{} unités", ligne.encode_utf16().count());
    assert!(depot.verifier_integrite().unwrap().integre());
}

#[test]
fn tout_changement_du_rapprochement_est_un_fait_nouveau() {
    let mut depot = Depot::en_memoire().unwrap();
    base_prete(&mut depot);
    let systeme = Acteur::systeme();
    let resultat = canonique(json!({ "etat": "fait" }));
    let anomalies = [anomalie("a", "CRITICAL")];
    let base = rapprochement(&resultat, &anomalies);
    assert_eq!(depot.enregistrer_rapprochement(&systeme, &base).unwrap(), nouveau(1, 4));
    // Autre date de référence, autre résultat, autre sévérité, relevé en moins, puis retour au premier
    let autre_date = NouveauRapprochement { date_reference: "21/03/2026", ..base };
    assert_eq!(depot.enregistrer_rapprochement(&systeme, &autre_date).unwrap(), nouveau(2, 5));
    let autre_resultat = canonique(json!({ "etat": "fait", "autre": true }));
    let change = NouveauRapprochement { resultat: &autre_resultat, ..autre_date };
    assert_eq!(depot.enregistrer_rapprochement(&systeme, &change).unwrap(), nouveau(3, 6));
    let reclassee = [anomalie("a", "MAJOR")];
    let reclasse = NouveauRapprochement { anomalies: &reclassee, ..change };
    assert_eq!(depot.enregistrer_rapprochement(&systeme, &reclasse).unwrap(), nouveau(4, 7));
    let sans_releve = NouveauRapprochement { releves: &[], ..reclasse };
    assert_eq!(depot.enregistrer_rapprochement(&systeme, &sans_releve).unwrap(), nouveau(5, 8));
    assert_eq!(depot.enregistrer_rapprochement(&systeme, &base).unwrap(), nouveau(6, 9));
    let charge: Value = serde_json::from_str(&depot.evenements().unwrap()[8].payload_json).unwrap();
    assert_eq!(charge["rapprochement_precedent_id"], 5);
    assert!(depot.verifier_integrite().unwrap().integre());
}

#[test]
fn lecture_qui_ne_peut_pas_servir_refusee_rien_n_est_ecrit() {
    let mut depot = Depot::en_memoire().unwrap();
    base_prete(&mut depot);
    let rejet = lecture(&mut depot, b"image", "pdf", Etat::Rejete, &json!({ "etat": "rejete" }));
    let systeme = Acteur::systeme();
    let resultat = canonique(json!({ "etat": "fait" }));
    let base = rapprochement(&resultat, &[]);
    let refuse = |depot: &mut Depot, essai: &NouveauRapprochement<'_>, attendu: &str| {
        let erreur = depot.enregistrer_rapprochement(&systeme, essai).unwrap_err();
        assert!(erreur.to_string().contains(attendu), "{erreur}");
    };
    refuse(&mut depot, &NouveauRapprochement { jeu_sha256: AUTRE_JEU, ..base }, "jeu de règles inconnu");
    refuse(
        &mut depot,
        &NouveauRapprochement { export_lecture_id: 2, ..base },
        "export : la lecture 2 est au format pdf",
    );
    refuse(&mut depot, &NouveauRapprochement { export_lecture_id: 99, ..base }, "export : lecture 99 inconnue");
    refuse(&mut depot, &NouveauRapprochement { releves: &[1], ..base }, "relevé : la lecture 1 est au format sygma");
    refuse(&mut depot, &NouveauRapprochement { releves: &[rejet], ..base }, "est un rejet");
    refuse(&mut depot, &NouveauRapprochement { releves: &[2, 2], ..base }, "relevé donné deux fois");
    refuse(&mut depot, &NouveauRapprochement { date_reference: "", ..base }, "date de référence absente");
    // Un nombre non entier n'a pas de forme canonique garantie : refusé avant d'arriver au dépôt
    let flottant = JsonCanonique::de(&json!({ "lignes": [{ "ecart": 0.5 }] }), "resultat").unwrap_err();
    assert!(flottant.to_string().contains("nombre non entier, ou hors de 64 bits, sous « resultat.lignes[0].ecart »"));
    // L'export relu avec un autre résultat : sa lecture 1 est dépassée
    let relue = lecture(&mut depot, b"export", "sygma", Etat::Lu, &json!({ "etat": "lu", "lignes": [1] }));
    refuse(&mut depot, &base, &format!("la lecture 1 est dépassée par la lecture {relue}"));
    let etat = depot.compter().unwrap();
    assert_eq!((etat.rapprochements, etat.lectures), (0, 4));
    assert!(depot.verifier_integrite().unwrap().integre());
}

/// Base avec un rapprochement à deux anomalies, puis `alteration` faite à la main, tous garde-fous retirés. Rend
/// les défauts autres que les garde-fous retirés.
fn defauts_apres(nom: &str, alteration: &str) -> Vec<String> {
    let chemin = base_temporaire(nom);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        base_prete(&mut depot);
        let resultat = canonique(json!({ "etat": "fait" }));
        let anomalies = [anomalie("a", "CRITICAL"), anomalie("b", "MINOR")];
        depot.enregistrer_rapprochement(&Acteur::systeme(), &rapprochement(&resultat, &anomalies)).unwrap();
    }
    let directe = rusqlite::Connection::open(&chemin).unwrap();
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
    directe.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    directe.execute_batch(alteration).unwrap();
    drop(directe);
    let etat = Depot::ouvrir_en_lecture(&chemin).unwrap().verifier_integrite().unwrap();
    std::fs::remove_file(&chemin).unwrap();
    assert!(etat.journal.valide);
    etat.defauts.into_iter().filter(|defaut| !defaut.starts_with("garde-fou absent ou affaibli : ")).collect()
}

#[test]
fn rapprochement_falsifie_vu_par_le_controle() {
    let cas = [
        (
            "resultat",
            "UPDATE rapprochements SET resultat_json = '{}'",
            "rapprochement 1 : résultat différent de son empreinte",
        ),
        (
            "severite",
            "UPDATE rapprochement_anomalies SET severite = 'MINOR' WHERE rang = 1",
            "rapprochement 1 : anomalies différentes de ce que dit sa ligne de journal 4",
        ),
        (
            "contenu",
            "UPDATE rapprochement_anomalies SET contenu_json = '{}' WHERE rang = 2",
            "rapprochement 1 : anomalies différentes de ce que dit sa ligne de journal 4",
        ),
        (
            "retiree",
            "DELETE FROM rapprochement_anomalies WHERE rang = 2",
            "rapprochement 1 : anomalies différentes de ce que dit sa ligne de journal 4",
        ),
        (
            "releve",
            "UPDATE rapprochement_releves SET lecture_id = 1",
            "rapprochement 1 : différent de ce que dit sa ligne de journal 4",
        ),
        (
            "jeu",
            "UPDATE rapprochements SET jeu_sha256 = 'x'",
            "rapprochement 1 : différent de ce que dit sa ligne de journal 4",
        ),
        ("jeu-retire", "DELETE FROM jeux_regles", "ligne de journal 1 : jeu de règles absent"),
        (
            "date",
            "UPDATE rapprochements SET date_reference = '01/01/1999'",
            "rapprochement 1 : différent de ce que dit sa ligne de journal 4",
        ),
        (
            "fait",
            "UPDATE rapprochements SET fait_utc = '1999-01-01T00:00:00.000000Z'",
            "rapprochement 1 : différent de ce que dit sa ligne de journal 4",
        ),
        (
            "enregistre",
            "UPDATE jeux_regles SET enregistre_utc = '1999-01-01T00:00:00.000000Z'",
            "jeu de règles version 3 : sans sa ligne de journal 1, ou différent",
        ),
        (
            "rangs",
            "UPDATE rapprochement_anomalies SET rang = rang + 10",
            "rapprochement 1 : rangs des relevés ou des anomalies qui ne vont pas de 1 à leur nombre",
        ),
        (
            "rang-releve",
            "UPDATE rapprochement_releves SET rang = 7",
            "rapprochement 1 : rangs des relevés ou des anomalies qui ne vont pas de 1 à leur nombre",
        ),
        (
            "jeu-retouche",
            "UPDATE jeux_regles SET contenu = 'version = 99'",
            "jeu de règles version 3 : contenu différent de son empreinte",
        ),
    ];
    for (nom, alteration, attendu) in cas {
        assert_eq!(defauts_apres(nom, alteration), vec![attendu.to_owned()], "{alteration}");
    }
    assert_eq!(
        defauts_apres("retire", "DELETE FROM rapprochements"),
        vec![
            "ligne de journal 4 : rapprochement absent".to_owned(),
            "3 anomalies ou relevés rangés pour un rapprochement absent".to_owned(),
        ]
    );
    assert_eq!(defauts_apres("intact", "SELECT 1"), Vec::<String>::new());
}

#[test]
fn base_a_la_version_1_portee_a_la_version_courante_et_le_journal_le_dit() {
    let chemin = base_temporaire("migration");
    lecture(&mut Depot::ouvrir(&chemin).unwrap(), b"export", "sygma", Etat::Lu, &json!({ "etat": "lu" }));
    // Retour à la version 1 : sans les tables des versions 2 à 4 ni leurs garde-fous
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    let ajoutees = [
        "instance",
        "rapprochement_referentiels",
        "referentiels_svt",
        "rapprochement_anomalies",
        "rapprochement_releves",
        "rapprochements",
        "jeux_regles",
    ];
    for table in ajoutees {
        directe.execute_batch(&format!("DROP TABLE {table}")).unwrap();
    }
    directe.execute_batch("PRAGMA user_version = 1").unwrap();
    drop(directe);
    // En lecture seule, la base n'est pas migrée : elle est refusée, avec la marche à suivre
    let erreur = Depot::ouvrir_en_lecture(&chemin).err().unwrap();
    assert!(erreur.to_string().contains("version de schéma 1"), "{erreur}");
    let mut depot = Depot::ouvrir(&chemin).unwrap();
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements.len(), 2);
    assert_eq!(evenements[1].action, "base.schema_migre");
    let charge: Value = serde_json::from_str(&evenements[1].payload_json).unwrap();
    assert_eq!(charge, json!({ "de": 1, "a": 4, "declencheurs_reposes": [] }));
    // La base migrée sert tout de suite, et se rouvre sans autre ligne
    assert!(depot.enregistrer_jeu(&Acteur::systeme(), 3, JEU, "version = 3\n").unwrap());
    assert!(depot.verifier_integrite().unwrap().integre());
    drop(depot);
    assert_eq!(Depot::ouvrir_en_lecture(&chemin).unwrap().evenements().unwrap().len(), 3);
    std::fs::remove_file(&chemin).unwrap();
}
