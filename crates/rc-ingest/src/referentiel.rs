//! Fichier CSV du référentiel SVT, au format de l'export de la référence (`GET /api/svt/export/csv`) et de son
//! import (`POST /api/svt/import-csv`).
//!
//! Le fichier est lu en entier ou rejeté avec une cause nommée et le numéro de la ligne : aucune fiche n'est
//! écartée en silence.
//!
//! Repris de la référence : texte UTF-8 (marque d'ordre acceptée), sinon Latin-1, sans avertissement de sa
//! part ; ici [`codage`] dit lequel a servi, pour qu'un fichier UTF-8 abîmé lu en Latin-1 se voie ; séparateur `;` s'il est au
//! moins aussi fréquent que `,` dans la première ligne ; en-têtes comparés en minuscules, sans accents courants,
//! espaces et tirets rendus par `_` ; colonnes `code_sygma`, `nom_complet` et `ville` obligatoires ; pays en
//! majuscules, statut en minuscules, statut vide lu « actif » ; valeurs débarrassées de leurs blancs.
//!
//! Écarts voulus avec l'import de la référence, qui met sa table à jour ligne à ligne :
//! - le fichier est le référentiel entier, il ne complète pas le précédent : une fiche absente du fichier est
//!   retirée du référentiel ; la référence ne touche que les codes du fichier ;
//! - un fichier sans aucune fiche est rejeté : il viderait le référentiel ;
//! - sont rejetés aussi, alors que la référence les accepte ou s'arrête sur une erreur : deux en-têtes de même
//!   nom (elle garde le dernier), du texte après un guillemet fermant (elle l'ajoute au champ), une ligne à
//!   plus de champs que d'en-têtes, un retour chariot seul en fin d'enregistrement (lu ici comme une fin de
//!   ligne) ; les lignes sont numérotées comme dans le fichier, lignes vides comprises ;
//! - une ligne en erreur rejette le fichier, la référence l'ignore et garde les autres ;
//! - un code donné deux fois rejette le fichier, la référence garde la dernière ligne ;
//! - un statut inconnu rejette le fichier, la référence le lit « actif » ;
//! - une ville vide est acceptée pour une fiche « à compléter » : l'export de la référence en contient, pour les
//!   fiches qu'elle a créées d'elle-même ;
//! - les colonnes `Préfixe`, `Source` et `Notes` ne sont pas lues : aucune règle ne s'en sert.

use std::fmt;

use rc_core::svt::{Referentiel, Statut, Svt, PAYS_CEMAC};

use crate::csv::{colonne_en_double, en_tete, enregistrements, separateur_de, texte_de, ErreurCsv};

/// Colonnes obligatoires, sous leur nom normalisé.
const COLONNES_REQUISES: [&str; 3] = ["code_sygma", "nom_complet", "ville"];

/// Le fichier n'est pas un référentiel SVT utilisable ; rien n'en est gardé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurReferentiel {
    /// Fichier sans ligne d'en-têtes.
    Vide,
    /// En-têtes sans aucune fiche : le référentiel serait vide.
    SansFiche,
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
    /// Pays hors de la CEMAC.
    PaysInconnu {
        /// Ligne du fichier.
        ligne: usize,
        /// Valeur lue.
        pays: String,
    },
    /// Statut autre que actif, inactif ou a_completer.
    StatutInconnu {
        /// Ligne du fichier.
        ligne: usize,
        /// Valeur lue.
        statut: String,
    },
    /// Code SYGMA donné par deux lignes.
    CodeEnDouble {
        /// Ligne de la seconde fiche.
        ligne: usize,
        /// Code SYGMA.
        code: String,
    },
}

impl From<ErreurCsv> for ErreurReferentiel {
    fn from(erreur: ErreurCsv) -> Self {
        match erreur {
            ErreurCsv::GuillemetNonFerme { ligne } => Self::GuillemetNonFerme { ligne },
            ErreurCsv::TexteApresGuillemet { ligne } => Self::TexteApresGuillemet { ligne },
        }
    }
}

impl fmt::Display for ErreurReferentiel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vide => write!(f, "fichier vide : aucune ligne d'en-têtes"),
            Self::SansFiche => write!(f, "aucune fiche sous les en-têtes : le référentiel serait vide"),
            Self::ColonneManquante { colonne } => write!(f, "colonne obligatoire manquante : {colonne}"),
            Self::ColonneEnDouble { colonne } => write!(f, "colonne présente deux fois : {colonne}"),
            Self::GuillemetNonFerme { ligne } => write!(f, "ligne {ligne} : guillemet jamais fermé"),
            Self::TexteApresGuillemet { ligne } => write!(f, "ligne {ligne} : texte après le guillemet fermant"),
            Self::ChampsEnTrop { ligne } => write!(f, "ligne {ligne} : plus de champs que d'en-têtes"),
            Self::ChampVide { ligne, colonne } => write!(f, "ligne {ligne} : {colonne} vide"),
            Self::PaysInconnu { ligne, pays } => {
                write!(f, "ligne {ligne} : pays inconnu « {pays} » (attendu : CM, TD, CF, CG, GA ou GQ)")
            }
            Self::StatutInconnu { ligne, statut } => {
                write!(f, "ligne {ligne} : statut inconnu « {statut} » (attendu : actif, inactif ou a_completer)")
            }
            Self::CodeEnDouble { ligne, code } => write!(f, "ligne {ligne} : code SYGMA {code} déjà donné plus haut"),
        }
    }
}

impl std::error::Error for ErreurReferentiel {}

/// Codage sous lequel le fichier est lu : `utf-8-bom`, `utf-8` ou `latin-1`.
pub fn codage(octets: &[u8]) -> &'static str {
    match std::str::from_utf8(octets) {
        Ok(texte) if texte.starts_with('\u{feff}') => "utf-8-bom",
        Ok(_) => "utf-8",
        Err(_) => "latin-1",
    }
}

/// Valeurs d'une ligne, par nom de colonne.
struct Ligne<'a> {
    numero: usize,
    colonnes: &'a [String],
    champs: &'a [String],
}

impl Ligne<'_> {
    /// Valeur de la colonne sans ses blancs ; vide si la colonne ou le champ manque.
    fn valeur(&self, colonne: &str) -> &str {
        self.colonnes
            .iter()
            .position(|nom| nom == colonne)
            .and_then(|rang| self.champs.get(rang))
            .map_or("", |champ| champ.trim())
    }

    fn requise(&self, colonne: &'static str) -> Result<String, ErreurReferentiel> {
        match self.valeur(colonne) {
            "" => Err(ErreurReferentiel::ChampVide { ligne: self.numero, colonne }),
            valeur => Ok(valeur.to_owned()),
        }
    }

    fn facultative(&self, colonne: &str) -> Option<String> {
        Some(self.valeur(colonne)).filter(|valeur| !valeur.is_empty()).map(str::to_owned)
    }

    fn fiche(&self) -> Result<Svt, ErreurReferentiel> {
        let ligne = self.numero;
        let code_sygma = self.requise("code_sygma")?;
        let nom_complet = self.requise("nom_complet")?;
        let statut = match self.valeur("statut").to_lowercase().as_str() {
            "" => Statut::Actif,
            code => Statut::depuis_code(code)
                .ok_or_else(|| ErreurReferentiel::StatutInconnu { ligne, statut: code.to_owned() })?,
        };
        let ville = match statut {
            Statut::ACompleter => self.valeur("ville").to_owned(),
            Statut::Actif | Statut::Inactif => self.requise("ville")?,
        };
        let pays = self.facultative("pays").map(|pays| pays.to_uppercase());
        if let Some(inconnu) = pays.as_ref().filter(|pays| !PAYS_CEMAC.contains(&pays.as_str())) {
            return Err(ErreurReferentiel::PaysInconnu { ligne, pays: inconnu.clone() });
        }
        Ok(Svt {
            code_sygma,
            bic: self.facultative("bic"),
            nom_complet,
            nom_court: self.facultative("nom_court"),
            ville,
            pays,
            statut,
        })
    }
}

/// Référentiel SVT d'un fichier CSV, fiches dans l'ordre du fichier ; le fichier est rejeté en entier à la première
/// cause rencontrée.
pub fn lire_referentiel(octets: &[u8]) -> Result<Referentiel, ErreurReferentiel> {
    let texte = texte_de(octets);
    let lus = enregistrements(&texte, separateur_de(&texte))?;
    let Some(((_, bruts), lignes)) = lus.split_first() else {
        return Err(ErreurReferentiel::Vide);
    };
    let colonnes: Vec<String> = bruts.iter().map(|brut| en_tete(brut)).collect();
    if let Some(colonne) = colonne_en_double(&colonnes) {
        return Err(ErreurReferentiel::ColonneEnDouble { colonne: colonne.clone() });
    }
    if let Some(manquante) = COLONNES_REQUISES.iter().find(|requise| !colonnes.iter().any(|nom| nom == *requise)) {
        return Err(ErreurReferentiel::ColonneManquante { colonne: (*manquante).to_owned() });
    }
    if lignes.is_empty() {
        return Err(ErreurReferentiel::SansFiche);
    }
    let mut fiches: Vec<Svt> = Vec::with_capacity(lignes.len());
    let mut codes = std::collections::BTreeSet::new();
    for (numero, champs) in lignes {
        if champs.len() > colonnes.len() {
            return Err(ErreurReferentiel::ChampsEnTrop { ligne: *numero });
        }
        let fiche = Ligne { numero: *numero, colonnes: &colonnes, champs }.fiche()?;
        if !codes.insert(fiche.code_sygma.clone()) {
            return Err(ErreurReferentiel::CodeEnDouble { ligne: *numero, code: fiche.code_sygma });
        }
        fiches.push(fiche);
    }
    // Les codes sont non vides et uniques : le référentiel ne peut plus être refusé
    Referentiel::nouveau(fiches).map_err(|_| ErreurReferentiel::Vide)
}
