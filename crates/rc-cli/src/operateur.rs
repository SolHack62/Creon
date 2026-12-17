//! Verrous de l'opérateur : auteur des actes, mode démonstration ou production, codes de sortie des refus.
//!
//! `--acteur NOM` et `--mode demo|production` sont acceptés par les commandes qui écrivent dans une base
//! (`lire-pdf` et `lire-sygma` avec `--base`, `svt importer`, `rapprocher`), à n'importe quelle place, au plus une
//! fois chacune ; ailleurs elles seraient sans effet et la commande est refusée.
//!
//! - Auteur : le nom donné est écrit au journal pour chaque acte de la commande, avec le rôle `operateur`. Sans
//!   `--acteur`, l'auteur est le produit (`system`). Le nom n'est pas authentifié : il dit qui a lancé la commande,
//!   il ne le prouve pas.
//! - Mode : une base sans mode prend celui qui est demandé, déclaré une fois avec sa ligne de journal ; une base
//!   déclarée garde le sien, et demander l'autre est refusé. Sans `--mode`, la base garde son état.
//! - En production, chaque acte doit nommer son auteur : sans `--acteur`, la commande est refusée, avant même la
//!   création d'une base neuve.
//!
//! - Le mode ne se déclare qu'à la naissance de la base : demander un mode pour une base sans mode qui porte déjà
//!   des faits est refusé.
//!
//! Tout refus d'un verrou sort avec le code [`CODE_VERROU`] et n'écrit aucun fait. Un acte refusé parce qu'une
//! écriture concurrente a changé ce qu'il avait lu, ou parce que la base est restée verrouillée par un autre
//! processus, sort avec le code [`CODE_A_RELANCER`] : le relancer tel quel suffit.
//!
//! Limites : ouvrir une base en écriture peut y écrire des actes du produit, signés `system` même en production
//! (création, migration du schéma, repose des garde-fous), avant qu'un verrou refuse la commande ; ce ne sont pas des
//! faits. Le mode est déclaré juste avant le premier acte, dans sa propre transaction : si cet acte échoue ensuite,
//! ou s'il n'écrit rien (référentiel déjà courant, lecture déjà rangée), le mode reste déclaré.

use std::fmt;

use rc_store::{Acteur, Depot, ErreurStore, Mode};
use serde_json::{json, Value};

use crate::commande::{CODE_A_RELANCER, CODE_USAGE, CODE_VERROU};

/// Plus long nom d'auteur accepté, en caractères.
pub const ACTEUR_MAX: usize = 64;
/// Rôle écrit au journal pour un auteur nommé par `--acteur`.
const ROLE_OPERATEUR: &str = "operateur";
/// Nom de l'auteur des actes du produit lui-même, réservé.
const SYSTEME: &str = "system";
/// Mode rendu pour une base dont le mode n'a pas été déclaré.
const NON_DECLARE: &str = "non_declare";

/// Erreur d'une commande : message pour l'opérateur et code de sortie. Aucun document n'est rendu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErreurCommande {
    /// Code de sortie du binaire.
    pub code: u8,
    /// Message écrit sur la sortie d'erreur.
    pub message: String,
}

impl ErreurCommande {
    /// Refus d'un verrou de l'opérateur.
    pub fn verrou(message: impl Into<String>) -> Self {
        Self { code: CODE_VERROU, message: message.into() }
    }
}

impl From<String> for ErreurCommande {
    /// Commande, fichier, pièce ou base invalide : code [`CODE_USAGE`].
    fn from(message: String) -> Self {
        Self { code: CODE_USAGE, message }
    }
}

impl fmt::Display for ErreurCommande {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Erreur du stockage, précédée de son contexte, avec son code : écriture concurrente [`CODE_A_RELANCER`], mode en
/// conflit [`CODE_VERROU`], toute autre [`CODE_USAGE`].
pub fn erreur_du_store(contexte: &str, erreur: &ErreurStore) -> ErreurCommande {
    let code = match erreur {
        ErreurStore::ARelancer(_) => CODE_A_RELANCER,
        ErreurStore::ModeEnConflit { .. } | ErreurStore::AuteurRequis | ErreurStore::ModeTardif => CODE_VERROU,
        autre if autre.base_occupee() => CODE_A_RELANCER,
        _ => CODE_USAGE,
    };
    ErreurCommande { code, message: format!("{contexte} : {erreur}") }
}

/// Options de l'opérateur données à la commande.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Operateur {
    /// Auteur nommé par `--acteur`.
    pub acteur: Option<String>,
    /// Mode demandé par `--mode`.
    pub mode: Option<Mode>,
}

impl Operateur {
    /// Vrai si aucune option de l'opérateur n'a été donnée.
    pub fn est_vide(&self) -> bool {
        self.acteur.is_none() && self.mode.is_none()
    }
}

/// Nom d'auteur : de 1 à [`ACTEUR_MAX`] lettres, chiffres, espaces intérieures, points, tirets, tirets bas,
/// apostrophes ou arobases. Aucun caractère de contrôle ni invisible : le nom est relu tel quel dans le journal.
fn acteur_lu(texte: &str) -> Result<String, String> {
    if texte.to_lowercase() == SYSTEME {
        return Err(format!(
            "acteur invalide « {} » : « {SYSTEME} » est réservé aux actes du produit, quelle que soit la casse",
            texte.escape_debug()
        ));
    }
    let nombre = texte.chars().count();
    let commence_bien = texte.chars().next().is_some_and(lettre_ou_chiffre);
    let permis =
        |caractere: char| lettre_ou_chiffre(caractere) || matches!(caractere, ' ' | '.' | '-' | '_' | '\'' | '@');
    if nombre == 0 || nombre > ACTEUR_MAX || !commence_bien || texte.trim_end() != texte || !texte.chars().all(permis) {
        return Err(format!(
            "acteur invalide « {} » : de 1 à {ACTEUR_MAX} caractères, une lettre latine ou un chiffre d'abord, puis \
             lettres latines, chiffres, espaces intérieures ou . - _ ' @",
            texte.escape_debug()
        ));
    }
    Ok(texte.to_owned())
}

/// Chiffre ASCII ou lettre de l'alphabet latin, ASCII ou accentuée (Latin-1 et Latin étendu A, hors × et ÷) :
/// une lettre d'une autre écriture qui ressemble à une lettre latine ne passe pas.
fn lettre_ou_chiffre(caractere: char) -> bool {
    caractere.is_ascii_alphanumeric()
        || (matches!(caractere, '\u{c0}'..='\u{17f}') && !matches!(caractere, '\u{d7}' | '\u{f7}'))
}

fn mode_lu(texte: &str) -> Result<Mode, String> {
    Mode::depuis_code(texte)
        .ok_or_else(|| format!("mode invalide « {} » : demo ou production attendu", texte.escape_debug()))
}

/// Retire des arguments `--acteur` et `--mode`, chacun suivi de sa valeur, où qu'ils soient. Rend les options lues
/// et les autres arguments, dans leur ordre.
pub fn extraire_operateur(arguments: &[String]) -> Result<(Operateur, Vec<String>), String> {
    let mut operateur = Operateur::default();
    let mut reste = Vec::with_capacity(arguments.len());
    let mut suite = arguments.iter();
    while let Some(argument) = suite.next() {
        let option = argument.as_str();
        if !matches!(option, "--acteur" | "--mode") {
            reste.push(argument.clone());
            continue;
        }
        let valeur = suite.next().ok_or_else(|| format!("valeur absente après {option}"))?;
        let deja_donnee = if option == "--acteur" {
            operateur.acteur.replace(acteur_lu(valeur)?).is_some()
        } else {
            operateur.mode.replace(mode_lu(valeur)?).is_some()
        };
        if deja_donnee {
            return Err(format!("option donnée deux fois : {option}"));
        }
    }
    Ok((operateur, reste))
}

/// Contrôle fait avant d'ouvrir la base : la production demandée sans auteur est refusée, sans créer de base.
pub fn controler_avant_ouverture(operateur: &Operateur) -> Result<(), ErreurCommande> {
    if operateur.mode == Some(Mode::Production) && operateur.acteur.is_none() {
        return Err(sans_auteur_en_production());
    }
    Ok(())
}

fn sans_auteur_en_production() -> ErreurCommande {
    ErreurCommande::verrou(
        "en production, chaque acte du journal doit nommer son auteur : --acteur NOM est obligatoire ; rien n'est écrit",
    )
}

/// Mode et auteur sous lesquels une commande écrit dans une base, une fois les verrous passés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    mode: Option<Mode>,
    a_declarer: Option<Mode>,
    acteur: Option<String>,
}

impl Instance {
    /// Auteur à écrire au journal.
    pub fn acteur(&self) -> Acteur<'_> {
        match &self.acteur {
            Some(nom) => Acteur { nom, role: ROLE_OPERATEUR },
            None => Acteur::systeme(),
        }
    }

    /// Bloc `instance` du document de sortie : mode de la base (`non_declare` s'il ne l'est pas) et auteur.
    pub fn bloc(&self) -> Value {
        json!({ "mode": self.mode.map_or(NON_DECLARE, Mode::code), "acteur": self.acteur().nom })
    }

    /// Déclare le mode demandé si la base n'en avait pas, avec sa ligne de journal. À appeler juste avant le
    /// premier acte qui écrit : un mode déclaré entre-temps par un autre processus est refusé ([`CODE_VERROU`]).
    pub fn declarer(&self, depot: &mut Depot) -> Result<(), ErreurCommande> {
        if let Some(mode) = self.a_declarer {
            depot.declarer_mode(&self.acteur(), mode).map_err(|erreur| erreur_du_store("mode non déclaré", &erreur))?;
        }
        Ok(())
    }
}

/// Applique les verrous de l'opérateur à une base ouverte, sans rien écrire. Refusés ([`CODE_VERROU`]) : un mode
/// demandé qui n'est pas celui de la base, un mode demandé pour une base qui porte déjà des faits, un acte en
/// production sans auteur. Le mode retenu est donné à la base comme mode attendu : chaque acte le contrôle de
/// nouveau dans sa transaction, ce qui ferme la fenêtre entre cette vérification et l'écriture.
pub fn verrouiller(depot: &mut Depot, operateur: &Operateur) -> Result<Instance, ErreurCommande> {
    controler_avant_ouverture(operateur)?;
    let en_place = depot.mode().map_err(|erreur| erreur_du_store("mode de la base illisible", &erreur))?;
    if let (Some(en_place), Some(demande)) = (en_place, operateur.mode) {
        if en_place != demande {
            return Err(erreur_du_store("verrou", &ErreurStore::ModeEnConflit { en_place, demande }));
        }
    }
    let mode = en_place.or(operateur.mode);
    if mode == Some(Mode::Production) && operateur.acteur.is_none() {
        return Err(sans_auteur_en_production());
    }
    let a_declarer = if en_place.is_none() { operateur.mode } else { None };
    if a_declarer.is_some()
        && !depot.peut_declarer_mode().map_err(|erreur| erreur_du_store("mode de la base illisible", &erreur))?
    {
        return Err(erreur_du_store("verrou", &ErreurStore::ModeTardif));
    }
    depot.attendre_mode(mode);
    Ok(Instance { mode, a_declarer, acteur: operateur.acteur.clone() })
}

/// Mode d'une base pour un document de lecture seule : son code, ou `non_declare`.
pub fn mode_rendu(depot: &Depot) -> Result<&'static str, String> {
    let mode = depot.mode().map_err(|erreur| format!("mode de la base illisible : {erreur}"))?;
    Ok(mode.map_or(NON_DECLARE, Mode::code))
}
