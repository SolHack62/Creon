//! Arguments de `recon` et lecture de l'issue du sous-processus : sa sortie n'est jamais crue sur parole.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use rc_cli::commande::{
    analyser, lecture_de, Commande, DemandeDeLecture, DELAI_DEFAUT_MS, DELAI_MAX_MS, LECTURE_SORTIE_MAX,
    MEMOIRE_DEFAUT_MIO, MEMOIRE_MAX_MIO, MIO,
};
use rc_cli::enclos::Bornes;
use rc_cli::ouvrier::Format;
use rc_cli::rapprochement::DemandeDeRapprochement;
use rc_cli::supervision::{Issue, Limites};
use serde_json::{json, Value};

const EMPREINTE: &str = "ab12";
const LIMITES: Limites =
    Limites { delai: Duration::from_millis(1500), sortie_max: 1 << 20, memoire_max: Some(64 * MIO) };

fn lire_pdf(fichier: &str, delai_ms: u64, memoire_mio: u64) -> Result<Commande, String> {
    Ok(Commande::Lire(DemandeDeLecture {
        format: Some(Format::Pdf),
        fichier: PathBuf::from(fichier),
        delai: Duration::from_millis(delai_ms),
        memoire_max: memoire_mio * MIO,
        sortie_max: LECTURE_SORTIE_MAX,
        base: None,
        profil: None,
    }))
}

fn mots(arguments: &[&str]) -> Vec<String> {
    arguments.iter().map(|mot| (*mot).to_owned()).collect()
}

fn termine(code: Option<i32>, document: &Value) -> Issue {
    Issue::Termine { code, sortie: document.to_string().into_bytes() }
}

fn motif(issue: Issue) -> String {
    let lecture = lecture_de(Format::Pdf, issue, "releve.pdf", &LIMITES, EMPREINTE);
    assert_eq!(lecture["etat"], "rejete", "{lecture}");
    assert!(lecture["message"].as_str().unwrap().contains("releve.pdf"), "{lecture}");
    assert!(lecture.get("transactions").is_none(), "{lecture}");
    lecture["motif"].as_str().unwrap().to_owned()
}

#[test]
fn arguments_reconnus() {
    assert_eq!(analyser(&mots(&["lire-pdf", "a.pdf"])), lire_pdf("a.pdf", DELAI_DEFAUT_MS, MEMOIRE_DEFAUT_MIO));
    assert_eq!(
        analyser(&mots(&["lire-pdf", "a.pdf", "--delai-ms", "250"])),
        lire_pdf("a.pdf", 250, MEMOIRE_DEFAUT_MIO)
    );
    assert_eq!(
        analyser(&mots(&["lire-pdf", "a.pdf", "--memoire-mio", "256"])),
        lire_pdf("a.pdf", DELAI_DEFAUT_MS, 256)
    );
    for options in [["--delai-ms", "250", "--memoire-mio", "2048"], ["--memoire-mio", "2048", "--delai-ms", "250"]] {
        let mut arguments = vec!["lire-pdf", "a.pdf"];
        arguments.extend(options);
        assert_eq!(analyser(&mots(&arguments)), lire_pdf("a.pdf", 250, 2048), "{options:?}");
    }
    assert_eq!(
        analyser(&mots(&["ouvrier-pdf", "--delai-ms"])),
        Ok(Commande::Ouvrier { format: Format::Pdf, fichier: PathBuf::from("--delai-ms"), profil: None })
    );
}

#[test]
fn arguments_refuses() {
    let delai_trop_long = (DELAI_MAX_MS + 1).to_string();
    let memoire_trop_haute = (MEMOIRE_MAX_MIO + 1).to_string();
    for arguments in [
        vec![],
        vec!["lire-pdf"],
        vec!["lire"],
        vec!["lire-pdf", "a.pdf", "--delai-ms"],
        vec!["lire-pdf", "a.pdf", "--delai-ms", "0"],
        vec!["lire-pdf", "a.pdf", "--delai-ms", "-5"],
        vec!["lire-pdf", "a.pdf", "--delai-ms", "+5"],
        vec!["lire-pdf", "a.pdf", "--delai-ms", "1,5"],
        vec!["lire-pdf", "a.pdf", "--delai-ms", delai_trop_long.as_str()],
        vec!["lire-pdf", "a.pdf", "--delai", "5"],
        vec!["lire-pdf", "a.pdf", "b.pdf"],
        vec!["lire-pdf", "a.pdf", "--memoire-mio"],
        vec!["lire-pdf", "a.pdf", "--memoire-mio", "0"],
        vec!["lire-pdf", "a.pdf", "--memoire-mio", "1Go"],
        vec!["lire-pdf", "a.pdf", "--memoire-mio", memoire_trop_haute.as_str()],
        vec!["lire-pdf", "a.pdf", "--delai-ms", "5", "--delai-ms", "6"],
        vec!["lire-pdf", "a.pdf", "--memoire-mio", "64", "--memoire-mio", "64"],
        vec!["lire-pdf", "a.pdf", "--delai-ms", "5", "--memoire-mio"],
        vec!["ouvrier-pdf"],
        vec!["lire-pdf", "a.pdf", "--base"],
        vec!["lire-pdf", "a.pdf", "--base", ""],
        vec!["lire-pdf", "a.pdf", "--base", "a.sqlite", "--base", "b.sqlite"],
        vec!["journal"],
        vec!["journal", "verifier"],
        vec!["journal", "verifier", "--base"],
        vec!["journal", "verifier", "a.sqlite"],
        vec!["journal", "effacer", "--base", "a.sqlite"],
        vec!["base"],
        vec!["base", "etat"],
        vec!["base", "etat", "--base"],
        vec!["base", "vider", "--base", "a.sqlite"],
        vec!["ouvrier-pdf", "a.pdf", "--memoire-mio", "64"],
    ] {
        assert!(analyser(&mots(&arguments)).is_err(), "{arguments:?}");
    }
}

#[test]
fn plafond_memoire_atteint_nomme_avec_sa_valeur() {
    let lecture = lecture_de(Format::Pdf, Issue::MemoireDepassee, "releve.pdf", &LIMITES, EMPREINTE);
    assert_eq!((&lecture["etat"], &lecture["motif"]), (&Value::from("rejete"), &Value::from("memoire")));
    assert!(lecture["message"].as_str().unwrap().contains("64 Mio"), "{lecture}");
    assert!(lecture.get("transactions").is_none());
}

#[test]
fn document_lu_rendu_sans_l_empreinte_de_controle() {
    let document = json!({ "etat": "lu", "sha256_lu": EMPREINTE, "transactions": [] });
    let lecture = lecture_de(Format::Pdf, termine(Some(0), &document), "releve.pdf", &LIMITES, EMPREINTE);
    assert_eq!(lecture, json!({ "etat": "lu", "transactions": [] }));
}

#[test]
fn rejet_du_lecteur_rendu_tel_quel() {
    let document =
        json!({ "etat": "rejete", "motif": "image", "message": "m", "anomalie": null, "sha256_lu": EMPREINTE });
    let lecture = lecture_de(Format::Pdf, termine(Some(0), &document), "releve.pdf", &LIMITES, EMPREINTE);
    assert_eq!(lecture, json!({ "etat": "rejete", "motif": "image", "message": "m", "anomalie": null }));
}

#[test]
fn piece_changee_entre_l_empreinte_et_la_lecture_rejetee() {
    // Le sous-processus relit le fichier : s'il n'a pas lu les octets dont l'empreinte est rendue, rien n'est retenu
    let autre = json!({ "etat": "lu", "sha256_lu": "cd34", "transactions": [] });
    assert_eq!(motif(termine(Some(0), &autre)), "piece");
    let sans = json!({ "etat": "lu", "transactions": [] });
    assert_eq!(motif(termine(Some(0), &sans)), "piece");
}

#[test]
fn delai_et_sortie_trop_longue_nommes() {
    let lecture = lecture_de(Format::Pdf, Issue::DelaiDepasse, "releve.pdf", &LIMITES, EMPREINTE);
    assert_eq!(lecture["motif"], "delai");
    assert!(lecture["message"].as_str().unwrap().contains("1500 ms"));
    assert_eq!(motif(Issue::SortieTropLongue), "sortie");
    // La borne nommée est celle appliquée, pas une constante
    let lecture = lecture_de(Format::Sygma, Issue::SortieTropLongue, "export.xlsx", &LIMITES, EMPREINTE);
    assert!(lecture["message"].as_str().unwrap().contains("plus de 1048576 octets"), "{lecture}");
}

#[test]
fn sortie_des_lectures_bornee_a_64_mio() {
    // Le lanceur tient environ 13 fois la sortie du lecteur : 64 Mio de sortie le bornent vers 830 Mio
    assert_eq!(LECTURE_SORTIE_MAX, 64 * 1024 * 1024);
    for commande in ["lire-pdf", "lire-sygma"] {
        match analyser(&mots(&[commande, "piece"])) {
            Ok(Commande::Lire(demande)) => assert_eq!(demande.sortie_max, LECTURE_SORTIE_MAX),
            autre => panic!("{commande} : {autre:?}"),
        }
    }
}

#[test]
fn arret_du_lecteur_nomme_meme_si_sa_sortie_est_un_document() {
    let document = json!({ "etat": "lu", "sha256_lu": EMPREINTE, "transactions": [] });
    assert_eq!(motif(termine(Some(101), &document)), "arret");
    assert_eq!(motif(termine(None, &document)), "arret");
    let lecture = lecture_de(Format::Pdf, termine(Some(-1073741571), &document), "releve.pdf", &LIMITES, EMPREINTE);
    assert!(lecture["message"].as_str().unwrap().contains("-1073741571"));
}

#[test]
fn sortie_qui_n_est_pas_le_document_attendu_refusee() {
    for sortie in ["", "pas du JSON", "[1, 2]", "{\"etat\":\"autre\"}", "{\"transactions\":[]}", "{\"etat\":\"lu\"} {}"]
    {
        let issue = Issue::Termine { code: Some(0), sortie: sortie.as_bytes().to_vec() };
        assert_eq!(motif(issue), "protocole", "{sortie}");
    }
    let issue = Issue::Termine { code: Some(0), sortie: vec![0xff, 0xfe] };
    assert_eq!(motif(issue), "protocole");
}

#[test]
fn base_et_verification_du_journal_reconnues() {
    let Ok(Commande::Lire(demande)) = analyser(&mots(&["lire-pdf", "a.pdf", "--base", "b.sqlite", "--delai-ms", "9"]))
    else {
        panic!("lecture attendue");
    };
    assert_eq!((demande.base, demande.delai), (Some(PathBuf::from("b.sqlite")), Duration::from_millis(9)));
    assert_eq!(
        analyser(&mots(&["journal", "verifier", "--base", "b.sqlite"])),
        Ok(Commande::VerifierJournal { base: PathBuf::from("b.sqlite") })
    );
}

#[test]
fn lecture_sygma_reconnue_avec_les_memes_options() {
    let Ok(Commande::Lire(demande)) =
        analyser(&mots(&["lire-sygma", "a.xlsx", "--memoire-mio", "64", "--base", "b.sqlite"]))
    else {
        panic!("lecture attendue");
    };
    assert_eq!(
        (demande.format, demande.memoire_max, demande.base),
        (Some(Format::Sygma), 64 * MIO, Some(PathBuf::from("b.sqlite")))
    );
    let Ok(Commande::Lire(reconnue)) = analyser(&mots(&["lire", "a.csv", "--base", "b.sqlite", "--delai-ms", "5"]))
    else {
        panic!("lecture attendue");
    };
    assert_eq!((reconnue.format, reconnue.delai), (None, Duration::from_millis(5)), "format reconnu à l'exécution");
    assert_eq!(
        analyser(&mots(&["ouvrier-attendus", "a.csv"])),
        Ok(Commande::Ouvrier { format: Format::Attendus, fichier: PathBuf::from("a.csv"), profil: None })
    );
    assert_eq!(
        analyser(&mots(&["ouvrier-sygma", "a.xlsx"])),
        Ok(Commande::Ouvrier { format: Format::Sygma, fichier: PathBuf::from("a.xlsx"), profil: None })
    );
    assert!(analyser(&mots(&["lire-sygma"])).is_err());
    let rejet = lecture_de(Format::Sygma, Issue::DelaiDepasse, "a.xlsx", &LIMITES, EMPREINTE);
    assert!(rejet["message"].as_str().unwrap().starts_with("Classeur SYGMA rejeté 'a.xlsx'"), "{rejet}");
}

#[test]
fn etat_de_la_base_reconnu() {
    assert_eq!(
        analyser(&mots(&["base", "etat", "--base", "b.sqlite"])),
        Ok(Commande::EtatBase { base: PathBuf::from("b.sqlite") })
    );
}

#[test]
fn document_du_lecteur_sans_la_forme_attendue_rejete() {
    // « lu » sans la liste lue, ou avec la liste d'un autre format : rien n'est retenu
    let sans_liste = json!({ "etat": "lu", "sha256_lu": EMPREINTE });
    assert_eq!(motif(termine(Some(0), &sans_liste)), "protocole");
    let pas_une_liste = json!({ "etat": "lu", "sha256_lu": EMPREINTE, "transactions": "aucune" });
    assert_eq!(motif(termine(Some(0), &pas_une_liste)), "protocole");
    let rejet_sans_motif = json!({ "etat": "rejete", "sha256_lu": EMPREINTE, "message": "m" });
    assert_eq!(motif(termine(Some(0), &rejet_sans_motif)), "protocole");
    let classeur = json!({ "etat": "lu", "sha256_lu": EMPREINTE, "lignes": [], "anomalies": [] });
    assert_eq!(motif(termine(Some(0), &classeur)), "protocole");
    let sygma = |document: &Value| lecture_de(Format::Sygma, termine(Some(0), document), "c.xls", &LIMITES, EMPREINTE);
    assert_eq!(sygma(&classeur), json!({ "etat": "lu", "lignes": [], "anomalies": [] }));
    let sans_anomalies = json!({ "etat": "lu", "sha256_lu": EMPREINTE, "lignes": [] });
    assert_eq!(sygma(&sans_anomalies)["motif"], "protocole");
}

#[test]
fn rapprochement_reconnu_et_arguments_refuses() {
    let (e, r1, r2) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
    let demande = |releves: &[&String], au: Option<&str>| {
        Ok(Commande::Rapprocher(
            DemandeDeRapprochement {
                base: PathBuf::from("b.sqlite"),
                export: e.clone(),
                releves: releves.iter().map(|releve| (*releve).clone()).collect(),
                au: au.map(str::to_owned),
                regles: None,
            },
            Bornes { delai: Duration::from_millis(DELAI_DEFAUT_MS), memoire_max: MEMOIRE_DEFAUT_MIO * MIO },
        ))
    };
    assert_eq!(analyser(&mots(&["rapprocher", "--base", "b.sqlite", "--export", &e])), demande(&[], None));
    // Options dans n'importe quel ordre, relevés dans l'ordre donné
    let complet =
        ["rapprocher", "--releve", &r1, "--au", "20/03/2026", "--export", &e, "--releve", &r2, "--base", "b.sqlite"];
    assert_eq!(analyser(&mots(&complet)), demande(&[&r1, &r2], Some("20/03/2026")));
    let refuse = |arguments: &[&str], attendu: &str| {
        let erreur = analyser(&mots(arguments)).unwrap_err();
        assert!(erreur.contains(attendu), "{erreur}");
    };
    refuse(&["rapprocher"], "--base et --export sont obligatoires");
    refuse(&["rapprocher", "--base", "b.sqlite"], "--base et --export sont obligatoires");
    refuse(&["rapprocher", "--export", &e], "--base et --export sont obligatoires");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", "abc"], "empreinte invalide");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &"A".repeat(64)], "empreinte invalide");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--export", &e], "option donnée deux fois");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--releve", &r1, "--releve", &r1], "deux fois");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--releve"], "valeur absente après --releve");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--au", "31/02/2026"], "date invalide");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--au", "1/3/2026"], "date invalide");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--delai-ms", "0"], "délai invalide");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--memoire-mio", "1048577"], "plafond mémoire");
    refuse(&["rapprocher", "--base", "b.sqlite", "--export", &e, "--delai-ms"], "valeur absente après --delai-ms");
    refuse(&["rapprocher", "--base", "", "--export", &e], "option non reconnue");
}

#[test]
fn bornes_du_rapprochement_et_de_la_restitution_reconnues() {
    let e = "a".repeat(64);
    let bornes = Bornes { delai: Duration::from_millis(5), memoire_max: 7 * MIO };
    let rapprochement =
        analyser(&mots(&["rapprocher", "--memoire-mio", "7", "--base", "b", "--export", &e, "--delai-ms", "5"]));
    assert!(matches!(rapprochement, Ok(Commande::Rapprocher(_, b)) if b == bornes), "{rapprochement:?}");
    let rapport =
        analyser(&mots(&["rapport", "--delai-ms", "5", "--base", "b", "--rapprochement", "1", "--memoire-mio", "7"]));
    assert!(matches!(rapport, Ok(Commande::Rapport(_, b)) if b == bornes), "{rapport:?}");
    let erreur = analyser(&mots(&[
        "rapport",
        "--base",
        "b",
        "--rapprochement",
        "1",
        "--memoire-mio",
        "1",
        "--memoire-mio",
        "2",
    ]));
    assert!(erreur.unwrap_err().contains("option donnée deux fois"));
}

#[test]
fn role_enclos_reserve_au_rapprochement_et_a_la_restitution() {
    let e = "a".repeat(64);
    let enclos = analyser(&mots(&["enclos", "rapprocher", "--base", "b", "--export", &e]));
    assert!(matches!(&enclos, Ok(Commande::Enclos(commande)) if matches!(**commande, Commande::Rapprocher(..))));
    let enclos = analyser(&mots(&["enclos", "rapport", "--base", "b", "--rapprochement", "2"]));
    assert!(matches!(&enclos, Ok(Commande::Enclos(commande)) if matches!(**commande, Commande::Rapport(..))));
    for arguments in [
        &["enclos"][..],
        &["enclos", "lire-pdf", "a.pdf"],
        &["enclos", "base", "etat", "--base", "b"],
        &["enclos", "enclos", "rapport", "--base", "b", "--rapprochement", "2"],
    ] {
        assert!(analyser(&mots(arguments)).is_err(), "{arguments:?}");
    }
}

#[test]
fn note_et_comparaison_de_la_tete_reconnues() {
    let (base, fichier) = (PathBuf::from("b.sqlite"), PathBuf::from("tetes.txt"));
    assert_eq!(
        analyser(&mots(&["journal", "tete", "--base", "b.sqlite", "--vers", "tetes.txt"])),
        Ok(Commande::NoterTete { base: base.clone(), fichier: fichier.clone() })
    );
    assert_eq!(
        analyser(&mots(&["journal", "comparer", "--base", "b.sqlite", "--avec", "tetes.txt"])),
        Ok(Commande::ComparerTetes { base, fichier })
    );
    for refusee in [
        &["journal", "tete", "--base", "b.sqlite"][..],
        &["journal", "tete", "--base", "b.sqlite", "--vers", ""],
        &["journal", "tete", "--base", "b.sqlite", "--avec", "tetes.txt"],
        &["journal", "comparer", "--base", "", "--avec", "tetes.txt"],
        &["journal", "comparer", "--avec", "tetes.txt", "--base", "b.sqlite"],
    ] {
        assert!(analyser(&mots(refusee)).unwrap_err().contains("commande non reconnue"), "{refusee:?}");
    }
}
