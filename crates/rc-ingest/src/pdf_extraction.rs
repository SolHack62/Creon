//! Adaptateur de la bibliothèque PDF : caractères placés, traits et indices d'image de chaque page.
//!
//! Deux passes sur le document chargé par `lopdf` (repris par `pdf-extract`) :
//! - le contenu de chaque page, pour compter les textes montrés en mode de rendu invisible (`Tr` 3 ou 7) et les
//!   images dessinées (`Do` vers un objet image, `BI`), formulaires compris ; `pdf-extract` ne donne pas ce mode ;
//! - `pdf-extract`, pour la position de chaque caractère et les chemins tracés ou remplis.
//!
//! La première passe ne se contente pas de compter : elle décode et contrôle elle-même chaque contenu, puis le
//! document en mémoire est réécrit pour que `pdf-extract` reçoive exactement ce qui a été contrôlé. La
//! bibliothèque, lue dans son code source, lit en effet un fichier autrement qu'il ne s'affiche :
//! - `lopdf` garde la sortie partielle d'un flux compressé endommagé, s'arrête sans erreur au premier octet qu'il
//!   ne sait pas découper et saute une entrée de `/Contents` introuvable : une page lue à moitié. Le lecteur
//!   décompresse strictement (`FlateDecode`, `ASCII85Decode` ; tout autre filtre est refusé), exige que le contenu
//!   soit lu jusqu'à son dernier octet, et que le nombre de pages lisibles soit celui qu'annonce `/Count` ;
//! - `pdf-extract` déroule tout flux appelé par `Do` comme un formulaire, quel que soit son sous-type : les octets
//!   d'une image deviennent des opérateurs, et une image qui s'appelle elle-même arrête le programme. Un objet
//!   dessiné qui n'est ni une image ni un formulaire est refusé, et les images sont vidées avant l'extraction ;
//! - il ignore les opérateurs `B`, `B*`, `b`, `b*`, `s`, `f*` (tracés) et `'`, `"` (texte) : ils sont réécrits en
//!   opérateurs équivalents qu'il rend, et le contenu réécrit doit se relire à l'identique ;
//! - il part de la matrice identité dans chaque formulaire, ignore `/Matrix`, et garde les polices par nom pour
//!   toute la page : un formulaire à texte ou à traits sous une transformation, ou deux polices sous un même nom,
//!   refusent le fichier ;
//! - il ne lit pas `/Rotate` : les positions sont ramenées dans le repère de la page affichée (90, 180, 270), et
//!   un texte dont la ligne d'écriture n'est pas horizontale, ou en miroir, refuse le fichier. Un texte de moins
//!   d'un point de haut compte comme un texte invisible.
//!
//! `pdf-extract` et `lopdf` peuvent paniquer sur un contenu invalide : toute l'extraction tourne sous
//! `catch_unwind`, et une panique devient le refus du fichier. Le crate ne se compile pas en `panic = "abort"`,
//! qui ferait de chaque panique l'arrêt du programme.
//!
//! Un débordement de pile ou une boucle sans fin de la bibliothèque ne se rattrapent pas. Les récursions connues
//! de `pdf-extract` sont bornées avant qu'il ne tourne : formulaires imbriqués (8 niveaux, y compris pour un
//! formulaire déjà parcouru) et arbre des pages (64 niveaux). L'extraction tourne sur un fil à pile fixe, pour
//! que cette marge ne dépende pas du fil appelant.
//!
//! Limites de travail, pour qu'un fichier hostile soit refusé au lieu d'occuper la machine : taille du fichier,
//! pages, caractères et traits par page, opérations de dessin parcourues (formulaires appelés en éventail), taille
//! cumulée des contenus une fois décodés. Elles ne bornent pas le temps passé dans la bibliothèque : la crate qui
//! assemble doit lire un fichier dans un processus à part, à durée et mémoire bornées.
//!
//! Un caractère non blanc placé hors de la boîte de la page n'est jamais affiché : il est compté à part et n'est
//! pas rendu comme texte. Les chemins tracés ou remplis sont comptés, pour reconnaître une page faite de dessin.
//!
//! Une position non finie ou à plus de 1 000 000 points de l'origine de la page refuse le fichier : la géométrie
//! entière de `pdf_tableau` reste ainsi loin de tout débordement.
//!
//! Seul module du crate où le calcul flottant est permis : il porte sur des positions en points PDF, jamais sur un
//! montant. Les positions sortent en millièmes de point entiers, axe vertical vers le bas.
#![allow(clippy::float_arithmetic)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::thread;

use flate2::read::ZlibDecoder;
use pdf_extract::content::{Content, Operation};
use pdf_extract::{ColorSpace, Dictionary, Document, MediaBox, Object, ObjectId, OutputDev, OutputError};
use pdf_extract::{Path, PathOp, Stream, Transform};

use crate::pdf_tableau::{Glyphe, Segment};

#[cfg(panic = "abort")]
compile_error!(
    "rc-ingest isole la bibliothèque PDF par catch_unwind : le profil de compilation ne doit pas être en panic = \"abort\""
);

/// Modes de rendu du texte sans encre : 3 (ni rempli ni tracé) et 7 (ajout au chemin de découpe seul).
const MODES_INVISIBLES: [i64; 2] = [3, 7];
/// Profondeur maximale de formulaires imbriqués suivie dans le contenu d'une page.
const PROFONDEUR_FORMULAIRES: usize = 8;
/// Taille de la pile du fil d'extraction, en octets (16 Mio).
const PILE_EXTRACTION: usize = 16 * 1024 * 1024;
/// Nombre maximal de nœuds remontés de parent en parent dans l'arbre des pages.
const ASCENDANTS_MAX: usize = 64;
/// Écart maximal, en points, entre les extrémités d'un trait tenu pour horizontal ou vertical.
const DROITURE: f64 = 0.01;
/// Part maximale de la composante verticale dans la direction d'écriture d'un texte tenu pour horizontal.
const PENTE_MAX: f64 = 0.001;
/// Hauteur, en points, sous laquelle un caractère n'est pas lisible à l'écran : il compte comme un texte invisible.
const TAILLE_LISIBLE: f64 = 1.0;
/// Millièmes par point.
const MILLIEMES: f64 = 1000.0;
/// Distance maximale, en points, d'une position à l'origine de la page.
const BORNE_POINTS: f64 = 1_000_000.0;
/// Taille maximale d'un fichier lu, en octets (64 Mio).
const TAILLE_MAX: usize = 64 * 1024 * 1024;
/// Nombre maximal de pages d'un document lu.
const PAGES_MAX: usize = 2_000;
/// Nombre maximal de caractères placés sur une page.
const GLYPHES_MAX: usize = 50_000;
/// Nombre maximal de traits horizontaux ou verticaux sur une page.
const SEGMENTS_MAX: usize = 20_000;
/// Nombre maximal d'opérations de dessin parcourues dans le document, formulaires compris.
const OPERATIONS_MAX: usize = 2_000_000;
/// Taille maximale des contenus de dessin du document une fois décodés, en octets (64 Mio).
const CONTENU_MAX: usize = 64 * 1024 * 1024;
/// Opérateur ajouté après un contenu : s'il n'est pas la dernière opération lue, l'analyseur s'est arrêté avant.
const SENTINELLE: &str = "rcfin";

/// Ce qu'une page donne à lire.
#[derive(Debug, Default)]
pub(crate) struct PageExtraite {
    /// Numéro de la page, à partir de 1.
    pub numero: u32,
    /// Rotation d'affichage de la page (`/Rotate`), en degrés dans le sens horaire : 0, 90, 180 ou 270.
    pub rotation: i64,
    /// Caractères placés, visibles ou non.
    pub glyphes: Vec<Glyphe>,
    /// Traits horizontaux et verticaux, tracés ou bords de remplissage.
    pub segments: Vec<Segment>,
    /// Nombre de textes montrés en mode de rendu invisible ou de moins d'un point de haut.
    pub textes_invisibles: usize,
    /// Nombre d'images dessinées.
    pub images: usize,
    /// Nombre de caractères non blancs placés hors de la page, donc jamais affichés.
    pub textes_hors_page: usize,
    /// Nombre de chemins tracés ou remplis, courbes comprises.
    pub traces: usize,
}

/// Refus du fichier entier.
#[derive(Debug)]
pub(crate) enum Refus {
    /// Fichier que la bibliothèque ne sait pas lire, avec la cause.
    Illisible(String),
    /// Fichier chiffré dont l'ouverture demande un mot de passe.
    Chiffre,
}

fn illisible(cause: impl std::fmt::Display) -> Refus {
    Refus::Illisible(cause.to_string())
}

/// Pages d'un PDF, dans l'ordre du document. L'extraction tourne sur son propre fil, à pile fixe.
pub(crate) fn extraire(octets: &[u8]) -> Result<Vec<PageExtraite>, Refus> {
    thread::scope(|portee| {
        let fil = thread::Builder::new()
            .name("extraction-pdf".to_owned())
            .stack_size(PILE_EXTRACTION)
            .spawn_scoped(portee, || extraire_sous_garde(octets))
            .map_err(|erreur| illisible(format!("fil de lecture indisponible : {erreur}")))?;
        fil.join().unwrap_or_else(|_| Err(illisible("contenu invalide, le fil de lecture a échoué")))
    })
}

fn extraire_sous_garde(octets: &[u8]) -> Result<Vec<PageExtraite>, Refus> {
    match catch_unwind(AssertUnwindSafe(|| extraire_sans_garde(octets))) {
        Ok(resultat) => resultat,
        Err(_) => Err(illisible("contenu invalide, la bibliothèque de lecture a échoué")),
    }
}

fn extraire_sans_garde(octets: &[u8]) -> Result<Vec<PageExtraite>, Refus> {
    if octets.len() > TAILLE_MAX {
        return Err(illisible(format!("fichier de {} octets, limite de lecture {TAILLE_MAX}", octets.len())));
    }
    let mut document =
        Document::load_mem(octets).map_err(|erreur| illisible(format!("structure du fichier refusée : {erreur}")))?;
    if document.is_encrypted() {
        return Err(Refus::Chiffre);
    }
    let identifiants = document.get_pages();
    if identifiants.is_empty() {
        return Err(illisible("aucune page"));
    }
    if identifiants.len() > PAGES_MAX {
        return Err(illisible(format!("{} pages, limite de lecture {PAGES_MAX}", identifiants.len())));
    }
    match pages_annoncees(&document) {
        Some(annoncees) if usize::try_from(annoncees).is_ok_and(|nombre| nombre == identifiants.len()) => {}
        Some(annoncees) => {
            let lisibles = identifiants.len();
            return Err(illisible(format!(
                "{lisibles} page(s) lisible(s) sur {annoncees} annoncée(s) par le document"
            )));
        }
        None => return Err(illisible("arbre des pages sans nombre de pages (/Count)")),
    }
    let mut passe = Passe::nouvelle(&document);
    let mut pages: BTreeMap<u32, PageExtraite> = BTreeMap::new();
    for (numero, identifiant) in &identifiants {
        let (bilan, rotation) =
            passe.page(*identifiant).map_err(|cause| illisible(format!("page {numero} : {cause}")))?;
        let page = PageExtraite {
            numero: *numero,
            rotation,
            textes_invisibles: bilan.invisibles,
            images: bilan.images,
            ..PageExtraite::default()
        };
        pages.insert(*numero, page);
    }
    let Passe { images, contenus_des_pages, formulaires, .. } = passe;
    vider_les_images(&mut document, &images);
    remplacer_les_contenus(&mut document, contenus_des_pages, formulaires).map_err(illisible)?;
    let mut collecte =
        Collecte { pages, vues: BTreeSet::new(), courante: None, affichage: IDENTITE, etendue: (0, 0), refus: None };
    let sortie = pdf_extract::output_doc(&document, &mut collecte);
    if let Some(cause) = collecte.refus {
        return Err(illisible(cause));
    }
    sortie.map_err(|erreur| illisible(format!("contenu refusé : {erreur}")))?;
    if collecte.vues.len() != collecte.pages.len() {
        return Err(illisible(format!("{} page(s) sur {} parcourue(s)", collecte.vues.len(), collecte.pages.len())));
    }
    Ok(collecte.pages.into_values().collect())
}

/// Vide, dans le document en mémoire, les objets image que les pages dessinent. `pdf-extract` déroule tout objet
/// appelé par `Do` comme un formulaire sans regarder son sous-type : il lirait les octets d'une image comme des
/// opérations de dessin (texte fantôme, panique, ou appel sans fin si ces octets rappellent l'image).
fn vider_les_images(document: &mut Document, images: &BTreeSet<ObjectId>) {
    for identifiant in images {
        if let Some(Object::Stream(flux)) = document.objects.get_mut(identifiant) {
            flux.dict.remove(b"Filter");
            flux.dict.remove(b"DecodeParms");
            flux.set_content(Vec::new());
        }
    }
}

/// Donne à `pdf-extract` les octets mêmes que la passe a décodés et lus jusqu'au bout : chaque page reçoit un
/// flux de contenu unique, en clair, et chaque formulaire son contenu en clair. La bibliothèque ne décode ainsi
/// plus rien elle-même : son décodage tolérant rendait le début d'un flux endommagé comme un contenu complet.
fn remplacer_les_contenus(
    document: &mut Document,
    pages: Vec<(ObjectId, Vec<u8>)>,
    formulaires: BTreeMap<ObjectId, Contenu>,
) -> Result<(), String> {
    for (page, octets) in pages {
        let flux = document.add_object(Stream::new(Dictionary::new(), octets));
        let dictionnaire = document.get_dictionary_mut(page).map_err(|e| format!("page inaccessible : {e}"))?;
        dictionnaire.set("Contents", Object::Reference(flux));
    }
    for (identifiant, contenu) in formulaires {
        let Some(Object::Stream(flux)) = document.objects.get_mut(&identifiant) else {
            return Err("formulaire inaccessible".to_owned());
        };
        flux.dict.remove(b"Filter");
        flux.dict.remove(b"DecodeParms");
        flux.set_content(contenu.octets);
    }
    Ok(())
}

/// Nombre de pages annoncé par la racine de l'arbre des pages ; `None` s'il n'est pas lisible. `lopdf` écarte
/// sans erreur un objet page qu'il ne sait pas lire : la comparaison avec ce nombre révèle la page perdue.
fn pages_annoncees(document: &Document) -> Option<i64> {
    let arbre = document.catalog().ok()?.get(b"Pages").ok().and_then(|objet| dictionnaire(document, objet))?;
    match arbre.get(b"Count").ok()? {
        Object::Reference(identifiant) => document.get_object(*identifiant).ok()?.as_i64().ok(),
        direct => direct.as_i64().ok(),
    }
}

// ── Contenus de dessin : décodage strict (lopdf, flate2) ────────────────────

/// Contenu d'une page ou d'un formulaire : ses octets en clair et les opérations que l'analyseur y lit.
struct Contenu {
    octets: Vec<u8>,
    operations: Rc<Vec<Operation>>,
}

/// Opérations d'un contenu, lu jusqu'à son dernier octet. L'analyseur de `lopdf` s'arrête sans erreur au premier
/// octet qu'il ne comprend pas (saut de page, octet nul, chaîne non fermée) et rend ce qui précède : un opérateur
/// sentinelle ajouté à la fin doit donc être la dernière opération lue.
fn operations_de(octets: &[u8]) -> Result<Vec<Operation>, String> {
    let mut avec_sentinelle = Vec::with_capacity(octets.len() + SENTINELLE.len() + 2);
    avec_sentinelle.extend_from_slice(octets);
    avec_sentinelle.push(b'\n');
    avec_sentinelle.extend_from_slice(SENTINELLE.as_bytes());
    avec_sentinelle.push(b'\n');
    let mut contenu = Content::decode(&avec_sentinelle).map_err(|e| format!("contenu indéchiffrable : {e}"))?;
    match contenu.operations.pop() {
        Some(derniere) if derniere.operator == SENTINELLE && derniere.operands.is_empty() => Ok(contenu.operations),
        _ => Err("contenu que l'analyseur ne lit pas jusqu'au bout (octet inattendu, chaîne ou tableau non fermé)"
            .to_owned()),
    }
}

/// Opérateurs que `pdf-extract` ignore alors qu'ils tracent un chemin ou montrent un texte.
const OPERATEURS_IGNORES: [&str; 8] = ["B", "B*", "b", "b*", "s", "f*", "'", "\""];

fn operation(operateur: &str, operandes: Vec<Object>) -> Operation {
    Operation { operator: operateur.to_owned(), operands: operandes }
}

/// Remplace chaque opérateur ignoré par des opérateurs que `pdf-extract` traite et qui donnent au lecteur les
/// mêmes traits et les mêmes textes : `B` et `B*` (remplir puis tracer) par `S`, `b`, `b*` et `s` (fermer puis
/// tracer) par `h S`, `f*` par `f`, `'` (ligne suivante puis texte) par `T* Tj`, `"` (espacements, ligne
/// suivante, texte) par `Tw Tc T* Tj`. Le lecteur ne retient d'un chemin que ses traits, tracés ou remplis.
fn reecrire(operations: Vec<Operation>) -> Result<Vec<Operation>, String> {
    let mut recrites = Vec::with_capacity(operations.len());
    for mut lue in operations {
        match lue.operator.as_str() {
            "B" | "B*" => recrites.push(operation("S", Vec::new())),
            "b" | "b*" | "s" => recrites.extend([operation("h", Vec::new()), operation("S", Vec::new())]),
            "f*" => recrites.push(operation("f", Vec::new())),
            "'" => recrites.extend([operation("T*", Vec::new()), operation("Tj", lue.operands)]),
            "\"" => {
                let (Some(texte), Some(caracteres), Some(mots), None) =
                    (lue.operands.pop(), lue.operands.pop(), lue.operands.pop(), lue.operands.pop())
                else {
                    return Err("opérateur de texte \" sans ses trois opérandes".to_owned());
                };
                recrites.extend([
                    operation("Tw", vec![mots]),
                    operation("Tc", vec![caracteres]),
                    operation("T*", Vec::new()),
                    operation("Tj", vec![texte]),
                ]);
            }
            _ => recrites.push(lue),
        }
    }
    Ok(recrites)
}

fn memes_operations(unes: &[Operation], autres: &[Operation]) -> bool {
    unes.len() == autres.len()
        && unes.iter().zip(autres).all(|(une, autre)| une.operator == autre.operator && une.operands == autre.operands)
}

/// Contenu tel que `pdf-extract` le recevra, avec ses opérations : les octets d'origine, ou, si le contenu se
/// sert d'un opérateur que la bibliothèque ignore, sa réécriture. Celle-ci est relue et doit redonner exactement
/// les opérations écrites ; sinon le fichier est refusé.
fn contenu_verifie(octets: Vec<u8>) -> Result<Contenu, String> {
    let operations = operations_de(&octets)?;
    if !operations.iter().any(|lue| OPERATEURS_IGNORES.contains(&lue.operator.as_str())) {
        return Ok(Contenu { octets, operations: Rc::new(operations) });
    }
    let recrit = Content { operations: reecrire(operations)? };
    let octets = recrit.encode().map_err(|e| format!("contenu impossible à réécrire : {e}"))?;
    if !memes_operations(&operations_de(&octets)?, &recrit.operations) {
        return Err("contenu qui ne se relit pas à l'identique après réécriture de ses opérateurs".to_owned());
    }
    Ok(Contenu { octets, operations: Rc::new(recrit.operations) })
}

/// Noms des filtres d'un flux, dans l'ordre de décodage ; vide sans filtre.
fn filtres(flux: &Stream) -> Result<Vec<&[u8]>, String> {
    match flux.dict.get(b"Filter") {
        Err(_) | Ok(Object::Null) => Ok(Vec::new()),
        Ok(Object::Name(nom)) => Ok(vec![nom.as_slice()]),
        Ok(Object::Array(noms)) => {
            noms.iter().map(|nom| nom.as_name().map_err(|_| "filtre de flux qui n'est pas un nom".to_owned())).collect()
        }
        Ok(_) => Err("filtre de flux qui n'est ni un nom ni une liste de noms".to_owned()),
    }
}

/// Décompression `FlateDecode` stricte : un flux tronqué ou dont la somme de contrôle est fausse est une erreur,
/// jamais un début de contenu. Au plus `reste` octets sont produits.
fn gonfler(octets: &[u8], reste: usize) -> Result<Vec<u8>, String> {
    if octets.is_empty() {
        return Ok(Vec::new());
    }
    let limite = u64::try_from(reste).unwrap_or(u64::MAX).saturating_add(1);
    let mut clair = Vec::new();
    ZlibDecoder::new(octets)
        .take(limite)
        .read_to_end(&mut clair)
        .map_err(|erreur| format!("flux compressé endommagé : {erreur}"))?;
    Ok(clair)
}

/// Décodage `ASCII85Decode` par `lopdf` ; la marque de fin `~>` est exigée, sans elle le flux est tronqué.
fn decoder_ascii85(octets: &[u8]) -> Result<Vec<u8>, String> {
    let fin = octets.iter().rposition(|octet| !octet.is_ascii_whitespace()).map_or(0, |rang| rang + 1);
    if !octets[..fin].ends_with(b"~>") {
        return Err("flux ASCII85 sans marque de fin".to_owned());
    }
    let mut dictionnaire = Dictionary::new();
    dictionnaire.set("Filter", Object::Name(b"ASCII85Decode".to_vec()));
    Stream::new(dictionnaire, octets[..fin].to_vec())
        .decompressed_content()
        .map_err(|erreur| format!("flux ASCII85 endommagé : {erreur}"))
}

/// Octets en clair d'un flux de contenu, `reste` au plus. Seuls les filtres dont le décodage est vérifiable sont
/// admis : aucun, `FlateDecode`, `ASCII85Decode` ; tout autre filtre ou paramètre de décodage refuse le fichier.
fn en_clair(flux: &Stream, reste: usize) -> Result<Vec<u8>, String> {
    if !matches!(flux.dict.get(b"DecodeParms"), Err(_) | Ok(Object::Null)) {
        return Err("flux de contenu à paramètres de décodage, non pris en charge".to_owned());
    }
    let mut clair = flux.content.clone();
    for filtre in filtres(flux)? {
        clair = match filtre {
            b"FlateDecode" | b"Fl" => gonfler(&clair, reste)?,
            b"ASCII85Decode" | b"A85" => decoder_ascii85(&clair)?,
            autre => {
                return Err(format!("filtre de flux {} non pris en charge", String::from_utf8_lossy(autre)));
            }
        };
    }
    if clair.len() > reste {
        return Err(format!("contenus de plus de {CONTENU_MAX} octets une fois décodés"));
    }
    Ok(clair)
}

/// Flux de contenu d'une page, dans l'ordre : chaque entrée de `/Contents` doit désigner un flux présent dans le
/// document. `lopdf` saute sans erreur une entrée qu'il ne trouve pas, et la page passerait pour vide.
fn flux_de_contenu(document: &Document, page: ObjectId) -> Result<Vec<&Stream>, String> {
    let dictionnaire = document.get_dictionary(page).map_err(|e| format!("page inaccessible : {e}"))?;
    let flux_de = |objet: &Object| -> Result<&Stream, String> {
        let identifiant = objet.as_reference().map_err(|_| "contenu de page qui n'est pas un objet indirect")?;
        match document.get_object(identifiant) {
            Ok(Object::Stream(flux)) => Ok(flux),
            Ok(_) => Err("contenu de page qui n'est pas un flux".to_owned()),
            Err(erreur) => Err(format!("contenu de page inaccessible : {erreur}")),
        }
    };
    let contenus = match dictionnaire.get(b"Contents") {
        Err(_) | Ok(Object::Null) => return Ok(Vec::new()),
        Ok(Object::Reference(identifiant)) => match document.get_object(*identifiant) {
            Ok(Object::Array(liste)) => liste,
            Ok(Object::Stream(flux)) => return Ok(vec![flux]),
            Ok(_) => return Err("contenu de page qui n'est ni un flux ni une liste de flux".to_owned()),
            Err(erreur) => return Err(format!("contenu de page inaccessible : {erreur}")),
        },
        Ok(Object::Array(liste)) => liste,
        Ok(_) => return Err("contenu de page qui n'est ni un flux ni une liste de flux".to_owned()),
    };
    contenus.iter().map(flux_de).collect()
}

// ── Mode de rendu et images (lopdf) ─────────────────────────────────────────

/// Ce qu'un contenu dessine, formulaires appelés compris.
#[derive(Debug, Clone, Copy, Default)]
struct Bilan {
    invisibles: usize,
    images: usize,
    /// Niveaux de formulaires imbriqués que ce contenu déroule : 0 sans formulaire.
    hauteur: usize,
    /// Vrai si le contenu montre un texte ou peint un chemin : sa place sur la page compte alors.
    encre: bool,
}

/// Polices choisies par un contenu : nom de ressource et objet police désigné.
type Polices<'a> = BTreeMap<Vec<u8>, &'a Object>;

/// Bilan d'un formulaire déjà parcouru, avec le nombre d'opérations qu'il déroule et les polices qu'il choisit.
#[derive(Debug, Clone)]
struct BilanConnu<'a> {
    bilan: Bilan,
    operations: usize,
    polices: Polices<'a>,
}

/// Transformation affine `[a b c d e f]` : `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
type Matrice = [f64; 6];
const IDENTITE: Matrice = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
/// Écart toléré, par coefficient, entre une transformation et l'identité.
const ECART_IDENTITE: f64 = 1e-6;

fn nombre(objet: &Object) -> Option<f64> {
    match objet {
        Object::Integer(entier) => Some(*entier as f64),
        Object::Real(reel) => Some(f64::from(*reel)),
        _ => None,
    }
}

fn matrice(operandes: &[Object]) -> Option<Matrice> {
    let valeurs: Vec<f64> = operandes.iter().filter_map(nombre).collect();
    <Matrice>::try_from(valeurs).ok().filter(|_| operandes.len() == IDENTITE.len())
}

/// Transformation `premiere` suivie de `seconde`.
fn composer(premiere: &Matrice, seconde: &Matrice) -> Matrice {
    let (p, s) = (premiere, seconde);
    [
        p[0] * s[0] + p[1] * s[2],
        p[0] * s[1] + p[1] * s[3],
        p[2] * s[0] + p[3] * s[2],
        p[2] * s[1] + p[3] * s[3],
        p[4] * s[0] + p[5] * s[2] + s[4],
        p[4] * s[1] + p[5] * s[3] + s[5],
    ]
}

fn est_identite(transformation: &Matrice) -> bool {
    transformation.iter().zip(IDENTITE).all(|(valeur, attendue)| (valeur - attendue).abs() <= ECART_IDENTITE)
}

/// Vrai si le formulaire porte une `/Matrix` autre que l'identité, ou illisible.
fn matrice_propre(flux: &Stream) -> bool {
    match flux.dict.get(b"Matrix") {
        Err(_) | Ok(Object::Null) => false,
        Ok(Object::Array(valeurs)) => !matrice(valeurs).is_some_and(|lue| est_identite(&lue)),
        Ok(_) => true,
    }
}

/// Police que le nom `nom` désigne dans des ressources, référence suivie : deux objets distincts de même contenu
/// sont une même police pour le lecteur.
fn police_de<'a>(document: &'a Document, ressources: Option<&'a Dictionary>, nom: &[u8]) -> Option<&'a Object> {
    let polices = ressources?.get(b"Font").ok().and_then(|objet| dictionnaire(document, objet))?;
    match polices.get(nom).ok()? {
        Object::Reference(identifiant) => document.get_object(*identifiant).ok(),
        directe => Some(directe),
    }
}

/// Parcours du contenu des pages. Un formulaire n'est parcouru qu'une fois par mode de rendu à l'appel ; ses
/// appels suivants ajoutent son bilan et ses opérations déroulées, sans le relire.
struct Passe<'a> {
    document: &'a Document,
    connus: BTreeMap<(ObjectId, bool), BilanConnu<'a>>,
    /// Polices choisies depuis le début de la page courante, formulaires compris. `pdf-extract` garde par page
    /// la première police vue sous chaque nom.
    polices: Polices<'a>,
    /// Opérations de dessin déroulées depuis le début du document, formulaires compris.
    operations: usize,
    /// Objets image dessinés par les pages, à vider avant que `pdf-extract` ne tourne.
    images: BTreeSet<ObjectId>,
    /// Contenu en clair de chaque page, donné ensuite à `pdf-extract` à la place de ses flux.
    contenus_des_pages: Vec<(ObjectId, Vec<u8>)>,
    /// Contenu en clair de chaque formulaire parcouru, décodé une seule fois.
    formulaires: BTreeMap<ObjectId, Contenu>,
    /// Octets de contenu décodés depuis le début du document.
    decodes: usize,
}

fn dictionnaire<'a>(document: &'a Document, objet: &'a Object) -> Option<&'a Dictionary> {
    match objet {
        Object::Reference(identifiant) => document.get_dictionary(*identifiant).ok(),
        Object::Dictionary(dictionnaire) => Some(dictionnaire),
        _ => None,
    }
}

fn objets_externes<'a>(document: &'a Document, ressources: &'a Dictionary) -> Option<&'a Dictionary> {
    ressources.get(b"XObject").ok().and_then(|objet| dictionnaire(document, objet))
}

/// Ce qu'une page hérite de l'arbre des pages : ses ressources (son dictionnaire `/Resources`, sinon celui de
/// l'ascendant le plus proche qui en porte un, direct ou référencé : c'est la règle de `pdf-extract`, la passe
/// voit ainsi les mêmes objets que lui) et sa rotation d'affichage `/Rotate`, 0 si aucun nœud n'en porte.
///
/// La chaîne des parents est remontée jusqu'au bout même quand tout est trouvé : `pdf-extract` remonte sans garde
/// pour chaque attribut hérité, et un arbre cyclique ou trop profond le ferait tourner sans fin. Un tel arbre
/// refuse le fichier.
fn heritage_de_page(document: &Document, page: ObjectId) -> Result<(Option<&Dictionary>, i64), String> {
    let mut noeud = document.get_dictionary(page).map_err(|e| format!("page inaccessible : {e}"))?;
    let (mut ressources, mut rotation) = (None, None);
    for _ in 0..ASCENDANTS_MAX {
        if ressources.is_none() {
            ressources = noeud.get(b"Resources").ok().and_then(|objet| dictionnaire(document, objet));
        }
        if rotation.is_none() {
            rotation = noeud.get(b"Rotate").ok();
        }
        let parent = noeud.get(b"Parent").ok().and_then(|parent| parent.as_reference().ok());
        let Some(parent) = parent.and_then(|identifiant| document.get_dictionary(identifiant).ok()) else {
            return Ok((ressources, rotation_lue(document, rotation)?));
        };
        noeud = parent;
    }
    Err(format!("arbre des pages cyclique ou de plus de {ASCENDANTS_MAX} niveaux"))
}

/// Rotation d'affichage ramenée à 0, 90, 180 ou 270 degrés ; toute autre valeur refuse le fichier.
fn rotation_lue(document: &Document, rotation: Option<&Object>) -> Result<i64, String> {
    let degres = match rotation {
        None | Some(Object::Null) => Some(0),
        Some(Object::Reference(identifiant)) => document.get_object(*identifiant).ok().and_then(|o| o.as_i64().ok()),
        Some(directe) => directe.as_i64().ok(),
    };
    match degres.map(|degres| degres.rem_euclid(360)) {
        Some(quart @ (0 | 90 | 180 | 270)) => Ok(quart),
        _ => Err("rotation de page (/Rotate) qui n'est pas un multiple de 90 degrés".to_owned()),
    }
}

fn mode_de_rendu(operation: &Operation) -> Option<i64> {
    let operande = operation.operands.first()?;
    operande.as_i64().ok().or_else(|| operande.as_float().ok().map(|valeur| valeur as i64))
}

impl<'a> Passe<'a> {
    fn nouvelle(document: &'a Document) -> Self {
        Self {
            document,
            connus: BTreeMap::new(),
            polices: Polices::new(),
            operations: 0,
            images: BTreeSet::new(),
            contenus_des_pages: Vec::new(),
            formulaires: BTreeMap::new(),
            decodes: 0,
        }
    }

    /// Bilan et rotation d'affichage d'une page.
    fn page(&mut self, page: ObjectId) -> Result<(Bilan, i64), String> {
        let document = self.document;
        let (ressources, rotation) = heritage_de_page(document, page)?;
        let mut octets = Vec::new();
        for flux in flux_de_contenu(document, page)? {
            octets.extend(self.decoder(flux)?);
            octets.push(b'\n');
        }
        let contenu = contenu_verifie(octets)?;
        self.contenus_des_pages.push((page, contenu.octets));
        self.polices.clear();
        let bilan = self.parcourir(&contenu.operations, ressources, PROFONDEUR_FORMULAIRES, 0, &mut Polices::new())?;
        Ok((bilan, rotation))
    }

    /// Note la police choisie par `Tf`. Un nom qui désigne deux polices différentes sur une même page refuse le
    /// fichier : `pdf-extract` lirait le texte de la seconde avec le codage de la première.
    fn police(&mut self, nom: &[u8], police: &'a Object) -> Result<(), String> {
        match self.polices.get(nom) {
            Some(connue) if *connue != police => Err(format!(
                "police /{} qui désigne deux polices différentes sur la page : le texte de la seconde serait lu \
                 avec le codage de la première",
                String::from_utf8_lossy(nom)
            )),
            Some(_) => Ok(()),
            None => {
                self.polices.insert(nom.to_vec(), police);
                Ok(())
            }
        }
    }

    /// Octets en clair d'un flux, comptés dans la limite du document.
    fn decoder(&mut self, flux: &Stream) -> Result<Vec<u8>, String> {
        let clair = en_clair(flux, CONTENU_MAX.saturating_sub(self.decodes))?;
        self.decodes = self.decodes.saturating_add(clair.len());
        Ok(clair)
    }

    /// Opérations d'un formulaire ; son contenu est décodé à son premier appel et gardé pour `pdf-extract`.
    fn operations_du_formulaire(&mut self, identifiant: ObjectId, flux: &Stream) -> Result<Rc<Vec<Operation>>, String> {
        if let Some(connu) = self.formulaires.get(&identifiant) {
            return Ok(Rc::clone(&connu.operations));
        }
        let octets = self.decoder(flux).map_err(|cause| format!("formulaire : {cause}"))?;
        let contenu = contenu_verifie(octets).map_err(|cause| format!("formulaire : {cause}"))?;
        let operations = Rc::clone(&contenu.operations);
        self.formulaires.insert(identifiant, contenu);
        Ok(operations)
    }

    fn compter(&mut self, operations: usize) -> Result<(), String> {
        self.operations = self.operations.saturating_add(operations);
        if self.operations > OPERATIONS_MAX {
            return Err(format!("contenu trop volumineux, plus de {OPERATIONS_MAX} opérations de dessin"));
        }
        Ok(())
    }

    /// Parcourt un contenu dessiné avec les ressources `ressources`. Suit le mode de rendu du texte (`Tr`) et la
    /// transformation courante (`cm`), sauvés par `q` et rendus par `Q` ; compte textes invisibles et images ;
    /// note dans `choisies` les polices que le contenu choisit, formulaires compris.
    fn parcourir(
        &mut self,
        operations: &[Operation],
        ressources: Option<&'a Dictionary>,
        profondeur: usize,
        mode_initial: i64,
        choisies: &mut Polices<'a>,
    ) -> Result<Bilan, String> {
        let document = self.document;
        let mut bilan = Bilan::default();
        let (mut mode, mut transformation) = (mode_initial, IDENTITE);
        let mut pile: Vec<(i64, Matrice)> = Vec::new();
        for operation in operations {
            self.compter(1)?;
            let nom = operation.operands.first().and_then(|operande| operande.as_name().ok());
            match operation.operator.as_str() {
                "q" => pile.push((mode, transformation)),
                "Q" => (mode, transformation) = pile.pop().unwrap_or((mode, transformation)),
                "cm" => {
                    if let Some(appliquee) = matrice(&operation.operands) {
                        transformation = composer(&appliquee, &transformation);
                    }
                }
                "Tr" => mode = mode_de_rendu(operation).unwrap_or(mode),
                "Tf" => {
                    if let Some((nom, police)) = nom.and_then(|nom| Some((nom, police_de(document, ressources, nom)?)))
                    {
                        self.police(nom, police)?;
                        choisies.insert(nom.to_vec(), police);
                    }
                }
                // `'` et `"` ont été réécrits en `Tj` avant ce parcours, `B`, `b`, `s` et `f*` en `S` ou `f`
                "Tj" | "TJ" => {
                    bilan.encre = true;
                    if MODES_INVISIBLES.contains(&mode) {
                        bilan.invisibles += 1;
                    }
                }
                "S" | "f" | "F" => bilan.encre = true,
                "BI" => bilan.images += 1,
                "Do" => {
                    if let Some(nom) = nom {
                        let appel = Appel {
                            profondeur,
                            invisible: MODES_INVISIBLES.contains(&mode),
                            deplace: !est_identite(&transformation),
                        };
                        let dessine = self.objet_dessine(nom, ressources, appel, choisies)?;
                        bilan.invisibles = bilan.invisibles.saturating_add(dessine.invisibles);
                        bilan.images = bilan.images.saturating_add(dessine.images);
                        bilan.hauteur = bilan.hauteur.max(dessine.hauteur);
                        bilan.encre |= dessine.encre;
                    }
                }
                _ => {}
            }
        }
        Ok(bilan)
    }

    /// Objet appelé par `Do` : une image est comptée, un formulaire est parcouru avec ses propres ressources, ou
    /// celles de l'appelant s'il n'en a pas.
    fn objet_dessine(
        &mut self,
        nom: &[u8],
        ressources: Option<&'a Dictionary>,
        appel: Appel,
        choisies: &mut Polices<'a>,
    ) -> Result<Bilan, String> {
        let document = self.document;
        let externes = ressources.and_then(|ressources| objets_externes(document, ressources));
        let Some(objet) = externes.and_then(|externes| externes.get(nom).ok()) else {
            return Ok(Bilan::default());
        };
        // `pdf-extract` déroule comme un formulaire tout ce que `Do` désigne : un objet qui n'est ni une image
        // (vidée avant qu'il ne tourne) ni un formulaire (parcouru ici) refuse le fichier
        let Object::Reference(identifiant) = objet else {
            return Err("objet dessiné qui n'est pas un objet indirect".to_owned());
        };
        let identifiant = *identifiant;
        let cible = document.get_object(identifiant).map_err(|e| format!("objet dessiné inaccessible : {e}"))?;
        let Object::Stream(flux) = cible else {
            return Err("objet dessiné qui n'est pas un flux".to_owned());
        };
        match flux.dict.get(b"Subtype").ok().and_then(|genre| genre.as_name().ok()) {
            Some(b"Image") => {
                self.images.insert(identifiant);
                Ok(Bilan { images: 1, ..Bilan::default() })
            }
            Some(b"Form") => {
                let bilan = self.formulaire(identifiant, flux, ressources, appel, choisies)?;
                // `pdf-extract` repart de la transformation identité dans chaque formulaire : il placerait
                // ailleurs le texte et les traits d'un formulaire que la page déplace, tourne ou agrandit
                if bilan.encre && (appel.deplace || matrice_propre(flux)) {
                    return Err("formulaire à texte ou à traits dessiné sous une transformation (cm ou /Matrix) : \
                                sa place sur la page ne serait pas la bonne"
                        .to_owned());
                }
                Ok(bilan)
            }
            _ => Err("objet dessiné qui n'est ni une image ni un formulaire".to_owned()),
        }
    }

    /// Bilan d'un formulaire. Avec ses propres ressources, il n'est parcouru qu'une fois par mode de rendu à
    /// l'appel ; sans elles, il dessine avec celles de son appelant, son bilan change d'un appel à l'autre et
    /// n'est jamais gardé.
    fn formulaire(
        &mut self,
        identifiant: ObjectId,
        flux: &'a Stream,
        ressources: Option<&'a Dictionary>,
        appel: Appel,
        choisies: &mut Polices<'a>,
    ) -> Result<Bilan, String> {
        let document = self.document;
        let propres = flux.dict.get(b"Resources").ok().and_then(|objet| dictionnaire(document, objet));
        let cle = propres.is_some().then_some((identifiant, appel.invisible));
        let trop_profond = || format!("plus de {PROFONDEUR_FORMULAIRES} formulaires imbriqués");
        if let Some(connu) = cle.and_then(|cle| self.connus.get(&cle).cloned()) {
            // Un formulaire déjà parcouru n'est pas relu, mais la bibliothèque d'extraction le déroule
            if connu.bilan.hauteur > appel.profondeur {
                return Err(trop_profond());
            }
            self.compter(connu.operations)?;
            for (nom, police) in connu.polices {
                self.police(&nom, police)?;
                choisies.insert(nom, police);
            }
            return Ok(connu.bilan);
        }
        if appel.profondeur == 0 {
            return Err(trop_profond());
        }
        let avant = self.operations;
        let operations = self.operations_du_formulaire(identifiant, flux)?;
        let mode = if appel.invisible { MODES_INVISIBLES[0] } else { 0 };
        let mut polices = Polices::new();
        let dessine = self.parcourir(&operations, propres.or(ressources), appel.profondeur - 1, mode, &mut polices)?;
        let bilan = Bilan { hauteur: dessine.hauteur + 1, ..dessine };
        choisies.extend(polices.iter().map(|(nom, police)| (nom.clone(), *police)));
        if let Some(cle) = cle {
            self.connus.insert(cle, BilanConnu { bilan, operations: self.operations - avant, polices });
        }
        Ok(bilan)
    }
}

/// Circonstances de l'appel d'un objet par `Do`.
#[derive(Debug, Clone, Copy)]
struct Appel {
    /// Niveaux de formulaires encore permis sous cet appel.
    profondeur: usize,
    /// Vrai si le texte est en mode de rendu invisible au moment de l'appel.
    invisible: bool,
    /// Vrai si la transformation courante n'est pas l'identité au moment de l'appel.
    deplace: bool,
}

// ── Caractères et traits (pdf-extract) ──────────────────────────────────────

struct Collecte {
    pages: BTreeMap<u32, PageExtraite>,
    /// Pages ouvertes par `pdf-extract` : toutes doivent l'avoir été.
    vues: BTreeSet<u32>,
    courante: Option<u32>,
    /// Passage du repère du contenu au repère de la page affichée : origine en bas à gauche de la page telle
    /// qu'elle se lit, rotation d'affichage appliquée.
    affichage: Matrice,
    /// Largeur et hauteur de la page affichée, en millièmes de point.
    etendue: (i64, i64),
    /// Premier motif de refus rencontré pendant la collecte.
    refus: Option<String>,
}

/// Position en millièmes de point ; `None` si elle n'est pas finie ou sort des bornes.
fn milliemes(points: f64) -> Option<i64> {
    (points.is_finite() && points.abs() <= BORNE_POINTS).then(|| (points * MILLIEMES).round() as i64)
}

fn coefficients(transformation: &Transform) -> Matrice {
    let t = transformation;
    [t.m11, t.m12, t.m21, t.m22, t.m31, t.m32]
}

fn applique(transformation: &Matrice, x: f64, y: f64) -> (f64, f64) {
    let t = transformation;
    (x * t[0] + y * t[2] + t[4], x * t[1] + y * t[3] + t[5])
}

impl Collecte {
    /// Arrête la collecte : le motif est gardé, `pdf-extract` reçoit une erreur sans texte.
    fn refuser<T>(&mut self, cause: String) -> Result<T, OutputError> {
        self.refus.get_or_insert(cause);
        Err(OutputError::FormatError(std::fmt::Error))
    }

    fn page(&mut self) -> Result<&mut PageExtraite, OutputError> {
        let Some(numero) = self.courante else {
            return self.refuser("contenu dessiné hors de toute page".to_owned());
        };
        if !self.pages.contains_key(&numero) {
            return self.refuser(format!("page {numero} inconnue du document"));
        }
        self.pages.get_mut(&numero).ok_or(OutputError::FormatError(std::fmt::Error))
    }

    /// Point de la page affichée en millièmes, axe vertical vers le bas ; hors bornes, le fichier est refusé.
    fn point(&mut self, (x, y): (f64, f64)) -> Result<(i64, i64), OutputError> {
        match (milliemes(x), milliemes(y).map(|depuis_le_bas| self.etendue.1 - depuis_le_bas)) {
            (Some(x), Some(y)) => Ok((x, y)),
            _ => {
                let page = self.courante.unwrap_or_default();
                self.refuser(format!("page {page} : position hors bornes"))
            }
        }
    }

    /// Garde un trait horizontal ou vertical ; un trait oblique ou réduit à un point est ignoré.
    fn segment(&mut self, de: (f64, f64), vers: (f64, f64)) -> Result<(), OutputError> {
        let (largeur, hauteur) = ((vers.0 - de.0).abs(), (vers.1 - de.1).abs());
        let ((x0, y0), (x1, y1)) = (self.point(de)?, self.point(vers)?);
        let segment = if largeur <= DROITURE && hauteur > DROITURE {
            Segment { x0, y0, x1: x0, y1 }
        } else if hauteur <= DROITURE && largeur > DROITURE {
            Segment { x0, y0, x1, y1: y0 }
        } else {
            return Ok(());
        };
        let page = self.page()?;
        if page.segments.len() >= SEGMENTS_MAX {
            let numero = page.numero;
            return self.refuser(format!("page {numero} : plus de {SEGMENTS_MAX} traits"));
        }
        page.segments.push(segment);
        Ok(())
    }

    fn chemin(&mut self, transformation: &Transform, chemin: &Path) -> Result<(), OutputError> {
        if !chemin.ops.is_empty() {
            self.page()?.traces += 1;
        }
        let vers_la_page = composer(&coefficients(transformation), &self.affichage);
        let mut depart = (0.0, 0.0);
        let mut courant = depart;
        for operation in &chemin.ops {
            match *operation {
                PathOp::MoveTo(x, y) => {
                    courant = applique(&vers_la_page, x, y);
                    depart = courant;
                }
                PathOp::LineTo(x, y) => {
                    let suivant = applique(&vers_la_page, x, y);
                    self.segment(courant, suivant)?;
                    courant = suivant;
                }
                PathOp::CurveTo(_, _, _, _, x, y) => courant = applique(&vers_la_page, x, y),
                PathOp::Rect(x, y, largeur, hauteur) => {
                    let coins = [(x, y), (x + largeur, y), (x + largeur, y + hauteur), (x, y + hauteur)]
                        .map(|(cx, cy)| applique(&vers_la_page, cx, cy));
                    for rang in 0..coins.len() {
                        self.segment(coins[rang], coins[(rang + 1) % coins.len()])?;
                    }
                    depart = coins[0];
                    courant = depart;
                }
                PathOp::Close => {
                    self.segment(courant, depart)?;
                    courant = depart;
                }
            }
        }
        Ok(())
    }
}

impl OutputDev for Collecte {
    fn begin_page(
        &mut self,
        numero: u32,
        boite: &MediaBox,
        _: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), OutputError> {
        self.courante = Some(numero);
        self.vues.insert(numero);
        let rotation = self.page()?.rotation;
        let (largeur, hauteur) = (boite.urx - boite.llx, boite.ury - boite.lly);
        // Point du contenu vers la page telle qu'elle se lit : la rotation d'affichage est horaire
        let (affichage, largeur, hauteur) = match rotation {
            90 => ([0.0, -1.0, 1.0, 0.0, -boite.lly, boite.urx], hauteur, largeur),
            180 => ([-1.0, 0.0, 0.0, -1.0, boite.urx, boite.ury], largeur, hauteur),
            270 => ([0.0, 1.0, -1.0, 0.0, boite.ury, -boite.llx], hauteur, largeur),
            _ => ([1.0, 0.0, 0.0, 1.0, -boite.llx, -boite.lly], largeur, hauteur),
        };
        self.affichage = affichage;
        match (milliemes(largeur), milliemes(hauteur)) {
            (Some(largeur), Some(hauteur)) => self.etendue = (largeur, hauteur),
            _ => return self.refuser(format!("page {numero} : dimensions hors bornes")),
        }
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn output_character(
        &mut self,
        trm: &Transform,
        largeur: f64,
        _: f64,
        taille: f64,
        texte: &str,
    ) -> Result<(), OutputError> {
        // Trm de `pdf-extract` (Tsm × Tm × CTM, taille de police à part), amené dans le repère de la page affichée
        let [a, b, _, d, debut, ligne] = composer(&coefficients(trm), &self.affichage);
        let non_blanc = !texte.trim().is_empty();
        let (echelle, hauteur) = (taille * a, taille * d);
        let penche = b.abs() > PENTE_MAX * (a.abs() + b.abs());
        if non_blanc && (penche || echelle < 0.0 || hauteur < 0.0) {
            // Rangé par abscisse, un texte tourné ou en miroir se lirait dans le désordre, chiffres compris
            let page = self.courante.unwrap_or_default();
            return self.refuser(format!("page {page} : texte tourné ou en miroir, que le lecteur ne sait pas placer"));
        }
        let fin = debut + largeur * echelle;
        let (x0, base) = self.point((debut.min(fin), ligne))?;
        let (x1, _) = self.point((debut.max(fin), ligne))?;
        let Some(taille) = milliemes(hauteur.abs()) else {
            return self.refuser("taille de caractère hors bornes".to_owned());
        };
        let (largeur_page, hauteur_page) = self.etendue;
        let milieu = (x0 + x1) / 2;
        let hors_page = milieu < 0 || milieu > largeur_page || base < 0 || base > hauteur_page;
        let page = self.page()?;
        if hors_page {
            if non_blanc {
                page.textes_hors_page += 1;
            }
            return Ok(());
        }
        if non_blanc && hauteur.abs() < TAILLE_LISIBLE {
            page.textes_invisibles += 1;
            return Ok(());
        }
        if page.glyphes.len() >= GLYPHES_MAX {
            let numero = page.numero;
            return self.refuser(format!("page {numero} : plus de {GLYPHES_MAX} caractères"));
        }
        page.glyphes.push(Glyphe { x0, x1, base, taille, texte: texte.to_owned() });
        Ok(())
    }

    fn begin_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn stroke(&mut self, ctm: &Transform, _: &ColorSpace, _: &[f64], chemin: &Path) -> Result<(), OutputError> {
        self.chemin(ctm, chemin)
    }

    fn fill(&mut self, ctm: &Transform, _: &ColorSpace, _: &[f64], chemin: &Path) -> Result<(), OutputError> {
        self.chemin(ctm, chemin)
    }
}
