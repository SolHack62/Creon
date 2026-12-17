//! Les cinq vues du classeur : en-têtes fixes, une ligne de cellules typées par fait.

use serde_json::Value;

use crate::cellule::Cellule;
use crate::document::Elements;
use crate::lecture::Objet;
use crate::{ErreurReport, LigneJournal, PieceUtilisee, Restitution, FEUILLES};

/// Lignes d'une feuille, faites une à une au moment de les écrire : les cellules de tout le classeur ne sont
/// jamais tenues ensemble en mémoire, en plus de ce que le classeur en garde.
pub(crate) type Lignes<'a> = Box<dyn Iterator<Item = Result<Vec<Cellule>, ErreurReport>> + 'a>;

/// Feuille prête à écrire.
pub(crate) struct Vue<'a> {
    pub(crate) nom: &'static str,
    pub(crate) entetes: &'static [&'static str],
    /// Nombre de lignes, sans l'en-tête.
    pub(crate) nombre: usize,
    pub(crate) lignes: Lignes<'a>,
}

/// Nature d'une colonne de la synthèse.
#[derive(Clone, Copy)]
enum Genre {
    Texte,
    Montant,
    /// Somme de montants : en nombre si une cellule la rend exactement, sinon en texte exact (voir
    /// [`Cellule::total`]).
    Total,
    Entier,
    Date,
}

/// Colonnes de la synthèse : en-tête, clé du document de synthèse, nature.
const SYNTHESE: [(&str, &str, Genre); 37] = [
    ("Rapprochement_id", "rapprochement_id", Genre::Entier),
    ("Etat", "etat", Genre::Texte),
    ("Mode", "mode", Genre::Texte),
    ("Acteur", "acteur", Genre::Texte),
    ("Fait_UTC", "fait_utc", Genre::Texte),
    ("Date_reference", "date_reference", Genre::Date),
    ("Export_SHA256", "export_sha256", Genre::Texte),
    ("Nb_releves", "nb_releves", Genre::Entier),
    ("Regles_version", "regles_version", Genre::Entier),
    ("Regles_SHA256", "regles_sha256", Genre::Texte),
    ("Tolerance_R1", "tolerance_r1", Genre::Montant),
    ("Referentiel_SVT", "referentiel_svt", Genre::Texte),
    ("Referentiel_SHA256", "referentiel_sha256", Genre::Texte),
    ("Referentiel_fiches", "referentiel_fiches", Genre::Entier),
    ("Nb_lignes", "nb_lignes", Genre::Entier),
    ("Nb_rapprochees", "nb_rapprochees", Genre::Entier),
    ("Nb_rapproches_exacts", "nb_rapproches_exacts", Genre::Entier),
    ("Nb_rapproches_dans_tolerance", "nb_rapproches_dans_tolerance", Genre::Entier),
    ("Nb_non_rapprochees", "nb_non_rapprochees", Genre::Entier),
    ("Nb_bloquees", "nb_bloquees", Genre::Entier),
    ("Nb_feuilles_bloquees", "nb_feuilles_bloquees", Genre::Entier),
    ("Nb_svt_inconnus", "nb_svt_inconnus", Genre::Entier),
    ("Nb_anomalies", "nb_anomalies", Genre::Entier),
    ("Somme_ecarts_absolus", "somme_ecarts_absolus", Genre::Total),
    ("Nb_dates_en_texte", "nb_dates_en_texte", Genre::Entier),
    ("Journal_seq", "journal_seq", Genre::Entier),
    ("Journal_empreinte", "journal_empreinte", Genre::Texte),
    ("Montant_total_export", "montant_total_export", Genre::Total),
    ("Montant_rapproche", "montant_rapproche", Genre::Total),
    ("Taux_rapprochement_nombre", "taux_rapprochement_nombre", Genre::Montant),
    ("Taux_rapprochement_valeur", "taux_rapprochement_valeur", Genre::Montant),
    ("Limite_referentiel", "limite_referentiel", Genre::Texte),
    ("Duree_ms", "duree_ms", Genre::Entier),
    ("Vitesse_lignes_par_seconde", "vitesse_lignes_par_seconde", Genre::Montant),
    ("Temps_manuel_reference_ms_par_ligne", "temps_manuel_reference_ms_par_ligne", Genre::Entier),
    ("Temps_manuel_estime_ms", "temps_manuel_estime_ms", Genre::Entier),
    ("Gain_temps_ms", "gain_temps_ms", Genre::Entier),
];

const ENTETES_SYNTHESE: [&str; 37] = {
    let mut entetes = [""; 37];
    let mut rang = 0;
    while rang < SYNTHESE.len() {
        entetes[rang] = SYNTHESE[rang].0;
        rang += 1;
    }
    entetes
};

const ENTETES_RAPPROCHEMENTS: [&str; 24] = [
    "Rang",
    "Pays",
    "Code_titre",
    "Famille",
    "Serie",
    "Num_emission",
    "Code_operation",
    "Date_reglement",
    "Quantite",
    "Value",
    "Montant_cash",
    "Code_SVT",
    "BIC_SVT",
    "Statut",
    "Bloquee",
    "Reconcilie",
    "NRT",
    "Montant_PDF",
    "Sens_PDF",
    "Ecart",
    "Regle",
    "Tolerance",
    "Severite",
    "Regle_severite",
];

const ENTETES_ANOMALIES: [&str; 13] = [
    "Rang",
    "Type_anomalie",
    "Severite",
    "Regle_severite",
    "Code_titre",
    "Code_SVT",
    "BIC_SVT",
    "Montant_XLS",
    "Montant_PDF",
    "Ecart",
    "NRT",
    "Date_operation",
    "Detail",
];

const ENTETES_JOURNAL: [&str; 10] = [
    "Seq",
    "Horodatage_UTC",
    "Acteur",
    "Role",
    "Action",
    "Type_objet",
    "Objet",
    "Charge_JSON",
    "Empreinte_precedente",
    "Empreinte",
];

const ENTETES_PIECES: [&str; 9] =
    ["Role", "Lecture_id", "SHA256", "Nom_initial", "Taille_octets", "Format", "Etat", "Lue_UTC", "Audit_seq"];

/// Les cinq vues, dans l'ordre de [`FEUILLES`].
pub(crate) fn vues<'a>(restitution: &'a Restitution, synthese: &Value) -> Result<[Vue<'a>; 5], ErreurReport> {
    let (lignes, anomalies) = (restitution.document.elements("lignes")?, restitution.document.elements("anomalies")?);
    let journal = &restitution.journal;
    let pieces = &restitution.pieces;
    Ok([
        Vue {
            nom: FEUILLES[0],
            entetes: &ENTETES_SYNTHESE,
            nombre: 1,
            lignes: Box::new(std::iter::once(ligne_de_synthese(synthese))),
        },
        Vue {
            nom: FEUILLES[1],
            entetes: &ENTETES_RAPPROCHEMENTS,
            nombre: lignes.len(),
            lignes: lignes_de(lignes, rapprochement),
        },
        Vue {
            nom: FEUILLES[2],
            entetes: &ENTETES_ANOMALIES,
            nombre: anomalies.len(),
            lignes: lignes_de(anomalies, anomalie),
        },
        Vue {
            nom: FEUILLES[3],
            entetes: &ENTETES_JOURNAL,
            nombre: journal.len(),
            lignes: Box::new(journal.iter().map(|ligne| Ok(ligne_de_journal(ligne)))),
        },
        Vue {
            nom: FEUILLES[4],
            entetes: &ENTETES_PIECES,
            nombre: pieces.len(),
            lignes: Box::new(pieces.iter().map(piece)),
        },
    ])
}

fn ligne_de_synthese(synthese: &Value) -> Result<Vec<Cellule>, ErreurReport> {
    let objet = Objet::de(synthese, "synthese")?;
    SYNTHESE
        .iter()
        .map(|&(_, cle, genre)| {
            Ok(match genre {
                Genre::Texte => Cellule::texte(objet.texte_ou_nul(cle)?),
                Genre::Montant => Cellule::montant(objet.texte_ou_nul(cle)?),
                Genre::Total => Cellule::total(objet.texte_ou_nul(cle)?),
                Genre::Date => Cellule::date(objet.texte_ou_nul(cle)?),
                Genre::Entier => match synthese.get(cle) {
                    Some(Value::Null) => Cellule::Vide,
                    _ => Cellule::Entier(objet.entier(cle)?),
                },
            })
        })
        .collect()
}

/// Une ligne par élément du tableau, précédée de son rang (1 : premier) ; chaque élément est analysé au moment
/// d'écrire sa ligne, puis relâché.
fn lignes_de<'a>(
    elements: Elements<'a>,
    ligne: fn(i64, &Objet<'_>) -> Result<Vec<Cellule>, ErreurReport>,
) -> Lignes<'a> {
    Box::new(
        elements
            .analyses()
            .zip(1_i64..)
            .map(move |((chemin, element), rang)| ligne(rang, &Objet::de(&element?, chemin)?)),
    )
}

fn rapprochement(rang: i64, ligne: &Objet<'_>) -> Result<Vec<Cellule>, ErreurReport> {
    let texte = |champ| ligne.texte_ou_nul(champ).map(Cellule::texte);
    let montant = |champ| ligne.texte_ou_nul(champ).map(Cellule::montant);
    Ok(vec![
        Cellule::Entier(rang),
        texte("pays")?,
        texte("code_titre")?,
        texte("famille")?,
        texte("serie")?,
        texte("num_emission")?,
        texte("code_operation")?,
        Cellule::date(ligne.texte_ou_nul("date_reglement")?),
        montant("qty_titre")?,
        montant("value")?,
        Cellule::Montant(ligne.texte("montant_cash")?.to_owned()),
        texte("code_sygma_svt")?,
        texte("bic_svt")?,
        texte("status")?,
        Cellule::Booleen(ligne.booleen("bloquee")?),
        Cellule::Booleen(ligne.booleen("reconcilie")?),
        texte("nrt")?,
        montant("montant_pdf")?,
        texte("sens_pdf")?,
        montant("ecart")?,
        texte("regle")?,
        montant("tolerance")?,
        texte("severite")?,
        texte("regle_severite")?,
    ])
}

fn anomalie(rang: i64, anomalie: &Objet<'_>) -> Result<Vec<Cellule>, ErreurReport> {
    let texte = |champ| anomalie.texte_ou_nul(champ).map(Cellule::texte);
    let montant = |champ| anomalie.texte_ou_nul(champ).map(Cellule::montant);
    Ok(vec![
        Cellule::Entier(rang),
        Cellule::Texte(anomalie.texte("type_anomalie")?.to_owned()),
        texte("severite")?,
        texte("regle_severite")?,
        texte("code_titre")?,
        texte("code_svt")?,
        texte("bic_svt")?,
        montant("montant_xls")?,
        montant("montant_pdf")?,
        montant("ecart")?,
        texte("nrt")?,
        Cellule::date(anomalie.texte_ou_nul("date_operation")?),
        Cellule::Texte(anomalie.texte("detail")?.to_owned()),
    ])
}

fn ligne_de_journal(ligne: &LigneJournal) -> Vec<Cellule> {
    let texte = |valeur: &str| Cellule::Texte(valeur.to_owned());
    vec![
        Cellule::Entier(ligne.seq),
        texte(&ligne.ts_utc),
        texte(&ligne.actor),
        texte(&ligne.role),
        texte(&ligne.action),
        texte(&ligne.object_type),
        texte(&ligne.object_id),
        texte(&ligne.payload_json),
        texte(&ligne.prev_hash),
        texte(&ligne.hash),
    ]
}

fn piece(piece: &PieceUtilisee) -> Result<Vec<Cellule>, ErreurReport> {
    let texte = |valeur: &str| Cellule::Texte(valeur.to_owned());
    let taille = i64::try_from(piece.taille).map_err(|_| {
        ErreurReport::Document(format!("lecture {} : taille {} hors bornes", piece.lecture_id, piece.taille))
    })?;
    Ok(vec![
        texte(&piece.role),
        Cellule::Entier(piece.lecture_id),
        texte(&piece.sha256),
        texte(&piece.nom),
        Cellule::Entier(taille),
        texte(&piece.format),
        texte(&piece.etat),
        texte(&piece.lue_utc),
        Cellule::Entier(piece.audit_seq),
    ])
}
