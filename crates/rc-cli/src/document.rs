//! Document JSON qu'une commande écrit sur la sortie standard : un arbre écrit au fil de l'eau, ou un objet déjà
//! écrit (rapprochement rendu dans sa forme rangée, document recopié depuis un sous-processus enfermé), recopié tel
//! quel sans être relu.

use std::io::{self, Write};

use serde_json::{Map, Value};

/// Document d'une commande.
#[derive(Debug, Clone, PartialEq)]
pub enum Document {
    /// Arbre JSON, écrit au fil de l'eau.
    Valeur(Value),
    /// Objet JSON déjà écrit, d'un trait, recopié tel quel.
    Ecrit(Vec<u8>),
}

impl Document {
    /// Écrit le document, sans saut de ligne.
    pub fn ecrire(&self, flux: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Valeur(valeur) => write!(flux, "{valeur}"),
            Self::Ecrit(octets) => flux.write_all(octets),
        }
    }
}

/// Objet JSON fait de `champs`, déplacés dedans. À préférer à `json!` dès qu'un champ porte un gros arbre : la
/// macro sérialise chaque expression qu'on lui donne (`to_value(&champ)`), donc recopie l'arbre entier, et
/// l'original reste tenu jusqu'à la fin de sa portée.
pub fn objet<const N: usize>(champs: [(&str, Value); N]) -> Value {
    Value::Object(champs.into_iter().map(|(nom, valeur)| (nom.to_owned(), valeur)).collect::<Map<_, _>>())
}

/// Ajoute à l'objet JSON écrit `objet` le champ `nom`, après les siens. L'objet doit être écrit d'un trait, sans
/// espace autour de ses accolades ; sinon il est laissé tel quel et l'ajout refusé. Le nom ne doit pas y être déjà :
/// rien ne le vérifie, c'est à l'appelant de le garantir.
pub fn ajouter_le_champ(objet: &mut Vec<u8>, nom: &str, valeur: &Value) -> Result<(), String> {
    if objet.len() < 2 || objet.first() != Some(&b'{') || objet.last() != Some(&b'}') {
        return Err(format!("champ « {nom} » non ajouté : le document n'est pas un objet JSON écrit d'un trait"));
    }
    objet.pop();
    if objet.len() > 1 {
        objet.push(b',');
    }
    objet.extend_from_slice(Value::String(nom.to_owned()).to_string().as_bytes());
    objet.push(b':');
    objet.extend_from_slice(valeur.to_string().as_bytes());
    objet.push(b'}');
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn champ_ajoute_apres_les_autres_ou_seul() {
        let mut objet = b"{\"a\":1}".to_vec();
        ajouter_le_champ(&mut objet, "b", &json!({ "c": [true] })).unwrap();
        assert_eq!(objet, b"{\"a\":1,\"b\":{\"c\":[true]}}");
        let mut vide = b"{}".to_vec();
        ajouter_le_champ(&mut vide, "n\"om", &json!(null)).unwrap();
        assert_eq!(vide, b"{\"n\\\"om\":null}");
    }

    #[test]
    fn objet_compose_en_deplacant_ses_valeurs_sans_les_copier() {
        let lecture = json!({ "etat": "lu", "lignes": [{ "nrt": "R1" }, { "nrt": "R2" }] });
        let attendu = json!({ "fichier": "export.xlsx", "lecture": lecture.clone() });
        let tampon = lecture["lignes"].as_array().unwrap().as_ptr();
        let document = objet([("fichier", json!("export.xlsx")), ("lecture", lecture)]);
        assert_eq!(document, attendu);
        // Le tableau est celui de la lecture : déplacé, pas recopié comme le ferait `json!`
        assert_eq!(document["lecture"]["lignes"].as_array().unwrap().as_ptr(), tampon);
    }

    #[test]
    fn ajout_refuse_hors_d_un_objet_ecrit_d_un_trait() {
        for texte in ["", "{", "}", "[1]", "{\"a\":1} ", " {}", "nul"] {
            let mut objet = texte.as_bytes().to_vec();
            assert!(ajouter_le_champ(&mut objet, "b", &json!(1)).is_err(), "{texte:?}");
            assert_eq!(objet, texte.as_bytes(), "laissé tel quel");
        }
    }
}
