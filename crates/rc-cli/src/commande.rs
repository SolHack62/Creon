//! Commandes du binaire `recon` : arguments, lecture surveillée d'un relevé, document de sortie et code de sortie.
//!
//! `recon lire` (format reconnu aux premiers octets : relevé PDF, classeur SYGMA ou attendus CSV), `recon lire-pdf`
//! et `recon lire-sygma`, suivis de `<fichier> [--delai-ms N] [--memoire-mio M] [--base B]`. La
//! commande calcule l'empreinte SHA-256 de la pièce, lance la
//! lecture dans un sous-processus (`recon ouvrier-pdf` ou `ouvrier-sygma`, le même binaire) et écrit un document JSON :
//! `{ fichier, sha256, taille, lecture, supervision }` (limites appliquées, durée et pic de mémoire mesurés). Tout ce qui empêche une lecture entière et sûre est un rejet nommé,
//! jamais une lecture partielle : relevé refusé par le lecteur, délai dépassé, plafond mémoire atteint,
//! sous-processus arrêté, sortie trop longue ou qui n'est pas le document attendu.
//!
//! Avec `--base`, la pièce, la lecture, son anomalie et la ligne de journal sont rangées en une transaction
//! (`rc-store`) et le document porte un bloc `enregistrement`. Si le rangement échoue, aucun document n'est rendu.
//! Sans `--base`, rien n'est rangé : l'appelant garde le document de sortie.
//!
//! `recon journal verifier --base B` recalcule la chaîne du journal. `recon rapprocher` rapproche un export lu avec
//! les relevés lus, depuis la base : voir [`crate::rapprochement`]. `recon rapprocher` et `recon rapport` tournent
//! dans un sous-processus enfermé, sous délai et plafond mémoire comme les lecteurs : voir [`crate::enclos`].
//!
//! Les commandes qui écrivent dans une base acceptent `--acteur NOM` et `--mode demo|production` : voir
//! [`crate::operateur`]. Codes de sortie : [`CODE_LU`], [`CODE_USAGE`], [`CODE_REJET`], [`CODE_A_RELANCER`],
//! [`CODE_VERROU`], [`CODE_BORNE`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rc_store::Periode;
use serde_json::{json, Value};

use crate::document::{objet, Document};
use crate::enclos::{enveloppe, executer_dans_l_enclos, Bornes, Sortie, ARGUMENT_ENCLOS, RAPPROCHEMENT, RESTITUTION};
use crate::enregistrement::{empreinte_en_flux, enregistrer, etat_base, ouvrir, verifier_journal, PieceLue};
use crate::operateur::{controler_avant_ouverture, extraire_operateur, verrouiller, ErreurCommande, Operateur};
use crate::ouvrier::{
    exiger_fichier_ordinaire, format_reconnu, lire, nom_du_fichier, profil_applicable, rejet, Format,
};
use crate::rapport::{restituer, DemandeDeRapport};
use crate::rapprochement::{rapprocher, DemandeDeRapprochement};
use crate::stats::statistiques;
use crate::supervision::{executer_mesure, Issue, Limites};
use crate::svt::importer_referentiel;
use crate::tete::{comparer_les_tetes, noter_la_tete};

/// Code de sortie : relevé lu en entier.
pub const CODE_LU: u8 = 0;
/// Code de sortie : commande mal formée ou pièce inaccessible ; rien n'a été lu.
pub const CODE_USAGE: u8 = 1;
/// Code de sortie : relevé rejeté, motif dans le document de sortie.
pub const CODE_REJET: u8 = 2;
/// Code de sortie : une écriture concurrente a changé ce que la commande avait lu ; rien n'est écrit, la relancer
/// telle quelle.
pub const CODE_A_RELANCER: u8 = 3;
/// Code de sortie : verrou de l'opérateur refusé (mode de la base différent, auteur absent en production) ; rien
/// n'est écrit.
pub const CODE_VERROU: u8 = 4;
/// Code de sortie : rapprochement ou restitution arrêté au délai ou au plafond mémoire ; aucun document n'est
/// rendu.
pub const CODE_BORNE: u8 = 5;

/// Délai de lecture par défaut, en millisecondes. Garde-fou provisoire (D-PDF-8), à régler sur des relevés réels.
pub const DELAI_DEFAUT_MS: u64 = 60_000;
/// Plus long délai accepté, en millisecondes (une heure).
pub const DELAI_MAX_MS: u64 = 3_600_000;
/// Plafond mémoire du lecteur par défaut, en Mio. Garde-fou provisoire (D-PDF-8), à régler sur des relevés réels.
pub const MEMOIRE_DEFAUT_MIO: u64 = 1024;
/// Plus haut plafond mémoire accepté, en Mio (1 Tio).
pub const MEMOIRE_MAX_MIO: u64 = 1024 * 1024;
/// Octets dans un Mio.
pub const MIO: u64 = 1024 * 1024;
/// Taille maximale d'une pièce, en octets : celle que le lecteur accepte (64 Mio).
pub const PIECE_MAX: u64 = 64 * MIO;
/// Taille maximale du document de lecture rendu par le sous-processus, en octets (64 Mio). Elle borne aussi la
/// mémoire du processus lanceur, qui tient environ 13 fois cette sortie (arbre JSON de la lecture, texte reçu et
/// forme canonique rangée) : vers 830 Mio au plus. Garde-fou provisoire, 2,4 fois la sortie mesurée sur
/// 100 000 lignes SYGMA fictives (26,8 Mio, voir `CALIBRAGE.md`). Au-delà, la pièce est rejetée `sortie`.
pub const LECTURE_SORTIE_MAX: usize = 64 * 1024 * 1024;

/// Aide affichée pour une commande mal formée.
pub const USAGE: &str = "Usage : recon lire <fichier> [--profil P] [--delai-ms N] [--memoire-mio M] [--base B [OP]]\n\
    \x20       recon lire-pdf <fichier> [--delai-ms N] [--memoire-mio M] [--base B [OP]]\n\
    \x20       recon lire-sygma <fichier> [--delai-ms N] [--memoire-mio M] [--base B [OP]]\n\
    \x20       recon journal verifier --base B\n\
    \x20       recon journal tete --base B --vers F\n\
    \x20       recon journal comparer --base B --avec F\n\
    \x20       recon base etat --base B\n\
    \x20       recon svt importer <fichier> --base B [OP]\n\
    \x20       recon rapprocher --base B --export E [--releve R]... [--au JJ/MM/AAAA] [--regles F] [BORNES] [OP]\n\
    \x20       recon rapport --base B --rapprochement N [--vers F] [BORNES]\n\
    BORNES : [--delai-ms N] [--memoire-mio M], délai et plafond mémoire du sous-processus du rapprochement ou de la\n\
    restitution, mêmes valeurs et mêmes défauts que pour une lecture.\n\
    OP : [--acteur NOM] [--mode demo|production], pour les seules commandes qui écrivent dans une base.\n\
    Lit un relevé PDF à couche texte, ou un export SYGMA en classeur, dans un sous-processus surveillé et écrit\n\
    un document JSON.\n\
    N : délai de lecture en millisecondes, de 1 à 3600000 (60000 par défaut).\n\
    M : plafond de mémoire du lecteur en Mio, de 1 à 1048576 (1024 par défaut).\n\
    B : base où ranger la pièce, la lecture, son anomalie et la ligne de journal ; créée si elle n'existe pas.\n\
    journal verifier : recalcule la chaîne du journal et contrôle contre lui pièces, lectures et anomalies,\n\
    sans rien écrire ; code 0 si tout est juste, 2 sinon. Noter la tête rendue hors de la base.\n\
    journal tete : ajoute au fichier F, à tenir sur un support séparé de la base, la tête du journal (numéro et\n\
    empreinte de sa dernière ligne) ; refusé (code 2, rien n'est écrit) si la base a un défaut ou si une tête\n\
    déjà notée dans F n'est plus dans le journal. Un fichier F par base.\n\
    journal comparer : contrôle la base, puis que chaque tête notée dans F est encore dans le journal ; code 0\n\
    si tout concorde, 2 si le journal a été tronqué ou réécrit depuis, ou si la base a un défaut.\n\
    base etat : nombres de pièces, de lectures, d'anomalies et de lignes de journal, octets des pièces rangées\n\
    et taille du fichier de la base.\n\
    rapprocher : rapproche l'export E avec les relevés R, désignés par l'empreinte SHA-256 rendue à leur\n\
    lecture ; la dernière lecture rangée de chaque pièce est utilisée. Le résultat, ses anomalies classées et la\n\
    ligne de journal sont rangés dans B. --au : date de référence des âges (aujourd'hui, en UTC, par défaut).\n\
    Si B porte un référentiel SVT, le dernier importé est utilisé : code SVT de chaque ligne contrôlé (SVT\n\
    absent ou inactif : feuille bloquée ; un SVT absent met tout le rapprochement en attente), compte des\n\
    transactions cherché au référentiel. Sinon le document le dit et ce contrôle n'est pas fait.\n\
    rapport : synthèse JSON du rapprochement rangé N de B, ouverte en lecture seule ; avec --vers, classeur\n\
    xlsx en cinq feuilles (Synthese, Rapprochements, Ecarts_Anomalies, Journal_Piste_Audit, Detail_Pieces) écrit\n\
    d'un coup dans F, jamais par-dessus un fichier différent. Refusé (code 1, rien n'est écrit) si un montant\n\
    compte plus de quinze chiffres significatifs ou si un texte dépasse ce qu'une cellule garde ; base avec un\n\
    défaut : code 2, rien n'est écrit.\n\
    svt importer : lit le fichier CSV d'un référentiel SVT (format de l'export de la référence) et en fait le\n\
    référentiel courant de B, avec sa ligne de journal ; fichier rejeté en entier (code 1, cause et ligne) à la\n\
    première fiche invalide. Importer le référentiel déjà courant n'écrit rien.\n\
    --acteur : auteur écrit au journal pour chaque acte (rôle operateur), sans authentification ; sans lui,\n\
    l'auteur est system. Obligatoire en production.\n\
    --mode : nature des données de B ; une base sans mode prend celui demandé, une fois pour toutes ; demander\n\
    l'autre mode que celui de B est refusé.\n\
    Codes de sortie : 0 pièce lue ou rapprochement sans anomalie, 1 commande, fichier, pièce ou base invalide,\n\
    2 pièce rejetée (motif dans le document), rapprochement avec anomalies ou base avec un défaut,\n\
    3 écriture concurrente, rien n'est écrit : relancer la même commande,\n\
    4 verrou refusé (mode de B différent, --acteur absent en production), rien n'est écrit,\n\
    5 rapprochement ou restitution arrêté au délai ou au plafond mémoire, aucun document n'est rendu : un\n\
    rapprochement rangé avant l'arrêt est rendu sans être rangé de nouveau quand la commande est relancée.";

/// Commande demandée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Commande {
    /// Lecture surveillée d'une pièce.
    Lire(DemandeDeLecture),
    /// Vérification de la chaîne du journal d'une base.
    VerifierJournal {
        /// Chemin de la base.
        base: PathBuf,
    },
    /// Tête du journal ajoutée à un fichier tenu hors de la base.
    NoterTete {
        /// Chemin de la base.
        base: PathBuf,
        /// Fichier des têtes notées.
        fichier: PathBuf,
    },
    /// Têtes notées comparées au journal de la base.
    ComparerTetes {
        /// Chemin de la base.
        base: PathBuf,
        /// Fichier des têtes notées.
        fichier: PathBuf,
    },
    /// Nombres et tailles d'une base.
    EtatBase {
        /// Chemin de la base.
        base: PathBuf,
    },
    /// Statistiques d'un mois ou d'une année.
    Statistiques {
        /// Chemin de la base.
        base: PathBuf,
        /// Période.
        periode: Periode,
    },
    /// Rapprochement d'un export lu avec les relevés lus, depuis la base, dans un sous-processus enfermé.
    Rapprocher(DemandeDeRapprochement, Bornes),
    /// Restitution d'un rapprochement rangé, dans un sous-processus enfermé.
    Rapport(DemandeDeRapport, Bornes),
    /// Import du fichier d'un référentiel SVT dans la base.
    ImporterReferentiel {
        /// Chemin de la base.
        base: PathBuf,
        /// Fichier CSV du référentiel.
        fichier: PathBuf,
    },
    /// Lecture dans le processus courant : rôle du sous-processus, non destiné à l'utilisateur.
    Ouvrier {
        /// Format de la pièce.
        format: Format,
        /// Chemin de la pièce.
        fichier: PathBuf,
        /// Profil d'institution appliqué aux attendus.
        profil: Option<PathBuf>,
    },
    /// Rapprochement ou restitution dans le processus courant, déjà enfermé : rôle du sous-processus, non destiné
    /// à l'utilisateur.
    Enclos(Box<Commande>),
}

/// Nombre entier de 1 à `maximum` écrit en chiffres seuls.
fn entier_lu(nom: &str, texte: &str, maximum: u64) -> Result<u64, String> {
    match texte.parse::<u64>() {
        Ok(valeur @ 1..) if valeur <= maximum && texte.bytes().all(|octet| octet.is_ascii_digit()) => Ok(valeur),
        _ => Err(format!("{nom} invalide « {texte} » : nombre entier de 1 à {maximum} attendu")),
    }
}

/// Délai et plafond mémoire demandés, en millisecondes et en Mio, ou leurs valeurs par défaut.
fn bornes_de(delai_ms: Option<u64>, memoire_mio: Option<u64>) -> Bornes {
    Bornes {
        delai: Duration::from_millis(delai_ms.unwrap_or(DELAI_DEFAUT_MS)),
        memoire_max: memoire_mio.unwrap_or(MEMOIRE_DEFAUT_MIO).saturating_mul(MIO),
    }
}

/// Options d'une lecture : chacune au plus une fois, dans n'importe quel ordre, toujours suivie de sa valeur.
fn lecture_demandee(format: Option<Format>, fichier: &str, options: &[&str]) -> Result<Commande, String> {
    let (mut delai, mut memoire, mut base, mut profil) = (None, None, None, None);
    for paire in options.chunks(2) {
        let deja_donnee = match *paire {
            ["--profil", chemin] if !chemin.is_empty() => profil.replace(PathBuf::from(chemin)).is_some(),
            ["--delai-ms", texte] => delai.replace(entier_lu("délai", texte, DELAI_MAX_MS)?).is_some(),
            ["--memoire-mio", texte] => {
                memoire.replace(entier_lu("plafond mémoire", texte, MEMOIRE_MAX_MIO)?).is_some()
            }
            ["--base", chemin] if !chemin.is_empty() => base.replace(PathBuf::from(chemin)).is_some(),
            [option @ ("--delai-ms" | "--memoire-mio" | "--base" | "--profil")] => {
                return Err(format!("valeur absente après {option}"));
            }
            _ => return Err(format!("option non reconnue : {}", paire.join(" "))),
        };
        if deja_donnee {
            return Err(format!("option donnée deux fois : {}", paire.join(" ")));
        }
    }
    Ok(Commande::Lire(DemandeDeLecture {
        format,
        fichier: PathBuf::from(fichier),
        delai: Duration::from_millis(delai.unwrap_or(DELAI_DEFAUT_MS)),
        memoire_max: memoire.unwrap_or(MEMOIRE_DEFAUT_MIO).saturating_mul(MIO),
        sortie_max: LECTURE_SORTIE_MAX,
        base,
        profil,
    }))
}

/// Empreinte SHA-256 en hexadécimal minuscule, telle que les commandes de lecture la rendent.
fn empreinte_lue(texte: &str) -> Result<String, String> {
    if texte.len() == 64 && texte.bytes().all(|octet| matches!(octet, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(texte.to_owned())
    } else {
        Err(format!("empreinte invalide « {texte} » : SHA-256 en 64 chiffres hexadécimaux minuscules attendu"))
    }
}

/// Date `JJ/MM/AAAA` écrite en entier, qui existe au calendrier.
fn date_lue(texte: &str) -> Result<String, String> {
    if texte.len() == 10 && rc_core::date::Date::depuis_jj_mm_aaaa(texte).is_some() {
        Ok(texte.to_owned())
    } else {
        Err(format!("date invalide « {texte} » : JJ/MM/AAAA attendu"))
    }
}

/// Options d'un rapprochement : `--releve` autant de fois qu'il y a de relevés, les autres au plus une fois.
fn rapprochement_demande(options: &[&str]) -> Result<Commande, String> {
    let (mut base, mut export, mut au, mut releves, mut regles) = (None, None, None, Vec::new(), None);
    let (mut delai, mut memoire) = (None, None);
    for paire in options.chunks(2) {
        let deja_donnee = match *paire {
            ["--base", chemin] if !chemin.is_empty() => base.replace(PathBuf::from(chemin)).is_some(),
            ["--export", empreinte] => export.replace(empreinte_lue(empreinte)?).is_some(),
            ["--delai-ms", texte] => delai.replace(entier_lu("délai", texte, DELAI_MAX_MS)?).is_some(),
            ["--memoire-mio", texte] => {
                memoire.replace(entier_lu("plafond mémoire", texte, MEMOIRE_MAX_MIO)?).is_some()
            }
            ["--releve", empreinte] => {
                let empreinte = empreinte_lue(empreinte)?;
                let deja_donnee = releves.contains(&empreinte);
                releves.push(empreinte);
                deja_donnee
            }
            ["--au", date] => au.replace(date_lue(date)?).is_some(),
            ["--regles", chemin] if !chemin.is_empty() => regles.replace(PathBuf::from(chemin)).is_some(),
            [option @ ("--base" | "--export" | "--releve" | "--au" | "--regles" | "--delai-ms" | "--memoire-mio")] => {
                return Err(format!("valeur absente après {option}"));
            }
            _ => return Err(format!("option non reconnue : {}", paire.join(" "))),
        };
        if deja_donnee {
            return Err(format!("option donnée deux fois : {}", paire.join(" ")));
        }
    }
    match (base, export) {
        (Some(base), Some(export)) => Ok(Commande::Rapprocher(
            DemandeDeRapprochement { base, export, releves, au, regles },
            bornes_de(delai, memoire),
        )),
        _ => Err("rapprocher : --base et --export sont obligatoires".to_owned()),
    }
}

/// Plus grand numéro de rapprochement accepté (celui d'un entier SQLite).
const RAPPROCHEMENT_MAX: u64 = i64::MAX as u64;

/// Options d'une restitution : chacune au plus une fois, dans n'importe quel ordre.
fn rapport_demande(options: &[&str]) -> Result<Commande, String> {
    let (mut base, mut rapprochement, mut vers) = (None, None, None);
    let (mut delai, mut memoire) = (None, None);
    for paire in options.chunks(2) {
        let deja_donnee = match *paire {
            ["--delai-ms", texte] => delai.replace(entier_lu("délai", texte, DELAI_MAX_MS)?).is_some(),
            ["--memoire-mio", texte] => {
                memoire.replace(entier_lu("plafond mémoire", texte, MEMOIRE_MAX_MIO)?).is_some()
            }
            ["--base", chemin] if !chemin.is_empty() => base.replace(PathBuf::from(chemin)).is_some(),
            ["--rapprochement", numero] => {
                rapprochement.replace(entier_lu("numéro de rapprochement", numero, RAPPROCHEMENT_MAX)?).is_some()
            }
            ["--vers", chemin] if !chemin.is_empty() => vers.replace(PathBuf::from(chemin)).is_some(),
            [option @ ("--base" | "--rapprochement" | "--vers" | "--delai-ms" | "--memoire-mio")] => {
                return Err(format!("valeur absente après {option}"));
            }
            _ => return Err(format!("option non reconnue : {}", paire.join(" "))),
        };
        if deja_donnee {
            return Err(format!("option donnée deux fois : {}", paire.join(" ")));
        }
    }
    match (base, rapprochement.map(i64::try_from)) {
        (Some(base), Some(Ok(rapprochement_id))) => {
            Ok(Commande::Rapport(DemandeDeRapport { base, rapprochement_id, vers }, bornes_de(delai, memoire)))
        }
        _ => Err("rapport : --base et --rapprochement sont obligatoires".to_owned()),
    }
}

/// `recon stats --base B --periode AAAA-MM|AAAA`, options dans n'importe quel ordre, chacune une fois.
fn statistiques_demandees(options: &[&str]) -> Result<Commande, String> {
    let (mut base, mut periode) = (None, None);
    for paire in options.chunks(2) {
        let deja_donnee = match *paire {
            ["--base", chemin] if !chemin.is_empty() => base.replace(PathBuf::from(chemin)).is_some(),
            ["--periode", texte] => periode.replace(Periode::analyser(texte)?).is_some(),
            [option @ ("--base" | "--periode")] => return Err(format!("valeur absente après {option}")),
            _ => return Err(format!("option non reconnue : {}", paire.join(" "))),
        };
        if deja_donnee {
            return Err(format!("option donnée deux fois : {}", paire.join(" ")));
        }
    }
    match (base, periode) {
        (Some(base), Some(periode)) => Ok(Commande::Statistiques { base, periode }),
        _ => Err("stats : --base et --periode sont obligatoires".to_owned()),
    }
}

/// Commande décrite par les arguments, sans le nom du programme.
pub fn analyser(arguments: &[String]) -> Result<Commande, String> {
    let mots: Vec<&str> = arguments.iter().map(String::as_str).collect();
    analyser_mots(&mots)
}

/// Rôle du sous-processus enfermé : un rapprochement ou une restitution, jamais une autre commande.
fn enclos_demande(mots: &[&str]) -> Result<Commande, String> {
    match analyser_mots(mots)? {
        commande @ (Commande::Rapprocher(..) | Commande::Rapport(..)) => Ok(Commande::Enclos(Box::new(commande))),
        _ => Err(format!("{ARGUMENT_ENCLOS} : réservé au rapprochement et à la restitution")),
    }
}

/// Commande décrite par les mots des arguments.
fn analyser_mots(mots: &[&str]) -> Result<Commande, String> {
    match mots {
        ["lire", fichier, options @ ..] => lecture_demandee(None, fichier, options),
        ["lire-pdf", fichier, options @ ..] => lecture_demandee(Some(Format::Pdf), fichier, options),
        ["lire-sygma", fichier, options @ ..] => lecture_demandee(Some(Format::Sygma), fichier, options),
        ["ouvrier-pdf", fichier] => {
            Ok(Commande::Ouvrier { format: Format::Pdf, fichier: PathBuf::from(fichier), profil: None })
        }
        ["ouvrier-sygma", fichier] => {
            Ok(Commande::Ouvrier { format: Format::Sygma, fichier: PathBuf::from(fichier), profil: None })
        }
        ["ouvrier-attendus", fichier] => {
            Ok(Commande::Ouvrier { format: Format::Attendus, fichier: PathBuf::from(fichier), profil: None })
        }
        ["ouvrier-attendus", fichier, "--profil", profil] if !profil.is_empty() => Ok(Commande::Ouvrier {
            format: Format::Attendus,
            fichier: PathBuf::from(fichier),
            profil: Some(PathBuf::from(profil)),
        }),
        ["journal", "verifier", "--base", base] if !base.is_empty() => {
            Ok(Commande::VerifierJournal { base: PathBuf::from(base) })
        }
        ["journal", "tete", "--base", base, "--vers", fichier] if !base.is_empty() && !fichier.is_empty() => {
            Ok(Commande::NoterTete { base: PathBuf::from(base), fichier: PathBuf::from(fichier) })
        }
        ["journal", "comparer", "--base", base, "--avec", fichier] if !base.is_empty() && !fichier.is_empty() => {
            Ok(Commande::ComparerTetes { base: PathBuf::from(base), fichier: PathBuf::from(fichier) })
        }
        ["base", "etat", "--base", base] if !base.is_empty() => Ok(Commande::EtatBase { base: PathBuf::from(base) }),
        ["rapprocher", options @ ..] => rapprochement_demande(options),
        ["rapport", options @ ..] => rapport_demande(options),
        ["stats", options @ ..] => statistiques_demandees(options),
        [ARGUMENT_ENCLOS, mots @ ..] => enclos_demande(mots),
        ["svt", "importer", fichier, "--base", base] if !base.is_empty() && !fichier.is_empty() => {
            Ok(Commande::ImporterReferentiel { base: PathBuf::from(base), fichier: PathBuf::from(fichier) })
        }
        [] => Err("aucune commande".to_owned()),
        _ => Err(format!("commande non reconnue : {}", mots.join(" "))),
    }
}

/// Vrai si `document` a la forme d'une lecture du `format` : « lu » avec les listes de ce format, ou « rejete »
/// avec son motif et son message.
fn forme_attendue(format: Format, document: &Value) -> bool {
    let listes: &[&str] = match format {
        Format::Pdf => &["transactions"],
        Format::Sygma | Format::Attendus => &["lignes", "anomalies"],
    };
    match document["etat"].as_str() {
        Some("lu") => listes.iter().all(|liste| document[*liste].is_array()),
        Some("rejete") => document["motif"].is_string() && document["message"].is_string(),
        _ => false,
    }
}

/// Document rendu par un sous-processus sorti avec le code 0 : un document JSON dont l'état est « lu » ou
/// « rejete », qui porte l'empreinte des octets lus (champ `sha256_lu`, retiré du document rendu).
fn document_controle(format: Format, sortie: &[u8], sha256: &str) -> Result<Value, (&'static str, &'static str)> {
    let mut document = match serde_json::from_slice::<Value>(sortie) {
        Ok(document) if forme_attendue(format, &document) => document,
        _ => return Err(("protocole", "le lecteur n'a pas rendu le résultat attendu")),
    };
    // Le lecteur relit le fichier : sa lecture ne vaut que pour les octets dont l'empreinte est rendue
    let lue = document.as_object_mut().and_then(|champs| champs.remove("sha256_lu"));
    if lue.as_ref().and_then(Value::as_str) == Some(sha256) {
        Ok(document)
    } else {
        Err(("piece", "le fichier a changé ou n'a pas pu être relu pendant la lecture"))
    }
}

/// Document de lecture tiré de l'issue du sous-processus. Sa sortie n'est jamais crue sur parole : voir
/// `document_controle`. Toute autre issue est un rejet nommé, sans aucune transaction.
pub fn lecture_de(format: Format, issue: Issue, fichier: &str, limites: &Limites, sha256: &str) -> Value {
    let (motif, cause) = match issue {
        Issue::Termine { code: Some(0), sortie } => match document_controle(format, &sortie, sha256) {
            Ok(document) => return document,
            Err((motif, cause)) => (motif, cause.to_owned()),
        },
        Issue::Termine { code, .. } => {
            let code = code.map_or_else(|| "inconnu".to_owned(), |c| c.to_string());
            ("arret", format!("le lecteur s'est arrêté avant la fin (code {code})"))
        }
        Issue::DelaiDepasse => {
            ("delai", format!("lecture arrêtée après {} ms sans résultat", limites.delai.as_millis()))
        }
        Issue::SortieTropLongue => ("sortie", format!("résultat de lecture de plus de {} octets", limites.sortie_max)),
        Issue::MemoireDepassee => {
            let plafond = limites.memoire_max.map_or_else(|| "inconnu".to_owned(), |octets| (octets / MIO).to_string());
            ("memoire", format!("le lecteur a demandé plus de mémoire que le plafond de {plafond} Mio"))
        }
    };
    rejet(motif, &format!("{} rejeté '{fichier}' : {cause} ; aucune ligne n'est retenue", format.libelle()))
}

/// Demande de lecture surveillée d'une pièce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandeDeLecture {
    /// Format de la pièce ; `None` : reconnu à ses premiers octets avant toute ouverture de la base
    /// ([`crate::ouvrier::format_reconnu`]), et nommé dans le document (`format`).
    pub format: Option<Format>,
    /// Chemin de la pièce.
    pub fichier: PathBuf,
    /// Délai de lecture.
    pub delai: Duration,
    /// Plafond de mémoire du lecteur, en octets.
    pub memoire_max: u64,
    /// Taille maximale du document rendu par le lecteur, en octets : [`LECTURE_SORTIE_MAX`], qu'aucune option ne
    /// change.
    pub sortie_max: usize,
    /// Base où ranger la pièce, la lecture, son anomalie et la ligne de journal ; `None` : rien n'est rangé.
    pub base: Option<PathBuf>,
    /// Profil d'institution (TOML) appliqué à des attendus CSV ; refusé pour un autre format.
    pub profil: Option<PathBuf>,
}

/// Empreinte et taille de la pièce. Ses octets ne sont gardés que pour être rangés en base, et jamais au-delà de
/// la taille que le lecteur accepte.
fn piece_lue(fichier: &Path, a_ranger: bool) -> Result<PieceLue, String> {
    let inaccessible = |erreur: std::io::Error| format!("pièce inaccessible '{}' : {erreur}", fichier.display());
    let nom = nom_du_fichier(fichier);
    exiger_fichier_ordinaire(fichier)?;
    // Lecture bornée : un fichier qui grossit pendant la lecture n'est jamais chargé au-delà de la limite
    let mut octets = Vec::new();
    let borne = PIECE_MAX.saturating_add(1);
    std::fs::File::open(fichier).map_err(inaccessible)?.take(borne).read_to_end(&mut octets).map_err(inaccessible)?;
    if u64::try_from(octets.len()).unwrap_or(u64::MAX) > PIECE_MAX {
        drop(octets);
        let (sha256, taille) = empreinte_en_flux(fichier).map_err(inaccessible)?;
        return Ok(PieceLue { nom, sha256, taille, contenu: None });
    }
    let sha256 = rc_rules::sha256_hex(&octets);
    let taille = u64::try_from(octets.len()).unwrap_or(u64::MAX);
    Ok(PieceLue { nom, sha256, taille, contenu: a_ranger.then_some(octets) })
}

/// Lance le sous-processus de lecture dans les limites ; rend la lecture et le bloc `supervision`.
fn lire_sous_surveillance(
    binaire: &Path,
    format: Format,
    fichier: &Path,
    profil: Option<&Path>,
    piece: &PieceLue,
    limites: &Limites,
) -> Result<(Value, Value), String> {
    let mut commande = Command::new(binaire);
    commande.arg(format.ouvrier()).arg(fichier);
    if let Some(profil) = profil {
        commande.arg("--profil").arg(profil);
    }
    let (issue, mesures) = executer_mesure(&mut commande, *limites).map_err(|erreur| {
        format!("sous-processus de lecture impossible à lancer, à plafonner ou à suivre : {erreur}")
    })?;
    let supervision = json!({
        "delai_ms": u64::try_from(limites.delai.as_millis()).unwrap_or(u64::MAX),
        "memoire_max_octets": limites.memoire_max,
        "duree_ms": u64::try_from(mesures.duree.as_millis()).unwrap_or(u64::MAX),
        "memoire_pic_octets": mesures.memoire_pic,
    });
    Ok((lecture_de(format, issue, &piece.nom, limites, &piece.sha256), supervision))
}

/// Lit une pièce dans un sous-processus surveillé lancé depuis `binaire`. Rend le document de sortie et le
/// code de sortie. L'erreur est celle d'une pièce inaccessible, d'une base inutilisable, d'un sous-processus
/// impossible à lancer, à plafonner ou à suivre, ou d'un enregistrement refusé : dans tous ces cas aucun document
/// n'est rendu. La base est ouverte avant la lecture : une base refusée n'entraîne aucune lecture.
pub fn lire_surveille(
    binaire: &Path,
    demande: &DemandeDeLecture,
    operateur: &Operateur,
) -> Result<(Value, u8), ErreurCommande> {
    controler_avant_ouverture(operateur)?;
    let format = match demande.format {
        Some(format) => format,
        None => format_reconnu(&demande.fichier)?,
    };
    if let Some(profil) = &demande.profil {
        if format != Format::Attendus {
            let message = format!("--profil s'applique aux attendus CSV, pas à un {}", format.libelle());
            return Err(message.into());
        }
        profil_applicable(profil)?;
    }
    let mut depot = demande.base.as_deref().map(ouvrir).transpose()?;
    let instance = depot.as_mut().map(|depot| verrouiller(depot, operateur)).transpose()?;
    let piece = piece_lue(&demande.fichier, depot.is_some())?;
    let limites =
        Limites { delai: demande.delai, sortie_max: demande.sortie_max, memoire_max: Some(demande.memoire_max) };
    let (lecture, supervision) = if piece.taille > PIECE_MAX {
        let cause = format!(
            "{} rejeté '{}' : fichier de {} octets, limite de lecture {PIECE_MAX}",
            format.libelle(),
            piece.nom,
            piece.taille
        );
        (rejet("illisible", &cause), None)
    } else {
        let (lecture, supervision) =
            lire_sous_surveillance(binaire, format, &demande.fichier, demande.profil.as_deref(), &piece, &limites)?;
        (lecture, Some(supervision))
    };
    let code = if lecture["etat"] == "lu" { CODE_LU } else { CODE_REJET };
    // La lecture est déplacée dans le document, jamais recopiée : voir `objet`
    let mut document = objet([
        ("fichier", json!(piece.nom)),
        ("sha256", json!(piece.sha256)),
        ("taille", json!(piece.taille)),
        ("lecture", lecture),
    ]);
    if let Some(supervision) = supervision {
        document["supervision"] = supervision;
    }
    if demande.format.is_none() {
        document["format"] = json!(format.code());
    }
    if let (Some(depot), Some(instance)) = (depot.as_mut(), instance) {
        instance.declarer(depot)?;
        let acteur = instance.acteur();
        document["enregistrement"] = enregistrer(depot, &acteur, format, &piece, &document["lecture"], &limites)?;
        document["instance"] = instance.bloc();
    }
    Ok((document, code))
}

/// Vrai si la commande écrit dans une base : seules celles-là acceptent les options de l'opérateur.
fn ecrit_en_base(commande: &Commande) -> bool {
    match commande {
        Commande::Lire(demande) => demande.base.is_some(),
        Commande::Rapprocher(..) | Commande::ImporterReferentiel { .. } => true,
        Commande::Enclos(commande) => ecrit_en_base(commande),
        Commande::VerifierJournal { .. }
        | Commande::NoterTete { .. }
        | Commande::ComparerTetes { .. }
        | Commande::EtatBase { .. }
        | Commande::Statistiques { .. }
        | Commande::Rapport(..)
        | Commande::Ouvrier { .. } => false,
    }
}

/// Commande et options de l'opérateur décrites par `arguments`. Les options de l'opérateur données à une commande
/// qui n'écrit dans aucune base sont refusées : elles y seraient sans effet.
fn commande_demandee(arguments: &[String]) -> Result<(Commande, Operateur), String> {
    let avec_usage = |cause: String| format!("{cause}\n{USAGE}");
    let (operateur, reste) = extraire_operateur(arguments).map_err(avec_usage)?;
    let commande = analyser(&reste).map_err(avec_usage)?;
    if !operateur.est_vide() && !ecrit_en_base(&commande) {
        return Err(avec_usage(
            "--acteur et --mode sont sans effet pour cette commande : elle n'écrit dans aucune base".to_owned(),
        ));
    }
    Ok((commande, operateur))
}

/// Exécute la commande décrite par `arguments` ; rend ce qu'elle écrit sur la sortie standard et le code de
/// sortie, ou l'erreur de la commande avec son code. Le rapprochement et la restitution sont relancés dans un
/// sous-processus enfermé, dont le document est recopié sans être relu ; les autres documents sont rendus tels
/// quels, pour être écrits au fil de l'eau.
pub fn executer_commande(binaire: &Path, arguments: &[String]) -> Result<(Sortie, u8), ErreurCommande> {
    let (commande, operateur) = commande_demandee(arguments)?;
    match commande {
        Commande::Rapprocher(_, bornes) => executer_dans_l_enclos(binaire, arguments, bornes, RAPPROCHEMENT),
        Commande::Rapport(_, bornes) => executer_dans_l_enclos(binaire, arguments, bornes, RESTITUTION),
        Commande::Enclos(commande) => Ok((enveloppe(executer_sur_place(binaire, *commande, &operateur)), CODE_LU)),
        commande => {
            let (document, code) = executer_sur_place(binaire, commande, &operateur)?;
            Ok((Sortie::Document(document), code))
        }
    }
}

/// Exécute la commande dans le processus courant ; rend son document et son code de sortie.
fn executer_sur_place(
    binaire: &Path,
    commande: Commande,
    operateur: &Operateur,
) -> Result<(Document, u8), ErreurCommande> {
    let (document, code) = match commande {
        Commande::Rapprocher(demande, _) => return rapprocher(&demande, operateur),
        Commande::Enclos(_) => {
            return Err(format!("{ARGUMENT_ENCLOS} : un sous-processus enfermé n'en relance pas d'autre").into());
        }
        Commande::Lire(demande) => lire_surveille(binaire, &demande, operateur)?,
        Commande::Ouvrier { format, fichier, profil } => (lire(format, &fichier, profil.as_deref()), CODE_LU),
        Commande::VerifierJournal { base } => {
            let (document, valide) = verifier_journal(&base)?;
            (document, if valide { CODE_LU } else { CODE_REJET })
        }
        Commande::NoterTete { base, fichier } => noter_la_tete(&base, &fichier)?,
        Commande::ComparerTetes { base, fichier } => comparer_les_tetes(&base, &fichier)?,
        Commande::EtatBase { base } => (etat_base(&base)?, CODE_LU),
        Commande::Statistiques { base, periode } => statistiques(&base, &periode)?,
        Commande::Rapport(demande, _) => restituer(&demande)?,
        Commande::ImporterReferentiel { base, fichier } => importer_referentiel(&base, &fichier, operateur)?,
    };
    Ok((Document::Valeur(document), code))
}
