//! Lecture d'un relevé BEAC à partir du texte et des tableaux de ses pages, sans bibliothèque PDF.
//!
//! Portage des fonctions de texte et de ligne de `services/pdf_parser.py` : pays, période, dates, format du
//! tableau, lignes du relevé parent (8 colonnes, filtre sur le code 006) et du relevé enfant CRCT (5 colonnes).
//!
//! Écarts voulus avec la référence, consignés dans `rust/ECARTS_PARITE.md` :
//! - une ligne de code 006 sans date connue, incomplète ou sans NRT rejette le relevé ([`RejetLigne`], décision
//!   D-PDF-4) au lieu d'être abandonnée ou lue avec un NRT vide ; il en va de même si son numéro n'est pas un
//!   nombre, si le code 006 n'est pas dans sa colonne ou n'y est pas seul, si une de ses cellules n'est pas
//!   fermée par les traits ou si son texte déborde d'une cellule ;
//! - une ligne numérotée d'un tableau qui n'a pas 8 colonnes rejette le relevé : la colonne du code ne peut pas
//!   y être située ;
//! - une ligne du relevé enfant sans NRT, dont la cellule du NRT n'existe pas ou dont le NRT ne commence pas par
//!   `R` suivi d'un chiffre rejette le relevé au lieu d'être abandonnée ; seuls l'en-tête, la ligne `TOTAL` et
//!   une ligne entièrement vide sont écartés ;
//! - une cellule de montant qui porte plusieurs lignes de texte rejette le relevé : la référence les colle et lit
//!   deux montants comme un seul ;
//! - une ligne numérotée dont la cellule du code n'est pas faite de chiffres, ou un tableau parent dont la
//!   sixième colonne n'est pas intitulée comme celle du code, rejette le relevé ;
//! - dans la cellule du NRT, la ligne de la forme `R<chiffres>/<chiffres>` passe avant toute autre ligne qui
//!   commence par `R` ;
//! - une page qui porte deux dates différentes, une date qui n'existe pas ou une date placée sous le haut d'un
//!   tableau de transactions rejette le relevé ([`RejetPage`], décision D-PDF-7) au lieu de dater toutes ses
//!   lignes de la première date trouvée ; seul le texte hors des cellules date une page, jamais une remarque ou
//!   un libellé ;
//! - une ligne de code 006 du relevé parent que seule une mention « Date : » date rejette le relevé : la date du
//!   bloc journalier y est seule sur sa ligne, et la mention peut être une date d'édition ;
//! - la mention « Date : » n'est reconnue qu'en début de mot (« Update : » n'en est pas une) ;
//! - une ligne de texte hors de tout tableau qui ressemble à une ligne de transaction rejette le relevé au lieu
//!   d'être ignorée ;
//! - une ligne de 5 colonnes qui commence par un NRT de relevé est lue comme une ligne enfant même si son tableau
//!   n'a pas d'en-têtes (suite du tableau sur la page suivante), au lieu d'être perdue, y compris quand sa
//!   première ligne contient un mot d'en-tête du relevé parent ;
//! - le filtre d'en-tête par mots-clés de la référence n'est pas repris : il écartait des lignes 006 dont le
//!   texte contient « no » suivi d'une espace, « contrepartie » ou « correspondant » ;
//! - montants : règle commune de `rc_core::montant`, plafond compris ;
//! - chiffres ASCII seuls dans les dates, les numéros de ligne et les comptes (écart E1).

use regex::Regex;

use rc_core::date::Date;
use rc_core::domaine::TransactionPdf;
use rc_core::montant::tronquer_brut;

use crate::montant::{montants_transaction, MontantsTransaction};
use crate::pdf_tableau::Tableau;

/// Code de type de transaction retenu dans un relevé parent.
pub const CODE_TRANSACTION: &str = "006";
/// Longueur maximale du libellé, en caractères, comme la référence.
const LIBELLE_MAX: usize = 200;
/// Longueur maximale du libellé consolidé, en caractères, comme la référence.
const LIBELLE_BRUT_MAX: usize = 500;
/// Nombre de pages de tête où le pays est cherché.
const PAGES_PAYS: usize = 3;
/// Colonnes d'une ligne du relevé parent : No, Bénéficiaire, Contrepartie, Débit, Crédit, Code type, Remarque, NRT.
const COLONNES_PARENT: usize = 8;
/// Colonnes d'une ligne du relevé enfant : NRT, Compte contrepartie, Libellé, Débit, Crédit.
const COLONNES_ENFANT: usize = 5;
/// Rang de la colonne du code de type de transaction dans le relevé parent.
const COLONNE_CODE: usize = 5;
/// Nombre de dates citées dans le rejet d'une page qui en porte plusieurs.
const DATES_CITEES: usize = 4;

/// En-tête de relevé de chaque Trésor, dans l'ordre de la référence.
const EN_TETES_PAYS: [(&str, &str); 6] = [
    ("TRESOR PUBLIC DU CAMEROUN", "CM"),
    ("TRESOR PUBLIC DU TCHAD", "TD"),
    ("TRESOR PUBLIC DE CENTRAFRIQUE", "CF"),
    ("TRESOR PUBLIC DU CONGO", "CG"),
    ("TRESOR PUBLIC DU GABON", "GA"),
    ("TRESOR PUBLIC DE GUINEE EQUATORIALE", "GQ"),
];

/// Mots de repli par pays, cherchés dans le texte en minuscules, dans l'ordre de la référence.
const MOTS_PAYS: [(&str, &[&str]); 6] = [
    ("CM", &["trésor cameroun", "tresor cameroun"]),
    ("TD", &["trésor tchad", "tresor tchad"]),
    ("CF", &["trésor centrafrique", "tresor centrafrique", "centrafrique"]),
    ("CG", &["trésor congo", "tresor congo"]),
    ("GA", &["trésor gabon", "tresor gabon"]),
    ("GQ", &["trésor guinée", "tresor guinee", "guinée équatoriale"]),
];

const MOIS: [&str; 12] = [
    "Janvier",
    "Février",
    "Mars",
    "Avril",
    "Mai",
    "Juin",
    "Juillet",
    "Août",
    "Septembre",
    "Octobre",
    "Novembre",
    "Décembre",
];

/// Pays CEMAC du relevé, lu dans le texte de ses trois premières pages ; `None` s'il n'est pas reconnu.
pub fn detect_pays<'a>(textes_des_pages: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    for texte in textes_des_pages.into_iter().take(PAGES_PAYS) {
        let minuscules = texte.to_lowercase();
        let majuscules = minuscules.to_uppercase();
        if let Some((_, pays)) = EN_TETES_PAYS.iter().find(|(en_tete, _)| majuscules.contains(en_tete)) {
            return Some(*pays);
        }
        if let Some((pays, _)) = MOTS_PAYS.iter().find(|(_, mots)| mots.iter().any(|mot| minuscules.contains(mot))) {
            return Some(*pays);
        }
    }
    None
}

/// Motifs de texte du relevé, compilés une fois par lecture.
#[derive(Debug, Clone)]
pub struct Motifs {
    periode: Regex,
    date_entete: Regex,
    date_bloc: Regex,
    nrt_enfant: Regex,
    nrt_releve: Regex,
    compte: Regex,
    bic: Regex,
}

impl Motifs {
    /// Compile les motifs ; l'erreur ne peut venir que d'un motif mal écrit dans ce module.
    pub fn nouveaux() -> Result<Self, regex::Error> {
        Ok(Self {
            periode: Regex::new(
                r"(?i)du\s+[0-9]{2}[./][0-9]{2}[./]([0-9]{4})\s+au\s+[0-9]{2}[./]([0-9]{2})[./][0-9]{4}",
            )?,
            date_entete: Regex::new(r"(?i)\bdate\s*[:\-]\s*([0-9]{2})[./]([0-9]{2})[./]([0-9]{4})")?,
            date_bloc: Regex::new(r"^([0-9]{2})[./\-]([0-9]{2})[./\-]([0-9]{4})$")?,
            nrt_enfant: Regex::new(r"^R[0-9]")?,
            nrt_releve: Regex::new(r"^R[0-9]+/[0-9]+$")?,
            compte: Regex::new(r"/([0-9]{4,6})")?,
            bic: Regex::new(r"\b([A-Z]{4}[A-Z]{2}[A-Z0-9]{2}(?:[A-Z0-9]{3})?)\b")?,
        })
    }

    /// Période lue sur « du JJ.MM.AAAA au JJ.MM.AAAA » : mois de la date de fin et année de la date de début,
    /// comme la référence ; vide si le texte ne la porte pas.
    pub fn periode(&self, texte: &str) -> String {
        let Some(trouve) = self.periode.captures(texte) else {
            return String::new();
        };
        let (annee, mois) = (&trouve[1], &trouve[2]);
        let nom = match mois.parse::<usize>() {
            Ok(numero @ 1..=12) => MOIS[numero - 1].to_owned(),
            Ok(numero) => numero.to_string(),
            Err(_) => mois.to_owned(),
        };
        format!("{nom} {annee}")
    }

    /// Dates d'une page, rendues `JJ/MM/AAAA`, sans doublon : celles des en-têtes « Date : JJ/MM/AAAA » (ou avec
    /// des points) d'abord, puis celles des blocs journaliers, seules sur leur ligne. La référence ne garde que la
    /// première ; le relevé est rejeté si la page en porte plusieurs (décision D-PDF-7).
    pub fn dates(&self, texte: &str) -> Vec<String> {
        let en_tetes = self.date_entete.captures_iter(texte);
        let blocs = texte.lines().filter_map(|ligne| self.date_bloc.captures(ligne.trim()));
        let mut dates: Vec<String> = Vec::new();
        for trouve in en_tetes.chain(blocs) {
            let date = format!("{}/{}/{}", &trouve[1], &trouve[2], &trouve[3]);
            if !dates.contains(&date) {
                dates.push(date);
            }
        }
        dates
    }

    /// Dates des blocs journaliers d'un texte, seules sur leur ligne, rendues `JJ/MM/AAAA` : la seule forme sous
    /// laquelle un relevé parent date ses lignes. La mention « Date : » est celle de l'en-tête du relevé enfant ;
    /// sur un relevé parent, elle peut aussi bien être une date d'édition.
    pub fn dates_de_bloc(&self, texte: &str) -> Vec<String> {
        let blocs = texte.lines().filter_map(|ligne| self.date_bloc.captures(ligne.trim()));
        blocs.map(|trouve| format!("{}/{}/{}", &trouve[1], &trouve[2], &trouve[3])).collect()
    }

    /// Vrai si une ligne de texte placée hors de tout tableau ressemble à une ligne de transaction : elle commence
    /// par un numéro de ligne et porte le code 006 parmi ses mots (relevé parent), ou elle commence par un NRT de
    /// relevé (relevé enfant). Un total, un numéro de page ou un titre n'y ressemblent pas.
    pub fn ligne_de_transaction(&self, ligne: &str) -> bool {
        let mut mots = ligne.split_whitespace();
        let Some(premier) = mots.next() else { return false };
        let numerotee = premier.bytes().all(|b| b.is_ascii_digit());
        (numerotee && mots.any(|mot| mot == CODE_TRANSACTION)) || self.nrt_releve.is_match(premier)
    }

    /// Code de compte de 4 à 6 chiffres qui suit une barre oblique dans la colonne Bénéficiaire ; vide si absent.
    pub fn compte(&self, beneficiaire: &str) -> String {
        self.compte.captures(beneficiaire).map_or(String::new(), |c| c[1].to_owned())
    }

    /// Premier code BIC (8 ou 11 caractères) isolé dans le texte mis en majuscules ; vide si absent.
    pub fn bic(&self, texte: &str) -> String {
        self.bic.captures(&texte.to_uppercase()).map_or(String::new(), |b| b[1].to_owned())
    }
}

/// Format d'un tableau, reconnu à sa première ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatTableau {
    /// Relevé enfant produit par CRCT : NRT, Compte contrepartie, Libellé, Débit, Crédit.
    EnfantCrct,
    /// Relevé parent BEAC à 8 colonnes.
    ParentBeac,
    /// En-têtes non reconnus : lu comme un relevé parent, comme la référence.
    Inconnu,
}

/// Format d'un tableau d'après ses en-têtes.
pub fn format_tableau(en_tetes: &[String]) -> FormatTableau {
    let texte = en_tetes.iter().filter(|c| !c.is_empty()).map(|c| c.to_lowercase()).collect::<Vec<_>>().join(" ");
    if texte.contains("nrt") && texte.contains("libellé") && texte.contains("compte contrepartie") {
        FormatTableau::EnfantCrct
    } else if texte.contains("bénéficiaire") || texte.contains("beneficiaire") || texte.contains("code type") {
        FormatTableau::ParentBeac
    } else {
        FormatTableau::Inconnu
    }
}

/// Format du relevé dont vient une transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatReleve {
    /// Relevé parent BEAC.
    ParentBeac,
    /// Relevé enfant CRCT.
    EnfantCrct,
}

impl FormatReleve {
    /// Code texte : `parent_beac` ou `enfant_crct` (valeur de `source_pdf_format` dans la référence).
    pub fn code(self) -> &'static str {
        match self {
            Self::ParentBeac => "parent_beac",
            Self::EnfantCrct => "enfant_crct",
        }
    }
}

/// Transaction de code 006 lue dans un relevé, avant enrichissement du compte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionReleve {
    /// Date du bloc journalier, `JJ/MM/AAAA`.
    pub date: String,
    /// Numéro de référence de transaction.
    pub nrt: String,
    /// Code de compte lu dans le relevé, tel quel ; vide s'il est absent.
    pub compte_contrepartie: String,
    /// BIC trouvé dans la remarque ou le bénéficiaire ; vide s'il est absent.
    pub bic_brut: String,
    /// Nom affiché de la contrepartie, 200 caractères au plus.
    pub libelle: String,
    /// Texte consolidé pour la résolution du compte par la base, 500 caractères au plus.
    pub libelle_brut: String,
    /// Débit, crédit et textes de montant refusés à la lecture.
    pub montants: MontantsTransaction,
    /// Format du relevé d'origine.
    pub format: FormatReleve,
}

impl TransactionReleve {
    /// Transaction au format du rapprochement ; l'origine du compte reste à renseigner par l'enrichissement.
    pub fn transaction_pdf(&self) -> TransactionPdf {
        TransactionPdf {
            nrt: self.nrt.clone(),
            compte_contrepartie: self.compte_contrepartie.clone(),
            montant_debit: self.montants.debit,
            montant_credit: self.montants.credit,
            montants_illisibles: self.montants.illisibles.clone(),
            montants_hors_plafond: self.montants.hors_plafond.clone(),
            source_resolution: None,
        }
    }
}

/// Texte et tableaux d'une page de relevé ; chaque cellule est un texte sans blancs de bord, ou `None` si les traits
/// du tableau ne la ferment pas, et chaque ligne porte son nombre d'indices de texte qui déborde.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageReleve {
    /// Numéro de la page, à partir de 1.
    pub numero: u32,
    /// Texte de la page, une ligne par ligne de texte.
    pub texte: String,
    /// Texte hors de toute cellule de tableau, placé au-dessus du premier tableau de la page ; tout le texte d'une
    /// page sans tableau. Lui seul donne la date de la page.
    pub texte_avant: String,
    /// Texte hors de toute cellule de tableau, placé à la hauteur du premier tableau ou plus bas.
    pub texte_apres: String,
    /// Tableaux de la page : lignes de cellules.
    pub tableaux: Vec<Tableau>,
}

/// Ligne de code 006 qui rejette le relevé : sans date connue, incomplète ou sans NRT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejetLigne {
    /// Numéro de la page.
    pub page: u32,
    /// Rang de la ligne dans son tableau, à partir de 1, en-têtes compris.
    pub ligne: usize,
    /// Motif du rejet.
    pub cause: String,
}

/// Page dont la lecture n'est pas sûre : deux dates différentes, date qui n'existe pas ou placée sous le haut
/// d'un tableau (décision D-PDF-7), ligne de transaction hors de tout tableau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejetPage {
    /// Numéro de la page.
    pub page: u32,
    /// Motif du rejet, dates ou ligne citées.
    pub cause: String,
}

/// Rejet du relevé entier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejet {
    /// Ligne de code 006 sans date connue, incomplète ou sans NRT.
    Ligne(RejetLigne),
    /// Page dont la lecture n'est pas sûre.
    Page(RejetPage),
}

/// Compte rendu de lecture : ce qui a été vu et ce qui a été écarté, pour le journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompteRendu {
    /// Pages du document.
    pub pages: usize,
    /// Pages sans texte ni image.
    pub pages_vides: usize,
    /// Tableaux lus.
    pub tableaux: usize,
    /// Lignes de tableau vues, en-têtes compris.
    pub lignes_vues: usize,
    /// Lignes hors périmètre : en-têtes, totaux, autres codes de transaction.
    pub lignes_ecartees: usize,
    /// Caractères dessinés une seconde fois au même endroit (faux gras) et lus une seule fois.
    pub caracteres_doubles: usize,
}

/// Relevé lu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Releve {
    /// Pays CEMAC reconnu dans les trois premières pages.
    pub pays: Option<&'static str>,
    /// Période, par exemple « Mars 2026 » ; vide si le relevé ne la porte pas.
    pub periode: String,
    /// Transactions de code 006, dans l'ordre du relevé.
    pub transactions: Vec<TransactionReleve>,
    /// Compte rendu de lecture.
    pub compte_rendu: CompteRendu,
}

fn tronquer(texte: &str, longueur: usize) -> String {
    texte.chars().take(longueur).collect()
}

fn sur_une_ligne(texte: &str) -> String {
    texte.replace('\n', " ")
}

/// Date courante du relevé, et forme sous laquelle sa page la donne.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DateCourante {
    /// Date, `JJ/MM/AAAA`.
    jour: String,
    /// Vrai si la page la porte seule sur une ligne (bloc journalier) ; faux si seule une mention « Date : » la
    /// donne.
    de_bloc: bool,
}

/// Ligne d'un tableau avec son nombre d'indices de texte qui déborde.
#[derive(Clone, Copy)]
struct Ligne<'a> {
    cellules: &'a [Option<String>],
    debords: usize,
}

impl Ligne<'_> {
    fn texte(&self, rang: usize) -> &str {
        self.cellules.get(rang).and_then(Option::as_deref).unwrap_or("")
    }

    /// Refuse une ligne de transaction qui n'a pas le nombre de colonnes de son format, dont une cellule n'existe
    /// pas, ou dont le texte déborde d'une cellule : la lire ferait passer un montant manquant pour un montant nul,
    /// ou une partie d'un montant pour celui de la colonne voisine.
    fn complete(&self, colonnes: usize, nature: &str) -> Result<(), String> {
        if self.cellules.len() != colonnes {
            return Err(format!("{nature} incomplète : {} colonnes au lieu de {colonnes}", self.cellules.len()));
        }
        if let Some(rang) = self.cellules.iter().position(Option::is_none) {
            return Err(format!("{nature} : cellule absente en colonne {} (traits du tableau incomplets)", rang + 1));
        }
        if self.debords > 0 {
            return Err(format!("{nature} : texte qui déborde de sa cellule ({} indice(s))", self.debords));
        }
        Ok(())
    }
}

/// NRT d'une cellule à plusieurs lignes : la ligne de la forme `R<chiffres>/<chiffres>`, sinon la première qui
/// commence par `R`, sinon la première ; vide si aucune. La référence ne connaît que les deux dernières règles :
/// une ligne « REF 7131519 » placée au-dessus du NRT lui était préférée.
fn nrt_parent(texte: &str, motifs: &Motifs) -> String {
    let lignes: Vec<&str> = texte.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
    let de_releve = lignes.iter().find(|l| motifs.nrt_releve.is_match(l));
    let nrt = de_releve.or_else(|| lignes.iter().find(|l| l.starts_with('R'))).or(lignes.first());
    nrt.map_or(String::new(), |l| (*l).to_owned())
}

fn chiffres_seuls(texte: &str) -> bool {
    !texte.is_empty() && texte.bytes().all(|b| b.is_ascii_digit())
}

/// Vrai si la cellule ne porte que des codes : un ou plusieurs mots faits de chiffres (lignes hors périmètre
/// réunies par un trait manquant).
fn codes_seuls(texte: &str) -> bool {
    !texte.is_empty() && texte.split_whitespace().all(chiffres_seuls)
}

/// Refuse une cellule de montant qui porte plusieurs lignes de texte : collées, elles feraient un seul nombre
/// (deux montants l'un sous l'autre quand un trait du tableau manque, total écrit sous la dernière ligne).
fn montants_sur_une_ligne(ligne: Ligne<'_>, colonnes: [usize; 2]) -> Result<(), String> {
    for colonne in colonnes {
        let texte = ligne.texte(colonne);
        if texte.lines().filter(|l| !l.trim().is_empty()).count() > 1 {
            return Err(format!(
                "cellule de montant sur plusieurs lignes « {} » : deux montants seraient lus comme un seul",
                tronquer_brut(&sur_une_ligne(texte))
            ));
        }
    }
    Ok(())
}

/// Vrai si une ligne de texte de la cellule commence par le code 006 : le code seul, le code suivi d'un autre
/// texte (cellule réunie à sa voisine), ou plusieurs codes l'un sous l'autre (lignes réunies).
fn porte_le_code(cellule: &str) -> bool {
    cellule.lines().any(|ligne| ligne.split_whitespace().next() == Some(CODE_TRANSACTION))
}

/// Rang de la cellule qui désigne la ligne comme une transaction de code 006, ou `None` si elle est hors
/// périmètre. Le code seul dans sa colonne décide d'abord ; un autre code dans sa colonne (des chiffres seuls)
/// met la ligne hors périmètre quoi que disent les autres cellules ; sinon toute cellule dont une ligne commence
/// par 006 fait de la ligne une transaction, à contrôler.
fn rang_du_code(ligne: Ligne<'_>) -> Option<usize> {
    if ligne.cellules.len() == COLONNES_PARENT {
        let code = ligne.texte(COLONNE_CODE);
        if code == CODE_TRANSACTION {
            return Some(COLONNE_CODE);
        }
        if chiffres_seuls(code) {
            return None;
        }
    }
    ligne.cellules.iter().position(|cellule| cellule.as_deref().is_some_and(porte_le_code))
}

/// Ligne du relevé parent : `Ok(None)` si elle est hors périmètre (aucune cellule ne porte le code 006), `Err`
/// avec le motif si elle rejette le relevé. Dès que le code 006 figure dans la ligne, elle n'est plus jamais
/// écartée. Une ligne numérotée rejette aussi le relevé si son tableau n'a pas 8 colonnes ou si la cellule du
/// code n'existe pas : rien ne dit alors qu'elle n'est pas une transaction 006.
fn ligne_parent(
    ligne: Ligne<'_>,
    date: Option<&DateCourante>,
    motifs: &Motifs,
) -> Result<Option<TransactionReleve>, String> {
    let numero = ligne.texte(0);
    let numerotee = chiffres_seuls(numero);
    if motifs.nrt_releve.is_match(numero) {
        return Err(format!(
            "ligne qui commence par le NRT {} dans un tableau lu comme un relevé parent : ligne de relevé enfant \
             dont le tableau n'a pas été reconnu",
            tronquer_brut(numero)
        ));
    }
    let Some(rang_code) = rang_du_code(ligne) else {
        if numerotee && ligne.cellules.len() != COLONNES_PARENT {
            return Err(format!(
                "ligne numérotée de {} colonnes au lieu de {COLONNES_PARENT} : la colonne du code de transaction \
                 ne peut pas être située",
                ligne.cellules.len()
            ));
        }
        if numerotee && ligne.cellules[COLONNE_CODE].is_none() {
            return Err("ligne numérotée dont la cellule du code de transaction est absente".to_owned());
        }
        let code = ligne.texte(COLONNE_CODE);
        if numerotee && !code.is_empty() && !codes_seuls(code) {
            return Err(format!(
                "ligne numérotée dont la cellule du code de transaction porte « {} », qui n'est pas un code : la \
                 colonne du code n'est pas à sa place ou des cellules sont réunies",
                tronquer_brut(&sur_une_ligne(code))
            ));
        }
        return Ok(None);
    };
    let nature = format!("ligne de code {CODE_TRANSACTION}");
    ligne.complete(COLONNES_PARENT, &nature)?;
    if rang_code != COLONNE_CODE {
        return Err(format!("{nature} : code en colonne {} au lieu de {}", rang_code + 1, COLONNE_CODE + 1));
    }
    let code = ligne.texte(COLONNE_CODE);
    if code != CODE_TRANSACTION {
        return Err(format!(
            "{nature} : cellule du code « {} » au lieu de {CODE_TRANSACTION} seul (traits du tableau incomplets)",
            tronquer_brut(&sur_une_ligne(code))
        ));
    }
    if !numerotee {
        return Err(format!("{nature} : numéro de ligne {} invalide", tronquer_brut(numero)));
    }
    let Some(date) = date else {
        return Err(format!("ligne de code {CODE_TRANSACTION} sans date connue (aucune date avant cette ligne)"));
    };
    if !date.de_bloc {
        return Err(format!(
            "ligne de code {CODE_TRANSACTION} datée par la seule mention « Date : {} » : sur un relevé parent, rien \
             ne dit si c'est la date du bloc ou la date d'édition",
            date.jour
        ));
    }
    let nrt = nrt_parent(ligne.texte(7), motifs);
    if nrt.is_empty() {
        return Err(format!("ligne de code {CODE_TRANSACTION} sans NRT"));
    }
    montants_sur_une_ligne(ligne, [3, 4])?;
    let beneficiaire = ligne.texte(1);
    let contrepartie = sur_une_ligne(ligne.texte(2)).trim().to_owned();
    let libelle = if contrepartie.is_empty() { sur_une_ligne(beneficiaire).trim().to_owned() } else { contrepartie };
    let remarque = sur_une_ligne(ligne.texte(6)).trim().to_owned();
    let bic_remarque = motifs.bic(&remarque);
    let bic_brut = if bic_remarque.is_empty() { motifs.bic(beneficiaire) } else { bic_remarque };
    let morceaux = [sur_une_ligne(beneficiaire), libelle.clone(), remarque];
    let consolide = morceaux.iter().filter(|m| !m.is_empty()).map(String::as_str).collect::<Vec<_>>().join(" ");
    Ok(Some(TransactionReleve {
        date: date.jour.clone(),
        nrt,
        compte_contrepartie: motifs.compte(beneficiaire),
        bic_brut,
        libelle: tronquer(&libelle, LIBELLE_MAX),
        libelle_brut: tronquer(&consolide, LIBELLE_BRUT_MAX),
        montants: montants_transaction(ligne.texte(3), ligne.texte(4)),
        format: FormatReleve::ParentBeac,
    }))
}

/// Ligne du relevé enfant : `Ok(None)` pour un en-tête, la ligne `TOTAL` ou une ligne dont toutes les cellules
/// sont vides. Toute autre ligne doit être une transaction complète dont le NRT commence par `R` suivi d'un
/// chiffre, sinon elle rejette le relevé. La référence abandonne sans trace une ligne dont le NRT n'a pas cette
/// forme : un sous-total, un titre, mais aussi une transaction au NRT mal écrit.
fn ligne_enfant(ligne: Ligne<'_>, date: Option<&str>, motifs: &Motifs) -> Result<Option<TransactionReleve>, String> {
    let nrt = ligne.texte(0);
    let vide = ligne.cellules.iter().all(|cellule| cellule.as_deref() == Some(""));
    if vide || matches!(nrt.to_uppercase().as_str(), "NRT" | "TOTAL") {
        return Ok(None);
    }
    ligne.complete(COLONNES_ENFANT, "ligne du relevé enfant")?;
    if nrt.is_empty() {
        return Err("ligne du relevé enfant sans NRT".to_owned());
    }
    if !motifs.nrt_enfant.is_match(nrt) {
        return Err(format!(
            "ligne du relevé enfant dont le NRT « {} » ne commence pas par R suivi d'un chiffre : ni une \
             transaction lisible, ni l'en-tête, ni la ligne TOTAL",
            tronquer_brut(&sur_une_ligne(nrt))
        ));
    }
    montants_sur_une_ligne(ligne, [3, 4])?;
    let Some(date) = date else {
        return Err("ligne du relevé enfant sans date connue (aucun en-tête « Date : » avant cette ligne)".to_owned());
    };
    let (compte, libelle) = (ligne.texte(1), ligne.texte(2));
    let consolide = format!("{compte} {libelle}");
    Ok(Some(TransactionReleve {
        date: date.to_owned(),
        nrt: nrt.to_owned(),
        compte_contrepartie: compte.to_owned(),
        bic_brut: String::new(),
        libelle: tronquer(libelle, LIBELLE_MAX),
        libelle_brut: tronquer(consolide.trim(), LIBELLE_BRUT_MAX),
        montants: montants_transaction(ligne.texte(3), ligne.texte(4)),
        format: FormatReleve::EnfantCrct,
    }))
}

/// Date d'une page d'après les dates qu'elle porte : aucune si elle n'en porte pas. Deux dates différentes ou
/// une date qui n'existe pas dans le calendrier ne donnent jamais de date (décision D-PDF-7).
fn date_de_page(dates: &[String]) -> Result<Option<&str>, String> {
    if let Some(fausse) = dates.iter().find(|date| Date::depuis_jj_mm_aaaa(date).is_none()) {
        return Err(format!("date impossible {fausse}"));
    }
    match dates {
        [] => Ok(None),
        [seule] => Ok(Some(seule)),
        plusieurs => {
            let citees: Vec<&str> = plusieurs.iter().take(DATES_CITEES).map(String::as_str).collect();
            let suite = if plusieurs.len() > DATES_CITEES { ", ..." } else { "" };
            Err(format!(
                "{} dates différentes sur la page ({}{suite}) : la date de ses lignes n'est pas sûre",
                plusieurs.len(),
                citees.join(", ")
            ))
        }
    }
}

/// Date sûre d'une page, lue dans son seul texte hors des cellules : le texte d'une cellule (remarque, suite d'un
/// libellé) ne date jamais la page. La date doit figurer au-dessus du premier tableau : placée plus bas, elle ne
/// vaudrait pas pour les lignes qui la précèdent.
fn date_sure(page: &PageReleve, motifs: &Motifs) -> Result<Option<DateCourante>, String> {
    let avant = motifs.dates(&page.texte_avant);
    let mut toutes = avant.clone();
    for date in motifs.dates(&page.texte_apres) {
        if !toutes.contains(&date) {
            toutes.push(date);
        }
    }
    let Some(date) = date_de_page(&toutes)? else { return Ok(None) };
    if !avant.iter().any(|connue| connue == date) {
        return Err(format!(
            "date {date} placée sous le haut d'un tableau : la date des lignes qui la précèdent n'est pas sûre"
        ));
    }
    let de_bloc = motifs.dates_de_bloc(&page.texte_avant).iter().any(|bloc| bloc == date);
    Ok(Some(DateCourante { jour: date.to_owned(), de_bloc }))
}

/// Première ligne de texte hors de tout tableau qui ressemble à une ligne de transaction : elle a échappé à la
/// lecture par cellules (ligne sous le dernier trait, page sans quadrillage).
fn ligne_hors_tableau<'a>(page: &'a PageReleve, motifs: &Motifs) -> Option<&'a str> {
    page.texte_avant.lines().chain(page.texte_apres.lines()).find(|ligne| motifs.ligne_de_transaction(ligne))
}

/// Vrai si le tableau porte des lignes du relevé enfant : ses en-têtes le disent, ou une de ses lignes de
/// 5 colonnes commence par un NRT de relevé (suite d'un tableau sur la page suivante, sans ses en-têtes). Un mot
/// d'en-tête du relevé parent dans la première ligne n'y change rien : un tableau parent n'a pas 5 colonnes.
fn tableau_enfant(tableau: &Tableau, format: FormatTableau, motifs: &Motifs) -> bool {
    format == FormatTableau::EnfantCrct
        || tableau.lignes.iter().any(|cellules| {
            let nrt = cellules.first().and_then(Option::as_deref).unwrap_or("");
            cellules.len() == COLONNES_ENFANT && motifs.nrt_enfant.is_match(nrt)
        })
}

/// Vrai si le tableau peut porter des transactions : en-têtes de relevé reconnus, ligne numérotée ou ligne qui
/// commence par un NRT de relevé. Un cartouche d'en-tête dessiné en tableau n'en est pas un : seul le haut du
/// premier tableau de transactions sépare, sur la page, le texte qui peut la dater de celui qui ne le peut pas.
pub fn tableau_de_transactions(tableau: &Tableau, motifs: &Motifs) -> bool {
    let Some(premiere) = tableau.lignes.first() else { return false };
    let en_tetes: Vec<String> = premiere.iter().map(|c| c.clone().unwrap_or_default()).collect();
    format_tableau(&en_tetes) != FormatTableau::Inconnu
        || tableau.lignes.iter().any(|cellules| {
            let premier = cellules.first().and_then(Option::as_deref).unwrap_or("");
            chiffres_seuls(premier) || motifs.nrt_enfant.is_match(premier)
        })
}

/// Refuse un tableau parent dont la ligne d'en-têtes ne nomme pas le code en sixième colonne : ses lignes
/// seraient triées sur une autre colonne (devise, date de valeur) et écartées sans trace.
fn colonne_du_code_en_place(en_tetes: &[String]) -> Result<(), String> {
    let numero = en_tetes.first().map_or("", String::as_str);
    if en_tetes.len() != COLONNES_PARENT || numero.is_empty() || chiffres_seuls(numero) {
        return Ok(());
    }
    let sixieme = &en_tetes[COLONNE_CODE];
    if sixieme.to_lowercase().contains("code") {
        return Ok(());
    }
    Err(format!(
        "sixième colonne intitulée « {} » : la colonne du code de type de transaction n'est pas à sa place",
        tronquer_brut(&sur_une_ligne(sixieme))
    ))
}

/// Lit les pages d'un relevé dans l'ordre. La date d'une page vaut jusqu'à la suivante, d'une page à l'autre.
/// Une ligne de code 006 sans date, incomplète ou sans NRT rejette le relevé entier, comme une page dont la date
/// n'est pas sûre ou qui porte une ligne de transaction hors de tout tableau.
pub fn lire_pages(pages: &[PageReleve], motifs: &Motifs) -> Result<Releve, Rejet> {
    let mut periode = String::new();
    let mut date: Option<DateCourante> = None;
    let mut transactions = Vec::new();
    let mut compte_rendu = CompteRendu { pages: pages.len(), ..CompteRendu::default() };
    for page in pages {
        if periode.is_empty() {
            periode = motifs.periode(&page.texte);
        }
        let rejet_page = |cause| Rejet::Page(RejetPage { page: page.numero, cause });
        if let Some(lue) = date_sure(page, motifs).map_err(rejet_page)? {
            date = Some(lue);
        }
        if let Some(ligne) = ligne_hors_tableau(page, motifs) {
            return Err(rejet_page(format!(
                "texte hors de tout tableau qui ressemble à une ligne de transaction : « {} »",
                tronquer_brut(ligne)
            )));
        }
        for tableau in &page.tableaux {
            let Some(premiere) = tableau.lignes.first() else { continue };
            compte_rendu.tableaux += 1;
            let en_tetes: Vec<String> = premiere.iter().map(|c| c.clone().unwrap_or_default()).collect();
            let format = format_tableau(&en_tetes);
            let enfant = tableau_enfant(tableau, format, motifs);
            let rejet = |rang: usize, cause| Rejet::Ligne(RejetLigne { page: page.numero, ligne: rang + 1, cause });
            if !enfant && format == FormatTableau::ParentBeac {
                colonne_du_code_en_place(&en_tetes).map_err(|cause| rejet(0, cause))?;
            }
            for (rang, cellules) in tableau.lignes.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
                compte_rendu.lignes_vues += 1;
                let ligne = Ligne { cellules, debords: tableau.debords.get(rang).copied().unwrap_or(0) };
                let lue = if enfant {
                    ligne_enfant(ligne, date.as_ref().map(|d| d.jour.as_str()), motifs)
                } else {
                    ligne_parent(ligne, date.as_ref(), motifs)
                };
                match lue.map_err(|cause| rejet(rang, cause))? {
                    Some(transaction) => transactions.push(transaction),
                    None => compte_rendu.lignes_ecartees += 1,
                }
            }
        }
    }
    let pays = detect_pays(pages.iter().map(|p| p.texte.as_str()));
    Ok(Releve { pays, periode, transactions, compte_rendu })
}

/// Transactions groupées par date, dans l'ordre de première apparition de chaque date.
pub fn grouper_par_date(transactions: &[TransactionReleve]) -> Vec<(String, Vec<TransactionReleve>)> {
    let mut groupes: Vec<(String, Vec<TransactionReleve>)> = Vec::new();
    for transaction in transactions {
        match groupes.iter_mut().find(|(date, _)| *date == transaction.date) {
            Some((_, groupe)) => groupe.push(transaction.clone()),
            None => groupes.push((transaction.date.clone(), vec![transaction.clone()])),
        }
    }
    groupes
}
