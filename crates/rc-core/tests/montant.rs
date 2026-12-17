//! C5 : cas de `tests/test_montants.py` et du lecteur PDF, portés à l'identique.
#![allow(clippy::unwrap_used)]

mod commun;

use commun::d;
use rc_core::montant::{
    arrondi_xaf, fmt_affichage_xaf, fmt_montant, motif_hors_plafond, motif_illisible, parse_montant,
    parse_montant_plafonne, plafond_montant, plafonner, MontantIllisible, MontantRefuse, ARRONDI_XAF,
};

#[test]
fn formats_connus_acceptes() {
    for (brut, attendu) in [
        ("1 234 567", "1234567"),
        ("1\u{a0}234\u{a0}567", "1234567"),
        ("1\u{202f}234\u{202f}567", "1234567"),
        ("1\u{2009}234\u{2009}567", "1234567"),
        ("1.234.567", "1234567"),
        ("1,234,567", "1234567"),
        ("1234567,00", "1234567"),
        ("1 234 567,50", "1234567.5"),
        ("1.234.567,50", "1234567.5"),
        ("1,234,567.50", "1234567.5"),
        ("100.3", "100.3"),
        ("-975 000", "-975000"),
        ("  42  ", "42"),
        ("1'234'567", "1234567"),
        ("+7", "7"),
        ("1000000", "1000000"),
        ("7.10", "7.1"),
        ("6 000 000", "6000000"),
    ] {
        assert_eq!(fmt_montant(parse_montant(brut, false).unwrap()), attendu, "{brut:?}");
    }
}

#[test]
fn vide_ou_tiret_vaut_zero() {
    for brut in ["", "   ", "-", "\u{2014}", "\u{2013}"] {
        assert_eq!(parse_montant(brut, false).unwrap(), d("0"), "{brut:?}");
    }
}

#[test]
fn vide_obligatoire_est_illisible() {
    for brut in ["", "-", "\u{2014}"] {
        assert!(parse_montant(brut, true).is_err(), "{brut:?}");
    }
}

#[test]
fn texte_invalide_est_illisible_jamais_zero() {
    for brut in [
        "abc",
        "12a",
        "1 2,3,4.5.6",
        "1..2",
        "--5",
        "1e5",
        "nan",
        "inf",
        "12-",
        "6 OOO OOO",
        "1.234",
        "1,234",
        "12,34,567",
        "1,2345,678",
        "1.234,5.6",
        ".5",
        "5.",
        ",",
        "+",
        "\u{0661}\u{0662}",
    ] {
        assert!(parse_montant(brut, false).is_err(), "{brut:?}");
    }
}

#[test]
fn erreur_garde_le_texte_brut_tronque_a_60_caracteres() {
    let long = "x".repeat(80);
    let err: MontantIllisible = parse_montant(&long, false).unwrap_err();
    assert_eq!(err.brut.chars().count(), 60);
    assert_eq!(parse_montant("6 OOO", false).unwrap_err().to_string(), "Montant illisible : '6 OOO'");
}

#[test]
fn depassement_de_capacite_est_illisible() {
    assert!(parse_montant("99999999999999999999999999999999", false).is_err());
}

#[test]
fn affichage_exact_sans_exposant() {
    assert_eq!(fmt_montant(d("0.0")), "0");
    assert_eq!(fmt_montant(d("-0")), "0");
    assert_eq!(fmt_montant(d("1000000.000")), "1000000");
    assert_eq!(fmt_montant(d("-7")), "-7");
    assert_eq!(fmt_montant(d("0.20")), "0.2");
    assert_eq!(fmt_montant(d("123456789012345678.3")), "123456789012345678.3");
}

#[test]
fn arrondi_xaf_demi_vers_le_haut_en_valeur_absolue() {
    assert_eq!(ARRONDI_XAF, "ROUND_HALF_UP");
    assert_eq!(arrondi_xaf(d("2.5")), d("3"));
    assert_eq!(arrondi_xaf(d("3.5")), d("4"));
    assert_eq!(arrondi_xaf(d("-2.5")), d("-3"));
    assert_eq!(arrondi_xaf(d("2.4")), d("2"));
}

#[test]
fn affichage_xaf_groupe_les_milliers() {
    assert_eq!(fmt_affichage_xaf(d("1234567.4"), "0"), "1 234 567");
    assert_eq!(fmt_affichage_xaf(d("-1234567.5"), "0"), "-1 234 568");
    assert_eq!(fmt_affichage_xaf(d("999"), "0"), "999");
    assert_eq!(fmt_affichage_xaf(d("1000"), "0"), "1 000");
    assert_eq!(fmt_affichage_xaf(d("0.4"), "\u{2014}"), "\u{2014}");
}

// ── Plafond de lecture, commun à tous les lecteurs (écart E12) ──────────────

#[test]
fn plafond_borne_incluse_en_valeur_absolue() {
    assert_eq!(plafond_montant(), d("1000000000000000000"));
    assert_eq!(parse_montant_plafonne("1 000 000 000 000 000 000", true), Ok(plafond_montant()));
    assert_eq!(parse_montant_plafonne("-1000000000000000000", true), Ok(-plafond_montant()));
    assert_eq!(parse_montant_plafonne("6 000 000", false), Ok(d("6000000")));
    assert_eq!(parse_montant_plafonne("\u{2014}", false), Ok(d("0")));
    assert_eq!(plafonner(d("12"), "12"), Ok(d("12")));
}

#[test]
fn au_dela_du_plafond_refuse_avec_le_texte_d_origine() {
    for brut in ["1000000000000000000,01", "-1 000 000 000 000 000 001", "9999999999999999999999"] {
        let refus = parse_montant_plafonne(brut, false).unwrap_err();
        assert_eq!(refus, MontantRefuse::HorsPlafond { brut: brut.to_owned() }, "{brut:?}");
        assert_eq!(refus.brut(), brut);
    }
    let long = format!("1{}", "0".repeat(70));
    // Hors capacité décimale : illisible, texte tronqué à 60 caractères comme la référence
    let refus = parse_montant_plafonne(&long, false).unwrap_err();
    assert_eq!(refus, MontantRefuse::Illisible(MontantIllisible { brut: long.chars().take(60).collect() }));
    assert_eq!(plafonner(d("10000000000000000000000000"), &long).unwrap_err().brut().chars().count(), 60);
}

#[test]
fn illisible_reste_illisible_sous_le_plafond() {
    for (brut, obligatoire) in [("abc", false), ("1.234", false), ("", true), ("-", true)] {
        let refus = parse_montant_plafonne(brut, obligatoire).unwrap_err();
        assert_eq!(refus, MontantRefuse::Illisible(MontantIllisible { brut: brut.to_owned() }), "{brut:?}");
    }
}

#[test]
fn motifs_de_refus_communs_aux_lecteurs() {
    assert_eq!(motif_illisible("'abc'"), "montant illisible 'abc'");
    assert_eq!(
        motif_hors_plafond("'1e+25'"),
        "montant '1e+25' au-delà du plafond de lecture (1000000000000000000 XAF)"
    );
    let illisible = parse_montant_plafonne("abc", false).unwrap_err();
    assert_eq!(illisible.motif(), "montant illisible 'abc'");
    assert_eq!(illisible.to_string(), "Montant illisible : 'abc'");
    let hors = parse_montant_plafonne("2000000000000000000", false).unwrap_err();
    assert_eq!(hors.motif(), "montant '2000000000000000000' au-delà du plafond de lecture (1000000000000000000 XAF)");
    assert_eq!(hors.to_string(), "Montant hors plafond de lecture : '2000000000000000000'");
}
