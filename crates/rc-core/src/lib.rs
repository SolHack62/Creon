//! Domaine pur du rapprochement des cotisations, portage de la référence Python (`crct-backend/app`).
//!
//! Aucune entrée-sortie, aucun flottant, aucune dépendance vers les autres crates du projet.
//!
//! - [`montant`] : lecture et affichage des montants (C5), `Decimal` de bout en bout.
//! - [`date`] : dates de règlement `JJ/MM/AAAA` et âge en jours.
//! - [`domaine`] : lignes XLS, transactions du relevé, anomalies.
//! - [`rapprochement`] : règle R1 compte + montant dans la tolérance (C4).
//! - [`severite`] : jeu de règles de sévérité validé et évaluation (C8).
//! - [`svt`] : référentiel SVT, contrôle du code SVT d'une ligne, compte d'une transaction de relevé.
//! - [`texte`] : rendus textuels identiques à la référence (libellés de diagnostic).

pub mod date;
pub mod domaine;
pub mod montant;
pub mod rapprochement;
pub mod severite;
pub mod svt;
mod svt_ascii;
pub mod texte;

pub use rust_decimal::Decimal;
