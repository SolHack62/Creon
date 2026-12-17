//! `recon stats` : statistiques d'un mois ou d'une année, en un document JSON versionné pour l'interface.
//!
//! La base est ouverte en lecture seule et contrôlée d'abord : une base qui a un défaut n'a pas de statistiques
//! (document `refusee`, code 2). Le document (`format` `recon.stats`, `version` 1) rend le total de la période et
//! le registre de ses mois : chaque mois porte la tête du journal à sa fin et une empreinte de chaînage, SHA-256 de
//! sa forme canonique qui comprend l'empreinte du mois précédent. Le registre se recalcule à l'identique tant que
//! la base est intègre : une empreinte notée qui ne se retrouve plus montre que la base a changé.

use std::path::Path;

use rc_store::{Depot, JsonCanonique, Periode, Statistiques};
use serde_json::{json, Value};

use crate::commande::{CODE_LU, CODE_REJET};
use crate::enregistrement::ouvrir_existante;
use crate::operateur::mode_rendu;

/// Nom du format du document.
pub const FORMAT: &str = "recon.stats";
/// Version du format : changée à chaque changement de forme du document.
pub const VERSION: u32 = 1;

/// Statistiques de `periode` dans la base `base`. Rend le document et le code : 0 calculé, 2 base avec un défaut.
///
/// # Errors
///
/// Base absente, étrangère ou illisible.
pub fn statistiques(base: &Path, periode: &Periode) -> Result<(Value, u8), String> {
    let depot = ouvrir_existante(base)?;
    let illisible = |erreur: rc_store::ErreurStore| format!("base '{}' illisible : {erreur}", base.display());
    let etat = depot.verifier_integrite().map_err(illisible)?;
    if !etat.integre() {
        return Ok((json!({ "etat": "refusee", "integre": false, "defauts": etat.defauts }), CODE_REJET));
    }
    let total = depot.statistiques(periode).map_err(illisible)?;
    let registre = registre(&depot, periode).map_err(|erreur| format!("base '{}' : {erreur}", base.display()))?;
    let document = json!({
        "format": FORMAT,
        "version": VERSION,
        "etat": "calcule",
        "periode": periode.libelle(),
        "mode": mode_rendu(&depot)?,
        "total": en_json(&total),
        "mois": registre,
    });
    Ok((document, CODE_LU))
}

/// Mois de la période, chacun chaîné au précédent. La chaîne est ancrée au 1er janvier de l'année : janvier n'a pas
/// de précédent, et un mois demandé seul porte la même entrée, empreinte comprise, que dans le registre de son
/// année ; les mois de l'année qui le précèdent sont calculés pour le chaînage sans être rendus.
fn registre(depot: &Depot, periode: &Periode) -> Result<Vec<Value>, rc_store::ErreurStore> {
    let demandes = periode.mois();
    let annee = match *periode {
        Periode::Mois { annee, .. } | Periode::Annee { annee } => annee,
    };
    let mut precedente = Value::Null;
    let mut mois = Vec::new();
    for un in (Periode::Annee { annee }).mois() {
        if mois.len() == demandes.len() {
            break;
        }
        let mut entree = en_json(&depot.statistiques(&un)?);
        entree["periode"] = json!(un.libelle());
        entree["chainage"] = json!({ "precedente": precedente });
        let empreinte = Value::String(rc_rules::sha256_hex(JsonCanonique::de(&entree, "mois")?.as_str().as_bytes()));
        entree["chainage"]["empreinte"] = empreinte.clone();
        precedente = empreinte;
        if demandes.contains(&un) {
            mois.push(entree);
        }
    }
    Ok(mois)
}

fn en_json(stats: &Statistiques) -> Value {
    json!({
        "nb_rapprochements": stats.nb_rapprochements,
        "nb_exports": stats.nb_exports,
        "nb_lignes": stats.nb_lignes,
        "nb_rapprochees": stats.nb_rapprochees,
        "nb_bloquees": stats.nb_bloquees,
        "taux_rapprochement_nombre": pourcentage(stats.nb_rapprochees, stats.nb_lignes),
        "nb_anomalies": stats.nb_anomalies,
        "anomalies_par_severite": stats.anomalies_par_severite,
        "tete": stats.tete.as_ref().map(|(seq, empreinte)| json!({ "seq": seq, "empreinte": empreinte })),
        "assiette": stats.assiette.map(|assiette| json!({
            "nb_exports_factures": assiette.nb_exports_factures,
            "nb_lignes_facturees": assiette.nb_lignes_facturees,
        })),
    })
}

/// `partie` en pour cent de `tout`, au centième arrondi au plus proche (demi vers le haut), en texte comme dans la
/// synthèse d'un rapprochement ; nul si `tout` est nul.
fn pourcentage(partie: u64, tout: u64) -> Value {
    if tout == 0 {
        return Value::Null;
    }
    let centiemes = (u128::from(partie) * 20_000 + u128::from(tout)) / (2 * u128::from(tout));
    Value::String(format!("{}.{:02}", centiemes / 100, centiemes % 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pourcentage_au_centieme_arrondi_demi_vers_le_haut() {
        assert_eq!(pourcentage(1, 3), json!("33.33"));
        assert_eq!(pourcentage(2, 3), json!("66.67"));
        assert_eq!(pourcentage(1, 8), json!("12.50"));
        assert_eq!(pourcentage(1, 800), json!("0.13"));
        assert_eq!(pourcentage(3, 3), json!("100.00"));
        assert_eq!(pourcentage(0, 5), json!("0.00"));
        assert_eq!(pourcentage(0, 0), Value::Null);
        assert_eq!(pourcentage(u64::MAX, u64::MAX), json!("100.00"));
    }
}
