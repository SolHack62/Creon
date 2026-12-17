//! Cellules, montants, en-têtes, code titre, groupement : cas de `tests/test_xls_parser.py` et règles de lecture.

#![cfg(feature = "sygma")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::str::FromStr;

use rc_core::Decimal;
use rc_ingest::cellule::{repr_flottant, Cellule};
use rc_ingest::montant::{montant_cellule, montants_transaction, plafond_montant, MontantRefuse, MontantsTransaction};
use rc_ingest::sygma::{clean_code_sygma, decode_code_titre, group_lignes, parse_tableau, ErreurXls, LigneSygma};
use rc_ingest::tableau::{noms_de_colonnes, Tableau};

fn d(texte: &str) -> Decimal {
    Decimal::from_str(texte).unwrap()
}

fn t(texte: &str) -> Cellule {
    Cellule::texte(texte)
}

// ── Cellules ────────────────────────────────────────────────────────────────

#[test]
fn nombres_entiers_et_valeurs_manquantes() {
    assert_eq!(Cellule::nombre(8208.0), Cellule::Entier(8208));
    assert_eq!(Cellule::nombre(-3.0), Cellule::Entier(-3));
    assert_eq!(Cellule::nombre(8108.5), Cellule::Nombre(8108.5));
    assert_eq!(Cellule::nombre(1e16), Cellule::Entier(10_000_000_000_000_000));
    assert_eq!(Cellule::nombre(1e30), Cellule::Nombre(1e30));
    for manquant in ["", "NA", "N/A", "NULL", "nan", "NaN", "None", "#N/A", "null", "<NA>"] {
        assert_eq!(t(manquant), Cellule::Vide, "{manquant:?}");
    }
    assert_eq!(t("na"), Cellule::Texte("na".to_owned()));
    assert_eq!(t(" "), Cellule::Texte(" ".to_owned()));
}

#[test]
fn rendu_texte_comme_python() {
    assert_eq!(Cellule::Vide.texte_py(), "nan");
    assert_eq!(Cellule::Entier(8208).texte_py(), "8208");
    assert_eq!(Cellule::Booleen(true).texte_py(), "True");
    assert_eq!(Cellule::Booleen(false).texte_py(), "False");
    let date = chrono::NaiveDate::from_ymd_opt(2026, 3, 12).unwrap().and_hms_opt(9, 30, 5).unwrap();
    assert_eq!(Cellule::DateHeure(date).texte_py(), "2026-03-12 09:30:05");
    for (valeur, attendu) in [
        (8108.5, "8108.5"),
        (100.3, "100.3"),
        (0.1, "0.1"),
        (0.0001, "0.0001"),
        (0.00001, "1e-05"),
        (0.000015, "1.5e-05"),
        (1e16, "1e+16"),
        (1.5e16, "1.5e+16"),
        (123456789012345.6, "123456789012345.6"),
        (1e15, "1000000000000000.0"),
        (-2.5, "-2.5"),
        (1e300, "1e+300"),
        (f64::INFINITY, "inf"),
        (f64::NEG_INFINITY, "-inf"),
        (f64::NAN, "nan"),
    ] {
        assert_eq!(repr_flottant(valeur), attendu);
    }
}

#[test]
fn verite_python() {
    assert!(Cellule::Vide.vraie_py());
    assert!(!Cellule::Entier(0).vraie_py());
    assert!(!Cellule::Nombre(0.0).vraie_py());
    assert!(!Cellule::Booleen(false).vraie_py());
    assert!(!Cellule::Texte(String::new()).vraie_py());
    assert!(t("x").vraie_py());
}

// ── Montants ────────────────────────────────────────────────────────────────

#[test]
fn montants_de_cellules() {
    assert_eq!(montant_cellule(&t("1 000 000,00"), true), Ok(d("1000000")));
    assert_eq!(montant_cellule(&Cellule::Entier(2_667_565), true), Ok(d("2667565")));
    assert_eq!(montant_cellule(&Cellule::Nombre(100.3), true), Ok(d("100.3")));
    assert_eq!(montant_cellule(&Cellule::Nombre(0.1), true), Ok(d("0.1")));
    assert_eq!(montant_cellule(&Cellule::Vide, false), Ok(d("0")));
    assert_eq!(montant_cellule(&t("-"), false), Ok(d("0")));
}

#[test]
fn montants_refuses() {
    let brut = |cellule: &Cellule, obligatoire: bool| match montant_cellule(cellule, obligatoire) {
        Err(MontantRefuse::Illisible(e)) => e.brut,
        autre => panic!("illisible attendu, reçu {autre:?}"),
    };
    assert_eq!(brut(&Cellule::Vide, true), "");
    assert_eq!(brut(&t("abc"), false), "abc");
    assert_eq!(brut(&t("1.234"), false), "1.234");
    assert_eq!(brut(&Cellule::Booleen(true), false), "True");
    assert_eq!(brut(&Cellule::Nombre(f64::INFINITY), false), "inf");
    let date = chrono::NaiveDate::from_ymd_opt(2026, 3, 12).unwrap().and_hms_opt(0, 0, 0).unwrap();
    assert_eq!(brut(&Cellule::DateHeure(date), false), "2026-03-12 00:00:00");
}

#[test]
fn plafond_de_lecture() {
    assert_eq!(plafond_montant(), d("1000000000000000000"));
    assert_eq!(montant_cellule(&t("1000000000000000000"), true), Ok(plafond_montant()));
    assert_eq!(montant_cellule(&t("-1000000000000000000"), true), Ok(-plafond_montant()));
    for cellule in [t("1000000000000000000.01"), t("-1000000000000000001"), Cellule::Nombre(1e25)] {
        let refus = montant_cellule(&cellule, true).unwrap_err();
        assert!(matches!(refus, MontantRefuse::HorsPlafond { .. }), "{cellule:?}");
        assert_eq!(refus.brut(), cellule.texte_py());
    }
    // Au-delà de la capacité décimale : illisible, jamais une valeur tronquée
    for hors_capacite in [1e30, 1e300] {
        let refus = montant_cellule(&Cellule::Nombre(hors_capacite), true);
        assert!(matches!(refus, Err(MontantRefuse::Illisible(_))), "{hors_capacite}");
    }
}

#[test]
fn plafond_et_refus_sont_ceux_de_rc_core() {
    // Une seule règle pour tous les lecteurs : même borne, même type de refus, même motif
    assert_eq!(plafond_montant(), rc_core::montant::plafond_montant());
    let cellule = montant_cellule(&t("2000000000000000000"), true).unwrap_err();
    let texte = rc_core::montant::parse_montant_plafonne("2000000000000000000", true).unwrap_err();
    assert_eq!(cellule, texte);
    assert_eq!(cellule.motif(), texte.motif());
}

#[test]
fn montants_d_une_transaction_de_releve() {
    let lus = montants_transaction("975 000", "\u{2014}");
    assert_eq!(
        lus,
        MontantsTransaction { debit: d("975000"), credit: d("0"), illisibles: vec![], hors_plafond: vec![] }
    );
    // Un côté refusé vaut 0 et est signalé, jamais lu comme une valeur (C5)
    let lus = montants_transaction("5OO", "2 000 000 000 000 000 000");
    assert_eq!(
        lus,
        MontantsTransaction {
            debit: d("0"),
            credit: d("0"),
            illisibles: vec!["5OO".to_owned()],
            hors_plafond: vec!["2 000 000 000 000 000 000".to_owned()],
        }
    );
    let lus = montants_transaction("", "1.234");
    assert_eq!((lus.debit, lus.credit, lus.illisibles), (d("0"), d("0"), vec!["1.234".to_owned()]));
}

// ── Tableau ─────────────────────────────────────────────────────────────────

#[test]
fn noms_de_colonnes_comme_pandas() {
    let entetes = [t("A"), Cellule::Vide, t("A"), t("B"), t("A"), Cellule::Entier(7)];
    assert_eq!(noms_de_colonnes(&entetes), ["A", "Unnamed: 1", "A.1", "B", "A.2", "7"]);
}

#[test]
fn tableau_complete_les_lignes_et_ignore_les_lignes_vides_finales() {
    let tableau = Tableau::depuis_lignes(vec![
        vec![t("A"), t("B")],
        vec![t("x")],
        vec![Cellule::Vide, Cellule::Vide],
        vec![t("y"), t("z")],
        vec![Cellule::Vide],
    ]);
    assert_eq!(tableau.colonnes, ["A", "B"]);
    assert_eq!(tableau.lignes.len(), 3);
    assert_eq!(tableau.cellule(0, 1), &Cellule::Vide);
    assert_eq!(tableau.cellule(9, 9), &Cellule::Vide);
    assert_eq!(Tableau::depuis_lignes(Vec::new()).colonnes.len(), 0);
}

// ── Code titre et code SYGMA ────────────────────────────────────────────────

#[test]
fn decode_code_titre_cas_de_reference() {
    for (code, pays, famille, serie, type_code, num) in [
        ("CG1100001383", "CG", "BTA", "1", "11", "1383"),
        ("CG2J00000578", "CG", "OTA", "J", "2J", "578"),
        ("GA2K00000025", "GA", "OTA", "K", "2K", "25"),
        ("CM1B00000001", "CM", "BTA", "B", "1B", "1"),
        ("TD1K00000100", "TD", "BTA", "K", "1K", "100"),
        ("CF2B00000050", "CF", "OTA", "B", "2B", "50"),
        ("XX3A0000ABCD", "XX", "??", "A", "3A", "0000ABCD"),
        ("CG1100000000", "CG", "BTA", "1", "11", "0"),
    ] {
        let decode = decode_code_titre(code);
        assert_eq!(
            (decode.pays.as_str(), decode.famille.as_str(), decode.serie.as_str(), decode.type_code.as_deref()),
            (pays, famille, serie, Some(type_code)),
            "{code}"
        );
        assert_eq!(decode.num_emission, num, "{code}");
    }
    let court = decode_code_titre(" AB ");
    assert_eq!((court.pays.as_str(), court.famille.as_str(), court.serie.as_str()), ("??", "??", "?"));
    assert_eq!((court.type_code, court.num_emission.as_str()), (None, "AB"));
}

#[test]
fn code_sygma_nettoye() {
    assert_eq!(clean_code_sygma(&Cellule::Vide), "");
    assert_eq!(clean_code_sygma(&Cellule::Entier(8101)), "8101");
    assert_eq!(clean_code_sygma(&t("8101.0")), "8101");
    assert_eq!(clean_code_sygma(&t(" 008401 ")), "008401");
    assert_eq!(clean_code_sygma(&Cellule::Nombre(8108.5)), "8108.5");
    assert_eq!(clean_code_sygma(&t("AB.0")), "AB.0");
    assert_eq!(clean_code_sygma(&t(".0")), ".0");
}

// ── Lecture d'un tableau ────────────────────────────────────────────────────

fn tableau_matu(lignes: Vec<Vec<Cellule>>) -> Tableau {
    let entetes = ["STATUS", "Code du titre", "Montant Cash", "Code Opération", "Créditeur Cash", "Cpt cash Crédit"];
    let mut brutes = vec![entetes.iter().map(|e| t(e)).collect::<Vec<_>>()];
    brutes.extend(lignes);
    Tableau::depuis_lignes(brutes)
}

#[test]
fn operation_detectee_et_colonnes_accentuees() {
    let tableau = tableau_matu(vec![vec![
        t("Traité"),
        t("CG1100001383"),
        t("5"),
        t(" intrpay "),
        t("BIC"),
        Cellule::Entier(8208),
    ]]);
    let (lignes, anomalies) = parse_tableau(&tableau, "f.xlsx").unwrap();
    assert!(anomalies.is_empty());
    assert_eq!(lignes.len(), 1);
    let ligne = &lignes[0];
    assert_eq!(
        (ligne.code_operation.as_str(), ligne.bic_svt.as_str(), ligne.code_sygma_svt.as_str()),
        ("INTRPAY", "BIC", "8208")
    );
    assert_eq!((ligne.qty_titre, ligne.value, ligne.montant_cash), (d("0"), d("0"), d("5")));
    assert_eq!((ligne.date_reglement.as_str(), ligne.m_date.as_str()), ("", ""));
    let pour_coeur = ligne.ligne_xls();
    assert_eq!((pour_coeur.pays.as_str(), pour_coeur.montant_cash), ("CG", d("5")));
}

#[test]
fn operation_indetectable() {
    let tableau = tableau_matu(vec![vec![t("Traité"), t("CG1100001383"), t("5"), t("AUTRE"), t("B"), t("8208")]]);
    let erreur = parse_tableau(&tableau, "f.xlsx").unwrap_err();
    assert_eq!(erreur, ErreurXls::OperationIndetectable { fichier: "f.xlsx".to_owned() });
    assert_eq!(erreur.to_string(), "Type d'opération non détectable dans 'f.xlsx'");
    assert!(parse_tableau(&Tableau::depuis_lignes(Vec::new()), "vide.xlsx").is_err());
}

#[test]
fn statut_non_traite_donne_une_anomalie_avec_son_montant() {
    let tableau = tableau_matu(vec![vec![t("Erreur"), t("CG1100001386"), t("7,5"), t("MATU"), t(" BIC "), t("8300")]]);
    let (lignes, anomalies) = parse_tableau(&tableau, "f.xlsx").unwrap();
    assert!(lignes.is_empty());
    let a = &anomalies[0];
    assert_eq!(a.type_anomalie, "ERREUR_STATUS");
    assert_eq!(
        (a.code_svt.as_deref(), a.bic_svt.as_deref(), a.montant_xls),
        (Some("8300"), Some(" BIC "), Some(d("7.5")))
    );
    assert_eq!(a.detail, "Ligne ignorée \u{2014} STATUS='Erreur' pour le titre CG1100001386");
}

// ── Groupement ──────────────────────────────────────────────────────────────

fn ligne(pays: &str, code_titre: &str) -> LigneSygma {
    LigneSygma {
        code_titre: code_titre.to_owned(),
        qty_titre: d("100"),
        date_reglement: "12/03/2026".to_owned(),
        value: d("1000000"),
        montant_cash: d("1000000"),
        bic_svt: "TESTBIC".to_owned(),
        code_sygma_svt: "8108".to_owned(),
        status: "Traité".to_owned(),
        code_operation: "MATU".to_owned(),
        m_date: String::new(),
        pays: pays.to_owned(),
        famille: "BTA".to_owned(),
        serie: "1".to_owned(),
        num_emission: "100".to_owned(),
    }
}

#[test]
fn groupement_par_pays_puis_titre_dans_l_ordre_d_apparition() {
    let lignes = [
        ligne("GA", "GA2K00000025"),
        ligne("CG", "CG2J00000578"),
        ligne("CG", "CG1100001383"),
        ligne("CG", "CG2J00000578"),
    ];
    let groupes = group_lignes(&lignes);
    let pays: Vec<&str> = groupes.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(pays, ["GA", "CG"]);
    let titres_cg: Vec<(&str, usize)> = groupes[1].1.iter().map(|(c, l)| (c.as_str(), l.len())).collect();
    assert_eq!(titres_cg, [("CG2J00000578", 2), ("CG1100001383", 1)]);
}
