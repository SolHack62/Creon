//! `recon svt importer` et `recon rapprocher` avec un référentiel SVT, sur le vrai binaire. Le résultat est comparé
//! à celui de la référence (`scripts/parity/rapprochement_fixtures.py`, second corpus), hors les écarts connus et
//! nommés. Un changement de référentiel n'est ni ignoré ni réécrit : le rapprochement suivant est un fait nouveau,
//! l'ancien reste rangé et lié à son référentiel.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

const AU: &str = "20/03/2026";

fn fixture(nom: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(nom)
}

fn temporaire(nom: &str, extension: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("recon-svt-{}-{nom}.{extension}", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn recon(arguments: &[&str]) -> (Option<i32>, Value, String) {
    let sortie = Command::new(env!("CARGO_BIN_EXE_recon")).args(arguments).output().expect("binaire recon lancé");
    let document = serde_json::from_slice(&sortie.stdout).unwrap_or(Value::Null);
    (sortie.status.code(), document, String::from_utf8_lossy(&sortie.stderr).into_owned())
}

fn lire(commande: &str, piece: &Path, base: &Path) -> String {
    let (_, document, erreur) = recon(&[commande, piece.to_str().unwrap(), "--base", base.to_str().unwrap()]);
    document["sha256"].as_str().unwrap_or_else(|| panic!("pièce non lue : {erreur}")).to_owned()
}

/// Base où l'export et le relevé des fixtures sont lus (lectures 1 et 2) ; rend la base et les deux empreintes.
fn base_prete(nom: &str) -> (PathBuf, String, String) {
    let base = temporaire(nom, "sqlite");
    let export = lire("lire-sygma", &fixture("rapprochement.xlsx"), &base);
    let releve = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rc-ingest/tests/fixtures/pdf/parent_beac.pdf");
    let releve = lire("lire-pdf", &releve, &base);
    (base, export, releve)
}

fn importer(base: &Path, fichier: &Path) -> (Option<i32>, Value, String) {
    recon(&["svt", "importer", fichier.to_str().unwrap(), "--base", base.to_str().unwrap()])
}

fn rapprocher(base: &Path, export: &str, releve: &str) -> (Option<i32>, Value, String) {
    recon(&["rapprocher", "--base", base.to_str().unwrap(), "--export", export, "--releve", releve, "--au", AU])
}

fn attendu(scenario: &str) -> Value {
    let texte = std::fs::read_to_string(fixture("rapprochement_svt_attendu.json")).unwrap();
    serde_json::from_str::<Value>(&texte).unwrap()[scenario].clone()
}

/// Texte d'une valeur de la référence ou du document : les nombres et les booléens de l'une sont les textes de
/// l'autre (`True`, `2`).
fn ecrit(valeur: &Value) -> String {
    match valeur {
        Value::String(texte) => texte.to_lowercase(),
        autre => autre.to_string(),
    }
}

const CHAMPS_D_ANOMALIE: [&str; 10] = [
    "type_anomalie",
    "code_titre",
    "code_svt",
    "bic_svt",
    "montant_xls",
    "montant_pdf",
    "ecart",
    "nrt",
    "detail",
    "date_operation",
];

#[test]
fn rapprochement_avec_referentiel_conforme_a_la_reference_hors_ecarts_connus() {
    let (base, export, releve) = base_prete("parite");
    let (code, import, erreur) = importer(&base, &fixture("referentiel_svt.csv"));
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(import["enregistrement"], json!({ "etat": "nouveau", "referentiel_id": 1, "audit_seq": 3 }));
    assert_eq!(
        (&import["referentiel"]["nombre"], &import["referentiel"]["actifs"], &import["referentiel"]["inactifs"]),
        (&json!(4), &json!(2), &json!(1))
    );
    assert_eq!(import["ecarts"], json!({ "ajoutes": ["8112", "8208", "8300", "8401"], "retires": [], "modifies": [] }));
    let (code, document, erreur) = rapprocher(&base, &export, &releve);
    assert_eq!(code, Some(2), "{erreur}");
    let reference = attendu("avec_referentiel");
    assert_eq!((&document["etat"], &document["svt_inconnus"]), (&json!("fait"), &json!([])));
    assert_eq!(
        document["referentiel_svt"],
        json!({ "etat": "utilise", "referentiel_id": 1, "sha256": import["referentiel"]["sha256"], "nombre": 4 })
    );
    // Feuille bloquée par le SVT inactif 8300, comme dans la référence (« PAYS:CODE_TITRE »)
    assert_eq!(reference["feuilles_bloquees"], json!(["CG:CG1100002003"]));
    assert_eq!(document["feuilles_bloquees"], json!([{ "pays": "CG", "code_titre": "CG1100002003" }]));
    // Lignes : la référence retire celles des feuilles bloquées ; ici elles restent, marquées et non rapprochées
    let lignes = document["lignes"].as_array().unwrap();
    let (bloquees, gardees): (Vec<&Value>, Vec<&Value>) = lignes.iter().partition(|ligne| ligne["bloquee"] == true);
    assert_eq!(bloquees.len(), 1);
    assert_eq!((&bloquees[0]["code_titre"], &bloquees[0]["reconcilie"]), (&json!("CG1100002003"), &json!(false)));
    let attendues = reference["lignes"].as_array().unwrap();
    assert_eq!(gardees.len(), attendues.len());
    for (ligne, attendue) in gardees.iter().zip(attendues) {
        for champ in
            ["code_titre", "montant_cash", "reconcilie", "montant_pdf", "sens_pdf", "ecart", "regle", "tolerance"]
        {
            assert_eq!(ecrit(&ligne[champ]), ecrit(&attendue[champ]), "{champ} de {}", ligne["code_titre"]);
        }
        if ligne["reconcilie"] == true {
            assert_eq!(ligne["nrt"], attendue["nrt"]);
            assert_eq!(ligne["severite"], attendue["severite"]);
            assert_eq!(ligne["regle_severite"], attendue["regle_severite"]);
        } else {
            assert_eq!(ligne["nrt"], Value::Null);
        }
    }
    for champ in ["nb_rapproches_exacts", "nb_rapproches_dans_tolerance", "somme_ecarts_absolus", "tolerance", "regle"]
    {
        assert_eq!(ecrit(&document["resume"][champ]), ecrit(&reference["resume"][champ]), "{champ}");
    }
    // Anomalies : mêmes, dans le même ordre, hors l'écart connu sur la transaction R2472766/103, dont le montant
    // dépasse le plafond de lecture ici (montant refusé) alors que la référence le lit
    let (anomalies, attendues) =
        (document["anomalies"].as_array().unwrap(), reference["anomalies"].as_array().unwrap());
    assert_eq!(anomalies.len(), attendues.len());
    for (rang, (anomalie, attendue)) in anomalies.iter().zip(attendues).enumerate() {
        if attendue["nrt"] == "R2472766/103" && attendue["type_anomalie"] == "ORPHELIN_PDF_IGNORE" {
            assert_eq!(anomalie["type_anomalie"], "MONTANT_ILLISIBLE");
            assert_eq!((&anomalie["nrt"], &anomalie["code_svt"]), (&attendue["nrt"], &attendue["code_svt"]));
            continue;
        }
        for champ in CHAMPS_D_ANOMALIE {
            assert_eq!(anomalie[champ], attendue[champ], "{champ} de l'anomalie {rang}");
        }
        assert_eq!(anomalie["severite"], attendue["severite"], "anomalie {rang}");
        assert_eq!(anomalie["regle_severite"], attendue["regle_severite"], "anomalie {rang}");
    }
    let types: Vec<&str> = anomalies.iter().map(|a| a["type_anomalie"].as_str().unwrap()).collect();
    assert_eq!(&types[..3], ["ERREUR_STATUS", "SVT_INCOMPLET", "SVT_INACTIF"]);
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn svt_absent_du_referentiel_met_le_rapprochement_en_attente_puis_le_referentiel_complete_le_leve() {
    let (base, export, releve) = base_prete("attente");
    assert_eq!(importer(&base, &fixture("referentiel_svt_sans_8112.csv")).0, Some(0));
    let (code, document, erreur) = rapprocher(&base, &export, &releve);
    assert_eq!(code, Some(2), "{erreur}");
    let reference = attendu("en_attente");
    assert_eq!(reference["etat"], "en_attente_svt");
    assert_eq!((&document["etat"], &document["svt_inconnus"]), (&json!("en_attente_svt"), &reference["svt_inconnus"]));
    // Aucune ligne n'est rapprochée, aucun jour de relevé n'est examiné
    assert!(document["lignes"].as_array().unwrap().iter().all(|ligne| ligne["reconcilie"] == false));
    assert_eq!(document["jours_de_releve_sans_ligne"].as_array().unwrap().len(), 2);
    let (anomalies, attendues) =
        (document["anomalies"].as_array().unwrap(), reference["anomalies"].as_array().unwrap());
    assert_eq!(anomalies.len(), attendues.len());
    for (rang, (anomalie, attendue)) in anomalies.iter().zip(attendues).enumerate() {
        for champ in CHAMPS_D_ANOMALIE {
            // Le texte d'un SVT absent est celui du produit : rien n'est créé au référentiel
            if champ == "detail" && attendue["type_anomalie"] == "SVT_INCONNU" {
                assert!(anomalie["detail"].as_str().unwrap().contains("SVT 8112 absent du référentiel"), "{anomalie}");
                continue;
            }
            assert_eq!(anomalie[champ], attendue[champ], "{champ} de l'anomalie {rang}");
        }
        assert_eq!(anomalie["severite"], attendue["severite"], "anomalie {rang}");
    }
    // L'attente est rangée, avec ses anomalies classées ; la rejouer n'écrit rien
    assert_eq!(document["enregistrement"], json!({ "etat": "nouveau", "rapprochement_id": 1, "audit_seq": 5 }));
    assert_eq!(rapprocher(&base, &export, &releve).1["enregistrement"]["etat"], "deja_enregistre");
    // Le référentiel complété est importé : le même rapprochement est un fait nouveau, et il aboutit
    let (_, import, _) = importer(&base, &fixture("referentiel_svt.csv"));
    assert_eq!(import["enregistrement"], json!({ "etat": "nouveau", "referentiel_id": 2, "audit_seq": 6 }));
    assert_eq!(import["ecarts"], json!({ "ajoutes": ["8112"], "retires": [], "modifies": [] }));
    let (_, leve, _) = rapprocher(&base, &export, &releve);
    assert_eq!((&leve["etat"], &leve["referentiel_svt"]["referentiel_id"]), (&json!("fait"), &json!(2)));
    assert_eq!(leve["enregistrement"], json!({ "etat": "nouveau", "rapprochement_id": 2, "audit_seq": 7 }));
    assert!(leve["lignes"].as_array().unwrap().iter().any(|ligne| ligne["reconcilie"] == true));
    let (code, etat, _) = recon(&["journal", "verifier", "--base", base.to_str().unwrap()]);
    assert_eq!((code, &etat["integre"], &etat["nombre"]), (Some(0), &json!(true), &json!(7)));
    let (_, comptes, _) = recon(&["base", "etat", "--base", base.to_str().unwrap()]);
    assert_eq!((&comptes["referentiels_svt"], &comptes["rapprochements"]), (&json!(2), &json!(2)));
    std::fs::remove_file(&base).unwrap();
}

#[test]
fn changement_de_referentiel_ni_ignore_ni_reecrit() {
    let (base, export, releve) = base_prete("changement");
    // Base sans référentiel : le rapprochement le dit
    let (_, sans, _) = rapprocher(&base, &export, &releve);
    assert_eq!(sans["referentiel_svt"], json!({ "etat": "absent" }));
    assert_eq!(sans["enregistrement"]["rapprochement_id"], 1);
    // Référentiel importé : le rapprochement suivant est un fait nouveau, le premier reste rangé
    assert_eq!(importer(&base, &fixture("referentiel_svt.csv")).1["enregistrement"]["etat"], "nouveau");
    let (_, avec, _) = rapprocher(&base, &export, &releve);
    assert_eq!(avec["enregistrement"]["etat"], "nouveau");
    assert_eq!(avec["enregistrement"]["rapprochement_id"], 2);
    // Le même fichier réimporté, ou le même référentiel écrit autrement (point-virgule, autre ordre de colonnes,
    // marque d'ordre) : rien n'est écrit, et le rapprochement rejoué non plus
    let (_, encore, _) = importer(&base, &fixture("referentiel_svt.csv"));
    assert_eq!(encore["enregistrement"], json!({ "etat": "deja_courant", "referentiel_id": 1, "audit_seq": 5 }));
    let autrement = temporaire("autrement", "csv");
    let lignes = "\u{feff}statut;pays;ville;nom complet;bic;code sygma\n\
                  actif;CM;Douala;Banque Epsilon;EPSICMCX;8112\n\
                  actif;cg;Brazzaville;Banque Alpha SA;CORITDNDXXX;8208\n\
                  INACTIF;CG;Pointe-Noire;Banque Delta;DELTACGXXXX;8300\n\
                  a_completer;CG;Pointe-Noire;Banque Gamma;;8401\n";
    std::fs::write(&autrement, lignes).unwrap();
    let (code, pareil, erreur) = importer(&base, &autrement);
    assert_eq!(code, Some(0), "{erreur}");
    assert_eq!(pareil["enregistrement"]["etat"], "deja_courant");
    assert_eq!((&pareil["fichier"]["codage"], &encore["fichier"]["codage"]), (&json!("utf-8-bom"), &json!("utf-8")));
    assert_eq!(pareil["referentiel"]["sha256"], encore["referentiel"]["sha256"]);
    assert_eq!(rapprocher(&base, &export, &releve).1["enregistrement"]["etat"], "deja_enregistre");
    // Une fiche change (8300 redevient actif) : nouveau référentiel, écart nommé, rapprochement nouveau
    std::fs::write(&autrement, lignes.replace("INACTIF", "actif")).unwrap();
    let (_, change, _) = importer(&base, &autrement);
    assert_eq!(change["enregistrement"]["etat"], "nouveau");
    assert_eq!(change["ecarts"], json!({ "ajoutes": [], "retires": [], "modifies": ["8300"] }));
    let (_, apres, _) = rapprocher(&base, &export, &releve);
    assert_eq!(apres["enregistrement"]["rapprochement_id"], 3);
    assert_eq!((&apres["referentiel_svt"]["referentiel_id"], &apres["feuilles_bloquees"]), (&json!(2), &json!([])));
    // Retour au premier référentiel : c'est encore un changement, tracé
    let (_, retour, _) = importer(&base, &fixture("referentiel_svt.csv"));
    assert_eq!(retour["enregistrement"]["etat"], "nouveau");
    assert_eq!(retour["enregistrement"]["referentiel_id"], 3);
    let (code, etat, _) = recon(&["journal", "verifier", "--base", base.to_str().unwrap()]);
    assert_eq!((code, &etat["integre"]), (Some(0), &json!(true)));
    std::fs::remove_file(&base).unwrap();
    std::fs::remove_file(&autrement).unwrap();
}

#[test]
fn referentiel_rejete_en_entier_rien_n_est_ecrit() {
    let base = temporaire("rejet", "sqlite");
    let fichier = temporaire("rejet", "csv");
    let refuse = |contenu: &str, attendu: &str| {
        std::fs::write(&fichier, contenu).unwrap();
        let (code, document, erreur) = importer(&base, &fichier);
        assert_eq!((code, &document), (Some(1), &Value::Null), "{erreur}");
        assert!(erreur.contains("rien n'est enregistré") && erreur.contains(attendu), "{erreur}");
        assert!(!base.exists(), "la base ne doit pas être créée par un fichier rejeté");
    };
    let en_tetes = "code_sygma,nom_complet,ville,pays,statut\n";
    refuse("", "fichier vide");
    refuse(en_tetes, "le référentiel serait vide");
    refuse("code_sygma,nom_complet\n8208,Banque\n", "colonne obligatoire manquante : ville");
    refuse(
        &format!("{en_tetes}8208,Banque Alpha SA,Brazzaville,CG,actif\n8300,Banque Delta,Ville,FR,actif\n"),
        "ligne 3",
    );
    refuse(&format!("{en_tetes}8208,Banque,Ville,CG,actif\n8208,Autre,Ville,CG,actif\n"), "déjà donné plus haut");
    refuse(&format!("{en_tetes}8208,Banque,Ville,CG,suspendu\n"), "statut inconnu");
    // Fichier absent
    std::fs::remove_file(&fichier).unwrap();
    let (code, _, erreur) = importer(&base, &fichier);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("illisible") && !base.exists(), "{erreur}");
    // Commande incomplète
    let (code, _, erreur) = recon(&["svt", "importer", "referentiel.csv"]);
    assert_eq!(code, Some(1));
    assert!(erreur.contains("commande non reconnue"), "{erreur}");
}
