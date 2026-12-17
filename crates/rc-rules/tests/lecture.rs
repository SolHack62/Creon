//! C8 : jeu livré, refus des jeux invalides ou mal formés, stabilité de l'empreinte, règle de version.
//! Reprend les cas de `tests/test_severity.py` (REFUSED, fins de ligne, fichier absent, même version).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::str::FromStr;

use rc_core::severite::{Comparaison, Niveau};
use rc_core::Decimal;
use rc_rules::{
    charger_regles, controler_version, jeu_livre, lire_regles, normaliser_fins_de_ligne, sha256_hex, Enregistrement,
    JEU_LIVRE,
};

fn d(texte: &str) -> Decimal {
    Decimal::from_str(texte).unwrap()
}

fn remplacer(ancien: &str, nouveau: &str) -> String {
    assert!(JEU_LIVRE.contains(ancien), "motif absent du jeu livré : {ancien:?}");
    JEU_LIVRE.replacen(ancien, nouveau, 1)
}

fn refus(texte: &str) -> String {
    lire_regles(texte.as_bytes()).expect_err("le jeu aurait dû être refusé").0
}

#[test]
fn jeu_livre_v3_valeurs_d5() {
    let jeu = jeu_livre().unwrap();
    assert_eq!(jeu.version(), 3);
    assert_eq!((jeu.tolerance_r1(), jeu.minor_max_gap(), jeu.critical_min_gap()), (d("10"), d("10"), d("100000")));
    assert_eq!(jeu.age_critical_days(), 7);
    let ids: Vec<&str> = jeu.regles().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["S1_BLOCKING_TYPE", "S2_AGE", "S3_GAP_CRITICAL", "S5_MINOR_GAP", "S6_MAJOR_GAP", "S7_DEFAULT"]);
    let s6 = &jeu.regles()[4];
    assert_eq!(s6.bornes, vec![(Comparaison::Gt, d("10")), (Comparaison::Lt, d("100000"))]);
    assert_eq!(jeu.regles()[1].age_gt, Some(7));
    assert_eq!(jeu.contenu(), JEU_LIVRE);
}

#[test]
fn jeu_livre_evalue_comme_la_reference() {
    let jeu = jeu_livre().unwrap();
    assert_eq!(jeu.evaluer("NON_RECONCILIE", Some(d("0")), Some(0)), (Niveau::Critical, "S1_BLOCKING_TYPE"));
    assert_eq!(jeu.evaluer("R1_COMPTE_MONTANT", Some(d("5")), Some(8)), (Niveau::Critical, "S2_AGE"));
    assert_eq!(jeu.evaluer("R1_COMPTE_MONTANT", Some(d("5")), None), (Niveau::Critical, "S2_AGE"));
    assert_eq!(jeu.evaluer("R1_COMPTE_MONTANT", Some(d("100000")), Some(0)), (Niveau::Critical, "S3_GAP_CRITICAL"));
    assert_eq!(jeu.evaluer("R1_COMPTE_MONTANT", Some(d("10")), Some(7)), (Niveau::Minor, "S5_MINOR_GAP"));
    assert_eq!(jeu.evaluer("ORPHELIN_PDF_IGNORE", Some(d("11")), Some(0)), (Niveau::Major, "S6_MAJOR_GAP"));
    assert_eq!(jeu.evaluer("TYPE_NOUVEAU", None, Some(1)), (Niveau::Critical, "S7_DEFAULT"));
}

// ── Empreinte ───────────────────────────────────────────────────────────────

#[test]
fn empreinte_sha256_hex_minuscule_sur_contenu_normalise() {
    let jeu = jeu_livre().unwrap();
    assert_eq!(jeu.sha256().len(), 64);
    assert!(jeu.sha256().bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(jeu.sha256(), sha256_hex(JEU_LIVRE.as_bytes()));
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

#[test]
fn les_fins_de_ligne_ne_changent_pas_l_empreinte() {
    let lf = lire_regles(JEU_LIVRE.as_bytes()).unwrap();
    let crlf = lire_regles(JEU_LIVRE.replace('\n', "\r\n").as_bytes()).unwrap();
    assert_eq!(lf.sha256(), crlf.sha256());
    assert_eq!(crlf.contenu(), JEU_LIVRE);
}

#[test]
fn une_modification_change_l_empreinte() {
    let autre = lire_regles(remplacer("version = 3", "version = 4").as_bytes()).unwrap();
    assert_ne!(autre.sha256(), jeu_livre().unwrap().sha256());
}

#[test]
fn normalisation_ne_touche_que_crlf() {
    assert_eq!(normaliser_fins_de_ligne(b"a\r\nb\rc\n\r\r\n"), b"a\nb\rc\n\r\n");
    assert_eq!(normaliser_fins_de_ligne(b""), b"");
    assert_eq!(normaliser_fins_de_ligne(b"\r"), b"\r");
}

// ── Jeux refusés ────────────────────────────────────────────────────────────

#[test]
fn jeux_invalides_refuses() {
    let cas: Vec<(&str, String, &str)> = vec![
        ("seuil absent", remplacer("minor_max_gap = \"10\"", ""), "seuil XAF.minor_max_gap absent"),
        ("montant flottant", remplacer("critical_min_gap = \"100000\"", "critical_min_gap = 100000.5"), "en texte"),
        ("montant booléen", remplacer("critical_min_gap = \"100000\"", "critical_min_gap = true"), "en texte"),
        ("montant illisible", remplacer("critical_min_gap = \"100000\"", "critical_min_gap = \"1e5\""), "illisible"),
        ("montant négatif", remplacer("tolerance_r1 = \"10\"", "tolerance_r1 = \"-1\""), "positif ou nul"),
        ("mineur >= critique", remplacer("critical_min_gap = \"100000\"", "critical_min_gap = \"10\""), "strictement"),
        ("S1 renommée", remplacer("id = \"S1_BLOCKING_TYPE\"", "id = \"S1_RENAMED\""), "ouvrir le jeu"),
        (
            "S2 abaissée",
            remplacer("id = \"S2_AGE\"\nseverity = \"CRITICAL\"", "id = \"S2_AGE\"\nseverity = \"MAJOR\""),
            "CRITICAL",
        ),
        (
            "défaut abaissé",
            remplacer("id = \"S7_DEFAULT\"\nseverity = \"CRITICAL\"", "id = \"S7_DEFAULT\"\nseverity = \"MINOR\""),
            "dernière règle",
        ),
        ("condition inconnue", remplacer("when.abs_gap_gte", "when.abs_gap_about"), "condition inconnue"),
        ("niveau inconnu", remplacer("severity = \"MAJOR\"", "severity = \"HIGH\""), "sévérité inconnue"),
        ("sévérité absente", remplacer("severity = \"MAJOR\"", ""), "sévérité inconnue"),
        (
            "niveaux changés",
            remplacer("levels = [\"MINOR\", \"MAJOR\", \"CRITICAL\"]", "levels = [\"LOW\", \"HIGH\"]"),
            "levels",
        ),
        ("niveaux absents", remplacer("levels = [\"MINOR\", \"MAJOR\", \"CRITICAL\"]", ""), "levels"),
        ("tolérance absente", remplacer("tolerance_r1 = \"10\"", "autre = \"10\""), "tolerance_r1 absent"),
        ("parameters absente", remplacer("[parameters]\ntolerance_r1 = \"10\"", ""), "section 'parameters'"),
        ("version 0", remplacer("version = 3", "version = 0"), "version"),
        ("version texte", remplacer("version = 3", "version = \"3\""), "version"),
        ("version absente", remplacer("version = 3", ""), "version"),
        ("identifiant en double", remplacer("id = \"S6_MAJOR_GAP\"", "id = \"S5_MINOR_GAP\""), "double"),
        ("identifiant vide", remplacer("id = \"S6_MAJOR_GAP\"", "id = \"  \""), "sans identifiant"),
        ("pas du TOML", remplacer("version = 3", "version = [2"), "TOML mal formé"),
        ("S1 rétrécie", remplacer("\"PDF_MANQUANT\", \"NON_RECONCILIE\",", "\"PDF_MANQUANT\","), "S1 doit"),
        ("type_in vide", remplacer("when.abs_gap_gte = \"critical_min_gap\"", "when.type_in = []"), "type_in"),
        ("type_in non texte", remplacer("when.abs_gap_gte = \"critical_min_gap\"", "when.type_in = [1]"), "type_in"),
        ("seuil S2 changé", remplacer("when.age_days_gt = \"age_critical_days\"", "when.age_days_gt = 100000"), "S2"),
        ("âge négatif", remplacer("when.age_days_gt = \"age_critical_days\"", "when.age_days_gt = -1"), "entier"),
        ("âge texte inconnu", remplacer("when.age_days_gt = \"age_critical_days\"", "when.age_days_gt = \"x\""), "entier"),
        ("âge critique absent", remplacer("age_critical_days = 7 ", ""), "age_critical_days absent"),
        ("âge critique flottant", remplacer("age_critical_days = 7 ", "age_critical_days = 7.0 "), "entier"),
        ("seuil nommé inconnu", remplacer("when.abs_gap_gte = \"critical_min_gap\"", "when.abs_gap_gte = \"x\""), "illisible"),
        ("when non table", remplacer("id = \"S7_DEFAULT\"", "id = \"S7_DEFAULT\"\nwhen = 3"), "table"),
        (
            "règle mineure avant S1",
            remplacer(
                "[[rules]]\nid = \"S1_BLOCKING_TYPE\"",
                "[[rules]]\nid = \"X0\"\nseverity = \"MINOR\"\nwhen.abs_gap_gte = \"0\"\n\n[[rules]]\nid = \"S1_BLOCKING_TYPE\"",
            ),
            "ouvrir le jeu",
        ),
        (
            "règle sans condition au milieu",
            remplacer("[[rules]]\nid = \"S5_MINOR_GAP\"", "[[rules]]\nid = \"S4_LIBRE\"\nseverity = \"CRITICAL\"\n\n[[rules]]\nid = \"S5_MINOR_GAP\""),
            "seule la dernière",
        ),
        ("devise absente", remplacer("[currency_thresholds.XAF]", "[currency_thresholds.EUR]"), "section 'XAF'"),
    ];
    for (nom, texte, attendu) in cas {
        let message = refus(&texte);
        assert!(message.contains(attendu), "{nom} : message {message:?} sans {attendu:?}");
    }
}

#[test]
fn regles_absentes_ou_mal_formees_refusees() {
    let debut = JEU_LIVRE.find("[[rules]]").unwrap();
    let sans_regles = &JEU_LIVRE[..debut];
    assert!(refus(sans_regles).contains("rules"));
    // Clé de premier niveau : placée avant la première table du fichier
    assert!(refus(&format!("rules = []\n{sans_regles}")).contains("rules doit"));
    assert!(refus(&format!("rules = [1]\n{sans_regles}")).contains("sans identifiant"));
}

#[test]
fn montant_entier_accepte_comme_le_yaml() {
    let jeu = lire_regles(remplacer("critical_min_gap = \"100000\"", "critical_min_gap = 100000").as_bytes()).unwrap();
    assert_eq!(jeu.critical_min_gap(), d("100000"));
}

#[test]
fn fichier_non_utf8_ou_vide_refuse() {
    assert!(lire_regles(&[0xff, 0xfe, 0x00]).unwrap_err().0.contains("UTF-8"));
    assert!(lire_regles(b"").unwrap_err().0.contains("version"));
}

#[test]
fn fichier_absent_refuse() {
    let chemin = std::env::temp_dir().join("rc-rules-fichier-qui-n-existe-pas.toml");
    assert!(charger_regles(&chemin).unwrap_err().0.contains("introuvable"));
}

#[test]
fn chargement_depuis_le_disque() {
    let chemin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("regles").join("severity_rules.toml");
    let jeu = charger_regles(&chemin).unwrap();
    assert_eq!(jeu.sha256(), jeu_livre().unwrap().sha256());
}

#[test]
fn pdf_image_bloquant_dans_le_jeu_livre() {
    // D-PDF-3 : un relevé image ou mixte est rejeté ; son anomalie est critique par la règle bloquante S1
    let jeu = jeu_livre().unwrap();
    let (niveau, regle) = jeu.evaluer("PDF_IMAGE", None, None);
    assert_eq!((niveau.code(), regle), ("CRITICAL", "S1_BLOCKING_TYPE"));
    let sans = remplacer("\"MONTANT_ILLISIBLE\", \"PDF_IMAGE\",", "\"MONTANT_ILLISIBLE\",");
    assert!(refus(&sans).contains("S1 doit"), "{}", refus(&sans));
}

// ── Règle de version ────────────────────────────────────────────────────────

#[test]
fn meme_version_autre_contenu_refusee() {
    let jeu = jeu_livre().unwrap();
    assert_eq!(controler_version([], &jeu), Ok(Enregistrement::Nouveau));
    assert_eq!(controler_version([(3, jeu.sha256())], &jeu), Ok(Enregistrement::DejaEnregistre));
    assert_eq!(controler_version([(1, "autre"), (3, jeu.sha256())], &jeu), Ok(Enregistrement::DejaEnregistre));
    assert_eq!(controler_version([(1, "autre")], &jeu), Ok(Enregistrement::Nouveau));
    let refus = controler_version([(3, "autre")], &jeu).unwrap_err().0;
    assert!(refus.contains("version 3 est déjà enregistrée"));
}
