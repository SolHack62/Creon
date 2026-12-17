//! Opérateurs de dessin que `pdf-extract` ignore, lus par `parse_pdf` sur des PDF bruts.
//!
//! La bibliothèque ne rend ni les chemins peints par `B`, `B*`, `b`, `b*`, `s` et `f*`, ni les textes montrés par
//! `'` et `"`. Avant la troisième relecture, un tableau dessiné cellule par cellule avec `re B` n'était pas vu
//! (relevé lu sans aucune transaction, ou rejeté), et un NRT montré par `'` était remplacé par le texte voisin.
//! Le lecteur réécrit ces opérateurs en opérateurs équivalents avant de donner le contenu à la bibliothèque.
//! Données fictives uniquement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_arithmetic)]

mod atelier;

use atelier::{alpha, beta, en_tete, grille, lire_une_page, lues, pages_image, rangees, t, y_trait};
use atelier::{ALPHA, BETA, ENTETE, RANGEE, XS};

/// Tableau dont chaque cellule est un rectangle peint par `operateur`, puis les textes.
fn cellules_par(operateur: &str, lignes: &[Vec<&str>]) -> String {
    let mut contenu = String::from("0.5 w 0.9 g\n");
    for rang in 0..lignes.len() {
        for colonne in 0..8 {
            let (x, largeur) = (XS[colonne], XS[colonne + 1] - XS[colonne]);
            contenu += &format!("{x} {} {largeur} {RANGEE} re {operateur}\n", y_trait(rang + 1));
        }
    }
    contenu + "0 g\n" + &rangees(&XS, lignes)
}

fn releve_par(operateur: &str) -> String {
    let lignes = [ENTETE.to_vec(), ALPHA.to_vec(), BETA.to_vec()];
    format!("{}{}", en_tete("12.03.2026"), cellules_par(operateur, &lignes))
}

#[test]
fn cellules_remplies_et_tracees_d_un_seul_operateur_lues() {
    // `re B` : fond et bord d'un seul opérateur, comme FPDF ou TCPDF
    for operateur in ["B", "B*", "b", "b*", "s"] {
        assert_eq!(lues(&lire_une_page(&releve_par(operateur))), [alpha(), beta()], "opérateur {operateur}");
    }
}

#[test]
fn cellules_tracees_par_b_avec_le_numero_sur_une_autre_ligne_de_base_lues() {
    // Sans tableau reconnu, plus aucune ligne de texte ne commençait par le numéro : aucune transaction, aucun rejet
    let sans_numero = |ligne: [&'static str; 8]| {
        let mut ligne = ligne.to_vec();
        ligne[0] = "";
        ligne
    };
    let lignes = [ENTETE.to_vec(), sans_numero(ALPHA), sans_numero(BETA)];
    let mut contenu = format!("{}{}", en_tete("12.03.2026"), cellules_par("B", &lignes));
    contenu += &t(XS[0] + 3.0, y_trait(1) - 13.0, "1");
    contenu += &t(XS[0] + 3.0, y_trait(2) - 13.0, "3");

    assert_eq!(lues(&lire_une_page(&contenu)), [alpha(), beta()]);
}

#[test]
fn traits_en_rectangles_fins_remplis_par_la_regle_pair_impair_lus() {
    // `re f*`, comme l'export PDF de Word
    let lignes = [ENTETE.to_vec(), ALPHA.to_vec(), BETA.to_vec()];
    let mut contenu = en_tete("12.03.2026");
    for rang in 0..=3 {
        contenu += &format!("{} {} {} 0.5 re f*\n", XS[0], y_trait(rang), XS[8] - XS[0]);
    }
    for x in XS {
        contenu += &format!("{x} {} 0.5 {} re f*\n", y_trait(3), RANGEE * 3.0);
    }
    contenu += &rangees(&XS, &lignes);

    assert_eq!(lues(&lire_une_page(&contenu)), [alpha(), beta()]);
}

/// Relevé d'une ligne 006 dont la cellule du NRT est écrite par `texte_du_nrt`.
fn releve_au_nrt_ecrit_par(texte_du_nrt: &str) -> String {
    let mut ligne = ALPHA.to_vec();
    ligne[7] = "";
    let lignes = [ENTETE.to_vec(), ligne];
    let position = format!("{} {} Td", XS[7] + 3.0, y_trait(1) - 9.0);
    format!(
        "{}{}{}BT /F1 7 Tf 8 TL {position} {texte_du_nrt} ET\n",
        en_tete("12.03.2026"),
        grille(&XS, 2),
        rangees(&XS, &lignes)
    )
}

#[test]
fn texte_montre_par_l_apostrophe_lu() {
    // La ligne `R...` du NRT est montrée par `'` : elle était perdue et le NRT lu « 7131519 »
    let contenu = releve_au_nrt_ecrit_par("(7131519) Tj (R2472761/103) '");

    assert_eq!(lues(&lire_une_page(&contenu)), [alpha()]);
}

#[test]
fn texte_montre_par_le_guillemet_lu() {
    let contenu = releve_au_nrt_ecrit_par("(7131519) Tj 0 0 (R2472761/103) \"");

    assert_eq!(lues(&lire_une_page(&contenu)), [alpha()]);
}

#[test]
fn texte_invisible_montre_par_l_apostrophe_classe_la_page_image() {
    let contenu = releve_au_nrt_ecrit_par("3 Tr (7131519) Tj (R2472761/103) '");

    assert_eq!(pages_image(&lire_une_page(&contenu)), [1]);
}

#[test]
fn guillemet_sans_ses_trois_operandes_rejete() {
    let contenu = releve_au_nrt_ecrit_par("(7131519) Tj (R2472761/103) \"");

    let lecture = lire_une_page(&contenu);

    assert!(atelier::cause(&lecture).contains("sans ses trois opérandes"), "{lecture:?}");
}
