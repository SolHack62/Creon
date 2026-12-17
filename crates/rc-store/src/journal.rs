//! Journal d'audit chaîné, en ajout seul (portage de `crct-backend/app/services/audit.py`, C3).
//!
//! - Une ligne s'ajoute dans la transaction de l'acte qu'elle trace : l'acte et sa ligne sont validés ensemble, ou
//!   aucun des deux (échec fermé).
//! - `hash` est le SHA-256 du JSON canonique (clés triées, sans espaces) des autres champs, `prev_hash` compris. La
//!   première ligne a pour `prev_hash` 64 zéros. Mêmes noms de champs et même forme que la référence : un journal
//!   écrit par l'une se vérifie par l'autre.
//! - Aucun secret dans la charge : une clé qui peut en porter un est refusée ; dans les textes, jetons, IBAN et
//!   suites de 8 chiffres ou plus sont masqués, sauf sous une clé d'empreinte ou d'identifiant technique.
//! - Les numéros se suivent sans trou : la transaction d'écriture tient le verrou de la base avant de lire le
//!   dernier numéro.

use regex::{Captures, Regex};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::erreur::ErreurStore;
use crate::{Acteur, Depot};

/// `prev_hash` de la première ligne du journal.
pub const HASH_GENESE: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Longueur maximale de l'identifiant d'objet, en caractères.
const IDENTIFIANT_MAX: usize = 128;
/// Parties de clé qui annoncent un secret.
const CLES_INTERDITES: [&str; 5] = ["token", "authorization", "password", "secret", "api_key"];
/// Fins de clé jamais masquées : empreintes et identifiants techniques.
const CLES_NON_MASQUEES: [&str; 3] = ["sha256", "_id", "hash"];

/// SHA-256 en hexadécimal minuscule.
pub(crate) fn sha256_hex(octets: &[u8]) -> String {
    en_hexadecimal(Sha256::digest(octets).as_slice())
}

/// Octets d'une empreinte en hexadécimal minuscule.
pub(crate) fn en_hexadecimal(empreinte: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    empreinte
        .iter()
        .flat_map(|octet| [HEX[usize::from(octet >> 4)], HEX[usize::from(octet & 0x0f)]])
        .map(char::from)
        .collect()
}

/// Heure UTC courante, à la microseconde, suffixe `Z` : le format de la référence.
pub(crate) fn maintenant_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

fn ecrire_canonique(valeur: &Value, sortie: &mut String) {
    match valeur {
        Value::Object(champs) => {
            let mut tries: Vec<(&String, &Value)> = champs.iter().collect();
            tries.sort_by(|a, b| a.0.cmp(b.0));
            sortie.push('{');
            for (rang, (cle, contenu)) in tries.into_iter().enumerate() {
                if rang > 0 {
                    sortie.push(',');
                }
                sortie.push_str(&Value::String(cle.clone()).to_string());
                sortie.push(':');
                ecrire_canonique(contenu, sortie);
            }
            sortie.push('}');
        }
        Value::Array(elements) => {
            sortie.push('[');
            for (rang, element) in elements.iter().enumerate() {
                if rang > 0 {
                    sortie.push(',');
                }
                ecrire_canonique(element, sortie);
            }
            sortie.push(']');
        }
        feuille => sortie.push_str(&feuille.to_string()),
    }
}

/// JSON canonique : clés triées par point de code, aucun espace, caractères non ASCII écrits tels quels. C'est la
/// forme de `json.dumps(sort_keys=True, separators=(",", ":"), ensure_ascii=False)` de la référence, sauf pour les
/// nombres non entiers ou hors de 64 bits, écrits autrement : le journal et les lectures les refusent.
pub fn canonique(valeur: &Value) -> String {
    let mut sortie = String::new();
    ecrire_canonique(valeur, &mut sortie);
    sortie
}

/// Texte JSON en forme canonique ([`canonique`]), sans nombre non entier ni hors de 64 bits. Il ne se fait que par
/// [`JsonCanonique::de`] ou en composant des formes canoniques ([`JsonCanonique::objet`],
/// [`JsonCanonique::tableau`]) : sa forme est garantie par construction, sans relire le texte. Un gros document se
/// compose ainsi partie par partie, sans jamais tenir en mémoire l'arbre `Value` de l'ensemble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonCanonique(String);

impl JsonCanonique {
    /// Forme canonique de `valeur`, refusée si elle porte un nombre non entier ou hors de 64 bits : son écriture
    /// canonique ne serait pas garantie. `nom` nomme la valeur dans le message.
    pub fn de(valeur: &Value, nom: &str) -> Result<Self, ErreurStore> {
        sans_nombre_non_entier(valeur, nom)?;
        Ok(Self(canonique(valeur)))
    }

    /// Tableau des `elements`, dans l'ordre donné.
    pub fn tableau(elements: impl IntoIterator<Item = JsonCanonique>) -> Self {
        match Self::tableau_essaye(elements.into_iter().map(Ok::<_, std::convert::Infallible>)) {
            Ok(tableau) => tableau,
            Err(jamais) => match jamais {},
        }
    }

    /// Tableau des `elements`, dans l'ordre donné, faits un à un à la demande : chacun est écrit puis relâché, et
    /// le premier refus arrête tout.
    pub fn tableau_essaye<E>(elements: impl IntoIterator<Item = Result<JsonCanonique, E>>) -> Result<Self, E> {
        let mut sortie = String::from("[");
        for (rang, element) in elements.into_iter().enumerate() {
            if rang > 0 {
                sortie.push(',');
            }
            sortie.push_str(&element?.0);
        }
        sortie.push(']');
        Ok(Self(sortie))
    }

    /// Objet des `champs`, triés par nom comme [`canonique`] les trie ; refusé si un nom est donné deux fois.
    pub fn objet(mut champs: Vec<(&str, JsonCanonique)>) -> Result<Self, ErreurStore> {
        champs.sort_by(|a, b| a.0.cmp(b.0));
        if let Some(double) = champs.windows(2).find(|paire| paire[0].0 == paire[1].0) {
            return Err(ErreurStore::Integrite(format!("champ « {} » donné deux fois", double[0].0)));
        }
        let mut sortie = String::from("{");
        for (rang, (nom, contenu)) in champs.into_iter().enumerate() {
            if rang > 0 {
                sortie.push(',');
            }
            sortie.push_str(&Value::String(nom.to_owned()).to_string());
            sortie.push(':');
            sortie.push_str(&contenu.0);
        }
        sortie.push('}');
        Ok(Self(sortie))
    }

    /// Texte relu de la base, dont l'empreinte rangée avec lui a été vérifiée : il a été rangé en forme canonique.
    pub(crate) fn rangee(texte: String) -> Self {
        Self(texte)
    }

    /// Texte canonique.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Texte canonique, rendu sans copie.
    pub fn into_string(self) -> String {
        self.0
    }
}

/// Champs d'une ligne du journal qui entrent dans son empreinte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChampsEvenement<'a> {
    /// Numéro de la ligne, à partir de 1, sans trou.
    pub seq: i64,
    /// Heure UTC de l'écriture.
    pub ts_utc: &'a str,
    /// Auteur de l'acte.
    pub actor: &'a str,
    /// Rôle de l'auteur.
    pub role: &'a str,
    /// Acte tracé, par exemple `piece.lecture`.
    pub action: &'a str,
    /// Type de l'objet de l'acte.
    pub object_type: &'a str,
    /// Identifiant de l'objet de l'acte.
    pub object_id: &'a str,
    /// Charge de l'événement, en JSON canonique.
    pub payload_json: &'a str,
    /// Empreinte de la ligne précédente.
    pub prev_hash: &'a str,
}

/// Empreinte d'une ligne : SHA-256 du JSON canonique de ses champs.
pub fn empreinte_evenement(champs: &ChampsEvenement<'_>) -> String {
    let objet = json!({
        "seq": champs.seq,
        "ts_utc": champs.ts_utc,
        "actor": champs.actor,
        "role": champs.role,
        "action": champs.action,
        "object_type": champs.object_type,
        "object_id": champs.object_id,
        "payload_json": champs.payload_json,
        "prev_hash": champs.prev_hash,
    });
    sha256_hex(canonique(&objet).as_bytes())
}

/// Masque un numéro de compte : seuls les 4 derniers caractères restent lisibles.
pub fn masquer_compte(compte: &str) -> String {
    let longueur = compte.chars().count();
    let masques = if longueur <= 4 { longueur } else { longueur - 4 };
    "*".repeat(masques) + &compte.chars().skip(masques).collect::<String>()
}

/// Motifs de masquage des textes libres du journal.
#[derive(Debug, Clone)]
pub struct Masques {
    porteur: Regex,
    iban: Regex,
    chiffres: Regex,
}

impl Masques {
    /// Compile les motifs de la référence.
    pub fn nouveau() -> Result<Self, ErreurStore> {
        let motif = |texte: &str| Regex::new(texte).map_err(|erreur| ErreurStore::Interne(erreur.to_string()));
        Ok(Self {
            // Espaces de la référence : ceux d'Unicode et les séparateurs U+001C à U+001F
            porteur: motif(r"(?i)bearer[\s\x1c-\x1f]+[^\s\x1c-\x1f]+")?,
            iban: motif(r"\b[A-Z]{2}\d{2}[A-Z0-9]{10,30}\b")?,
            // 8 chiffres ou plus, séparateurs simples admis
            chiffres: motif(r"\d(?:[ .-]?\d){7,}")?,
        })
    }

    /// Masque dans un texte libre les jetons porteurs, les IBAN et les suites de 8 chiffres ou plus.
    pub fn texte(&self, texte: &str) -> String {
        let masquer = |trouve: &Captures<'_>| {
            let serre: String = trouve[0].chars().filter(|c| !matches!(c, ' ' | '.' | '-')).collect();
            masquer_compte(&serre)
        };
        let sans_jeton = self.porteur.replace_all(texte, "Bearer [masqué]");
        let sans_iban = self.iban.replace_all(&sans_jeton, masquer);
        self.chiffres.replace_all(&sans_iban, masquer).into_owned()
    }

    /// Copie de la charge : clés de type secret refusées, valeurs texte masquées.
    pub fn assainir(&self, charge: &Value) -> Result<Value, ErreurStore> {
        self.assainir_sous(charge, "payload", "")
    }

    fn assainir_sous(&self, valeur: &Value, chemin: &str, cle: &str) -> Result<Value, ErreurStore> {
        match valeur {
            Value::Object(champs) => {
                let mut propre = Map::new();
                for (nom, contenu) in champs {
                    let minuscule = nom.to_lowercase();
                    let chemin_du_champ = format!("{chemin}.{nom}");
                    if CLES_INTERDITES.iter().any(|partie| minuscule.contains(partie)) {
                        return Err(ErreurStore::Secret { cle: chemin_du_champ });
                    }
                    propre.insert(nom.clone(), self.assainir_sous(contenu, &chemin_du_champ, &minuscule)?);
                }
                Ok(Value::Object(propre))
            }
            Value::Array(elements) => elements
                .iter()
                .enumerate()
                .map(|(rang, element)| self.assainir_sous(element, &format!("{chemin}[{rang}]"), cle))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Value::String(texte) if !CLES_NON_MASQUEES.iter().any(|fin| cle.ends_with(fin)) => {
                Ok(Value::String(self.texte(texte)))
            }
            Value::Number(nombre) if !(nombre.is_i64() || nombre.is_u64()) => Err(ErreurStore::Integrite(format!(
                "nombre non entier, ou hors de 64 bits, sous « {chemin} » : sa forme canonique n'est pas garantie"
            ))),
            autre => Ok(autre.clone()),
        }
    }
}

/// Refuse une valeur qui porte un nombre non entier ou hors de 64 bits : son écriture canonique diffère de celle
/// de la référence, donc son empreinte aussi. `chemin` nomme la valeur dans le message.
pub(crate) fn sans_nombre_non_entier(valeur: &Value, chemin: &str) -> Result<(), ErreurStore> {
    match nombre_non_entier(valeur) {
        None => Ok(()),
        Some(reste) => Err(ErreurStore::Integrite(format!(
            "nombre non entier, ou hors de 64 bits, sous « {chemin}{reste} » : sa forme canonique n'est pas garantie"
        ))),
    }
}

/// Chemin du premier nombre non entier ou hors de 64 bits sous `valeur`, relatif à elle ; écrit seulement s'il
/// y en a un : un gros document se contrôle sans un texte par champ.
fn nombre_non_entier(valeur: &Value) -> Option<String> {
    match valeur {
        Value::Object(champs) => {
            champs.iter().find_map(|(nom, contenu)| nombre_non_entier(contenu).map(|reste| format!(".{nom}{reste}")))
        }
        Value::Array(elements) => elements
            .iter()
            .enumerate()
            .find_map(|(rang, element)| nombre_non_entier(element).map(|reste| format!("[{rang}]{reste}"))),
        Value::Number(nombre) if !(nombre.is_i64() || nombre.is_u64()) => Some(String::new()),
        _ => None,
    }
}

/// Ligne du journal, telle qu'elle est rangée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evenement {
    /// Numéro de la ligne.
    pub seq: i64,
    /// Heure UTC de l'écriture.
    pub ts_utc: String,
    /// Auteur de l'acte.
    pub actor: String,
    /// Rôle de l'auteur.
    pub role: String,
    /// Acte tracé.
    pub action: String,
    /// Type de l'objet de l'acte.
    pub object_type: String,
    /// Identifiant de l'objet de l'acte.
    pub object_id: String,
    /// Charge, en JSON canonique.
    pub payload_json: String,
    /// Empreinte de la ligne précédente.
    pub prev_hash: String,
    /// Empreinte de la ligne.
    pub hash: String,
}

impl Evenement {
    fn champs(&self) -> ChampsEvenement<'_> {
        ChampsEvenement {
            seq: self.seq,
            ts_utc: &self.ts_utc,
            actor: &self.actor,
            role: &self.role,
            action: &self.action,
            object_type: &self.object_type,
            object_id: &self.object_id,
            payload_json: &self.payload_json,
            prev_hash: &self.prev_hash,
        }
    }
}

/// Résultat de la vérification de la chaîne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EtatJournal {
    /// Vrai si chaque ligne porte le bon numéro, l'empreinte de la précédente et sa propre empreinte.
    pub valide: bool,
    /// Nombre de lignes du journal.
    pub nombre: u64,
    /// Numéro de la première ligne fausse, s'il y en a une.
    pub premiere_ligne_fausse: Option<i64>,
}

/// Objet d'un événement : l'acte, et ce sur quoi il porte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Acte<'a> {
    pub action: &'a str,
    pub objet_type: &'a str,
    pub objet_id: &'a str,
}

/// Ajoute une ligne chaînée dans la transaction de l'appelant, sans la valider. La transaction doit tenir le
/// verrou d'écriture (transaction immédiate). Rend le numéro de la ligne.
pub(crate) fn ajouter(
    transaction: &Transaction<'_>,
    masques: &Masques,
    acteur: &Acteur<'_>,
    acte: &Acte<'_>,
    charge: &Value,
) -> Result<i64, ErreurStore> {
    let charge_json = canonique(&masques.assainir(charge)?);
    let dernier: Option<(i64, String)> = transaction
        .query_row("SELECT seq, hash FROM audit_events ORDER BY seq DESC LIMIT 1", [], |l| Ok((l.get(0)?, l.get(1)?)))
        .optional()?;
    let (seq, precedent) = dernier.map_or((1, HASH_GENESE.to_owned()), |(seq, hash)| (seq + 1, hash));
    let ts_utc = maintenant_utc();
    let objet_id: String = acte.objet_id.chars().take(IDENTIFIANT_MAX).collect();
    let champs = ChampsEvenement {
        seq,
        ts_utc: &ts_utc,
        actor: acteur.nom,
        role: acteur.role,
        action: acte.action,
        object_type: acte.objet_type,
        object_id: &objet_id,
        payload_json: &charge_json,
        prev_hash: &precedent,
    };
    let hash = empreinte_evenement(&champs);
    transaction.execute(
        "INSERT INTO audit_events (seq, ts_utc, actor, role, action, object_type, object_id, payload_json, prev_hash, hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![seq, ts_utc, acteur.nom, acteur.role, acte.action, acte.objet_type, objet_id, charge_json, precedent, hash],
    )?;
    Ok(seq)
}

fn lire_les_evenements(connexion: &Connection) -> Result<Vec<Evenement>, ErreurStore> {
    let mut requete = connexion.prepare(
        "SELECT seq, ts_utc, actor, role, action, object_type, object_id, payload_json, prev_hash, hash
         FROM audit_events ORDER BY seq",
    )?;
    let lignes = requete.query_map([], |ligne| {
        Ok(Evenement {
            seq: ligne.get(0)?,
            ts_utc: ligne.get(1)?,
            actor: ligne.get(2)?,
            role: ligne.get(3)?,
            action: ligne.get(4)?,
            object_type: ligne.get(5)?,
            object_id: ligne.get(6)?,
            payload_json: ligne.get(7)?,
            prev_hash: ligne.get(8)?,
            hash: ligne.get(9)?,
        })
    })?;
    Ok(lignes.collect::<Result<Vec<_>, _>>()?)
}

impl Depot {
    /// Trace un acte qui n'écrit rien d'autre dans la base. Rend le numéro de la ligne. Un acte qui écrit a sa
    /// ligne de journal dans sa propre transaction, pas ici.
    pub fn journaliser(
        &mut self,
        acteur: &Acteur<'_>,
        action: &str,
        objet_type: &str,
        objet_id: &str,
        charge: &Value,
    ) -> Result<i64, ErreurStore> {
        let transaction = self.connexion.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::instance::controler_l_acte(&transaction, acteur, self.mode_attendu)?;
        let acte = Acte { action, objet_type, objet_id };
        let seq = ajouter(&transaction, &self.masques, acteur, &acte, charge)?;
        transaction.commit()?;
        Ok(seq)
    }

    /// Toutes les lignes du journal, dans l'ordre.
    pub fn evenements(&self) -> Result<Vec<Evenement>, ErreurStore> {
        lire_les_evenements(&self.connexion)
    }

    /// Empreinte de la ligne `seq` du journal ; `None` si le journal n'a pas cette ligne. Sert à comparer le journal
    /// à une tête notée hors de la base : si la chaîne est juste et que la ligne `seq` a l'empreinte notée, les
    /// lignes 1 à `seq` sont celles du jour où la tête a été notée.
    pub fn empreinte_de_la_ligne(&self, seq: i64) -> Result<Option<String>, ErreurStore> {
        let empreinte = self
            .connexion
            .query_row("SELECT hash FROM audit_events WHERE seq = ?1", [seq], |ligne| ligne.get(0))
            .optional()?;
        Ok(empreinte)
    }

    /// Recalcule la chaîne du journal, de la première ligne à la dernière. La chaîne ne dit rien des pièces, des
    /// lectures ni des anomalies : voir [`Depot::verifier_integrite`].
    pub fn verifier_journal(&self) -> Result<EtatJournal, ErreurStore> {
        chaine(&self.connexion).map(|(etat, _)| etat)
    }
}

/// État de la chaîne du journal, et sa tête : numéro et empreinte de la dernière ligne, s'il y en a une.
pub(crate) fn chaine(connexion: &Connection) -> Result<(EtatJournal, Option<(i64, String)>), ErreurStore> {
    let evenements = lire_les_evenements(connexion)?;
    let nombre = u64::try_from(evenements.len()).unwrap_or(u64::MAX);
    let tete = evenements.last().map(|derniere| (derniere.seq, derniere.hash.clone()));
    let (mut attendu, mut precedent) = (1_i64, HASH_GENESE);
    for evenement in &evenements {
        let juste = evenement.seq == attendu
            && evenement.prev_hash == precedent
            && empreinte_evenement(&evenement.champs()) == evenement.hash;
        if !juste {
            return Ok((EtatJournal { valide: false, nombre, premiere_ligne_fausse: Some(evenement.seq) }, tete));
        }
        attendu += 1;
        precedent = evenement.hash.as_str();
    }
    Ok((EtatJournal { valide: true, nombre, premiere_ligne_fausse: None }, tete))
}
