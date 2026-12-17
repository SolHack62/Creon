//! Corpus adverse : 3000 libellés, 600 noms et leurs textes tirés au hasard (graine fixe) dans des morceaux choisis
//! pour piéger la recherche, avec les sorties de la référence Python (`fixtures/svt_adverse.json`, produit par
//! `crct-backend/scripts/parity/svt_fixtures.py`). Toute divergence fait échouer le test : un écart voulu doit être
//! retiré du corpus et inscrit dans `rust/ECARTS_PARITE.md`, jamais toléré en silence.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

use rc_core::svt::{compte_depuis_libelle, normaliser, sigles, Referentiel, Statut, Svt};
use serde_json::Value;

fn charger(nom: &str) -> Value {
    let chemin = format!("{}/tests/fixtures/{nom}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(chemin).unwrap()).unwrap()
}

fn facultatif(valeur: &Value) -> Option<String> {
    valeur.as_str().map(str::to_owned)
}

fn referentiel() -> Referentiel {
    let attendu = charger("svt_attendu.json");
    let fiches = attendu["referentiel"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fiche| Svt {
            code_sygma: fiche["code_sygma"].as_str().unwrap().to_owned(),
            bic: facultatif(&fiche["bic"]),
            nom_complet: fiche["nom_complet"].as_str().unwrap().to_owned(),
            nom_court: facultatif(&fiche["nom_court"]),
            ville: fiche["ville"].as_str().unwrap().to_owned(),
            pays: facultatif(&fiche["pays"]),
            statut: Statut::depuis_code(fiche["statut"].as_str().unwrap()).unwrap(),
        })
        .collect();
    Referentiel::nouveau(fiches).unwrap()
}

#[test]
fn libelles_adverses_comme_la_reference() {
    let adverse = charger("svt_adverse.json");
    let referentiel = referentiel();
    let cas = adverse["libelles"].as_array().unwrap();
    assert_eq!(cas.len(), 3000);
    let divergences: Vec<String> = cas
        .iter()
        .filter(|un| {
            let trouve = compte_depuis_libelle(un[0].as_str().unwrap(), un[1].as_str().unwrap(), &referentiel);
            trouve != facultatif(&un[2])
        })
        .map(Value::to_string)
        .collect();
    assert!(divergences.is_empty(), "{} divergence(s) :\n{}", divergences.len(), divergences.join("\n"));
}

#[test]
fn normalisation_adverse_comme_la_reference() {
    let adverse = charger("svt_adverse.json");
    let divergences: Vec<String> = adverse["normaliser"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|cas| normaliser(cas[0].as_str().unwrap()) != cas[1].as_str().unwrap())
        .map(Value::to_string)
        .collect();
    assert!(divergences.is_empty(), "{} divergence(s) :\n{}", divergences.len(), divergences.join("\n"));
}

#[test]
fn sigles_adverses_comme_la_reference() {
    let adverse = charger("svt_adverse.json");
    let mut defaut_de_la_reference = 0;
    let divergences: Vec<String> = adverse["sigles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|cas| match cas[1].as_array() {
            // D-SVT-1 : la référence lève une exception ; le produit rend un ensemble sans planter
            None => {
                defaut_de_la_reference += 1;
                false
            }
            Some(attendus) => {
                let attendus: BTreeSet<String> = attendus.iter().map(|s| s.as_str().unwrap().to_owned()).collect();
                sigles(cas[0].as_str().unwrap()) != attendus
            }
        })
        .map(Value::to_string)
        .collect();
    assert!(divergences.is_empty(), "{} divergence(s) :\n{}", divergences.len(), divergences.join("\n"));
    assert!(defaut_de_la_reference < 600);
}
