//! Mesures de valeur et de temps d'un rapprochement : taux de rapprochement en nombre et en valeur, vitesse de
//! traitement et gain de temps par rapport à un temps manuel de référence.
//!
//! Les montants et les taux restent des textes décimaux exacts, jamais des nombres flottants. Les montants sont pris
//! en valeur absolue : un taux en valeur dit quelle part de l'argent de l'export est rapprochée, sans que débits et
//! crédits se compensent. La durée machine n'est pas dans la base (elle changerait l'empreinte d'un rapprochement
//! rejoué) : elle est donnée par l'appelant, et sans elle vitesse et gain restent nuls.

use std::str::FromStr;

use rc_core::Decimal;
use serde_json::{Map, Value};

use crate::ErreurReport;

/// Temps manuel de référence par ligne de l'export, en millisecondes (une minute) : hypothèse par défaut, à
/// remplacer par le temps mesuré chez le client ([`Mesure::temps_manuel_reference_ms_par_ligne`]).
pub const TEMPS_MANUEL_REFERENCE_MS_PAR_LIGNE: u64 = 60_000;

/// Limite rappelée quand le rapprochement est fait sans référentiel SVT (`L-SANS-REF`).
pub const LIMITE_SANS_REFERENTIEL: &str = "L-SANS-REF : rapprochement sans référentiel SVT, contrôle SVT non fait et \
    compte des transactions sans compte écrit non cherché ; les taux de rapprochement sont sous-estimés";

/// Ce que l'appelant sait du traitement et que la base ne garde pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mesure {
    /// Durée machine du rapprochement, en millisecondes ; `None` : inconnue, vitesse et gain nuls.
    pub duree_ms: Option<u64>,
    /// Temps manuel de référence par ligne, en millisecondes.
    pub temps_manuel_reference_ms_par_ligne: u64,
}

impl Default for Mesure {
    fn default() -> Self {
        Self { duree_ms: None, temps_manuel_reference_ms_par_ligne: TEMPS_MANUEL_REFERENCE_MS_PAR_LIGNE }
    }
}

/// Lignes et montants de l'export, rapprochés et en tout.
pub(crate) struct Assiette {
    pub(crate) lignes: usize,
    pub(crate) rapprochees: usize,
    pub(crate) montant_total: Decimal,
    pub(crate) montant_rapproche: Decimal,
}

impl Assiette {
    pub(crate) fn vide() -> Self {
        Self { lignes: 0, rapprochees: 0, montant_total: Decimal::ZERO, montant_rapproche: Decimal::ZERO }
    }

    /// Ajoute une ligne de montant `texte` (`chemin` la nomme dans un refus).
    pub(crate) fn ajouter(&mut self, texte: &str, rapprochee: bool, chemin: &str) -> Result<(), ErreurReport> {
        let montant = Decimal::from_str(texte)
            .map_err(|_| ErreurReport::Document(format!("{chemin}.montant_cash illisible : « {texte} »")))?
            .abs();
        let depasse = || ErreurReport::Document(format!("{chemin}.montant_cash : somme des montants hors capacité"));
        self.montant_total = self.montant_total.checked_add(montant).ok_or_else(depasse)?;
        if rapprochee {
            self.montant_rapproche = self.montant_rapproche.checked_add(montant).ok_or_else(depasse)?;
        }
        self.lignes += 1;
        self.rapprochees += usize::from(rapprochee);
        Ok(())
    }
}

/// Champs de mesure de la synthèse.
pub(crate) fn champs(assiette: &Assiette, sans_referentiel: bool, mesure: &Mesure) -> Map<String, Value> {
    let lignes = u64::try_from(assiette.lignes).unwrap_or(u64::MAX);
    let estime = lignes.saturating_mul(mesure.temps_manuel_reference_ms_par_ligne);
    let duree = mesure.duree_ms;
    let gain = duree.map(|duree| i128::from(estime) - i128::from(duree));
    let mut champs = Map::new();
    champs.insert("montant_total_export".to_owned(), assiette.montant_total.normalize().to_string().into());
    champs.insert("montant_rapproche".to_owned(), assiette.montant_rapproche.normalize().to_string().into());
    champs.insert(
        "taux_rapprochement_nombre".to_owned(),
        pourcentage(Decimal::from(assiette.rapprochees), Decimal::from(assiette.lignes)),
    );
    champs.insert(
        "taux_rapprochement_valeur".to_owned(),
        pourcentage(assiette.montant_rapproche, assiette.montant_total),
    );
    champs.insert("limite_referentiel".to_owned(), sans_referentiel.then_some(LIMITE_SANS_REFERENTIEL).into());
    champs.insert("duree_ms".to_owned(), duree.into());
    champs.insert(
        "vitesse_lignes_par_seconde".to_owned(),
        duree.map_or(Value::Null, |duree| quotient(Decimal::from(lignes) * Decimal::ONE_THOUSAND, duree.into())),
    );
    champs.insert("temps_manuel_reference_ms_par_ligne".to_owned(), mesure.temps_manuel_reference_ms_par_ligne.into());
    champs.insert("temps_manuel_estime_ms".to_owned(), estime.into());
    champs.insert(
        "gain_temps_ms".to_owned(),
        gain.map_or(Value::Null, |gain| {
            i64::try_from(gain).unwrap_or(if gain < 0 { i64::MIN } else { i64::MAX }).into()
        }),
    );
    champs
}

/// `partie` en pour cent de `tout`, au centième ; nul si `tout` est nul.
fn pourcentage(partie: Decimal, tout: Decimal) -> Value {
    partie.checked_mul(Decimal::ONE_HUNDRED).map_or(Value::Null, |cent_fois| quotient(cent_fois, tout))
}

/// `dividende / diviseur`, positifs, au centième arrondi au plus proche (demi vers le haut) ; nul si le diviseur est
/// nul ou le calcul hors capacité.
fn quotient(dividende: Decimal, diviseur: Decimal) -> Value {
    let Some(valeur) = dividende.checked_div(diviseur) else {
        return Value::Null;
    };
    let mut arrondi = (valeur * Decimal::ONE_HUNDRED + Decimal::new(5, 1)).floor() / Decimal::ONE_HUNDRED;
    arrondi.rescale(2);
    arrondi.to_string().into()
}
