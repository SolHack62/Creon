//! Sévérité des anomalies et des rapprochements (C8), par un jeu de règles versionné.
//!
//! Portage de la partie domaine de `services/severity.py`. La lecture du fichier, sa syntaxe et son
//! empreinte SHA-256 relèvent de `rc-rules` ; ce module reçoit des valeurs déjà lues et vérifie les invariants :
//! - S1 puis S2 ouvrent le jeu, dans cet ordre, toutes deux CRITICAL ; S1 porte sur `type_in` seul et couvre
//!   les types bloquants ; S2 porte sur `age_days_gt: age_critical_days` seul ;
//! - la dernière règle est sans condition et CRITICAL, et elle seule est sans condition ;
//! - `minor_max_gap < critical_min_gap`, montants positifs ou nuls, version >= 1, identifiants uniques.
//!
//! La première règle applicable l'emporte. `abs_gap` est l'écart absolu d'un rapprochement, ou le montant
//! absolu d'un élément sans contrepartie ; une condition de montant sur un montant absent ne s'applique pas.
//! Un âge inconnu est traité comme dépassé : l'élément est critique, jamais minoré.

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use rust_decimal::Decimal;

use crate::date::{age_jours, Date};
use crate::domaine::{types, Anomalie};

/// Identifiants des deux règles verrouillées, dans leur ordre obligatoire.
pub const REGLES_OBLIGATOIRES: [&str; 2] = ["S1_BLOCKING_TYPE", "S2_AGE"];

/// Niveau de sévérité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Niveau {
    /// Mineure.
    Minor,
    /// Majeure.
    Major,
    /// Critique.
    Critical,
}

impl Niveau {
    /// Niveaux dans l'ordre du jeu de règles (`levels`).
    pub const TOUS: [Niveau; 3] = [Niveau::Minor, Niveau::Major, Niveau::Critical];

    /// Code texte : `MINOR`, `MAJOR` ou `CRITICAL`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Minor => "MINOR",
            Self::Major => "MAJOR",
            Self::Critical => "CRITICAL",
        }
    }

    /// Niveau depuis son code texte.
    pub fn depuis_code(code: &str) -> Option<Self> {
        Self::TOUS.into_iter().find(|n| n.code() == code)
    }
}

/// Comparaison d'une condition de montant sur l'écart absolu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Comparaison {
    /// `abs_gap_gte` : supérieur ou égal.
    Gte,
    /// `abs_gap_lte` : inférieur ou égal.
    Lte,
    /// `abs_gap_gt` : strictement supérieur.
    Gt,
    /// `abs_gap_lt` : strictement inférieur.
    Lt,
}

impl Comparaison {
    /// Toutes les comparaisons, dans l'ordre de la référence.
    pub const TOUTES: [Comparaison; 4] = [Comparaison::Gte, Comparaison::Lte, Comparaison::Gt, Comparaison::Lt];

    /// Clé du jeu de règles.
    pub fn cle(self) -> &'static str {
        match self {
            Self::Gte => "abs_gap_gte",
            Self::Lte => "abs_gap_lte",
            Self::Gt => "abs_gap_gt",
            Self::Lt => "abs_gap_lt",
        }
    }

    fn vraie(self, valeur: Decimal, borne: Decimal) -> bool {
        match self {
            Self::Gte => valeur >= borne,
            Self::Lte => valeur <= borne,
            Self::Gt => valeur > borne,
            Self::Lt => valeur < borne,
        }
    }
}

/// Règle de sévérité, conditions résolues (seuils nommés déjà remplacés par leur valeur).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Regle {
    /// Identifiant unique.
    pub id: String,
    /// Sévérité produite.
    pub severite: Niveau,
    /// Condition `type_in`.
    pub types: Option<BTreeSet<String>>,
    /// Condition `age_days_gt`.
    pub age_gt: Option<i64>,
    /// Conditions de montant, toutes requises.
    pub bornes: Vec<(Comparaison, Decimal)>,
}

impl Regle {
    /// `true` si la règle n'a aucune condition.
    pub fn sans_condition(&self) -> bool {
        self.types.is_none() && self.age_gt.is_none() && self.bornes.is_empty()
    }

    /// `true` si la règle s'applique. Âge inconnu : la condition d'âge est remplie.
    pub fn s_applique(&self, type_anomalie: &str, abs_gap: Option<Decimal>, age: Option<i64>) -> bool {
        if self.types.as_ref().is_some_and(|t| !t.contains(type_anomalie)) {
            return false;
        }
        if let (Some(seuil), Some(a)) = (self.age_gt, age) {
            if a <= seuil {
                return false;
            }
        }
        self.bornes.iter().all(|(cmp, borne)| abs_gap.is_some_and(|g| cmp.vraie(g, *borne)))
    }
}

/// Le jeu de règles ne peut pas être utilisé ; le traitement est refusé, sans repli sur des valeurs par défaut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JeuReglesInvalide(pub String);

impl fmt::Display for JeuReglesInvalide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JeuReglesInvalide {}

fn invalide<T>(message: impl Into<String>) -> Result<T, JeuReglesInvalide> {
    Err(JeuReglesInvalide(message.into()))
}

/// Valeurs d'un jeu de règles lues par `rc-rules`, avant vérification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParametresJeu {
    /// Version, entier >= 1 ; une modification du contenu impose une nouvelle version.
    pub version: i64,
    /// SHA-256 hexadécimal du contenu aux fins de ligne normalisées (LF).
    pub sha256: String,
    /// Contenu exact du fichier, conservé avec chaque traitement.
    pub contenu: String,
    /// Tolérance du rapprochement R1 (XAF).
    pub tolerance_r1: Decimal,
    /// Seuil d'écart mineur (XAF).
    pub minor_max_gap: Decimal,
    /// Seuil d'écart critique (XAF).
    pub critical_min_gap: Decimal,
    /// Âge critique en jours.
    pub age_critical_days: i64,
    /// Règles dans l'ordre du fichier.
    pub regles: Vec<Regle>,
}

/// Jeu de règles validé ; ne se construit que par [`JeuRegles::nouveau`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JeuRegles {
    p: ParametresJeu,
}

impl JeuRegles {
    /// Vérifie les invariants et rend le jeu, ou [`JeuReglesInvalide`] au moindre défaut.
    pub fn nouveau(p: ParametresJeu) -> Result<Self, JeuReglesInvalide> {
        if p.version < 1 {
            return invalide(format!("version : entier >= 1 attendu, reçu {}", p.version));
        }
        for (nom, valeur) in [
            ("parameters.tolerance_r1", p.tolerance_r1),
            ("XAF.minor_max_gap", p.minor_max_gap),
            ("XAF.critical_min_gap", p.critical_min_gap),
        ] {
            if valeur.is_sign_negative() && !valeur.is_zero() {
                return invalide(format!("{nom} : montant positif ou nul attendu, reçu '{valeur}'"));
            }
        }
        if p.minor_max_gap >= p.critical_min_gap {
            return invalide("minor_max_gap doit être strictement inférieur à critical_min_gap");
        }
        if p.age_critical_days < 0 {
            return invalide(format!(
                "age_critical_days : entier positif ou nul attendu, reçu {}",
                p.age_critical_days
            ));
        }
        verifier_regles(&p.regles, p.age_critical_days)?;
        Ok(Self { p })
    }

    /// Version du jeu.
    pub fn version(&self) -> i64 {
        self.p.version
    }

    /// Empreinte SHA-256 du contenu.
    pub fn sha256(&self) -> &str {
        &self.p.sha256
    }

    /// Contenu exact du fichier.
    pub fn contenu(&self) -> &str {
        &self.p.contenu
    }

    /// Tolérance du rapprochement R1.
    pub fn tolerance_r1(&self) -> Decimal {
        self.p.tolerance_r1
    }

    /// Seuil d'écart mineur.
    pub fn minor_max_gap(&self) -> Decimal {
        self.p.minor_max_gap
    }

    /// Seuil d'écart critique.
    pub fn critical_min_gap(&self) -> Decimal {
        self.p.critical_min_gap
    }

    /// Âge critique en jours.
    pub fn age_critical_days(&self) -> i64 {
        self.p.age_critical_days
    }

    /// Règles dans l'ordre d'évaluation.
    pub fn regles(&self) -> &[Regle] {
        &self.p.regles
    }

    /// Sévérité et identifiant de la première règle applicable. La dernière règle est sans condition : il y
    /// a toujours un résultat.
    pub fn evaluer(&self, type_anomalie: &str, abs_gap: Option<Decimal>, age: Option<i64>) -> (Niveau, &str) {
        let regles = &self.p.regles;
        regles
            .iter()
            .find(|r| r.s_applique(type_anomalie, abs_gap, age))
            .or_else(|| regles.last())
            .map_or((Niveau::Critical, ""), |r| (r.severite, r.id.as_str()))
    }
}

fn verifier_regles(regles: &[Regle], age_critique: i64) -> Result<(), JeuReglesInvalide> {
    if regles.is_empty() {
        return invalide("rules doit être une liste non vide");
    }
    if regles.iter().any(|r| r.id.trim().is_empty()) {
        return invalide("règle sans identifiant");
    }
    let ids: HashSet<&str> = regles.iter().map(|r| r.id.as_str()).collect();
    if ids.len() != regles.len() {
        return invalide("identifiant de règle en double");
    }
    if regles.len() < 2 || regles[0].id != REGLES_OBLIGATOIRES[0] || regles[1].id != REGLES_OBLIGATOIRES[1] {
        return invalide(format!("{} doivent ouvrir le jeu, dans cet ordre", REGLES_OBLIGATOIRES.join(" puis ")));
    }
    let (s1, s2) = (&regles[0], &regles[1]);
    if s1.severite != Niveau::Critical || s2.severite != Niveau::Critical {
        return invalide("S1 et S2 doivent rester CRITICAL");
    }
    let couvre = s1.types.as_ref().is_some_and(|t| types::BLOQUANTS.iter().all(|b| t.contains(*b)));
    if !couvre || s1.age_gt.is_some() || !s1.bornes.is_empty() {
        let mut bloquants = types::BLOQUANTS.to_vec();
        bloquants.sort_unstable();
        return invalide(format!("S1 doit porter sur type_in seul et couvrir {bloquants:?}"));
    }
    if s2.age_gt != Some(age_critique) || s2.types.is_some() || !s2.bornes.is_empty() {
        return invalide("S2 doit porter sur age_days_gt: age_critical_days seul");
    }
    let derniere = &regles[regles.len() - 1];
    if !derniere.sans_condition() || derniere.severite != Niveau::Critical {
        return invalide("la dernière règle doit être sans condition et CRITICAL (cas non prévu jamais minoré)");
    }
    if regles[..regles.len() - 1].iter().any(Regle::sans_condition) {
        return invalide("seule la dernière règle peut être sans condition");
    }
    Ok(())
}

/// Premier montant présent, en valeur absolue : l'écart s'il existe, sinon le montant sans contrepartie.
pub fn ecart_absolu(montants: &[Option<Decimal>]) -> Option<Decimal> {
    montants.iter().flatten().next().map(|m| m.abs())
}

/// Copie de l'anomalie avec sa sévérité et la règle appliquée ; l'original n'est pas modifié.
pub fn avec_severite(anomalie: &Anomalie, jeu: &JeuRegles, aujourd_hui: Date) -> Anomalie {
    let (severite, regle) = jeu.evaluer(
        &anomalie.type_anomalie,
        ecart_absolu(&[anomalie.ecart, anomalie.montant_pdf, anomalie.montant_xls]),
        age_jours(anomalie.date_operation.as_deref(), aujourd_hui),
    );
    Anomalie { severite: Some(severite), regle_severite: Some(regle.to_owned()), ..anomalie.clone() }
}

/// Sévérité d'un rapprochement : son écart absolu et son âge ; le type évalué est la règle de rapprochement.
pub fn severite_rapprochement(
    regle: &str,
    ecart: Option<Decimal>,
    date_reglement: Option<&str>,
    jeu: &JeuRegles,
    aujourd_hui: Date,
) -> (Niveau, String) {
    let (severite, id) = jeu.evaluer(regle, ecart_absolu(&[ecart]), age_jours(date_reglement, aujourd_hui));
    (severite, id.to_owned())
}
