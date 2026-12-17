//! Fichier CSV du référentiel SVT : lu en entier dans l'ordre du fichier, ou rejeté avec sa cause et sa ligne.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_core::svt::Statut;
use rc_ingest::referentiel::{codage, lire_referentiel, ErreurReferentiel};

/// En-têtes de l'export de la référence.
const EN_TETES: &str = "Code SYGMA,BIC,Nom complet,Nom court,Ville,Pays,Préfixe,Statut,Source,Notes";

fn fichier(lignes: &[&str]) -> Vec<u8> {
    format!("{EN_TETES}\r\n{}\r\n", lignes.join("\r\n")).into_bytes()
}

fn rejet(octets: &[u8]) -> ErreurReferentiel {
    lire_referentiel(octets).unwrap_err()
}

#[test]
fn export_de_la_reference_lu_dans_l_ordre_du_fichier() {
    let lu = lire_referentiel(&fichier(&[
        "8208,CORITDNDXXX,Banque Alpha SA,,Brazzaville,CG,39,actif,manuel,",
        "8105,,\"Crédit Communautaire d'Afrique, SA\",CCA,Yaoundé,cm,37,ACTIF,manuel,\"note sur\r\ndeux lignes\"",
        " 8401 ,, Banque Gamma ,,,,,a_completer,auto,",
        "8300,DELTACGXXXX,\"Banque \"\"Delta\"\"\",,Pointe-Noire,CG,39,inactif,manuel,",
        "8112,,Banque Epsilon,,Douala,,,,,",
    ]))
    .unwrap();
    let codes: Vec<&str> = lu.svts().iter().map(|fiche| fiche.code_sygma.as_str()).collect();
    assert_eq!(codes, ["8208", "8105", "8401", "8300", "8112"]);
    let alpha = lu.trouver("8208").unwrap();
    assert_eq!((alpha.bic.as_deref(), alpha.nom_court.as_deref()), (Some("CORITDNDXXX"), None));
    assert_eq!((alpha.ville.as_str(), alpha.pays.as_deref(), alpha.statut), ("Brazzaville", Some("CG"), Statut::Actif));
    let cca = lu.trouver("8105").unwrap();
    assert_eq!(cca.nom_complet, "Crédit Communautaire d'Afrique, SA");
    assert_eq!((cca.nom_court.as_deref(), cca.pays.as_deref(), cca.statut), (Some("CCA"), Some("CM"), Statut::Actif));
    let gamma = lu.trouver("8401").unwrap();
    assert_eq!((gamma.nom_complet.as_str(), gamma.ville.as_str(), gamma.pays.as_deref()), ("Banque Gamma", "", None));
    assert_eq!(gamma.statut, Statut::ACompleter);
    assert_eq!(lu.trouver("8300").unwrap().nom_complet, "Banque \"Delta\"");
    assert_eq!(lu.trouver("8300").unwrap().statut, Statut::Inactif);
    // Statut vide : actif ; champs manquants en fin de ligne : vides
    assert_eq!(lu.trouver("8112").unwrap().statut, Statut::Actif);
    assert_eq!(lire_referentiel(b"code_sygma,nom_complet,ville\n8112,Banque Epsilon,Douala").unwrap(), {
        let mut seul = lu.svts().to_vec();
        seul.retain(|fiche| fiche.code_sygma == "8112");
        rc_core::svt::Referentiel::nouveau(seul).unwrap()
    });
}

#[test]
fn point_virgule_marque_d_ordre_latin_1_et_lignes_vides() {
    let texte =
        "\u{feff}Code-SYGMA;Nom Complet;VILLE;Pays;Statut\n\n8510;Société Générale Tchad;N'Djaména;TD;actif\n\n";
    let lu = lire_referentiel(texte.as_bytes()).unwrap();
    assert_eq!(lu.svts().len(), 1);
    assert_eq!(lu.trouver("8510").unwrap().nom_complet, "Société Générale Tchad");
    // Le même fichier en Latin-1, sans marque d'ordre
    let latin: Vec<u8> = texte.chars().skip(1).map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
    assert!(std::str::from_utf8(&latin).is_err());
    assert_eq!(lire_referentiel(&latin).unwrap(), lu);
    assert_eq!((codage(texte.as_bytes()), codage(&latin), codage(b"code_sygma")), ("utf-8-bom", "latin-1", "utf-8"));
    // En-têtes seuls : rejeté, le référentiel serait vide
    assert_eq!(rejet(format!("{EN_TETES}\n\n").as_bytes()), ErreurReferentiel::SansFiche);
}

#[test]
fn fichier_rejete_en_entier_avec_sa_cause() {
    assert_eq!(rejet(b""), ErreurReferentiel::Vide);
    assert_eq!(rejet(b"\n\n"), ErreurReferentiel::Vide);
    assert_eq!(
        rejet(b"code_sygma,nom_complet\n8208,Banque"),
        ErreurReferentiel::ColonneManquante { colonne: "ville".to_owned() }
    );
    assert_eq!(
        rejet(b"code_sygma,nom_complet,ville,Ville\n"),
        ErreurReferentiel::ColonneEnDouble { colonne: "ville".to_owned() }
    );
    let bonne = "8208,,Banque Alpha SA,,Brazzaville,CG,,actif,,";
    for (ligne, attendu) in [
        (",,Banque,,Ville,CG,,actif,,", ErreurReferentiel::ChampVide { ligne: 3, colonne: "code_sygma" }),
        ("8300,,,,Ville,CG,,actif,,", ErreurReferentiel::ChampVide { ligne: 3, colonne: "nom_complet" }),
        ("8300,,Banque,,,CG,,actif,,", ErreurReferentiel::ChampVide { ligne: 3, colonne: "ville" }),
        ("8300,,Banque,,,CG,,inactif,,", ErreurReferentiel::ChampVide { ligne: 3, colonne: "ville" }),
        ("8300,,Banque,,Ville,FR,,actif,,", ErreurReferentiel::PaysInconnu { ligne: 3, pays: "FR".to_owned() }),
        (
            "8300,,Banque,,Ville,CG,,suspendu,,",
            ErreurReferentiel::StatutInconnu { ligne: 3, statut: "suspendu".to_owned() },
        ),
        ("8208,,Autre,,Ville,CG,,actif,,", ErreurReferentiel::CodeEnDouble { ligne: 3, code: "8208".to_owned() }),
        ("8300,,Banque,,Ville,CG,,actif,,,de trop", ErreurReferentiel::ChampsEnTrop { ligne: 3 }),
        ("8300,,\"Banque,,Ville,CG,,actif,,", ErreurReferentiel::GuillemetNonFerme { ligne: 3 }),
        ("8300,,\"Banque\" SA,,Ville,CG,,actif,,", ErreurReferentiel::TexteApresGuillemet { ligne: 3 }),
    ] {
        let erreur = rejet(&fichier(&[bonne, ligne]));
        assert_eq!(erreur, attendu, "{ligne}");
        assert!(erreur.to_string().contains("ligne 3"), "{erreur}");
    }
    // La ligne annoncée est celle du fichier, champs sur plusieurs lignes compris
    let erreur =
        rejet(&fichier(&["8208,,\"Banque\nAlpha\",,Brazzaville,CG,,actif,,", "8300,,Banque,,Ville,ZZ,,actif,,"]));
    assert_eq!(erreur, ErreurReferentiel::PaysInconnu { ligne: 4, pays: "ZZ".to_owned() });
}
