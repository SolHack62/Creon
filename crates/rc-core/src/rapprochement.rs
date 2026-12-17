//! Rapprochement XLS et relevé PDF, règle R1 compte + montant (C4), portage de `services/reconciliation.py`.
//!
//! - La transaction du même compte, au NRT non consommé, dont un côté non nul est dans la tolérance et le
//!   plus proche du montant attendu, est retenue ; à écart égal, l'ordre du relevé décide, puis le débit.
//! - Un côté à zéro n'est jamais rapproché ; une transaction au montant illisible non plus (C5).
//! - Un compte absent du relevé n'est jamais remplacé par le code XLS : le relevé fait foi.
//! - Un NRT n'est consommé qu'une fois sur l'ensemble des lignes d'un traitement.
//! - Chaque rapprochement garde le montant du relevé, l'écart signé exact, la règle et la tolérance ; un échec
//!   donne `NON_RECONCILIE` avec l'écart le plus proche trouvé sur le même compte.
//!
//! La tolérance vient du jeu de règles versionné (`tolerance_r1`), passée par l'appelant : aucune valeur ici.
//! L'enrichissement des comptes par le référentiel SVT (passe 0) relève de l'appelant, avant ce module.

use std::collections::{BTreeSet, HashMap, HashSet};

use rust_decimal::Decimal;

use crate::domaine::{types, Anomalie, LigneXls, Sens, TransactionPdf};
use crate::montant::{fmt_affichage_xaf, fmt_montant, motif_hors_plafond, motif_illisible};
use crate::texte::{repr_liste_py, repr_py};

/// Règle de rapprochement : compte SYGMA identique et montant dans la tolérance du jeu de règles.
pub const REGLE_R1: &str = "R1_COMPTE_MONTANT";
/// NRT affiché pour une ligne non rapprochée.
pub const NRT_INCONNU: &str = "INCONNU";
/// Source de résolution supposée quand elle n'est pas renseignée.
const SOURCE_NON_RESOLU: &str = "non_resolu";
/// Source d'un compte lu sur le relevé et absent du référentiel SVT.
const SOURCE_PDF_HORS_REFERENTIEL: &str = "pdf_direct_nr";
/// Deux premiers chiffres des comptes de SVT ; tout autre compte du relevé est un code interne, écarté.
const PREFIXES_SVT: [&str; 6] = ["81", "82", "83", "84", "85", "86"];
/// Nombre maximal de comptes cités dans un diagnostic.
const COMPTES_CITES_MAX: usize = 8;

/// Côté retenu d'une transaction : sens, montant du relevé, écart signé (relevé moins attendu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cote {
    /// Colonne retenue.
    pub sens: Sens,
    /// Montant du relevé sur ce côté.
    pub montant_pdf: Decimal,
    /// `montant_pdf - montant attendu`.
    pub ecart: Decimal,
}

/// Rapprochement enregistré d'une ligne (C4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rapprochement {
    /// NRT consommé.
    pub nrt: String,
    /// Côté retenu, montant du relevé et écart signé.
    pub cote: Cote,
    /// Règle appliquée.
    pub regle: &'static str,
    /// Tolérance appliquée (XAF).
    pub tolerance: Decimal,
}

/// Ligne XLS avec le résultat de son rapprochement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LigneRapprochee {
    /// Ligne d'origine, inchangée.
    pub ligne: LigneXls,
    /// Rapprochement, ou `None` si la ligne n'est pas rapprochée.
    pub rapprochement: Option<Rapprochement>,
}

impl LigneRapprochee {
    /// `true` si la ligne est rapprochée.
    pub fn reconcilie(&self) -> bool {
        self.rapprochement.is_some()
    }

    /// NRT consommé, ou `INCONNU`.
    pub fn nrt(&self) -> &str {
        self.rapprochement.as_ref().map_or(NRT_INCONNU, |r| r.nrt.as_str())
    }
}

/// Résultat du rapprochement d'une ligne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultatLigne {
    /// Ligne et rapprochement éventuel.
    pub ligne: LigneRapprochee,
    /// Anomalie si la ligne n'est pas rapprochée.
    pub anomalie: Option<Anomalie>,
}

/// Compteurs d'écarts des lignes rapprochées.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resume {
    /// Rapprochements à écart nul.
    pub nb_rapproches_exacts: usize,
    /// Rapprochements à écart non nul dans la tolérance.
    pub nb_rapproches_dans_tolerance: usize,
    /// Somme des écarts absolus.
    pub somme_ecarts_absolus: Decimal,
    /// Tolérance appliquée.
    pub tolerance: Decimal,
    /// Règle appliquée.
    pub regle: &'static str,
}

/// Normalise un code SYGMA : blancs retirés, zéros de tête supprimés pour un code numérique.
pub fn norm_compte(code: &str) -> String {
    compte_normalise(code).to_owned()
}

/// Même normalisation que [`norm_compte`], sans allocation : une tranche du code reçu, ou la constante `0` pour un
/// code fait de zéros. C'est la forme des comparaisons du rapprochement, faites pour chaque couple ligne-transaction.
pub fn compte_normalise(code: &str) -> &str {
    let s = code.trim();
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        let sans_zeros = s.trim_start_matches('0');
        return if sans_zeros.is_empty() { "0" } else { sans_zeros };
    }
    s
}

/// Avec un référentiel, voir [`crate::svt::enrichir_avec_referentiel`].
///
/// Enrichissement d'une transaction du relevé quand aucun référentiel SVT n'est disponible : c'est ce que fait la
/// référence (`enrichir_transactions`) avec un référentiel vide. Un compte lu sur le relevé et commençant par 81 à
/// 86 est gardé tel quel, source `pdf_direct_nr` ; tout autre compte est un code interne, effacé ; sans compte, la
/// résolution par BIC ou par libellé ne trouve rien : source `non_resolu`. Une transaction déjà résolue est
/// rendue inchangée.
pub fn enrichir_sans_referentiel(tx: &TransactionPdf) -> TransactionPdf {
    if tx.source_resolution.as_deref().is_some_and(|source| !source.is_empty() && source != SOURCE_NON_RESOLU) {
        return tx.clone();
    }
    let compte = compte_normalise(&tx.compte_contrepartie);
    if PREFIXES_SVT.iter().any(|prefixe| compte.starts_with(prefixe)) {
        return TransactionPdf { source_resolution: Some(SOURCE_PDF_HORS_REFERENTIEL.to_owned()), ..tx.clone() };
    }
    TransactionPdf {
        compte_contrepartie: String::new(),
        source_resolution: Some(SOURCE_NON_RESOLU.to_owned()),
        ..tx.clone()
    }
}

fn cotes(tx: &TransactionPdf) -> [(Sens, Decimal); 2] {
    [(Sens::Debit, tx.montant_debit), (Sens::Credit, tx.montant_credit)]
}

/// Côté non nul le plus proche de la cible dans la tolérance ; `None` hors tolérance ou montant refusé.
/// À écart égal en valeur absolue, le débit est retenu.
pub fn ecart_tx(tx: &TransactionPdf, cible: Decimal, tolerance: Decimal) -> Option<Cote> {
    if tx.montant_refuse() {
        return None;
    }
    let mut meilleur: Option<Cote> = None;
    for (sens, montant) in cotes(tx) {
        if montant.is_zero() {
            continue;
        }
        let ecart = montant - cible;
        let plus_proche = meilleur.is_none_or(|m| ecart.abs() < m.ecart.abs());
        if ecart.abs() <= tolerance && plus_proche {
            meilleur = Some(Cote { sens, montant_pdf: montant, ecart });
        }
    }
    meilleur
}

/// Côté le plus proche de la cible, sans limite de tolérance (diagnostic). Les côtés nuls sont écartés
/// sauf si les deux le sont ; à écart égal, le débit est retenu.
pub fn ecart_le_plus_proche(tx: &TransactionPdf, cible: Decimal) -> Cote {
    let tous = cotes(tx);
    let non_nuls: Vec<(Sens, Decimal)> = tous.iter().copied().filter(|(_, m)| !m.is_zero()).collect();
    let candidats = if non_nuls.is_empty() { tous.to_vec() } else { non_nuls };
    let mut retenu = candidats[0];
    for c in &candidats[1..] {
        if (c.1 - cible).abs() < (retenu.1 - cible).abs() {
            retenu = *c;
        }
    }
    Cote { sens: retenu.0, montant_pdf: retenu.1, ecart: retenu.1 - cible }
}

/// Montant d'une transaction sans ligne XLS : le côté le plus grand en valeur absolue (débit à égalité).
pub fn montant_orphelin(tx: &TransactionPdf) -> Decimal {
    if tx.montant_credit.abs() > tx.montant_debit.abs() {
        tx.montant_credit
    } else {
        tx.montant_debit
    }
}

fn est_non_resolu(tx: &TransactionPdf) -> bool {
    tx.compte_contrepartie.trim().is_empty()
        || tx.source_resolution.as_deref().unwrap_or(SOURCE_NON_RESOLU) == SOURCE_NON_RESOLU
}

fn pdf_manquant(ligne: &LigneXls) -> Anomalie {
    Anomalie {
        code_titre: Some(ligne.code_titre.clone()),
        code_svt: Some(ligne.code_sygma_svt.clone()),
        bic_svt: Some(ligne.bic_svt.clone()),
        montant_xls: Some(ligne.montant_cash),
        date_operation: Some(ligne.date_reglement.clone()),
        ..Anomalie::nouvelle(
            types::PDF_MANQUANT,
            format!(
                "Aucun PDF enfant en base pour {pays} / {date}. Charger le PDF 4001 du {pays} via la page Gestion des PDF.",
                pays = ligne.pays,
                date = ligne.date_reglement,
            ),
        )
    }
}

/// Rapproche une ligne. `transactions` vaut `None` si aucun PDF enfant n'existe pour son pays et sa date ;
/// `nrts_utilises` contient les NRT déjà consommés par les lignes précédentes du traitement.
pub fn reconcilier_ligne(
    ligne: &LigneXls,
    transactions: Option<&[TransactionPdf]>,
    nrts_utilises: &HashSet<String>,
    tolerance: Decimal,
) -> ResultatLigne {
    let compte_cible = compte_normalise(&ligne.code_sygma_svt);
    let du_compte = |transactions: &[TransactionPdf]| -> Vec<usize> {
        (0..transactions.len())
            .filter(|&rang| compte_normalise(&transactions[rang].compte_contrepartie) == compte_cible)
            .collect()
    };
    match transactions {
        Some(transactions) => {
            let rangs = du_compte(transactions);
            let cites = comptes_cites(transactions.iter().map(|tx| compte_normalise(&tx.compte_contrepartie)));
            let voisinage = Voisinage { du_compte: &rangs, comptes_cites: &cites };
            rapprocher_parmi(ligne, transactions, &voisinage, nrts_utilises, tolerance)
        }
        None => ResultatLigne {
            ligne: LigneRapprochee { ligne: ligne.clone(), rapprochement: None },
            anomalie: Some(pdf_manquant(ligne)),
        },
    }
}

/// Rapproche une ligne parmi les transactions de son jour, dont `du_compte` donne les rangs de celles de son compte,
/// dans l'ordre du relevé.
fn rapprocher_parmi(
    ligne: &LigneXls,
    transactions: &[TransactionPdf],
    voisinage: &Voisinage<'_>,
    nrts_utilises: &HashSet<String>,
    tolerance: Decimal,
) -> ResultatLigne {
    let compte_cible = compte_normalise(&ligne.code_sygma_svt);
    let cible = ligne.montant_cash;

    // Passe 1 : compte identique, NRT disponible, montant dans la tolérance ; le plus proche, puis le premier
    let mut retenu: Option<(&TransactionPdf, Cote)> = None;
    for tx in voisinage.du_compte.iter().map(|&rang| &transactions[rang]) {
        if nrts_utilises.contains(&tx.nrt) {
            continue;
        }
        if let Some(cote) = ecart_tx(tx, cible, tolerance) {
            if retenu.is_none_or(|(_, r)| cote.ecart.abs() < r.ecart.abs()) {
                retenu = Some((tx, cote));
            }
        }
    }
    if let Some((tx, cote)) = retenu {
        let rapprochement = Rapprochement { nrt: tx.nrt.clone(), cote, regle: REGLE_R1, tolerance };
        return ResultatLigne {
            ligne: LigneRapprochee { ligne: ligne.clone(), rapprochement: Some(rapprochement) },
            anomalie: None,
        };
    }
    ResultatLigne {
        ligne: LigneRapprochee { ligne: ligne.clone(), rapprochement: None },
        anomalie: Some(non_reconcilie(ligne, transactions, voisinage, nrts_utilises, tolerance, compte_cible)),
    }
}

/// Index d'un jour : rangs des transactions par compte normalisé, chacun dans l'ordre du relevé, et comptes cités.
struct IndexDuJour<'t> {
    par_compte: HashMap<&'t str, Vec<usize>>,
    comptes_cites: String,
}

impl<'t> IndexDuJour<'t> {
    fn nouveau(transactions: &'t [TransactionPdf]) -> Self {
        let mut par_compte: HashMap<&'t str, Vec<usize>> = HashMap::new();
        for (rang, tx) in transactions.iter().enumerate() {
            par_compte.entry(compte_normalise(&tx.compte_contrepartie)).or_default().push(rang);
        }
        let comptes_cites = comptes_cites(par_compte.keys().copied());
        Self { par_compte, comptes_cites }
    }

    fn voisinage(&self, compte_cible: &str) -> Voisinage<'_> {
        let du_compte = self.par_compte.get(compte_cible).map_or(&[][..], Vec::as_slice);
        Voisinage { du_compte, comptes_cites: &self.comptes_cites }
    }
}

fn diagnostic_candidats_montant(
    transactions: &[TransactionPdf],
    nrts_utilises: &HashSet<String>,
    cible: Decimal,
    tolerance: Decimal,
    compte_cible: &str,
) -> String {
    let candidats: Vec<&TransactionPdf> = transactions
        .iter()
        .filter(|tx| ecart_tx(tx, cible, tolerance).is_some() && !nrts_utilises.contains(&tx.nrt))
        .collect();
    let nb_sans_compte = candidats.iter().filter(|tx| est_non_resolu(tx)).count();
    let comptes: Vec<String> =
        candidats.iter().filter(|tx| !est_non_resolu(tx)).map(|tx| norm_compte(&tx.compte_contrepartie)).collect();
    if nb_sans_compte > 0 {
        format!(
            " {nb_sans_compte} tx PDF avec ce montant ont un compte vide \u{2014} compléter le référentiel SVT et refaire le matching PDF."
        )
    } else if !comptes.is_empty() {
        format!(
            " Candidats par montant trouvés avec comptes PDF {} \u{2260} compte XLS '{compte_cible}'.",
            repr_liste_py(&comptes)
        )
    } else {
        String::new()
    }
}

/// Écart le plus proche sur le même compte, NRT non consommé et montant lisible, même hors tolérance.
fn plus_proche<'a>(
    du_compte: impl Iterator<Item = &'a TransactionPdf>,
    nrts_utilises: &HashSet<String>,
    cible: Decimal,
) -> Option<(&'a str, Cote)> {
    let mut proche: Option<(&str, Cote)> = None;
    for tx in du_compte {
        if nrts_utilises.contains(&tx.nrt) || tx.montant_refuse() {
            continue;
        }
        let cote = ecart_le_plus_proche(tx, cible);
        if proche.is_none_or(|(_, p)| cote.ecart.abs() < p.ecart.abs()) {
            proche = Some((tx.nrt.as_str(), cote));
        }
    }
    proche
}

/// Comptes disponibles d'un jour, tels que le détail d'une ligne non rapprochée les cite : comptes normalisés non
/// vides, triés, au plus [`COMPTES_CITES_MAX`] ; `aucun` s'il n'y en a pas.
fn comptes_cites<'t>(comptes: impl Iterator<Item = &'t str>) -> String {
    let cites: Vec<&str> =
        comptes.filter(|c| !c.is_empty()).collect::<BTreeSet<&str>>().into_iter().take(COMPTES_CITES_MAX).collect();
    if cites.is_empty() {
        "aucun".to_owned()
    } else {
        cites.join(", ")
    }
}

/// Ce qu'un jour fournit au détail d'une ligne non rapprochée : rangs des transactions du compte de la ligne, dans
/// l'ordre du relevé, et comptes cités.
struct Voisinage<'v> {
    du_compte: &'v [usize],
    comptes_cites: &'v str,
}

fn non_reconcilie(
    ligne: &LigneXls,
    transactions: &[TransactionPdf],
    voisinage: &Voisinage<'_>,
    nrts_utilises: &HashSet<String>,
    tolerance: Decimal,
    compte_cible: &str,
) -> Anomalie {
    let cible = ligne.montant_cash;
    let du_compte = || voisinage.du_compte.iter().map(|&rang| &transactions[rang]);
    let mut extra = diagnostic_candidats_montant(transactions, nrts_utilises, cible, tolerance, compte_cible);

    let illisibles: Vec<&str> = du_compte().filter(|t| t.montant_refuse()).map(|t| t.nrt.as_str()).collect();
    if !illisibles.is_empty() {
        extra.push_str(&format!(
            " Transaction(s) du même compte au montant illisible dans le PDF : {}.",
            illisibles.join(", ")
        ));
    }
    let proche = plus_proche(du_compte(), nrts_utilises, cible);
    if let Some((nrt, cote)) = proche {
        let signe = if cote.ecart > Decimal::ZERO { "+" } else { "" };
        extra.push_str(&format!(
            " Écart le plus proche sur ce compte : {signe}{} XAF (NRT {nrt}), hors tolérance de {} XAF ({REGLE_R1}).",
            fmt_montant(cote.ecart),
            fmt_montant(tolerance),
        ));
    }
    let comptes_texte = voisinage.comptes_cites;
    let detail = format!(
        "Aucune transaction PDF \u{2014} Compte XLS='{compte_cible}' / Montant={} XAF / {} / {}. PDF: {} tx, comptes disponibles: [{comptes_texte}].{extra}",
        fmt_affichage_xaf(cible, "0"),
        ligne.pays,
        ligne.date_reglement,
        transactions.len(),
    );
    Anomalie {
        code_titre: Some(ligne.code_titre.clone()),
        code_svt: Some(ligne.code_sygma_svt.clone()),
        bic_svt: Some(ligne.bic_svt.clone()),
        montant_xls: Some(cible),
        montant_pdf: proche.map(|(_, c)| c.montant_pdf),
        ecart: proche.map(|(_, c)| c.ecart),
        nrt: proche.map(|(n, _)| n.to_owned()),
        date_operation: Some(ligne.date_reglement.clone()),
        ..Anomalie::nouvelle(types::NON_RECONCILIE, detail)
    }
}

/// Rapproche toutes les lignes avec un ensemble de NRT consommés partagé : un NRT n'est jamais attribué à
/// deux lignes. `store(pays, date)` rend les transactions du PDF enfant, ou `None` s'il manque.
pub fn reconcilier_toutes<'a, F>(
    lignes: &[LigneXls],
    store: F,
    tolerance: Decimal,
) -> (Vec<LigneRapprochee>, Vec<Anomalie>)
where
    F: Fn(&str, &str) -> Option<&'a [TransactionPdf]>,
{
    let mut nrts_utilises: HashSet<String> = HashSet::new();
    let mut resultats = Vec::with_capacity(lignes.len());
    let mut anomalies = Vec::new();
    // Index de chaque jour, construit à sa première ligne : la passe 1 ne parcourt plus que les transactions du
    // compte de la ligne. Un jour est désigné par l'adresse et la longueur de sa tranche, jamais déréférencées.
    let mut index: HashMap<(usize, usize), IndexDuJour<'a>> = HashMap::new();
    for ligne in lignes {
        let resultat = match store(&ligne.pays, &ligne.date_reglement) {
            Some(transactions) => {
                let jour = index
                    .entry((transactions.as_ptr() as usize, transactions.len()))
                    .or_insert_with(|| IndexDuJour::nouveau(transactions));
                let voisinage = jour.voisinage(compte_normalise(&ligne.code_sygma_svt));
                rapprocher_parmi(ligne, transactions, &voisinage, &nrts_utilises, tolerance)
            }
            None => reconcilier_ligne(ligne, None, &nrts_utilises, tolerance),
        };
        if let Some(r) = &resultat.ligne.rapprochement {
            nrts_utilises.insert(r.nrt.clone());
        }
        anomalies.extend(resultat.anomalie);
        resultats.push(resultat.ligne);
    }
    (resultats, anomalies)
}

/// Compteurs d'écarts des lignes rapprochées.
pub fn resume_rapprochements(lignes: &[LigneRapprochee], tolerance: Decimal) -> Resume {
    let ecarts: Vec<Decimal> = lignes.iter().filter_map(|l| l.rapprochement.as_ref()).map(|r| r.cote.ecart).collect();
    Resume {
        nb_rapproches_exacts: ecarts.iter().filter(|e| e.is_zero()).count(),
        nb_rapproches_dans_tolerance: ecarts.iter().filter(|e| !e.is_zero()).count(),
        somme_ecarts_absolus: ecarts.iter().map(|e| e.abs()).sum(),
        tolerance,
        regle: REGLE_R1,
    }
}

/// Motif des montants refusés d'une transaction, `None` si tous ses montants ont été lus. Mêmes motifs que
/// les autres lecteurs (`rc_core::montant`), textes d'origine rendus comme la référence (`repr()`).
fn motif_refus(tx: &TransactionPdf) -> Option<String> {
    let cites = |bruts: &[String]| bruts.iter().map(|b| repr_py(b)).collect::<Vec<String>>().join(", ");
    let illisibles = (!tx.montants_illisibles.is_empty()).then(|| motif_illisible(&cites(&tx.montants_illisibles)));
    let hors_plafond =
        (!tx.montants_hors_plafond.is_empty()).then(|| motif_hors_plafond(&cites(&tx.montants_hors_plafond)));
    let motifs: Vec<String> = illisibles.into_iter().chain(hors_plafond).collect();
    (!motifs.is_empty()).then(|| motifs.join(" et "))
}

/// Transactions du relevé sans ligne XLS (`ORPHELIN_PDF_IGNORE`) et transactions au montant refusé à la
/// lecture (`MONTANT_ILLISIBLE`), jamais rapprochées. `transactions` vide ou absent : aucune anomalie.
pub fn check_orphelins_pdf(
    pays: &str,
    date: &str,
    transactions: Option<&[TransactionPdf]>,
    lignes: &[LigneRapprochee],
) -> Vec<Anomalie> {
    let Some(transactions) = transactions else {
        return Vec::new();
    };
    let utilises: HashSet<&str> = lignes
        .iter()
        .filter_map(|l| l.rapprochement.as_ref())
        .map(|r| r.nrt.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    let non_vide = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    let mut anomalies = Vec::new();
    for tx in transactions {
        let nrt = tx.nrt.as_str();
        if let Some(motif) = motif_refus(tx) {
            anomalies.push(Anomalie {
                nrt: non_vide(nrt),
                code_svt: non_vide(&tx.compte_contrepartie),
                date_operation: Some(date.to_owned()),
                ..Anomalie::nouvelle(
                    types::MONTANT_ILLISIBLE,
                    format!(
                        "Transaction PDF NRT={nrt} ({pays} / {date}) : {motif} ; jamais rapprochée, totaux du PDF enfant incomplets. Vérifier le relevé source."
                    ),
                )
            });
            continue;
        }
        if nrt.is_empty() || utilises.contains(nrt) {
            continue;
        }
        let compte = if tx.compte_contrepartie.is_empty() { "\u{2014}" } else { tx.compte_contrepartie.as_str() };
        // La référence enrichit chaque transaction avant ce contrôle : une source absente y vaut non_resolu
        let source = tx.source_resolution.as_deref().unwrap_or(SOURCE_NON_RESOLU);
        anomalies.push(Anomalie {
            nrt: Some(nrt.to_owned()),
            code_svt: non_vide(&tx.compte_contrepartie),
            montant_pdf: Some(montant_orphelin(tx)),
            date_operation: Some(date.to_owned()),
            ..Anomalie::nouvelle(
                types::ORPHELIN_PDF_IGNORE,
                format!(
                    "Transaction PDF NRT={nrt} / Compte={compte} (source: {source}) ignorée \u{2014} aucune ligne XLS ne correspond à ce NRT pour {pays} / {date}. Transaction hors périmètre de l'opération traitée."
                ),
            )
        });
    }
    anomalies
}
