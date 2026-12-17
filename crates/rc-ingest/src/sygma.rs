//! Lecteur des exports SYGMA (MATU, AUCTSETTS, INTRPAY), portage de `services/xls_parser.py`.
//!
//! - Les lignes au statut Traité sont rendues ; tout autre statut donne une anomalie `ERREUR_STATUS`.
//! - Une ligne dont une cellule contient `SUBTOTAL` est ignorée, comme une ligne sans code titre.
//! - Un montant illisible, absent ou au-delà du plafond de lecture donne une anomalie `MONTANT_ILLISIBLE` ; la
//!   ligne n'est jamais traitée avec 0 (C5).
//! - Le sens de l'opération choisit les colonnes de la SVT : créditeur pour MATU et INTRPAY, débiteur sinon.

use std::fmt;

use rc_core::domaine::{types, Anomalie, LigneXls};
use rust_decimal::Decimal;

use crate::cellule::Cellule;
use crate::montant::{illisible, montant_cellule, MontantRefuse};
use crate::tableau::Tableau;

/// Statuts acceptés, comparés en minuscules.
const STATUTS_TRAITES: [&str; 4] = ["traité", "traite", "traités", "traites"];
/// Longueur d'un code titre complet : pays (2), type (2), numéro (8).
const LONGUEUR_CODE_TITRE: usize = 12;

/// Le classeur ne peut pas être traité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurXls {
    /// Fichier illisible comme classeur.
    Illisible {
        /// Nom du fichier.
        fichier: String,
        /// Cause rendue par le lecteur.
        cause: String,
    },
    /// Aucune colonne de code opération reconnue, ou aucune valeur MATU, AUCTSETTS, AUCSETT ou INTRPAY.
    OperationIndetectable {
        /// Nom du fichier.
        fichier: String,
    },
}

impl fmt::Display for ErreurXls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Illisible { fichier, cause } => write!(f, "Impossible de lire le fichier XLS '{fichier}': {cause}"),
            Self::OperationIndetectable { fichier } => write!(f, "Type d'opération non détectable dans '{fichier}'"),
        }
    }
}

impl std::error::Error for ErreurXls {}

/// Code titre décodé : `[PAYS 2c][TYPE 2c][NUMÉRO 8c]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeTitre {
    /// Pays, ou `??` si le code est trop court.
    pub pays: String,
    /// `BTA` (chiffre 1), `OTA` (chiffre 2) ou `??`.
    pub famille: String,
    /// Second caractère du type, ou `?`.
    pub serie: String,
    /// Les deux caractères du type (noms de feuilles), absents si le code est trop court.
    pub type_code: Option<String>,
    /// Numéro d'émission sans zéros de tête, ou le code entier s'il est trop court.
    pub num_emission: String,
}

/// Décode un code titre ; un code de moins de 12 caractères rend des valeurs inconnues.
pub fn decode_code_titre(code: &str) -> CodeTitre {
    let code = code.trim();
    let caracteres: Vec<char> = code.chars().collect();
    if caracteres.len() < LONGUEUR_CODE_TITRE {
        return CodeTitre {
            pays: "??".to_owned(),
            famille: "??".to_owned(),
            serie: "?".to_owned(),
            type_code: None,
            num_emission: code.to_owned(),
        };
    }
    let tranche = |debut: usize, fin: usize| caracteres[debut..fin].iter().collect::<String>();
    let num_brut = tranche(4, LONGUEUR_CODE_TITRE);
    let num_emission = if num_brut.bytes().all(|b| b.is_ascii_digit()) {
        let sans_zeros = num_brut.trim_start_matches('0');
        if sans_zeros.is_empty() {
            "0".to_owned()
        } else {
            sans_zeros.to_owned()
        }
    } else {
        num_brut
    };
    let famille = match caracteres[2] {
        '1' => "BTA",
        '2' => "OTA",
        _ => "??",
    };
    CodeTitre {
        pays: tranche(0, 2),
        famille: famille.to_owned(),
        serie: caracteres[3].to_string(),
        type_code: Some(tranche(2, 4)),
        num_emission,
    }
}

/// Code SYGMA d'une cellule : vide pour une valeur manquante, `.0` parasite d'un nombre Excel retiré.
pub fn clean_code_sygma(cellule: &Cellule) -> String {
    if cellule.est_vide() {
        return String::new();
    }
    let texte = cellule.texte_py();
    let s = texte.trim();
    match s.strip_suffix(".0") {
        Some(tete) if !tete.is_empty() && tete.bytes().all(|b| b.is_ascii_digit()) => tete.to_owned(),
        _ => s.to_owned(),
    }
}

/// Ligne SYGMA au statut Traité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneSygma {
    /// Code du titre.
    pub code_titre: String,
    /// Quantité de titres.
    pub qty_titre: Decimal,
    /// Date de règlement `JJ/MM/AAAA`, ou le texte de la cellule.
    pub date_reglement: String,
    /// Valeur.
    pub value: Decimal,
    /// Montant cash, obligatoire.
    pub montant_cash: Decimal,
    /// BIC de la SVT.
    pub bic_svt: String,
    /// Code SYGMA de la SVT.
    pub code_sygma_svt: String,
    /// Statut tel que lu.
    pub status: String,
    /// Opération du fichier : `MATU`, `AUCTSETTS` ou `INTRPAY`.
    pub code_operation: String,
    /// Horodatage `JJ/MM/AAAA HH:MM:SS`, ou le texte de la cellule.
    pub m_date: String,
    /// Pays du code titre.
    pub pays: String,
    /// Famille du titre.
    pub famille: String,
    /// Série du titre.
    pub serie: String,
    /// Numéro d'émission.
    pub num_emission: String,
}

impl LigneSygma {
    /// Ligne réduite aux champs du rapprochement (`rc-core`).
    pub fn ligne_xls(&self) -> LigneXls {
        LigneXls {
            code_titre: self.code_titre.clone(),
            date_reglement: self.date_reglement.clone(),
            montant_cash: self.montant_cash,
            bic_svt: self.bic_svt.clone(),
            code_sygma_svt: self.code_sygma_svt.clone(),
            pays: self.pays.clone(),
        }
    }
}

/// Première colonne dont le nom contient un des candidats, candidats essayés dans l'ordre ; sans casse.
fn trouver_colonne(tableau: &Tableau, candidats: &[&str]) -> Option<usize> {
    candidats.iter().find_map(|candidat| {
        let cherche = candidat.to_lowercase();
        tableau.colonnes.iter().position(|c| c.to_lowercase().contains(&cherche))
    })
}

/// Opération du fichier, depuis la première colonne dont le nom contient `code` et `op`.
fn detecter_operation(tableau: &Tableau, lignes: &[usize]) -> Option<&'static str> {
    let colonne = tableau.colonnes.iter().position(|c| {
        let nom = c.to_lowercase();
        nom.contains("code") && nom.contains("op")
    })?;
    lignes.iter().map(|l| tableau.cellule(*l, colonne)).filter(|c| !c.est_vide()).find_map(|c| {
        match c.texte_py().trim().to_uppercase().as_str() {
            "MATU" => Some("MATU"),
            "AUCTSETTS" | "AUCSETT" => Some("AUCTSETTS"),
            "INTRPAY" => Some("INTRPAY"),
            _ => None,
        }
    })
}

/// Colonnes utiles d'un export SYGMA.
struct Colonnes {
    status: Option<usize>,
    code_titre: Option<usize>,
    qty: Option<usize>,
    date: Option<usize>,
    value: Option<usize>,
    montant_cash: Option<usize>,
    m_date: Option<usize>,
    bic_svt: Option<usize>,
    compte_svt: Option<usize>,
}

impl Colonnes {
    fn reperer(tableau: &Tableau, operation: &str) -> Self {
        let trouver = |candidats: &[&str]| trouver_colonne(tableau, candidats);
        let crediteur = matches!(operation, "MATU" | "INTRPAY");
        Self {
            status: trouver(&["STATUS", "Statut"]),
            code_titre: trouver(&["Code du titre", "Code titre"]),
            qty: trouver(&["Qté Titre", "Qte Titre", "Qty"]),
            date: trouver(&["Date Règlement", "Date Reglement", "Date"]),
            value: trouver(&["VALUE", "Valeur"]),
            montant_cash: trouver(&["Montant Cash", "MontantCash"]),
            m_date: trouver(&["M_DATE", "M DATE"]),
            bic_svt: if crediteur {
                trouver(&["Créditeur Cash", "Crediteur Cash"])
            } else {
                trouver(&["Débiteur Cash", "Debiteur Cash"])
            },
            compte_svt: if crediteur {
                trouver(&["Cpt cash Crédit", "Cpt Cash Credit"])
            } else {
                trouver(&["Cpt Cash Débit", "Cpt Cash Debit"])
            },
        }
    }
}

/// Texte d'une cellule de date : format donné pour une date, sinon le texte de la cellule ; vide si la colonne
/// manque ou si la valeur est fausse au sens de la référence.
fn texte_date(cellule: Option<&Cellule>, format: &str) -> String {
    match cellule {
        None => String::new(),
        Some(Cellule::DateHeure(d)) => d.format(format).to_string(),
        Some(c) if c.vraie_py() => c.texte_py().trim().to_owned(),
        Some(_) => String::new(),
    }
}

/// Détail de l'anomalie `MONTANT_ILLISIBLE` d'une ligne ; le motif est celui de tous les lecteurs.
fn detail_montant(refus: &MontantRefuse, code_titre: &str) -> String {
    format!("Ligne non traitée : {} pour le titre {code_titre}", refus.motif())
}

/// Lit une ligne de données : `None` si elle est ignorée, sinon la ligne ou son anomalie.
fn lire_ligne(
    tableau: &Tableau,
    index: usize,
    col: &Colonnes,
    operation: &str,
) -> Option<Result<LigneSygma, Anomalie>> {
    let cellule = |colonne: Option<usize>| colonne.map(|c| tableau.cellule(index, c));
    let texte = |colonne: Option<usize>| cellule(colonne).map_or(String::new(), |c| c.texte_py().trim().to_owned());
    let status = texte(col.status);
    let code_titre = texte(col.code_titre);
    if matches!(code_titre.as_str(), "" | "nan" | "None") {
        return None;
    }
    let code_svt = cellule(col.compte_svt).map(clean_code_sygma);

    if !STATUTS_TRAITES.contains(&status.to_lowercase().as_str()) {
        return Some(Err(Anomalie {
            code_titre: Some(code_titre.clone()),
            code_svt,
            bic_svt: cellule(col.bic_svt).map(Cellule::texte_py),
            montant_xls: cellule(col.montant_cash).and_then(|c| montant_cellule(c, false).ok()),
            ..Anomalie::nouvelle(
                types::ERREUR_STATUS,
                format!("Ligne ignorée \u{2014} STATUS='{status}' pour le titre {code_titre}"),
            )
        }));
    }

    let optionnel = |colonne: Option<usize>| cellule(colonne).map_or(Ok(Decimal::ZERO), |c| montant_cellule(c, false));
    let montants = optionnel(col.qty).and_then(|qty| {
        let value = optionnel(col.value)?;
        let cash = match cellule(col.montant_cash) {
            Some(c) => montant_cellule(c, true)?,
            None => return Err(illisible("colonne Montant Cash absente")),
        };
        Ok((qty, value, cash))
    });
    let (qty_titre, value, montant_cash) = match montants {
        Ok(m) => m,
        Err(refus) => {
            return Some(Err(Anomalie {
                code_titre: Some(code_titre.clone()),
                code_svt,
                ..Anomalie::nouvelle(types::MONTANT_ILLISIBLE, detail_montant(&refus, &code_titre))
            }));
        }
    };
    let decode = decode_code_titre(&code_titre);
    Some(Ok(LigneSygma {
        qty_titre,
        date_reglement: texte_date(cellule(col.date), "%d/%m/%Y"),
        value,
        montant_cash,
        bic_svt: texte(col.bic_svt),
        code_sygma_svt: code_svt.unwrap_or_default(),
        status,
        code_operation: operation.to_owned(),
        m_date: texte_date(cellule(col.m_date), "%d/%m/%Y %H:%M:%S"),
        pays: decode.pays,
        famille: decode.famille,
        serie: decode.serie,
        num_emission: decode.num_emission,
        code_titre,
    }))
}

/// Lit un tableau SYGMA : lignes au statut Traité et anomalies, dans l'ordre du fichier.
pub fn parse_tableau(tableau: &Tableau, fichier: &str) -> Result<(Vec<LigneSygma>, Vec<Anomalie>), ErreurXls> {
    let gardees: Vec<usize> = (0..tableau.lignes.len())
        .filter(|l| !tableau.lignes[*l].iter().any(|c| c.texte_py().to_lowercase().contains("subtotal")))
        .collect();
    let Some(operation) = detecter_operation(tableau, &gardees) else {
        return Err(ErreurXls::OperationIndetectable { fichier: fichier.to_owned() });
    };
    let colonnes = Colonnes::reperer(tableau, operation);
    let mut lignes = Vec::new();
    let mut anomalies = Vec::new();
    for resultat in gardees.iter().filter_map(|l| lire_ligne(tableau, *l, &colonnes, operation)) {
        match resultat {
            Ok(ligne) => lignes.push(ligne),
            Err(anomalie) => anomalies.push(anomalie),
        }
    }
    Ok((lignes, anomalies))
}

/// Lit un classeur SYGMA (xls, xlsx, xlsb ou ods).
pub fn parse_xls(octets: &[u8], fichier: &str) -> Result<(Vec<LigneSygma>, Vec<Anomalie>), ErreurXls> {
    let tableau =
        Tableau::depuis_octets(octets).map_err(|cause| ErreurXls::Illisible { fichier: fichier.to_owned(), cause })?;
    parse_tableau(&tableau, fichier)
}

/// Lignes d'un code titre : (code titre, lignes).
pub type LignesParTitre = (String, Vec<LigneSygma>);
/// Titres d'un pays : (pays, titres).
pub type TitresParPays = (String, Vec<LignesParTitre>);

/// Lignes groupées par pays puis par code titre, dans l'ordre de première apparition.
pub fn group_lignes(lignes: &[LigneSygma]) -> Vec<TitresParPays> {
    let mut groupes: Vec<TitresParPays> = Vec::new();
    for ligne in lignes {
        let pays = match groupes.iter().position(|(p, _)| *p == ligne.pays) {
            Some(i) => i,
            None => {
                groupes.push((ligne.pays.clone(), Vec::new()));
                groupes.len() - 1
            }
        };
        let titres = &mut groupes[pays].1;
        match titres.iter_mut().find(|(c, _)| *c == ligne.code_titre) {
            Some((_, liste)) => liste.push(ligne.clone()),
            None => titres.push((ligne.code_titre.clone(), vec![ligne.clone()])),
        }
    }
    groupes
}
