//! Aides partagées des tests : constructeurs de lignes, de transactions et du jeu de règles livré.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::str::FromStr;

use rc_core::domaine::{types, LigneXls, TransactionPdf};
use rc_core::severite::{Comparaison, JeuRegles, Niveau, ParametresJeu, Regle};
use rc_core::Decimal;

pub const PAYS: &str = "CG";
pub const DATE: &str = "12/03/2026";

pub fn d(texte: &str) -> Decimal {
    Decimal::from_str(texte).unwrap()
}

pub fn ligne(montant: &str, compte: &str) -> LigneXls {
    LigneXls {
        code_titre: "CG1100001383".to_owned(),
        date_reglement: DATE.to_owned(),
        montant_cash: d(montant),
        bic_svt: "CORITDND".to_owned(),
        code_sygma_svt: compte.to_owned(),
        pays: PAYS.to_owned(),
    }
}

pub fn tx(nrt: &str, compte: &str, debit: &str, credit: &str) -> TransactionPdf {
    TransactionPdf {
        nrt: nrt.to_owned(),
        compte_contrepartie: compte.to_owned(),
        montant_debit: d(debit),
        montant_credit: d(credit),
        montants_illisibles: Vec::new(),
        montants_hors_plafond: Vec::new(),
        source_resolution: Some("pdf_direct".to_owned()),
    }
}

fn regle(id: &str, severite: Niveau) -> Regle {
    Regle { id: id.to_owned(), severite, types: None, age_gt: None, bornes: Vec::new() }
}

/// Règles du jeu livré `severity_rules.yaml` v1, conditions résolues.
pub fn regles_livrees() -> Vec<Regle> {
    let (minor, critical) = (d("10"), d("100000"));
    vec![
        Regle {
            types: Some(types::BLOQUANTS.iter().map(|t| (*t).to_owned()).collect::<BTreeSet<_>>()),
            ..regle("S1_BLOCKING_TYPE", Niveau::Critical)
        },
        Regle { age_gt: Some(7), ..regle("S2_AGE", Niveau::Critical) },
        Regle { bornes: vec![(Comparaison::Gte, critical)], ..regle("S3_GAP_CRITICAL", Niveau::Critical) },
        Regle { bornes: vec![(Comparaison::Lte, minor)], ..regle("S5_MINOR_GAP", Niveau::Minor) },
        Regle {
            bornes: vec![(Comparaison::Gt, minor), (Comparaison::Lt, critical)],
            ..regle("S6_MAJOR_GAP", Niveau::Major)
        },
        regle("S7_DEFAULT", Niveau::Critical),
    ]
}

pub fn parametres_livres() -> ParametresJeu {
    ParametresJeu {
        version: 1,
        sha256: "0".repeat(64),
        contenu: String::new(),
        tolerance_r1: d("10"),
        minor_max_gap: d("10"),
        critical_min_gap: d("100000"),
        age_critical_days: 7,
        regles: regles_livrees(),
    }
}

pub fn jeu_livre() -> JeuRegles {
    JeuRegles::nouveau(parametres_livres()).unwrap()
}
