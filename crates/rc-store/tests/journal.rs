//! Journal d'audit chaîné : mêmes empreintes, même forme canonique et mêmes masques que la référence Python
//! (`crct-backend/app/services/audit.py`). Les valeurs attendues ont été calculées par la référence le 2026-12-13.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_store::journal::{canonique, empreinte_evenement, masquer_compte, ChampsEvenement, Masques, HASH_GENESE};
use rc_store::{Acteur, Depot, ErreurStore, JsonCanonique};
use serde_json::{json, Value};

const CANONIQUE: &str = "{\"Alpha\":true,\"decimal\":\"12.50\",\"etat\":\"rejete\",\"libelle\":\"a\\\"b\\\\c\\n\\u0001é\u{7f}/\",\"liste\":[1,\"x\",{\"a\":1,\"b\":2}],\"motif\":\"mémoire\",\"n\":3,\"zeta\":null}";
const HASH_1: &str = "1c7e404734a23f7bd5ed1c43c2335d76a1dfaa99bcefbde7a3129675c772a259";
const HASH_2: &str = "4ad9cd4518a46c3e41fcf5401cc65934e46a72ceea8db0082ab278f8733ea5fe";

fn charge() -> Value {
    json!({
        "etat": "rejete", "motif": "mémoire", "n": 3, "zeta": null, "Alpha": true,
        "libelle": "a\"b\\c\n\u{1}é\u{7f}/", "liste": [1, "x", {"b": 2, "a": 1}], "decimal": "12.50",
    })
}

fn champs<'a>(seq: i64, action: &'a str, charge_json: &'a str, precedent: &'a str) -> ChampsEvenement<'a> {
    ChampsEvenement {
        seq,
        ts_utc: "2026-12-13T05:00:00.000000Z",
        actor: "system",
        role: "system",
        action,
        object_type: "piece",
        object_id: "abababababababababababababababababababababababababababababababab",
        payload_json: charge_json,
        prev_hash: precedent,
    }
}

#[test]
fn forme_canonique_de_la_reference() {
    assert_eq!(canonique(&charge()), CANONIQUE);
}

#[test]
fn empreintes_de_la_reference() {
    assert_eq!(HASH_GENESE, "0".repeat(64));
    let canon = canonique(&charge());
    assert_eq!(empreinte_evenement(&champs(1, "piece.lecture", &canon, HASH_GENESE)), HASH_1);
    assert_eq!(empreinte_evenement(&champs(2, "journal.test", "{}", HASH_1)), HASH_2);
}

#[test]
fn masques_de_la_reference() {
    let masques = Masques::nouveau().unwrap();
    for (texte, attendu) in [
        ("compte 12345678 ok", "compte ****5678 ok"),
        ("IBAN CM2110003001000500000605306 fin", "IBAN ***********************5306 fin"),
        ("Bearer abc.def", "Bearer [masqué]"),
        ("tel 12 34 56 78 90", "tel ******7890"),
        ("1234567", "1234567"),
        ("R2472761/103", "R2472761/103"),
        ("réf ١٢٣٤٥٦٧٨٩", "réf *****٦٧٨٩"),
        ("a-1.2.3.4.5.6.7.8-b", "a-****5678-b"),
        ("12345678-", "****5678-"),
    ] {
        assert_eq!(masques.texte(texte), attendu, "{texte}");
    }
    for (compte, attendu) in [("", ""), ("123", "***"), ("1234", "****"), ("12345", "*2345"), ("éèàùç", "*èàùç")]
    {
        assert_eq!(masquer_compte(compte), attendu, "{compte}");
    }
}

#[test]
fn charge_assainie_comme_la_reference() {
    let masques = Masques::nouveau().unwrap();
    let charge = json!({
        "nom": "releve 2026031200 final.pdf", "piece_sha256": "0123456789abcdef", "lecture_id": "1234567890",
        "x": {"note": ["compte 1234567890"], "n": 1_234_567_890_i64},
    });
    let attendu = json!({
        "nom": "releve ******1200 final.pdf", "piece_sha256": "0123456789abcdef", "lecture_id": "1234567890",
        "x": {"note": ["compte ******7890"], "n": 1_234_567_890_i64},
    });
    assert_eq!(masques.assainir(&charge).unwrap(), attendu);
}

#[test]
fn cle_qui_peut_porter_un_secret_refusee_et_rien_n_est_ecrit() {
    let mut depot = Depot::en_memoire().unwrap();
    for cle in ["token", "Authorization", "mot_password", "client_secret", "API_KEY"] {
        let charge = json!({ "x": [{ cle: "valeur" }] });
        let erreur = depot.journaliser(&Acteur::systeme(), "journal.test", "essai", "1", &charge).unwrap_err();
        assert!(matches!(erreur, ErreurStore::Secret { .. }), "{cle} : {erreur}");
        // Le message nomme la clé, jamais la valeur
        assert!(!erreur.to_string().contains("valeur"), "{erreur}");
    }
    assert_eq!(depot.verifier_journal().unwrap().nombre, 0);
}

#[test]
fn chaine_de_trois_evenements_verifiee() {
    let mut depot = Depot::en_memoire().unwrap();
    for rang in 1..=3_i64 {
        let seq = depot
            .journaliser(&Acteur::systeme(), "journal.test", "essai", &rang.to_string(), &json!({ "rang": rang }))
            .unwrap();
        assert_eq!(seq, rang);
    }
    let etat = depot.verifier_journal().unwrap();
    assert_eq!((etat.valide, etat.nombre, etat.premiere_ligne_fausse), (true, 3, None));
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements[0].prev_hash, HASH_GENESE);
    assert_eq!(evenements[1].prev_hash, evenements[0].hash);
    assert_eq!(evenements[2].prev_hash, evenements[1].hash);
    assert_eq!((evenements[2].actor.as_str(), evenements[2].role.as_str()), ("system", "system"));
    assert_eq!(evenements[2].payload_json, "{\"rang\":3}");
    // Heure UTC à la microseconde, suffixe Z, comme la référence
    let heure = &evenements[0].ts_utc;
    assert_eq!((heure.len(), heure.ends_with('Z'), &heure[10..11]), (27, true, "T"), "{heure}");
}

#[test]
fn identifiant_d_objet_coupe_a_128_caracteres() {
    let mut depot = Depot::en_memoire().unwrap();
    depot.journaliser(&Acteur::systeme(), "journal.test", "essai", &"é".repeat(200), &json!({})).unwrap();
    assert_eq!(depot.evenements().unwrap()[0].object_id, "é".repeat(128));
    assert!(depot.verifier_journal().unwrap().valide);
}

#[test]
fn empreinte_d_une_ligne_du_journal_rendue_par_son_numero() {
    let mut depot = Depot::en_memoire().unwrap();
    assert_eq!(depot.empreinte_de_la_ligne(1).unwrap(), None);
    depot
        .enregistrer_jeu(
            &Acteur::systeme(),
            3,
            "a6302849064e016e520e513a22aef99a2d874333e7fcbf0b2c2260cb6ffb42f6",
            "version = 3\n",
        )
        .unwrap();
    depot
        .enregistrer_jeu(
            &Acteur::systeme(),
            4,
            "083791b01c1a67ae66aca99070c9ee48082d04307473d494376e6de7cf9a654a",
            "version = 4\n",
        )
        .unwrap();
    let evenements = depot.evenements().unwrap();
    assert_eq!(depot.empreinte_de_la_ligne(1).unwrap().as_deref(), Some(evenements[0].hash.as_str()));
    assert_eq!(depot.empreinte_de_la_ligne(2).unwrap().as_deref(), Some(evenements[1].hash.as_str()));
    assert_eq!(depot.empreinte_de_la_ligne(3).unwrap(), None);
    assert_eq!(depot.empreinte_de_la_ligne(0).unwrap(), None);
}

#[test]
fn forme_canonique_composee_partie_par_partie_identique_a_celle_de_l_arbre_entier() {
    let entier = charge();
    let morceau = |nom: &str| JsonCanonique::de(&entier[nom], nom).unwrap();
    // Le tableau écrit élément par élément, les champs dans un ordre quelconque : mêmes octets
    let liste = JsonCanonique::tableau(
        entier["liste"].as_array().unwrap().iter().map(|e| JsonCanonique::de(e, "liste").unwrap()),
    );
    let mut champs: Vec<(&str, JsonCanonique)> = vec![("liste", liste)];
    for nom in ["zeta", "motif", "n", "Alpha", "libelle", "decimal", "etat"] {
        champs.push((nom, morceau(nom)));
    }
    let compose = JsonCanonique::objet(champs).unwrap();
    assert_eq!(compose.as_str(), CANONIQUE);
    assert_eq!(compose.as_str(), canonique(&entier));
    assert_eq!(JsonCanonique::de(&entier, "charge").unwrap().into_string(), CANONIQUE);
    assert_eq!(JsonCanonique::tableau([]).as_str(), "[]");
    assert_eq!(JsonCanonique::objet(vec![]).unwrap().as_str(), "{}");
    let essai: Result<JsonCanonique, &str> =
        JsonCanonique::tableau_essaye([Ok(morceau("n")), Err("refus"), Ok(morceau("n"))]);
    assert_eq!(essai.unwrap_err(), "refus");
}

#[test]
fn forme_canonique_refusee_pour_un_champ_double_ou_un_nombre_non_entier() {
    let double = JsonCanonique::objet(vec![("a", JsonCanonique::tableau([])), ("a", JsonCanonique::tableau([]))]);
    assert!(double.unwrap_err().to_string().contains("champ « a » donné deux fois"));
    let erreur = JsonCanonique::de(&json!({ "x": [1, { "y": 2.5 }] }), "doc").unwrap_err();
    assert!(erreur.to_string().contains("sous « doc.x[1].y »"), "{erreur}");
    assert!(JsonCanonique::de(&json!({ "grand": u64::MAX, "petit": i64::MIN }), "doc").is_ok());
}
