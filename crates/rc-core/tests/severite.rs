//! C8 : une règle D5 par test, invariants du jeu, âge inconnu traité comme dépassé ; cas de
//! `tests/test_severity.py` qui relèvent du domaine (la lecture du fichier relève de `rc-rules`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod commun;

use commun::{d, jeu_livre, parametres_livres};
use rc_core::date::{age_jours, Date};
use rc_core::domaine::{types, Anomalie};
use rc_core::severite::{avec_severite, ecart_absolu, severite_rapprochement, JeuRegles, Niveau, ParametresJeu};
use rc_core::texte::{repr_liste_py, repr_py};

fn aujourd_hui() -> Date {
    Date::nouvelle(2026, 12, 10).unwrap()
}

fn il_y_a(jours: i64) -> String {
    let cible = aujourd_hui().jours_depuis_epoque() - jours;
    // Recherche simple de la date civile correspondante, autour de la date du jour
    for annee in 2026..=2026 {
        for mois in 1..=12 {
            for jour in 1..=31 {
                if let Some(date) = Date::nouvelle(annee, mois, jour) {
                    if date.jours_depuis_epoque() == cible {
                        return date.to_string();
                    }
                }
            }
        }
    }
    panic!("date hors de 2026");
}

fn orphelin(montant: &str, jours: i64) -> Anomalie {
    Anomalie {
        nrt: Some("N9".to_owned()),
        montant_pdf: Some(d(montant)),
        date_operation: Some(il_y_a(jours)),
        ..Anomalie::nouvelle(types::ORPHELIN_PDF_IGNORE, "orphan".to_owned())
    }
}

fn noter(anomalie: &Anomalie) -> (&'static str, String) {
    let notee = avec_severite(anomalie, &jeu_livre(), aujourd_hui());
    (notee.severite.unwrap().code(), notee.regle_severite.unwrap())
}

fn rapprochement(ecart: &str, jours: i64) -> (&'static str, String) {
    let (niveau, regle) =
        severite_rapprochement("R1_COMPTE_MONTANT", Some(d(ecart)), Some(&il_y_a(jours)), &jeu_livre(), aujourd_hui());
    (niveau.code(), regle)
}

fn attendu(niveau: &'static str, regle: &str) -> (&'static str, String) {
    (niveau, regle.to_owned())
}

#[test]
fn jeu_livre_v1_valeurs_d5() {
    let jeu = jeu_livre();
    assert_eq!(jeu.version(), 1);
    assert_eq!((jeu.tolerance_r1(), jeu.minor_max_gap(), jeu.critical_min_gap()), (d("10"), d("10"), d("100000")));
    assert_eq!(jeu.age_critical_days(), 7);
    let ids: Vec<&str> = jeu.regles().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["S1_BLOCKING_TYPE", "S2_AGE", "S3_GAP_CRITICAL", "S5_MINOR_GAP", "S6_MAJOR_GAP", "S7_DEFAULT"]);
}

#[test]
fn s1_type_bloquant_critique_meme_a_ecart_nul() {
    for t in types::BLOQUANTS {
        let a = Anomalie { ecart: Some(d("0")), date_operation: Some(il_y_a(0)), ..Anomalie::nouvelle(t, "x".into()) };
        assert_eq!(noter(&a), attendu("CRITICAL", "S1_BLOCKING_TYPE"), "{t}");
    }
}

#[test]
fn pdf_image_fait_partie_des_types_bloquants() {
    // D-PDF-3 : S1 doit couvrir PDF_IMAGE, sinon le jeu est refusé
    assert_eq!(types::PDF_IMAGE, "PDF_IMAGE");
    assert!(types::BLOQUANTS.contains(&types::PDF_IMAGE));
    let mut parametres = parametres_livres();
    parametres.regles[0].types.as_mut().unwrap().remove(types::PDF_IMAGE);
    let refus = JeuRegles::nouveau(parametres).unwrap_err().0;
    assert!(refus.contains("S1") && refus.contains("PDF_IMAGE"), "{refus}");
}

#[test]
fn s2_age_superieur_a_7_jours_critique() {
    assert_eq!(noter(&orphelin("5", 8)), attendu("CRITICAL", "S2_AGE"));
    assert_eq!(rapprochement("5", 8), attendu("CRITICAL", "S2_AGE"));
    assert_eq!(noter(&orphelin("5", 7)), attendu("MINOR", "S5_MINOR_GAP"));
}

#[test]
fn s3_ecart_de_100000_ou_plus_critique() {
    assert_eq!(noter(&orphelin("100000", 0)), attendu("CRITICAL", "S3_GAP_CRITICAL"));
    assert_eq!(rapprochement("-100000", 0), attendu("CRITICAL", "S3_GAP_CRITICAL"));
}

#[test]
fn s5_ecart_jusqu_a_10_mineur() {
    for ecart in ["0", "10", "-10"] {
        assert_eq!(rapprochement(ecart, 0), attendu("MINOR", "S5_MINOR_GAP"), "{ecart}");
    }
    assert_eq!(noter(&orphelin("10", 2)), attendu("MINOR", "S5_MINOR_GAP"));
}

#[test]
fn s6_ecart_de_11_a_99999_majeur() {
    for montant in ["11", "99999", "-11", "10.01"] {
        assert_eq!(rapprochement(montant, 0), attendu("MAJOR", "S6_MAJOR_GAP"), "{montant}");
        assert_eq!(noter(&orphelin(montant, 0)), attendu("MAJOR", "S6_MAJOR_GAP"), "{montant}");
    }
}

#[test]
fn s7_cas_non_prevu_sans_montant_jamais_minore() {
    let a = Anomalie { date_operation: Some(il_y_a(1)), ..Anomalie::nouvelle("TYPE_NOUVEAU", "x".into()) };
    assert_eq!(noter(&a), attendu("CRITICAL", "S7_DEFAULT"));
}

#[test]
fn age_inconnu_traite_comme_depasse() {
    for date in [None, Some(""), Some("pas une date"), Some("30/02/2026"), Some("12/03/26")] {
        assert_eq!(age_jours(date, aujourd_hui()), None, "{date:?}");
        let a = Anomalie {
            montant_pdf: Some(d("5")),
            date_operation: date.map(str::to_owned),
            ..Anomalie::nouvelle(types::ORPHELIN_PDF_IGNORE, "x".into())
        };
        assert_eq!(noter(&a), attendu("CRITICAL", "S2_AGE"), "{date:?}");
        let (niveau, regle) =
            severite_rapprochement("R1_COMPTE_MONTANT", Some(d("0")), date, &jeu_livre(), aujourd_hui());
        assert_eq!((niveau, regle.as_str()), (Niveau::Critical, "S2_AGE"));
    }
}

#[test]
fn la_notation_rend_une_copie() {
    let a = orphelin("10", 0);
    let notee = avec_severite(&a, &jeu_livre(), aujourd_hui());
    assert_eq!(a.severite, None);
    assert_eq!(notee.severite, Some(Niveau::Minor));
    assert_eq!(Anomalie { severite: None, regle_severite: None, ..notee }, a);
}

#[test]
fn ecart_absolu_premier_montant_present() {
    assert_eq!(ecart_absolu(&[None, Some(d("-7")), Some(d("3"))]), Some(d("7")));
    assert_eq!(ecart_absolu(&[None, None]), None);
}

#[test]
fn ages_et_dates() {
    let auj = aujourd_hui();
    assert_eq!(age_jours(Some("10/12/2026"), auj), Some(0));
    assert_eq!(age_jours(Some(" 2/12/2026 "), auj), Some(8));
    assert_eq!(age_jours(Some("10/12/2025"), auj), Some(365));
    assert_eq!(age_jours(Some("11/12/2026"), auj), Some(-1));
    assert_eq!(age_jours(Some("29/02/2024"), auj), Some(1015));
    assert_eq!(Date::nouvelle(1970, 1, 1).unwrap().jours_depuis_epoque(), 0);
    assert_eq!(Date::nouvelle(2000, 3, 1).unwrap().jours_depuis_epoque(), 11017);
    for invalide in ["00/12/2026", "10/13/2026", "10/12/0000", "10-12-2026", "10/12/2026/1", "1o/12/2026"] {
        assert_eq!(Date::depuis_jj_mm_aaaa(invalide), None, "{invalide}");
    }
    assert_eq!(Date::nouvelle(2026, 3, 2).unwrap().to_string(), "02/03/2026");
}

// ── Invariants du jeu de règles ─────────────────────────────────────────────

fn refuse(modifier: impl FnOnce(&mut ParametresJeu)) -> String {
    let mut p = parametres_livres();
    modifier(&mut p);
    JeuRegles::nouveau(p).expect_err("le jeu aurait dû être refusé").0
}

#[test]
fn jeux_invalides_refuses() {
    assert!(refuse(|p| p.version = 0).contains("version"));
    assert!(refuse(|p| p.critical_min_gap = d("10")).contains("strictement inférieur"));
    assert!(refuse(|p| p.tolerance_r1 = d("-1")).contains("tolerance_r1"));
    assert!(refuse(|p| p.age_critical_days = -1).contains("age_critical_days"));
    assert!(refuse(|p| p.regles[0].id = "S1_RENAMED".into()).contains("ouvrir le jeu"));
    assert!(refuse(|p| p.regles[1].severite = Niveau::Major).contains("CRITICAL"));
    assert!(refuse(|p| p.regles[5].severite = Niveau::Minor).contains("dernière règle"));
    assert!(refuse(|p| p.regles[4].id = "S5_MINOR_GAP".into()).contains("double"));
    assert!(refuse(|p| {
        let t = p.regles[0].types.as_mut().unwrap();
        t.remove(types::NON_RECONCILIE);
    })
    .contains("S1 doit"));
    assert!(refuse(|p| p.regles[1].age_gt = Some(100_000)).contains("S2 doit"));
    assert!(refuse(|p| p.regles.swap(1, 2)).contains("ouvrir le jeu"));
    assert!(refuse(|p| {
        let mut x0 = p.regles[3].clone();
        x0.id = "X0".into();
        p.regles.insert(0, x0);
    })
    .contains("ouvrir le jeu"));
    assert!(refuse(|p| {
        let mut libre = p.regles[5].clone();
        libre.id = "S4_LIBRE".into();
        p.regles.insert(3, libre);
    })
    .contains("seule la dernière"));
    assert!(refuse(|p| p.regles[2].id = " ".into()).contains("identifiant"));
    assert!(refuse(|p| p.regles.clear()).contains("non vide"));
}

#[test]
fn niveaux_et_codes() {
    assert_eq!(Niveau::TOUS.map(Niveau::code), ["MINOR", "MAJOR", "CRITICAL"]);
    assert_eq!(Niveau::depuis_code("MAJOR"), Some(Niveau::Major));
    assert_eq!(Niveau::depuis_code("HIGH"), None);
}

#[test]
fn rendu_repr_python() {
    assert_eq!(repr_py("abc"), "'abc'");
    assert_eq!(repr_py("it's"), "\"it's\"");
    assert_eq!(repr_py("a'b\"c"), "'a\\'b\"c'");
    assert_eq!(repr_py("6 OOO\u{a0}OOO"), "'6 OOO\\xa0OOO'");
    assert_eq!(repr_py("1\u{202f}2"), "'1\\u202f2'");
    assert_eq!(repr_py("a\\b\n"), "'a\\\\b\\n'");
    assert_eq!(repr_py("Écart"), "'Écart'");
    assert_eq!(repr_liste_py(&["830".to_owned(), "8401".to_owned()]), "['830', '8401']");
    assert_eq!(repr_liste_py(&[]), "[]");
}
