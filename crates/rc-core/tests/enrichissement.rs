//! Enrichissement des transactions d'un relevé sans référentiel SVT : mêmes issues que la référence
//! (`enrichir_transactions`) avec un référentiel vide.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_core::domaine::TransactionPdf;
use rc_core::rapprochement::enrichir_sans_referentiel;

fn issue(compte: &str, source: Option<&str>) -> (String, Option<String>) {
    let tx = TransactionPdf {
        nrt: "R1/103".to_owned(),
        compte_contrepartie: compte.to_owned(),
        source_resolution: source.map(str::to_owned),
        ..TransactionPdf::default()
    };
    let enrichie = enrichir_sans_referentiel(&tx);
    assert_eq!(enrichie.nrt, "R1/103");
    (enrichie.compte_contrepartie, enrichie.source_resolution)
}

#[test]
fn compte_de_svt_garde_tel_quel() {
    let garde = |compte: &str| (compte.to_owned(), Some("pdf_direct_nr".to_owned()));
    for compte in ["8208", "008401", " 8600 ", "81"] {
        assert_eq!(issue(compte, None), garde(compte), "{compte}");
        assert_eq!(issue(compte, Some("non_resolu")), garde(compte), "{compte}");
        assert_eq!(issue(compte, Some("")), garde(compte), "{compte}");
    }
}

#[test]
fn code_interne_efface_et_compte_absent_non_resolu() {
    let non_resolu = (String::new(), Some("non_resolu".to_owned()));
    for compte in ["4001", "9001", "8", "87", "8a", "0", "", "  ", "CORITDND"] {
        assert_eq!(issue(compte, None), non_resolu, "{compte:?}");
    }
}

#[test]
fn transaction_deja_resolue_inchangee() {
    assert_eq!(issue("4001", Some("db_bic")), ("4001".to_owned(), Some("db_bic".to_owned())));
    assert_eq!(issue("", Some("pdf_direct")), (String::new(), Some("pdf_direct".to_owned())));
}
