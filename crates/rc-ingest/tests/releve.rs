//! Lecture d'un relevé à partir du texte et des tableaux de ses pages : cas de `tests/test_pdf_parser.py`,
//! lignes parent et enfant comparées aux sorties de la référence, rejets des décisions D-PDF-4 et D-PDF-7.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::str::FromStr;

use rc_core::Decimal;
use rc_ingest::pdf_tableau::Tableau;
use rc_ingest::releve::{
    detect_pays, format_tableau, grouper_par_date, lire_pages, FormatReleve, FormatTableau, Motifs, PageReleve, Rejet,
    RejetLigne, RejetPage, Releve, CODE_TRANSACTION,
};

fn d(texte: &str) -> Decimal {
    Decimal::from_str(texte).unwrap()
}

fn motifs() -> Motifs {
    Motifs::nouveaux().unwrap()
}

fn ligne(cellules: &[&str]) -> Vec<String> {
    cellules.iter().map(|c| (*c).to_owned()).collect()
}

const ENTETE_PARENT: [&str; 8] =
    ["No", "Bénéficiaire/Émetteur", "Contrepartie", "Débit", "Crédit", "Code type transaction", "Remarque", "NRT"];
const ENTETE_ENFANT: [&str; 5] = ["NRT", "Compte contrepartie", "Libellé", "Débit (XAF)", "Crédit (XAF)"];
const ALPHA: [&str; 8] = [
    "1",
    "/8208\nBANQUE ALPHA SA",
    "BANQUE ALPHA SA",
    "975 000",
    "",
    "006",
    "Cotisation mars",
    "7131519\nR2472761/103",
];

fn page(numero: u32, texte: &str, lignes: &[&[&str]]) -> PageReleve {
    let cellules = |l: &&[&str]| ligne(l).into_iter().map(Some).collect();
    let tableaux =
        if lignes.is_empty() { Vec::new() } else { vec![Tableau::de_lignes(lignes.iter().map(cellules).collect())] };
    PageReleve { numero, texte: texte.to_owned(), texte_avant: texte.to_owned(), texte_apres: String::new(), tableaux }
}

/// Page dont le texte hors des cellules est donné : `avant` au-dessus du premier tableau, `apres` plus bas.
fn page_libre(numero: u32, avant: &str, apres: &str, lignes: &[&[&str]]) -> PageReleve {
    let cellules: String = lignes.iter().flat_map(|l| l.iter()).map(|c| format!("{c}\n")).collect();
    let texte = format!("{avant}\n{cellules}{apres}");
    PageReleve { texte_avant: avant.to_owned(), texte_apres: apres.to_owned(), ..page(numero, &texte, lignes) }
}

/// Page dont la cellule `colonne` (à partir de 0) de la dernière ligne n'existe pas dans le tableau.
fn page_cellule_absente(texte: &str, lignes: &[&[&str]], colonne: usize) -> PageReleve {
    let mut page = page(1, texte, lignes);
    let derniere = page.tableaux[0].lignes.last_mut().unwrap();
    derniere[colonne] = None;
    page
}

fn lire(pages: &[PageReleve]) -> Result<Releve, Rejet> {
    lire_pages(pages, &motifs())
}

// ── Pays, période, dates ────────────────────────────────────────────────────

#[test]
fn pays_par_en_tete_puis_par_mots() {
    assert_eq!(detect_pays(["Relevé\nTRESOR PUBLIC DU CONGO\n4001"]), Some("CG"));
    assert_eq!(detect_pays(["tresor public du cameroun"]), Some("CM"));
    assert_eq!(detect_pays(["TRESOR PUBLIC DU GABON"]), Some("GA"));
    assert_eq!(detect_pays(["TRESOR PUBLIC DE GUINEE EQUATORIALE"]), Some("GQ"));
    assert_eq!(detect_pays(["Compte du Trésor Tchad"]), Some("TD"));
    assert_eq!(detect_pays(["République de Centrafrique"]), Some("CF"));
    assert_eq!(detect_pays(["Guinée Équatoriale"]), Some("GQ"));
    assert_eq!(detect_pays(["relevé sans pays"]), None);
    assert_eq!(detect_pays([]), None);
}

#[test]
fn pays_cherche_dans_les_trois_premieres_pages_seulement() {
    assert_eq!(detect_pays(["a", "b", "TRESOR PUBLIC DU TCHAD"]), Some("TD"));
    assert_eq!(detect_pays(["a", "b", "c", "TRESOR PUBLIC DU TCHAD"]), None);
}

#[test]
fn dates_de_bloc_seules_sur_leur_ligne() {
    let m = motifs();
    assert_eq!(m.dates("12/03/2026"), ["12/03/2026"]);
    assert_eq!(m.dates("12-03-2026"), ["12/03/2026"]);
    assert_eq!(m.dates("Relevé\n 12.03.2026 \nNRT"), ["12/03/2026"]);
    assert!(m.dates("Opération du 12/03/2026 pr valeur").is_empty());
    assert!(m.dates("texte sans date").is_empty());
    assert_eq!(m.dates("A\n13.03.2026\n14.03.2026"), ["13/03/2026", "14/03/2026"]);
}

#[test]
fn dates_d_en_tete() {
    let m = motifs();
    assert_eq!(m.dates("Compte 4001  Date : 10.03.2026"), ["10/03/2026"]);
    assert_eq!(m.dates("DATE-10/03/2026"), ["10/03/2026"]);
    assert_eq!(m.dates("Date : 10.03.2026 page 1\nDate : 11.03.2026"), ["10/03/2026", "11/03/2026"]);
}

#[test]
fn dates_d_une_page_en_tetes_d_abord_sans_doublon() {
    let m = motifs();
    assert_eq!(m.dates("12.03.2026\nDate : 12/03/2026\n12-03-2026"), ["12/03/2026"]);
    assert_eq!(m.dates("14.03.2026\nDate : 13.03.2026"), ["13/03/2026", "14/03/2026"]);
}

#[test]
fn periode_mois_de_la_date_de_fin_annee_de_la_date_de_debut() {
    let m = motifs();
    assert_eq!(m.periode("Relevé de compte du 01.03.2026 au 31.03.2026"), "Mars 2026");
    assert_eq!(m.periode("Compte 4001 DU 01/01/2026 AU 31/01/2026"), "Janvier 2026");
    assert_eq!(m.periode("du 15.12.2025 au 14.02.2026"), "Février 2025");
    assert_eq!(m.periode("du 01.03.2026 au 31.13.2026"), "13 2026");
    assert_eq!(m.periode("du 01.03.2026 au 31.00.2026"), "0 2026");
    assert_eq!(m.periode("texte sans mois"), "");
}

#[test]
fn format_du_tableau_par_ses_en_tetes() {
    assert_eq!(format_tableau(&ligne(&ENTETE_ENFANT)), FormatTableau::EnfantCrct);
    assert_eq!(format_tableau(&ligne(&ENTETE_PARENT)), FormatTableau::ParentBeac);
    assert_eq!(format_tableau(&ligne(&["No", "Beneficiaire"])), FormatTableau::ParentBeac);
    assert_eq!(format_tableau(&ligne(&["Mouvements enregistrés", "", ""])), FormatTableau::Inconnu);
}

// ── Lignes du format parent ─────────────────────────────────────────────────

#[test]
fn ligne_parent_comme_la_reference() {
    let releve = lire(&[page(1, "du 01.03.2026 au 31.03.2026\n12.03.2026", &[&ENTETE_PARENT, &ALPHA])]).unwrap();
    assert_eq!(releve.periode, "Mars 2026");
    let [t] = releve.transactions.as_slice() else { panic!("une transaction attendue") };
    assert_eq!(
        (t.date.as_str(), t.nrt.as_str(), t.compte_contrepartie.as_str(), t.bic_brut.as_str()),
        ("12/03/2026", "R2472761/103", "8208", "")
    );
    assert_eq!(t.libelle, "BANQUE ALPHA SA");
    assert_eq!(t.libelle_brut, "/8208 BANQUE ALPHA SA BANQUE ALPHA SA Cotisation mars");
    assert_eq!((t.montants.debit, t.montants.credit), (d("975000"), d("0")));
    assert_eq!(t.format, FormatReleve::ParentBeac);
    assert_eq!((t.format.code(), CODE_TRANSACTION), ("parent_beac", "006"));
    assert_eq!((releve.compte_rendu.tableaux, releve.compte_rendu.lignes_vues), (1, 2));
    assert_eq!(releve.compte_rendu.lignes_ecartees, 1);
}

#[test]
fn bic_dans_la_remarque_puis_dans_le_beneficiaire() {
    let remarque = ["3", "BANQUE BETA", "", "", "9 200 000 000", "006", "ref coritdndxxx", "R2472763/202"];
    let beneficiaire = ["4", "/8112 BGFIGALI", "X", "5", "", "006", "sans code", "R1/1"];
    let aucun = ["5", "/8112 BANQUE", "X", "5", "", "006", "", "R2/1"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &remarque, &beneficiaire, &aucun])]).unwrap();
    let bics: Vec<&str> = releve.transactions.iter().map(|t| t.bic_brut.as_str()).collect();
    assert_eq!(bics, ["CORITDNDXXX", "BGFIGALI", ""]);
    // Libellé vide : le bénéficiaire le remplace ; compte absent : vide
    assert_eq!(releve.transactions[0].libelle, "BANQUE BETA");
    assert_eq!(releve.transactions[0].compte_contrepartie, "");
    assert_eq!(releve.transactions[0].libelle_brut, "BANQUE BETA BANQUE BETA ref coritdndxxx");
}

#[test]
fn compte_de_4_a_6_chiffres_apres_la_barre() {
    let m = motifs();
    assert_eq!(m.compte("/8208\nBANQUE"), "8208");
    assert_eq!(m.compte("AB /008401 X"), "008401");
    assert_eq!(m.compte("/1234567"), "123456");
    assert_eq!(m.compte("/123 BANQUE"), "");
    assert_eq!(m.compte("BANQUE"), "");
}

#[test]
fn nrt_ligne_commencant_par_r_sinon_premiere_ligne() {
    let avec_r = ["1", "/8208", "X", "5", "", "006", "", "7131519\n R2472761/103 \n"];
    let sans_r = ["2", "/8208", "X", "5", "", "006", "", "7131520\n2472762/103"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &avec_r, &sans_r])]).unwrap();
    let nrts: Vec<&str> = releve.transactions.iter().map(|t| t.nrt.as_str()).collect();
    assert_eq!(nrts, ["R2472761/103", "7131520"]);
}

#[test]
fn lignes_hors_perimetre_ecartees_et_comptees() {
    let autre_code = ["2", "/4001", "INTERNE", "", "12 500", "012", "", "R9/1"];
    let non_numerotee = ["TOTAL", "", "", "975 000", "12 500", "", "", ""];
    let courte = ["Total", "975 000", "12 500"];
    // Code net dans sa colonne : la remarque qui commence par 006 n'en fait pas une transaction
    let remarque = ["3", "/4001", "INTERNE", "", "7", "012", "006 rappel", "R9/2"];
    let lignes: [&[&str]; 6] = [&ENTETE_PARENT, &ALPHA, &autre_code, &non_numerotee, &courte, &remarque];
    let releve = lire(&[page(1, "12.03.2026", &lignes)]).unwrap();
    assert_eq!(releve.transactions.len(), 1);
    assert_eq!((releve.compte_rendu.lignes_vues, releve.compte_rendu.lignes_ecartees), (6, 5));
}

#[test]
fn ligne_006_au_texte_proche_d_un_en_tete_gardee() {
    // Défaut de la référence non reproduit : « casino » contient « no » suivi d'une espace
    let casino = ["1", "/8208\nBANQUE DU CASINO SA", "BANQUE DU CASINO SA", "300 000", "", "006", "", "R2472780/103"];
    let contrepartie = ["2", "/8208", "FONDS DE CONTREPARTIE", "7", "", "006", "", "R2472781/103"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &casino, &contrepartie])]).unwrap();
    let nrts: Vec<&str> = releve.transactions.iter().map(|t| t.nrt.as_str()).collect();
    assert_eq!(nrts, ["R2472780/103", "R2472781/103"]);
}

#[test]
fn date_gardee_d_une_page_a_l_autre() {
    let b = ["2", "/8208", "X", "6", "", "006", "", "R2/1"];
    let c = ["3", "/8208", "X", "7", "", "006", "", "R3/1"];
    let pages = [
        page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA]),
        page(2, "suite sans date", &[&ENTETE_PARENT, &b]),
        page(3, "Date : 13.03.2026\n13.03.2026", &[&ENTETE_PARENT, &c]),
    ];
    let releve = lire(&pages).unwrap();
    let dates: Vec<&str> = releve.transactions.iter().map(|t| t.date.as_str()).collect();
    assert_eq!(dates, ["12/03/2026", "12/03/2026", "13/03/2026"]);
}

#[test]
fn montants_refuses_signales_jamais_lus_comme_une_valeur() {
    let illisible = ["5", "/8300", "DELTA", "5OO", "-", "006", "", "R2472765/103"];
    let hors_plafond = ["6", "/8300", "DELTA", "", "2 000 000 000 000 000 000", "006", "", "R2472766/103"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &illisible, &hors_plafond])]).unwrap();
    let [a, b] = releve.transactions.as_slice() else { panic!("deux transactions attendues") };
    assert_eq!((a.montants.debit, a.montants.credit), (d("0"), d("0")));
    assert_eq!(a.montants.illisibles, ["5OO"]);
    assert_eq!(b.montants.hors_plafond, ["2 000 000 000 000 000 000"]);
    let pdf = b.transaction_pdf();
    assert!(pdf.montant_refuse() && a.transaction_pdf().montant_refuse());
    assert_eq!(
        (pdf.nrt.as_str(), pdf.compte_contrepartie.as_str(), pdf.montant_credit),
        ("R2472766/103", "8300", d("0"))
    );
    assert_eq!(pdf.source_resolution, None);
}

#[test]
fn libelles_tronques_comme_la_reference() {
    let long = "É".repeat(600);
    let l = ["1", "/8208", long.as_str(), "5", "", "006", "", "R1/1"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &l])]).unwrap();
    assert_eq!(releve.transactions[0].libelle.chars().count(), 200);
    assert_eq!(releve.transactions[0].libelle_brut.chars().count(), 500);
}

// ── Rejets (D-PDF-4) ────────────────────────────────────────────────────────

fn rejet(pages: &[PageReleve]) -> RejetLigne {
    match lire(pages).expect_err("le relevé aurait dû être rejeté") {
        Rejet::Ligne(rejet) => rejet,
        autre => panic!("rejet d'une ligne attendu : {autre:?}"),
    }
}

fn rejet_page(pages: &[PageReleve]) -> RejetPage {
    match lire(pages).expect_err("le relevé aurait dû être rejeté") {
        Rejet::Page(rejet) => rejet,
        autre => panic!("rejet d'une page attendu : {autre:?}"),
    }
}

#[test]
fn ligne_006_sans_date_rejetee() {
    let r = rejet(&[page(1, "du 01.03.2026 au 31.03.2026", &[&ENTETE_PARENT, &ALPHA])]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("sans date"), "{}", r.cause);
}

#[test]
fn ligne_006_incomplete_rejetee() {
    let six = ["1", "/8208", "ALPHA", "975 000", "", "006"];
    let r = rejet(&[page(3, "12.03.2026", &[&ENTETE_PARENT[..6], &six])]);
    assert_eq!((r.page, r.ligne), (3, 2));
    assert!(r.cause.contains("6 colonnes au lieu de 8"), "{}", r.cause);
    let sans_nrt = ["1", "/8208", "ALPHA", "975 000", "", "006", "", " \n "];
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA, &sans_nrt])]);
    assert_eq!((r.page, r.ligne), (1, 3));
    assert!(r.cause.contains("sans NRT"), "{}", r.cause);
}

#[test]
fn ligne_006_jamais_ecartee_pour_son_numero() {
    for numero in ["", "12.", "TOTAL"] {
        let l = [numero, "/8208", "ALPHA", "975 000", "", "006", "", "R2472761/103"];
        let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &l])]);
        assert_eq!((r.page, r.ligne), (1, 2));
        assert!(r.cause.contains("numéro de ligne"), "{}", r.cause);
    }
}

#[test]
fn code_006_hors_de_sa_colonne_rejete() {
    // Un trait vertical de trop décale les colonnes : la ligne ne doit pas passer pour hors périmètre
    let neuf = ["1", "/8208", "ALPHA", "", "975 000", "", "006", "", "R2472761/103"];
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &neuf])]);
    assert!(r.cause.contains("9 colonnes au lieu de 8"), "{}", r.cause);
    let deplace = ["1", "/8208", "ALPHA", "975 000", "", "", "006", "R2472761/103"];
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &deplace])]);
    assert!(r.cause.contains("colonne 7 au lieu de 6"), "{}", r.cause);
    let trois = ["1", "006", "R2472761/103"];
    let r = rejet(&[page(1, "12.03.2026", &[&trois])]);
    assert!(r.cause.contains("3 colonnes au lieu de 8"), "{}", r.cause);
}

#[test]
fn code_006_mele_a_un_autre_texte_rejete_jamais_ecarte() {
    // Trait manquant entre deux lignes : leurs cellules sont réunies, le code n'est plus « 006 » seul
    let reunies = ["1\n2", "/8208\n/8300", "ALPHA\nDELTA", "975 000\n5", "", "006\n006", "", "R1/1\nR2/1"];
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &reunies])]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("cellule du code"), "{}", r.cause);
    // Un autre code réuni avec un 006
    let melange = ["1", "/8208", "ALPHA", "975 000", "", "012\n006", "", "R1/1"];
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &melange])]);
    assert!(r.cause.contains("cellule du code"), "{}", r.cause);
    // En-tête et première ligne réunis
    let en_tete = ["No\n1", "Bénéficiaire\n/8208", "ALPHA", "975 000", "", "Code type transaction\n006", "", "R1/1"];
    let r = rejet(&[page(1, "12.03.2026", &[&en_tete])]);
    assert!(r.cause.contains("cellule du code"), "{}", r.cause);
    // Trait manquant entre le code et la remarque sur cette ligne : la cellule de la remarque n'existe pas
    let colle = ["1", "/8208", "ALPHA", "975 000", "", "006 VIREMENT", "", "R1/1"];
    let r = rejet(&[page_cellule_absente("12.03.2026", &[&ENTETE_PARENT, &colle], 6)]);
    assert!(r.cause.contains("cellule absente en colonne 7"), "{}", r.cause);
    // Même défaut sur tout le tableau : 7 colonnes
    let sept = ["1", "/8208", "ALPHA", "975 000", "", "006 VIREMENT", "R1/1"];
    let r = rejet(&[page(1, "12.03.2026", &[&sept])]);
    assert!(r.cause.contains("7 colonnes au lieu de 8"), "{}", r.cause);
}

#[test]
fn ligne_numerotee_d_un_tableau_sans_ses_8_colonnes_rejetee() {
    // Trait manquant entre Crédit et Code sur tout le tableau : « 12 500 006 » ne se distingue pas d'un montant,
    // rien ne dit donc que la ligne n'est pas une transaction 006
    let sept = ["1", "/8208", "ALPHA", "", "12 500 006", "", "R1/1"];
    let r = rejet(&[page(1, "12.03.2026", &[&sept])]);
    assert_eq!((r.page, r.ligne), (1, 1));
    assert!(r.cause.contains("ligne numérotée de 7 colonnes au lieu de 8"), "{}", r.cause);
    let trois = ["3", "a", "b"];
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA, &trois])]);
    assert!(r.cause.contains("ligne numérotée de 3 colonnes au lieu de 8"), "{}", r.cause);
}

#[test]
fn cellule_absente_d_une_ligne_006_rejetee_jamais_lue_comme_vide() {
    // La cellule Débit n'est pas fermée par les traits : la lire vide donnerait un débit de 0
    let r = rejet(&[page_cellule_absente("12.03.2026", &[&ENTETE_PARENT, &ALPHA], 3)]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("cellule absente en colonne 4"), "{}", r.cause);
    // Hors périmètre, une cellule absente ne rejette rien
    let autre_code = ["2", "/4001", "INTERNE", "", "12 500", "012", "", "R9/1"];
    let releve = lire(&[page_cellule_absente("12.03.2026", &[&ENTETE_PARENT, &ALPHA, &autre_code], 3)]).unwrap();
    assert_eq!(releve.transactions.len(), 1);
}

#[test]
fn ligne_numerotee_sans_cellule_de_code_rejetee() {
    // La case du code n'est pas fermée : rien ne dit que la ligne n'est pas une transaction 006
    let sans_code = ["1", "/8208", "ALPHA", "975 000", "", "", "", "R2472761/103"];
    let r = rejet(&[page_cellule_absente("12.03.2026", &[&ENTETE_PARENT, &sans_code], 5)]);
    assert!(r.cause.contains("cellule du code de transaction est absente"), "{}", r.cause);
}

#[test]
fn texte_qui_deborde_rejete_sur_une_ligne_006_seulement() {
    let autre_code = ["2", "/4001", "INTERNE", "", "12 500", "012", "", "R9/1"];
    let mut page = page(1, "12.03.2026", &[&ENTETE_PARENT, &autre_code, &ALPHA]);
    page.tableaux[0].debords = vec![3, 1, 0];
    assert_eq!(lire(std::slice::from_ref(&page)).unwrap().transactions.len(), 1);
    page.tableaux[0].debords = vec![0, 0, 2];
    let r = rejet(&[page]);
    assert_eq!((r.page, r.ligne), (1, 3));
    assert!(r.cause.contains("déborde de sa cellule (2 indice(s))"), "{}", r.cause);
}

// ── Rejets de date (D-PDF-7) ────────────────────────────────────────────────

#[test]
fn page_a_deux_jours_rejetee_jamais_datee_du_premier() {
    // Deux blocs de jours sur une page : la référence date toutes les lignes du premier jour
    let b = ["2", "/8208", "X", "6", "", "006", "", "R2/1"];
    let pages = [
        page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA]),
        page(2, "13.03.2026\nNo\n14.03.2026", &[&ENTETE_PARENT, &b]),
    ];
    let r = rejet_page(&pages);
    assert_eq!(r.page, 2);
    assert!(r.cause.contains("2 dates différentes"), "{}", r.cause);
    assert!(r.cause.contains("13/03/2026, 14/03/2026"), "{}", r.cause);
}

#[test]
fn en_tete_et_date_de_bloc_contradictoires_rejetes() {
    // Un « Date : » d'impression en pied de page passerait avant la date du bloc
    let r = rejet_page(&[page(1, "12.03.2026\nDate : 20.03.2026", &[&ENTETE_PARENT, &ALPHA])]);
    assert_eq!(r.page, 1);
    assert!(r.cause.contains("20/03/2026, 12/03/2026"), "{}", r.cause);
    let l = ["R2472761/103", "8208", "ALPHA", "975 000", "\u{2014}"];
    let r = rejet_page(&[page(1, "Date : 12/03/2026\nDate : 13/03/2026", &[&ENTETE_ENFANT, &l])]);
    assert!(r.cause.contains("12/03/2026, 13/03/2026"), "{}", r.cause);
}

#[test]
fn meme_date_ecrite_plusieurs_fois_lue() {
    let releve = lire(&[page(1, "12.03.2026\nDate : 12/03/2026\n12-03-2026", &[&ENTETE_PARENT, &ALPHA])]).unwrap();
    assert_eq!(releve.transactions[0].date, "12/03/2026");
}

#[test]
fn date_impossible_rejetee() {
    for (texte, date) in [
        ("31.02.2026", "31/02/2026"),
        ("29.02.2026", "29/02/2026"),
        ("00.03.2026", "00/03/2026"),
        ("12.13.2026", "12/13/2026"),
        ("12.03.0000", "12/03/0000"),
        ("Date : 31/04/2026", "31/04/2026"),
    ] {
        let r = rejet_page(&[page(4, texte, &[&ENTETE_PARENT, &ALPHA])]);
        assert_eq!(r.page, 4, "{texte}");
        assert!(r.cause.contains("date impossible") && r.cause.contains(date), "{texte} : {}", r.cause);
    }
    // Le 29 février d'une année bissextile existe
    let releve = lire(&[page(1, "29.02.2028", &[&ENTETE_PARENT, &ALPHA])]).unwrap();
    assert_eq!(releve.transactions[0].date, "29/02/2028");
}

#[test]
fn page_sans_ligne_aux_dates_douteuses_rejetee_aussi() {
    // Sa date vaudrait pour les lignes de la page suivante
    let b = ["2", "/8208", "X", "6", "", "006", "", "R2/1"];
    let r = rejet_page(&[page(1, "01.03.2026\n31.03.2026", &[]), page(2, "suite", &[&ENTETE_PARENT, &b])]);
    assert_eq!(r.page, 1);
    let r = rejet_page(&[page(1, "31.02.2026", &[])]);
    assert!(r.cause.contains("date impossible"), "{}", r.cause);
}

#[test]
fn nombre_de_dates_citees_borne() {
    let texte: Vec<String> = (10..=20).map(|jour| format!("{jour}.03.2026")).collect();
    let r = rejet_page(&[page(1, &texte.join("\n"), &[&ENTETE_PARENT, &ALPHA])]);
    assert!(r.cause.contains("11 dates différentes"), "{}", r.cause);
    assert!(r.cause.contains("10/03/2026, 11/03/2026, 12/03/2026, 13/03/2026, ..."), "{}", r.cause);
    assert!(!r.cause.contains("14/03/2026"), "{}", r.cause);
}

#[test]
fn date_dans_une_cellule_jamais_prise_pour_la_date_de_la_page() {
    // Page de suite sans date : la remarque « Date: 02/03/2026 » et la date seule sur une ligne de cellule ne
    // datent pas la page, ses lignes gardent la date de la page d'avant
    let b = ["2", "/8208", "X", "6", "", "006", "Virement Date: 02/03/2026", "R2/1"];
    let c = ["3", "/8208", "X\n03.03.2026", "7", "", "006", "", "R3/1"];
    let pages = [page(1, "11.03.2026", &[&ENTETE_PARENT, &ALPHA]), page_libre(2, "suite", "", &[&b, &c])];
    let dates: Vec<String> = lire(&pages).unwrap().transactions.iter().map(|t| t.date.clone()).collect();
    assert_eq!(dates, ["11/03/2026", "11/03/2026", "11/03/2026"]);
}

#[test]
fn date_placee_sous_le_debut_d_un_tableau_rejetee() {
    // Suite du 11/03 en haut de page, puis la date du 12/03 et son tableau : la référence date tout du 12/03
    let b = ["2", "/8208", "X", "6", "", "006", "", "R2/1"];
    let pages =
        [page(1, "11.03.2026", &[&ENTETE_PARENT, &ALPHA]), page_libre(2, "suite", "12.03.2026", &[&ENTETE_PARENT, &b])];
    let r = rejet_page(&pages);
    assert_eq!(r.page, 2);
    assert!(r.cause.contains("date 12/03/2026 placée sous le haut d'un tableau"), "{}", r.cause);
    // La même date au-dessus et au-dessous (en-tête et pied de page) est lue
    let pages = [page_libre(1, "12.03.2026", "Date : 12/03/2026", &[&ENTETE_PARENT, &b])];
    assert_eq!(lire(&pages).unwrap().transactions[0].date, "12/03/2026");
    // Une date de pied de page différente de celle de l'en-tête rejette
    let r = rejet_page(&[page_libre(1, "12.03.2026", "Date : 20/03/2026", &[&ENTETE_PARENT, &b])]);
    assert!(r.cause.contains("2 dates différentes"), "{}", r.cause);
}

// ── Lignes hors de tout tableau ─────────────────────────────────────────────

#[test]
fn ligne_de_transaction_hors_de_tout_tableau_rejetee() {
    // Dernière ligne sous le dernier trait du tableau : aucune cellule ne la contient
    let orpheline = "2 /8300 BANQUE DELTA BANQUE DELTA 5 000 006 suite R2472799/103";
    let r = rejet_page(&[page_libre(3, "12.03.2026", orpheline, &[&ENTETE_PARENT, &ALPHA])]);
    assert_eq!(r.page, 3);
    assert!(r.cause.contains("hors de tout tableau") && r.cause.contains("2 /8300 BANQUE DELTA"), "{}", r.cause);
    // Page sans aucun trait : tout le texte est hors tableau
    let r = rejet_page(&[page(1, &format!("12.03.2026\n{orpheline}"), &[])]);
    assert!(r.cause.contains("hors de tout tableau"), "{}", r.cause);
    // Ligne d'un relevé enfant : elle commence par un NRT de relevé
    let l = ["R2472761/103", "8208", "ALPHA", "975 000", "\u{2014}"];
    let enfant = "R2472763/202 BANQUE BETA \u{2014} 9 200 000 000";
    let r = rejet_page(&[page_libre(1, "Date : 12/03/2026", enfant, &[&ENTETE_ENFANT, &l])]);
    assert!(r.cause.contains("hors de tout tableau") && r.cause.contains("R2472763/202"), "{}", r.cause);
}

#[test]
fn texte_ordinaire_hors_des_tableaux_sans_effet() {
    // Ni un total dont un groupe de chiffres vaut 006, ni un numéro de page, ni un titre ne sont des lignes
    let apres = "Total des mouvements 1 006 000\nSolde 5 006\n3\nPage 2 sur 006";
    let avant = "12.03.2026\nRapport de transactions sur compte 4001\nR\u{e9}f\u{e9}rence R2472761";
    let releve = lire(&[page_libre(1, avant, apres, &[&ENTETE_PARENT, &ALPHA])]);
    assert_eq!(releve.unwrap().transactions.len(), 1);
}

// ── Format enfant ───────────────────────────────────────────────────────────

#[test]
fn lignes_enfant_comme_la_reference() {
    let texte = "CRCT \u{2014} Relevé 4001 | Congo | Mars 2026\nDate : 12/03/2026 | Code type transaction : 006";
    let lignes: [&[&str]; 5] = [
        &ENTETE_ENFANT,
        &["R2472761/103", "8208", "BANQUE ALPHA SA", "975 000", "\u{2014}"],
        &["R2472763/202", "", "BANQUE BETA", "\u{2014}", "9 200 000 000"],
        &["", "", "", "", ""],
        &["TOTAL", "", "", "975 000", "9 200 000 000"],
    ];
    let releve = lire(&[page(1, texte, &lignes)]).unwrap();
    assert_eq!(releve.periode, "");
    let [a, b] = releve.transactions.as_slice() else { panic!("deux transactions attendues") };
    assert_eq!(
        (a.date.as_str(), a.nrt.as_str(), a.compte_contrepartie.as_str()),
        ("12/03/2026", "R2472761/103", "8208")
    );
    assert_eq!(
        (a.libelle.as_str(), a.libelle_brut.as_str(), a.bic_brut.as_str()),
        ("BANQUE ALPHA SA", "8208 BANQUE ALPHA SA", "")
    );
    assert_eq!((a.montants.debit, a.montants.credit), (d("975000"), d("0")));
    assert_eq!((b.libelle_brut.as_str(), b.montants.credit), ("BANQUE BETA", d("9200000000")));
    assert_eq!((a.format, a.format.code()), (FormatReleve::EnfantCrct, "enfant_crct"));
    assert_eq!(releve.compte_rendu.lignes_ecartees, 3);
}

#[test]
fn ligne_enfant_sans_date_ou_incomplete_rejetee() {
    let l = ["R2472761/103", "8208", "ALPHA", "975 000", "\u{2014}"];
    let r = rejet(&[page(1, "sans date", &[&ENTETE_ENFANT, &l])]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("sans date"), "{}", r.cause);
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &l[..4]])]);
    assert!(r.cause.contains("4 colonnes au lieu de 5"), "{}", r.cause);
    let six = ["R2472761/103", "8208", "ALPHA", "", "975 000", "\u{2014}"];
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &six])]);
    assert!(r.cause.contains("6 colonnes au lieu de 5"), "{}", r.cause);
    let r = rejet(&[page_cellule_absente("Date : 12/03/2026", &[&ENTETE_ENFANT, &l], 3)]);
    assert!(r.cause.contains("cellule absente en colonne 4"), "{}", r.cause);
}

#[test]
fn ligne_enfant_sans_nrt_rejetee_jamais_ecartee() {
    // NRT vide alors que la ligne porte un montant
    let sans_nrt = ["", "8208", "ALPHA", "975 000", "\u{2014}"];
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &sans_nrt])]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("sans NRT"), "{}", r.cause);
    // Cellule du NRT non fermée par les traits
    let l = ["R2472761/103", "8208", "ALPHA", "975 000", "\u{2014}"];
    let r = rejet(&[page_cellule_absente("Date : 12/03/2026", &[&ENTETE_ENFANT, &l], 0)]);
    assert!(r.cause.contains("cellule absente en colonne 1"), "{}", r.cause);
}

#[test]
fn suite_d_un_tableau_enfant_sans_en_tete_jamais_lue_en_partie() {
    // Une ligne au NRT de relevé suffit à reconnaître la suite ; ses autres lignes sont lues comme elle, et celle
    // dont le NRT n'a pas la forme d'un NRT de relevé rejette le relevé au lieu d'être abandonnée
    let l1 = ["R2472761/103", "8208", "BANQUE ALPHA SA", "975 000", "\u{2014}"];
    let l2 = ["7131519", "", "BANQUE BETA", "\u{2014}", "5"];
    let l3 = ["R2472763/202", "", "BANQUE BETA", "\u{2014}", "9 200 000 000"];
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &l1]), page(2, "", &[&l2, &l3])]);
    assert_eq!((r.page, r.ligne), (2, 1));
    assert!(r.cause.contains("ne commence pas par R suivi d'un chiffre"), "{}", r.cause);
}

#[test]
fn suite_d_un_tableau_enfant_sans_en_tete_lue() {
    // Le tableau continue sur la page 2 sans ses en-têtes : la référence perd ces lignes, lues comme un relevé parent
    let l1 = ["R2472761/103", "8208", "BANQUE ALPHA SA", "975 000", "\u{2014}"];
    let l2 = ["R2472763/202", "", "BANQUE BETA", "\u{2014}", "9 200 000 000"];
    let total = ["TOTAL", "", "", "975 000", "9 200 000 000"];
    let pages = [page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &l1]), page(2, "", &[&l2, &total])];
    let releve = lire(&pages).unwrap();
    let lues: Vec<(&str, FormatReleve)> = releve.transactions.iter().map(|t| (t.nrt.as_str(), t.format)).collect();
    assert_eq!(lues, [("R2472761/103", FormatReleve::EnfantCrct), ("R2472763/202", FormatReleve::EnfantCrct)]);
    assert_eq!(releve.transactions[1].montants.credit, d("9200000000"));
    assert_eq!(releve.compte_rendu.lignes_ecartees, 2);
}

// ── Groupement ──────────────────────────────────────────────────────────────

#[test]
fn groupement_par_date_dans_l_ordre_de_lecture() {
    let b = ["2", "/8208", "X", "6", "", "006", "", "R2/1"];
    let c = ["3", "/8208", "X", "7", "", "006", "", "R3/1"];
    let pages = [
        page(1, "13.03.2026", &[&ENTETE_PARENT, &ALPHA]),
        page(2, "12.03.2026", &[&ENTETE_PARENT, &b]),
        page(3, "13.03.2026", &[&ENTETE_PARENT, &c]),
    ];
    let groupes = grouper_par_date(&lire(&pages).unwrap().transactions);
    let vus: Vec<(&str, Vec<&str>)> =
        groupes.iter().map(|(date, txs)| (date.as_str(), txs.iter().map(|t| t.nrt.as_str()).collect())).collect();
    assert_eq!(vus, [("13/03/2026", vec!["R2472761/103", "R3/1"]), ("12/03/2026", vec!["R2/1"])]);
    assert!(grouper_par_date(&[]).is_empty());
}
