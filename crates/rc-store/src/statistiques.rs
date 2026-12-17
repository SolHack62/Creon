//! Statistiques d'une période, un mois ou une année, relues de la base sans rien y écrire.
//!
//! - Un fait appartient à la période de l'horodatage UTC de sa ligne de journal (`fait_utc`) : les bornes sont
//!   comparées au texte de cet horodatage, sans horloge, et une même base rend toujours les mêmes statistiques.
//! - Les lignes sont comptées dans le résultat rangé de chaque rapprochement, par SQLite (`json_each`), sans
//!   que le résultat soit chargé en mémoire.
//! - La tête du journal à la fin de la période (dernière ligne écrite avant sa borne de fin) ancre les
//!   statistiques dans le journal chaîné : noter cette tête permet de montrer plus tard qu'elle n'a pas changé.
//! - Assiette de facturation, en production seulement : un export (une pièce) est compté une fois, dans la
//!   période de son premier rapprochement, avec les lignes de ce premier rapprochement. Le rapprocher de nouveau
//!   (autre date, autre référentiel, nouvelle lecture) ne le compte pas une seconde fois.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};

use crate::erreur::ErreurStore;
use crate::{Depot, Mode};

/// Première et dernière années acceptées : quatre chiffres, et l'année suivante aussi.
const ANNEES: std::ops::RangeInclusive<u16> = 1970..=9998;

/// Période des statistiques.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Periode {
    /// Un mois, de 1 à 12.
    Mois {
        /// Année.
        annee: u16,
        /// Mois.
        mois: u8,
    },
    /// Une année civile.
    Annee {
        /// Année.
        annee: u16,
    },
}

impl Periode {
    /// Lit `AAAA-MM` (un mois) ou `AAAA` (une année), années de 1970 à 9998.
    ///
    /// # Errors
    ///
    /// Tout autre texte.
    pub fn analyser(texte: &str) -> Result<Self, String> {
        let refus = || format!("période « {texte} » : AAAA-MM ou AAAA attendu, année de 1970 à 9998");
        let (annee, mois) = match texte.split_once('-') {
            Some((annee, mois)) => (annee, Some(chiffres(mois, 2).ok_or_else(refus)?)),
            None => (texte, None),
        };
        let annee: u16 = chiffres(annee, 4).and_then(|annee| annee.parse().ok()).ok_or_else(refus)?;
        if !ANNEES.contains(&annee) {
            return Err(refus());
        }
        match mois.map(str::parse::<u8>) {
            None => Ok(Self::Annee { annee }),
            Some(Ok(mois @ 1..=12)) => Ok(Self::Mois { annee, mois }),
            Some(_) => Err(refus()),
        }
    }

    /// Nom de la période : `AAAA-MM` ou `AAAA`.
    pub fn libelle(&self) -> String {
        match self {
            Self::Mois { annee, mois } => format!("{annee:04}-{mois:02}"),
            Self::Annee { annee } => format!("{annee:04}"),
        }
    }

    /// Borne de début, incluse, comparée au début de l'horodatage UTC.
    pub fn debut(&self) -> String {
        self.libelle()
    }

    /// Borne de fin, exclue : début de la période suivante.
    pub fn fin(&self) -> String {
        match *self {
            Self::Mois { annee, mois: 12 } => format!("{:04}-01", annee + 1),
            Self::Mois { annee, mois } => format!("{annee:04}-{:02}", mois + 1),
            Self::Annee { annee } => format!("{:04}", annee + 1),
        }
    }

    /// Mois de la période, dans l'ordre : les douze d'une année, ou le mois lui-même.
    pub fn mois(&self) -> Vec<Self> {
        match *self {
            Self::Mois { .. } => vec![*self],
            Self::Annee { annee } => (1..=12).map(|mois| Self::Mois { annee, mois }).collect(),
        }
    }
}

/// Assiette de facturation d'une période, en production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assiette {
    /// Exports rapprochés pour la première fois dans la période.
    pub nb_exports_factures: u64,
    /// Lignes de ces exports, comptées dans leur premier rapprochement.
    pub nb_lignes_facturees: u64,
}

/// Statistiques d'une période.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statistiques {
    /// Rapprochements rangés dans la période (un rejeu identique n'en range pas).
    pub nb_rapprochements: u64,
    /// Exports distincts (pièces) rapprochés dans la période.
    pub nb_exports: u64,
    /// Lignes des rapprochements de la période.
    pub nb_lignes: u64,
    /// Lignes rapprochées.
    pub nb_rapprochees: u64,
    /// Lignes bloquées.
    pub nb_bloquees: u64,
    /// Anomalies classées des rapprochements de la période.
    pub nb_anomalies: u64,
    /// Anomalies par sévérité.
    pub anomalies_par_severite: BTreeMap<String, u64>,
    /// Dernière ligne du journal écrite avant la fin de la période (numéro, empreinte) ; `None` si aucune.
    pub tete: Option<(i64, String)>,
    /// Assiette de facturation ; `None` hors d'une base de production.
    pub assiette: Option<Assiette>,
}

/// `partie` si elle compte exactement `longueur` chiffres ASCII.
fn chiffres(partie: &str, longueur: usize) -> Option<&str> {
    (partie.len() == longueur && partie.bytes().all(|octet| octet.is_ascii_digit())).then_some(partie)
}

/// Nombre rendu par SQLite, jamais négatif ici.
fn nombre(valeur: i64) -> Result<u64, ErreurStore> {
    u64::try_from(valeur).map_err(|_| ErreurStore::Integrite(format!("compte négatif : {valeur}")))
}

impl Depot {
    /// Statistiques de la période `periode`. Rien n'est écrit.
    ///
    /// # Errors
    ///
    /// Base illisible, ou résultat rangé qui n'est pas un JSON.
    pub fn statistiques(&self, periode: &Periode) -> Result<Statistiques, ErreurStore> {
        let (debut, fin) = (periode.debut(), periode.fin());
        let bornes = params![debut, fin];
        let (rapprochements, exports): (i64, i64) = self.connexion.query_row(
            "SELECT count(*), count(DISTINCT l.piece_sha256) FROM rapprochements r
             JOIN lectures l ON l.id = r.export_lecture_id WHERE r.fait_utc >= ?1 AND r.fait_utc < ?2",
            bornes,
            |ligne| Ok((ligne.get(0)?, ligne.get(1)?)),
        )?;
        let (lignes, rapprochees, bloquees): (i64, i64, i64) = self.connexion.query_row(
            "SELECT count(*), coalesce(sum(json_extract(l.value, '$.reconcilie') IS 1), 0),
                    coalesce(sum(json_extract(l.value, '$.bloquee') IS 1), 0)
             FROM rapprochements r, json_each(r.resultat_json, '$.lignes') l
             WHERE r.fait_utc >= ?1 AND r.fait_utc < ?2",
            bornes,
            |ligne| Ok((ligne.get(0)?, ligne.get(1)?, ligne.get(2)?)),
        )?;
        let mut par_severite = BTreeMap::new();
        let mut requete = self.connexion.prepare(
            "SELECT a.severite, count(*) FROM rapprochement_anomalies a JOIN rapprochements r ON r.id = a.rapprochement_id
             WHERE r.fait_utc >= ?1 AND r.fait_utc < ?2 GROUP BY a.severite ORDER BY a.severite",
        )?;
        for ligne in requete.query_map(bornes, |ligne| Ok((ligne.get::<_, String>(0)?, ligne.get::<_, i64>(1)?)))? {
            let (severite, compte) = ligne?;
            par_severite.insert(severite, nombre(compte)?);
        }
        let tete = self
            .connexion
            .query_row("SELECT seq, hash FROM audit_events WHERE ts_utc < ?1 ORDER BY seq DESC LIMIT 1", [&fin], |l| {
                Ok((l.get(0)?, l.get(1)?))
            })
            .optional()?;
        let assiette = match self.mode()? {
            Some(Mode::Production) => Some(self.assiette(&debut, &fin)?),
            Some(Mode::Demo) | None => None,
        };
        Ok(Statistiques {
            nb_rapprochements: nombre(rapprochements)?,
            nb_exports: nombre(exports)?,
            nb_lignes: nombre(lignes)?,
            nb_rapprochees: nombre(rapprochees)?,
            nb_bloquees: nombre(bloquees)?,
            nb_anomalies: par_severite.values().sum(),
            anomalies_par_severite: par_severite,
            tete,
            assiette,
        })
    }

    /// Exports dont le premier rapprochement est dans la période, et les lignes de ce premier rapprochement.
    fn assiette(&self, debut: &str, fin: &str) -> Result<Assiette, ErreurStore> {
        let (exports, lignes): (i64, i64) = self.connexion.query_row(
            "WITH premiers AS (
                 SELECT min(r.id) AS id FROM rapprochements r JOIN lectures l ON l.id = r.export_lecture_id
                 GROUP BY l.piece_sha256)
             SELECT count(*), coalesce(sum((SELECT count(*) FROM json_each(r.resultat_json, '$.lignes'))), 0)
             FROM premiers p JOIN rapprochements r ON r.id = p.id WHERE r.fait_utc >= ?1 AND r.fait_utc < ?2",
            params![debut, fin],
            |ligne| Ok((ligne.get(0)?, ligne.get(1)?)),
        )?;
        Ok(Assiette { nb_exports_factures: nombre(exports)?, nb_lignes_facturees: nombre(lignes)? })
    }
}
