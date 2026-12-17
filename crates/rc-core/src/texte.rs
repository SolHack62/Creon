//! Rendus textuels identiques à la référence Python, utilisés dans les diagnostics.

/// Rendu `repr()` Python d'une chaîne : guillemets simples, sauf si la chaîne contient une apostrophe et
/// aucun guillemet double ; barre oblique inverse, guillemet choisi et caractères non imprimables échappés.
pub fn repr_py(texte: &str) -> String {
    let guillemet = if texte.contains('\'') && !texte.contains('"') { '"' } else { '\'' };
    let mut sortie = String::with_capacity(texte.len() + 2);
    sortie.push(guillemet);
    for c in texte.chars() {
        match c {
            '\\' => sortie.push_str("\\\\"),
            '\n' => sortie.push_str("\\n"),
            '\r' => sortie.push_str("\\r"),
            '\t' => sortie.push_str("\\t"),
            c if c == guillemet => {
                sortie.push('\\');
                sortie.push(c);
            }
            c if !imprimable_py(c) => sortie.push_str(&echappement(c)),
            c => sortie.push(c),
        }
    }
    sortie.push(guillemet);
    sortie
}

/// Rendu Python d'une liste de chaînes : `['8208', '8300']`.
pub fn repr_liste_py(elements: &[String]) -> String {
    let rendus: Vec<String> = elements.iter().map(|e| repr_py(e)).collect();
    format!("[{}]", rendus.join(", "))
}

/// Approximation de `str.isprintable()` : contrôles, séparateurs autres que l'espace ASCII et caractères de
/// format courants ne sont pas imprimables.
fn imprimable_py(c: char) -> bool {
    let format = matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}');
    !(c.is_control() || (c.is_whitespace() && c != ' ') || format)
}

fn echappement(c: char) -> String {
    let code = u32::from(c);
    if code <= 0xff {
        format!("\\x{code:02x}")
    } else if code <= 0xffff {
        format!("\\u{code:04x}")
    } else {
        format!("\\U{code:08x}")
    }
}
