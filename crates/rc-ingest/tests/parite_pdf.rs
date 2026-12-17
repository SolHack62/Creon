//! Lecteur PDF sur fichiers complets : parité avec la référence Python et rejets, sur les relevés fictifs de
//! `tests/fixtures/pdf/`.
//!
//! `attendu.json` est la sortie de `parse_pdf` et `detect_pays` (Python) sur chaque fichier, produite par
//! `crct-backend/scripts/parity/pdf_fixtures.py`. Écarts assumés, vérifiés ici :
//! - plafond de lecture (E12) : un montant accepté par Python au-delà de 10^18 XAF est refusé en Rust ;
//! - rejets (D-PDF-1, 2 et 4) : image, mixte, couche invisible, ligne 006 sans date ou incomplète ;
//! - cas `defaut_entete` : défaut de la référence, la ligne 006 est gardée.
//! - cas `montant_deborde` : la référence lit un montant faux, le fichier est rejeté.
//! - cas `nrt_deborde_du_tableau` : la référence lit un NRT tronqué, le fichier est rejeté.
//! - cas `date_sous_un_tableau` et `ligne_sous_le_tableau` : la référence date des lignes du mauvais jour ou
//!   ignore une ligne de transaction hors du tableau, le fichier est rejeté.
//! - cas `deux_jours_sur_une_page` et `date_impossible` (D-PDF-7) : la référence date les lignes du premier jour
//!   ou d'un jour qui n'existe pas, le fichier est rejeté.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::str::FromStr;

use rc_core::date::Date;
use rc_core::domaine::{types, TransactionPdf};
use rc_core::rapprochement::check_orphelins_pdf;
use rc_core::severite::avec_severite;
use rc_core::Decimal;
use rc_ingest::montant::plafond_montant;
use rc_ingest::pdf::{parse_pdf, ErreurPdf};
use rc_ingest::releve::{Releve, TransactionReleve};
use serde_json::Value;

fn dossier() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("pdf")
}

fn attendu() -> Value {
    let texte = std::fs::read_to_string(dossier().join("attendu.json")).unwrap();
    serde_json::from_str(&texte).unwrap()
}

fn lire(cas: &str) -> Result<Releve, ErreurPdf> {
    let fichier = format!("{cas}.pdf");
    parse_pdf(&std::fs::read(dossier().join(&fichier)).unwrap(), &fichier)
}

fn rejet(cas: &str) -> ErreurPdf {
    lire(cas).expect_err("le fichier aurait dû être rejeté")
}

/// Compare un côté (débit ou crédit) ; rend vrai si le montant de la référence dépasse le plafond de lecture.
fn comparer_montant(contexte: &str, attendue: &Value, cle: &str, lu: Decimal, hors_plafond: &[String]) -> bool {
    let reference = Decimal::from_str(attendue[cle].as_str().unwrap()).unwrap();
    if reference.abs() > plafond_montant() {
        assert_eq!(lu, Decimal::ZERO, "{contexte} : {cle} au-delà du plafond");
        assert_eq!(hors_plafond.len(), 1, "{contexte} : {cle} signalé hors plafond");
        return true;
    }
    assert_eq!(lu, reference, "{contexte} : {cle}");
    false
}

fn comparer_transaction(cas: &str, attendue: &Value, lue: &TransactionReleve) {
    let contexte = format!("{cas} / {}", lue.nrt);
    let textes = [
        ("date", &lue.date),
        ("nrt", &lue.nrt),
        ("compte_contrepartie", &lue.compte_contrepartie),
        ("bic_brut", &lue.bic_brut),
        ("libelle", &lue.libelle),
        ("libelle_brut", &lue.libelle_brut),
    ];
    for (cle, valeur) in textes {
        assert_eq!(attendue[cle].as_str(), Some(valeur.as_str()), "{contexte} : {cle}");
    }
    assert_eq!(attendue["code_type"].as_str(), Some("006"), "{contexte}");
    let format_enfant = attendue.get("source_pdf_format").and_then(Value::as_str);
    assert_eq!(format_enfant.unwrap_or("parent_beac"), lue.format.code(), "{contexte} : format");
    let illisibles: Vec<&str> =
        attendue["montants_illisibles"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(illisibles, lue.montants.illisibles, "{contexte} : montants illisibles");
    let debit = comparer_montant(&contexte, attendue, "montant_debit", lue.montants.debit, &lue.montants.hors_plafond);
    let credit =
        comparer_montant(&contexte, attendue, "montant_credit", lue.montants.credit, &lue.montants.hors_plafond);
    if !debit && !credit {
        assert!(lue.montants.hors_plafond.is_empty(), "{contexte} : aucun montant hors plafond attendu");
    }
}

fn comparer(cas: &str) -> Releve {
    let tous = attendu();
    let reference = &tous[cas];
    let releve = lire(cas).unwrap_or_else(|e| panic!("{cas} : {e}"));
    assert_eq!(reference["pays"].as_str(), releve.pays, "{cas} : pays");
    assert_eq!(reference["periode"].as_str(), Some(releve.periode.as_str()), "{cas} : période");
    let attendues = reference["transactions"].as_array().unwrap();
    assert_eq!(attendues.len(), releve.transactions.len(), "{cas} : nombre de transactions");
    for (attendue, lue) in attendues.iter().zip(&releve.transactions) {
        comparer_transaction(cas, attendue, lue);
    }
    releve
}

// ── Parité ──────────────────────────────────────────────────────────────────

#[test]
fn parent_beac_identique_a_la_reference() {
    let releve = comparer("parent_beac");
    assert_eq!((releve.pays, releve.transactions.len()), (Some("CG"), 7));
    assert_eq!((releve.compte_rendu.pages, releve.compte_rendu.pages_vides, releve.compte_rendu.tableaux), (2, 0, 2));
    // 4 lignes d'en-tête (2 par page) et la ligne de code 012 sont écartées
    assert_eq!((releve.compte_rendu.lignes_vues, releve.compte_rendu.lignes_ecartees), (12, 5));
    let hors_plafond: Vec<&str> =
        releve.transactions.iter().filter(|t| !t.montants.hors_plafond.is_empty()).map(|t| t.nrt.as_str()).collect();
    assert_eq!(hors_plafond, ["R2472766/103"]);
}

#[test]
fn police_incorporee_identique_a_la_reference() {
    assert_eq!(comparer("parent_police_incorporee").transactions.len(), 7);
}

#[test]
fn enfant_crct_identique_a_la_reference() {
    let releve = comparer("enfant_crct");
    assert_eq!((releve.pays, releve.periode.as_str(), releve.transactions.len()), (None, "", 3));
}

#[test]
fn pages_vides_tolerees_et_comptees() {
    let releve = comparer("pages_vides");
    assert_eq!((releve.compte_rendu.pages, releve.compte_rendu.pages_vides), (2, 1));
}

#[test]
fn fichier_protege_sans_mot_de_passe_d_ouverture_lu() {
    let releve = comparer("protege_lecture_libre");
    assert_eq!((releve.pays, releve.periode.as_str()), (Some("CG"), "Mars 2026"));
}

#[test]
fn ligne_006_prise_pour_un_en_tete_par_la_reference_gardee() {
    let reference = attendu();
    assert_eq!(reference["defaut_entete"]["transactions"].as_array().unwrap().len(), 1);
    let releve = lire("defaut_entete").unwrap();
    let nrts: Vec<&str> = releve.transactions.iter().map(|t| t.nrt.as_str()).collect();
    assert_eq!(nrts, ["R2472780/103", "R2472761/103"]);
    assert_eq!(releve.transactions[0].libelle, "BANQUE DU CASINO SA");
}

// ── Rejets ──────────────────────────────────────────────────────────────────

#[test]
fn documents_image_rejetes_avec_leurs_pages() {
    for (cas, pages_image, nb_pages) in
        [("image_seule", vec![1], 1), ("texte_invisible", vec![1], 1), ("mixte", vec![2], 2)]
    {
        let erreur = rejet(cas);
        let ErreurPdf::Image { fichier, pages, nb_pages: total } = &erreur else { panic!("{cas} : {erreur:?}") };
        assert_eq!((fichier.as_str(), pages, *total), (format!("{cas}.pdf").as_str(), &pages_image, nb_pages), "{cas}");
        let anomalie = erreur.anomalie().unwrap();
        assert_eq!(anomalie.type_anomalie, types::PDF_IMAGE);
        assert_eq!(anomalie.detail, erreur.to_string());
        assert!(anomalie.detail.contains(&format!("{cas}.pdf")), "{}", anomalie.detail);
    }
    assert_eq!(
        rejet("mixte").to_string(),
        "Relevé PDF rejeté 'mixte.pdf' : page(s) image 2 sur 2 page(s) ; un document image ou à couche texte invisible n'est jamais lu automatiquement"
    );
}

#[test]
fn fichiers_illisibles_ou_chiffres_rejetes() {
    for cas in ["tronque", "non_pdf", "zero_octet", "contenu_invalide"] {
        let erreur = rejet(cas);
        let ErreurPdf::Illisible { fichier, cause } = &erreur else { panic!("{cas} : {erreur:?}") };
        assert_eq!(fichier, &format!("{cas}.pdf"));
        assert!(!cause.is_empty() && erreur.anomalie().is_none(), "{cas}");
    }
    let erreur = rejet("chiffre");
    assert_eq!(erreur, ErreurPdf::Chiffre { fichier: "chiffre.pdf".to_owned() });
    assert!(erreur.to_string().contains("mot de passe"));
}

#[test]
fn lignes_006_sans_date_ou_incompletes_rejetees() {
    let cas = [
        ("ligne_006_sans_date", "sans date"),
        ("ligne_006_tronquee", "6 colonnes au lieu de 8"),
        ("ligne_006_sans_nrt", "sans NRT"),
    ];
    for (nom, motif) in cas {
        let erreur = rejet(nom);
        let ErreurPdf::LigneIncomplete { page, ligne, cause, .. } = &erreur else { panic!("{nom} : {erreur:?}") };
        // Deux lignes d'en-tête, puis la première ligne de données
        assert_eq!((*page, *ligne), (1, 3), "{nom}");
        assert!(cause.contains(motif), "{nom} : {cause}");
        assert!(erreur.to_string().contains("page 1, ligne 3"), "{erreur}");
    }
}

#[test]
fn montant_qui_deborde_de_sa_colonne_rejete_la_reference_le_lit_faux() {
    // Crédit de 9 200 000 000 tracé à cheval sur la colonne Débit : la référence rend un débit de 92 et un crédit nul
    let reference = attendu();
    let lue = &reference["montant_deborde"]["transactions"][0];
    assert_eq!((lue["montant_debit"].as_str(), lue["montant_credit"].as_str()), (Some("92"), Some("0")));
    let erreur = rejet("montant_deborde");
    let ErreurPdf::LigneIncomplete { page, ligne, cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert_eq!((*page, *ligne), (1, 3));
    assert!(cause.contains("texte qui déborde de sa cellule"), "{cause}");
}

#[test]
fn nrt_qui_sort_du_tableau_rejete_la_reference_le_lit_tronque() {
    // NRT « R2472761/10312345 » tracé au-delà du bord droit du tableau : la référence rend « R247276 »
    let reference = attendu();
    assert_eq!(reference["nrt_deborde_du_tableau"]["transactions"][0]["nrt"].as_str(), Some("R247276"));
    let erreur = rejet("nrt_deborde_du_tableau");
    let ErreurPdf::LigneIncomplete { page, ligne, cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert_eq!((*page, *ligne), (1, 3));
    assert!(cause.contains("texte qui déborde de sa cellule"), "{cause}");
}

#[test]
fn page_a_deux_jours_rejetee_la_reference_date_tout_du_premier_jour() {
    let reference = attendu();
    let lues = reference["deux_jours_sur_une_page"]["transactions"].as_array().unwrap();
    let dates: Vec<(&str, &str)> =
        lues.iter().map(|t| (t["nrt"].as_str().unwrap(), t["date"].as_str().unwrap())).collect();
    assert_eq!(dates, [("R2472761/103", "12/03/2026"), ("R2472770/103", "12/03/2026")]);
    let erreur = rejet("deux_jours_sur_une_page");
    let ErreurPdf::PageDouteuse { fichier, page, cause } = &erreur else { panic!("{erreur:?}") };
    assert_eq!((fichier.as_str(), *page), ("deux_jours_sur_une_page.pdf", 1));
    assert!(cause.contains("2 dates différentes sur la page (12/03/2026, 13/03/2026)"), "{cause}");
    assert!(erreur.to_string().starts_with("Relevé PDF rejeté 'deux_jours_sur_une_page.pdf' : page 1 : "), "{erreur}");
    assert!(erreur.anomalie().is_none());
}

#[test]
fn date_impossible_rejetee_la_reference_la_garde() {
    let reference = attendu();
    assert_eq!(reference["date_impossible"]["transactions"][0]["date"].as_str(), Some("31/02/2026"));
    let erreur = rejet("date_impossible");
    let ErreurPdf::PageDouteuse { page, cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert_eq!(*page, 1);
    assert!(cause.contains("date impossible 31/02/2026"), "{cause}");
}

#[test]
fn date_sous_un_tableau_rejetee_la_reference_date_la_suite_du_mauvais_jour() {
    // Page 2 : suite du 12/03, puis la date du 13/03 et son tableau
    let reference = attendu();
    let lues = reference["date_sous_un_tableau"]["transactions"].as_array().unwrap();
    let dates: Vec<(&str, &str)> =
        lues.iter().map(|t| (t["nrt"].as_str().unwrap(), t["date"].as_str().unwrap())).collect();
    assert_eq!(dates, [("R2472761/103", "12/03/2026"), ("R2472764/103", "13/03/2026"), ("R2472770/103", "13/03/2026")]);
    let erreur = rejet("date_sous_un_tableau");
    let ErreurPdf::PageDouteuse { page, cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert_eq!(*page, 2);
    assert!(cause.contains("date 13/03/2026 placée sous le haut d'un tableau"), "{cause}");
}

#[test]
fn ligne_sous_le_tableau_rejetee_la_reference_l_ignore() {
    let reference = attendu();
    assert_eq!(reference["ligne_sous_le_tableau"]["transactions"].as_array().unwrap().len(), 1);
    let erreur = rejet("ligne_sous_le_tableau");
    let ErreurPdf::PageDouteuse { page, cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert_eq!(*page, 1);
    assert!(cause.contains("hors de tout tableau") && cause.contains("2 /8300 BANQUE DELTA"), "{cause}");
    assert!(erreur.anomalie().is_none());
}

// ── Sévérité avec le jeu livré ──────────────────────────────────────────────

#[test]
fn anomalies_du_lecteur_critiques_par_la_regle_bloquante() {
    let jeu = rc_rules::jeu_livre().unwrap();
    let aujourd_hui = Date::nouvelle(2026, 3, 13).unwrap();
    let image = avec_severite(&rejet("image_seule").anomalie().unwrap(), &jeu, aujourd_hui);
    assert_eq!(
        (image.severite.unwrap().code(), image.regle_severite.as_deref()),
        ("CRITICAL", Some("S1_BLOCKING_TYPE"))
    );

    let releve = lire("parent_beac").unwrap();
    let transactions: Vec<TransactionPdf> =
        releve.transactions.iter().filter(|t| t.date == "12/03/2026").map(TransactionReleve::transaction_pdf).collect();
    let anomalies = check_orphelins_pdf("CG", "12/03/2026", Some(&transactions), &[]);
    let refus: Vec<(&str, String)> = anomalies
        .iter()
        .filter(|a| a.type_anomalie == types::MONTANT_ILLISIBLE)
        .map(|a| (a.nrt.as_deref().unwrap(), a.detail.clone()))
        .collect();
    assert_eq!(refus.len(), 2);
    assert_eq!(refus[0].0, "R2472765/103");
    assert!(refus[0].1.contains("montant illisible '5OO'"), "{}", refus[0].1);
    assert!(
        refus[1]
            .1
            .contains("montant '2 000 000 000 000 000 000' au-delà du plafond de lecture (1000000000000000000 XAF)"),
        "{}",
        refus[1].1
    );
    for anomalie in anomalies.iter().filter(|a| a.type_anomalie == types::MONTANT_ILLISIBLE) {
        let notee = avec_severite(anomalie, &jeu, aujourd_hui);
        assert_eq!(
            (notee.severite.unwrap().code(), notee.regle_severite.as_deref()),
            ("CRITICAL", Some("S1_BLOCKING_TYPE"))
        );
    }
}
