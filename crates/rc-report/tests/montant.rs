//! Montant écrit dans une cellule numérique : exact ou refusé, jamais arrondi.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_report::montant::{nombre_exact, RefusMontant, CHIFFRES_MAX};

#[test]
fn quinze_chiffres_significatifs_au_plus() {
    assert_eq!(CHIFFRES_MAX, 15);
}

#[test]
fn montant_de_quinze_chiffres_au_plus_rendu_exactement() {
    for (texte, ecrit) in [
        ("0", "0"),
        ("975000", "975000"),
        ("-975000", "-975000"),
        ("7.56", "7.56"),
        ("0.1", "0.1"),
        ("10.50", "10.5"),
        ("-0.000000000000001", "-0.000000000000001"),
        ("999999999999999", "999999999999999"),
        ("99999999999999.9", "99999999999999.9"),
        ("-999999999999999", "-999999999999999"),
        ("0.0000000000000000000000000001", "0.0000000000000000000000000001"),
        // Le zéro écrit avec un signe reste le zéro, sans signe
        ("-0", "0"),
        ("-0.00", "0"),
    ] {
        let nombre = nombre_exact(texte).unwrap_or_else(|refus| panic!("{texte} : {refus:?}"));
        // Écriture la plus courte du nombre binaire : c'est la décimale lue, chiffre pour chiffre
        assert_eq!(nombre.to_string(), ecrit, "{texte}");
    }
}

#[test]
fn montant_de_plus_de_quinze_chiffres_refuse() {
    for texte in [
        "1234567890123456",
        "9007199254740993",
        "1000000000000000001",
        "0.1234567890123456",
        "12345678901234.56",
        "-1234567890123456",
        // Exact en binaire mais au-delà de quinze chiffres : au-delà du seuil de 9 x 10^15 retenu
        "10000000000000000",
        "123456789012345000",
    ] {
        assert_eq!(nombre_exact(texte), Err(RefusMontant::HorsPrecision), "{texte}");
    }
}

#[test]
fn texte_qui_n_est_pas_un_montant_decimal_simple_refuse() {
    for texte in ["", " 1", "1 ", "1e5", "1,5", "abc", "1_000", "NaN", "inf", "+-1", "0x10"] {
        assert_eq!(nombre_exact(texte), Err(RefusMontant::Illisible), "{texte:?}");
    }
}
