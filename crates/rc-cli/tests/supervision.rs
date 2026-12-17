//! Surveillance d'un sous-processus : délai, sortie bornée, code de sortie. Les commandes lancées sont des
//! commandes du système, sans rapport avec le lecteur.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;
use std::time::{Duration, Instant};

use rc_cli::supervision::{executer, Issue, Limites};

/// Commande qui attend environ `secondes` sans rien écrire d'utile.
fn attente(secondes: u32) -> Command {
    if cfg!(windows) {
        let mut commande = Command::new("ping");
        commande.args(["-n", &(secondes + 1).to_string(), "127.0.0.1"]);
        commande
    } else {
        let mut commande = Command::new("sleep");
        commande.arg(secondes.to_string());
        commande
    }
}

/// Commande de l'interpréteur du système.
fn interpreteur(ligne: &str) -> Command {
    if cfg!(windows) {
        let mut commande = Command::new("cmd");
        commande.args(["/C", ligne]);
        commande
    } else {
        let mut commande = Command::new("sh");
        commande.args(["-c", ligne]);
        commande
    }
}

fn limites(delai_ms: u64, sortie_max: usize) -> Limites {
    Limites { delai: Duration::from_millis(delai_ms), sortie_max, memoire_max: None }
}

#[test]
fn sortie_et_code_d_une_commande_qui_se_termine() {
    let issue = executer(&mut interpreteur("echo bonjour"), limites(20_000, 1024)).unwrap();
    let Issue::Termine { code, sortie } = issue else { panic!("fin normale attendue : {issue:?}") };
    assert_eq!(code, Some(0));
    assert_eq!(String::from_utf8_lossy(&sortie).trim(), "bonjour");
}

#[test]
fn code_de_sortie_non_nul_rendu_tel_quel() {
    let issue = executer(&mut interpreteur("exit 7"), limites(20_000, 1024)).unwrap();
    assert_eq!(issue, Issue::Termine { code: Some(7), sortie: Vec::new() });
}

#[test]
fn delai_depasse_le_processus_est_arrete() {
    let debut = Instant::now();
    let issue = executer(&mut attente(30), limites(700, 1 << 20)).unwrap();
    assert_eq!(issue, Issue::DelaiDepasse);
    assert!(debut.elapsed() < Duration::from_secs(10), "arrêt en {:?}", debut.elapsed());
}

#[test]
fn sortie_plus_longue_que_la_limite_refusee() {
    let issue = executer(&mut interpreteur("echo 0123456789abcdef"), limites(20_000, 8)).unwrap();
    assert_eq!(issue, Issue::SortieTropLongue);
    // À la limite exacte, la sortie est rendue
    let issue = executer(&mut interpreteur("echo abc"), limites(20_000, 5)).unwrap();
    assert!(matches!(issue, Issue::Termine { code: Some(0), .. }), "{issue:?}");
}

#[test]
fn commande_introuvable_rendue_comme_une_erreur() {
    let erreur = executer(&mut Command::new("recon-commande-qui-n-existe-pas"), limites(1_000, 16));
    assert!(erreur.is_err());
}

#[cfg(windows)]
const MIO: u64 = 1024 * 1024;

#[cfg(windows)]
#[test]
fn sous_le_plafond_memoire_la_commande_se_termine() {
    let limites = Limites { memoire_max: Some(512 * MIO), ..limites(20_000, 1024) };
    let issue = executer(&mut interpreteur("echo bonjour"), limites).unwrap();
    let Issue::Termine { code, sortie } = issue else { panic!("fin normale attendue : {issue:?}") };
    assert_eq!(code, Some(0));
    assert_eq!(String::from_utf8_lossy(&sortie).trim(), "bonjour");
}

#[cfg(windows)]
#[test]
fn plafond_memoire_atteint_constate_meme_si_la_commande_sort_avec_zero() {
    // PowerShell demande 400 Mio sous un plafond de 64 Mio, écrit quand même une sortie et sort avec 0 :
    // ni la sortie ni le code ne sont retenus
    let mut commande = Command::new("powershell");
    commande.args(["-NoProfile", "-NonInteractive", "-Command", "$bloc = New-Object byte[] 419430400; 'fini'; exit 0"]);
    let limites = Limites { memoire_max: Some(64 * MIO), ..limites(60_000, 1 << 20) };
    assert_eq!(executer(&mut commande, limites).unwrap(), Issue::MemoireDepassee);
}

#[test]
fn plafond_memoire_nul_refuse_avant_tout_lancement() {
    let limites = Limites { memoire_max: Some(0), ..limites(20_000, 1024) };
    assert!(executer(&mut interpreteur("echo bonjour"), limites).is_err());
}

#[cfg(windows)]
#[test]
fn duree_et_pic_de_memoire_mesures() {
    use rc_cli::supervision::executer_mesure;
    let limites = Limites { memoire_max: Some(512 * MIO), ..limites(20_000, 1024) };
    let (issue, mesures) = executer_mesure(&mut interpreteur("echo bonjour"), limites).unwrap();
    assert!(matches!(issue, Issue::Termine { code: Some(0), .. }), "{issue:?}");
    assert!(mesures.duree < Duration::from_secs(20));
    let pic = mesures.memoire_pic.unwrap();
    assert!(pic > 0 && pic < 512 * MIO, "pic de {pic} octets");
    // Sans plafond, pas de mesure de mémoire : absente, jamais inventée
    let (_, mesures) = executer_mesure(&mut interpreteur("echo bonjour"), self::limites(20_000, 1024)).unwrap();
    assert_eq!(mesures.memoire_pic, None);
}
