//! Lecture et validation syntaxique d'un jeu de règles TOML.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rc_core::severite::{Comparaison, JeuRegles, JeuReglesInvalide, Niveau, ParametresJeu, Regle};
use rust_decimal::Decimal;
use toml::{Table, Value};

use crate::empreinte::{normaliser_fins_de_ligne, sha256_hex};

/// Jeu de règles livré avec le portage (`regles/severity_rules.toml`).
pub const JEU_LIVRE: &str = include_str!("../regles/severity_rules.toml");

const DEVISE: &str = "XAF";
const SEUILS: [&str; 2] = ["minor_max_gap", "critical_min_gap"];
const AGE_NOMME: &str = "age_critical_days";
const CONDITIONS_AUTRES: [&str; 2] = ["type_in", "age_days_gt"];

type Resultat<T> = Result<T, JeuReglesInvalide>;

fn invalide<T>(message: impl Into<String>) -> Resultat<T> {
    Err(JeuReglesInvalide(message.into()))
}

/// Rendu court d'une valeur TOML pour les messages d'erreur.
fn rendu(valeur: &Value) -> String {
    valeur.to_string()
}

/// Montant positif ou nul : texte décimal ou entier ; flottant et booléen refusés.
fn decimal(valeur: &Value, nom: &str) -> Resultat<Decimal> {
    let montant = match valeur {
        Value::String(texte) => match Decimal::from_str_exact(texte.trim()) {
            Ok(m) => m,
            Err(_) => return invalide(format!("{nom} : montant décimal illisible {}", rendu(valeur))),
        },
        Value::Integer(entier) => Decimal::from(*entier),
        _ => return invalide(format!("{nom} : montant décimal attendu en texte, reçu {}", rendu(valeur))),
    };
    if montant.is_sign_negative() && !montant.is_zero() {
        return invalide(format!("{nom} : montant positif ou nul attendu, reçu {}", rendu(valeur)));
    }
    Ok(montant)
}

fn entier(valeur: &Value, nom: &str) -> Resultat<i64> {
    match valeur {
        Value::Integer(e) if *e >= 0 => Ok(*e),
        _ => invalide(format!("{nom} : entier positif ou nul attendu, reçu {}", rendu(valeur))),
    }
}

fn section<'a>(table: &'a Table, cle: &str) -> Resultat<&'a Table> {
    match table.get(cle) {
        Some(Value::Table(t)) => Ok(t),
        _ => invalide(format!("section '{cle}' absente ou mal formée")),
    }
}

/// Une borne nomme un seuil (`critical_min_gap`) ou donne un montant.
fn borne(valeur: &Value, seuils: &BTreeMap<&str, Decimal>, nom: &str) -> Resultat<Decimal> {
    if let Value::String(texte) = valeur {
        if let Some(seuil) = seuils.get(texte.as_str()) {
            return Ok(*seuil);
        }
    }
    decimal(valeur, nom)
}

fn types_de(valeur: &Value, rid: &str) -> Resultat<BTreeSet<String>> {
    let liste = match valeur {
        Value::Array(liste) if !liste.is_empty() => liste,
        _ => return invalide(format!("{rid} : type_in doit être une liste non vide de types")),
    };
    liste
        .iter()
        .map(|t| match t {
            Value::String(s) => Ok(s.clone()),
            _ => invalide(format!("{rid} : type_in doit être une liste non vide de types")),
        })
        .collect()
}

fn regle(brute: &Value, seuils: &BTreeMap<&str, Decimal>, age_critique: i64) -> Resultat<Regle> {
    let table = match brute {
        Value::Table(t) => t,
        _ => return invalide(format!("règle sans identifiant : {}", rendu(brute))),
    };
    let rid = match table.get("id") {
        Some(Value::String(id)) if !id.trim().is_empty() => id.clone(),
        _ => return invalide(format!("règle sans identifiant : {}", rendu(brute))),
    };
    let severite = match table.get("severity") {
        Some(Value::String(code)) => Niveau::depuis_code(code),
        _ => None,
    };
    let Some(severite) = severite else {
        let recu = table.get("severity").map_or("absente".to_owned(), rendu);
        return invalide(format!("{rid} : sévérité inconnue {recu}"));
    };
    let vide = Table::new();
    let quand = match table.get("when") {
        None => &vide,
        Some(Value::Table(t)) => t,
        Some(_) => return invalide(format!("{rid} : conditions attendues sous forme de table")),
    };
    let connues: Vec<&str> =
        CONDITIONS_AUTRES.into_iter().chain(Comparaison::TOUTES.into_iter().map(Comparaison::cle)).collect();
    if let Some(inconnue) = quand.keys().find(|k| !connues.contains(&k.as_str())) {
        return invalide(format!("{rid} : condition inconnue '{inconnue}', attendues parmi {connues:?}"));
    }
    let types = quand.get("type_in").map(|v| types_de(v, &rid)).transpose()?;
    let age_gt = match quand.get("age_days_gt") {
        None => None,
        Some(Value::String(s)) if s == AGE_NOMME => Some(age_critique),
        Some(v) => Some(entier(v, &format!("{rid}.age_days_gt"))?),
    };
    let bornes = Comparaison::TOUTES
        .into_iter()
        .filter_map(|cmp| quand.get(cmp.cle()).map(|v| (cmp, v)))
        .map(|(cmp, v)| Ok((cmp, borne(v, seuils, &format!("{rid}.{}", cmp.cle()))?)))
        .collect::<Resultat<Vec<_>>>()?;
    Ok(Regle { id: rid, severite, types, age_gt, bornes })
}

fn version_de(donnees: &Table) -> Resultat<i64> {
    match donnees.get("version") {
        Some(Value::Integer(v)) if *v >= 1 => Ok(*v),
        autre => invalide(format!("version : entier >= 1 attendu, reçu {}", autre.map_or("rien".to_owned(), rendu))),
    }
}

fn verifier_niveaux(donnees: &Table) -> Resultat<()> {
    let attendus: Vec<Value> = Niveau::TOUS.iter().map(|n| Value::String(n.code().to_owned())).collect();
    match donnees.get("levels") {
        Some(Value::Array(niveaux)) if *niveaux == attendus => Ok(()),
        _ => invalide("levels doit valoir [\"MINOR\", \"MAJOR\", \"CRITICAL\"]"),
    }
}

fn seuils_de(donnees: &Table) -> Resultat<BTreeMap<&'static str, Decimal>> {
    let bruts = section(section(donnees, "currency_thresholds")?, DEVISE)?;
    let mut seuils = BTreeMap::new();
    for nom in SEUILS {
        let Some(valeur) = bruts.get(nom) else {
            return invalide(format!("seuil {DEVISE}.{nom} absent"));
        };
        seuils.insert(nom, decimal(valeur, &format!("{DEVISE}.{nom}"))?);
    }
    Ok(seuils)
}

/// Valide un jeu de règles TOML ; [`JeuReglesInvalide`] au moindre défaut. Les fins de ligne sont normalisées
/// avant le calcul de l'empreinte et la conservation du contenu.
pub fn lire_regles(contenu: &[u8]) -> Resultat<JeuRegles> {
    let normalise = normaliser_fins_de_ligne(contenu);
    let Ok(texte) = String::from_utf8(normalise) else {
        return invalide("fichier illisible : encodage UTF-8 attendu");
    };
    let donnees: Table = match toml::from_str(&texte) {
        Ok(t) => t,
        Err(_) => return invalide("fichier illisible : TOML mal formé"),
    };
    let version = version_de(&donnees)?;
    verifier_niveaux(&donnees)?;
    let seuils = seuils_de(&donnees)?;
    let Some(age) = donnees.get(AGE_NOMME) else {
        return invalide("age_critical_days absent");
    };
    let age_critique = entier(age, AGE_NOMME)?;
    let Some(tolerance) = section(&donnees, "parameters")?.get("tolerance_r1") else {
        return invalide("parameters.tolerance_r1 absent");
    };
    let tolerance_r1 = decimal(tolerance, "parameters.tolerance_r1")?;
    let regles = match donnees.get("rules") {
        Some(Value::Array(brutes)) if !brutes.is_empty() => {
            brutes.iter().map(|b| regle(b, &seuils, age_critique)).collect::<Resultat<Vec<_>>>()?
        }
        _ => return invalide("rules doit être une liste non vide"),
    };
    JeuRegles::nouveau(ParametresJeu {
        version,
        sha256: sha256_hex(texte.as_bytes()),
        tolerance_r1,
        minor_max_gap: seuils[SEUILS[0]],
        critical_min_gap: seuils[SEUILS[1]],
        age_critical_days: age_critique,
        regles,
        contenu: texte,
    })
}

/// Lit et valide le fichier ; un fichier absent ou illisible est refusé.
pub fn charger_regles(chemin: &Path) -> Resultat<JeuRegles> {
    match std::fs::read(chemin) {
        Ok(contenu) => lire_regles(&contenu),
        Err(e) => invalide(format!("fichier de règles introuvable ou illisible ({:?})", e.kind())),
    }
}

/// Jeu de règles livré, validé.
pub fn jeu_livre() -> Resultat<JeuRegles> {
    lire_regles(JEU_LIVRE.as_bytes())
}
