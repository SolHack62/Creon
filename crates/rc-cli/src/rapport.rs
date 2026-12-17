//! Restitution d'un rapprochement rangé : synthèse JSON et, sur demande, classeur xlsx en cinq feuilles.
//!
//! La base est ouverte en lecture seule et contrôlée d'abord : une base qui a un défaut n'est pas restituée
//! (document `refusee`, code 2, aucun fichier écrit). Le journal restitué s'arrête à la ligne du rapprochement :
//! ce qui a été fait après n'entre pas dans sa restitution, qui reste la même tant que la base est intègre.
//!
//! Le classeur est écrit d'un coup : dans un fichier temporaire du même dossier, synchronisé, puis publié sous son
//! nom par un lien physique, qui échoue si le nom est pris. Un fichier qui existe déjà avec les mêmes octets est
//! laissé (`deja_ecrit`) ; avec d'autres octets, il n'est jamais remplacé et la commande est refusée. Limite : sur
//! un volume sans liens physiques (FAT, certains partages), la publication est un renommage après un dernier
//! contrôle, et un fichier créé au même nom dans cet intervalle serait remplacé.

use std::io::Write;
use std::path::{Path, PathBuf};

use rc_report::{classeur, synthese, DocumentRange, LigneJournal, PieceUtilisee, Restitution};
use rc_store::Depot;
use serde_json::{json, Value};

use crate::commande::{CODE_LU, CODE_REJET};
use crate::enregistrement::ouvrir_existante;

/// Demande de restitution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandeDeRapport {
    /// Chemin de la base.
    pub base: PathBuf,
    /// Numéro du rapprochement rangé.
    pub rapprochement_id: i64,
    /// Fichier du classeur ; `None` : synthèse seule.
    pub vers: Option<PathBuf>,
}

/// Restitue le rapprochement demandé. Rend le document et le code : 0 restitué, 2 base avec un défaut (rien
/// n'est écrit). L'erreur est celle d'une base absente ou illisible, d'un rapprochement inconnu, d'une
/// restitution refusée (montant, texte ou champ qu'une cellule ne rendrait pas fidèlement) ou d'un fichier qui ne
/// peut pas être écrit : dans tous ces cas aucun document n'est rendu et aucun fichier n'est écrit.
pub fn restituer(demande: &DemandeDeRapport) -> Result<(Value, u8), String> {
    let base = &demande.base;
    let depot = ouvrir_existante(base)?;
    if let Some(vers) = &demande.vers {
        controler_la_cible(base, vers)?;
    }
    let illisible = |erreur: rc_store::ErreurStore| format!("base '{}' illisible : {erreur}", base.display());
    let etat = depot.verifier_integrite().map_err(illisible)?;
    if !etat.integre() {
        return Ok((json!({ "etat": "refusee", "integre": false, "defauts": etat.defauts }), CODE_REJET));
    }
    let restitution =
        restitution(&depot, demande.rapprochement_id).map_err(|cause| format!("{cause} ; rien n'est écrit"))?;
    let resume = synthese(&restitution).map_err(|erreur| erreur.to_string())?;
    let rendu = match &demande.vers {
        None => Value::Null,
        Some(vers) => {
            let octets = classeur(&restitution).map_err(|erreur| erreur.to_string())?;
            let etat = ecrire_d_un_coup(vers, &octets)?;
            json!({
                "fichier": vers.display().to_string(),
                "etat": etat,
                "sha256": rc_rules::sha256_hex(&octets),
                "taille": octets.len(),
            })
        }
    };
    Ok((json!({ "etat": "restitue", "synthese": resume, "classeur": rendu }), CODE_LU))
}

/// Tout ce que la restitution montre, relu de la base.
fn restitution(depot: &Depot, id: i64) -> Result<Restitution, String> {
    let illisible = |erreur: rc_store::ErreurStore| format!("base illisible : {erreur}");
    let rapprochement =
        depot.rapprochement(id).map_err(illisible)?.ok_or_else(|| format!("rapprochement {id} inconnu de la base"))?;
    let roles = std::iter::once(("export", rapprochement.export_lecture_id))
        .chain(rapprochement.releves.iter().map(|releve| ("releve", *releve)));
    let mut pieces = Vec::new();
    for (role, lecture_id) in roles {
        let lue = depot
            .lecture(lecture_id)
            .map_err(illisible)?
            .ok_or_else(|| format!("lecture {lecture_id} absente de la base"))?;
        pieces.push(PieceUtilisee {
            role: role.to_owned(),
            lecture_id,
            sha256: lue.piece_sha256,
            nom: lue.nom_initial,
            taille: lue.taille,
            format: lue.format,
            etat: lue.etat,
            lue_utc: lue.lue_utc,
            audit_seq: lue.audit_seq,
        });
    }
    let journal = depot
        .evenements()
        .map_err(illisible)?
        .into_iter()
        .take_while(|evenement| evenement.seq <= rapprochement.audit_seq)
        .map(|evenement| LigneJournal {
            seq: evenement.seq,
            ts_utc: evenement.ts_utc,
            actor: evenement.actor,
            role: evenement.role,
            action: evenement.action,
            object_type: evenement.object_type,
            object_id: evenement.object_id,
            payload_json: evenement.payload_json,
            prev_hash: evenement.prev_hash,
            hash: evenement.hash,
        })
        .collect();
    let mode = depot.mode().map_err(illisible)?.map(|mode| mode.code().to_owned());
    // Le texte rangé est relâché dès que ses lignes et ses anomalies en sont séparées
    let document = DocumentRange::depuis_texte(rapprochement.resultat.as_str()).map_err(|erreur| erreur.to_string())?;
    Ok(Restitution {
        rapprochement_id: id,
        fait_utc: rapprochement.fait_utc,
        audit_seq: rapprochement.audit_seq,
        mode,
        document,
        pieces,
        journal,
    })
}

/// Refuse une cible qui serait la base elle-même, ou autre chose qu'un fichier ordinaire.
fn controler_la_cible(base: &Path, vers: &Path) -> Result<(), String> {
    if !vers.exists() {
        return Ok(());
    }
    if !vers.is_file() {
        return Err(format!("classeur '{}' refusé : ce n'est pas un fichier ordinaire", vers.display()));
    }
    match (std::fs::canonicalize(base), std::fs::canonicalize(vers)) {
        (Ok(base), Ok(vers)) if base == vers => Err("classeur refusé : c'est la base elle-même".to_owned()),
        _ => Ok(()),
    }
}

/// Écrit `octets` dans `vers` d'un coup ; rend `ecrit`, ou `deja_ecrit` si le fichier a déjà ces octets.
fn ecrire_d_un_coup(vers: &Path, octets: &[u8]) -> Result<&'static str, String> {
    let echec = |erreur: std::io::Error| format!("classeur non écrit dans '{}' : {erreur}", vers.display());
    if vers.exists() {
        return deja_la(vers, octets);
    }
    let mut nom = vers.file_name().map(std::ffi::OsStr::to_os_string).unwrap_or_default();
    nom.push(format!(".partiel-{}", std::process::id()));
    let partiel = vers.with_file_name(nom);
    // Un fichier partiel déjà là n'est pas à cette commande : il n'est ni écrit ni retiré
    let mut flux = std::fs::OpenOptions::new().write(true).create_new(true).open(&partiel).map_err(echec)?;
    let ecrit = flux.write_all(octets).and_then(|()| flux.sync_all());
    drop(flux);
    let publie = ecrit.and_then(|()| publier(&partiel, vers));
    // Le fichier partiel n'a pas de valeur : son retrait est tenté, son échec ne masque pas la cause
    let _retire = std::fs::remove_file(&partiel);
    match publie {
        Ok(()) => Ok("ecrit"),
        Err(erreur) if erreur.kind() == std::io::ErrorKind::AlreadyExists => deja_la(vers, octets),
        Err(erreur) => Err(echec(erreur)),
    }
}

/// Fichier `vers` déjà là : laissé s'il a ces octets, sinon refus.
fn deja_la(vers: &Path, octets: &[u8]) -> Result<&'static str, String> {
    let illisible = |erreur: std::io::Error| format!("classeur '{}' illisible : {erreur}", vers.display());
    if std::fs::read(vers).map_err(illisible)? == octets {
        Ok("deja_ecrit")
    } else {
        Err(format!(
            "classeur '{}' : un fichier différent existe déjà, il n'est jamais remplacé ; rien n'est écrit",
            vers.display()
        ))
    }
}

/// Donne au fichier `partiel` le nom `vers` sans jamais remplacer un fichier : un lien physique échoue si `vers`
/// existe. Là où les liens physiques n'existent pas (FAT, certains partages), renommage après un dernier
/// contrôle : la seule fenêtre où un fichier créé entre-temps serait remplacé.
fn publier(partiel: &Path, vers: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(partiel, vers) {
        Ok(()) => Ok(()),
        Err(erreur) if erreur.kind() == std::io::ErrorKind::AlreadyExists => Err(erreur),
        Err(_) if vers.exists() => Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists)),
        Err(_) => std::fs::rename(partiel, vers),
    }
}
