//! Classeur de restitution : cinq feuilles fixes, une ligne d'en-têtes puis une ligne par fait, sans fusion,
//! cellules typées, octets identiques à chaque génération ; refus nommé plutôt qu'un arrondi ou une coupure.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Cursor;

use calamine::{Data, Reader, Xlsx};
use rc_report::{
    classeur, synthese, synthese_mesuree, DocumentRange, ErreurReport, LigneJournal, Mesure, PieceUtilisee,
    Restitution, FEUILLES, TEMPS_MANUEL_REFERENCE_MS_PAR_LIGNE,
};
use serde_json::{json, Value};

fn ligne_de_journal(seq: i64, action: &str, actor: &str, role: &str) -> LigneJournal {
    LigneJournal {
        seq,
        ts_utc: format!("2026-03-20T10:00:0{seq}.000000Z"),
        actor: actor.to_owned(),
        role: role.to_owned(),
        action: action.to_owned(),
        object_type: "objet".to_owned(),
        object_id: format!("objet-{seq}"),
        payload_json: format!(r#"{{"seq":{seq}}}"#),
        prev_hash: "0".repeat(64),
        hash: format!("{seq}").repeat(64),
    }
}

fn piece(role: &str, lecture_id: i64, format: &str) -> PieceUtilisee {
    PieceUtilisee {
        role: role.to_owned(),
        lecture_id,
        sha256: format!("{lecture_id}").repeat(64),
        nom: format!("{role}.{format}"),
        taille: 1000 + u64::try_from(lecture_id).unwrap(),
        format: format.to_owned(),
        etat: "lu".to_owned(),
        lue_utc: format!("2026-03-20T09:00:0{lecture_id}.000000Z"),
        audit_seq: lecture_id + 1,
    }
}

fn ligne(code_titre: &str, montant: &str, rapprochee: bool, bloquee: bool) -> Value {
    json!({
        "bic_svt": "CORITDND", "bloquee": bloquee, "code_operation": "MATU", "code_sygma_svt": "8208",
        "code_titre": code_titre, "date_reglement": "12/03/2026", "famille": "BTA", "m_date": "nan",
        "montant_cash": montant, "num_emission": "2001", "pays": "CG", "qty_titre": "1", "serie": "1",
        "status": "Traité", "value": montant, "reconcilie": rapprochee,
        "nrt": if rapprochee { json!("R2472761/103") } else { Value::Null },
        "montant_pdf": if rapprochee { json!("974992.44") } else { Value::Null },
        "sens_pdf": if rapprochee { json!("debit") } else { Value::Null },
        "ecart": if rapprochee { json!("7.56") } else { Value::Null },
        "regle": if rapprochee { json!("R1_COMPTE_MONTANT") } else { Value::Null },
        "tolerance": if rapprochee { json!("10") } else { Value::Null },
        "severite": if rapprochee { json!("CRITICAL") } else { Value::Null },
        "regle_severite": if rapprochee { json!("S2_AGE") } else { Value::Null },
    })
}

fn restitution() -> Restitution {
    avec_document(|_| {})
}

/// Restitution dont le document est changé par `changer` avant d'être tenu comme un document rangé.
fn avec_document(changer: impl FnOnce(&mut Value)) -> Restitution {
    let mut document = document_de_base();
    changer(&mut document);
    let document = DocumentRange::depuis_valeur(&document).unwrap();
    Restitution { document, ..restitution_sans_document() }
}

/// Document de base des essais.
fn document_de_base() -> Value {
    json!({
        "etat": "fait",
        "export": { "sha256": "1".repeat(64), "lecture_id": 1 },
        "releves": [{ "sha256": "2".repeat(64), "lecture_id": 2, "pays": "CG" }],
        "regles": { "version": 3, "sha256": "a".repeat(64), "tolerance_r1": "10" },
        "date_reference": "20/03/2026",
        "referentiel_svt": { "etat": "utilise", "referentiel_id": 1, "sha256": "b".repeat(64), "nombre": 4 },
        "svt_inconnus": [],
        "feuilles_bloquees": [{ "pays": "CG", "code_titre": "CG1100002003" }],
        "lignes": [
            ligne("CG1100002001", "975000", true, false),
            ligne("CG1100002002", "120000", false, false),
            ligne("CG1100002003", "50000", false, true),
        ],
        "anomalies": [{
            "type_anomalie": "ERREUR_STATUS", "code_titre": "CG1100002007", "code_svt": "8300",
            "bic_svt": "BICERR", "montant_xls": "7", "montant_pdf": null, "ecart": null, "nrt": null,
            "detail": "Ligne ignorée", "date_operation": null, "severite": "CRITICAL",
            "regle_severite": "S1_BLOCKING_TYPE",
        }],
        "jours_de_releve_sans_ligne": [],
        "resume": {
            "nb_rapproches_exacts": 0, "nb_rapproches_dans_tolerance": 1, "somme_ecarts_absolus": "7.56",
            "tolerance": "10", "regle": "R1_COMPTE_MONTANT",
        },
    })
}

/// Restitution des essais, son document vide.
fn restitution_sans_document() -> Restitution {
    let document = DocumentRange::depuis_valeur(&json!({})).unwrap();
    Restitution {
        rapprochement_id: 1,
        fait_utc: "2026-03-20T10:00:04.123456Z".to_owned(),
        audit_seq: 4,
        mode: Some("demo".to_owned()),
        document,
        pieces: vec![piece("export", 1, "sygma"), piece("releve", 2, "pdf")],
        journal: vec![
            ligne_de_journal(1, "base.mode_declare", "a.mbarga", "operateur"),
            ligne_de_journal(2, "piece.lecture", "a.mbarga", "operateur"),
            ligne_de_journal(3, "piece.lecture", "a.mbarga", "operateur"),
            ligne_de_journal(4, "rapprochement.fait", "n.essomba", "operateur"),
        ],
    }
}

fn ouvrir(octets: Vec<u8>) -> Xlsx<Cursor<Vec<u8>>> {
    Xlsx::new(Cursor::new(octets)).unwrap()
}

/// Lignes de la feuille, en-têtes compris.
fn lignes(classeur: &mut Xlsx<Cursor<Vec<u8>>>, feuille: &str) -> Vec<Vec<Data>> {
    classeur.worksheet_range(feuille).unwrap().rows().map(<[Data]>::to_vec).collect()
}

fn entetes(classeur: &mut Xlsx<Cursor<Vec<u8>>>, feuille: &str) -> Vec<String> {
    lignes(classeur, feuille)[0].iter().map(ToString::to_string).collect()
}

/// Cellule de la ligne `rang` (1 : première ligne après les en-têtes) sous l'en-tête `colonne`.
fn cellule(classeur: &mut Xlsx<Cursor<Vec<u8>>>, feuille: &str, rang: usize, colonne: &str) -> Data {
    let position = entetes(classeur, feuille).iter().position(|entete| entete == colonne).unwrap();
    lignes(classeur, feuille)[rang].get(position).cloned().unwrap_or(Data::Empty)
}

#[test]
fn cinq_feuilles_dans_l_ordre_avec_leurs_en_tetes() {
    let mut lu = ouvrir(classeur(&restitution()).unwrap());
    assert_eq!(FEUILLES, ["Synthese", "Rapprochements", "Ecarts_Anomalies", "Journal_Piste_Audit", "Detail_Pieces"]);
    assert_eq!(lu.sheet_names(), FEUILLES.map(str::to_owned).to_vec());
    assert_eq!(
        entetes(&mut lu, "Rapprochements"),
        [
            "Rang",
            "Pays",
            "Code_titre",
            "Famille",
            "Serie",
            "Num_emission",
            "Code_operation",
            "Date_reglement",
            "Quantite",
            "Value",
            "Montant_cash",
            "Code_SVT",
            "BIC_SVT",
            "Statut",
            "Bloquee",
            "Reconcilie",
            "NRT",
            "Montant_PDF",
            "Sens_PDF",
            "Ecart",
            "Regle",
            "Tolerance",
            "Severite",
            "Regle_severite",
        ]
    );
    assert_eq!(
        entetes(&mut lu, "Ecarts_Anomalies"),
        [
            "Rang",
            "Type_anomalie",
            "Severite",
            "Regle_severite",
            "Code_titre",
            "Code_SVT",
            "BIC_SVT",
            "Montant_XLS",
            "Montant_PDF",
            "Ecart",
            "NRT",
            "Date_operation",
            "Detail",
        ]
    );
    assert_eq!(
        entetes(&mut lu, "Journal_Piste_Audit"),
        [
            "Seq",
            "Horodatage_UTC",
            "Acteur",
            "Role",
            "Action",
            "Type_objet",
            "Objet",
            "Charge_JSON",
            "Empreinte_precedente",
            "Empreinte",
        ]
    );
    assert_eq!(
        entetes(&mut lu, "Detail_Pieces"),
        ["Role", "Lecture_id", "SHA256", "Nom_initial", "Taille_octets", "Format", "Etat", "Lue_UTC", "Audit_seq"]
    );
    assert_eq!(entetes(&mut lu, "Synthese")[..4], ["Rapprochement_id", "Etat", "Mode", "Acteur"]);
}

#[test]
fn une_ligne_par_fait_sans_cellule_fusionnee_ni_total() {
    let mut lu = ouvrir(classeur(&restitution()).unwrap());
    let attendu = [("Synthese", 1), ("Rapprochements", 3), ("Ecarts_Anomalies", 1), ("Journal_Piste_Audit", 4)];
    for (feuille, nombre) in attendu.into_iter().chain([("Detail_Pieces", 2)]) {
        assert_eq!(lignes(&mut lu, feuille).len(), nombre + 1, "{feuille}");
        let fusions = lu.merge_cells_by_sheet_name(feuille).unwrap();
        assert!(fusions.is_empty(), "{feuille} : {fusions:?}");
    }
}

#[test]
fn montants_compteurs_booleens_et_dates_dans_des_cellules_typees() {
    let mut lu = ouvrir(classeur(&restitution()).unwrap());
    assert_eq!(cellule(&mut lu, "Rapprochements", 1, "Rang"), Data::Float(1.0));
    assert_eq!(cellule(&mut lu, "Rapprochements", 1, "Montant_cash"), Data::Float(975_000.0));
    assert_eq!(cellule(&mut lu, "Rapprochements", 1, "Ecart"), Data::Float(7.56));
    assert_eq!(cellule(&mut lu, "Rapprochements", 1, "Reconcilie"), Data::Bool(true));
    assert_eq!(cellule(&mut lu, "Rapprochements", 3, "Bloquee"), Data::Bool(true));
    assert_eq!(cellule(&mut lu, "Rapprochements", 1, "NRT"), Data::String("R2472761/103".to_owned()));
    assert_eq!(cellule(&mut lu, "Rapprochements", 2, "Montant_PDF"), Data::Empty, "absent : cellule vide");
    let Data::DateTime(date) = cellule(&mut lu, "Rapprochements", 1, "Date_reglement") else {
        panic!("date de règlement attendue en cellule date");
    };
    assert_eq!(date.as_datetime().unwrap().date().to_string(), "2026-03-12");
    assert_eq!(cellule(&mut lu, "Detail_Pieces", 2, "Taille_octets"), Data::Float(1002.0));
    assert_eq!(cellule(&mut lu, "Journal_Piste_Audit", 4, "Acteur"), Data::String("n.essomba".to_owned()));
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Somme_ecarts_absolus"), Data::Float(7.56));
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Mode"), Data::String("demo".to_owned()));
}

#[test]
fn octets_identiques_a_chaque_generation() {
    let premier = classeur(&restitution()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(classeur(&restitution()).unwrap(), premier, "aucune horloge n'entre dans le classeur");
    let mut autre = restitution();
    autre.rapprochement_id = 2;
    assert_ne!(classeur(&autre).unwrap(), premier);
}

#[test]
fn montant_hors_precision_refuse_en_nommant_la_ligne() {
    let trop_grand = avec_document(|document| {
        document["lignes"][1]["montant_cash"] = json!("1234567890123456");
    });
    let erreur = classeur(&trop_grand).unwrap_err();
    assert_eq!(
        erreur,
        ErreurReport::MontantHorsPrecision {
            feuille: "Rapprochements",
            ligne: 3,
            colonne: "Montant_cash",
            valeur: "1234567890123456".to_owned(),
        }
    );
    let message = erreur.to_string();
    assert!(message.contains("ligne 3") && message.contains("aucun classeur"), "{message}");
}

#[test]
fn texte_trop_long_pour_une_cellule_refuse_plutot_que_coupe() {
    let mut longue = restitution();
    longue.journal[1].payload_json = "x".repeat(32_768);
    let erreur = classeur(&longue).unwrap_err();
    assert!(
        matches!(
            erreur,
            ErreurReport::TexteTropLong { feuille: "Journal_Piste_Audit", ligne: 3, colonne: "Charge_JSON", .. }
        ),
        "{erreur:?}"
    );
}

#[test]
fn champ_absent_ou_mal_type_refuse() {
    let cas: [(&str, Value); 4] = [
        ("montant_cash", Value::Null),
        ("montant_cash", json!(975_000)),
        ("reconcilie", json!("oui")),
        ("date_reglement", json!(20_260_312)),
    ];
    for (champ, valeur) in cas {
        let fausse = avec_document(|document| {
            document["lignes"][0][champ] = valeur.clone();
        });
        let erreur = classeur(&fausse).unwrap_err();
        assert!(matches!(erreur, ErreurReport::Document(_)), "{champ} = {valeur} : {erreur:?}");
    }
    let sans_champ = avec_document(|document| {
        document["lignes"][0].as_object_mut().unwrap().remove("nrt");
    });
    assert!(matches!(classeur(&sans_champ).unwrap_err(), ErreurReport::Document(_)));
    let mut sans_ligne_de_journal = restitution();
    sans_ligne_de_journal.journal.pop();
    assert!(matches!(classeur(&sans_ligne_de_journal).unwrap_err(), ErreurReport::Document(_)));
}

#[test]
fn texte_qui_ressemble_a_une_formule_reste_du_texte() {
    let piegee = avec_document(|document| {
        document["anomalies"][0]["detail"] = json!("=HYPERLINK(\"http://x\")");
    });
    let mut lu = ouvrir(classeur(&piegee).unwrap());
    assert_eq!(cellule(&mut lu, "Ecarts_Anomalies", 1, "Detail"), Data::String("=HYPERLINK(\"http://x\")".to_owned()));
    let formules = lu.worksheet_formula("Ecarts_Anomalies").unwrap();
    assert!(formules.used_cells().all(|(_, _, formule)| formule.is_empty()), "aucune formule écrite");
}

#[test]
fn synthese_json_compte_les_faits_et_nomme_l_auteur() {
    let document = synthese(&restitution()).unwrap();
    assert_eq!(
        document,
        json!({
            "rapprochement_id": 1, "etat": "fait", "mode": "demo", "acteur": "n.essomba",
            "fait_utc": "2026-03-20T10:00:04.123456Z", "date_reference": "20/03/2026",
            "export_sha256": "1".repeat(64), "nb_releves": 1, "regles_version": 3, "regles_sha256": "a".repeat(64),
            "tolerance_r1": "10", "referentiel_svt": "utilise", "referentiel_sha256": "b".repeat(64),
            "referentiel_fiches": 4, "nb_lignes": 3, "nb_rapprochees": 1, "nb_rapproches_exacts": 0,
            "nb_rapproches_dans_tolerance": 1, "nb_non_rapprochees": 1, "nb_bloquees": 1,
            "nb_feuilles_bloquees": 1, "nb_svt_inconnus": 0, "nb_anomalies": 1, "somme_ecarts_absolus": "7.56",
            "nb_dates_en_texte": 0, "journal_seq": 4, "journal_empreinte": "4".repeat(64),
            "montant_total_export": "1145000", "montant_rapproche": "975000",
            "taux_rapprochement_nombre": "33.33", "taux_rapprochement_valeur": "85.15", "limite_referentiel": null,
            "duree_ms": null, "vitesse_lignes_par_seconde": null,
            "temps_manuel_reference_ms_par_ligne": 60000, "temps_manuel_estime_ms": 180000, "gain_temps_ms": null,
        })
    );
    let mut sans_mode = restitution();
    sans_mode.mode = None;
    assert_eq!(synthese(&sans_mode).unwrap()["mode"], "non_declare");
}

#[test]
fn sans_referentiel_ni_empreinte_ni_fiches() {
    let sans = avec_document(|document| {
        document["referentiel_svt"] = json!({ "etat": "absent" });
    });
    let document = synthese(&sans).unwrap();
    assert_eq!(
        (document["referentiel_svt"].clone(), document["referentiel_sha256"].clone()),
        (json!("absent"), Value::Null)
    );
    assert_eq!(document["referentiel_fiches"], Value::Null);
    let mut lu = ouvrir(classeur(&sans).unwrap());
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Referentiel_fiches"), Data::Empty);
}

#[test]
fn date_vide_en_cellule_vide_date_non_reconnue_en_texte_et_comptee() {
    let vide = avec_document(|document| {
        document["lignes"][0]["date_reglement"] = json!("");
    });
    let mut lu = ouvrir(classeur(&vide).unwrap());
    assert_eq!(cellule(&mut lu, "Rapprochements", 1, "Date_reglement"), Data::Empty);
    assert_eq!(synthese(&vide).unwrap()["nb_dates_en_texte"], 0, "une date vide n'est pas une date en texte");
    // Écrite telle quelle, sans interprétation : ni blancs retirés, ni date devinée
    for brute in [" 12/03/2026", "31/02/2026", "2026-03-12", "12.03.2026", "nan"] {
        let autre = avec_document(|document| {
            document["lignes"][0]["date_reglement"] = json!(brute);
            document["anomalies"][0]["date_operation"] = json!(brute);
        });
        let mut lu = ouvrir(classeur(&autre).unwrap());
        assert_eq!(cellule(&mut lu, "Rapprochements", 1, "Date_reglement"), Data::String(brute.to_owned()));
        assert_eq!(cellule(&mut lu, "Ecarts_Anomalies", 1, "Date_operation"), Data::String(brute.to_owned()));
        assert_eq!(cellule(&mut lu, "Synthese", 1, "Nb_dates_en_texte"), Data::Float(2.0), "{brute:?}");
        assert_eq!(synthese(&autre).unwrap()["nb_dates_en_texte"], 2);
    }
}

/// Cellule écrite pour la date de règlement `date` de la première ligne.
fn date_ecrite(date: &str) -> Data {
    let datee = avec_document(|document| {
        document["lignes"][0]["date_reglement"] = json!(date);
    });
    let mut lu = ouvrir(classeur(&datee).unwrap());
    cellule(&mut lu, "Rapprochements", 1, "Date_reglement")
}

fn serie(cellule: Data) -> f64 {
    match cellule {
        Data::DateTime(date) => date.as_f64(),
        autre => panic!("cellule date attendue : {autre:?}"),
    }
}

#[test]
fn numero_de_serie_excel_exact_et_29_fevrier_1900_jamais_ecrit() {
    assert_eq!(serie(date_ecrite("01/01/1970")), 25_569.0);
    assert_eq!(serie(date_ecrite("01/03/1900")), 61.0);
    assert_eq!(serie(date_ecrite("12/03/2026")), 46_093.0);
    assert_eq!(serie(date_ecrite("31/12/9999")), 2_958_465.0);
    // Avant le 01/03/1900, Excel compte un 29/02/1900 qui n'a pas existé : texte plutôt qu'un jour de décalage
    for date in ["28/02/1900", "29/02/1900", "01/01/1900"] {
        assert_eq!(date_ecrite(date), Data::String(date.to_owned()));
    }
}

#[test]
fn feuille_sans_fait_garde_ses_en_tetes() {
    let sans = avec_document(|document| {
        document["anomalies"] = json!([]);
    });
    let mut lu = ouvrir(classeur(&sans).unwrap());
    assert_eq!(lignes(&mut lu, "Ecarts_Anomalies").len(), 1);
    assert_eq!(entetes(&mut lu, "Ecarts_Anomalies")[0], "Rang");
}

#[test]
fn longueur_comptee_comme_excel_en_unites_utf16() {
    // 20 000 caractères hors du plan de base : 40 000 unités, au-delà de ce qu'une cellule garde
    let mut astrale = restitution();
    astrale.journal[1].payload_json = "\u{1D11E}".repeat(20_000);
    let erreur = classeur(&astrale).unwrap_err();
    assert!(
        matches!(erreur, ErreurReport::TexteTropLong { ligne: 3, colonne: "Charge_JSON", longueur: 40_000, .. }),
        "{erreur:?}"
    );
}

#[test]
fn ligne_rapprochee_et_bloquee_refusee() {
    let double = avec_document(|document| {
        document["lignes"][0]["bloquee"] = json!(true);
    });
    assert!(matches!(synthese(&double).unwrap_err(), ErreurReport::Document(_)));
}

#[test]
fn horodatage_du_rapprochement_lu_strictement() {
    let mut signe = restitution();
    signe.fait_utc = "2026-+3-20T10:00:04.123456Z".to_owned();
    assert!(matches!(classeur(&signe).unwrap_err(), ErreurReport::Document(_)));
}

#[test]
fn document_relu_de_son_texte_comme_de_son_arbre() {
    let arbre = restitution();
    let texte = Restitution {
        document: DocumentRange::depuis_texte(&serde_json::to_string(&document_de_base()).unwrap()).unwrap(),
        ..restitution()
    };
    assert_eq!(texte, arbre);
    assert_eq!(classeur(&texte).unwrap(), classeur(&arbre).unwrap());
    assert_eq!(synthese(&texte).unwrap(), synthese(&arbre).unwrap());
}

#[test]
fn tableau_absent_d_un_autre_type_ou_illisible_refuse_en_le_nommant() {
    let absent = avec_document(|document| {
        document.as_object_mut().unwrap().remove("lignes");
    });
    assert_eq!(synthese(&absent).unwrap_err(), ErreurReport::Document("document.lignes absent".to_owned()));
    assert!(
        matches!(classeur(&absent).unwrap_err(), ErreurReport::Document(cause) if cause == "document.lignes absent")
    );
    let autre = avec_document(|document| document["anomalies"] = json!("aucune"));
    let attendu = ErreurReport::Document("document.anomalies n'est pas un tableau".to_owned());
    assert_eq!(synthese(&autre).unwrap_err(), attendu);
    let pas_un_objet = avec_document(|document| document["lignes"][1] = json!(7));
    assert!(
        matches!(classeur(&pas_un_objet).unwrap_err(), ErreurReport::Document(cause) if cause.contains("document.lignes[1]"))
    );
    for texte in ["[1]", "{", "nul", "{\"lignes\":[1,}"] {
        assert!(DocumentRange::depuis_texte(texte).is_err(), "{texte}");
    }
    assert!(DocumentRange::depuis_valeur(&json!([1])).is_err());
}

#[test]
fn taux_de_rapprochement_en_nombre_et_en_valeur() {
    // 1 ligne rapprochée sur 3 ; 975 000 rapprochés sur 1 145 000 (montants pris en valeur absolue)
    let document = synthese(&restitution()).unwrap();
    assert_eq!(document["taux_rapprochement_nombre"], "33.33");
    assert_eq!(document["taux_rapprochement_valeur"], "85.15");
    let negatif = avec_document(|document| {
        document["lignes"][1]["montant_cash"] = json!("-120000");
    });
    assert_eq!(synthese(&negatif).unwrap()["montant_total_export"], "1145000");
    // Sans ligne, aucun taux : rien à rapporter, et jamais une division par zéro
    let vide = avec_document(|document| {
        document["lignes"] = json!([]);
        document["feuilles_bloquees"] = json!([]);
    });
    let vide = synthese(&vide).unwrap();
    assert_eq!(
        (vide["taux_rapprochement_nombre"].clone(), vide["taux_rapprochement_valeur"].clone()),
        (Value::Null, Value::Null)
    );
    assert_eq!(vide["montant_total_export"], "0");
}

#[test]
fn montant_illisible_d_une_ligne_refuse_en_nommant_la_ligne() {
    let illisible = avec_document(|document| {
        document["lignes"][2]["montant_cash"] = json!("12 000");
    });
    let erreur = synthese(&illisible).unwrap_err().to_string();
    assert!(erreur.contains("lignes[2]") && erreur.contains("montant_cash"), "{erreur}");
}

#[test]
fn sans_referentiel_la_limite_l_sans_ref_est_nommee() {
    let sans = avec_document(|document| {
        document["referentiel_svt"] = json!({ "etat": "absent" });
    });
    let limite = synthese(&sans).unwrap()["limite_referentiel"].as_str().unwrap().to_owned();
    assert!(limite.starts_with("L-SANS-REF"), "{limite}");
    let mut lu = ouvrir(classeur(&sans).unwrap());
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Limite_referentiel"), Data::String(limite));
}

#[test]
fn vitesse_et_gain_de_temps_mesures_sur_la_duree_donnee() {
    let mesure = Mesure { duree_ms: Some(1500), temps_manuel_reference_ms_par_ligne: 60_000 };
    let document = synthese_mesuree(&restitution(), &mesure).unwrap();
    assert_eq!(document["duree_ms"], 1500);
    assert_eq!(document["vitesse_lignes_par_seconde"], "2.00");
    assert_eq!(document["temps_manuel_estime_ms"], 180_000);
    assert_eq!(document["gain_temps_ms"], 178_500);
    // Référence surchargée, durée plus longue que le travail manuel estimé : gain négatif, dit tel quel
    let lent = Mesure { duree_ms: Some(10_000), temps_manuel_reference_ms_par_ligne: 1_000 };
    let document = synthese_mesuree(&restitution(), &lent).unwrap();
    assert_eq!(
        (document["temps_manuel_estime_ms"].clone(), document["gain_temps_ms"].clone()),
        (json!(3000), json!(-7000))
    );
    // Durée nulle : vitesse non définie, gain égal au temps manuel estimé
    let instant = Mesure { duree_ms: Some(0), ..Mesure::default() };
    let document = synthese_mesuree(&restitution(), &instant).unwrap();
    assert_eq!(document["vitesse_lignes_par_seconde"], Value::Null);
    assert_eq!(document["gain_temps_ms"], 180_000);
}

#[test]
fn sans_duree_la_synthese_reste_celle_de_la_base_seule() {
    assert_eq!(
        Mesure::default(),
        Mesure { duree_ms: None, temps_manuel_reference_ms_par_ligne: TEMPS_MANUEL_REFERENCE_MS_PAR_LIGNE }
    );
    assert_eq!(synthese_mesuree(&restitution(), &Mesure::default()).unwrap(), synthese(&restitution()).unwrap());
    let mut lu = ouvrir(classeur(&restitution()).unwrap());
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Taux_rapprochement_valeur"), Data::Float(85.15));
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Montant_rapproche"), Data::Float(975_000.0));
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Vitesse_lignes_par_seconde"), Data::Empty);
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Gain_temps_ms"), Data::Empty);
}

#[test]
fn total_de_la_synthese_hors_precision_ecrit_en_texte_exact_sans_refuser_le_classeur() {
    // Chaque montant tient en quinze chiffres, pas leur somme : 1000000000000000.5 en compte dix-sept
    let document = avec_document(|document| {
        document["lignes"][0]["montant_cash"] = json!("999999999999999");
        document["lignes"][1]["montant_cash"] = json!("0.5");
        document["lignes"][2]["montant_cash"] = json!("1");
    });
    let octets = classeur(&document).unwrap();
    let mut lu = Xlsx::new(Cursor::new(octets)).unwrap();
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Montant_total_export"), Data::String("1000000000000000.5".to_owned()));
    assert_eq!(cellule(&mut lu, "Synthese", 1, "Montant_rapproche"), Data::Float(999_999_999_999_999.0));
}
