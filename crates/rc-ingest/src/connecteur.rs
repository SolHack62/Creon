//! Connecteurs des pièces sources vers le modèle canonique de `rc-core` : une pièce est reconnue à ses premiers
//! octets, jamais à son extension, puis lue par le premier connecteur qui accepte sa signature, dans un ordre fixe.
//!
//! Le modèle canonique a deux formes : des lignes attendues ([`LigneXls`]) ou des mouvements de relevé
//! ([`TransactionPdf`]). SYGMA n'est qu'un connecteur parmi d'autres : il n'existe que si la fonctionnalité `sygma`
//! est compilée, et des attendus peuvent arriver par un CSV générique ([`crate::attendus`]).
//!
//! Une image (scan, photo) est rejetée sous son nom : un moteur déterministe ne fait aucune lecture optique (OCR),
//! dont le résultat dépendrait du modèle de reconnaissance. Les rejets nommés des lecteurs sont gardés tels quels.

use rc_core::domaine::{Anomalie, LigneXls, TransactionPdf};

use crate::attendus::lire_attendus;
use crate::pdf::{parse_pdf, ErreurPdf};

/// Nom d'un rejet prononcé avant tout connecteur (image, format inconnu).
pub const AUCUN_CONNECTEUR: &str = "aucun";

/// Nature d'une pièce, d'après ses premiers octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Signature {
    /// Document PDF (`%PDF-`).
    Pdf,
    /// Classeur au format composé OLE2 (`.xls` binaire).
    ClasseurOle,
    /// Archive ZIP : classeur `.xlsx`, `.xlsb` ou `.ods`.
    ClasseurZip,
    /// Image, sous son format (`png`, `jpeg`, `tiff`, `gif`).
    Image(&'static str),
    /// Texte sans octet nul : CSV ou texte délimité.
    Texte,
    /// Texte balisé (HTML ou XML) : souvent un faux classeur, page web enregistrée sous l'extension `.xls`.
    Html,
    /// Aucune nature reconnue.
    Inconnue,
}

/// Longueur du début de pièce examiné pour décider qu'elle est du texte.
const ECHANTILLON_TEXTE: usize = 4096;

const OLE2: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

const IMAGES: [(&[u8], &str); 5] = [
    (b"\x89PNG\r\n\x1a\n", "png"),
    (&[0xFF, 0xD8, 0xFF], "jpeg"),
    (b"II*\0", "tiff"),
    (b"MM\0*", "tiff"),
    (b"GIF8", "gif"),
];

/// Signature d'une pièce, d'après ses premiers octets.
pub fn signature(octets: &[u8]) -> Signature {
    if octets.starts_with(b"%PDF-") {
        return Signature::Pdf;
    }
    if octets.starts_with(&OLE2) {
        return Signature::ClasseurOle;
    }
    if octets.starts_with(b"PK\x03\x04") {
        return Signature::ClasseurZip;
    }
    if let Some((_, format)) = IMAGES.iter().find(|(entete, _)| octets.starts_with(entete)) {
        return Signature::Image(format);
    }
    let debut = &octets[..octets.len().min(ECHANTILLON_TEXTE)];
    if !debut.is_empty() && !debut.contains(&0) {
        let sans_marque = debut.strip_prefix(b"\xef\xbb\xbf").unwrap_or(debut);
        return match sans_marque.iter().find(|octet| !octet.is_ascii_whitespace()) {
            Some(b'<') => Signature::Html,
            _ => Signature::Texte,
        };
    }
    Signature::Inconnue
}

/// Pièce rendue au modèle canonique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// Lignes attendues, à rapprocher, avec les anomalies de lecture.
    Attendus {
        /// Lignes, dans l'ordre de la pièce.
        lignes: Vec<LigneXls>,
        /// Anomalies de lecture.
        anomalies: Vec<Anomalie>,
    },
    /// Mouvements d'un relevé.
    Mouvements {
        /// Pays CEMAC reconnu sur le relevé.
        pays: Option<&'static str>,
        /// Période du relevé, vide si la pièce ne la porte pas.
        periode: String,
        /// Transactions, dans l'ordre du relevé.
        transactions: Vec<TransactionPdf>,
    },
}

/// Pièce lue, avec le connecteur qui l'a lue et sa signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceLue {
    /// Nom du connecteur.
    pub connecteur: &'static str,
    /// Signature reconnue.
    pub signature: Signature,
    /// Contenu canonique.
    pub piece: Piece,
}

/// Pièce rejetée en entier : rien n'en est gardé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejetPiece {
    /// Connecteur qui a rejeté la pièce, [`AUCUN_CONNECTEUR`] si aucun ne l'a prise.
    pub connecteur: &'static str,
    /// Motif court : `illisible`, `chiffre`, `image`, `ligne`, `page`, `operation`, `contenu` ou `format`.
    pub motif: &'static str,
    /// Message pour l'opérateur, citant le fichier.
    pub message: String,
}

/// Lecteur d'une nature de pièce vers le modèle canonique.
pub trait Connecteur: Sync {
    /// Nom stable du connecteur, écrit dans les rejets et les journaux.
    fn nom(&self) -> &'static str;
    /// Vrai si le connecteur lit les pièces de cette signature.
    fn accepte(&self, signature: Signature) -> bool;
    /// Lit la pièce en entier ou la rejette.
    fn lire(&self, octets: &[u8], fichier: &str) -> Result<Piece, RejetPiece>;
}

/// Relevé PDF à couche texte ([`crate::pdf`]).
struct RelevePdf;

impl Connecteur for RelevePdf {
    fn nom(&self) -> &'static str {
        "releve-pdf"
    }

    fn accepte(&self, signature: Signature) -> bool {
        signature == Signature::Pdf
    }

    fn lire(&self, octets: &[u8], fichier: &str) -> Result<Piece, RejetPiece> {
        match parse_pdf(octets, fichier) {
            Ok(releve) => Ok(Piece::Mouvements {
                pays: releve.pays,
                periode: releve.periode,
                transactions: releve.transactions.iter().map(|lue| lue.transaction_pdf()).collect(),
            }),
            Err(erreur) => {
                let motif = match erreur {
                    ErreurPdf::Illisible { .. } => "illisible",
                    ErreurPdf::Chiffre { .. } => "chiffre",
                    ErreurPdf::Image { .. } => "image",
                    ErreurPdf::LigneIncomplete { .. } => "ligne",
                    ErreurPdf::PageDouteuse { .. } => "page",
                };
                Err(RejetPiece { connecteur: self.nom(), motif, message: erreur.to_string() })
            }
        }
    }
}

/// Export SYGMA en classeur ([`crate::sygma`]), présent avec la fonctionnalité `sygma`.
struct ClasseurSygma;

impl Connecteur for ClasseurSygma {
    fn nom(&self) -> &'static str {
        "sygma"
    }

    fn accepte(&self, signature: Signature) -> bool {
        matches!(signature, Signature::ClasseurOle | Signature::ClasseurZip)
    }

    #[cfg(feature = "sygma")]
    fn lire(&self, octets: &[u8], fichier: &str) -> Result<Piece, RejetPiece> {
        use crate::sygma::{parse_xls, ErreurXls};
        match parse_xls(octets, fichier) {
            Ok((lignes, anomalies)) => {
                Ok(Piece::Attendus { lignes: lignes.iter().map(|lue| lue.ligne_xls()).collect(), anomalies })
            }
            Err(erreur) => {
                let motif = match erreur {
                    ErreurXls::Illisible { .. } => "illisible",
                    ErreurXls::OperationIndetectable { .. } => "operation",
                };
                Err(RejetPiece { connecteur: self.nom(), motif, message: erreur.to_string() })
            }
        }
    }

    #[cfg(not(feature = "sygma"))]
    fn lire(&self, _octets: &[u8], fichier: &str) -> Result<Piece, RejetPiece> {
        Err(RejetPiece {
            connecteur: self.nom(),
            motif: "format",
            message: format!("Classeur rejeté '{fichier}' : connecteur SYGMA absent de cette compilation"),
        })
    }
}

/// Attendus en CSV générique ([`crate::attendus`]).
struct AttendusCsv;

impl Connecteur for AttendusCsv {
    fn nom(&self) -> &'static str {
        "attendus-csv"
    }

    fn accepte(&self, signature: Signature) -> bool {
        signature == Signature::Texte
    }

    fn lire(&self, octets: &[u8], fichier: &str) -> Result<Piece, RejetPiece> {
        match lire_attendus(octets) {
            Ok(lignes) => Ok(Piece::Attendus { lignes, anomalies: Vec::new() }),
            Err(erreur) => Err(RejetPiece {
                connecteur: self.nom(),
                motif: "contenu",
                message: format!("Attendus CSV rejetés '{fichier}' : {erreur}"),
            }),
        }
    }
}

static CONNECTEURS: [&dyn Connecteur; 3] = [&RelevePdf, &ClasseurSygma, &AttendusCsv];

/// Connecteurs connus, dans l'ordre où ils sont essayés.
pub fn connecteurs() -> &'static [&'static dyn Connecteur] {
    &CONNECTEURS
}

/// Rejet d'une pièce qu'aucun connecteur ne lit, d'après sa seule signature : image (aucune lecture optique),
/// texte balisé HTML ou XML (faux classeur) ou nature inconnue. `None` si un connecteur peut la lire.
pub fn rejet_sans_connecteur(signature: Signature, fichier: &str) -> Option<RejetPiece> {
    let (motif, message) = match signature {
        Signature::Image(format) => (
            "image",
            format!(
                "Pièce rejetée '{fichier}' : image {format} sans couche texte ; aucune lecture optique (OCR) dans un \
                 moteur déterministe, demander la pièce d'origine (PDF texte, classeur ou CSV)"
            ),
        ),
        Signature::Html => (
            "format",
            format!(
                "Pièce rejetée '{fichier}' : document HTML ou XML (faux classeur), aucun connecteur ne le lit ; \
                 l'enregistrer au format xlsx, xls ou CSV"
            ),
        ),
        Signature::Inconnue => {
            ("format", format!("Pièce rejetée '{fichier}' : format non reconnu (ni PDF, ni classeur, ni texte)"))
        }
        Signature::Pdf | Signature::ClasseurOle | Signature::ClasseurZip | Signature::Texte => return None,
    };
    Some(RejetPiece { connecteur: AUCUN_CONNECTEUR, motif, message })
}

/// Lit une pièce par le premier connecteur qui accepte sa signature ; une pièce qu'aucun connecteur ne lit est
/// rejetée sans lecture ([`rejet_sans_connecteur`]).
pub fn lire_piece(octets: &[u8], fichier: &str) -> Result<PieceLue, RejetPiece> {
    let signature = signature(octets);
    if let Some(rejet) = rejet_sans_connecteur(signature, fichier) {
        return Err(rejet);
    }
    let Some(connecteur) = CONNECTEURS.iter().find(|connecteur| connecteur.accepte(signature)) else {
        return Err(RejetPiece {
            connecteur: AUCUN_CONNECTEUR,
            motif: "format",
            message: format!("Pièce rejetée '{fichier}' : aucun connecteur pour cette pièce"),
        });
    };
    let piece = connecteur.lire(octets, fichier)?;
    Ok(PieceLue { connecteur: connecteur.nom(), signature, piece })
}
