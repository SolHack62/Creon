//! Exécution surveillée d'un sous-processus : durée, sortie et mémoire bornées, arrêt forcé au dépassement.
//!
//! Le lecteur de relevés tourne dans un processus à part. Un fichier hostile ou simplement inattendu peut y
//! occuper la bibliothèque d'extraction sans fin, y déborder la pile ou y demander toute la mémoire du poste :
//! rien de cela ne se rattrape dans le processus. Ici, le processus appelant garde la main : passé le délai, le
//! sous-processus est arrêté ; au-delà du plafond, le système lui refuse la mémoire et le dépassement est constaté.
//!
//! Le plafond mémoire vient de `rc-enclos` (objet de travail Windows). Deux limites connues : il s'applique dès
//! que le sous-processus est enfermé, juste après son lancement et non avant ; hors de Windows il n'existe pas, et
//! une exécution qui le demande rend une erreur plutôt que de tourner sans borne.

use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use rc_enclos::Plafond;

/// Pas de la surveillance : intervalle entre deux contrôles de l'état du sous-processus.
const PAS: Duration = Duration::from_millis(20);

/// Limites d'une exécution surveillée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limites {
    /// Durée maximale, du lancement à la fin du sous-processus.
    pub delai: Duration,
    /// Taille maximale de la sortie standard, en octets.
    pub sortie_max: usize,
    /// Mémoire engagée maximale du sous-processus et de ses propres sous-processus, en octets ; `None` : sans
    /// plafond.
    pub memoire_max: Option<u64>,
}

/// Issue d'une exécution surveillée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Le sous-processus s'est terminé de lui-même dans les limites.
    Termine {
        /// Code de sortie ; `None` s'il a été arrêté par un signal.
        code: Option<i32>,
        /// Sortie standard entière.
        sortie: Vec<u8>,
    },
    /// Le délai est passé : le sous-processus a été arrêté, sa sortie est abandonnée.
    DelaiDepasse,
    /// La sortie dépasse la limite : le sous-processus a été arrêté, sa sortie est abandonnée.
    SortieTropLongue,
    /// Le sous-processus a demandé plus de mémoire que le plafond : quoi qu'il ait fait ensuite (arrêt, sortie,
    /// attente), sa sortie est abandonnée.
    MemoireDepassee,
}

/// Mesures d'une exécution surveillée, pour régler les limites sur des pièces réelles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mesures {
    /// Durée du lancement à la fin du sous-processus, arrêt forcé compris.
    pub duree: Duration,
    /// Plus grande quantité de mémoire engagée par le sous-processus, en octets ; `None` sans plafond mémoire :
    /// rien ne la mesure alors.
    pub memoire_pic: Option<u64>,
}

/// Arrête le sous-processus et attend sa fin, pour ne laisser ni processus ni descripteur derrière soi.
fn arreter(enfant: &mut Child) -> io::Result<()> {
    // Déjà terminé : `kill` rend alors une erreur sans conséquence
    let _deja_fini = enfant.kill();
    enfant.wait().map(|_| ())
}

/// Lit la sortie du sous-processus et attend sa fin jusqu'à l'échéance. N'arrête rien : l'appelant s'en charge.
fn suivre(enfant: &mut Child, limites: Limites, echeance: Instant) -> io::Result<Issue> {
    let tuyau = enfant.stdout.take().ok_or_else(|| io::Error::other("sortie standard du sous-processus non reliée"))?;
    // Un octet de plus que la limite suffit à savoir qu'elle est dépassée ; le fil s'arrête à la fin du tuyau
    let plafond_de_sortie = u64::try_from(limites.sortie_max).unwrap_or(u64::MAX).saturating_add(1);
    let (envoi, reception) = mpsc::channel();
    thread::Builder::new().name("recon-sortie".to_owned()).spawn(move || {
        let mut sortie = Vec::new();
        let lue = tuyau.take(plafond_de_sortie).read_to_end(&mut sortie).map(|_| sortie);
        // Le receveur a pu renoncer (délai passé) : rien à faire de plus
        let _sans_receveur = envoi.send(lue);
    })?;
    let mut sortie: Option<Vec<u8>> = None;
    loop {
        let attente = echeance.saturating_duration_since(Instant::now()).min(PAS);
        if sortie.is_none() {
            match reception.recv_timeout(attente) {
                Ok(Ok(lue)) if lue.len() > limites.sortie_max => return Ok(Issue::SortieTropLongue),
                Ok(Ok(lue)) => sortie = Some(lue),
                Ok(Err(erreur)) => return Err(erreur),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("lecture de la sortie du sous-processus interrompue"));
                }
            }
        } else {
            thread::sleep(attente);
        }
        if let Some(lue) = sortie.take() {
            match enfant.try_wait()? {
                Some(etat) => return Ok(Issue::Termine { code: etat.code(), sortie: lue }),
                None => sortie = Some(lue),
            }
        }
        if Instant::now() >= echeance {
            return Ok(Issue::DelaiDepasse);
        }
    }
}

/// Lance `commande` sans entrée standard, lit sa sortie standard et attend sa fin dans les `limites`. La sortie
/// d'erreur du sous-processus est abandonnée. Une erreur vient du lancement ou du système, jamais du
/// sous-processus lui-même. Au retour, le sous-processus est terminé et le plafond mémoire est fermé : avec un
/// plafond, ses descendants sont arrêtés avec lui ; sans plafond (`memoire_max` absent), seul le sous-processus
/// direct l'est, un descendant peut lui survivre.
pub fn executer(commande: &mut Command, limites: Limites) -> io::Result<Issue> {
    executer_mesure(commande, limites).map(|(issue, _)| issue)
}

/// Comme [`executer`], avec la durée et le pic de mémoire de l'exécution.
pub fn executer_mesure(commande: &mut Command, limites: Limites) -> io::Result<(Issue, Mesures)> {
    let mut plafond = limites.memoire_max.map(Plafond::nouveau).transpose()?;
    let mut enfant = commande.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let debut = Instant::now();
    let echeance = debut + limites.delai;
    let enferme = plafond.as_ref().map_or(Ok(()), |plafond| plafond.enfermer(&enfant));
    let issue = match enferme.and_then(|()| suivre(&mut enfant, limites, echeance)) {
        Ok(issue) => issue,
        Err(erreur) => {
            arreter(&mut enfant)?;
            return Err(erreur);
        }
    };
    if !matches!(issue, Issue::Termine { .. }) {
        arreter(&mut enfant)?;
    }
    // Le dépassement de mémoire prime : c'est lui qui explique un arrêt, une sortie tronquée ou une attente
    let mesures =
        Mesures { duree: debut.elapsed(), memoire_pic: plafond.as_ref().map(Plafond::memoire_pic).transpose()? };
    match plafond.as_mut().map(Plafond::memoire_depassee).transpose()? {
        Some(true) => Ok((Issue::MemoireDepassee, mesures)),
        _ => Ok((issue, mesures)),
    }
}
