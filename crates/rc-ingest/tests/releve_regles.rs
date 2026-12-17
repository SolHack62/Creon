//! Règles de lecture des lignes issues de la troisième relecture : cellule de montant à plusieurs lignes, lignes
//! du relevé enfant qui ne sont pas des transactions, colonne du code, ligne du NRT, date d'édition.
//!
//! Avant ces règles, chacun des cas ci-dessous était lu faux ou perdu sans trace : deux montants collés en un
//! seul, un sous-total devenu une transaction, la suite d'un tableau enfant abandonnée, toutes les lignes d'un
//! tableau aux colonnes déplacées écartées, des lignes datées du jour d'édition. Données fictives uniquement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_ingest::pdf_tableau::Tableau;
use rc_ingest::releve::{lire_pages, tableau_de_transactions, Motifs, PageReleve, Rejet, RejetLigne, Releve};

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
const BETA: [&str; 8] = ["3", "BANQUE BETA", "", "", "9 200 000", "006", "ref beta", "R2472763/202"];
const E1: [&str; 5] = ["R2472761/103", "8208", "BANQUE ALPHA SA", "975 000", "\u{2014}"];
const E2: [&str; 5] = ["R2472763/202", "", "BANQUE BETA", "\u{2014}", "9 200 000"];

fn tableau(lignes: &[&[&str]]) -> Tableau {
    let cellules = |l: &&[&str]| l.iter().map(|c| Some((*c).to_owned())).collect();
    Tableau::de_lignes(lignes.iter().map(cellules).collect())
}

fn page(numero: u32, texte: &str, lignes: &[&[&str]]) -> PageReleve {
    let tableaux = if lignes.is_empty() { Vec::new() } else { vec![tableau(lignes)] };
    PageReleve { numero, texte: texte.to_owned(), texte_avant: texte.to_owned(), texte_apres: String::new(), tableaux }
}

fn lire(pages: &[PageReleve]) -> Result<Releve, Rejet> {
    lire_pages(pages, &Motifs::nouveaux().unwrap())
}

fn rejet(pages: &[PageReleve]) -> RejetLigne {
    match lire(pages).expect_err("le relevé aurait dû être rejeté") {
        Rejet::Ligne(rejet) => rejet,
        autre => panic!("rejet d'une ligne attendu : {autre:?}"),
    }
}

fn nrts(releve: &Releve) -> Vec<&str> {
    releve.transactions.iter().map(|t| t.nrt.as_str()).collect()
}

// ── Cellule de montant à plusieurs lignes ───────────────────────────────────

#[test]
fn montant_sur_deux_lignes_rejete_jamais_colle() {
    // Collés, « 975 000 » et « 12 500 » feraient un débit de 97 500 012 500
    let mut double = ALPHA;
    double[3] = "975 000\n12 500";
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &double])]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("cellule de montant sur plusieurs lignes « 975 000 12 500 »"), "{}", r.cause);
    // Colonne du crédit, et total écrit sous le montant de la dernière ligne
    let mut credit = BETA;
    credit[4] = "9 200 000\n9 200 000";
    let r = rejet(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &credit])]);
    assert!(r.cause.contains("cellule de montant sur plusieurs lignes"), "{}", r.cause);
    // Relevé enfant
    let enfant = ["R2472761/103", "8208", "BANQUE ALPHA SA", "975 000\n975 000", "\u{2014}"];
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &enfant])]);
    assert_eq!((r.page, r.ligne), (1, 2));
    assert!(r.cause.contains("cellule de montant sur plusieurs lignes"), "{}", r.cause);
}

#[test]
fn montant_sur_deux_lignes_hors_perimetre_sans_effet() {
    let hors = ["2", "/4001", "INTERNE", "5\n6", "", "012", "", "R9/1"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA, &hors])]).unwrap();
    assert_eq!(nrts(&releve), ["R2472761/103"]);
}

// ── Lignes du relevé enfant ─────────────────────────────────────────────────

#[test]
fn ligne_enfant_qui_n_est_ni_transaction_ni_total_rejetee() {
    // La référence abandonne ces lignes sans trace ; lues, elles devenaient des transactions
    let cas: [[&str; 5]; 4] = [
        ["Sous-total", "", "", "975 000", "\u{2014}"],
        ["TOTAL GENERAL", "", "", "975 000", "9 200 000"],
        ["7131519", "8208", "NRT sans la lettre R", "1", "\u{2014}"],
        ["Rxyz", "8208", "R sans chiffre", "1", "\u{2014}"],
    ];
    for ligne in cas {
        let r = rejet(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &E1, &ligne, &E2])]);
        assert_eq!((r.page, r.ligne), (1, 3), "{ligne:?}");
        assert!(r.cause.contains("ne commence pas par R suivi d'un chiffre"), "{ligne:?} : {}", r.cause);
        assert!(r.cause.contains(ligne[0]), "{ligne:?} : {}", r.cause);
    }
}

#[test]
fn titre_dans_la_premiere_rangee_d_un_tableau_enfant_rejete() {
    let titre = ["Transactions du jour", "", "", "", ""];
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&titre, &ENTETE_ENFANT, &E1])]);
    assert_eq!((r.page, r.ligne), (1, 1));
    assert!(r.cause.contains("« Transactions du jour »"), "{}", r.cause);
}

#[test]
fn en_tete_total_et_ligne_vide_du_releve_enfant_ecartes() {
    let vide = ["", "", "", "", ""];
    let total = ["Total", "", "", "975 000", "9 200 000"];
    let releve = lire(&[page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &E1, &vide, &E2, &total])]).unwrap();
    assert_eq!(nrts(&releve), ["R2472761/103", "R2472763/202"]);
    assert_eq!(releve.compte_rendu.lignes_ecartees, 3);
}

#[test]
fn suite_d_un_tableau_enfant_dont_le_premier_libelle_dit_beneficiaire_lue() {
    // « beneficiaire » dans la première ligne faisait lire la suite comme un relevé parent : lignes perdues
    let suite = ["R2472763/202", "", "VIREMENT BENEFICIAIRE BANQUE BETA", "\u{2014}", "9 200 000"];
    let autre = ["R2472764/202", "", "BANQUE GAMMA", "5 000", "\u{2014}"];
    let pages = [page(1, "Date : 12/03/2026", &[&ENTETE_ENFANT, &E1]), page(2, "", &[&suite, &autre])];
    let releve = lire(&pages).unwrap();
    assert_eq!(nrts(&releve), ["R2472761/103", "R2472763/202", "R2472764/202"]);
    assert_eq!(releve.compte_rendu.lignes_ecartees, 1);
}

#[test]
fn ligne_au_nrt_de_releve_dans_un_tableau_parent_rejetee() {
    // Tableau enfant que rien ne fait reconnaître (6 colonnes) : ses lignes ne passent pas pour hors périmètre
    let six = ["R2472763/202", "", "BANQUE BETA", "\u{2014}", "9 200 000", ""];
    let r = rejet(&[page(1, "Date : 12/03/2026", &[&six])]);
    assert_eq!((r.page, r.ligne), (1, 1));
    assert!(r.cause.contains("commence par le NRT R2472763/202"), "{}", r.cause);
}

// ── Colonne du code ─────────────────────────────────────────────────────────

#[test]
fn huit_colonnes_dans_un_autre_ordre_rejetees() {
    // Sixième colonne « Devise » : chaque ligne y porte « XAF », et toutes étaient écartées sans trace
    let entete = ["No", "Date valeur", "Beneficiaire", "Debit", "Credit", "Devise", "Code type", "NRT"];
    let ligne = ["1", "12.03.2026", "BANQUE ALPHA SA", "975 000", "", "XAF", "012", "R2472761/103"];
    let r = rejet(&[page(1, "12.03.2026", &[&entete, &ligne])]);
    assert_eq!((r.page, r.ligne), (1, 1));
    assert!(r.cause.contains("sixième colonne intitulée « Devise »"), "{}", r.cause);
    // Sans en-têtes (page de suite) : la ligne numérotée dont le code n'est pas un code rejette
    let r = rejet(&[page(1, "12.03.2026", &[&ligne])]);
    assert_eq!((r.page, r.ligne), (1, 1));
    assert!(r.cause.contains("porte « XAF », qui n'est pas un code"), "{}", r.cause);
}

#[test]
fn en_tete_du_code_sur_deux_lignes_reconnu() {
    let mut entete = ENTETE_PARENT;
    entete[5] = "Code type\ntransaction";
    let releve = lire(&[page(1, "12.03.2026", &[&entete, &ALPHA])]).unwrap();
    assert_eq!(nrts(&releve), ["R2472761/103"]);
}

#[test]
fn autres_codes_hors_perimetre_meme_reunis() {
    // Deux lignes hors périmètre réunies par un trait manquant : rien à lire, rien à rejeter
    let reunies = ["2", "/4001", "INTERNE", "5", "", "012\n013", "", "R9/1"];
    let sans_code = ["4", "/4001", "INTERNE", "5", "", "", "", "R9/2"];
    let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA, &reunies, &sans_code])]).unwrap();
    assert_eq!(nrts(&releve), ["R2472761/103"]);
    assert_eq!(releve.compte_rendu.lignes_ecartees, 3);
}

// ── Ligne du NRT ────────────────────────────────────────────────────────────

#[test]
fn nrt_de_releve_prefere_a_une_ligne_qui_commence_par_r() {
    let mut ligne = ALPHA;
    for (cellule, attendu) in [
        ("REF 7131519\nR2472761/103", "R2472761/103"),
        ("7131519\nR2472761/103", "R2472761/103"),
        ("7131519\nRABC", "RABC"),
        ("7131519\n555", "7131519"),
    ] {
        ligne[7] = cellule;
        let releve = lire(&[page(1, "12.03.2026", &[&ENTETE_PARENT, &ligne])]).unwrap();
        assert_eq!(nrts(&releve), [attendu], "{cellule:?}");
    }
}

// ── Dates ───────────────────────────────────────────────────────────────────

#[test]
fn date_d_edition_seule_sur_une_page_de_suite_rejetee() {
    // Page 2 : suite du bloc du 12.03.2026 ; son en-tête ne porte que la date d'édition
    let pages = [page(1, "12.03.2026", &[&ENTETE_PARENT, &ALPHA]), page(2, "Date : 31/03/2026", &[&BETA])];
    let r = rejet(&pages);
    assert_eq!((r.page, r.ligne), (2, 1));
    assert!(r.cause.contains("seule mention « Date : 31/03/2026 »"), "{}", r.cause);
    // La mention reste en vigueur sur les pages suivantes tant qu'aucun bloc ne la remplace
    let pages = [page(1, "Date : 31/03/2026", &[]), page(2, "suite", &[&ENTETE_PARENT, &ALPHA])];
    let r = rejet(&pages);
    assert_eq!((r.page, r.ligne), (2, 2));
    assert!(r.cause.contains("seule mention"), "{}", r.cause);
}

#[test]
fn mention_date_sans_ligne_006_sans_effet() {
    let hors = ["2", "/4001", "INTERNE", "5", "", "012", "", "R9/1"];
    let pages = [page(1, "Date : 31/03/2026", &[&ENTETE_PARENT, &hors]), page(2, "12.03.2026", &[&ALPHA])];
    let releve = lire(&pages).unwrap();
    assert_eq!(releve.transactions[0].date, "12/03/2026");
}

#[test]
fn releve_enfant_date_par_la_mention_ou_par_un_bloc() {
    for texte in ["Date : 12/03/2026", "12.03.2026"] {
        let releve = lire(&[page(1, texte, &[&ENTETE_ENFANT, &E1])]).unwrap();
        assert_eq!(releve.transactions[0].date, "12/03/2026", "{texte}");
    }
}

#[test]
fn mention_date_reconnue_en_debut_de_mot_seulement() {
    let m = Motifs::nouveaux().unwrap();
    assert!(m.dates("Update: 01/02/2026").is_empty());
    assert!(m.dates("Validate - 01/02/2026").is_empty());
    assert_eq!(m.dates("Edition - Date: 01/02/2026"), ["01/02/2026"]);
    assert_eq!(m.dates("DATE : 01.02.2026"), ["01/02/2026"]);
    assert_eq!(m.dates_de_bloc("Date : 01/02/2026\n 02.02.2026 \nle 03.02.2026"), ["02/02/2026"]);
}

// ── Tableau de transactions ─────────────────────────────────────────────────

#[test]
fn cartouche_d_en_tete_distingue_d_un_tableau_de_transactions() {
    let m = Motifs::nouveaux().unwrap();
    let cartouche: [&[&str]; 2] = [&["Compte", "4001"], &["Devise", "XAF"]];
    assert!(!tableau_de_transactions(&tableau(&cartouche), &m));
    assert!(!tableau_de_transactions(&Tableau::default(), &m));
    assert!(tableau_de_transactions(&tableau(&[&ENTETE_PARENT]), &m));
    assert!(tableau_de_transactions(&tableau(&[&ENTETE_ENFANT]), &m));
    assert!(tableau_de_transactions(&tableau(&[&BETA]), &m));
    assert!(tableau_de_transactions(&tableau(&[&["Suite", "", "", "", ""], &E2]), &m));
}
