//! Tête du journal notée hors de la base, et comparaison du journal aux têtes notées.
//!
//! Le journal n'a ni clé secrète ni ancre : qui peut écrire dans le fichier de la base peut retirer ensemble les
//! dernières lignes et ce qu'elles tracent, ou réécrire tout le journal de façon cohérente, sans qu'aucun contrôle
//! de la base le voie. La tête (numéro et empreinte de la dernière ligne), notée dans un fichier tenu sur un autre
//! support, le montre : si la chaîne est juste et que la ligne notée a encore l'empreinte notée, toutes les lignes
//! jusqu'à elle sont celles du jour de la note.
//!
//! Le fichier des têtes est un texte, une tête par ligne (`{"hash", "note_utc", "seq"}`), en ajout seul par cette
//! commande. Sa protection est celle de son support : cette commande ne peut pas empêcher qui écrit dans les deux
//! fichiers de les réécrire ensemble. Un fichier par base.

use std::io::{Read, Write};
use std::path::Path;

use rc_store::Depot;
use serde_json::{json, Value};

use crate::commande::{CODE_LU, CODE_REJET};
use crate::enregistrement::ouvrir_existante;

/// Taille maximale du fichier des têtes, en octets (16 Mio, plus de cent mille têtes).
const FICHIER_MAX: u64 = 16 * 1024 * 1024;

/// Tête notée : numéro et empreinte d'une ligne du journal.
type TeteNotee = (i64, String);

fn est_une_empreinte(texte: &str) -> bool {
    texte.len() == 64 && texte.bytes().all(|octet| matches!(octet, b'0'..=b'9' | b'a'..=b'f'))
}

/// Têtes notées dans le fichier, dans l'ordre. Une ligne qui n'est pas une tête rend le fichier inutilisable : il
/// n'est ni complété ni cru.
fn tetes_notees(fichier: &Path) -> Result<Vec<TeteNotee>, String> {
    let illisible =
        |cause: &dyn std::fmt::Display| format!("fichier des têtes '{}' illisible : {cause}", fichier.display());
    let mut texte = String::new();
    let lu = std::fs::File::open(fichier)
        .map_err(|erreur| illisible(&erreur))?
        .take(FICHIER_MAX.saturating_add(1))
        .read_to_string(&mut texte)
        .map_err(|erreur| illisible(&erreur))?;
    if u64::try_from(lu).unwrap_or(u64::MAX) > FICHIER_MAX {
        return Err(illisible(&format!("plus de {FICHIER_MAX} octets")));
    }
    let mut tetes = Vec::new();
    for (rang, ligne) in texte.lines().enumerate().filter(|(_, ligne)| !ligne.trim().is_empty()) {
        let notee = serde_json::from_str::<Value>(ligne).ok();
        let tete = notee.as_ref().and_then(|notee| Some((notee["seq"].as_i64()?, notee["hash"].as_str()?)));
        match tete {
            Some((seq, hash)) if seq >= 1 && est_une_empreinte(hash) => tetes.push((seq, hash.to_owned())),
            _ => return Err(illisible(&format!("la ligne {} n'est pas une tête notée", rang.saturating_add(1)))),
        }
    }
    Ok(tetes)
}

/// Têtes notées qui ne sont plus dans le journal, chacune avec sa cause.
fn ecarts(depot: &Depot, notees: &[TeteNotee], base: &Path) -> Result<Vec<Value>, String> {
    let mut ecarts = Vec::new();
    for (rang, (seq, hash)) in notees.iter().enumerate() {
        let en_place = depot
            .empreinte_de_la_ligne(*seq)
            .map_err(|erreur| format!("journal de la base '{}' illisible : {erreur}", base.display()))?;
        let cause = match en_place {
            Some(empreinte) if empreinte == *hash => continue,
            Some(_) => "empreinte différente : journal réécrit depuis la note, ou fichier d'une autre base",
            None => "ligne de journal absente : journal tronqué depuis la note, ou fichier d'une autre base",
        };
        ecarts
            .push(json!({ "ligne_du_fichier": rang.saturating_add(1), "seq": seq, "hash_note": hash, "cause": cause }));
    }
    Ok(ecarts)
}

/// Refuse un fichier des têtes qui serait la base elle-même, ou autre chose qu'un fichier ordinaire.
fn controler_le_fichier(base: &Path, fichier: &Path) -> Result<(), String> {
    if !fichier.exists() {
        return Ok(());
    }
    if !fichier.is_file() {
        return Err(format!("fichier des têtes '{}' refusé : ce n'est pas un fichier ordinaire", fichier.display()));
    }
    match (std::fs::canonicalize(base), std::fs::canonicalize(fichier)) {
        (Ok(base), Ok(fichier)) if base == fichier => {
            Err("fichier des têtes refusé : c'est la base elle-même".to_owned())
        }
        _ => Ok(()),
    }
}

fn ajouter_la_tete(fichier: &Path, seq: i64, hash: &str) -> std::io::Result<()> {
    let note_utc = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let ligne = format!("{}\n", json!({ "seq": seq, "hash": hash, "note_utc": note_utc }));
    let mut flux = std::fs::OpenOptions::new().append(true).create(true).open(fichier)?;
    flux.write_all(ligne.as_bytes())?;
    // La note n'est dite faite qu'une fois écrite sur son support
    flux.sync_all()
}

/// Ajoute la tête du journal de `base` au fichier `fichier`. Rien n'est écrit, et le code est 2, si la base a un
/// défaut ou si une tête déjà notée n'est plus dans le journal : une note ne doit pas recouvrir un écart. Une tête
/// déjà notée en dernier n'est pas répétée. La base est ouverte en lecture seule.
pub fn noter_la_tete(base: &Path, fichier: &Path) -> Result<(Value, u8), String> {
    let depot = ouvrir_existante(base)?;
    controler_le_fichier(base, fichier)?;
    let etat = depot
        .verifier_integrite()
        .map_err(|erreur| format!("journal de la base '{}' illisible : {erreur}", base.display()))?;
    if !etat.integre() {
        let document = json!({ "etat": "refusee", "integre": false, "defauts": etat.defauts, "ecarts": [] });
        return Ok((document, CODE_REJET));
    }
    let Some(tete) = etat.tete else {
        return Err(format!("journal de la base '{}' vide : aucune tête à noter", base.display()));
    };
    let notees = if fichier.exists() { tetes_notees(fichier)? } else { Vec::new() };
    let ecarts = ecarts(&depot, &notees, base)?;
    if !ecarts.is_empty() {
        return Ok((json!({ "etat": "refusee", "integre": true, "defauts": [], "ecarts": ecarts }), CODE_REJET));
    }
    let deja_notee = notees.last().is_some_and(|(seq, hash)| *seq == tete.seq && *hash == tete.hash);
    if !deja_notee {
        ajouter_la_tete(fichier, tete.seq, &tete.hash)
            .map_err(|erreur| format!("tête non notée dans '{}' : {erreur}", fichier.display()))?;
    }
    let nombre = notees.len().saturating_add(usize::from(!deja_notee));
    let document = json!({
        "etat": if deja_notee { "deja_notee" } else { "notee" },
        "tete": { "seq": tete.seq, "hash": tete.hash },
        "tetes_notees": nombre,
    });
    Ok((document, CODE_LU))
}

/// Contrôle la base, puis que chaque tête notée dans `fichier` est encore dans son journal, sans rien écrire. Code 0
/// si la base est intègre et que toutes les têtes concordent, 2 sinon. Un fichier absent, vide ou illisible est une
/// erreur : sans tête notée, rien ne peut être comparé.
pub fn comparer_les_tetes(base: &Path, fichier: &Path) -> Result<(Value, u8), String> {
    let depot = ouvrir_existante(base)?;
    controler_le_fichier(base, fichier)?;
    let notees = tetes_notees(fichier)?;
    if notees.is_empty() {
        return Err(format!("fichier des têtes '{}' : aucune tête notée, rien à comparer", fichier.display()));
    }
    let etat = depot
        .verifier_integrite()
        .map_err(|erreur| format!("journal de la base '{}' illisible : {erreur}", base.display()))?;
    let ecarts = ecarts(&depot, &notees, base)?;
    let concorde = ecarts.is_empty();
    let document = json!({
        "concorde": concorde,
        "tetes_notees": notees.len(),
        "ecarts": ecarts,
        "integre": etat.integre(),
        "defauts": etat.defauts,
        "tete": etat.tete.as_ref().map(|tete| json!({ "seq": tete.seq, "hash": tete.hash })),
    });
    Ok((document, if concorde && etat.integre() { CODE_LU } else { CODE_REJET }))
}
