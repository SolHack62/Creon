//! Lecteurs des pièces sources vers les types de `rc-core`, avec leurs anomalies.
//!
//! - [`connecteur`] : pièce reconnue à ses premiers octets et rendue au modèle canonique (attendus ou mouvements)
//!   par le premier connecteur qui l'accepte ; image et format inconnu rejetés sous leur nom.
//! - [`attendus`] : lignes attendues en CSV générique, sans export SYGMA.
//! - [`cellule`] : valeur d'une cellule de classeur, avec les rendus de la référence (pandas `dtype=object`).
//! - [`montant`] : montant d'une cellule ou d'une transaction de relevé (C5), plafond de lecture de `rc-core`.
//! - [`tableau`] (fonctionnalité `sygma`) : première feuille d'un classeur, en-têtes nommés comme pandas.
//! - [`sygma`] (fonctionnalité `sygma`, par défaut) : lecteur des exports SYGMA (MATU, AUCTSETTS, INTRPAY), portage de `services/xls_parser.py`.
//! - [`releve`] : relevé BEAC lu à partir du texte et des tableaux de ses pages (pays, période, lignes 006).
//! - [`pdf_tableau`] : tableaux d'une page reconstruits à partir de ses traits, en géométrie entière.
//! - [`pdf`] : lecteur des relevés PDF à couche texte, portage de `services/pdf_parser.py` ; document image,
//!   chiffré, illisible ou à ligne 006 incomplète rejeté en entier.
//! - [`referentiel`] : fichier CSV du référentiel SVT, au format de l'export de la référence ; lu en entier ou
//!   rejeté avec sa cause.

pub mod attendus;
pub mod cellule;
pub mod connecteur;
mod csv;
pub mod montant;
pub mod pdf;
mod pdf_extraction;
pub mod pdf_tableau;
pub mod referentiel;
pub mod releve;
#[cfg(feature = "sygma")]
pub mod sygma;
#[cfg(feature = "sygma")]
pub mod tableau;
