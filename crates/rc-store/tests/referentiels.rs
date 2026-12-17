//! Référentiels SVT enregistrés : un changement n'est ni ignoré ni réécrit, un rapprochement utilise le
//! référentiel courant et le dit, le contrôle d'intégrité voit une falsification, une base à la version 2 est portée
//! à la version courante.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use rc_store::{
    Acteur, Depot, Enregistrement, ErreurStore, Etat, JsonCanonique, NouveauRapprochement, NouveauReferentiel,
    NouvelleLecture, Piece, RapprochementRange, ReferentielRange,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// SHA-256 de `version = 3\n`.
const JEU: &str = "a6302849064e016e520e513a22aef99a2d874333e7fcbf0b2c2260cb6ffb42f6";
const CONTENU_A: &str = r#"[{"code_sygma":"8208","statut":"actif"}]"#;
const CONTENU_B: &str = r#"[{"code_sygma":"8208","statut":"inactif"},{"code_sygma":"8300","statut":"actif"}]"#;

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

fn base_temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("rc-store-svt-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

fn importer(depot: &mut Depot, contenu: &str, nombre: u64) -> ReferentielRange {
    let empreinte = sha256(contenu.as_bytes());
    let origine = json!({ "fichier": "referentiel.csv" });
    let precedent_id = depot.referentiel_courant().unwrap().map(|courant| courant.id);
    let nouveau = NouveauReferentiel { sha256: &empreinte, nombre, contenu, precedent_id, origine: &origine };
    depot.enregistrer_referentiel(&Acteur::systeme(), &nouveau).unwrap()
}

fn lecture(depot: &mut Depot, contenu: &[u8], format: &str, resultat: &Value) -> i64 {
    let empreinte = sha256(contenu);
    let piece = Piece { sha256: &empreinte, taille: contenu.len() as u64, contenu: Some(contenu), nom: "piece" };
    let nouvelle = NouvelleLecture { piece, format, etat: Etat::Lu, motif: None, resultat, anomalies: &[] };
    match depot.enregistrer_lecture(&Acteur::systeme(), &nouvelle).unwrap() {
        Enregistrement::Nouveau { lecture_id, .. } | Enregistrement::DejaEnregistre { lecture_id, .. } => lecture_id,
    }
}

/// Base avec un jeu de règles, un export lu (lecture 1) et un relevé lu (lecture 2).
fn base_prete(depot: &mut Depot) {
    assert!(depot.enregistrer_jeu(&Acteur::systeme(), 3, JEU, "version = 3\n").unwrap());
    assert_eq!(lecture(depot, b"export", "sygma", &json!({ "etat": "lu", "lignes": [] })), 1);
    assert_eq!(lecture(depot, b"releve", "pdf", &json!({ "etat": "lu", "transactions": [] })), 2);
}

fn rapprocher(depot: &mut Depot, referentiel_id: Option<i64>) -> Result<RapprochementRange, String> {
    rapprocher_brut(depot, referentiel_id).map_err(|erreur| erreur.to_string())
}

fn rapprocher_brut(depot: &mut Depot, referentiel_id: Option<i64>) -> Result<RapprochementRange, ErreurStore> {
    let resultat = JsonCanonique::de(&json!({ "etat": "fait" }), "resultat").unwrap();
    let nouveau = NouveauRapprochement {
        export_lecture_id: 1,
        releves: &[2],
        jeu_sha256: JEU,
        referentiel_id,
        date_reference: "20/03/2026",
        resultat: &resultat,
        anomalies: &[],
    };
    depot.enregistrer_rapprochement(&Acteur::systeme(), &nouveau)
}

fn charge(depot: &Depot, seq: i64) -> Value {
    let evenements = depot.evenements().unwrap();
    let evenement = evenements.iter().find(|evenement| evenement.seq == seq).unwrap();
    serde_json::from_str(&evenement.payload_json).unwrap()
}

#[test]
fn changement_de_referentiel_ni_ignore_ni_reecrit() {
    let mut depot = Depot::en_memoire().unwrap();
    assert_eq!(depot.referentiel_courant().unwrap(), None);
    assert_eq!(importer(&mut depot, CONTENU_A, 1), ReferentielRange::Nouveau { referentiel_id: 1, audit_seq: 1 });
    // Le même référentiel, déjà courant : rien n'est écrit
    assert_eq!(importer(&mut depot, CONTENU_A, 1), ReferentielRange::DejaCourant { referentiel_id: 1, audit_seq: 1 });
    assert_eq!(depot.evenements().unwrap().len(), 1);
    assert_eq!(importer(&mut depot, CONTENU_B, 2), ReferentielRange::Nouveau { referentiel_id: 2, audit_seq: 2 });
    // Retour au premier contenu : c'est un changement, tracé comme tel, et l'enregistrement 1 reste en place
    assert_eq!(importer(&mut depot, CONTENU_A, 1), ReferentielRange::Nouveau { referentiel_id: 3, audit_seq: 3 });
    let courant = depot.referentiel_courant().unwrap().unwrap();
    assert_eq!((courant.id, courant.nombre, courant.contenu.as_str()), (3, 1, CONTENU_A));
    assert_eq!(courant.sha256, sha256(CONTENU_A.as_bytes()));
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements.len(), 3);
    assert!(evenements.iter().all(|evenement| evenement.action == "svt.referentiel_enregistre"));
    assert_eq!(evenements[1].object_id, sha256(CONTENU_B.as_bytes()));
    assert_eq!(
        charge(&depot, 3),
        json!({
            "referentiel_id": 3, "referentiel_precedent_id": 2, "nombre": 1,
            "origine": { "fichier": "referentiel.csv" },
        })
    );
    assert_eq!(charge(&depot, 1)["referentiel_precedent_id"], Value::Null);
    assert_eq!(depot.compter().unwrap().referentiels, 3);
    assert!(depot.verifier_integrite().unwrap().integre());
}

#[test]
fn referentiel_incoherent_refuse_rien_n_est_ecrit() {
    let mut depot = Depot::en_memoire().unwrap();
    let origine = json!({});
    let faux = NouveauReferentiel {
        sha256: &sha256(b"autre"),
        nombre: 1,
        contenu: CONTENU_A,
        precedent_id: None,
        origine: &origine,
    };
    let erreur = depot.enregistrer_referentiel(&Acteur::systeme(), &faux).unwrap_err();
    assert!(erreur.to_string().contains("n'est pas le SHA-256 de son contenu"), "{erreur}");
    let flottant = json!({ "taux": 1.5 });
    let empreinte = sha256(CONTENU_A.as_bytes());
    let decimal = NouveauReferentiel {
        sha256: &empreinte,
        nombre: 1,
        contenu: CONTENU_A,
        precedent_id: None,
        origine: &flottant,
    };
    let erreur = depot.enregistrer_referentiel(&Acteur::systeme(), &decimal).unwrap_err();
    assert!(erreur.to_string().contains("nombre non entier"), "{erreur}");
    assert!(depot.evenements().unwrap().is_empty());
    assert_eq!(depot.referentiel_courant().unwrap(), None);
}

#[test]
fn rapprochement_lie_au_referentiel_courant() {
    let mut depot = Depot::en_memoire().unwrap();
    base_prete(&mut depot);
    // Base sans référentiel : le rapprochement se fait sans, et ne peut pas en nommer un
    let Ok(RapprochementRange::Nouveau { rapprochement_id: 1, audit_seq: premier }) = rapprocher(&mut depot, None)
    else {
        panic!("premier rapprochement attendu");
    };
    assert!(rapprocher(&mut depot, Some(1)).unwrap_err().contains("référentiel SVT 1 inconnu de la base"));
    assert_eq!(charge(&depot, premier)["referentiel_id"], Value::Null);
    importer(&mut depot, CONTENU_A, 1);
    // La base porte un référentiel : le rapprochement doit l'utiliser
    assert!(rapprocher(&mut depot, None).unwrap_err().contains("un rapprochement doit l'utiliser"));
    // Même résultat, mais référentiel nouveau : c'est un fait nouveau, puis rejoué sans effet
    let Ok(RapprochementRange::Nouveau { rapprochement_id: 2, audit_seq: second }) = rapprocher(&mut depot, Some(1))
    else {
        panic!("second rapprochement attendu");
    };
    assert_eq!(
        rapprocher(&mut depot, Some(1)),
        Ok(RapprochementRange::DejaEnregistre { rapprochement_id: 2, audit_seq: second })
    );
    let trace = charge(&depot, second);
    assert_eq!(trace["referentiel_id"], json!(1));
    assert_eq!(trace["referentiel_sha256"], json!(sha256(CONTENU_A.as_bytes())));
    assert_eq!(trace["rapprochement_precedent_id"], json!(1));
    // Référentiel changé : l'ancien ne sert plus, le nouveau donne un fait nouveau
    importer(&mut depot, CONTENU_B, 2);
    let erreur = rapprocher(&mut depot, Some(1)).unwrap_err();
    assert!(erreur.contains("ce n'est pas le référentiel courant de la base (enregistrement 2)"), "{erreur}");
    assert!(rapprocher(&mut depot, Some(7)).unwrap_err().contains("référentiel SVT 7 inconnu de la base"));
    let avant = depot.evenements().unwrap().len();
    assert!(matches!(rapprocher(&mut depot, Some(2)), Ok(RapprochementRange::Nouveau { rapprochement_id: 3, .. })));
    assert_eq!(depot.evenements().unwrap().len(), avant + 1);
    assert_eq!(depot.compter().unwrap().rapprochements, 3);
    assert!(depot.verifier_integrite().unwrap().integre());
}

/// Base avec deux référentiels et un rapprochement lié au second, puis `alteration` faite à la main, tous
/// garde-fous retirés. Rend les défauts autres que les garde-fous retirés.
fn defauts_apres(nom: &str, alteration: &str) -> Vec<String> {
    let chemin = base_temporaire(nom);
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        base_prete(&mut depot);
        importer(&mut depot, CONTENU_A, 1);
        importer(&mut depot, CONTENU_B, 2);
        rapprocher(&mut depot, Some(2)).unwrap();
    }
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    let declencheurs: Vec<String> = directe
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")
        .unwrap()
        .query_map([], |ligne| ligne.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for declencheur in &declencheurs {
        directe.execute_batch(&format!("DROP TRIGGER {declencheur}")).unwrap();
    }
    directe.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    directe.execute_batch(alteration).unwrap();
    drop(directe);
    let etat = Depot::ouvrir_en_lecture(&chemin).unwrap().verifier_integrite().unwrap();
    std::fs::remove_file(&chemin).unwrap();
    assert!(etat.journal.valide);
    etat.defauts.into_iter().filter(|defaut| !defaut.starts_with("garde-fou absent ou affaibli : ")).collect()
}

#[test]
fn referentiel_falsifie_vu_par_le_controle() {
    assert_eq!(defauts_apres("intact", "SELECT 1"), Vec::<String>::new());
    let lie = "rapprochement 1 : différent de ce que dit sa ligne de journal 6";
    for (nom, alteration, attendus) in [
        (
            "contenu",
            "UPDATE referentiels_svt SET contenu = '[]' WHERE id = 2",
            vec!["référentiel SVT 2 : contenu différent de son empreinte"],
        ),
        (
            "nombre",
            "UPDATE referentiels_svt SET nombre = 9 WHERE id = 1",
            vec!["référentiel SVT 1 : sans sa ligne de journal 4, ou différent"],
        ),
        (
            "efface",
            "DELETE FROM referentiels_svt WHERE id = 2",
            vec!["ligne de journal 5 : référentiel SVT absent", lie],
        ),
        (
            "premier",
            "DELETE FROM referentiels_svt WHERE id = 1",
            vec!["référentiels SVT 1 à 1 absents", "ligne de journal 4 : référentiel SVT absent"],
        ),
        ("lien", "UPDATE rapprochement_referentiels SET referentiel_id = 1", vec![lie]),
        ("delie", "DELETE FROM rapprochement_referentiels", vec![lie]),
        (
            "orphelin",
            "INSERT INTO rapprochement_referentiels (rapprochement_id, referentiel_id) VALUES (9, 1)",
            vec!["1 référentiels SVT liés à un rapprochement absent"],
        ),
        (
            "echange",
            "UPDATE referentiels_svt SET sha256 = (SELECT sha256 FROM referentiels_svt WHERE id = 1), contenu = \
             (SELECT contenu FROM referentiels_svt WHERE id = 1) WHERE id = 2",
            vec!["référentiel SVT 2 : sans sa ligne de journal 5, ou différent", lie],
        ),
    ] {
        assert_eq!(defauts_apres(nom, alteration), attendus, "{nom}");
    }
}

#[test]
fn base_a_la_version_2_portee_a_la_version_courante_et_le_journal_le_dit() {
    let chemin = base_temporaire("migration");
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        base_prete(&mut depot);
        rapprocher(&mut depot, None).unwrap();
    }
    // Retour à la version 2 : sans les tables des versions 3 et 4 ni leurs garde-fous
    let directe = rusqlite::Connection::open(&chemin).unwrap();
    directe
        .execute_batch("DROP TABLE instance; DROP TABLE rapprochement_referentiels; DROP TABLE referentiels_svt;")
        .unwrap();
    directe.execute_batch("PRAGMA user_version = 2").unwrap();
    drop(directe);
    let erreur = Depot::ouvrir_en_lecture(&chemin).err().unwrap();
    assert!(erreur.to_string().contains("version de schéma 2"), "{erreur}");
    let mut depot = Depot::ouvrir(&chemin).unwrap();
    let evenements = depot.evenements().unwrap();
    assert_eq!(evenements.len(), 5);
    assert_eq!(evenements[4].action, "base.schema_migre");
    assert_eq!(charge(&depot, 5), json!({ "de": 2, "a": 4, "declencheurs_reposes": [] }));
    // Le rapprochement d'avant la migration reste juste ; la base migrée sert tout de suite
    assert!(depot.verifier_integrite().unwrap().integre());
    importer(&mut depot, CONTENU_A, 1);
    assert!(matches!(rapprocher(&mut depot, Some(1)), Ok(RapprochementRange::Nouveau { rapprochement_id: 2, .. })));
    assert!(depot.verifier_integrite().unwrap().integre());
    drop(depot);
    assert_eq!(Depot::ouvrir_en_lecture(&chemin).unwrap().evenements().unwrap().len(), 7);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn import_qui_a_lu_un_referentiel_depasse_refuse_rien_n_est_ecrit() {
    let mut depot = Depot::en_memoire().unwrap();
    importer(&mut depot, CONTENU_A, 1);
    // Deux imports ont lu le référentiel 1 ; le premier écrit, le second décrit un changement qui n'est plus le sien
    importer(&mut depot, CONTENU_B, 2);
    let autre = r#"[{"code_sygma":"8401","statut":"actif"}]"#;
    let (empreinte, origine) = (sha256(autre.as_bytes()), json!({ "ecarts": "par rapport au référentiel 1" }));
    let lu_trop_tot = |precedent_id| NouveauReferentiel {
        sha256: &empreinte,
        nombre: 1,
        contenu: autre,
        precedent_id,
        origine: &origine,
    };
    for precedent_id in [Some(1), None, Some(9)] {
        let erreur = depot.enregistrer_referentiel(&Acteur::systeme(), &lu_trop_tot(precedent_id)).unwrap_err();
        assert!(matches!(erreur, ErreurStore::ARelancer(_)), "{erreur:?}");
        assert!(erreur.to_string().contains("n'est plus celui que l'import a lu"), "{erreur}");
    }
    assert_eq!(depot.evenements().unwrap().len(), 2);
    assert_eq!(depot.referentiel_courant().unwrap().unwrap().id, 2);
    // Relu, l'import passe ; le référentiel déjà courant reste sans effet, quel que soit le précédent annoncé
    assert!(matches!(
        depot.enregistrer_referentiel(&Acteur::systeme(), &lu_trop_tot(Some(2))),
        Ok(ReferentielRange::Nouveau { referentiel_id: 3, .. })
    ));
    assert!(matches!(
        depot.enregistrer_referentiel(&Acteur::systeme(), &lu_trop_tot(Some(1))),
        Ok(ReferentielRange::DejaCourant { referentiel_id: 3, .. })
    ));
    assert!(depot.verifier_integrite().unwrap().integre());
}

#[test]
fn rapprochement_qui_a_lu_un_referentiel_depasse_est_a_relancer_un_inconnu_est_refuse() {
    let mut depot = Depot::en_memoire().unwrap();
    base_prete(&mut depot);
    // Un import a eu lieu après la lecture du courant (aucun, puis le 1) : refus à relancer
    importer(&mut depot, CONTENU_A, 1);
    let erreur = rapprocher_brut(&mut depot, None).unwrap_err();
    assert!(matches!(erreur, ErreurStore::ARelancer(_)), "{erreur:?}");
    importer(&mut depot, CONTENU_B, 2);
    let erreur = rapprocher_brut(&mut depot, Some(1)).unwrap_err();
    assert!(matches!(erreur, ErreurStore::ARelancer(_)), "{erreur:?}");
    assert!(erreur.to_string().contains("relancer le rapprochement"), "{erreur}");
    // Un référentiel que la base n'a jamais enregistré n'est pas une course : donnée refusée
    for inconnu in [Some(3), Some(0), Some(-1)] {
        let erreur = rapprocher_brut(&mut depot, inconnu).unwrap_err();
        assert!(matches!(erreur, ErreurStore::Integrite(_)), "{inconnu:?} : {erreur:?}");
    }
    let mut vide = Depot::en_memoire().unwrap();
    base_prete(&mut vide);
    assert!(matches!(rapprocher_brut(&mut vide, Some(1)).unwrap_err(), ErreurStore::Integrite(_)));
    assert_eq!(depot.compter().unwrap().rapprochements, 0);
}
