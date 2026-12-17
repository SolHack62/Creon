//! Profil d'institution en TOML : identité (institution, version, SHA-256 du contenu aux fins de ligne normalisées)
//! et correspondance des en-têtes de la pièce vers les colonnes canoniques des attendus ; tout défaut le refuse.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_rules::{charger_profil, lire_profil, sha256_hex, PROFIL_MAX};

const PROFIL: &str = "version = 2\r\ninstitution = \"Banque fictive\"\r\n\r\n[attendus.colonnes]\r\n\
montant_cash = \"Montant\"\r\ncode_titre = \"Ref titre\"\r\n";

#[test]
fn profil_lu_avec_son_identite_et_ses_colonnes_triees() {
    let profil = lire_profil(PROFIL.as_bytes()).unwrap();
    assert_eq!((profil.institution.as_str(), profil.version), ("Banque fictive", 2));
    assert_eq!(profil.sha256, sha256_hex(PROFIL.replace("\r\n", "\n").as_bytes()), "fins de ligne normalisées");
    assert_eq!(
        profil.colonnes_attendus,
        vec![("code_titre".to_owned(), "Ref titre".to_owned()), ("montant_cash".to_owned(), "Montant".to_owned())]
    );
    let sans_colonnes = lire_profil(b"version = 1\ninstitution = \"B\"\n").unwrap();
    assert!(sans_colonnes.colonnes_attendus.is_empty());
}

#[test]
fn profil_refuse_au_moindre_defaut() {
    for (contenu, cause) in [
        (&b"\xff\xfe"[..], "UTF-8"),
        (b"version = ", "TOML"),
        (b"institution = \"B\"\n", "version"),
        (b"version = 0\ninstitution = \"B\"\n", "version"),
        (b"version = 1\n", "institution"),
        (b"version = 1\ninstitution = \"  \"\n", "institution"),
        (b"version = 1\ninstitution = \"B\"\nbanque = 1\n", "banque"),
        (b"version = 1\ninstitution = \"B\"\n[attendus]\ncolones = {}\n", "colones"),
        (b"version = 1\ninstitution = \"B\"\n[attendus.colonnes]\ncode_titre = 3\n", "code_titre"),
        (b"version = 1\ninstitution = \"B\"\n[attendus.colonnes]\ncode_titre = \"\"\n", "code_titre"),
    ] {
        let erreur = lire_profil(contenu).unwrap_err();
        assert!(erreur.0.contains(cause), "{:?} : {}", String::from_utf8_lossy(contenu), erreur.0);
    }
}

#[test]
fn profil_qui_n_est_pas_un_fichier_ordinaire_ou_trop_grand_refuse_sans_etre_lu_en_entier() {
    let dossier = std::env::temp_dir().join(format!("rc-rules-profil-{}", std::process::id()));
    std::fs::create_dir_all(&dossier).unwrap();
    let refus = charger_profil(&dossier).unwrap_err();
    assert!(refus.0.contains("fichier ordinaire"), "{}", refus.0);
    // Un profil valide allongé d'un commentaire au-delà du plafond est refusé, pas lu
    let grand = dossier.join("grand.toml");
    let remplissage = PROFIL_MAX as usize + 1 - PROFIL.len() - 2;
    std::fs::write(&grand, format!("{PROFIL}# {}", "x".repeat(remplissage))).unwrap();
    assert_eq!(std::fs::metadata(&grand).unwrap().len(), PROFIL_MAX + 1);
    let refus = charger_profil(&grand).unwrap_err();
    assert!(refus.0.contains("octets"), "{}", refus.0);
    // Au plafond exactement, le profil est lu
    std::fs::write(&grand, format!("{PROFIL}# {}", "x".repeat(remplissage - 1))).unwrap();
    assert_eq!(charger_profil(&grand).unwrap().version, 2);
    std::fs::remove_dir_all(&dossier).unwrap();
}
