//! Référentiel SVT : mêmes sorties que la référence Python sur le corpus `fixtures/svt_attendu.json`, produit par
//! `crct-backend/scripts/parity/svt_fixtures.py`, et règles propres au produit (SVT absent, référentiel refusé).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

use rc_core::domaine::TransactionPdf;
use rc_core::svt::{
    compte_depuis_libelle, controler_svt, enrichir_avec_referentiel, normaliser, sigles, Referentiel, Statut, Svt,
};
use serde_json::Value;

fn attendu() -> Value {
    let chemin = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/svt_attendu.json");
    serde_json::from_str(&std::fs::read_to_string(chemin).unwrap()).unwrap()
}

fn texte(valeur: &Value) -> String {
    valeur.as_str().unwrap().to_owned()
}

fn facultatif(valeur: &Value) -> Option<String> {
    valeur.as_str().map(str::to_owned)
}

fn referentiel(attendu: &Value) -> Referentiel {
    let fiches = attendu["referentiel"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fiche| Svt {
            code_sygma: texte(&fiche["code_sygma"]),
            bic: facultatif(&fiche["bic"]),
            nom_complet: texte(&fiche["nom_complet"]),
            nom_court: facultatif(&fiche["nom_court"]),
            ville: texte(&fiche["ville"]),
            pays: facultatif(&fiche["pays"]),
            statut: Statut::depuis_code(fiche["statut"].as_str().unwrap()).unwrap(),
        })
        .collect();
    Referentiel::nouveau(fiches).unwrap()
}

#[test]
fn translitteration_et_sigles_de_la_reference() {
    let attendu = attendu();
    for cas in attendu["normaliser"].as_array().unwrap() {
        assert_eq!(normaliser(cas[0].as_str().unwrap()), cas[1].as_str().unwrap(), "{cas}");
    }
    for cas in attendu["sigles"].as_array().unwrap() {
        let de_la_reference: BTreeSet<String> = cas[1].as_array().unwrap().iter().map(texte).collect();
        assert_eq!(sigles(cas[0].as_str().unwrap()), de_la_reference, "{cas}");
    }
    assert!(attendu["normaliser"].as_array().unwrap().len() >= 12 && attendu["sigles"].as_array().unwrap().len() >= 28);
}

#[test]
fn compte_trouve_par_le_libelle_comme_la_reference() {
    let attendu = attendu();
    let referentiel = referentiel(&attendu);
    let cas = attendu["libelles"].as_array().unwrap();
    assert!(cas.len() >= 55);
    for un in cas {
        let (libelle, bic) = (un[0].as_str().unwrap(), un[1].as_str().unwrap());
        assert_eq!(compte_depuis_libelle(libelle, bic, &referentiel), facultatif(&un[2]), "{un}");
    }
    // Sans fiche utilisable, rien n'est trouvé
    assert_eq!(compte_depuis_libelle("VIR CCA", "CORITDNDXXX", &Referentiel::default()), None);
}

#[test]
fn code_svt_d_une_ligne_controle_comme_la_reference() {
    let attendu = attendu();
    let referentiel = referentiel(&attendu);
    for cas in attendu["controles"].as_array().unwrap() {
        let controle = controler_svt(cas["code"].as_str().unwrap(), cas["bic"].as_str().unwrap(), &referentiel);
        assert_eq!(controle.bloque, cas["bloque"].as_bool().unwrap(), "{cas}");
        let de_la_reference = &cas["anomalie"];
        match controle.anomalie {
            None => assert!(de_la_reference.is_null(), "{cas}"),
            Some(anomalie) => {
                assert_eq!(anomalie.type_anomalie, de_la_reference["type_anomalie"].as_str().unwrap());
                assert_eq!(anomalie.code_svt, facultatif(&de_la_reference["code_svt"]));
                assert_eq!(anomalie.bic_svt, facultatif(&de_la_reference["bic_svt"]));
                assert_eq!(anomalie.detail, de_la_reference["detail"].as_str().unwrap());
                assert_eq!((anomalie.date_operation, anomalie.severite), (None, None));
            }
        }
    }
}

#[test]
fn svt_absent_du_referentiel_bloque_la_feuille_sans_rien_creer() {
    let referentiel = referentiel(&attendu());
    let avant = referentiel.clone();
    for (code, bic, bic_attendu) in [("8299", "BICLIGNE", Some("BICLIGNE")), ("8600", "", None), (" 8208 ", "", None)] {
        let controle = controler_svt(code, bic, &referentiel);
        let anomalie = controle.anomalie.unwrap();
        assert!(controle.bloque);
        assert_eq!(anomalie.type_anomalie, "SVT_INCONNU");
        assert_eq!((anomalie.code_svt.as_deref(), anomalie.bic_svt.as_deref()), (Some(code), bic_attendu));
        assert!(anomalie.detail.contains("absent du référentiel"), "{}", anomalie.detail);
    }
    assert_eq!(referentiel, avant);
    // Référentiel vide : tout code de SVT est absent, un code hors plage n'est pas contrôlé
    let vide = Referentiel::default();
    assert!(controler_svt("8208", "", &vide).bloque);
    assert_eq!(controler_svt("4001", "", &vide).anomalie, None);
}

#[test]
fn transaction_enrichie_comme_la_reference() {
    let attendu = attendu();
    let referentiel = referentiel(&attendu);
    let cas = attendu["enrichir"].as_array().unwrap();
    assert!(cas.len() >= 20);
    for un in cas {
        let tx = TransactionPdf {
            nrt: "R1/103".to_owned(),
            compte_contrepartie: texte(&un["compte"]),
            source_resolution: facultatif(&un["source"]),
            ..TransactionPdf::default()
        };
        let enrichie = enrichir_avec_referentiel(
            &tx,
            un["libelle_brut"].as_str().unwrap(),
            un["bic_brut"].as_str().unwrap(),
            &referentiel,
        );
        assert_eq!(enrichie.compte_contrepartie, un["compte_attendu"].as_str().unwrap(), "{un}");
        assert_eq!(enrichie.source_resolution.as_deref(), un["source_attendue"].as_str(), "{un}");
        assert_eq!(enrichie.nrt, "R1/103");
    }
}

#[test]
fn referentiel_au_code_vide_ou_double_refuse() {
    let fiche = |code: &str| Svt {
        code_sygma: code.to_owned(),
        bic: None,
        nom_complet: "Banque".to_owned(),
        nom_court: None,
        ville: String::new(),
        pays: None,
        statut: Statut::Actif,
    };
    assert!(Referentiel::nouveau(vec![fiche("8208"), fiche("8300")]).is_ok());
    assert!(Referentiel::nouveau(vec![fiche("8208"), fiche("8208")]).unwrap_err().contains("deux fois"));
    assert!(Referentiel::nouveau(vec![fiche("")]).unwrap_err().contains("sans code"));
    // Un mot du nom qui ne laisse rien après translittération est ignoré (la référence s'arrête sur une erreur)
    assert_eq!(sigles("Banque × Alpha"), BTreeSet::from(["ba".to_owned()]));
    assert_eq!(Statut::depuis_code("a_completer"), Some(Statut::ACompleter));
    assert_eq!(Statut::depuis_code("ACTIF"), None);
}
