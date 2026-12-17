//! `recon rapprocher` : rapprochement d'un export SYGMA lu avec les relevés lus, depuis la base, rangé en base.
//!
//! Les pièces sont désignées par leur empreinte ; la dernière lecture rangée de chacune est utilisée, et elle
//! doit être une lecture entière (`lu`) du bon format. Rien n'est relu depuis un fichier : le rapprochement ne
//! porte que sur ce que la base a rangé et que le journal trace.
//!
//! Étapes, dans l'ordre de la référence (`run_traitement`, étapes 1 et 2) :
//! 1. avec le référentiel SVT courant de la base : code SVT de chaque ligne contrôlé (`rc_core::svt`). Un SVT à
//!    compléter est signalé ; un SVT inactif ou absent bloque la feuille de la ligne (pays et code titre), dont
//!    aucune ligne n'est rapprochée. Si un SVT est absent du référentiel, le rapprochement s'arrête là, en
//!    attente (`etat` : `en_attente_svt`, codes dans `svt_inconnus`) : aucune ligne n'est rapprochée, et ce
//!    résultat est rangé comme les autres ;
//! 2. rapprochement R1 de chaque ligne non bloquée avec les transactions du relevé de son pays et de son jour,
//!    dont le compte est cherché au référentiel (BIC, code, sigle, mots-clés) quand le relevé ne l'écrit pas ;
//!    transactions sans ligne et montants refusés à la lecture pour chaque jour visé ; puis sévérité de chaque
//!    anomalie (celles de la lecture de l'export comprises) et de chaque ligne rapprochée, par le jeu livré.
//!
//! Référentiel SVT : celui de la base, le dernier importé (`recon svt importer`), toujours ; le document le nomme
//! (`referentiel_svt`), le rapprochement rangé lui est lié et le journal le dit. Après un changement de
//! référentiel, le même rapprochement est un fait nouveau, même si son résultat est le même ; l'ancien reste
//! rangé, lié à l'ancien référentiel. Si la base ne porte aucun référentiel, l'étape 1 n'est pas faite, le compte
//! d'une transaction n'est gardé que s'il est écrit sur le relevé (81 à 86), et le document le dit.
//!
//! Limites à ce stade, dites dans le document (`jours_de_releve_sans_ligne`) :
//! - comme la référence, un jour de relevé qu'aucune ligne rapprochable de l'export ne vise n'est pas examiné :
//!   il est seulement compté, avec ses montants refusés (en attente d'un SVT, c'est le cas de tous les jours) ;
//! - aucun rapport n'est produit.
//!
//! Écarts voulus avec la référence :
//! - un SVT absent du référentiel n'y est pas créé : le rapprochement reste en attente tant qu'un référentiel
//!   qui le porte n'est pas importé (la référence crée une fiche à compléter, et ne bloque qu'une fois) ;
//! - les lignes des feuilles bloquées restent dans le document, marquées `bloquee` ; la référence les retire ;
//! - deux relevés qui couvrent le même pays le même jour sont refusés ; la référence garde le dernier chargé ;
//! - les jours de l'export sont examinés dans l'ordre du pays puis du texte de la date (`JJ/MM/AAAA`), toujours le
//!   même ; la référence suit l'ordre d'un ensemble, qui n'est pas fixé. L'ordre des anomalies de transactions
//!   sans ligne et de montants refusés peut donc différer du sien ;
//! - un export lu sans aucune ligne au statut Traité est rapproché et rangé (ses anomalies de lecture sont
//!   classées) ; la référence répond par une erreur ;
//! - le NRT d'une ligne non rapprochée est nul ; la référence écrit `INCONNU` ;
//! - le code de sortie 0 dit qu'aucune anomalie n'a été trouvée sur les jours que l'export vise : des montants
//!   refusés sur un jour de relevé sans ligne ne le changent pas, ils sont comptés dans le document.
//!
//! Le jeu de règles est rangé juste avant le rapprochement, dans sa propre transaction : si le rapprochement est
//! ensuite refusé, le jeu et sa ligne de journal restent, ce qui est sans effet sur un rapprochement à venir.
//!
//! Le résultat entier, ses anomalies classées et la ligne de journal sont rangés par `rc-store` en une
//! transaction ; si le rangement échoue, aucun document n'est rendu. Rejouer le même rapprochement n'écrit rien.
//!
//! Mémoire : aucun arbre `Value` d'une pièce entière ni du document entier n'est tenu. Les lignes de l'export
//! restent chacune dans leur texte rangé et sont analysées quand il le faut ; les transactions d'un relevé sont
//! placées par jour dès sa relecture, puis relâchées ; le document est écrit ligne par ligne dans sa forme
//! canonique, celle qui est rangée et rendue telle quelle.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::str::FromStr;

use rc_core::date::Date;
use rc_core::domaine::{Anomalie, LigneXls, TransactionPdf};
use rc_core::rapprochement::{
    check_orphelins_pdf, enrichir_sans_referentiel, reconcilier_toutes, resume_rapprochements, LigneRapprochee, Resume,
};
use rc_core::severite::{avec_severite, severite_rapprochement, JeuRegles};
use rc_core::svt::{controler_svt, enrichir_avec_referentiel, Referentiel};
use rc_core::Decimal;
use rc_store::{
    Acteur, AnomalieClassee, Depot, JsonCanonique, LectureRangee, NouveauRapprochement, RapprochementRange,
};
use serde_json::value::RawValue;
use serde_json::{json, Value};

use crate::commande::{CODE_LU, CODE_REJET};
use crate::document::{ajouter_le_champ, Document};
use crate::enregistrement::ouvrir;
use crate::operateur::{controler_avant_ouverture, erreur_du_store, verrouiller, ErreurCommande, Operateur};
use crate::ouvrier::anomalie_de_lecture;
use crate::svt::{referentiel_courant, ReferentielCourant};

/// Demande de rapprochement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemandeDeRapprochement {
    /// Base où les pièces ont été lues et où le rapprochement est rangé.
    pub base: PathBuf,
    /// Empreinte de l'export SYGMA.
    pub export: String,
    /// Empreintes des relevés, dans l'ordre donné.
    pub releves: Vec<String>,
    /// Date de référence des âges, `JJ/MM/AAAA` ; `None` : aujourd'hui, en UTC.
    pub au: Option<String>,
    /// Jeu de règles externe (TOML versionné) ; `None` : le jeu livré. Le jeu appliqué est rangé une fois, avec sa
    /// version, son empreinte et sa ligne de journal ; une version déjà rangée avec un autre contenu est refusée.
    pub regles: Option<PathBuf>,
}

/// Transactions des relevés, par pays et par jour.
type Jours = BTreeMap<(String, String), Vec<TransactionPdf>>;

/// Lignes rangées de l'export, chacune gardée dans son texte JSON et analysée quand il le faut : l'arbre de tout
/// l'export ne tient jamais en mémoire.
type Rangees = Vec<Box<RawValue>>;

/// Export rapproché : sa lecture et ses anomalies de lecture ; ses lignes sont tenues à part ([`Rangees`]).
struct ExportUtilise {
    id: i64,
    piece_sha256: String,
    anomalies: Vec<Value>,
}

/// Relevé utilisé : sa lecture et son pays ; ses transactions sont déjà placées par jour.
struct ReleveUtilise {
    id: i64,
    piece_sha256: String,
    pays: Value,
}

fn texte(objet: &Value, champ: &str, ou: &str) -> Result<String, String> {
    objet[champ].as_str().map(str::to_owned).ok_or_else(|| format!("{ou} : champ {champ} absent du résultat rangé"))
}

fn texte_facultatif(objet: &Value, champ: &str) -> Option<String> {
    objet[champ].as_str().map(str::to_owned)
}

fn decimal(objet: &Value, champ: &str, ou: &str) -> Result<Decimal, String> {
    let ecrit = texte(objet, champ, ou)?;
    Decimal::from_str(&ecrit).map_err(|_| format!("{ou} : champ {champ} « {ecrit} » qui n'est pas un montant"))
}

fn decimal_facultatif(objet: &Value, champ: &str, ou: &str) -> Result<Option<Decimal>, String> {
    if objet[champ].is_null() {
        Ok(None)
    } else {
        decimal(objet, champ, ou).map(Some)
    }
}

fn textes(objet: &Value, champ: &str, ou: &str) -> Result<Vec<String>, String> {
    let absent = || format!("{ou} : champ {champ} absent ou mal formé dans le résultat rangé");
    let liste = objet[champ].as_array().ok_or_else(absent)?;
    liste.iter().map(|valeur| valeur.as_str().map(str::to_owned).ok_or_else(absent)).collect()
}

fn liste<'a>(objet: &'a Value, champ: &str, ou: &str) -> Result<&'a Vec<Value>, String> {
    objet[champ].as_array().ok_or_else(|| format!("{ou} : liste {champ} absente du résultat rangé"))
}

/// Dernière lecture rangée de la pièce, si c'est une lecture entière du format attendu.
fn lecture_utilisable(depot: &Depot, sha256: &str, formats: &[&str], role: &str) -> Result<LectureRangee, String> {
    let lecture = depot
        .derniere_lecture(sha256)
        .map_err(|erreur| format!("{role} {sha256} illisible dans la base : {erreur}"))?
        .ok_or_else(|| format!("{role} {sha256} inconnu de la base : le lire d'abord avec --base"))?;
    if !formats.contains(&lecture.format.as_str()) {
        let attendus = formats.join(" ou ");
        return Err(format!("{role} {sha256} : pièce lue au format {}, {attendus} attendu", lecture.format));
    }
    if lecture.etat != "lu" {
        let motif = lecture.motif.as_deref().unwrap_or("motif inconnu");
        return Err(format!("{role} {sha256} : sa dernière lecture est un rejet ({motif}) ; rien n'est rapproché"));
    }
    Ok(lecture)
}

/// Lecture de l'export décomposée : ses lignes, gardées chacune dans son texte, et ses anomalies de lecture. Le
/// texte rangé n'est analysé en entier qu'à son premier niveau.
fn decomposer_l_export(lecture: LectureRangee) -> Result<(ExportUtilise, Rangees), String> {
    let LectureRangee { id, piece_sha256, resultat, .. } = lecture;
    let champs: BTreeMap<String, &RawValue> = serde_json::from_str(resultat.as_str())
        .map_err(|erreur| format!("export : résultat rangé illisible : {erreur}"))?;
    let champ = |nom: &str| champs.get(nom).map(|brut| brut.get());
    let rangees = champ("lignes")
        .and_then(|brut| serde_json::from_str::<Rangees>(brut).ok())
        .ok_or_else(|| "export : liste lignes absente du résultat rangé".to_owned())?;
    let anomalies = champ("anomalies")
        .and_then(|brut| serde_json::from_str::<Vec<Value>>(brut).ok())
        .ok_or_else(|| "export : liste anomalies absente du résultat rangé".to_owned())?;
    Ok((ExportUtilise { id, piece_sha256, anomalies }, rangees))
}

/// Ligne rangée de l'export, analysée.
fn ligne_analysee(rangee: &RawValue) -> Result<Value, String> {
    serde_json::from_str(rangee.get()).map_err(|erreur| format!("export : ligne rangée illisible : {erreur}"))
}

/// Lignes de l'export, telles que sa lecture les a rangées.
fn lignes_de(rangees: &[Box<RawValue>]) -> Result<Vec<LigneXls>, String> {
    let ou = "export";
    rangees
        .iter()
        .map(|brute| {
            let rangee = ligne_analysee(brute)?;
            let rangee = &rangee;
            Ok(LigneXls {
                code_titre: texte(rangee, "code_titre", ou)?,
                date_reglement: texte(rangee, "date_reglement", ou)?,
                montant_cash: decimal(rangee, "montant_cash", ou)?,
                bic_svt: texte(rangee, "bic_svt", ou)?,
                code_sygma_svt: texte(rangee, "code_sygma_svt", ou)?,
                pays: texte(rangee, "pays", ou)?,
            })
        })
        .collect()
}

/// Anomalies de la lecture de l'export, telles qu'elles ont été rangées, sans sévérité.
fn anomalies_de_l_export(export: &ExportUtilise) -> Result<Vec<Anomalie>, String> {
    let ou = "anomalie de lecture de l'export";
    export
        .anomalies
        .iter()
        .map(|rangee| {
            Ok(Anomalie {
                type_anomalie: texte(rangee, "type_anomalie", ou)?,
                code_titre: texte_facultatif(rangee, "code_titre"),
                code_svt: texte_facultatif(rangee, "code_svt"),
                bic_svt: texte_facultatif(rangee, "bic_svt"),
                montant_xls: decimal_facultatif(rangee, "montant_xls", ou)?,
                montant_pdf: decimal_facultatif(rangee, "montant_pdf", ou)?,
                ecart: decimal_facultatif(rangee, "ecart", ou)?,
                nrt: texte_facultatif(rangee, "nrt"),
                detail: texte(rangee, "detail", ou)?,
                date_operation: texte_facultatif(rangee, "date_operation"),
                severite: None,
                regle_severite: None,
            })
        })
        .collect()
}

/// Transaction d'un relevé telle que sa lecture l'a rangée, compte enrichi avec le référentiel SVT s'il y en a un.
fn transaction_de(rangee: &Value, ou: &str, referentiel: Option<&Referentiel>) -> Result<TransactionPdf, String> {
    let lue = TransactionPdf {
        nrt: texte(rangee, "nrt", ou)?,
        compte_contrepartie: texte(rangee, "compte_contrepartie", ou)?,
        montant_debit: decimal(rangee, "montant_debit", ou)?,
        montant_credit: decimal(rangee, "montant_credit", ou)?,
        montants_illisibles: textes(rangee, "montants_illisibles", ou)?,
        montants_hors_plafond: textes(rangee, "montants_hors_plafond", ou)?,
        source_resolution: None,
    };
    Ok(match referentiel {
        Some(fiches) => {
            let (libelle, bic) = (texte(rangee, "libelle_brut", ou)?, texte(rangee, "bic_brut", ou)?);
            enrichir_avec_referentiel(&lue, &libelle, &bic, fiches)
        }
        None => enrichir_sans_referentiel(&lue),
    })
}

/// Place les transactions du relevé dans les `jours`, par pays et par jour, compte enrichi avec le référentiel ;
/// de sa lecture ne restent que son numéro, son empreinte et son pays. Un relevé sans pays reconnu, une
/// transaction sans date, ou deux relevés qui couvrent le même pays le même jour sont refusés : le rapprochement de
/// ce jour serait ambigu.
fn placer_le_releve(
    lecture: LectureRangee,
    referentiel: Option<&Referentiel>,
    jours: &mut Jours,
) -> Result<ReleveUtilise, String> {
    let ou = format!("relevé {}", lecture.piece_sha256);
    let resultat: Value = serde_json::from_str(lecture.resultat.as_str())
        .map_err(|erreur| format!("{ou} : résultat rangé illisible : {erreur}"))?;
    let pays = texte_facultatif(&resultat, "pays").ok_or_else(|| {
        format!("{ou} : pays non reconnu à la lecture ; ses transactions ne peuvent pas être placées")
    })?;
    let mut du_releve = Jours::new();
    for rangee in liste(&resultat, "transactions", &ou)? {
        let date = texte(rangee, "date", &ou)?;
        if Date::depuis_jj_mm_aaaa(&date).is_none() {
            return Err(format!("{ou} : transaction à la date « {date} », JJ/MM/AAAA attendu"));
        }
        du_releve.entry((pays.clone(), date)).or_default().push(transaction_de(rangee, &ou, referentiel)?);
    }
    for (jour, transactions) in du_releve {
        if jours.contains_key(&jour) {
            return Err(format!("{ou} : un autre relevé couvre déjà {} / {} ; rien n'est rapproché", jour.0, jour.1));
        }
        jours.insert(jour, transactions);
    }
    Ok(ReleveUtilise { id: lecture.id, piece_sha256: lecture.piece_sha256, pays: resultat["pays"].clone() })
}

/// Ce que le rapprochement s'applique à.
struct Entrees<'a> {
    export: &'a ExportUtilise,
    releves: &'a [ReleveUtilise],
    jeu: &'a JeuRegles,
    /// Référentiel SVT courant de la base, s'il y en a un.
    referentiel: Option<&'a ReferentielCourant>,
    date_reference: &'a str,
    aujourd_hui: Date,
}

/// Feuille de l'export : pays et code titre.
type Feuille = (String, String);

/// Ce que le contrôle des codes SVT des lignes a trouvé (étape 1).
#[derive(Default)]
struct ControleDesSvt {
    anomalies: Vec<Anomalie>,
    bloquees: BTreeSet<Feuille>,
    inconnus: BTreeSet<String>,
}

/// Ce que le rapprochement a trouvé.
struct Calcul {
    /// Toutes les lignes de l'export, dans son ordre ; une ligne bloquée ou en attente n'est pas rapprochée.
    lignes: Vec<LigneRapprochee>,
    anomalies: Vec<Anomalie>,
    jours_sans_ligne: Vec<Value>,
    bloquees: BTreeSet<Feuille>,
    svt_inconnus: BTreeSet<String>,
    /// Compteurs des lignes rapprochables, celles que la référence garde.
    resume: Resume,
}

fn feuille_de(ligne: &LigneXls) -> Feuille {
    (ligne.pays.clone(), ligne.code_titre.clone())
}

/// Étape 1 : code SVT de chaque ligne contrôlé contre le référentiel, anomalie datée du jour de la ligne.
fn controler_les_svt(lignes: &[LigneXls], referentiel: &Referentiel) -> ControleDesSvt {
    let mut controle = ControleDesSvt::default();
    for ligne in lignes {
        let issue = controler_svt(&ligne.code_sygma_svt, &ligne.bic_svt, referentiel);
        let inconnu = issue.anomalie.as_ref().is_some_and(|anomalie| anomalie.type_anomalie == "SVT_INCONNU");
        controle.anomalies.extend(
            issue.anomalie.map(|anomalie| Anomalie { date_operation: Some(ligne.date_reglement.clone()), ..anomalie }),
        );
        if issue.bloque {
            controle.bloquees.insert(feuille_de(ligne));
            if inconnu {
                controle.inconnus.insert(ligne.code_sygma_svt.clone());
            }
        }
    }
    controle
}

fn calculer(entrees: &Entrees<'_>, rangees: &[Box<RawValue>], jours: &Jours) -> Result<Calcul, String> {
    let referentiel = entrees.referentiel.map(|courant| &courant.fiches);
    let lignes = lignes_de(rangees)?;
    let mut anomalies = anomalies_de_l_export(entrees.export)?;
    let controle = referentiel.map(|fiches| controler_les_svt(&lignes, fiches)).unwrap_or_default();
    anomalies.extend(controle.anomalies);
    // Un SVT absent du référentiel met tout en attente ; sinon seules les lignes des feuilles bloquées sont écartées
    let rapprochable =
        |ligne: &LigneXls| controle.inconnus.is_empty() && !controle.bloquees.contains(&feuille_de(ligne));
    let valides: Cow<'_, [LigneXls]> = if lignes.iter().all(rapprochable) {
        Cow::Borrowed(&lignes)
    } else {
        Cow::Owned(lignes.iter().filter(|ligne| rapprochable(ligne)).cloned().collect())
    };
    let du_jour = |pays: &str, date: &str| jours.get(&(pays.to_owned(), date.to_owned())).map(Vec::as_slice);
    let (rapprochees, du_rapprochement) = reconcilier_toutes(&valides, du_jour, entrees.jeu.tolerance_r1());
    let vises: BTreeSet<(String, String)> =
        rapprochees.iter().map(|l| (l.ligne.pays.clone(), l.ligne.date_reglement.clone())).collect();
    anomalies.extend(du_rapprochement);
    // Les transactions sans ligne d'un jour se cherchent parmi les NRT consommés par les lignes du pays : seules
    // les lignes rapprochées comptent, prises une fois par pays. Un jour sans relevé n'a aucune transaction.
    let mut rapprochees_par_pays: BTreeMap<&str, Vec<LigneRapprochee>> = BTreeMap::new();
    for ligne in rapprochees.iter().filter(|ligne| ligne.reconcilie()) {
        rapprochees_par_pays.entry(ligne.ligne.pays.as_str()).or_default().push(ligne.clone());
    }
    for (pays, date) in &vises {
        let Some(transactions) = du_jour(pays, date) else {
            continue;
        };
        let du_pays = rapprochees_par_pays.get(pays.as_str()).map_or(&[][..], Vec::as_slice);
        anomalies.extend(check_orphelins_pdf(pays, date, Some(transactions), du_pays));
    }
    drop(rapprochees_par_pays);
    let anomalies = anomalies.iter().map(|a| avec_severite(a, entrees.jeu, entrees.aujourd_hui)).collect();
    let jours_sans_ligne = jours
        .iter()
        .filter(|(jour, _)| !vises.contains(*jour))
        .map(|((pays, date), transactions)| {
            json!({
                "pays": pays,
                "date": date,
                "transactions": transactions.len(),
                "montants_refuses": transactions.iter().filter(|tx| tx.montant_refuse()).count(),
            })
        })
        .collect();
    let resume = resume_rapprochements(&rapprochees, entrees.jeu.tolerance_r1());
    // Toutes les lignes, dans l'ordre de l'export : les rapprochables avec leur issue, les autres non rapprochées
    let mut issues = rapprochees.into_iter();
    let toutes = lignes
        .into_iter()
        .map(|ligne| {
            let issue = if rapprochable(&ligne) { issues.next() } else { None };
            issue.unwrap_or(LigneRapprochee { ligne, rapprochement: None })
        })
        .collect();
    Ok(Calcul {
        lignes: toutes,
        anomalies,
        jours_sans_ligne,
        bloquees: controle.bloquees,
        svt_inconnus: controle.inconnus,
        resume,
    })
}

/// Ligne de l'export telle qu'elle a été rangée, avec son rapprochement et sa sévérité (absents : non rapprochée).
fn ligne_rendue(rangee: Value, ligne: &LigneRapprochee, bloquee: bool, entrees: &Entrees<'_>) -> Value {
    let rapprochement = ligne.rapprochement.as_ref();
    let severite = rapprochement.map(|r| {
        let date = Some(ligne.ligne.date_reglement.as_str());
        severite_rapprochement(r.regle, Some(r.cote.ecart), date, entrees.jeu, entrees.aujourd_hui)
    });
    let mut document = rangee;
    document["bloquee"] = json!(bloquee);
    document["reconcilie"] = json!(rapprochement.is_some());
    document["nrt"] = json!(rapprochement.map(|r| r.nrt.as_str()));
    document["montant_pdf"] = json!(rapprochement.map(|r| r.cote.montant_pdf.to_string()));
    document["sens_pdf"] = json!(rapprochement.map(|r| r.cote.sens.code()));
    document["ecart"] = json!(rapprochement.map(|r| r.cote.ecart.to_string()));
    document["regle"] = json!(rapprochement.map(|r| r.regle));
    document["tolerance"] = json!(rapprochement.map(|r| r.tolerance.to_string()));
    document["severite"] = json!(severite.as_ref().map(|(niveau, _)| niveau.code()));
    document["regle_severite"] = json!(severite.as_ref().map(|(_, regle)| regle.as_str()));
    document
}

/// Anomalie en entier, sous les noms de champs de la référence, avec sa sévérité.
fn anomalie_rendue(anomalie: &Anomalie) -> Value {
    let mut document = anomalie_de_lecture(anomalie);
    document["severite"] = json!(anomalie.severite.map(|niveau| niveau.code()));
    document["regle_severite"] = json!(anomalie.regle_severite);
    document
}

/// Anomalies du rapprochement, classées, telles qu'elles sont rangées et rendues.
fn anomalies_classees(anomalies: &[Anomalie]) -> Vec<AnomalieClassee> {
    anomalies
        .iter()
        .map(|anomalie| {
            let contenu = anomalie_rendue(anomalie);
            AnomalieClassee {
                type_anomalie: contenu["type_anomalie"].as_str().unwrap_or_default().to_owned(),
                severite: contenu["severite"].as_str().unwrap_or_default().to_owned(),
                contenu,
            }
        })
        .collect()
}

/// Document du rapprochement, sans son bloc `enregistrement`, dans sa forme canonique. Chaque ligne est analysée,
/// rendue puis écrite à son tour, et relâchée aussitôt avec son texte rangé et son calcul : l'arbre du document
/// entier ne tient jamais en mémoire. Les `anomalies` sont celles qui sont rangées, dans le même ordre.
fn document_de(
    entrees: &Entrees<'_>,
    calcul: Calcul,
    rangees: Rangees,
    anomalies: &[AnomalieClassee],
) -> Result<JsonCanonique, String> {
    let canonique = |valeur: &Value, nom: &str| JsonCanonique::de(valeur, nom).map_err(|erreur| erreur.to_string());
    let (export, jeu) = (entrees.export, entrees.jeu);
    let releves: Vec<Value> = entrees
        .releves
        .iter()
        .map(|r| json!({ "sha256": r.piece_sha256, "lecture_id": r.id, "pays": r.pays }))
        .collect();
    let lignes = JsonCanonique::tableau_essaye(rangees.into_iter().zip(calcul.lignes).map(|(brute, ligne)| {
        let bloquee = calcul.bloquees.contains(&feuille_de(&ligne.ligne));
        canonique(&ligne_rendue(ligne_analysee(&brute)?, &ligne, bloquee, entrees), "lignes")
    }))?;
    let anomalies = JsonCanonique::tableau_essaye(anomalies.iter().map(|a| canonique(&a.contenu, "anomalies")))?;
    let resume = &calcul.resume;
    let referentiel = match entrees.referentiel {
        None => json!({ "etat": "absent" }),
        Some(courant) => json!({
            "etat": "utilise",
            "referentiel_id": courant.enregistre.id,
            "sha256": courant.enregistre.sha256,
            "nombre": courant.enregistre.nombre,
        }),
    };
    let bloquees: Vec<Value> =
        calcul.bloquees.iter().map(|(pays, code_titre)| json!({ "pays": pays, "code_titre": code_titre })).collect();
    let entete = json!({
        "etat": if calcul.svt_inconnus.is_empty() { "fait" } else { "en_attente_svt" },
        "export": { "sha256": export.piece_sha256, "lecture_id": export.id },
        "releves": releves,
        "regles": { "version": jeu.version(), "sha256": jeu.sha256(), "tolerance_r1": jeu.tolerance_r1().to_string() },
        "date_reference": entrees.date_reference,
        "referentiel_svt": referentiel,
        "svt_inconnus": calcul.svt_inconnus,
        "feuilles_bloquees": bloquees,
        "jours_de_releve_sans_ligne": calcul.jours_sans_ligne,
        "resume": {
            "nb_rapproches_exacts": resume.nb_rapproches_exacts,
            "nb_rapproches_dans_tolerance": resume.nb_rapproches_dans_tolerance,
            "somme_ecarts_absolus": resume.somme_ecarts_absolus.to_string(),
            "tolerance": resume.tolerance.to_string(),
            "regle": resume.regle,
        },
    });
    let mut champs = vec![("lignes", lignes), ("anomalies", anomalies)];
    for (nom, valeur) in entete.as_object().into_iter().flatten() {
        champs.push((nom.as_str(), canonique(valeur, nom)?));
    }
    JsonCanonique::objet(champs).map_err(|erreur| erreur.to_string())
}

/// Range le jeu de règles, puis le rapprochement, faits par `acteur` ; rend le bloc `enregistrement`.
fn ranger(
    depot: &mut Depot,
    acteur: &Acteur<'_>,
    entrees: &Entrees<'_>,
    document: &JsonCanonique,
    anomalies: &[AnomalieClassee],
) -> Result<Value, ErreurCommande> {
    let non_range = |erreur: rc_store::ErreurStore| {
        erreur_du_store("rapprochement non enregistré, aucun rapprochement n'est retenu", &erreur)
    };
    let jeu = entrees.jeu;
    depot.enregistrer_jeu(acteur, jeu.version(), jeu.sha256(), jeu.contenu()).map_err(non_range)?;
    let releves: Vec<i64> = entrees.releves.iter().map(|releve| releve.id).collect();
    let nouveau = NouveauRapprochement {
        referentiel_id: entrees.referentiel.map(|courant| courant.enregistre.id),
        export_lecture_id: entrees.export.id,
        releves: &releves,
        jeu_sha256: jeu.sha256(),
        date_reference: entrees.date_reference,
        resultat: document,
        anomalies,
    };
    let (etat, rapprochement_id, audit_seq) = match depot.enregistrer_rapprochement(acteur, &nouveau) {
        Ok(RapprochementRange::Nouveau { rapprochement_id, audit_seq }) => ("nouveau", rapprochement_id, audit_seq),
        Ok(RapprochementRange::DejaEnregistre { rapprochement_id, audit_seq }) => {
            ("deja_enregistre", rapprochement_id, audit_seq)
        }
        Err(erreur) => return Err(non_range(erreur)),
    };
    Ok(json!({ "etat": etat, "rapprochement_id": rapprochement_id, "audit_seq": audit_seq }))
}

/// Rapproche l'export avec les relevés, depuis la base, et range le résultat. Rend le document de sortie et le code
/// de sortie : 0 sans anomalie, 2 avec. L'erreur est celle d'une base absente ou inutilisable, d'une pièce
/// inconnue, rejetée ou du mauvais format, d'un résultat rangé illisible, d'un verrou de l'opérateur refusé
/// (code 4), d'un référentiel changé par un import concurrent (code 3) ou d'un rangement refusé : dans tous ces cas
/// aucun document n'est rendu et aucun rapprochement n'est rangé. Le bloc `instance` (mode, auteur) est ajouté
/// au document après le rangement : il n'entre pas dans le résultat rangé ni dans son idempotence.
pub fn rapprocher(demande: &DemandeDeRapprochement, operateur: &Operateur) -> Result<(Document, u8), ErreurCommande> {
    let date_reference = demande.au.clone().unwrap_or_else(|| chrono::Utc::now().format("%d/%m/%Y").to_string());
    let aujourd_hui = Date::depuis_jj_mm_aaaa(&date_reference)
        .ok_or_else(|| format!("date de référence invalide « {date_reference} » : JJ/MM/AAAA attendu"))?;
    if !demande.base.is_file() {
        let base = demande.base.display();
        return Err(format!("base '{base}' introuvable : lire d'abord l'export et les relevés avec --base").into());
    }
    controler_avant_ouverture(operateur)?;
    let mut depot = ouvrir(&demande.base)?;
    let instance = verrouiller(&mut depot, operateur)?;
    let jeu = match &demande.regles {
        Some(chemin) => rc_rules::charger_regles(chemin)
            .map_err(|erreur| format!("jeu de règles '{}' refusé : {}", chemin.display(), erreur.0))?,
        None => rc_rules::jeu_livre().map_err(|erreur| format!("jeu de règles livré invalide : {}", erreur.0))?,
    };
    let (export, rangees) =
        decomposer_l_export(lecture_utilisable(&depot, &demande.export, &rc_store::FORMATS_EXPORT, "export")?)?;
    let referentiel = referentiel_courant(&depot)?;
    let fiches = referentiel.as_ref().map(|courant| &courant.fiches);
    let mut jours = Jours::new();
    let releves = demande
        .releves
        .iter()
        .map(|sha256| placer_le_releve(lecture_utilisable(&depot, sha256, &["pdf"], "relevé")?, fiches, &mut jours))
        .collect::<Result<Vec<_>, _>>()?;
    let entrees = Entrees {
        export: &export,
        releves: &releves,
        jeu: &jeu,
        referentiel: referentiel.as_ref(),
        date_reference: &date_reference,
        aujourd_hui,
    };
    let calcul = calculer(&entrees, &rangees, &jours)?;
    drop(jours);
    let code = if calcul.anomalies.is_empty() { CODE_LU } else { CODE_REJET };
    let anomalies = anomalies_classees(&calcul.anomalies);
    let document = document_de(&entrees, calcul, rangees, &anomalies)?;
    instance.declarer(&mut depot)?;
    let enregistrement = ranger(&mut depot, &instance.acteur(), &entrees, &document, &anomalies)?;
    drop(anomalies);
    // Rendu dans sa forme rangée, sans être relu : les blocs hors du résultat rangé viennent après les siens
    let mut ecrit = document.into_string().into_bytes();
    ajouter_le_champ(&mut ecrit, "enregistrement", &enregistrement)?;
    ajouter_le_champ(&mut ecrit, "instance", &instance.bloc())?;
    Ok((Document::Ecrit(ecrit), code))
}
