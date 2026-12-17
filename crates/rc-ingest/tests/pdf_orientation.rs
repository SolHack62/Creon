//! Orientation de la page et du texte, lue par `parse_pdf` sur des PDF bruts.
//!
//! `pdf-extract` ne connaît pas la rotation d'affichage d'une page (`/Rotate`). Avant la troisième relecture, un
//! relevé paysage rangé dans une page portrait tournée de 90 degrés, la manière courante de le faire, était lu
//! sans aucune transaction et sans rejet. Un texte tourné ou en miroir, rangé par abscisse, se lirait dans le
//! désordre, chiffres compris. Données fictives uniquement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_arithmetic)]

mod atelier;

use atelier::{alpha, beta, cause, lire_une_page, lues, pages_image, releve_parent, texte_en, y_trait};
use atelier::{Atelier, Lecture, ALPHA, BETA, HORS, XS};
use pdf_extract::Object;
use rc_ingest::pdf::parse_pdf;

/// Relevé paysage (842 x 595) dessiné sous la transformation `cm`, dans une page de boîte `boite` tournée de
/// `rotation` degrés à l'affichage.
fn page_tournee(cm: &str, boite: [i64; 4], rotation: i64) -> Lecture {
    let contenu = format!("q {cm} cm\n{}Q\n", releve_parent("12.03.2026", &[ALPHA, HORS, BETA]));
    let mut atelier = Atelier::nouveau();
    let flux = atelier.flux(Vec::new(), contenu.as_bytes());
    let ressources = atelier.ressources(Vec::new());
    atelier.page_de(Object::Reference(flux), ressources, boite, vec![("Rotate", Object::Integer(rotation))]);
    parse_pdf(&atelier.octets(), "essai.pdf")
}

const PORTRAIT: [i64; 4] = [0, 0, 595, 842];
const PAYSAGE: [i64; 4] = [0, 0, 842, 595];

#[test]
fn page_portrait_tournee_de_90_degres_au_contenu_redresse_lue() {
    assert_eq!(lues(&page_tournee("0 1 -1 0 595 0", PORTRAIT, 90)), [alpha(), beta()]);
}

#[test]
fn page_portrait_tournee_de_270_degres_au_contenu_redresse_lue() {
    assert_eq!(lues(&page_tournee("0 -1 1 0 0 842", PORTRAIT, 270)), [alpha(), beta()]);
    assert_eq!(lues(&page_tournee("0 -1 1 0 0 842", PORTRAIT, -90)), [alpha(), beta()]);
}

#[test]
fn page_tournee_de_180_degres_au_contenu_redresse_lue() {
    assert_eq!(lues(&page_tournee("-1 0 0 -1 842 595", PAYSAGE, 180)), [alpha(), beta()]);
}

#[test]
fn page_tournee_dont_le_contenu_se_lit_de_travers_rejetee() {
    // Le contenu n'est pas redressé : à l'écran, le relevé est couché sur le côté
    let lecture = page_tournee("1 0 0 1 0 0", PAYSAGE, 90);

    assert!(cause(&lecture).contains("texte tourné ou en miroir"), "{lecture:?}");
}

#[test]
fn rotation_de_page_hors_des_quarts_de_tour_rejetee() {
    let lecture = page_tournee("1 0 0 1 0 0", PAYSAGE, 45);

    assert!(cause(&lecture).contains("multiple de 90 degrés"), "{lecture:?}");
}

#[test]
fn contenu_retourne_sans_rotation_de_page_rejete() {
    // Tête en bas : rangés par abscisse, les chiffres d'un montant se liraient à l'envers
    let lecture = page_tournee("-1 0 0 -1 842 595", PAYSAGE, 0);

    assert!(cause(&lecture).contains("texte tourné ou en miroir"), "{lecture:?}");
}

fn releve_et(ajout: &str) -> Lecture {
    lire_une_page(&format!("{}{ajout}", releve_parent("12.03.2026", &[ALPHA, HORS, BETA])))
}

#[test]
fn mention_verticale_dans_la_marge_rejetee_avec_sa_cause() {
    let lecture = releve_et("BT /F1 6 Tf 0 1 -1 0 20 440 Tm (Ref. document 2026/03/4001) Tj ET\n");

    assert!(cause(&lecture).contains("page 1 : texte tourné ou en miroir"), "{lecture:?}");
}

#[test]
fn filigrane_en_travers_rejete_avec_sa_cause() {
    let lecture = releve_et("BT /F1 40 Tf 0.866 0.5 -0.5 0.866 250 330 Tm (DUPLICATA 2) Tj ET\n");

    assert!(cause(&lecture).contains("texte tourné ou en miroir"), "{lecture:?}");
}

#[test]
fn chiffre_d_un_filigrane_tourne_dans_une_cellule_de_montant_rejete() {
    let filigrane =
        format!("BT /F1 8 Tf 0.866 0.5 -0.5 0.866 {} {} Tm (COPIE 2) Tj ET\n", XS[4] - 22.0, y_trait(1) - 26.0);

    let lecture = lire_une_page(&format!("{}{filigrane}", releve_parent("12.03.2026", &[ALPHA])));

    assert!(cause(&lecture).contains("texte tourné ou en miroir"), "{lecture:?}");
}

#[test]
fn texte_penche_en_faux_italique_lu() {
    // Cisaillement horizontal : la ligne d'écriture reste horizontale
    let lecture = releve_et("BT /F1 9 Tf 1 0 0.2 1 30 540 Tm (Releve certifie conforme) Tj ET\n");

    assert_eq!(lues(&lecture), [alpha(), beta()]);
}

#[test]
fn texte_de_moins_d_un_point_classe_la_page_image() {
    // Illisible à l'écran, il datait la page
    let cache = texte_en(400.0, 530.0, 0.01, "Date : 15/03/2026");

    let lecture = lire_une_page(&format!("{}{cache}", releve_parent("", &[ALPHA])));

    assert_eq!(pages_image(&lecture), [1]);
}
