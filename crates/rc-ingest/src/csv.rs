//! Texte délimité commun aux fichiers CSV lus (référentiel SVT, attendus) : codage, séparateur, enregistrements
//! avec guillemets à la manière d'Excel, en-têtes normalisés comme la référence.

/// Défaut de syntaxe : le fichier est rejeté en entier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErreurCsv {
    /// Guillemet ouvert et jamais fermé, à la ligne où le champ commence.
    GuillemetNonFerme { ligne: usize },
    /// Texte entre le guillemet fermant d'un champ et le séparateur suivant.
    TexteApresGuillemet { ligne: usize },
}

/// Texte du fichier : UTF-8 sans sa marque d'ordre, sinon Latin-1.
pub(crate) fn texte_de(octets: &[u8]) -> String {
    match std::str::from_utf8(octets) {
        Ok(texte) => texte.strip_prefix('\u{feff}').unwrap_or(texte).to_owned(),
        Err(_) => octets.iter().map(|octet| char::from(*octet)).collect(),
    }
}

/// Séparateur du fichier, d'après sa première ligne.
pub(crate) fn separateur_de(texte: &str) -> char {
    let premiere = texte.split('\n').next().unwrap_or_default();
    if premiere.matches(';').count() >= premiere.matches(',').count() {
        ';'
    } else {
        ','
    }
}

/// Enregistrements du texte, chacun avec la ligne où il commence. Une ligne sans aucun caractère est sautée.
pub(crate) fn enregistrements(texte: &str, separateur: char) -> Result<Vec<(usize, Vec<String>)>, ErreurCsv> {
    let mut sortie = Vec::new();
    let mut caracteres = texte.chars().peekable();
    let (mut ligne, mut debut) = (1_usize, 1_usize);
    let mut champs: Vec<String> = Vec::new();
    let mut champ = String::new();
    let mut entre_guillemets = false;
    loop {
        let caractere = caracteres.next();
        if champ.is_empty() && !entre_guillemets && caractere == Some('"') {
            // Champ entre guillemets : lu jusqu'au guillemet fermant, `""` valant un guillemet
            let ouverture = ligne;
            loop {
                match caracteres.next() {
                    None => return Err(ErreurCsv::GuillemetNonFerme { ligne: ouverture }),
                    Some('"') if caracteres.peek() == Some(&'"') => {
                        caracteres.next();
                        champ.push('"');
                    }
                    Some('"') => break,
                    Some(autre) => {
                        if autre == '\n' {
                            ligne = ligne.saturating_add(1);
                        }
                        champ.push(autre);
                    }
                }
            }
            entre_guillemets = true;
            continue;
        }
        match caractere {
            Some(c) if c == separateur => {
                champs.push(std::mem::take(&mut champ));
                entre_guillemets = false;
            }
            Some('\r') if caracteres.peek() == Some(&'\n') => {}
            Some('\n' | '\r') | None => {
                let vide = champs.is_empty() && champ.is_empty() && !entre_guillemets;
                champs.push(std::mem::take(&mut champ));
                entre_guillemets = false;
                let lus = std::mem::take(&mut champs);
                if !vide {
                    sortie.push((debut, lus));
                }
                if caractere.is_none() {
                    return Ok(sortie);
                }
                ligne = ligne.saturating_add(1);
                debut = ligne;
            }
            Some(_) if entre_guillemets => return Err(ErreurCsv::TexteApresGuillemet { ligne }),
            Some(c) => champ.push(c),
        }
    }
}

/// Nom normalisé d'un en-tête, comme la référence.
pub(crate) fn en_tete(brut: &str) -> String {
    brut.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'é' | 'è' | 'ê' => 'e',
            'à' | 'â' => 'a',
            ' ' | '-' => '_',
            autre => autre,
        })
        .collect()
}

/// Premier en-tête non vide présent deux fois.
pub(crate) fn colonne_en_double(colonnes: &[String]) -> Option<&String> {
    colonnes
        .iter()
        .enumerate()
        .find(|(rang, colonne)| !colonne.is_empty() && colonnes.iter().take(*rang).any(|autre| autre == *colonne))
        .map(|(_, colonne)| colonne)
}
