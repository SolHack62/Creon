//! Attendus en CSV générique : les lignes à rapprocher, sous les colonnes du modèle canonique ([`LigneXls`]), sans
//! dépendre d'un export SYGMA. Le fichier est lu en entier ou rejeté à la première cause rencontrée, avec sa ligne.
//!
//! Colonnes obligatoires, en-têtes normalisés comme le référentiel SVT (casse, accents, blancs et tirets) :
//! `code_titre`, `date_reglement` (`JJ/MM/AAAA`), `montant_cash` (montant exact, plafonné comme un relevé),
//! `bic_svt`, `code_sygma_svt`. Le pays est tiré du code titre (2 premiers caractères, CEMAC seulement). Les autres
//! colonnes sont ignorées. Séparateur `;` ou `,`, UTF-8 avec ou sans marque d'ordre, sinon Latin-1.

use std::fmt;

use rc_core::date::Date;
use rc_core::domaine::LigneXls;
use rc_core::montant::parse_montant_plafonne;
use rc_core::svt::PAYS_CEMAC;

use crate::csv::{colonne_en_double, en_tete, enregistrements, separateur_de, texte_de, ErreurCsv};

/// Colonnes obligatoires, sous leur nom normalisé, dans l'ordre où leur absence est signalée.
pub const COLONNES_ATTENDUS: [&str; 5] = ["code_titre", "date_reglement", "montant_cash", "bic_svt", "code_sygma_svt"];

/// Le fichier n'est pas une liste d'attendus utilisable ; rien n'en est gardé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurAttendus {
    /// Fichier sans ligne d'en-têtes.
    Vide,
    /// En-têtes sans aucune ligne.
    SansLigne,
    /// Colonne obligatoire absente.
    ColonneManquante {
        /// Nom normalisé de la colonne.
        colonne: String,
    },
    /// En-tête présent deux fois.
    ColonneEnDouble {
        /// Nom normalisé de la colonne.
        colonne: String,
    },
    /// Guillemet ouvert et jamais fermé.
    GuillemetNonFerme {
        /// Ligne où le champ commence.
        ligne: usize,
    },
    /// Texte entre le guillemet fermant d'un champ et le séparateur suivant.
    TexteApresGuillemet {
        /// Ligne du champ.
        ligne: usize,
    },
    /// Ligne portant plus de champs que d'en-têtes.
    ChampsEnTrop {
        /// Ligne du fichier.
        ligne: usize,
    },
    /// Champ obligatoire vide.
    ChampVide {
        /// Ligne du fichier.
        ligne: usize,
        /// Nom normalisé de la colonne.
        colonne: &'static str,
    },
    /// Date de règlement autre qu'une date réelle `JJ/MM/AAAA` sur deux, deux et quatre chiffres.
    DateInvalide {
        /// Ligne du fichier.
        ligne: usize,
        /// Valeur lue.
        date: String,
    },
    /// Montant illisible ou au-delà du plafond de lecture.
    MontantRefuse {
        /// Ligne du fichier.
        ligne: usize,
        /// Motif, citant le texte lu.
        motif: String,
    },
    /// Code titre dont les deux premiers caractères ne sont pas un pays de la CEMAC.
    PaysInconnu {
        /// Ligne du fichier.
        ligne: usize,
        /// Pays lu.
        pays: String,
    },
}

impl From<ErreurCsv> for ErreurAttendus {
    fn from(erreur: ErreurCsv) -> Self {
        match erreur {
            ErreurCsv::GuillemetNonFerme { ligne } => Self::GuillemetNonFerme { ligne },
            ErreurCsv::TexteApresGuillemet { ligne } => Self::TexteApresGuillemet { ligne },
        }
    }
}

impl fmt::Display for ErreurAttendus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vide => write!(f, "fichier vide : aucune ligne d'en-têtes"),
            Self::SansLigne => write!(f, "aucune ligne sous les en-têtes"),
            Self::ColonneManquante { colonne } => write!(f, "colonne obligatoire manquante : {colonne}"),
            Self::ColonneEnDouble { colonne } => write!(f, "colonne présente deux fois : {colonne}"),
            Self::GuillemetNonFerme { ligne } => write!(f, "ligne {ligne} : guillemet jamais fermé"),
            Self::TexteApresGuillemet { ligne } => write!(f, "ligne {ligne} : texte après le guillemet fermant"),
            Self::ChampsEnTrop { ligne } => write!(f, "ligne {ligne} : plus de champs que d'en-têtes"),
            Self::ChampVide { ligne, colonne } => write!(f, "ligne {ligne} : {colonne} vide"),
            Self::DateInvalide { ligne, date } => {
                write!(f, "ligne {ligne} : date de règlement « {date} » invalide (attendu : JJ/MM/AAAA)")
            }
            Self::MontantRefuse { ligne, motif } => write!(f, "ligne {ligne} : {motif}"),
            Self::PaysInconnu { ligne, pays } => {
                write!(
                    f,
                    "ligne {ligne} : pays du code titre « {pays} » hors CEMAC (attendu : CM, TD, CF, CG, GA ou GQ)"
                )
            }
        }
    }
}

impl std::error::Error for ErreurAttendus {}

/// Correspondance entre les colonnes canoniques et les en-têtes d'une pièce, donnée par un profil d'institution ;
/// par défaut, chaque colonne porte son nom canonique. Les en-têtes sont comparés normalisés (casse, accents, blancs
/// et tirets), comme ceux de la pièce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correspondance {
    /// En-tête normalisé cherché pour chaque colonne de [`COLONNES_ATTENDUS`], dans cet ordre.
    noms: [String; 5],
}

impl Default for Correspondance {
    fn default() -> Self {
        Self { noms: COLONNES_ATTENDUS.map(str::to_owned) }
    }
}

impl Correspondance {
    /// Correspondance de paires (colonne canonique, en-tête de la pièce) ; une colonne absente garde son nom.
    /// Refusée : colonne canonique inconnue ou donnée deux fois, en-tête vide, même en-tête pour deux colonnes.
    pub fn nouvelle<'a>(paires: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Self, String> {
        let mut noms = Self::default().noms;
        let mut donnees = [false; 5];
        for (canonique, source) in paires {
            let Some(rang) = COLONNES_ATTENDUS.iter().position(|nom| *nom == canonique) else {
                return Err(format!(
                    "colonne canonique inconnue « {canonique} » (attendu : {})",
                    COLONNES_ATTENDUS.join(", ")
                ));
            };
            if std::mem::replace(&mut donnees[rang], true) {
                return Err(format!("colonne canonique {canonique} donnée deux fois"));
            }
            let nom = en_tete(source);
            if nom.is_empty() {
                return Err(format!("colonne canonique {canonique} : en-tête vide"));
            }
            noms[rang] = nom;
        }
        match colonne_en_double(&noms) {
            Some(nom) => Err(format!("en-tête « {nom} » donné pour deux colonnes canoniques")),
            None => Ok(Self { noms }),
        }
    }
}

/// Rang, dans la pièce, de chaque colonne de [`COLONNES_ATTENDUS`].
type Rangs = [usize; 5];

fn ligne_attendue(ligne: usize, rangs: &Rangs, champs: &[String]) -> Result<LigneXls, ErreurAttendus> {
    let champ = |indice: usize| {
        let valeur = champs.get(rangs[indice]).map_or("", |champ| champ.trim());
        if valeur.is_empty() {
            return Err(ErreurAttendus::ChampVide { ligne, colonne: COLONNES_ATTENDUS[indice] });
        }
        Ok(valeur.to_owned())
    };
    let code_titre = champ(0)?.to_uppercase();
    let date_reglement = champ(1)?;
    let montant_brut = champ(2)?;
    let bic_svt = champ(3)?;
    let code_sygma_svt = champ(4)?;
    if !date_canonique(&date_reglement) {
        return Err(ErreurAttendus::DateInvalide { ligne, date: date_reglement });
    }
    let montant_cash = parse_montant_plafonne(&montant_brut, true)
        .map_err(|refus| ErreurAttendus::MontantRefuse { ligne, motif: refus.motif() })?;
    let pays: String = code_titre.chars().take(2).collect();
    if !PAYS_CEMAC.contains(&pays.as_str()) {
        return Err(ErreurAttendus::PaysInconnu { ligne, pays });
    }
    Ok(LigneXls { code_titre, date_reglement, montant_cash, bic_svt, code_sygma_svt, pays })
}

/// Vrai pour une date réelle écrite exactement `JJ/MM/AAAA` : la forme sous laquelle les relevés sont appariés.
fn date_canonique(date: &str) -> bool {
    let forme = date.len() == 10
        && date
            .bytes()
            .enumerate()
            .all(|(rang, octet)| if rang == 2 || rang == 5 { octet == b'/' } else { octet.is_ascii_digit() });
    forme && Date::depuis_jj_mm_aaaa(date).is_some()
}

/// Lignes attendues d'un fichier CSV aux colonnes canoniques, dans l'ordre du fichier ; rejet en entier à la
/// première cause rencontrée.
pub fn lire_attendus(octets: &[u8]) -> Result<Vec<LigneXls>, ErreurAttendus> {
    lire_attendus_selon(octets, &Correspondance::default())
}

/// Lignes attendues d'un fichier CSV dont les en-têtes sont ceux de la `correspondance`.
pub fn lire_attendus_selon(octets: &[u8], correspondance: &Correspondance) -> Result<Vec<LigneXls>, ErreurAttendus> {
    let texte = texte_de(octets);
    let lus = enregistrements(&texte, separateur_de(&texte))?;
    let Some(((_, bruts), lignes)) = lus.split_first() else {
        return Err(ErreurAttendus::Vide);
    };
    let colonnes: Vec<String> = bruts.iter().map(|brut| en_tete(brut)).collect();
    if let Some(colonne) = colonne_en_double(&colonnes) {
        return Err(ErreurAttendus::ColonneEnDouble { colonne: colonne.clone() });
    }
    let mut rangs: Rangs = [0; 5];
    for (rang, cherche) in rangs.iter_mut().zip(&correspondance.noms) {
        *rang = colonnes
            .iter()
            .position(|nom| nom == cherche)
            .ok_or_else(|| ErreurAttendus::ColonneManquante { colonne: cherche.clone() })?;
    }
    if lignes.is_empty() {
        return Err(ErreurAttendus::SansLigne);
    }
    lignes
        .iter()
        .map(|(numero, champs)| {
            if champs.len() > colonnes.len() {
                return Err(ErreurAttendus::ChampsEnTrop { ligne: *numero });
            }
            ligne_attendue(*numero, &rangs, champs)
        })
        .collect()
}
