//! Référentiel SVT : portage de `services/svt_resolver.py` et de `enrichir_transactions` de la référence.
//!
//! Le référentiel est une liste ordonnée de fiches, lue une fois et jamais modifiée ici : l'ordre des fiches est
//! celui de leur source, et il départage les égalités comme l'ordre de la table le fait dans la référence.
//!
//! - [`controler_svt`] : code SVT d'une ligne de l'export (`resolve_svt`). Actif : rien ; à compléter : anomalie
//!   `SVT_INCOMPLET`, la ligne continue ; inactif : `SVT_INACTIF`, feuille bloquée ; absent : `SVT_INCONNU`,
//!   feuille bloquée. Un code hors des préfixes 81 à 86 n'est pas contrôlé.
//! - [`compte_depuis_libelle`] : compte d'une transaction sans code (`resolve_compte_from_libelle`), en quatre
//!   passes : BIC exact, code à quatre chiffres dans le libellé, sigle exact, mots-clés avec refus de choisir entre
//!   deux pays aux scores proches.
//! - [`enrichir_avec_referentiel`] : compte et source d'une transaction de relevé (`enrichir_transactions`).
//!
//! Écarts voulus avec la référence :
//! - pour un SVT absent, la référence crée une fiche « à compléter » dans sa table ; ici rien n'est créé, le
//!   référentiel ne change que par l'import d'une nouvelle version, et le texte de l'anomalie le dit ;
//! - un mot du nom complet dont la translittération est vide (par exemple `×` seul) arrête la référence sur une
//!   erreur ; ici il est ignoré dans le calcul des sigles ;
//! - le code à quatre chiffres d'un libellé est cherché en chiffres ASCII ; la référence accepte aussi les chiffres
//!   d'autres écritures, qu'aucun préfixe 81 à 86 ne peut porter ;
//! - la translittération suit la table d'Unicode de l'interpréteur de la référence (`svt_ascii`), figée.

use std::collections::{BTreeMap, BTreeSet};

use crate::domaine::{Anomalie, TransactionPdf};
use crate::rapprochement::norm_compte;
use crate::svt_ascii::TABLE;

/// Préfixes des codes SYGMA des SVT.
pub const PREFIXES_SVT: [&str; 6] = ["81", "82", "83", "84", "85", "86"];
/// Pays de la CEMAC.
pub const PAYS_CEMAC: [&str; 6] = ["CM", "TD", "CF", "CG", "GA", "GQ"];

/// Écart de score sous lequel deux candidats de pays différents sont ambigus.
const ECART_AMBIGU: i64 = 4;
/// Score minimum d'une correspondance par mots-clés.
const SCORE_MIN: i64 = 4;
/// Mots exclus du calcul des sigles.
const MOTS_VIDES_SIGLES: [&str; 22] = [
    "de", "du", "la", "le", "les", "des", "et", "en", "au", "aux", "d", "l", "s", "the", "of", "and", "for", "sa",
    "sarl", "sas", "spa", "ste",
];
/// Mots trop génériques pour le sigle alternatif.
const MOTS_GENERIQUES_SIGLES: [&str; 9] =
    ["bank", "banque", "credit", "societe", "union", "commercial", "standard", "international", "internationale"];
/// Mots sans poids dans un libellé.
const MOTS_VIDES_LIBELLE: [&str; 21] = [
    "de", "du", "la", "le", "les", "des", "et", "en", "au", "aux", "par", "sur", "pour", "dans", "avec", "une", "son",
    "sa", "ses", "bank", "banque",
];
/// Mots anglais sans poids dans un libellé.
const MOTS_VIDES_LIBELLE_ANGLAIS: [&str; 2] = ["the", "and"];
/// Mot d'un libellé qui désigne un pays, dans l'ordre de la référence.
const MOTS_DE_PAYS: [(&str, &str); 19] = [
    ("cameroun", "CM"),
    ("cameroon", "CM"),
    ("yaounde", "CM"),
    ("douala", "CM"),
    ("tchad", "TD"),
    ("chad", "TD"),
    ("ndjamena", "TD"),
    ("centrafrique", "CF"),
    ("centrafricaine", "CF"),
    ("rca", "CF"),
    ("bangui", "CF"),
    ("congo", "CG"),
    ("brazzaville", "CG"),
    ("gabon", "GA"),
    ("libreville", "GA"),
    ("guinee", "GQ"),
    ("equatoriale", "GQ"),
    ("malabo", "GQ"),
    ("bata", "GQ"),
];

/// Source : compte lu sur le relevé et présent au référentiel.
pub const SOURCE_PDF: &str = "pdf_direct";
/// Source : compte lu sur le relevé, absent du référentiel.
pub const SOURCE_PDF_HORS_REFERENTIEL: &str = "pdf_direct_nr";
/// Source : compte trouvé au référentiel, la transaction portant un BIC.
pub const SOURCE_BIC: &str = "db_bic";
/// Source : compte trouvé au référentiel par le libellé.
pub const SOURCE_LIBELLE: &str = "db_libelle";
/// Source : aucun compte.
pub const SOURCE_NON_RESOLU: &str = "non_resolu";

/// Statut d'une fiche SVT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Statut {
    /// Fiche complète et en service.
    Actif,
    /// Fiche retirée du service : bloque la feuille.
    Inactif,
    /// Fiche à compléter : signalée, sans bloquer.
    ACompleter,
}

impl Statut {
    /// Code texte de la référence.
    pub fn code(self) -> &'static str {
        match self {
            Self::Actif => "actif",
            Self::Inactif => "inactif",
            Self::ACompleter => "a_completer",
        }
    }

    /// Statut d'un code texte de la référence.
    pub fn depuis_code(code: &str) -> Option<Self> {
        [Self::Actif, Self::Inactif, Self::ACompleter].into_iter().find(|statut| statut.code() == code)
    }

    /// Vrai pour les statuts dont la fiche sert à trouver un compte.
    fn utilisable(self) -> bool {
        self != Self::Inactif
    }
}

/// Fiche d'un SVT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Svt {
    /// Code SYGMA, unique dans le référentiel.
    pub code_sygma: String,
    /// BIC, s'il est connu.
    pub bic: Option<String>,
    /// Nom complet.
    pub nom_complet: String,
    /// Nom court ou sigle d'usage, s'il est connu.
    pub nom_court: Option<String>,
    /// Ville ; vide pour une fiche à compléter.
    pub ville: String,
    /// Pays de la CEMAC, s'il est connu.
    pub pays: Option<String>,
    /// Statut.
    pub statut: Statut,
}

/// Référentiel SVT : fiches dans l'ordre de leur source, un code par fiche.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Referentiel {
    svts: Vec<Svt>,
}

impl Referentiel {
    /// Référentiel des fiches données, dans leur ordre. Un code vide ou donné deux fois est refusé.
    pub fn nouveau(svts: Vec<Svt>) -> Result<Self, String> {
        let mut vus = BTreeSet::new();
        for svt in &svts {
            if svt.code_sygma.is_empty() {
                return Err("fiche SVT sans code SYGMA".to_owned());
            }
            if !vus.insert(svt.code_sygma.as_str()) {
                return Err(format!("code SYGMA {} donné deux fois", svt.code_sygma));
            }
        }
        Ok(Self { svts })
    }

    /// Fiches, dans l'ordre de leur source.
    pub fn svts(&self) -> &[Svt] {
        &self.svts
    }

    /// Fiche du code donné, tel quel.
    pub fn trouver(&self, code_sygma: &str) -> Option<&Svt> {
        self.svts.iter().find(|svt| svt.code_sygma == code_sygma)
    }
}

/// Translittération de la référence (`_normalize`) : accents retirés, caractères sans équivalent ASCII retirés,
/// minuscules.
pub fn normaliser(texte: &str) -> String {
    let mut sortie = String::with_capacity(texte.len());
    for caractere in texte.chars() {
        if caractere.is_ascii() {
            sortie.push(caractere.to_ascii_lowercase());
        } else if let Some((_, garde)) =
            TABLE.binary_search_by_key(&caractere, |(connu, _)| *connu).ok().and_then(|rang| TABLE.get(rang))
        {
            sortie.push_str(&garde.to_ascii_lowercase());
        }
    }
    sortie
}

/// Suites les plus longues de caractères gardés par `garde`, d'au moins `minimum` caractères.
fn suites(texte: &str, garde: impl Fn(char) -> bool, minimum: usize) -> Vec<String> {
    texte
        .split(|caractere| !garde(caractere))
        .filter(|suite| suite.chars().count() >= minimum.max(1))
        .map(str::to_owned)
        .collect()
}

/// Vrai si le code commence par un préfixe de SVT.
fn prefixe_de_svt(code: &str) -> bool {
    PREFIXES_SVT.iter().any(|prefixe| code.starts_with(prefixe))
}

/// Mots significatifs d'un libellé (`_tokenize`) : trois caractères au moins, sans les mots vides.
fn mots_du_libelle(libelle: &str) -> Vec<String> {
    suites(&normaliser(libelle), |c| c.is_ascii_alphanumeric(), 3)
        .into_iter()
        .filter(|mot| {
            !MOTS_VIDES_LIBELLE.contains(&mot.as_str()) && !MOTS_VIDES_LIBELLE_ANGLAIS.contains(&mot.as_str())
        })
        .collect()
}

/// Sigles probables d'un nom complet (`_compute_sigles`) : initiales des mots hors articles, et initiales sans
/// les mots génériques si elles diffèrent ; deux caractères au moins.
pub fn sigles(nom_complet: &str) -> BTreeSet<String> {
    let nettoye: String =
        nom_complet.chars().map(|c| if matches!(c, '\'' | '`' | '-' | '/') { ' ' } else { c }).collect();
    let lettre = |c: char| c.is_ascii_alphabetic() || ('\u{c0}'..='\u{ff}').contains(&c);
    let mots: Vec<String> = suites(&nettoye, lettre, 1)
        .iter()
        .map(|mot| normaliser(mot))
        .filter(|mot| !MOTS_VIDES_SIGLES.contains(&mot.as_str()))
        .collect();
    let mut sigles = BTreeSet::new();
    if mots.len() < 2 {
        return sigles;
    }
    let initiales = |mots: &[&String]| mots.iter().filter_map(|mot| mot.chars().next()).collect::<String>();
    let complet = initiales(&mots.iter().collect::<Vec<_>>());
    let specifiques: Vec<&String> = mots.iter().filter(|mot| !MOTS_GENERIQUES_SIGLES.contains(&mot.as_str())).collect();
    if specifiques.len() >= 2 {
        let alternatif = initiales(&specifiques);
        if alternatif.len() >= 2 && alternatif != complet {
            sigles.insert(alternatif);
        }
    }
    if complet.len() >= 2 {
        sigles.insert(complet);
    }
    sigles
}

/// Sigles des fiches utilisables, chacun avec ses fiches dans l'ordre du référentiel (`_build_sigle_cache`).
fn sigles_des_fiches<'a>(fiches: &[&'a Svt]) -> BTreeMap<String, Vec<&'a Svt>> {
    let mut tous: BTreeMap<String, Vec<&'a Svt>> = BTreeMap::new();
    for fiche in fiches {
        let mut de_la_fiche = sigles(&fiche.nom_complet);
        if let Some(nom_court) = fiche.nom_court.as_deref().filter(|nom| !nom.is_empty()) {
            let court = normaliser(nom_court).trim().to_owned();
            if court.chars().count() >= 2 {
                de_la_fiche.insert(court);
            }
        }
        for sigle in de_la_fiche {
            tous.entry(sigle).or_default().push(fiche);
        }
    }
    tous
}

/// Mots de pays présents dans le libellé translittéré, dans l'ordre de la référence.
fn pays_du_libelle(libelle_norm: &str) -> impl Iterator<Item = &'static str> + '_ {
    MOTS_DE_PAYS.iter().filter(|(mot, _)| libelle_norm.contains(mot)).map(|(_, pays)| *pays)
}

/// Passe 3 : un mot du libellé est le sigle d'une seule fiche, ou d'une seule fiche du pays que le libellé nomme.
fn compte_par_sigle(libelle_norm: &str, sigles: &BTreeMap<String, Vec<&Svt>>) -> Option<String> {
    for mot in suites(libelle_norm, |c| c.is_ascii_alphanumeric(), 2) {
        let Some(candidats) = sigles.get(&mot) else { continue };
        if let [seul] = candidats.as_slice() {
            return Some(seul.code_sygma.clone());
        }
        for pays in pays_du_libelle(libelle_norm) {
            let du_pays: Vec<&&Svt> = candidats.iter().filter(|fiche| fiche.pays.as_deref() == Some(pays)).collect();
            if let [seul] = du_pays.as_slice() {
                return Some(seul.code_sygma.clone());
            }
        }
    }
    None
}

/// Score d'une fiche pour un libellé (`_score_svt`).
fn score(fiche: &Svt, mots: &[String], libelle_norm: &str) -> i64 {
    let nom_complet = normaliser(&fiche.nom_complet);
    let nom_court = normaliser(fiche.nom_court.as_deref().unwrap_or_default());
    let ville = normaliser(&fiche.ville);
    let mut total = 0_i64;
    for mot in mots {
        if nom_complet.contains(mot.as_str()) {
            total = total.saturating_add(3);
        }
        if !nom_court.is_empty() && nom_court.contains(mot.as_str()) {
            total = total.saturating_add(5);
        }
        if !ville.is_empty() && ville.contains(mot.as_str()) {
            total = total.saturating_add(4);
        }
    }
    if pays_du_libelle(libelle_norm).any(|pays| fiche.pays.as_deref() == Some(pays)) {
        total = total.saturating_add(10);
    }
    total
}

/// Passe 4 : meilleure fiche par mots-clés, sauf score trop bas ou second d'un autre pays trop proche.
fn compte_par_mots_cles(libelle: &str, fiches: &[&Svt]) -> Option<String> {
    let mots = mots_du_libelle(libelle);
    if mots.is_empty() {
        return None;
    }
    let libelle_norm = normaliser(libelle);
    let mut notes: Vec<(&Svt, i64)> =
        fiches.iter().map(|fiche| (*fiche, score(fiche, &mots, &libelle_norm))).filter(|(_, note)| *note > 0).collect();
    // Tri stable : à score égal, l'ordre du référentiel décide, comme l'ordre de la table dans la référence
    notes.sort_by_key(|note| std::cmp::Reverse(note.1));
    let (meilleure, note) = *notes.first()?;
    if note < SCORE_MIN {
        return None;
    }
    if let Some((seconde, note_seconde)) = notes.get(1) {
        let meme_pays = meilleure.pays == seconde.pays || meilleure.pays.is_none() || seconde.pays.is_none();
        if !meme_pays && note.saturating_sub(*note_seconde) <= ECART_AMBIGU {
            return None;
        }
    }
    Some(meilleure.code_sygma.clone())
}

/// Codes à quatre chiffres écrits seuls dans le libellé : entourés de caractères qui ne sont ni lettre, ni
/// chiffre, ni tiret bas.
fn codes_du_libelle(libelle: &str) -> Vec<String> {
    suites(libelle, |c| c.is_alphanumeric() || c == '_', 4)
        .into_iter()
        .filter(|mot| mot.len() == 4 && mot.bytes().all(|octet| octet.is_ascii_digit()))
        .collect()
}

/// Compte d'une contrepartie de relevé sans code, trouvé au référentiel (`resolve_compte_from_libelle`) ; `None`
/// si rien ne la désigne sans ambiguïté. Les fiches inactives ne sont jamais rendues.
pub fn compte_depuis_libelle(libelle: &str, bic: &str, referentiel: &Referentiel) -> Option<String> {
    if libelle.is_empty() && bic.is_empty() {
        return None;
    }
    let utilisables: Vec<&Svt> = referentiel.svts.iter().filter(|fiche| fiche.statut.utilisable()).collect();
    // Passe 1 : BIC exact
    if bic.chars().count() >= 8 {
        let cherche = bic.trim().to_uppercase();
        if let Some(fiche) = utilisables.iter().find(|fiche| fiche.bic.as_deref() == Some(cherche.as_str())) {
            return Some(fiche.code_sygma.clone());
        }
    }
    // Passe 2 : code à quatre chiffres dans le libellé
    for code in codes_du_libelle(libelle).into_iter().filter(|code| prefixe_de_svt(code)) {
        if utilisables.iter().any(|fiche| fiche.code_sygma == code) {
            return Some(code);
        }
    }
    if utilisables.is_empty() {
        return None;
    }
    // Passe 3 : sigle exact ; passe 4 : mots-clés
    compte_par_sigle(&normaliser(libelle), &sigles_des_fiches(&utilisables))
        .or_else(|| compte_par_mots_cles(libelle, &utilisables))
}

/// Issue du contrôle du code SVT d'une ligne de l'export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControleSvt {
    /// Anomalie à signaler, sans date d'opération ni sévérité.
    pub anomalie: Option<Anomalie>,
    /// Vrai si la feuille de la ligne est bloquée : la ligne n'est pas rapprochée.
    pub bloque: bool,
}

fn anomalie_svt(type_anomalie: &str, code: &str, bic: Option<&str>, detail: String) -> Anomalie {
    Anomalie {
        code_svt: Some(code.to_owned()),
        bic_svt: bic.map(str::to_owned),
        ..Anomalie::nouvelle(type_anomalie, detail)
    }
}

/// Contrôle du code SVT d'une ligne de l'export contre le référentiel (`resolve_svt`). `bic` est le BIC porté par
/// la ligne, repris dans l'anomalie d'un SVT absent.
pub fn controler_svt(code_sygma: &str, bic: &str, referentiel: &Referentiel) -> ControleSvt {
    if !prefixe_de_svt(code_sygma.trim()) {
        return ControleSvt { anomalie: None, bloque: false };
    }
    let Some(fiche) = referentiel.trouver(code_sygma) else {
        let detail = format!(
            "SVT {code_sygma} absent du référentiel — feuille bloquée. Ajouter ce SVT au référentiel, importer le \
             référentiel complété, puis rapprocher de nouveau."
        );
        let bic = Some(bic).filter(|bic| !bic.is_empty());
        return ControleSvt { anomalie: Some(anomalie_svt("SVT_INCONNU", code_sygma, bic, detail)), bloque: true };
    };
    let (nom, bic) = (&fiche.nom_complet, fiche.bic.as_deref());
    match fiche.statut {
        Statut::Actif => ControleSvt { anomalie: None, bloque: false },
        Statut::ACompleter => {
            let detail = format!(
                "SVT {code_sygma} ({nom}) est à compléter dans le Référentiel. Traitement continué avec les données \
                 disponibles."
            );
            ControleSvt { anomalie: Some(anomalie_svt("SVT_INCOMPLET", code_sygma, bic, detail)), bloque: false }
        }
        Statut::Inactif => {
            let detail =
                format!("SVT {code_sygma} ({nom}) est inactif — feuille bloquée. Vérifier le Référentiel SVT.");
            ControleSvt { anomalie: Some(anomalie_svt("SVT_INACTIF", code_sygma, bic, detail)), bloque: true }
        }
    }
}

/// Compte et source d'une transaction de relevé, avec le référentiel (`enrichir_transactions`). Un compte lu sur
/// le relevé et commençant par 81 à 86 est gardé tel quel, source `pdf_direct` s'il est au référentiel,
/// `pdf_direct_nr` sinon ; tout autre compte est un code interne, effacé, et le compte est alors cherché par le
/// BIC puis par le libellé. Une transaction déjà résolue est rendue inchangée.
pub fn enrichir_avec_referentiel(
    tx: &TransactionPdf,
    libelle_brut: &str,
    bic_brut: &str,
    referentiel: &Referentiel,
) -> TransactionPdf {
    if tx.source_resolution.as_deref().is_some_and(|source| !source.is_empty() && source != SOURCE_NON_RESOLU) {
        return tx.clone();
    }
    let compte = norm_compte(&tx.compte_contrepartie);
    if prefixe_de_svt(&compte) {
        let source = if referentiel.trouver(&compte).is_some() { SOURCE_PDF } else { SOURCE_PDF_HORS_REFERENTIEL };
        return TransactionPdf { source_resolution: Some(source.to_owned()), ..tx.clone() };
    }
    match compte_depuis_libelle(libelle_brut, bic_brut, referentiel) {
        Some(trouve) => {
            let source = if bic_brut.chars().count() >= 8 { SOURCE_BIC } else { SOURCE_LIBELLE };
            TransactionPdf { compte_contrepartie: trouve, source_resolution: Some(source.to_owned()), ..tx.clone() }
        }
        None => TransactionPdf {
            compte_contrepartie: String::new(),
            source_resolution: Some(SOURCE_NON_RESOLU.to_owned()),
            ..tx.clone()
        },
    }
}
