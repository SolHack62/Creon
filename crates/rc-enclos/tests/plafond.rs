//! Plafond mémoire sur de vrais sous-processus du système : sous le plafond, au-delà, et fermeture.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rc_enclos::Plafond;

const MIO: u64 = 1024 * 1024;

fn muette(commande: &mut Command) -> &mut Command {
    commande.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

#[test]
fn processus_sous_le_plafond_non_gene() {
    let mut plafond = Plafond::nouveau(512 * MIO).unwrap();
    let mut enfant = muette(Command::new("cmd").args(["/C", "echo ok"])).spawn().unwrap();
    plafond.enfermer(&enfant).unwrap();
    assert!(enfant.wait().unwrap().success());
    assert!(!plafond.memoire_depassee().unwrap());
}

#[test]
fn depassement_refuse_par_le_systeme_et_signale() {
    // PowerShell demande 400 Mio d'un bloc sous un plafond de 64 Mio : le système refuse, le processus échoue
    let mut plafond = Plafond::nouveau(64 * MIO).unwrap();
    // Le script sort avec 0 seulement si le bloc a été obtenu
    let script = "$bloc = New-Object byte[] 419430400; if ($bloc.Length -eq 419430400) { exit 0 } else { exit 3 }";
    let mut enfant =
        muette(Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script])).spawn().unwrap();
    plafond.enfermer(&enfant).unwrap();
    let etat = enfant.wait().unwrap();
    assert!(!etat.success(), "le bloc ne peut pas être obtenu sous ce plafond : {etat:?}");
    assert!(plafond.memoire_depassee().unwrap());
    // Le constat reste vrai aux lectures suivantes
    assert!(plafond.memoire_depassee().unwrap());
}

#[test]
fn fermeture_du_plafond_arrete_le_processus_enferme() {
    let plafond = Plafond::nouveau(512 * MIO).unwrap();
    let mut enfant = muette(Command::new("ping").args(["-n", "31", "127.0.0.1"])).spawn().unwrap();
    plafond.enfermer(&enfant).unwrap();
    let debut = Instant::now();
    drop(plafond);
    // Arrêté par le système, le processus rend le code 0 : seule la durée prouve l'arrêt
    enfant.wait().unwrap();
    assert!(debut.elapsed() < Duration::from_secs(10), "arrêt en {:?}", debut.elapsed());
}

#[test]
fn plafond_nul_refuse() {
    assert_eq!(Plafond::nouveau(0).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
fn processus_deja_termine_impossible_a_enfermer_sans_panique() {
    let plafond = Plafond::nouveau(512 * MIO).unwrap();
    let mut enfant = muette(Command::new("cmd").args(["/C", "exit 0"])).spawn().unwrap();
    enfant.wait().unwrap();
    // Le système refuse ou accepte selon les versions ; dans les deux cas l'appel rend la main proprement
    let _resultat = plafond.enfermer(&enfant);
}

#[test]
fn pic_de_memoire_mesure_apres_la_fin_du_processus() {
    let plafond = Plafond::nouveau(512 * MIO).unwrap();
    assert_eq!(plafond.memoire_pic().unwrap(), 0, "rien n'est encore enfermé");
    let mut enfant = muette(Command::new("cmd").args(["/C", "echo ok"])).spawn().unwrap();
    plafond.enfermer(&enfant).unwrap();
    enfant.wait().unwrap();
    let pic = plafond.memoire_pic().unwrap();
    assert!(pic > 0 && pic < 512 * MIO, "pic de {pic} octets");
}
