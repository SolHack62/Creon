//! Synthèse d'un rapprochement : ce qu'il a lu, ce qu'il a compté, qui l'a fait, où s'arrête le journal.

use serde_json::{json, Value};

use crate::cellule::date_en_texte;
use crate::lecture::Objet;
use crate::mesure::{self, Assiette, Mesure};
use crate::{DocumentRange, ErreurReport, Restitution};

/// Mode rendu quand la base n'en a pas déclaré.
const NON_DECLARE: &str = "non_declare";

/// Synthèse JSON du rapprochement ; les montants y restent des textes décimaux.
///
/// Synthèse de la base seule : sans durée, vitesse et gain de temps restent nuls (voir [`synthese_mesuree`]).
pub fn synthese(restitution: &Restitution) -> Result<Value, ErreurReport> {
    synthese_mesuree(restitution, &Mesure::default())
}

/// Synthèse JSON du rapprochement, avec les mesures de temps que l'appelant connaît et que la base ne garde pas.
pub fn synthese_mesuree(restitution: &Restitution, mesure: &Mesure) -> Result<Value, ErreurReport> {
    let document = restitution.document.objet()?;
    let regles = document.objet("regles")?;
    let referentiel = document.objet("referentiel_svt")?;
    let resume = document.objet("resume")?;
    let compte = Compte::de(&restitution.document)?;
    let (acteur, fin) = auteur_et_fin(restitution)?;
    let etat_referentiel = referentiel.texte("etat")?;
    // Sans référentiel, ni empreinte ni nombre de fiches
    let (referentiel_sha256, referentiel_fiches) = match etat_referentiel {
        "absent" => (Value::Null, Value::Null),
        _ => (referentiel.texte("sha256")?.into(), referentiel.entier("nombre")?.into()),
    };
    let mut synthese = json!({
        "rapprochement_id": restitution.rapprochement_id,
        "etat": document.texte("etat")?,
        "mode": restitution.mode.as_deref().unwrap_or(NON_DECLARE),
        "acteur": acteur,
        "fait_utc": restitution.fait_utc,
        "date_reference": document.texte("date_reference")?,
        "export_sha256": document.objet("export")?.texte("sha256")?,
        "nb_releves": document.tableau("releves")?.len(),
        "regles_version": regles.entier("version")?,
        "regles_sha256": regles.texte("sha256")?,
        "tolerance_r1": regles.texte("tolerance_r1")?,
        "referentiel_svt": etat_referentiel,
        "referentiel_sha256": referentiel_sha256,
        "referentiel_fiches": referentiel_fiches,
        "nb_lignes": compte.assiette.lignes,
        "nb_rapprochees": compte.assiette.rapprochees,
        "nb_rapproches_exacts": resume.entier("nb_rapproches_exacts")?,
        "nb_rapproches_dans_tolerance": resume.entier("nb_rapproches_dans_tolerance")?,
        "nb_non_rapprochees": compte.non_rapprochees,
        "nb_bloquees": compte.bloquees,
        "nb_feuilles_bloquees": document.tableau("feuilles_bloquees")?.len(),
        "nb_svt_inconnus": document.tableau("svt_inconnus")?.len(),
        "nb_anomalies": restitution.document.elements("anomalies")?.len(),
        "somme_ecarts_absolus": resume.texte("somme_ecarts_absolus")?,
        "nb_dates_en_texte": dates_en_texte(&restitution.document)?,
        "journal_seq": fin.0,
        "journal_empreinte": fin.1,
    });
    if let Value::Object(champs) = &mut synthese {
        champs.extend(mesure::champs(&compte.assiette, etat_referentiel == "absent", mesure));
    }
    Ok(synthese)
}

/// Dates non vides du document qu'aucune cellule date ne rendrait (date de référence, dates de règlement des
/// lignes, dates des anomalies) : le classeur les écrit telles quelles, en texte, et la synthèse les compte.
fn dates_en_texte(document: &DocumentRange) -> Result<usize, ErreurReport> {
    let mut nombre = usize::from(date_en_texte(Some(document.objet()?.texte("date_reference")?)));
    for (tableau, champ) in [("lignes", "date_reglement"), ("anomalies", "date_operation")] {
        for (chemin, element) in document.elements(tableau)?.analyses() {
            let element = element?;
            nombre += usize::from(date_en_texte(Objet::de(&element, chemin)?.texte_ou_nul(champ)?));
        }
    }
    Ok(nombre)
}

/// Décompte des lignes de l'export.
struct Compte {
    assiette: Assiette,
    non_rapprochees: usize,
    bloquees: usize,
}

impl Compte {
    fn de(document: &DocumentRange) -> Result<Self, ErreurReport> {
        let mut compte = Self { assiette: Assiette::vide(), non_rapprochees: 0, bloquees: 0 };
        for (rang, (chemin, ligne)) in document.elements("lignes")?.analyses().enumerate() {
            let ligne = ligne?;
            let ligne = Objet::de(&ligne, chemin.as_str())?;
            let (rapprochee, bloquee) = (ligne.booleen("reconcilie")?, ligne.booleen("bloquee")?);
            // Une ligne bloquée n'est jamais rapprochée : les deux à la fois, les comptes ne s'additionneraient plus
            if rapprochee && bloquee {
                return Err(ErreurReport::Document(format!("document.lignes[{rang}] à la fois rapprochée et bloquée")));
            }
            compte.assiette.ajouter(ligne.texte("montant_cash")?, rapprochee, &chemin)?;
            compte.bloquees += usize::from(bloquee);
            compte.non_rapprochees += usize::from(!rapprochee && !bloquee);
        }
        Ok(compte)
    }
}

/// Auteur du rapprochement (sa ligne de journal) et dernière ligne du journal restitué (rang, empreinte).
///
/// Le journal restitué doit finir sur la ligne du rapprochement : ni plus court, ni plus long.
fn auteur_et_fin(restitution: &Restitution) -> Result<(&str, (i64, &str)), ErreurReport> {
    let derniere = restitution.journal.last().ok_or_else(|| ErreurReport::Document("journal vide".to_owned()))?;
    if derniere.seq != restitution.audit_seq {
        return Err(ErreurReport::Document(format!(
            "le journal restitué finit à la ligne {}, pas à celle du rapprochement ({})",
            derniere.seq, restitution.audit_seq
        )));
    }
    Ok((&derniere.actor, (derniere.seq, &derniere.hash)))
}
