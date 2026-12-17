//! Options de l'opérateur (`--acteur`, `--mode`) et codes de sortie des refus : analyse seule, sans base.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_cli::commande::{CODE_A_RELANCER, CODE_LU, CODE_REJET, CODE_USAGE, CODE_VERROU};
use rc_cli::operateur::{erreur_du_store, extraire_operateur, Operateur, ACTEUR_MAX};
use rc_store::{ErreurStore, Mode};

fn mots(liste: &[&str]) -> Vec<String> {
    liste.iter().map(|mot| (*mot).to_owned()).collect()
}

fn extrait(liste: &[&str]) -> Result<(Operateur, Vec<String>), String> {
    extraire_operateur(&mots(liste))
}

#[test]
fn les_codes_de_sortie_sont_distincts_et_stables() {
    let codes = [CODE_LU, CODE_USAGE, CODE_REJET, CODE_A_RELANCER, CODE_VERROU];
    assert_eq!(codes, [0, 1, 2, 3, 4]);
}

#[test]
fn sans_option_d_operateur_les_arguments_restent_entiers() {
    let arguments = ["svt", "importer", "r.csv", "--base", "b.sqlite"];
    assert_eq!(extrait(&arguments), Ok((Operateur::default(), mots(&arguments))));
}

#[test]
fn acteur_et_mode_sont_retires_ou_qu_ils_soient() {
    let attendu = Operateur { acteur: Some("a.mbarga".to_owned()), mode: Some(Mode::Production) };
    for arguments in [
        vec!["--acteur", "a.mbarga", "--mode", "production", "svt", "importer", "r.csv", "--base", "b.sqlite"],
        vec!["svt", "importer", "r.csv", "--mode", "production", "--base", "b.sqlite", "--acteur", "a.mbarga"],
        vec!["svt", "importer", "r.csv", "--base", "b.sqlite", "--acteur", "a.mbarga", "--mode", "production"],
    ] {
        let (operateur, reste) = extrait(&arguments).unwrap();
        assert_eq!(operateur, attendu, "{arguments:?}");
        assert_eq!(reste, mots(&["svt", "importer", "r.csv", "--base", "b.sqlite"]), "{arguments:?}");
    }
    let (operateur, _) = extrait(&["base", "etat", "--mode", "demo"]).unwrap();
    assert_eq!(operateur, Operateur { acteur: None, mode: Some(Mode::Demo) });
}

#[test]
fn option_d_operateur_mal_formee_refusee() {
    let cas: [(&[&str], &str); 7] = [
        (&["rapprocher", "--acteur"], "valeur absente après --acteur"),
        (&["rapprocher", "--mode"], "valeur absente après --mode"),
        (&["rapprocher", "--mode", "prod"], "mode invalide « prod » : demo ou production attendu"),
        (&["rapprocher", "--mode", "Demo"], "mode invalide « Demo »"),
        (&["rapprocher", "--acteur", "a", "--acteur", "b"], "option donnée deux fois : --acteur"),
        (&["rapprocher", "--mode", "demo", "--mode", "demo"], "option donnée deux fois : --mode"),
        (&["rapprocher", "--acteur", "system"], "« system » est réservé aux actes du produit"),
    ];
    for reserve in ["System", "SYSTEM", "sYsTeM"] {
        let erreur = extrait(&["rapprocher", "--acteur", reserve]).unwrap_err();
        assert!(erreur.contains("est réservé aux actes du produit"), "{reserve} : {erreur}");
    }
    for (arguments, attendu) in cas {
        let erreur = extrait(arguments).unwrap_err();
        assert!(erreur.contains(attendu), "{arguments:?} : {erreur}");
    }
}

#[test]
fn nom_d_acteur_controle() {
    let long = "a".repeat(ACTEUR_MAX);
    for valide in ["a.mbarga", "OPERATEUR_2", "Ngono Marie", "é-l'opératrice", long.as_str()] {
        let (operateur, _) = extrait(&["rapprocher", "--acteur", valide]).unwrap();
        assert_eq!(operateur.acteur.as_deref(), Some(valide));
    }
    let trop_long = "a".repeat(ACTEUR_MAX + 1);
    let invalides = [
        "",
        " a",
        "a ",
        "a\tb",
        "a\nb",
        "a\u{7}b",
        "a\u{200b}b",
        "a\u{202e}b",
        trop_long.as_str(),
        // Une option prise pour un nom : la faute de frappe ne doit pas passer en silence
        "--delai-ms",
        "-x",
        ".a",
        "'a",
        // Homoglyphes : lettres hors de l'alphabet latin
        "s\u{443}stem",
        "\u{391}lpha",
        "\u{d7}",
    ];
    for invalide in invalides {
        let erreur = extrait(&["rapprocher", "--acteur", invalide]).unwrap_err();
        assert!(erreur.starts_with("acteur invalide"), "{invalide:?} : {erreur}");
    }
}

#[test]
fn chaque_refus_du_stockage_a_son_code() {
    let relancer = erreur_du_store("import", &ErreurStore::ARelancer("courant changé".to_owned()));
    assert_eq!(relancer.code, CODE_A_RELANCER);
    assert!(relancer.message.starts_with("import : écriture concurrente : courant changé"), "{}", relancer.message);
    let conflit =
        erreur_du_store("import", &ErreurStore::ModeEnConflit { en_place: Mode::Demo, demande: Mode::Production });
    assert_eq!(conflit.code, CODE_VERROU);
    assert_eq!(erreur_du_store("acte", &ErreurStore::AuteurRequis).code, CODE_VERROU);
    assert_eq!(erreur_du_store("acte", &ErreurStore::ModeTardif).code, CODE_VERROU);
    let autre = erreur_du_store("import", &ErreurStore::Integrite("donnée".to_owned()));
    assert_eq!(autre.code, CODE_USAGE);
}
