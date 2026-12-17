//! Binaire `recon`. Toute la logique est dans la bibliothèque `rc_cli`.

use std::io::Write;
use std::process::ExitCode;

use rc_cli::commande::{executer_commande, CODE_USAGE};
use rc_cli::operateur::ErreurCommande;

/// Taille des blocs écrits sur la sortie standard, en octets.
const TAMPON_DE_SORTIE: usize = 1 << 16;

fn main() -> ExitCode {
    let resultat = arguments().map_err(ErreurCommande::from).and_then(|arguments| {
        let binaire = std::env::current_exe().map_err(|erreur| format!("chemin du binaire inconnu : {erreur}"))?;
        executer_commande(&binaire, &arguments)
    });
    match resultat {
        Ok((sortie, code)) => {
            // Écrit au fil de l'eau, par blocs : le document n'est jamais recopié en entier en texte
            let mut flux = std::io::BufWriter::with_capacity(TAMPON_DE_SORTIE, std::io::stdout().lock());
            match sortie.ecrire(&mut flux).and_then(|()| flux.flush()) {
                Ok(()) => ExitCode::from(code),
                Err(_) => ExitCode::from(CODE_USAGE),
            }
        }
        Err(erreur) => {
            // La sortie d'erreur fermée ne change rien au code de sortie
            let _sans_lecteur = writeln!(std::io::stderr(), "recon : {erreur}");
            ExitCode::from(erreur.code)
        }
    }
}

/// Arguments de la commande. Un argument qui n'est pas de l'Unicode valide est refusé avec son rang : la commande
/// rend le code 1, comme pour toute commande invalide.
fn arguments() -> Result<Vec<String>, String> {
    std::env::args_os()
        .enumerate()
        .skip(1)
        .map(|(rang, argument)| {
            argument.into_string().map_err(|_| format!("argument {rang} illisible : ce n'est pas de l'Unicode valide"))
        })
        .collect()
}
