//! Parité du lecteur SYGMA avec la référence Python sur les classeurs fictifs de `tests/fixtures/xls/`.
//!
//! `attendu.json` est la sortie de `parse_xls` (Python) sur chaque classeur, produite par
//! `crct-backend/scripts/parity/xls_fixtures.py`. Écarts assumés, vérifiés ici :
//! - plafond de lecture (E12) : une ligne acceptée par Python au-delà de 10^18 XAF est une anomalie en Rust ;
//! - cas `booleen` (D-XLS-1) : défaut de la référence, hors comparaison, comportement voulu vérifié à part.

#![cfg(feature = "sygma")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::str::FromStr;

use rc_core::domaine::Anomalie;
use rc_core::Decimal;
use rc_ingest::montant::plafond_montant;
use rc_ingest::sygma::{parse_xls, LigneSygma};
use serde_json::Value;

fn dossier() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("xls")
}

fn attendu() -> Value {
    let texte = std::fs::read_to_string(dossier().join("attendu.json")).unwrap();
    serde_json::from_str(&texte).unwrap()
}

fn lire(cas: &str) -> Result<(Vec<LigneSygma>, Vec<Anomalie>), rc_ingest::sygma::ErreurXls> {
    let fichier = format!("{cas}.xlsx");
    parse_xls(&std::fs::read(dossier().join(&fichier)).unwrap(), &fichier)
}

fn texte<'a>(objet: &'a Value, cle: &str) -> Option<&'a str> {
    objet[cle].as_str()
}

fn decimal(objet: &Value, cle: &str) -> Option<Decimal> {
    texte(objet, cle).map(|t| Decimal::from_str(t).unwrap())
}

fn comparer_ligne(cas: &str, attendue: &Value, lue: &LigneSygma) {
    let contexte = format!("{cas} / {}", lue.code_titre);
    let textes = [
        ("code_titre", &lue.code_titre),
        ("date_reglement", &lue.date_reglement),
        ("bic_svt", &lue.bic_svt),
        ("code_sygma_svt", &lue.code_sygma_svt),
        ("status", &lue.status),
        ("code_operation", &lue.code_operation),
        ("m_date", &lue.m_date),
        ("pays", &lue.pays),
        ("famille", &lue.famille),
        ("serie", &lue.serie),
        ("num_emission", &lue.num_emission),
    ];
    for (cle, valeur) in textes {
        assert_eq!(texte(attendue, cle), Some(valeur.as_str()), "{contexte} : {cle}");
    }
    for (cle, valeur) in [("qty_titre", lue.qty_titre), ("value", lue.value), ("montant_cash", lue.montant_cash)] {
        assert_eq!(decimal(attendue, cle), Some(valeur), "{contexte} : {cle}");
    }
}

fn comparer_anomalie(cas: &str, attendue: &Value, lue: &Anomalie) {
    let contexte = format!("{cas} / {:?}", lue.code_titre);
    assert_eq!(texte(attendue, "type_anomalie"), Some(lue.type_anomalie.as_str()), "{contexte}");
    assert_eq!(texte(attendue, "code_titre"), lue.code_titre.as_deref(), "{contexte}");
    assert_eq!(texte(attendue, "code_svt"), lue.code_svt.as_deref(), "{contexte} : code_svt");
    assert_eq!(texte(attendue, "bic_svt"), lue.bic_svt.as_deref(), "{contexte} : bic_svt");
    assert_eq!(decimal(attendue, "montant_xls"), lue.montant_xls, "{contexte} : montant_xls");
    assert_eq!(texte(attendue, "detail"), Some(lue.detail.as_str()), "{contexte} : detail");
    assert_eq!(
        (lue.montant_pdf, lue.ecart, lue.nrt.as_deref(), lue.date_operation.as_deref()),
        (None, None, None, None)
    );
}

fn hors_plafond(ligne: &Value) -> bool {
    decimal(ligne, "montant_cash").is_some_and(|m| m.abs() > plafond_montant())
}

#[test]
fn memes_lignes_et_anomalies_que_la_reference() {
    let attendu = attendu();
    let mut cas_compares = 0;
    for (cas, sortie) in attendu.as_object().unwrap() {
        if cas == "booleen" {
            continue;
        }
        if let Some(erreur) = sortie["erreur"].as_str() {
            let lue = lire(cas).expect_err("la référence refuse ce classeur").to_string();
            assert_eq!(lue, erreur, "{cas}");
            cas_compares += 1;
            continue;
        }
        let (lignes, anomalies) = lire(cas).unwrap();
        let attendues: Vec<&Value> = sortie["lignes"].as_array().unwrap().iter().collect();
        let refusees: Vec<&str> =
            attendues.iter().filter(|l| hors_plafond(l)).map(|l| texte(l, "code_titre").unwrap()).collect();
        let gardees: Vec<&Value> = attendues.iter().copied().filter(|l| !hors_plafond(l)).collect();
        assert_eq!(lignes.len(), gardees.len(), "{cas} : nombre de lignes");
        for (attendue, lue) in gardees.iter().zip(&lignes) {
            comparer_ligne(cas, attendue, lue);
        }

        let (plafond, autres): (Vec<&Anomalie>, Vec<&Anomalie>) =
            anomalies.iter().partition(|a| a.detail.contains("plafond de lecture"));
        let codes_plafond: Vec<&str> = plafond.iter().map(|a| a.code_titre.as_deref().unwrap()).collect();
        assert_eq!(codes_plafond, refusees, "{cas} : lignes refusées par le plafond");
        let anomalies_attendues = sortie["anomalies"].as_array().unwrap();
        assert_eq!(autres.len(), anomalies_attendues.len(), "{cas} : nombre d'anomalies");
        for (attendue, lue) in anomalies_attendues.iter().zip(autres) {
            comparer_anomalie(cas, attendue, lue);
        }
        cas_compares += 1;
    }
    assert_eq!(cas_compares, 4, "les quatre classeurs de parité doivent être comparés");
}

#[test]
fn plafond_de_lecture_refuse_la_ligne_avec_un_message_explicite() {
    let (lignes, anomalies) = lire("matu_varie").unwrap();
    assert!(lignes.iter().all(|l| l.code_titre != "CG1100001390"));
    let refus = anomalies.iter().find(|a| a.code_titre.as_deref() == Some("CG1100001390")).unwrap();
    assert_eq!(refus.type_anomalie, "MONTANT_ILLISIBLE");
    assert_eq!(
        refus.detail,
        "Ligne non traitée : montant '123456789012345678901234' au-delà du plafond de lecture (1000000000000000000 XAF) pour le titre CG1100001390"
    );
    // Sous le plafond : 10^16 lu depuis une cellule numérique reste une ligne
    let grande = lignes.iter().find(|l| l.code_titre == "CG1100001391").unwrap();
    assert_eq!(grande.montant_cash, Decimal::from_str("10000000000000000").unwrap());
}

#[test]
fn un_booleen_dans_une_colonne_ne_change_pas_les_autres_lignes() {
    // D-XLS-1 : la référence lit le 1 de la seconde ligne comme True et rejette les deux lignes
    let reference = &attendu()["booleen"];
    assert_eq!(reference["lignes"].as_array().unwrap().len(), 0);
    assert_eq!(reference["anomalies"].as_array().unwrap().len(), 2);

    let (lignes, anomalies) = lire("booleen").unwrap();
    assert_eq!(lignes.len(), 1);
    assert_eq!((lignes[0].code_titre.as_str(), lignes[0].value), ("CG1100001394", Decimal::ONE));
    assert_eq!(anomalies.len(), 1);
    assert_eq!(anomalies[0].detail, "Ligne non traitée : montant illisible 'True' pour le titre CG1100001393");
}

#[test]
fn fichier_illisible_refuse() {
    let erreur = parse_xls(b"pas un classeur", "x.xlsx").unwrap_err().to_string();
    assert!(erreur.starts_with("Impossible de lire le fichier XLS 'x.xlsx': "), "{erreur}");
}
