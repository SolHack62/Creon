//! Enregistrement d'une lecture : pièce, lecture, anomalies et ligne de journal écrites ensemble ou pas du tout ;
//! une même empreinte rejouée avec le même résultat n'écrit rien ; un changement d'état est toujours tracé.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;
use std::path::PathBuf;

use rc_store::{Acteur, AnomalieLue, Depot, Enregistrement, ErreurStore, Etat, NouvelleLecture, Piece};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const CONTENU: &[u8] = b"%PDF-1.4 piece fictive";

fn sha256(octets: &[u8]) -> String {
    Sha256::digest(octets).iter().map(|octet| format!("{octet:02x}")).collect()
}

/// Lecture d'une pièce, avec ses données possédées pour que les tests composent librement.
struct Cas {
    sha256: String,
    contenu: Option<Vec<u8>>,
    taille: u64,
    etat: Etat,
    motif: Option<&'static str>,
    resultat: Value,
    anomalies: Vec<AnomalieLue<'static>>,
}

impl Cas {
    fn lu() -> Self {
        Self {
            sha256: sha256(CONTENU),
            contenu: Some(CONTENU.to_vec()),
            taille: CONTENU.len() as u64,
            etat: Etat::Lu,
            motif: None,
            resultat: json!({ "etat": "lu", "transactions": [{ "nrt": "R1/103", "montant_debit": "975000" }] }),
            anomalies: Vec::new(),
        }
    }

    fn rejete(motif: &'static str) -> Self {
        Self {
            etat: Etat::Rejete,
            motif: Some(motif),
            resultat: json!({ "etat": "rejete", "motif": motif }),
            ..Self::lu()
        }
    }

    fn image() -> Self {
        let anomalie =
            AnomalieLue { type_anomalie: "PDF_IMAGE".to_owned(), contenu: Cow::Owned(json!({ "pages": [2, 3] })) };
        Self { anomalies: vec![anomalie], ..Self::rejete("image") }
    }

    fn enregistrer(&self, depot: &mut Depot) -> Result<Enregistrement, ErreurStore> {
        let piece =
            Piece { sha256: &self.sha256, taille: self.taille, contenu: self.contenu.as_deref(), nom: "releve.pdf" };
        let lecture = NouvelleLecture {
            piece,
            format: "pdf",
            etat: self.etat,
            motif: self.motif,
            resultat: &self.resultat,
            anomalies: &self.anomalies,
        };
        depot.enregistrer_lecture(&Acteur::systeme(), &lecture)
    }
}

/// Nombres de pièces, de lectures, d'anomalies et de lignes de journal.
fn comptes(depot: &Depot) -> (u64, u64, u64, u64) {
    let etat = depot.compter().unwrap();
    (etat.pieces, etat.lectures, etat.anomalies, etat.evenements)
}

fn nouveau(enregistrement: Enregistrement) -> (i64, i64) {
    match enregistrement {
        Enregistrement::Nouveau { lecture_id, audit_seq } => (lecture_id, audit_seq),
        Enregistrement::DejaEnregistre { .. } => panic!("nouvel enregistrement attendu : {enregistrement:?}"),
    }
}

fn base_temporaire(nom: &str) -> PathBuf {
    let chemin = std::env::temp_dir().join(format!("rc-store-{}-{nom}.sqlite", std::process::id()));
    let _absent = std::fs::remove_file(&chemin);
    chemin
}

#[test]
fn lecture_lue_enregistree_avec_sa_piece_et_sa_ligne_de_journal() {
    let mut depot = Depot::en_memoire().unwrap();
    let (lecture_id, audit_seq) = nouveau(Cas::lu().enregistrer(&mut depot).unwrap());
    assert_eq!((lecture_id, audit_seq), (1, 1));
    assert_eq!(comptes(&depot), (1, 1, 0, 1));
    assert_eq!(depot.contenu_piece(&sha256(CONTENU)).unwrap().as_deref(), Some(CONTENU));
    let evenement = &depot.evenements().unwrap()[0];
    assert_eq!((evenement.action.as_str(), evenement.object_type.as_str()), ("piece.lecture", "piece"));
    assert_eq!(evenement.object_id, sha256(CONTENU));
    let charge: Value = serde_json::from_str(&evenement.payload_json).unwrap();
    assert_eq!((&charge["etat"], &charge["motif"], &charge["lecture_id"]), (&json!("lu"), &Value::Null, &json!(1)));
    assert_eq!(charge["resultat_sha256"].as_str().unwrap().len(), 64);
    assert!(depot.verifier_journal().unwrap().valide);
}

#[test]
fn meme_empreinte_rejouee_apres_un_succes_n_ecrit_rien() {
    let mut depot = Depot::en_memoire().unwrap();
    let premier = nouveau(Cas::lu().enregistrer(&mut depot).unwrap());
    for _ in 0..3 {
        let rejoue = Cas::lu().enregistrer(&mut depot).unwrap();
        assert_eq!(rejoue, Enregistrement::DejaEnregistre { lecture_id: premier.0, audit_seq: premier.1 });
    }
    assert_eq!(comptes(&depot), (1, 1, 0, 1));
}

#[test]
fn meme_empreinte_rejouee_apres_un_rejet_n_ajoute_ni_anomalie_ni_ligne_de_journal() {
    for cas in [Cas::rejete("memoire"), Cas::rejete("delai"), Cas::image()] {
        let mut depot = Depot::en_memoire().unwrap();
        let premier = nouveau(cas.enregistrer(&mut depot).unwrap());
        let avant = comptes(&depot);
        assert_eq!(avant, (1, 1, cas.anomalies.len() as u64, 1));
        let rejoue = cas.enregistrer(&mut depot).unwrap();
        assert_eq!(rejoue, Enregistrement::DejaEnregistre { lecture_id: premier.0, audit_seq: premier.1 });
        assert_eq!(comptes(&depot), avant, "{:?}", cas.motif);
    }
}

#[test]
fn changement_d_etat_toujours_trace_meme_pour_revenir_a_un_etat_deja_vu() {
    let mut depot = Depot::en_memoire().unwrap();
    // Rejet mémoire, puis lecture réussie sous un plafond plus haut, puis de nouveau un rejet mémoire
    assert_eq!(nouveau(Cas::rejete("memoire").enregistrer(&mut depot).unwrap()), (1, 1));
    assert_eq!(nouveau(Cas::lu().enregistrer(&mut depot).unwrap()), (2, 2));
    assert_eq!(nouveau(Cas::rejete("memoire").enregistrer(&mut depot).unwrap()), (3, 3));
    // Un autre motif de rejet est aussi un changement
    assert_eq!(nouveau(Cas::rejete("delai").enregistrer(&mut depot).unwrap()), (4, 4));
    // Un autre résultat pour le même état aussi
    let autre = Cas {
        resultat: json!({ "etat": "rejete", "motif": "delai", "limites": { "delai_ms": 9 } }),
        ..Cas::rejete("delai")
    };
    assert_eq!(nouveau(autre.enregistrer(&mut depot).unwrap()), (5, 5));
    // Une seule pièce, cinq lectures gardées, cinq lignes de journal chaînées
    assert_eq!(comptes(&depot), (1, 5, 0, 5));
    assert!(depot.verifier_journal().unwrap().valide);
    let precedentes: Vec<Value> = depot
        .evenements()
        .unwrap()
        .iter()
        .map(|evenement| {
            serde_json::from_str::<Value>(&evenement.payload_json).unwrap()["lecture_precedente_id"].clone()
        })
        .collect();
    assert_eq!(precedentes, vec![Value::Null, json!(1), json!(2), json!(3), json!(4)]);
}

#[test]
fn anomalie_enregistree_en_entier_avec_sa_lecture() {
    let mut depot = Depot::en_memoire().unwrap();
    let (lecture_id, _) = nouveau(Cas::image().enregistrer(&mut depot).unwrap());
    let anomalies = depot.anomalies_de(lecture_id).unwrap();
    assert_eq!(
        anomalies,
        vec![AnomalieLue { type_anomalie: "PDF_IMAGE".to_owned(), contenu: Cow::Owned(json!({ "pages": [2, 3] })) }]
    );
    let charge: Value = serde_json::from_str(&depot.evenements().unwrap()[0].payload_json).unwrap();
    // Une ligne de journal compte les anomalies par type ; leur contenu est tenu par leur empreinte
    assert_eq!(charge["anomalies_par_type"], json!({ "PDF_IMAGE": 1 }));
    assert!(charge.get("anomalies").is_none(), "{charge}");
}

#[test]
fn erreur_en_cours_d_ecriture_rien_n_est_garde() {
    let mut depot = Depot::en_memoire().unwrap();
    // La deuxième anomalie est refusée par la base, après la pièce, la ligne de journal, la lecture et la première
    let anomalies = vec![
        AnomalieLue { type_anomalie: "PDF_IMAGE".to_owned(), contenu: Cow::Owned(json!({})) },
        AnomalieLue { type_anomalie: String::new(), contenu: Cow::Owned(json!({})) },
    ];
    let cas = Cas { anomalies, ..Cas::rejete("image") };
    assert!(cas.enregistrer(&mut depot).is_err());
    assert_eq!(comptes(&depot), (0, 0, 0, 0));
    assert!(depot.verifier_journal().unwrap().valide);
    // L'enregistrement suivant repart du premier numéro : aucun trou dans le journal
    assert_eq!(nouveau(Cas::lu().enregistrer(&mut depot).unwrap()), (1, 1));
}

#[test]
fn piece_qui_ne_correspond_pas_a_son_empreinte_refusee() {
    let mut depot = Depot::en_memoire().unwrap();
    let faux_contenu = Cas { contenu: Some(b"autre contenu de meme taille".to_vec()), ..Cas::lu() };
    let fausse_taille = Cas { taille: 3, ..Cas::lu() };
    let fausse_empreinte = Cas { sha256: "ABC".to_owned(), contenu: None, ..Cas::lu() };
    let motif_sans_rejet = Cas { motif: Some("image"), ..Cas::lu() };
    let rejet_sans_motif = Cas { motif: None, ..Cas::rejete("image") };
    for cas in [faux_contenu, fausse_taille, fausse_empreinte, motif_sans_rejet, rejet_sans_motif] {
        let erreur = cas.enregistrer(&mut depot).unwrap_err();
        assert!(matches!(erreur, ErreurStore::Integrite(_)), "{erreur}");
    }
    assert_eq!(comptes(&depot), (0, 0, 0, 0));
    // Même empreinte déjà rangée avec une autre taille : refus, rien de plus n'est écrit
    Cas::lu().enregistrer(&mut depot).unwrap();
    let autre_taille = Cas { contenu: None, taille: 999, ..Cas::rejete("delai") };
    assert!(matches!(autre_taille.enregistrer(&mut depot).unwrap_err(), ErreurStore::Integrite(_)));
    assert_eq!(comptes(&depot), (1, 1, 0, 1));
}

#[test]
fn piece_trop_grande_tracee_sans_son_contenu() {
    let mut depot = Depot::en_memoire().unwrap();
    let cas = Cas { sha256: "ab".repeat(32), contenu: None, taille: 70 << 20, ..Cas::rejete("illisible") };
    nouveau(cas.enregistrer(&mut depot).unwrap());
    assert_eq!(depot.contenu_piece(&"ab".repeat(32)).unwrap(), None);
    assert_eq!(comptes(&depot), (1, 1, 0, 1));
}

#[test]
fn base_rouverte_les_donnees_sont_la_et_le_rejeu_reste_sans_effet() {
    let chemin = base_temporaire("rouverte");
    let premier = nouveau(Cas::image().enregistrer(&mut Depot::ouvrir(&chemin).unwrap()).unwrap());
    let mut depot = Depot::ouvrir(&chemin).unwrap();
    assert_eq!(comptes(&depot), (1, 1, 1, 1));
    let rejoue = Cas::image().enregistrer(&mut depot).unwrap();
    assert_eq!(rejoue, Enregistrement::DejaEnregistre { lecture_id: premier.0, audit_seq: premier.1 });
    assert!(depot.verifier_journal().unwrap().valide);
    drop(depot);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn rien_ne_se_modifie_ni_ne_s_efface() {
    let chemin = base_temporaire("ajout-seul");
    Cas::image().enregistrer(&mut Depot::ouvrir(&chemin).unwrap()).unwrap();
    let directe = Connection::open(&chemin).unwrap();
    for table in ["audit_events", "pieces", "lectures", "anomalies"] {
        let modifiee = directe.execute(&format!("UPDATE {table} SET rowid = rowid + 100"), []);
        assert!(modifiee.is_err(), "UPDATE {table}");
        let effacee = directe.execute(&format!("DELETE FROM {table}"), []);
        assert!(effacee.is_err(), "DELETE {table}");
    }
    drop(directe);
    assert_eq!(comptes(&Depot::ouvrir(&chemin).unwrap()), (1, 1, 1, 1));
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn journal_falsifie_detecte_et_garde_fous_reposes_a_l_ouverture() {
    let chemin = base_temporaire("falsifie");
    {
        let mut depot = Depot::ouvrir(&chemin).unwrap();
        Cas::rejete("memoire").enregistrer(&mut depot).unwrap();
        Cas::lu().enregistrer(&mut depot).unwrap();
        Cas::rejete("delai").enregistrer(&mut depot).unwrap();
    }
    let directe = Connection::open(&chemin).unwrap();
    directe.execute_batch("DROP TRIGGER audit_events_no_update").unwrap();
    directe.execute("UPDATE audit_events SET payload_json = '{}' WHERE seq = 2", []).unwrap();
    drop(directe);
    // À l'ouverture, le garde-fou retiré est reposé, ce qui ajoute une ligne au journal ; la falsification
    // reste visible
    let depot = Depot::ouvrir(&chemin).unwrap();
    let etat = depot.verifier_journal().unwrap();
    assert_eq!((etat.valide, etat.nombre, etat.premiere_ligne_fausse), (false, 4, Some(2)));
    drop(depot);
    let directe = Connection::open(&chemin).unwrap();
    assert!(directe.execute("UPDATE audit_events SET payload_json = '{}' WHERE seq = 3", []).is_err());
    drop(directe);
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn fichier_qui_n_est_pas_une_base_du_produit_refuse() {
    let chemin = base_temporaire("etrangere");
    let etrangere = Connection::open(&chemin).unwrap();
    etrangere.execute_batch("CREATE TABLE autre (x INTEGER); PRAGMA user_version = 7;").unwrap();
    drop(etrangere);
    assert!(matches!(Depot::ouvrir(&chemin).unwrap_err(), ErreurStore::Schema(_)));
    std::fs::remove_file(&chemin).unwrap();
}
