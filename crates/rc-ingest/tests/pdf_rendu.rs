//! Mode de rendu du texte et images cachés dans le contenu d'une page ou dans un formulaire (D-PDF-2).
//!
//! Les PDF sont bâtis en mémoire, sans donnée réelle : une page, une police standard, et selon le cas un
//! formulaire (`Form XObject`) ou une image appelés par `Do`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pdf_extract::{Dictionary, Document, Object, ObjectId, Stream};
use rc_ingest::pdf::{parse_pdf, ErreurPdf};

fn nom(texte: &str) -> Object {
    Object::Name(texte.as_bytes().to_vec())
}

fn dictionnaire(entrees: Vec<(&str, Object)>) -> Dictionary {
    let mut dictionnaire = Dictionary::new();
    for (cle, valeur) in entrees {
        dictionnaire.set(cle, valeur);
    }
    dictionnaire
}

fn flux(entrees: Vec<(&str, Object)>, contenu: &str) -> Object {
    Object::Stream(Stream::new(dictionnaire(entrees), contenu.as_bytes().to_vec()))
}

/// Dictionnaire qui porte les ressources de la page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Porteur {
    /// La page elle-même.
    Page,
    /// Le nœud `/Pages`, en dictionnaire direct : la page en hérite.
    Arbre,
    /// Personne, et le nœud `/Pages` se donne lui-même pour parent.
    AucunEtArbreCyclique,
}

/// Document d'une page : `contenu` est le contenu de la page, `externes` ses objets appelables par `Do`.
struct Fabrique {
    document: Document,
    porteur: Porteur,
}

impl Fabrique {
    fn nouvelle() -> Self {
        Self::portee_par(Porteur::Page)
    }

    fn portee_par(porteur: Porteur) -> Self {
        Self { document: Document::with_version("1.5"), porteur }
    }

    fn ajouter(&mut self, objet: Object) -> ObjectId {
        self.document.add_object(objet)
    }

    fn formulaire(&mut self, contenu: &str, externes: Vec<(&str, ObjectId)>) -> ObjectId {
        let identifiant = self.document.new_object_id();
        self.poser_formulaire(identifiant, contenu, externes);
        identifiant
    }

    fn poser_formulaire(&mut self, identifiant: ObjectId, contenu: &str, externes: Vec<(&str, ObjectId)>) {
        let ressources = self.ressources(externes);
        let entrees = vec![("Type", nom("XObject")), ("Subtype", nom("Form")), ("Resources", ressources)];
        self.document.objects.insert(identifiant, flux(entrees, contenu));
    }

    fn image(&mut self) -> ObjectId {
        let entrees = vec![
            ("Type", nom("XObject")),
            ("Subtype", nom("Image")),
            ("Width", Object::Integer(1)),
            ("Height", Object::Integer(1)),
            ("ColorSpace", nom("DeviceGray")),
            ("BitsPerComponent", Object::Integer(8)),
        ];
        self.ajouter(flux(entrees, "\u{0}"))
    }

    fn ressources(&mut self, externes: Vec<(&str, ObjectId)>) -> Object {
        let police = vec![("Type", nom("Font")), ("Subtype", nom("Type1")), ("BaseFont", nom("Helvetica"))];
        let police = self.ajouter(Object::Dictionary(dictionnaire(police)));
        let polices = dictionnaire(vec![("F1", Object::Reference(police))]);
        let externes = dictionnaire(externes.into_iter().map(|(cle, id)| (cle, Object::Reference(id))).collect());
        Object::Dictionary(dictionnaire(vec![
            ("Font", Object::Dictionary(polices)),
            ("XObject", Object::Dictionary(externes)),
        ]))
    }

    fn octets(self, contenu: &str, externes: Vec<(&str, ObjectId)>) -> Vec<u8> {
        self.octets_repetes(contenu, externes, 1)
    }

    /// Même document, la page recopiée `copies` fois.
    fn octets_repetes(mut self, contenu: &str, externes: Vec<(&str, ObjectId)>, copies: usize) -> Vec<u8> {
        let pages = self.document.new_object_id();
        let ressources = self.ressources(externes);
        let contenu = self.ajouter(flux(Vec::new(), contenu));
        let boite = [0, 0, 595, 842].map(Object::Integer).to_vec();
        let mut page = vec![
            ("Type", nom("Page")),
            ("Parent", Object::Reference(pages)),
            ("MediaBox", Object::Array(boite)),
            ("Contents", Object::Reference(contenu)),
        ];
        let mut racine = vec![("Type", nom("Pages"))];
        match self.porteur {
            Porteur::Page => page.push(("Resources", ressources)),
            Porteur::Arbre => racine.push(("Resources", ressources)),
            Porteur::AucunEtArbreCyclique => racine.push(("Parent", Object::Reference(pages))),
        }
        let page = dictionnaire(page);
        let enfants: Vec<Object> =
            (0..copies).map(|_| Object::Reference(self.ajouter(Object::Dictionary(page.clone())))).collect();
        let nombre = Object::Integer(i64::try_from(copies).unwrap());
        racine.extend([("Kids", Object::Array(enfants)), ("Count", nombre)]);
        self.document.objects.insert(pages, Object::Dictionary(dictionnaire(racine)));
        let catalogue = vec![("Type", nom("Catalog")), ("Pages", Object::Reference(pages))];
        let catalogue = self.ajouter(Object::Dictionary(dictionnaire(catalogue)));
        self.document.trailer.set("Root", Object::Reference(catalogue));
        let mut octets = Vec::new();
        self.document.save_to(&mut octets).unwrap();
        octets
    }
}

const TEXTE_VISIBLE: &str = "BT /F1 12 Tf 72 700 Td (TRESOR PUBLIC DU CONGO) Tj ET";
const TEXTE_INVISIBLE: &str = "BT 3 Tr /F1 12 Tf 72 700 Td (TRESOR PUBLIC DU CONGO) Tj ET";

fn pages_image(octets: &[u8]) -> Vec<u32> {
    match parse_pdf(octets, "essai.pdf") {
        Err(ErreurPdf::Image { pages, nb_pages: 1, .. }) => pages,
        autre => panic!("page image attendue : {autre:?}"),
    }
}

#[test]
fn page_de_texte_visible_lue() {
    let releve = parse_pdf(&Fabrique::nouvelle().octets(TEXTE_VISIBLE, Vec::new()), "essai.pdf").unwrap();
    assert_eq!((releve.pays, releve.transactions.len(), releve.compte_rendu.pages), (Some("CG"), 0, 1));
}

#[test]
fn texte_en_mode_invisible_fait_une_page_image() {
    assert_eq!(pages_image(&Fabrique::nouvelle().octets(TEXTE_INVISIBLE, Vec::new())), [1]);
    // Mode 7 : texte ajouté au chemin de découpe seul, sans encre
    let decoupe = TEXTE_INVISIBLE.replace("3 Tr", "7 Tr");
    assert_eq!(pages_image(&Fabrique::nouvelle().octets(&decoupe, Vec::new())), [1]);
}

#[test]
fn un_seul_texte_invisible_suffit_meme_avec_du_texte_visible() {
    let contenu = format!("{TEXTE_VISIBLE} q {TEXTE_INVISIBLE} Q");
    assert_eq!(pages_image(&Fabrique::nouvelle().octets(&contenu, Vec::new())), [1]);
}

#[test]
fn mode_invisible_rendu_par_q_ne_touche_pas_le_texte_suivant() {
    let contenu = format!("q 3 Tr Q {TEXTE_VISIBLE}");
    let releve = parse_pdf(&Fabrique::nouvelle().octets(&contenu, Vec::new()), "essai.pdf").unwrap();
    assert_eq!(releve.pays, Some("CG"));
}

#[test]
fn texte_invisible_dans_un_formulaire_fait_une_page_image() {
    let mut fabrique = Fabrique::nouvelle();
    let formulaire = fabrique.formulaire(TEXTE_INVISIBLE, Vec::new());
    assert_eq!(pages_image(&fabrique.octets("/X1 Do", vec![("X1", formulaire)])), [1]);
}

#[test]
fn mode_invisible_de_la_page_herite_par_le_formulaire() {
    let mut fabrique = Fabrique::nouvelle();
    let formulaire = fabrique.formulaire(TEXTE_VISIBLE, Vec::new());
    assert_eq!(pages_image(&fabrique.octets("3 Tr /X1 Do", vec![("X1", formulaire)])), [1]);
}

#[test]
fn image_dans_un_formulaire_sans_texte_fait_une_page_image() {
    let mut fabrique = Fabrique::nouvelle();
    let image = fabrique.image();
    let formulaire = fabrique.formulaire("q 595 0 0 842 0 0 cm /I1 Do Q", vec![("I1", image)]);
    assert_eq!(pages_image(&fabrique.octets("/X1 Do", vec![("X1", formulaire)])), [1]);
}

#[test]
fn image_d_en_tete_sur_une_page_de_texte_toleree() {
    let mut fabrique = Fabrique::nouvelle();
    let image = fabrique.image();
    let contenu = format!("q 60 0 0 40 72 760 cm /I1 Do Q {TEXTE_VISIBLE}");
    let releve = parse_pdf(&fabrique.octets(&contenu, vec![("I1", image)]), "essai.pdf").unwrap();
    assert_eq!(releve.pays, Some("CG"));
}

#[test]
fn formulaires_imbriques_sans_fin_rejetes() {
    let mut fabrique = Fabrique::nouvelle();
    let formulaire = fabrique.document.new_object_id();
    fabrique.poser_formulaire(formulaire, "/X1 Do", vec![("X1", formulaire)]);
    let erreur = parse_pdf(&fabrique.octets("/X1 Do", vec![("X1", formulaire)]), "essai.pdf").unwrap_err();
    let ErreurPdf::Illisible { cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert!(cause.contains("page 1") && cause.contains("formulaires imbriqués"), "{cause}");
}

#[test]
fn profondeur_des_formulaires_bornee_meme_pour_un_formulaire_deja_parcouru() {
    // Chaque formulaire appelle le précédent ; la page les appelle du plus court au plus long, si bien que chacun
    // est déjà connu quand le suivant l'appelle. La bibliothèque d'extraction, elle, les déroule tous.
    let chaine = |longueur: usize| {
        let mut fabrique = Fabrique::nouvelle();
        let mut formulaires = vec![fabrique.formulaire(TEXTE_VISIBLE, Vec::new())];
        for _ in 1..longueur {
            let precedent = formulaires[formulaires.len() - 1];
            formulaires.push(fabrique.formulaire("/X1 Do", vec![("X1", precedent)]));
        }
        let noms: Vec<String> = (1..=longueur).map(|rang| format!("X{rang}")).collect();
        let contenu: String = noms.iter().map(|nom| format!("/{nom} Do ")).collect();
        let externes = noms.iter().map(String::as_str).zip(formulaires).collect();
        parse_pdf(&fabrique.octets(&contenu, externes), "essai.pdf")
    };
    assert_eq!(chaine(8).unwrap().compte_rendu.pages, 1);
    let erreur = chaine(9).unwrap_err();
    let ErreurPdf::Illisible { cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert!(cause.contains("page 1") && cause.contains("formulaires imbriqués"), "{cause}");
}

// ── Ressources héritées de l'arbre des pages ────────────────────────────────

#[test]
fn image_appelee_par_des_ressources_heritees_fait_une_page_image() {
    // Les ressources sont sur le nœud `/Pages`, en dictionnaire direct : la page en hérite
    let mut fabrique = Fabrique::portee_par(Porteur::Arbre);
    let image = fabrique.image();
    assert_eq!(pages_image(&fabrique.octets("q 595 0 0 842 0 0 cm /I1 Do Q", vec![("I1", image)])), [1]);
}

#[test]
fn texte_invisible_d_un_formulaire_herite_fait_une_page_image() {
    let mut fabrique = Fabrique::portee_par(Porteur::Arbre);
    let formulaire = fabrique.formulaire(TEXTE_INVISIBLE, Vec::new());
    let contenu = format!("{TEXTE_VISIBLE} /X1 Do");
    assert_eq!(pages_image(&fabrique.octets(&contenu, vec![("X1", formulaire)])), [1]);
}

#[test]
fn formulaire_sans_fin_par_des_ressources_heritees_rejete() {
    let mut fabrique = Fabrique::portee_par(Porteur::Arbre);
    let formulaire = fabrique.document.new_object_id();
    fabrique.poser_formulaire(formulaire, "/X1 Do", vec![("X1", formulaire)]);
    let erreur = parse_pdf(&fabrique.octets("/X1 Do", vec![("X1", formulaire)]), "essai.pdf").unwrap_err();
    let ErreurPdf::Illisible { cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert!(cause.contains("page 1") && cause.contains("formulaires imbriqués"), "{cause}");
}

#[test]
fn arbre_des_pages_cyclique_rejete() {
    // Sans garde, la recherche des ressources héritées remonte sans fin de parent en parent
    let octets = Fabrique::portee_par(Porteur::AucunEtArbreCyclique).octets(TEXTE_VISIBLE, Vec::new());
    let erreur = parse_pdf(&octets, "essai.pdf").unwrap_err();
    let ErreurPdf::Illisible { cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert!(cause.contains("page 1") && cause.contains("arbre des pages"), "{cause}");
}

// ── Contenu hostile ─────────────────────────────────────────────────────────

fn cause_illisible(contenu: &str) -> String {
    match parse_pdf(&Fabrique::nouvelle().octets(contenu, Vec::new()), "essai.pdf") {
        Err(ErreurPdf::Illisible { cause, .. }) => cause,
        autre => panic!("fichier illisible attendu : {autre:?}"),
    }
}

#[test]
fn coordonnees_hors_bornes_rejetees() {
    let trait_lointain = format!("{TEXTE_VISIBLE} 99999999999 0 m 99999999999 100 l S");
    assert!(cause_illisible(&trait_lointain).contains("hors bornes"));
    let texte_lointain = format!("{TEXTE_VISIBLE} BT /F1 12 Tf 99999999999 700 Td (X) Tj ET");
    assert!(cause_illisible(&texte_lointain).contains("hors bornes"));
}

#[test]
fn fichier_trop_gros_ou_trop_long_rejete() {
    let gros = vec![0_u8; 64 * 1024 * 1024 + 1];
    let ErreurPdf::Illisible { cause, .. } = parse_pdf(&gros, "gros.pdf").unwrap_err() else {
        panic!("illisible attendu")
    };
    assert!(cause.contains("67108865 octets"), "{cause}");

    let long = Fabrique::nouvelle().octets_repetes(TEXTE_VISIBLE, Vec::new(), 2001);
    let ErreurPdf::Illisible { cause, .. } = parse_pdf(&long, "long.pdf").unwrap_err() else {
        panic!("illisible attendu")
    };
    assert!(cause.contains("2001 pages"), "{cause}");
}

#[test]
fn page_trop_chargee_rejetee() {
    let traits = "0 0 m 0 100 l S ".repeat(20_001);
    assert!(cause_illisible(&format!("{TEXTE_VISIBLE} {traits}")).contains("plus de 20000 traits"));
    // 26 lignes de 2 000 « i » d'un point de haut : 52 000 caractères lisibles qui tiennent dans la page
    let ligne = "i".repeat(2_000);
    let caracteres: String =
        (0..26).map(|rang| format!("BT /F1 1 Tf 10 {} Td ({ligne}) Tj ET\n", 700 - rang)).collect();
    assert!(cause_illisible(&caracteres).contains("plus de 50000 caractères"));
}

#[test]
fn formulaires_en_eventail_rejetes_avant_tout_calcul() {
    // Quatre niveaux de 200 appels : 1,6 milliard d'opérations si rien ne les borne
    let appels = "/X1 Do ".repeat(200);
    let mut fabrique = Fabrique::nouvelle();
    let mut formulaire = fabrique.formulaire(TEXTE_VISIBLE, Vec::new());
    for _ in 0..3 {
        formulaire = fabrique.formulaire(&appels, vec![("X1", formulaire)]);
    }
    let erreur = parse_pdf(&fabrique.octets(&appels, vec![("X1", formulaire)]), "essai.pdf").unwrap_err();
    let ErreurPdf::Illisible { cause, .. } = &erreur else { panic!("{erreur:?}") };
    assert!(cause.contains("opérations de dessin"), "{cause}");
}

// ── Pages sans texte lisible à l'écran ──────────────────────────────────────

#[test]
fn page_de_traces_sans_caractere_fait_une_page_image() {
    // Texte converti en courbes ou dessin seul : rien à lire, mais la page n'est pas vide
    let courbes = "0 0 m 10 10 20 20 30 30 c S 72 700 m 300 700 l S";
    assert_eq!(pages_image(&Fabrique::nouvelle().octets(courbes, Vec::new())), [1]);
    assert_eq!(pages_image(&Fabrique::nouvelle().octets("10 10 200 100 re f", Vec::new())), [1]);
}

#[test]
fn texte_hors_de_la_page_fait_une_page_image() {
    for position in ["72 2000", "-500 700", "72 -30", "900 700"] {
        let contenu = format!("{TEXTE_VISIBLE} BT /F1 12 Tf {position} Td (Date : 01/01/2020) Tj ET");
        assert_eq!(pages_image(&Fabrique::nouvelle().octets(&contenu, Vec::new())), [1], "{position}");
    }
}

#[test]
fn blanc_hors_de_la_page_ignore() {
    let contenu = format!("{TEXTE_VISIBLE} BT /F1 12 Tf 72 2000 Td ( ) Tj ET");
    let releve = parse_pdf(&Fabrique::nouvelle().octets(&contenu, Vec::new()), "essai.pdf").unwrap();
    assert_eq!(releve.pays, Some("CG"));
}
