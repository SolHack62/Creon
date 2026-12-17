//! Règle de version des jeux enregistrés : une version déjà enregistrée avec un autre contenu est refusée.
//!
//! Le stockage (table des jeux, ligne de journal) relève de `rc-store` ; cette fonction décide seulement.

use rc_core::severite::{JeuRegles, JeuReglesInvalide};

/// Décision pour un jeu au regard des jeux déjà enregistrés.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enregistrement {
    /// Même empreinte déjà enregistrée : rien à écrire.
    DejaEnregistre,
    /// Jeu nouveau : à enregistrer, avec une ligne de journal.
    Nouveau,
}

/// `existants` : couples (version, empreinte SHA-256) déjà enregistrés.
pub fn controler_version<'a, I>(existants: I, jeu: &JeuRegles) -> Result<Enregistrement, JeuReglesInvalide>
where
    I: IntoIterator<Item = (i64, &'a str)>,
{
    let mut meme_version = false;
    for (version, sha256) in existants {
        if sha256 == jeu.sha256() {
            return Ok(Enregistrement::DejaEnregistre);
        }
        meme_version |= version == jeu.version();
    }
    if meme_version {
        return Err(JeuReglesInvalide(format!(
            "la version {} est déjà enregistrée avec un autre contenu ; incrémenter la version",
            jeu.version()
        )));
    }
    Ok(Enregistrement::Nouveau)
}
