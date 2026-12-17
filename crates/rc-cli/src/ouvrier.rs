//! Côté sous-processus : lecture d'un relevé PDF ou d'un classeur SYGMA, et document de lecture écrit sur la
//! sortie standard.
//!
//! Le document est le seul lien entre le sous-processus et le processus qui le surveille. Il dit toujours si le
//! relevé est lu ou rejeté : un rejet n'est pas une erreur du sous-processus, qui sort alors avec le code 0. Les
//! montants sont écrits en texte décimal exact, jamais en nombre flottant.

use std::io::Read;
use std::path::Path;

use serde_json::{json, Value};

use crate::document::objet;

use rc_core::domaine::{Anomalie, LigneXls};
use rc_core::Decimal;
use rc_ingest::attendus::{lire_attendus_selon, Correspondance};
use rc_ingest::connecteur::{rejet_sans_connecteur, signature, Signature};
use rc_ingest::pdf::{parse_pdf, ErreurPdf};
use rc_ingest::releve::{Releve, TransactionReleve};
use rc_ingest::sygma::{parse_xls, ErreurXls, LigneSygma};

/// Nom du fichier sans son dossier, repris dans les messages ; le chemin entier s'il n'a pas de nom lisible.
pub fn nom_du_fichier(chemin: &Path) -> String {
    chemin.file_name().map_or_else(|| chemin.to_string_lossy().into_owned(), |nom| nom.to_string_lossy().into_owned())
}

/// Refuse une pièce qui n'est pas un fichier ordinaire, avant toute ouverture : un tube ou un périphérique
/// pourrait bloquer la commande avant toute limite.
///
/// # Errors
///
/// Pièce inaccessible, ou qui n'est pas un fichier ordinaire.
pub fn exiger_fichier_ordinaire(chemin: &Path) -> Result<(), String> {
    let metadonnees =
        std::fs::metadata(chemin).map_err(|erreur| format!("pièce inaccessible '{}' : {erreur}", chemin.display()))?;
    if metadonnees.is_file() {
        Ok(())
    } else {
        Err(format!("pièce refusée '{}' : ce n'est pas un fichier ordinaire", chemin.display()))
    }
}

fn transaction(lue: &TransactionReleve) -> Value {
    json!({
        "date": lue.date,
        "nrt": lue.nrt,
        "compte_contrepartie": lue.compte_contrepartie,
        "bic_brut": lue.bic_brut,
        "libelle": lue.libelle,
        "libelle_brut": lue.libelle_brut,
        "montant_debit": lue.montants.debit.to_string(),
        "montant_credit": lue.montants.credit.to_string(),
        "montants_illisibles": lue.montants.illisibles,
        "montants_hors_plafond": lue.montants.hors_plafond,
        "source_pdf_format": lue.format.code(),
    })
}

fn releve_lu(releve: &Releve) -> Value {
    let compte_rendu = releve.compte_rendu;
    // Les transactions sont déplacées dans le document, jamais recopiées : voir `objet`
    objet([
        ("etat", json!("lu")),
        ("pays", json!(releve.pays)),
        ("periode", json!(releve.periode)),
        ("transactions", Value::Array(releve.transactions.iter().map(transaction).collect())),
        (
            "compte_rendu",
            json!({
                "pages": compte_rendu.pages,
                "pages_vides": compte_rendu.pages_vides,
                "tableaux": compte_rendu.tableaux,
                "lignes_vues": compte_rendu.lignes_vues,
                "lignes_ecartees": compte_rendu.lignes_ecartees,
                "caracteres_doubles": compte_rendu.caracteres_doubles,
            }),
        ),
    ])
}

/// Document d'un rejet : motif court, message entier, et l'anomalie bloquante quand le rejet en porte une.
pub fn rejet(motif: &str, message: &str) -> Value {
    json!({ "etat": "rejete", "motif": motif, "message": message, "anomalie": Value::Null })
}

fn releve_rejete(erreur: &ErreurPdf) -> Value {
    let motif = match erreur {
        ErreurPdf::Illisible { .. } => "illisible",
        ErreurPdf::Chiffre { .. } => "chiffre",
        ErreurPdf::Image { .. } => "image",
        ErreurPdf::LigneIncomplete { .. } => "ligne",
        ErreurPdf::PageDouteuse { .. } => "page",
    };
    let mut document = rejet(motif, &erreur.to_string());
    if let Some(anomalie) = erreur.anomalie() {
        document["anomalie"] = json!({ "type": anomalie.type_anomalie, "detail": anomalie.detail });
    }
    match erreur {
        ErreurPdf::Image { pages, nb_pages, .. } => {
            document["pages"] = json!(pages);
            document["nb_pages"] = json!(nb_pages);
        }
        ErreurPdf::LigneIncomplete { page, ligne, .. } => {
            document["page"] = json!(page);
            document["ligne"] = json!(ligne);
        }
        ErreurPdf::PageDouteuse { page, .. } => document["page"] = json!(page),
        ErreurPdf::Illisible { .. } | ErreurPdf::Chiffre { .. } => {}
    }
    document
}

/// Document de lecture d'un relevé PDF dont les octets sont donnés.
pub fn document_de_lecture(octets: &[u8], fichier: &str) -> Value {
    match parse_pdf(octets, fichier) {
        Ok(releve) => releve_lu(&releve),
        Err(erreur) => releve_rejete(&erreur),
    }
}

/// Format d'une pièce source, choisi par la commande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Relevé PDF à couche texte.
    Pdf,
    /// Export SYGMA en classeur (xls, xlsx, xlsb, ods).
    Sygma,
    /// Attendus en CSV générique, rangés et rapprochés comme un export SYGMA.
    Attendus,
}

impl Format {
    /// Code rangé en base et écrit au journal.
    pub fn code(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Sygma => "sygma",
            Self::Attendus => "attendus",
        }
    }

    /// Nom de la pièce dans les messages de rejet.
    pub fn libelle(self) -> &'static str {
        match self {
            Self::Pdf => "Relevé PDF",
            Self::Sygma => "Classeur SYGMA",
            Self::Attendus => "Attendus CSV",
        }
    }

    /// Commande du sous-processus de lecture de ce format.
    pub fn ouvrier(self) -> &'static str {
        match self {
            Self::Pdf => "ouvrier-pdf",
            Self::Sygma => "ouvrier-sygma",
            Self::Attendus => "ouvrier-attendus",
        }
    }
}

fn ligne_sygma(lue: &LigneSygma) -> Value {
    json!({
        "code_titre": lue.code_titre,
        "qty_titre": lue.qty_titre.to_string(),
        "date_reglement": lue.date_reglement,
        "value": lue.value.to_string(),
        "montant_cash": lue.montant_cash.to_string(),
        "bic_svt": lue.bic_svt,
        "code_sygma_svt": lue.code_sygma_svt,
        "status": lue.status,
        "code_operation": lue.code_operation,
        "m_date": lue.m_date,
        "pays": lue.pays,
        "famille": lue.famille,
        "serie": lue.serie,
        "num_emission": lue.num_emission,
    })
}

/// Anomalie de lecture, en entier, sous les noms de champs de la référence. La sévérité n'y figure pas : elle est
/// calculée plus tard, par le jeu de règles.
pub fn anomalie_de_lecture(anomalie: &Anomalie) -> Value {
    let decimal = |valeur: &Option<Decimal>| valeur.map(|montant| montant.to_string());
    json!({
        "type_anomalie": anomalie.type_anomalie,
        "code_titre": anomalie.code_titre,
        "code_svt": anomalie.code_svt,
        "bic_svt": anomalie.bic_svt,
        "montant_xls": decimal(&anomalie.montant_xls),
        "montant_pdf": decimal(&anomalie.montant_pdf),
        "ecart": decimal(&anomalie.ecart),
        "nrt": anomalie.nrt,
        "detail": anomalie.detail,
        "date_operation": anomalie.date_operation,
    })
}

/// Document de lecture d'un classeur SYGMA dont les octets sont donnés.
pub fn document_sygma(octets: &[u8], fichier: &str) -> Value {
    match parse_xls(octets, fichier) {
        // Lignes et anomalies sont déplacées dans le document, jamais recopiées : voir `objet`
        Ok((lignes, anomalies)) => objet([
            ("etat", json!("lu")),
            ("lignes", Value::Array(lignes.iter().map(ligne_sygma).collect())),
            ("anomalies", Value::Array(anomalies.iter().map(anomalie_de_lecture).collect())),
        ]),
        Err(erreur @ ErreurXls::Illisible { .. }) => rejet("illisible", &erreur.to_string()),
        Err(erreur @ ErreurXls::OperationIndetectable { .. }) => rejet("operation", &erreur.to_string()),
    }
}

/// Ligne attendue sous les seuls champs du modèle canonique, ceux que le rapprochement relit.
fn ligne_attendue(lue: &LigneXls) -> Value {
    json!({
        "code_titre": lue.code_titre,
        "date_reglement": lue.date_reglement,
        "montant_cash": lue.montant_cash.to_string(),
        "bic_svt": lue.bic_svt,
        "code_sygma_svt": lue.code_sygma_svt,
        "pays": lue.pays,
    })
}

/// Profil d'institution validé et correspondance de colonnes qu'il donne ; message de refus sinon.
pub fn profil_applicable(chemin: &Path) -> Result<(rc_rules::ProfilInstitution, Correspondance), String> {
    let nom = nom_du_fichier(chemin);
    let profil = rc_rules::charger_profil(chemin).map_err(|erreur| format!("profil '{nom}' refusé : {}", erreur.0))?;
    let paires = profil.colonnes_attendus.iter().map(|(canonique, source)| (canonique.as_str(), source.as_str()));
    let correspondance =
        Correspondance::nouvelle(paires).map_err(|cause| format!("profil '{nom}' refusé : {cause}"))?;
    Ok((profil, correspondance))
}

/// Identité d'un profil, écrite dans la lecture rangée : son empreinte entre ainsi dans celle du résultat, que la
/// ligne de journal de la lecture porte.
fn bloc_profil(profil: &rc_rules::ProfilInstitution) -> Value {
    json!({ "institution": profil.institution, "version": profil.version, "sha256": profil.sha256 })
}

/// Document de lecture d'attendus en CSV générique : même forme qu'un export SYGMA, sans anomalie de lecture (un
/// défaut rejette le fichier entier, motif `contenu`).
pub fn document_attendus(octets: &[u8], fichier: &str, correspondance: &Correspondance) -> Value {
    match lire_attendus_selon(octets, correspondance) {
        Ok(lignes) => objet([
            ("etat", json!("lu")),
            ("lignes", Value::Array(lignes.iter().map(ligne_attendue).collect())),
            ("anomalies", json!([])),
        ]),
        Err(erreur) => rejet("contenu", &format!("{} rejetés '{fichier}' : {erreur}", Format::Attendus.libelle())),
    }
}

/// Octets lus en tête de pièce pour en reconnaître le format.
const TETE_DE_PIECE: u64 = 4096;

/// Format d'une pièce reconnu à ses premiers octets, jamais à son extension : PDF, classeur (SYGMA) ou texte
/// (attendus CSV). Une image, un faux classeur HTML ou une pièce inconnue est refusé sous sa cause, comme une pièce
/// illisible.
pub fn format_reconnu(chemin: &Path) -> Result<Format, String> {
    exiger_fichier_ordinaire(chemin)?;
    let fichier = nom_du_fichier(chemin);
    let mut tete = Vec::new();
    std::fs::File::open(chemin)
        .and_then(|ouvert| ouvert.take(TETE_DE_PIECE).read_to_end(&mut tete))
        .map_err(|erreur| format!("pièce '{fichier}' illisible : {erreur}"))?;
    let reconnue = signature(&tete);
    if let Some(rejet) = rejet_sans_connecteur(reconnue, &fichier) {
        return Err(format!("{} (motif {})", rejet.message, rejet.motif));
    }
    match reconnue {
        Signature::Pdf => Ok(Format::Pdf),
        Signature::ClasseurOle | Signature::ClasseurZip => Ok(Format::Sygma),
        Signature::Texte => Ok(Format::Attendus),
        Signature::Image(_) | Signature::Html | Signature::Inconnue => {
            Err(format!("pièce '{fichier}' : aucun connecteur pour cette pièce"))
        }
    }
}

/// Lit le fichier et rend son document de lecture, avec l'empreinte des octets lus (`sha256_lu`) que le processus
/// appelant compare à la sienne ; un fichier que le système ne laisse pas lire est un rejet.
pub fn lire(format: Format, chemin: &Path, profil: Option<&Path>) -> Value {
    let fichier = nom_du_fichier(chemin);
    let profil = match profil.map(profil_applicable).transpose() {
        Ok(profil) => profil,
        Err(cause) => return rejet("profil", &cause),
    };
    match std::fs::read(chemin) {
        Ok(octets) => {
            let mut document = match format {
                Format::Pdf => document_de_lecture(&octets, &fichier),
                Format::Sygma => document_sygma(&octets, &fichier),
                Format::Attendus => {
                    let defaut = Correspondance::default();
                    let correspondance = profil.as_ref().map_or(&defaut, |(_, correspondance)| correspondance);
                    document_attendus(&octets, &fichier, correspondance)
                }
            };
            document["sha256_lu"] = Value::from(rc_rules::sha256_hex(&octets));
            if let Some((profil, _)) = &profil {
                document["profil"] = bloc_profil(profil);
            }
            document
        }
        Err(erreur) => {
            rejet("illisible", &format!("{} rejeté '{fichier}' : lecture impossible ({erreur})", format.libelle()))
        }
    }
}
