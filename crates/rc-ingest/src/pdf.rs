//! Lecteur des relevés PDF à couche texte : du fichier au [`Releve`], ou rejet du fichier entier.
//!
//! Portage de `parse_pdf` et `detect_pays` de `services/pdf_parser.py`. Aucune lecture partielle :
//! - fichier illisible ou chiffré : rejet ;
//! - une seule page image, ou à couche texte invisible, rejette tout le document, pages nommées (D-PDF-1 et 2),
//!   avec une anomalie bloquante `PDF_IMAGE` (D-PDF-3) ;
//! - une ligne de code 006 sans date, incomplète ou sans NRT rejette le fichier, page et ligne nommées (D-PDF-4) ;
//! - il en va de même d'une ligne 006 dont une cellule n'est pas fermée par les traits ou dont le texte déborde ;
//! - une page qui porte deux dates différentes, une date impossible ou une date placée sous le haut d'un
//!   tableau de transactions rejette le fichier, page nommée (D-PDF-7) ; seul le texte hors des cellules date une
//!   page, et un cartouche d'en-tête dessiné en tableau ne compte pas pour un tableau de transactions ;
//! - un caractère dessiné une seconde fois au même endroit (faux gras) est lu une fois, et compté dans le compte
//!   rendu ;
//! - une ligne de texte hors de tout tableau qui ressemble à une ligne de transaction rejette le fichier ;
//! - les pages sans texte ni image sont tolérées et comptées, sauf si le document n'a que des pages vides.
//!
//! Classement d'une page : image dès qu'un texte y est montré en mode invisible ou placé hors de la page ; sinon
//! texte dès qu'un caractère non blanc y est placé ; sinon image si une image ou un tracé y est dessiné (texte
//! converti en courbes, dessin seul) ; sinon vide. Aucune reconnaissance de caractères n'est faite.

use std::fmt;

use rc_core::domaine::{types, Anomalie};

use crate::pdf_extraction::{extraire, PageExtraite, Refus};
use crate::pdf_tableau::{lire_page_selon, sans_doublons, texte, Glyphe};
use crate::releve::{lire_pages, tableau_de_transactions, CompteRendu, Motifs, PageReleve, Rejet, Releve};

/// Rejet d'un relevé PDF ; le fichier n'est jamais lu en partie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurPdf {
    /// Fichier que le lecteur ne sait pas ouvrir ou parcourir.
    Illisible {
        /// Nom du fichier.
        fichier: String,
        /// Cause du refus.
        cause: String,
    },
    /// Fichier chiffré dont l'ouverture demande un mot de passe.
    Chiffre {
        /// Nom du fichier.
        fichier: String,
    },
    /// Document dont au moins une page est une image ou porte une couche texte invisible.
    Image {
        /// Nom du fichier.
        fichier: String,
        /// Numéros des pages image, à partir de 1.
        pages: Vec<u32>,
        /// Nombre de pages du document.
        nb_pages: usize,
    },
    /// Ligne de code 006 sans date connue, incomplète ou sans NRT.
    LigneIncomplete {
        /// Nom du fichier.
        fichier: String,
        /// Numéro de la page.
        page: u32,
        /// Rang de la ligne dans son tableau, à partir de 1, en-têtes compris.
        ligne: usize,
        /// Motif du rejet.
        cause: String,
    },
    /// Page dont la lecture n'est pas sûre : deux dates différentes, date impossible ou placée sous le haut d'un
    /// tableau, ligne de transaction hors de tout tableau.
    PageDouteuse {
        /// Nom du fichier.
        fichier: String,
        /// Numéro de la page.
        page: u32,
        /// Motif du rejet, dates ou ligne citées.
        cause: String,
    },
}

impl ErreurPdf {
    /// Anomalie bloquante `PDF_IMAGE` d'un document image ; les autres rejets n'en portent pas.
    pub fn anomalie(&self) -> Option<Anomalie> {
        matches!(self, Self::Image { .. }).then(|| Anomalie::nouvelle(types::PDF_IMAGE, self.to_string()))
    }
}

impl fmt::Display for ErreurPdf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Illisible { fichier, cause } => {
                write!(f, "Relevé PDF rejeté '{fichier}' : fichier illisible ({cause})")
            }
            Self::Chiffre { fichier } => {
                write!(f, "Relevé PDF rejeté '{fichier}' : fichier chiffré, son ouverture demande un mot de passe")
            }
            Self::Image { fichier, pages, nb_pages } => {
                let numeros: Vec<String> = pages.iter().map(u32::to_string).collect();
                write!(
                    f,
                    "Relevé PDF rejeté '{fichier}' : page(s) image {} sur {nb_pages} page(s) ; un document image ou à \
                     couche texte invisible n'est jamais lu automatiquement",
                    numeros.join(", ")
                )
            }
            Self::LigneIncomplete { fichier, page, ligne, cause } => {
                write!(f, "Relevé PDF rejeté '{fichier}' : page {page}, ligne {ligne} : {cause}")
            }
            Self::PageDouteuse { fichier, page, cause } => {
                write!(f, "Relevé PDF rejeté '{fichier}' : page {page} : {cause}")
            }
        }
    }
}

impl std::error::Error for ErreurPdf {}

/// Nature d'une page, d'après ce qui y est dessiné.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nature {
    Texte,
    Image,
    Vide,
}

fn nature(page: &PageExtraite) -> Nature {
    let a_du_texte = page.glyphes.iter().any(|glyphe| !glyphe.texte.trim().is_empty());
    if page.textes_invisibles > 0 || page.textes_hors_page > 0 {
        Nature::Image
    } else if a_du_texte {
        Nature::Texte
    } else if page.images > 0 || page.traces > 0 {
        Nature::Image
    } else {
        Nature::Vide
    }
}

/// Pages du relevé et nombre de caractères dessinés deux fois (faux gras) qui n'ont été lus qu'une fois. Le texte
/// placé au-dessus du premier tableau de transactions d'une page est le seul qui puisse la dater.
fn pages_releve(pages: &[PageExtraite], motifs: &Motifs) -> Result<(Vec<PageReleve>, usize), String> {
    let mut lues = Vec::with_capacity(pages.len());
    let mut caracteres_doubles = 0;
    for page in pages {
        let (uniques, doubles) = sans_doublons(&page.glyphes);
        caracteres_doubles += doubles;
        let glyphes: Vec<&Glyphe> = uniques.iter().collect();
        let lue = lire_page_selon(&uniques, &page.segments, |tableau| tableau_de_transactions(tableau, motifs))
            .map_err(|refus| format!("page {} : {refus}", page.numero))?;
        lues.push(PageReleve {
            numero: page.numero,
            texte: texte(&glyphes),
            texte_avant: lue.texte_avant,
            texte_apres: lue.texte_apres,
            tableaux: lue.tableaux,
        });
    }
    Ok((lues, caracteres_doubles))
}

/// Lit un relevé PDF à couche texte. `fichier` est le nom repris dans les messages de rejet.
pub fn parse_pdf(octets: &[u8], fichier: &str) -> Result<Releve, ErreurPdf> {
    let fichier = fichier.to_owned();
    let illisible = |cause: String| ErreurPdf::Illisible { fichier: fichier.clone(), cause };
    let pages = match extraire(octets) {
        Ok(pages) => pages,
        Err(Refus::Chiffre) => return Err(ErreurPdf::Chiffre { fichier }),
        Err(Refus::Illisible(cause)) => return Err(illisible(cause)),
    };
    let natures: Vec<Nature> = pages.iter().map(nature).collect();
    let images: Vec<u32> =
        pages.iter().zip(&natures).filter(|(_, n)| **n == Nature::Image).map(|(p, _)| p.numero).collect();
    if !images.is_empty() {
        return Err(ErreurPdf::Image { fichier, pages: images, nb_pages: pages.len() });
    }
    let pages_vides = natures.iter().filter(|n| **n == Nature::Vide).count();
    if pages_vides == pages.len() {
        return Err(illisible("aucun texte ni image dans le document".to_owned()));
    }
    let motifs = Motifs::nouveaux().map_err(|erreur| illisible(format!("motifs de lecture invalides : {erreur}")))?;
    let (lues, caracteres_doubles) = pages_releve(&pages, &motifs).map_err(&illisible)?;
    match lire_pages(&lues, &motifs) {
        Ok(releve) => {
            let compte_rendu = CompteRendu { pages_vides, caracteres_doubles, ..releve.compte_rendu };
            Ok(Releve { compte_rendu, ..releve })
        }
        Err(Rejet::Ligne(rejet)) => {
            Err(ErreurPdf::LigneIncomplete { fichier, page: rejet.page, ligne: rejet.ligne, cause: rejet.cause })
        }
        Err(Rejet::Page(rejet)) => Err(ErreurPdf::PageDouteuse { fichier, page: rejet.page, cause: rejet.cause }),
    }
}
