//! Statistiques d'une période (un mois, une année) : nombres de rapprochements, d'exports, de lignes et d'anomalies,
//! tête du journal à la fin de la période, assiette de facturation en production seulement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use rc_store::{
    Acteur, AnomalieClassee, Depot, Enregistrement, Etat, JsonCanonique, Mode, NouveauRapprochement, NouvelleLecture,
    Periode, Piece,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// SHA-256 de `version = 3\n`.
const JEU: &str = "a6302849064e016e520e513a22aef99a2d874333e7fcbf0b2c2260cb6ffb42f6";
const OPERATRICE: Acteur<'static> = Acteur { nom: "a.mbarga", role: "operateur" };

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn lecture(depot: &mut Depot, contenu: &[u8], format: &str, resultat: &Value) -> i64 {
    let empreinte = sha256(contenu);
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom: "piece" };
    let nouvelle = NouvelleLecture { piece, format, etat: Etat::Lu, motif: None, resultat, anomalies: &[] };
    match depot.enregistrer_lecture(&OPERATRICE, &nouvelle).unwrap() {
        Enregistrement::Nouveau { lecture_id, .. } | Enregistrement::DejaEnregistre { lecture_id, .. } => lecture_id,
    }
}

fn ligne(reconcilie: bool, bloquee: bool) -> Value {
    json!({ "reconcilie": reconcilie, "bloquee": bloquee, "montant_cash": "1000" })
}

fn anomalie(severite: &str) -> AnomalieClassee {
    AnomalieClassee {
        type_anomalie: "NON_RECONCILIE".to_owned(),
        severite: severite.to_owned(),
        contenu: json!({ "type_anomalie": "NON_RECONCILIE", "severite": severite }),
    }
}

/// Range un rapprochement de l'export `export` (lecture) au jour `date`, avec ses lignes et ses anomalies.
fn rapprocher(
    depot: &mut Depot,
    export: i64,
    releve: i64,
    date: &str,
    lignes: &[Value],
    anomalies: &[AnomalieClassee],
) {
    let resultat =
        JsonCanonique::de(&json!({ "etat": "fait", "date_reference": date, "lignes": lignes }), "r").unwrap();
    let nouveau = NouveauRapprochement {
        export_lecture_id: export,
        releves: &[releve],
        jeu_sha256: JEU,
        referentiel_id: None,
        date_reference: date,
        resultat: &resultat,
        anomalies,
    };
    depot.enregistrer_rapprochement(&OPERATRICE, &nouveau).unwrap();
}

/// Base au mode `mode` : un export rapproché deux fois (deux dates de référence), un autre export rapproché une
/// fois.
fn base(mode: Mode) -> Depot {
    let mut depot = Depot::en_memoire().unwrap();
    depot.declarer_mode(&OPERATRICE, mode).unwrap();
    assert!(depot.enregistrer_jeu(&OPERATRICE, 3, JEU, "version = 3\n").unwrap());
    let export = lecture(&mut depot, b"export", "sygma", &json!({ "etat": "lu", "lignes": [] }));
    let releve = lecture(&mut depot, b"releve", "pdf", &json!({ "etat": "lu", "transactions": [] }));
    let autre = lecture(&mut depot, b"autre export", "sygma", &json!({ "etat": "lu", "lignes": [] }));
    let trois = [ligne(true, false), ligne(false, false), ligne(false, true)];
    rapprocher(&mut depot, export, releve, "20/03/2026", &trois, &[anomalie("CRITICAL"), anomalie("MINOR")]);
    rapprocher(&mut depot, export, releve, "21/03/2026", &trois, &[anomalie("CRITICAL")]);
    rapprocher(&mut depot, autre, releve, "21/03/2026", &[ligne(true, false), ligne(true, false)], &[]);
    depot
}

/// Période du mois où la base a été écrite (celui de son premier rapprochement).
fn ce_mois(depot: &Depot) -> Periode {
    let fait = depot.rapprochement(1).unwrap().unwrap().fait_utc;
    Periode::analyser(&fait[..7]).unwrap()
}

#[test]
fn periode_lue_en_mois_ou_en_annee_et_bornee() {
    let mars = Periode::analyser("2026-03").unwrap();
    assert_eq!(
        (mars.libelle(), mars.debut(), mars.fin()),
        ("2026-03".to_owned(), "2026-03".to_owned(), "2026-04".to_owned())
    );
    let decembre = Periode::analyser("2026-12").unwrap();
    assert_eq!((decembre.debut(), decembre.fin()), ("2026-12".to_owned(), "2027-01".to_owned()));
    let annee = Periode::analyser("2026").unwrap();
    assert_eq!(
        (annee.libelle(), annee.debut(), annee.fin()),
        ("2026".to_owned(), "2026".to_owned(), "2027".to_owned())
    );
    let mois: Vec<String> = annee.mois().iter().map(Periode::libelle).collect();
    assert_eq!(mois.len(), 12);
    assert_eq!((mois[0].as_str(), mois[11].as_str()), ("2026-01", "2026-12"));
    assert_eq!(mars.mois(), vec![mars]);
    for refusee in ["", "2026-13", "2026-00", "2026-3", "26", "2026-03-01", "abcd", "1969", "+202", "2026-1a"] {
        assert!(Periode::analyser(refusee).is_err(), "« {refusee} » acceptée");
    }
}

#[test]
fn statistiques_du_mois_comptent_les_faits_rapproches() {
    let depot = base(Mode::Demo);
    let mois = ce_mois(&depot);
    let stats = depot.statistiques(&mois).unwrap();
    assert_eq!(stats.nb_rapprochements, 3);
    assert_eq!(stats.nb_exports, 2);
    assert_eq!((stats.nb_lignes, stats.nb_rapprochees, stats.nb_bloquees), (8, 4, 2));
    assert_eq!(stats.nb_anomalies, 3);
    let attendu: BTreeMap<String, u64> = [("CRITICAL".to_owned(), 2), ("MINOR".to_owned(), 1)].into();
    assert_eq!(stats.anomalies_par_severite, attendu);
    // Tête du journal à la fin de la période : la dernière ligne écrite
    let derniere = depot.evenements().unwrap().pop().unwrap();
    assert_eq!(stats.tete, Some((derniere.seq, derniere.hash)));
    // Hors base de production, aucune assiette de facturation
    assert_eq!(stats.assiette, None);
}

#[test]
fn periode_sans_fait_rend_des_zeros_et_la_tete_d_avant() {
    let depot = base(Mode::Demo);
    let vide = depot.statistiques(&Periode::analyser("1999-01").unwrap()).unwrap();
    assert_eq!((vide.nb_rapprochements, vide.nb_exports, vide.nb_lignes, vide.nb_anomalies), (0, 0, 0, 0));
    assert!(vide.anomalies_par_severite.is_empty());
    assert_eq!(vide.tete, None, "aucune ligne de journal avant 1999-02");
    let futur = depot.statistiques(&Periode::analyser("9998").unwrap()).unwrap();
    assert_eq!(futur.nb_rapprochements, 0);
    assert!(futur.tete.is_some(), "la tête d'une période future est la dernière ligne déjà écrite");
}

#[test]
fn assiette_de_production_compte_chaque_export_une_fois() {
    let depot = base(Mode::Production);
    let mois = ce_mois(&depot);
    let stats = depot.statistiques(&mois).unwrap();
    // Trois rapprochements, mais deux exports : le second rapprochement du premier export n'est pas refacturé ;
    // lignes facturées : celles du premier rapprochement de chaque export
    let assiette = stats.assiette.unwrap();
    assert_eq!((assiette.nb_exports_factures, assiette.nb_lignes_facturees), (2, 5));
    // Même base, même période : même assiette
    assert_eq!(depot.statistiques(&mois).unwrap().assiette, Some(assiette));
    // L'année contient le mois ; aucune autre année n'a d'assiette non nulle
    let annee = Periode::analyser(&mois.libelle()[..4]).unwrap();
    assert_eq!(depot.statistiques(&annee).unwrap().assiette, Some(assiette));
    let autre = depot.statistiques(&Periode::analyser("1999").unwrap()).unwrap().assiette.unwrap();
    assert_eq!((autre.nb_exports_factures, autre.nb_lignes_facturees), (0, 0));
}

#[test]
fn statistiques_sur_une_base_ouverte_en_lecture_seule() {
    let chemin = std::env::temp_dir().join(format!("rc-store-stats-{}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        depot.declarer_mode(&OPERATRICE, Mode::Demo).unwrap();
        assert!(depot.enregistrer_jeu(&OPERATRICE, 3, JEU, "version = 3\n").unwrap());
    }
    let depot = Depot::ouvrir_en_lecture(&chemin).unwrap();
    let stats = depot.statistiques(&Periode::analyser("2026").unwrap()).unwrap();
    assert_eq!(stats.nb_rapprochements, 0);
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}

/// Date le rapprochement `id` au jour `fait_utc` sans dépendre de l'horloge : le déclencheur d'ajout seul est
/// levé le temps de la modification, puis rétabli avec son texte d'origine.
fn dater(connexion: &rusqlite::Connection, id: i64, fait_utc: &str) {
    let texte: String = connexion
        .query_row("SELECT sql FROM sqlite_master WHERE name = 'rapprochements_no_update'", [], |ligne| ligne.get(0))
        .unwrap();
    connexion.execute_batch("DROP TRIGGER rapprochements_no_update").unwrap();
    connexion
        .execute("UPDATE rapprochements SET fait_utc = ?1 WHERE id = ?2", rusqlite::params![fait_utc, id])
        .unwrap();
    connexion.execute_batch(&texte).unwrap();
}

#[test]
fn export_rapproche_sur_deux_mois_facture_au_mois_du_premier_rapprochement() {
    let chemin = std::env::temp_dir().join(format!("rc-store-assiette-{}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        depot.declarer_mode(&OPERATRICE, Mode::Production).unwrap();
        assert!(depot.enregistrer_jeu(&OPERATRICE, 3, JEU, "version = 3\n").unwrap());
        let export = lecture(&mut depot, b"export", "sygma", &json!({ "etat": "lu", "lignes": [] }));
        let releve = lecture(&mut depot, b"releve", "pdf", &json!({ "etat": "lu", "transactions": [] }));
        let autre = lecture(&mut depot, b"autre export", "sygma", &json!({ "etat": "lu", "lignes": [] }));
        // Rapprochement 1 : l'export, trois lignes, en janvier ; 2 : le même export, deux lignes, en février ;
        // 3 : un autre export, une ligne, en février
        let trois = [ligne(true, false), ligne(false, false), ligne(false, true)];
        rapprocher(&mut depot, export, releve, "30/01/2026", &trois, &[]);
        rapprocher(&mut depot, export, releve, "02/02/2026", &[ligne(true, false), ligne(true, false)], &[]);
        rapprocher(&mut depot, autre, releve, "03/02/2026", &[ligne(true, false)], &[]);
    }
    {
        let connexion = rusqlite::Connection::open(&chemin).unwrap();
        dater(&connexion, 1, "2026-01-30T10:00:00Z");
        dater(&connexion, 2, "2026-02-02T10:00:00Z");
        dater(&connexion, 3, "2026-02-03T10:00:00Z");
    }
    let depot = Depot::ouvrir_en_lecture(&chemin).unwrap();
    let assiette = |periode: &str| {
        let assiette = depot.statistiques(&Periode::analyser(periode).unwrap()).unwrap().assiette.unwrap();
        (assiette.nb_exports_factures, assiette.nb_lignes_facturees)
    };
    // Janvier : l'export et les lignes de son premier rapprochement
    assert_eq!(assiette("2026-01"), (1, 3));
    // Février : l'export déjà facturé ne l'est plus ; seul l'autre export, avec sa ligne
    assert_eq!(assiette("2026-02"), (1, 1));
    // L'année est la somme des mois, sans double compte
    assert_eq!(assiette("2026"), (2, 4));
    assert_eq!(assiette("2026-03"), (0, 0));
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}
