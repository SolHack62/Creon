//! Relecture d'un rapprochement rangé et des lectures qu'il a utilisées, pour sa restitution.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_store::{
    Acteur, Depot, Enregistrement, Etat, JsonCanonique, NouveauRapprochement, NouvelleLecture, Piece,
    RapprochementRange,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// SHA-256 de `version = 3\n`.
const JEU: &str = "a6302849064e016e520e513a22aef99a2d874333e7fcbf0b2c2260cb6ffb42f6";

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn lecture(depot: &mut Depot, contenu: &[u8], nom: &str, format: &str) -> i64 {
    let empreinte = sha256(contenu);
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom };
    let resultat = json!({ "etat": "lu" });
    let nouvelle = NouvelleLecture { piece, format, etat: Etat::Lu, motif: None, resultat: &resultat, anomalies: &[] };
    match depot.enregistrer_lecture(&Acteur::systeme(), &nouvelle).unwrap() {
        Enregistrement::Nouveau { lecture_id, .. } | Enregistrement::DejaEnregistre { lecture_id, .. } => lecture_id,
    }
}

/// Base avec un export (lecture 1), deux relevés (lectures 2 et 3) et un rapprochement rangé.
fn base_rapprochee(resultat: &Value) -> (Depot, i64, i64) {
    let resultat = &JsonCanonique::de(resultat, "resultat").unwrap();
    let mut depot = Depot::en_memoire().unwrap();
    assert!(depot.enregistrer_jeu(&Acteur::systeme(), 3, JEU, "version = 3\n").unwrap());
    lecture(&mut depot, b"export", "export.xlsx", "sygma");
    lecture(&mut depot, b"releve-1", "r1.pdf", "pdf");
    lecture(&mut depot, b"releve-2", "r2.pdf", "pdf");
    let nouveau = NouveauRapprochement {
        export_lecture_id: 1,
        releves: &[3, 2],
        jeu_sha256: JEU,
        referentiel_id: None,
        date_reference: "20/03/2026",
        resultat,
        anomalies: &[],
    };
    let RapprochementRange::Nouveau { rapprochement_id, audit_seq } =
        depot.enregistrer_rapprochement(&Acteur::systeme(), &nouveau).unwrap()
    else {
        panic!("rapprochement nouveau attendu");
    };
    (depot, rapprochement_id, audit_seq)
}

#[test]
fn rapprochement_relu_tel_que_range() {
    let resultat = json!({ "etat": "fait", "lignes": [{ "montant_cash": "975000" }] });
    let (depot, id, audit_seq) = base_rapprochee(&resultat);
    let relu = depot.rapprochement(id).unwrap().expect("rapprochement rangé");
    assert_eq!(relu.id, id);
    assert_eq!(relu.export_lecture_id, 1);
    assert_eq!(relu.releves, [3, 2], "dans l'ordre où ils ont été donnés");
    assert_eq!(relu.date_reference, "20/03/2026");
    // Relu dans sa forme rangée, sans être analysé
    assert_eq!(relu.resultat.as_str(), r#"{"etat":"fait","lignes":[{"montant_cash":"975000"}]}"#);
    assert_eq!(serde_json::from_str::<Value>(relu.resultat.as_str()).unwrap(), resultat);
    assert_eq!(relu.referentiel_id, None);
    assert_eq!(relu.audit_seq, audit_seq);
    let ligne = depot.evenements().unwrap().into_iter().find(|evenement| evenement.seq == audit_seq).unwrap();
    assert_eq!((relu.fait_utc.as_str(), ligne.action.as_str()), (ligne.ts_utc.as_str(), "rapprochement.fait"));
    assert_eq!(depot.rapprochement(id + 1).unwrap(), None);
}

#[test]
fn lecture_relue_avec_sa_piece() {
    let (depot, _, _) = base_rapprochee(&json!({ "etat": "fait" }));
    let lue = depot.lecture(2).unwrap().expect("lecture rangée");
    assert_eq!(lue.id, 2);
    assert_eq!(lue.piece_sha256, sha256(b"releve-1"));
    assert_eq!((lue.nom_initial.as_str(), lue.taille), ("r1.pdf", 8));
    assert_eq!((lue.format.as_str(), lue.etat.as_str()), ("pdf", "lu"));
    let ligne = depot.evenements().unwrap().into_iter().find(|evenement| evenement.seq == lue.audit_seq).unwrap();
    // Heure de la lecture, prise avant que sa ligne de journal ne soit écrite
    assert_eq!(ligne.action, "piece.lecture");
    assert!(!lue.lue_utc.is_empty() && lue.lue_utc <= ligne.ts_utc, "{} > {}", lue.lue_utc, ligne.ts_utc);
    assert_eq!(depot.lecture(99).unwrap(), None);
}

#[test]
fn resultat_range_altere_refuse_a_la_relecture() {
    let chemin = std::env::temp_dir().join(format!("rc-store-consultation-{}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        assert!(depot.enregistrer_jeu(&Acteur::systeme(), 3, JEU, "version = 3\n").unwrap());
        lecture(&mut depot, b"export", "export.xlsx", "sygma");
        let resultat = JsonCanonique::de(&json!({ "etat": "fait" }), "resultat").unwrap();
        let nouveau = NouveauRapprochement {
            export_lecture_id: 1,
            releves: &[],
            jeu_sha256: JEU,
            referentiel_id: None,
            date_reference: "20/03/2026",
            resultat: &resultat,
            anomalies: &[],
        };
        depot.enregistrer_rapprochement(&Acteur::systeme(), &nouveau).unwrap();
    }
    {
        let directe = rusqlite::Connection::open(&chemin).unwrap();
        directe.execute_batch("DROP TRIGGER rapprochements_no_update").unwrap();
        directe.execute("UPDATE rapprochements SET resultat_json = '{\"etat\":\"autre\"}'", []).unwrap();
    }
    let depot = Depot::ouvrir_en_lecture(&chemin).unwrap();
    let erreur = depot.rapprochement(1).unwrap_err();
    assert!(erreur.to_string().contains("empreinte"), "{erreur}");
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn lecture_rangee_alteree_refusee_a_la_relecture() {
    let chemin = std::env::temp_dir().join(format!("rc-store-consultation-lecture-{}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        lecture(&mut depot, b"export", "export.xlsx", "sygma");
        let relue = depot.derniere_lecture(&sha256(b"export")).unwrap().expect("lecture rangée");
        assert_eq!(relue.resultat.as_str(), r#"{"etat":"lu"}"#, "relue dans sa forme rangée");
    }
    {
        let directe = rusqlite::Connection::open(&chemin).unwrap();
        directe.execute_batch("DROP TRIGGER lectures_no_update").unwrap();
        directe.execute("UPDATE lectures SET resultat_json = '{\"etat\":\"lu\",\"lignes\":[]}'", []).unwrap();
    }
    let depot = Depot::ouvrir_en_lecture(&chemin).unwrap();
    let erreur = depot.derniere_lecture(&sha256(b"export")).unwrap_err();
    assert!(erreur.to_string().contains("lecture 1 : le résultat rangé n'a plus son empreinte"), "{erreur}");
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}
