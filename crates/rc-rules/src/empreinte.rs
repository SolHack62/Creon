//! Empreinte déterministe d'un jeu de règles.

use sha2::{Digest, Sha256};

/// Remplace chaque CRLF par LF ; les autres octets sont inchangés (comme la référence).
pub fn normaliser_fins_de_ligne(contenu: &[u8]) -> Vec<u8> {
    let mut sortie = Vec::with_capacity(contenu.len());
    let mut i = 0;
    while i < contenu.len() {
        if contenu[i] == b'\r' && contenu.get(i + 1) == Some(&b'\n') {
            i += 1; // le LF suivant est recopié au tour d'après
            continue;
        }
        sortie.push(contenu[i]);
        i += 1;
    }
    sortie
}

/// SHA-256 en hexadécimal minuscule (64 caractères) des octets donnés, sans normalisation.
pub fn sha256_hex(octets: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    Sha256::digest(octets)
        .iter()
        .flat_map(|o| [HEX[usize::from(o >> 4)], HEX[usize::from(o & 0x0f)]])
        .map(char::from)
        .collect()
}
