//! Règles de lecture des lignes et des dates issues de la troisième relecture, vérifiées sur des PDF bruts lus
//! par `parse_pdf` : faux gras, traits de tableau manquants, colonnes déplacées, cartouche d'en-tête, dates
//! d'édition. Les mêmes règles sont vérifiées ligne par ligne dans `releve_regles.rs`.
//! Données fictives uniquement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_arithmetic)]

mod atelier;

use atelier::{alpha, beta, cellule, en_tete, grille, lire_une_page, lues, rangees, releve_parent, t, y_trait};
use atelier::{Atelier, Lecture, ALPHA, BETA, ENTETE, HORS, XS};
use rc_ingest::pdf::{parse_pdf, ErreurPdf};

fn rejet_de_ligne(lecture: &Lecture) -> (u32, usize, &str) {
    match lecture {
        Err(ErreurPdf::LigneIncomplete { page, ligne, cause, .. }) => (*page, *ligne, cause),
        autre => panic!("rejet d'une ligne attendu : {autre:?}"),
    }
}

fn rejet_de_page(lecture: &Lecture) -> (u32, &str) {
    match lecture {
        Err(ErreurPdf::PageDouteuse { page, cause, .. }) => (*page, cause),
        autre => panic!("rejet d'une page attendu : {autre:?}"),
    }
}

fn doubles(lecture: &Lecture) -> usize {
    lecture.as_ref().expect("lecture attendue").compte_rendu.caracteres_doubles
}

/// Relevé valide d'une page, suivi de `ajout`.
fn releve_avec(ajout: &str) -> Lecture {
    lire_une_page(&format!("{}{ajout}", releve_parent("12.03.2026", &[ALPHA, HORS, BETA])))
}

// ── Faux gras ───────────────────────────────────────────────────────────────

#[test]
fn releve_sans_faux_gras_sans_caractere_double() {
    // Chiffres et lettres répétés (« 000 », « 9 200 000 », « RR ») ne sont pas des doublons
    let lecture = releve_avec("");
    assert_eq!(lues(&lecture), [alpha(), beta()]);
    assert_eq!(doubles(&lecture), 0);
}

#[test]
fn montant_en_faux_gras_lu_une_fois_et_compte() {
    // Le montant tracé deux fois à 0,3 point d'écart était lu 997755000000
    let lecture = releve_avec(&t(XS[3] + 3.3, y_trait(1) - 9.0, "975 000"));
    assert_eq!(lues(&lecture), [alpha(), beta()]);
    assert_eq!(doubles(&lecture), 6);
}

#[test]
fn ligne_entiere_en_faux_gras_lue() {
    // Code « 000066 » et NRT doublé : la ligne passait pour hors périmètre et disparaissait sans trace
    let mut ajout = String::new();
    for (colonne, texte) in ALPHA.iter().enumerate() {
        ajout += &cellule(XS[colonne] + 0.3, 1, texte);
    }
    let lecture = releve_avec(&ajout);
    assert_eq!(lues(&lecture), [alpha(), beta()]);
    let attendus: usize = ALPHA.iter().map(|texte| texte.chars().filter(|c| !c.is_whitespace()).count()).sum();
    assert_eq!(doubles(&lecture), attendus);
}

#[test]
fn faux_gras_decale_en_hauteur_lu_une_fois() {
    let lecture = releve_avec(&t(XS[3] + 3.2, y_trait(1) - 9.2, "975 000"));
    assert_eq!(lues(&lecture), [alpha(), beta()]);
    assert_eq!(doubles(&lecture), 6);
}

// ── Traits manquants ────────────────────────────────────────────────────────

/// Grille dont un trait horizontal est tracé en morceaux : `coupes` donne, par rang de trait, les intervalles de
/// colonnes tracés.
fn grille_coupee(rangees: usize, coupes: &[(usize, Vec<(usize, usize)>)]) -> String {
    let mut contenu = String::from("0.5 w\n");
    for rang in 0..=rangees {
        let morceaux = coupes.iter().find(|(r, _)| *r == rang).map_or(vec![(0, 8)], |(_, m)| m.clone());
        for (de, vers) in morceaux {
            contenu += &format!("{} {y} m {} {y} l S\n", XS[de], XS[vers], y = y_trait(rang));
        }
    }
    for x in XS {
        contenu += &format!("{x} {} m {x} {} l S\n", y_trait(0), y_trait(rangees));
    }
    contenu
}

#[test]
fn montants_de_deux_lignes_reunis_par_un_trait_partiel_rejetes() {
    // Le trait entre la ligne 006 et la ligne 012 manque sous Débit et Crédit : « 975 000 » et « 12 500 » réunis
    let autre =
        ["2", "/4001\nTRESOR", "ECRITURE INTERNE", "12 500", "", "012", "Hors perimetre", "7131520\nR2472762/103"];
    let lignes = vec![ENTETE.to_vec(), ALPHA.to_vec(), autre.to_vec()];
    let grille = grille_coupee(3, &[(2, vec![(0, 3), (5, 8)])]);
    let lecture = lire_une_page(&format!("{}{grille}{}", en_tete("12.03.2026"), rangees(&XS, &lignes)));
    let (page, ligne, cause) = rejet_de_ligne(&lecture);
    assert_eq!((page, ligne), (1, 2));
    assert!(cause.contains("cellule de montant sur plusieurs lignes « 975 000 12 500 »"), "{cause}");
}

#[test]
fn total_sans_trait_sous_la_derniere_ligne_rejete() {
    // Le total écrit sous la dernière ligne 006, sans trait entre les deux, doublait son débit
    let total = ["", "", "", "975 000", "", "", "", ""];
    let lignes = vec![ENTETE.to_vec(), ALPHA.to_vec(), total.to_vec()];
    let grille = grille_coupee(3, &[(2, Vec::new())]);
    let lecture = lire_une_page(&format!("{}{grille}{}", en_tete("12.03.2026"), rangees(&XS, &lignes)));
    let (page, ligne, cause) = rejet_de_ligne(&lecture);
    assert_eq!((page, ligne), (1, 2));
    assert!(cause.contains("cellule de montant sur plusieurs lignes"), "{cause}");
}

// ── Colonnes déplacées ──────────────────────────────────────────────────────

#[test]
fn huit_colonnes_dans_un_autre_ordre_rejetees() {
    let entete = ["No", "Date valeur", "Beneficiaire", "Debit", "Credit", "Devise", "Code type", "NRT"];
    let ligne = ["1", "12.03.2026", "BANQUE ALPHA SA", "975 000", "", "XAF", "006", "R2472761/103"];
    let lignes = vec![entete.to_vec(), ligne.to_vec()];
    let lecture = lire_une_page(&format!("{}{}{}", en_tete("12.03.2026"), grille(&XS, 2), rangees(&XS, &lignes)));
    let (page, ligne, cause) = rejet_de_ligne(&lecture);
    assert_eq!((page, ligne), (1, 1));
    assert!(cause.contains("sixième colonne intitulée « Devise »"), "{cause}");
}

// ── Dates ───────────────────────────────────────────────────────────────────

#[test]
fn cartouche_d_en_tete_au_dessus_de_la_date_sans_effet() {
    // Cartouche de 2 x 2 cellules en haut à droite, au-dessus de la date du bloc : il faisait rejeter le relevé
    let mut cartouche = String::new();
    for y in [590.0, 575.0, 560.0] {
        cartouche += &format!("600 {y} m 800 {y} l S\n");
    }
    for x in [600.0, 700.0, 800.0] {
        cartouche += &format!("{x} 590 m {x} 560 l S\n");
    }
    for (x, y, texte) in
        [(603.0, 579.0, "Compte"), (703.0, 579.0, "4001"), (603.0, 564.0, "Devise"), (703.0, 564.0, "XAF")]
    {
        cartouche += &t(x, y, texte);
    }
    assert_eq!(lues(&releve_avec(&cartouche)), [alpha(), beta()]);
}

#[test]
fn date_sous_le_tableau_de_transactions_toujours_rejetee() {
    // Limite gardée : une date seule sur sa ligne en pied de page ne se distingue pas d'un second bloc journalier
    let lecture = releve_avec(&t(700.0, 20.0, "31/03/2026"));
    let (page, cause) = rejet_de_page(&lecture);
    assert_eq!(page, 1);
    assert!(cause.contains("2 dates différentes"), "{cause}");
    // De même une date d'impression « Date : » placée à côté de la date du bloc
    let lecture = releve_avec(&t(650.0, 570.0, "Date : 31/03/2026"));
    assert!(rejet_de_page(&lecture).1.contains("2 dates différentes"));
    // Un pied de page ordinaire ne date rien
    let pied = format!("{}{}", t(400.0, 20.0, "Page 1/3"), t(650.0, 20.0, "Edite le 31/03/2026 a 14:05"));
    assert_eq!(lues(&releve_avec(&pied)), [alpha(), beta()]);
}

#[test]
fn date_d_edition_seule_sur_une_page_de_suite_rejetee() {
    // Page 2 : suite du bloc du 12.03.2026 ; son en-tête ne porte que « Date : 31/03/2026 »
    let suite = format!("{}{}{}", t(30.0, 520.0, "Date : 31/03/2026"), grille(&XS, 1), rangees(&XS, &[BETA.to_vec()]));
    let mut atelier = Atelier::nouveau();
    atelier.page(&releve_parent("12.03.2026", &[ALPHA]), Vec::new());
    atelier.page(&suite, Vec::new());
    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");
    let (page, ligne, cause) = rejet_de_ligne(&lecture);
    assert_eq!((page, ligne), (2, 1));
    assert!(cause.contains("seule mention « Date : 31/03/2026 »"), "{cause}");
}
