//! Objets appelés par `Do` : images, formulaires et flux quelconques, lus par `parse_pdf` sur des PDF bruts.
//!
//! `pdf-extract` déroule comme un formulaire tout objet que `Do` désigne, sans regarder son sous-type, et repart
//! des ressources de l'appelant quand le formulaire n'en a pas. Avant la troisième relecture, trois fichiers de
//! moins d'un kilo-octet faisaient déborder la pile du fil d'extraction : le programme s'arrêtait au lieu de
//! rendre un rejet. Données fictives uniquement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_arithmetic)]

mod atelier;

use atelier::{alpha, beta, boite_formulaire, cause, cellule, dictionnaire, en_tete, grille, lues, nom};
use atelier::{pages_image, rangees, releve_parent, Atelier, ALPHA, BETA, ENTETE, RANGEE, XS};
use pdf_extract::Object;
use rc_ingest::pdf::parse_pdf;

const TEXTE: &str = "BT /F1 12 Tf 72 500 Td (TRESOR PUBLIC DU CONGO) Tj ET\n";
const TEXTE_INVISIBLE: &str = "BT 3 Tr /F1 12 Tf 72 400 Td (Date : 15/03/2026) Tj ET\n";

fn image(atelier: &mut Atelier, largeur: i64, espace: &str, octets: &[u8]) -> pdf_extract::ObjectId {
    atelier.flux(
        vec![
            ("Type", nom("XObject")),
            ("Subtype", nom("Image")),
            ("Width", Object::Integer(largeur)),
            ("Height", Object::Integer(1)),
            ("ColorSpace", nom(espace)),
            ("BitsPerComponent", Object::Integer(8)),
        ],
        octets,
    )
}

#[test]
fn panique_de_la_bibliotheque_rendue_en_rejet() {
    // `Tj` sans police choisie : `pdf-extract` panique
    let mut atelier = Atelier::nouveau();
    atelier.page("BT 72 500 Td (sans police) Tj ET", Vec::new());

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("la bibliothèque de lecture a échoué"), "{lecture:?}");
}

#[test]
fn image_dont_les_octets_rappellent_l_image_lue_sans_arret_du_programme() {
    let mut atelier = Atelier::nouveau();
    let rappel = image(&mut atelier, 1, "DeviceGray", b"/X1 Do\n");
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", rappel)]);

    let releve = parse_pdf(&atelier.octets(), "essai.pdf").unwrap();

    assert_eq!((releve.compte_rendu.pages, releve.transactions.len()), (1, 0));
}

#[test]
fn flux_sans_sous_type_appele_par_do_rejete() {
    let mut atelier = Atelier::nouveau();
    let flux = atelier.flux(Vec::new(), b"/X1 Do\n");
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", flux)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("ni une image ni un formulaire"), "{lecture:?}");
}

#[test]
fn formulaire_sans_ressources_inoffensif_page_1_et_recursif_page_2_rejete() {
    // Le formulaire hérite des objets de la page : `/X2` est un autre formulaire page 1, lui-même page 2
    let mut atelier = Atelier::nouveau();
    let herite = atelier.formulaire_sans_ressources("/X2 Do\n");
    let inoffensif = atelier.formulaire(TEXTE, Vec::new());
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", herite), ("X2", inoffensif)]);
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", herite), ("X2", herite)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("page 2") && cause(&lecture).contains("formulaires imbriqués"), "{lecture:?}");
}

#[test]
fn texte_invisible_derriere_un_formulaire_sans_ressources_deja_vu_classe_la_page_image() {
    let mut atelier = Atelier::nouveau();
    let herite = atelier.formulaire_sans_ressources("/X2 Do\n");
    let visible = atelier.formulaire(TEXTE, Vec::new());
    let invisible = atelier.formulaire(TEXTE_INVISIBLE, Vec::new());
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", herite), ("X2", visible)]);
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", herite), ("X2", invisible)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert_eq!(pages_image(&lecture), [2]);
}

#[test]
fn profondeurs_permises_par_les_limites_tiennent_dans_la_pile() {
    // 8 formulaires imbriqués, chacun avec 2 000 `q` ouverts et un tableau imbriqué 99 fois (limite de lopdf)
    let imbrique = format!("{}{} TJ\n", "[".repeat(99), "]".repeat(99));
    let pile_q = "q ".repeat(2_000);
    let mut atelier = Atelier::nouveau();
    let mut formulaire = atelier.formulaire(&format!("{pile_q}{imbrique}{TEXTE}"), Vec::new());
    for _ in 1..8 {
        formulaire = atelier.formulaire(&format!("{pile_q}{imbrique}/X1 Do\n"), vec![("X1", formulaire)]);
    }
    atelier.page(&format!("{TEXTE}BT /F1 7 Tf {imbrique} ET /X1 Do\n"), vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(lecture.is_ok(), "{lecture:?}");
}

#[test]
fn octets_d_image_en_forme_de_tableau_jamais_lus_comme_du_texte() {
    // Les octets de l'image sont un relevé complet : un lecteur de PDF affiche une bande de pixels
    let cache = format!("{}{}", grille(&XS, 2), rangees(&XS, &[ENTETE.to_vec(), ALPHA.to_vec()]));
    let mut atelier = Atelier::nouveau();
    let bande = image(&mut atelier, i64::try_from(cache.len()).unwrap(), "DeviceGray", cache.as_bytes());
    atelier.page(&format!("{}q 200 0 0 2 30 30 cm /I1 Do Q\n", en_tete("12.03.2026")), vec![("I1", bande)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert_eq!(lues(&lecture), []);
}

#[test]
fn logo_dont_les_octets_feraient_paniquer_la_bibliotheque_releve_lu() {
    // Pixels gris et un pixel vert : lus comme un contenu, ils forment l'opérateur `m` sans opérande
    let mut pixels = vec![b'm'; 30];
    pixels.extend_from_slice(&[32, 109, 32]);
    pixels.extend(vec![b'm'; 27]);
    let mut atelier = Atelier::nouveau();
    let logo = image(&mut atelier, 20, "DeviceRGB", &pixels);
    let page = format!("q 60 0 0 20 740 560 cm /I1 Do Q\n{}", releve_parent("12.03.2026", &[ALPHA, BETA]));
    atelier.page(&page, vec![("I1", logo)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert_eq!(lues(&lecture), [alpha(), beta()]);
}

// ── Formulaires que la bibliothèque place ou décode autrement que la page ───

/// Police Helvetica dont le codage permute les chiffres (0 et 9, 1 et 8, ...).
fn police_aux_chiffres_permutes(atelier: &mut Atelier) -> pdf_extract::ObjectId {
    let noms = ["nine", "eight", "seven", "six", "five", "four", "three", "two", "one", "zero"];
    let mut differences = vec![Object::Integer(48)];
    differences.extend(noms.iter().map(|n| nom(n)));
    let codage = dictionnaire(vec![
        ("Type", nom("Encoding")),
        ("BaseEncoding", nom("WinAnsiEncoding")),
        ("Differences", Object::Array(differences)),
    ]);
    atelier.ajouter(Object::Dictionary(dictionnaire(vec![
        ("Type", nom("Font")),
        ("Subtype", nom("Type1")),
        ("BaseFont", nom("Helvetica")),
        ("Encoding", Object::Dictionary(codage)),
    ])))
}

/// Formulaire qui écrit le débit « 975 000 » avec sa propre police `/F1`, aux chiffres permutés : la page
/// affiche « 024 999 ».
fn formulaire_au_debit_permute(atelier: &mut Atelier) -> pdf_extract::ObjectId {
    let police = police_aux_chiffres_permutes(atelier);
    let polices = dictionnaire(vec![("F1", Object::Reference(police))]);
    let ressources = Object::Dictionary(dictionnaire(vec![("Font", Object::Dictionary(polices))]));
    atelier.flux(
        vec![
            ("Type", nom("XObject")),
            ("Subtype", nom("Form")),
            ("BBox", boite_formulaire()),
            ("Resources", ressources),
        ],
        cellule(XS[3], 1, "975 000").as_bytes(),
    )
}

fn alpha_sans_debit() -> [&'static str; 8] {
    let mut ligne = ALPHA;
    ligne[3] = "";
    ligne
}

#[test]
fn police_du_formulaire_homonyme_de_celle_de_la_page_rejetee() {
    // `pdf-extract` garde la première police vue sous un nom : le débit affiché 24 999 était lu 975 000
    let mut atelier = Atelier::nouveau();
    let formulaire = formulaire_au_debit_permute(&mut atelier);
    let page = format!("{}/X1 Do\n", releve_parent("12.03.2026", &[alpha_sans_debit()]));
    atelier.page(&page, vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("police /F1 qui désigne deux polices différentes"), "{lecture:?}");
}

#[test]
fn police_homonyme_rejetee_aussi_quand_le_formulaire_a_deja_ete_parcouru() {
    // Page 1 : le formulaire seul, sa police est la seule vue sous `/F1`. Page 2 : la page choisit d'abord la sienne
    let mut atelier = Atelier::nouveau();
    let formulaire = formulaire_au_debit_permute(&mut atelier);
    atelier.page("/X1 Do\n", vec![("X1", formulaire)]);
    let page = format!("{}/X1 Do\n", releve_parent("12.03.2026", &[alpha_sans_debit()]));
    atelier.page(&page, vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("page 2") && cause(&lecture).contains("deux polices différentes"), "{lecture:?}");
}

#[test]
fn tableau_dans_un_formulaire_place_par_cm_rejete() {
    // `pdf-extract` repart de l'identité dans le formulaire : le tableau serait lu 300 points trop haut
    let tableau = format!("{}{}", grille(&XS, 3), rangees(&XS, &[ENTETE.to_vec(), ALPHA.to_vec(), BETA.to_vec()]));
    let mut atelier = Atelier::nouveau();
    let formulaire = atelier.formulaire(&format!("1 0 0 1 0 300 cm\n{tableau}"), Vec::new());
    atelier.page(&format!("{}q 1 0 0 1 0 -300 cm /X1 Do Q\n", en_tete("12.03.2026")), vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("formulaire à texte ou à traits dessiné sous une transformation"), "{lecture:?}");
}

#[test]
fn textes_d_un_formulaire_descendus_d_une_rangee_par_cm_rejetes() {
    // Chaque texte était lu une rangée trop haut : une ligne 006 perdue sans rejet
    let lignes = [ENTETE.to_vec(), ALPHA.to_vec(), BETA.to_vec()];
    let mut atelier = Atelier::nouveau();
    let formulaire = atelier.formulaire(&rangees(&XS, &lignes[1..]), Vec::new());
    let page = format!(
        "{}{}{}q 1 0 0 1 0 -{RANGEE} cm /X1 Do Q\n",
        en_tete("12.03.2026"),
        grille(&XS, 3),
        rangees(&XS, &lignes[..1])
    );
    atelier.page(&page, vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("sous une transformation"), "{lecture:?}");
}

#[test]
fn formulaire_a_texte_portant_sa_propre_matrice_rejete() {
    let mut atelier = Atelier::nouveau();
    let decalage = Object::Array([1, 0, 0, 1, 0, -22].map(Object::Integer).to_vec());
    let ressources = Object::Dictionary(atelier.ressources(Vec::new()));
    let formulaire = atelier.flux(
        vec![("Subtype", nom("Form")), ("BBox", boite_formulaire()), ("Matrix", decalage), ("Resources", ressources)],
        TEXTE.as_bytes(),
    );
    atelier.page(&format!("{TEXTE}/X1 Do\n"), vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("sous une transformation"), "{lecture:?}");
}

#[test]
fn formulaire_qui_ne_porte_qu_une_image_place_par_cm_tolere() {
    // Logo enveloppé dans un formulaire : rien à placer, le relevé est lu
    let mut atelier = Atelier::nouveau();
    let logo = image(&mut atelier, 1, "DeviceGray", &[128]);
    let enveloppe = atelier.formulaire("q 1 0 0 1 0 0 cm /I1 Do Q\n", vec![("I1", logo)]);
    let page = format!("q 60 0 0 20 740 560 cm /X1 Do Q\n{}", releve_parent("12.03.2026", &[ALPHA, BETA]));
    atelier.page(&page, vec![("X1", enveloppe)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert_eq!(lues(&lecture), [alpha(), beta()]);
}

#[test]
fn formulaire_a_texte_dessine_sans_transformation_lu() {
    let lignes = [ENTETE.to_vec(), ALPHA.to_vec(), BETA.to_vec()];
    let mut atelier = Atelier::nouveau();
    let textes: String = (1..lignes.len())
        .flat_map(|rang| (0..8).map(move |colonne| (rang, colonne)))
        .map(|(rang, colonne)| cellule(XS[colonne], rang, lignes[rang][colonne]))
        .collect();
    let formulaire = atelier.formulaire(&textes, Vec::new());
    let page =
        format!("{}{}{}q 1 0 0 1 0 0 cm /X1 Do Q\n", en_tete("12.03.2026"), grille(&XS, 3), rangees(&XS, &lignes[..1]));
    atelier.page(&page, vec![("X1", formulaire)]);

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert_eq!(lues(&lecture), [alpha(), beta()]);
}
