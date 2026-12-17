//! Fabrique de PDF bruts (lopdf) partagée par les tests qui lisent un fichier entier par `parse_pdf` : pages,
//! formulaires, images, grille et textes d'un relevé parent. Données fictives uniquement.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_arithmetic)]

use pdf_extract::{Dictionary, Document, Object, ObjectId, Stream};

pub fn nom(texte: &str) -> Object {
    Object::Name(texte.as_bytes().to_vec())
}

pub fn dictionnaire(entrees: Vec<(&str, Object)>) -> Dictionary {
    let mut dictionnaire = Dictionary::new();
    for (cle, valeur) in entrees {
        dictionnaire.set(cle, valeur);
    }
    dictionnaire
}

/// Boite d'un formulaire, assez grande pour tous les essais.
pub fn boite_formulaire() -> Object {
    Object::Array([0, 0, 842, 1000].map(Object::Integer).to_vec())
}

/// Page paysage A4.
pub const PAYSAGE: [i64; 4] = [0, 0, 842, 595];

pub struct Atelier {
    pub document: Document,
    pub arbre: ObjectId,
    pub enfants: Vec<Object>,
    pub police: ObjectId,
}

impl Atelier {
    pub fn nouveau() -> Self {
        let mut document = Document::with_version("1.5");
        let arbre = document.new_object_id();
        let police = document.add_object(Object::Dictionary(dictionnaire(vec![
            ("Type", nom("Font")),
            ("Subtype", nom("Type1")),
            ("BaseFont", nom("Helvetica")),
        ])));
        Self { document, arbre, enfants: Vec::new(), police }
    }

    pub fn ajouter(&mut self, objet: Object) -> ObjectId {
        self.document.add_object(objet)
    }

    pub fn flux(&mut self, entrees: Vec<(&str, Object)>, contenu: &[u8]) -> ObjectId {
        self.ajouter(Object::Stream(Stream::new(dictionnaire(entrees), contenu.to_vec())))
    }

    /// Ressources : police F1 (Helvetica) et objets externes nommés.
    pub fn ressources(&mut self, externes: Vec<(&str, ObjectId)>) -> Dictionary {
        let polices = dictionnaire(vec![("F1", Object::Reference(self.police))]);
        let externes = dictionnaire(externes.into_iter().map(|(cle, id)| (cle, Object::Reference(id))).collect());
        dictionnaire(vec![("Font", Object::Dictionary(polices)), ("XObject", Object::Dictionary(externes))])
    }

    /// Formulaire avec ses propres ressources.
    pub fn formulaire(&mut self, contenu: &str, externes: Vec<(&str, ObjectId)>) -> ObjectId {
        let ressources = Object::Dictionary(self.ressources(externes));
        self.flux(
            vec![
                ("Type", nom("XObject")),
                ("Subtype", nom("Form")),
                ("BBox", boite_formulaire()),
                ("Resources", ressources),
            ],
            contenu.as_bytes(),
        )
    }

    /// Formulaire sans `/Resources` : il se sert de celles de l'appelant.
    pub fn formulaire_sans_ressources(&mut self, contenu: &str) -> ObjectId {
        self.flux(
            vec![("Type", nom("XObject")), ("Subtype", nom("Form")), ("BBox", boite_formulaire())],
            contenu.as_bytes(),
        )
    }

    pub fn page_de(
        &mut self,
        contenus: Object,
        ressources: Dictionary,
        boite: [i64; 4],
        autres: Vec<(&str, Object)>,
    ) -> ObjectId {
        let mut page = vec![
            ("Type", nom("Page")),
            ("Parent", Object::Reference(self.arbre)),
            ("MediaBox", Object::Array(boite.map(Object::Integer).to_vec())),
            ("Contents", contenus),
            ("Resources", Object::Dictionary(ressources)),
        ];
        page.extend(autres);
        let identifiant = self.ajouter(Object::Dictionary(dictionnaire(page)));
        self.enfants.push(Object::Reference(identifiant));
        identifiant
    }

    /// Page paysage d'un seul flux de contenu non compressé.
    pub fn page(&mut self, contenu: &str, externes: Vec<(&str, ObjectId)>) -> ObjectId {
        let flux = self.flux(Vec::new(), contenu.as_bytes());
        let ressources = self.ressources(externes);
        self.page_de(Object::Reference(flux), ressources, PAYSAGE, Vec::new())
    }

    pub fn octets(mut self) -> Vec<u8> {
        let nombre = Object::Integer(i64::try_from(self.enfants.len()).unwrap());
        let racine = vec![("Type", nom("Pages")), ("Kids", Object::Array(self.enfants.clone())), ("Count", nombre)];
        self.document.objects.insert(self.arbre, Object::Dictionary(dictionnaire(racine)));
        let catalogue = vec![("Type", nom("Catalog")), ("Pages", Object::Reference(self.arbre))];
        let catalogue = self.ajouter(Object::Dictionary(dictionnaire(catalogue)));
        self.document.trailer.set("Root", Object::Reference(catalogue));
        let mut octets = Vec::new();
        self.document.save_to(&mut octets).unwrap();
        octets
    }
}

fn echappe(texte: &str) -> String {
    texte.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)")
}

/// Texte en Helvetica de `taille` points, ligne de base en `(x, y)` (repère PDF, origine en bas à gauche).
pub fn texte_en(x: f64, y: f64, taille: f64, texte: &str) -> String {
    format!("BT /F1 {taille} Tf {x} {y} Td ({}) Tj ET\n", echappe(texte))
}

/// Texte de 7 points.
pub fn t(x: f64, y: f64, texte: &str) -> String {
    texte_en(x, y, 7.0, texte)
}

/// Abscisses des 9 traits verticaux d'un tableau parent de 8 colonnes.
pub const XS: [f64; 9] = [30.0, 60.0, 200.0, 330.0, 420.0, 510.0, 560.0, 680.0, 810.0];
/// Haut du tableau et hauteur d'une rangée.
pub const HAUT: f64 = 500.0;
pub const RANGEE: f64 = 22.0;

pub const ENTETE: [&str; 8] = ["No", "Beneficiaire", "Contrepartie", "Debit", "Credit", "Code type", "Remarque", "NRT"];
pub const ALPHA: [&str; 8] = [
    "1",
    "/8208\nBANQUE ALPHA SA",
    "BANQUE ALPHA SA",
    "975 000",
    "",
    "006",
    "Cotisation mars",
    "7131519\nR2472761/103",
];
pub const HORS: [&str; 8] =
    ["2", "/4001\nTRESOR", "ECRITURE INTERNE", "", "12 500", "012", "Hors perimetre", "7131520\nR2472762/103"];
pub const BETA: [&str; 8] = ["3", "BANQUE BETA", "", "", "9 200 000", "006", "ref beta", "R2472763/202"];

/// En-tête de page : pays, période, date du bloc.
pub fn en_tete(date: &str) -> String {
    let mut contenu = String::new();
    contenu += &texte_en(30.0, 570.0, 10.0, "TRESOR PUBLIC DU CONGO");
    contenu += &texte_en(30.0, 555.0, 10.0, "Rapport de transactions sur compte 4001 du 01.03.2026 au 31.03.2026");
    if !date.is_empty() {
        contenu += &texte_en(30.0, 520.0, 10.0, date);
    }
    contenu
}

/// Ordonnée (repère PDF) du trait horizontal de rang `rang` : 0 est le haut du tableau.
pub fn y_trait(rang: usize) -> f64 {
    HAUT - RANGEE * rang as f64
}

/// Traits d'une grille : `xs` verticaux, `rangs` rangées à partir du haut.
pub fn grille(xs: &[f64], rangees: usize) -> String {
    let mut contenu = String::from("0.5 w\n");
    let (gauche, droite) = (xs[0], xs[xs.len() - 1]);
    for rang in 0..=rangees {
        contenu += &format!("{gauche} {y} m {droite} {y} l S\n", y = y_trait(rang));
    }
    for x in xs {
        contenu += &format!("{x} {} m {x} {} l S\n", y_trait(0), y_trait(rangees));
    }
    contenu
}

/// Texte d'une cellule : chaque ligne de `texte` sous la précédente, à 3 points du trait gauche.
pub fn cellule(x: f64, rang: usize, texte: &str) -> String {
    let mut contenu = String::new();
    for (ligne, morceau) in texte.split('\n').enumerate() {
        if !morceau.is_empty() {
            contenu += &t(x + 3.0, y_trait(rang) - 9.0 - 8.0 * ligne as f64, morceau);
        }
    }
    contenu
}

/// Textes des rangées d'un tableau, colonnes aux abscisses `xs`.
pub fn rangees(xs: &[f64], lignes: &[Vec<&str>]) -> String {
    let mut contenu = String::new();
    for (rang, ligne) in lignes.iter().enumerate() {
        for (colonne, texte) in ligne.iter().enumerate() {
            contenu += &cellule(xs[colonne], rang, texte);
        }
    }
    contenu
}

/// Relevé parent d'une page : en-tête, date, grille complète et lignes (la ligne d'en-têtes est ajoutée).
pub fn releve_parent(date: &str, lignes: &[[&str; 8]]) -> String {
    let mut toutes: Vec<Vec<&str>> = vec![ENTETE.to_vec()];
    toutes.extend(lignes.iter().map(|l| l.to_vec()));
    format!("{}{}{}", en_tete(date), grille(&XS, toutes.len()), rangees(&XS, &toutes))
}

/// Résultat d'une lecture, en clair : transactions (date, NRT, débit, crédit, textes refusés) ou rejet.
pub fn decrire(resultat: &Result<rc_ingest::releve::Releve, rc_ingest::pdf::ErreurPdf>) -> String {
    match resultat {
        Ok(releve) => {
            let mut texte = format!(
                "LU : pays {:?}, {} transaction(s), compte rendu {:?}",
                releve.pays,
                releve.transactions.len(),
                releve.compte_rendu
            );
            for transaction in &releve.transactions {
                texte += &format!(
                    "\n   {} | {} | debit {} | credit {} | illisibles {:?} | libelle {:?}",
                    transaction.date,
                    transaction.nrt,
                    transaction.montants.debit,
                    transaction.montants.credit,
                    transaction.montants.illisibles,
                    transaction.libelle
                );
            }
            texte
        }
        Err(erreur) => format!("REJET : {erreur}"),
    }
}

// ── Lecture et attentes communes ────────────────────────────────────────────

/// Résultat de `parse_pdf`.
pub type Lecture = Result<rc_ingest::releve::Releve, rc_ingest::pdf::ErreurPdf>;

/// Lit un PDF d'une page faite de `contenu`.
pub fn lire_une_page(contenu: &str) -> Lecture {
    let mut atelier = Atelier::nouveau();
    atelier.page(contenu, Vec::new());
    rc_ingest::pdf::parse_pdf(&atelier.octets(), "essai.pdf")
}

/// Cause d'un fichier rejeté comme illisible.
pub fn cause(lecture: &Lecture) -> &str {
    match lecture {
        Err(rc_ingest::pdf::ErreurPdf::Illisible { cause, .. }) => cause,
        autre => panic!("fichier illisible attendu : {autre:?}"),
    }
}

/// Numéros des pages image d'un document rejeté pour cela.
pub fn pages_image(lecture: &Lecture) -> &[u32] {
    match lecture {
        Err(rc_ingest::pdf::ErreurPdf::Image { pages, .. }) => pages,
        autre => panic!("document image attendu : {autre:?}"),
    }
}

/// Transaction attendue ou lue : NRT, débit, crédit.
pub type Montants = (String, rc_core::Decimal, rc_core::Decimal);

/// (NRT, débit, crédit) des transactions lues.
pub fn lues(lecture: &Lecture) -> Vec<Montants> {
    let releve = lecture.as_ref().expect("lecture attendue");
    releve.transactions.iter().map(|t| (t.nrt.clone(), t.montants.debit, t.montants.credit)).collect()
}

pub fn d(texte: &str) -> rc_core::Decimal {
    <rc_core::Decimal as std::str::FromStr>::from_str(texte).unwrap()
}

/// Transaction de la ligne [`ALPHA`].
pub fn alpha() -> Montants {
    ("R2472761/103".to_owned(), d("975000"), d("0"))
}

/// Transaction de la ligne [`BETA`].
pub fn beta() -> Montants {
    ("R2472763/202".to_owned(), d("0"), d("9200000"))
}
