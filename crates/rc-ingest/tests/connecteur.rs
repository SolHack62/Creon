//! Connecteurs des pièces sources vers le modèle canonique de `rc-core` : reconnaissance par signature d'octets,
//! attendus en CSV générique, relevé PDF et classeur SYGMA rendus sous la même forme, rejets nommés.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use rc_core::domaine::LigneXls;
use rc_ingest::attendus::{lire_attendus, lire_attendus_selon, Correspondance, ErreurAttendus};
use rc_ingest::connecteur::{connecteurs, lire_piece, signature, Piece, Signature};
use rust_decimal::Decimal;

fn fixture(dossier: &str, nom: &str) -> Vec<u8> {
    let chemin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(dossier).join(nom);
    std::fs::read(&chemin).unwrap_or_else(|e| panic!("fixture {}: {e}", chemin.display()))
}

fn d(texte: &str) -> Decimal {
    texte.parse().unwrap()
}

const ATTENDUS: &str = "\u{feff}Code titre;Date règlement;Montant cash;BIC SVT;Code SYGMA SVT\r\n\
CM1100001383;12/03/2026;\"1 500 000,50\";AFRICMCX;008208\r\n\
\r\n\
td2200000001;13/03/2026;250000;BICTDXXX;8301\r\n";

#[test]
fn signature_reconnue_aux_premiers_octets() {
    assert_eq!(signature(b"%PDF-1.7\n"), Signature::Pdf);
    assert_eq!(signature(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0]), Signature::ClasseurOle);
    assert_eq!(signature(b"PK\x03\x04rest"), Signature::ClasseurZip);
    assert_eq!(signature(b"\x89PNG\r\n\x1a\n"), Signature::Image("png"));
    assert_eq!(signature(&[0xFF, 0xD8, 0xFF, 0xE0]), Signature::Image("jpeg"));
    assert_eq!(signature(b"II*\0"), Signature::Image("tiff"));
    assert_eq!(signature(b"GIF89a"), Signature::Image("gif"));
    assert_eq!(signature(ATTENDUS.as_bytes()), Signature::Texte);
    assert_eq!(signature(b"\xef\xbb\xbf \r\n<html><table>"), Signature::Html, "faux classeur HTML");
    assert_eq!(signature(b"<?xml version=\"1.0\"?><Workbook>"), Signature::Html, "classeur XML 2003");
    assert_eq!(signature(b"code;montant\n\xe9t\xe9;1\n"), Signature::Texte, "texte Latin-1");
    assert_eq!(signature(&[0, 1, 2, 0, 3]), Signature::Inconnue);
    assert_eq!(signature(b""), Signature::Inconnue);
}

#[test]
fn connecteurs_dans_un_ordre_fixe() {
    let noms: Vec<&str> = connecteurs().iter().map(|c| c.nom()).collect();
    assert_eq!(noms, ["releve-pdf", "sygma", "attendus-csv"]);
}

#[test]
fn attendus_csv_lus_au_modele_canonique() {
    let lignes = lire_attendus(ATTENDUS.as_bytes()).unwrap();
    assert_eq!(
        lignes,
        vec![
            LigneXls {
                code_titre: "CM1100001383".to_owned(),
                date_reglement: "12/03/2026".to_owned(),
                montant_cash: d("1500000.50"),
                bic_svt: "AFRICMCX".to_owned(),
                code_sygma_svt: "008208".to_owned(),
                pays: "CM".to_owned(),
            },
            LigneXls {
                code_titre: "TD2200000001".to_owned(),
                date_reglement: "13/03/2026".to_owned(),
                montant_cash: d("250000"),
                bic_svt: "BICTDXXX".to_owned(),
                code_sygma_svt: "8301".to_owned(),
                pays: "TD".to_owned(),
            },
        ]
    );
    let par_virgule =
        "code_titre,date_reglement,montant_cash,bic_svt,code_sygma_svt\nGA3300000002,01/02/2026,10,B,8402\n";
    assert_eq!(lire_attendus(par_virgule.as_bytes()).unwrap()[0].pays, "GA");
}

#[test]
fn attendus_csv_rejetes_en_entier_avec_leur_cause() {
    let entete = "code_titre;date_reglement;montant_cash;bic_svt;code_sygma_svt\n";
    let sous = |ligne: &str| format!("{entete}{ligne}\n");
    let cas = [
        (String::new(), ErreurAttendus::Vide),
        (entete.to_owned(), ErreurAttendus::SansLigne),
        (
            "code_titre;montant_cash\nCM1;1\n".to_owned(),
            ErreurAttendus::ColonneManquante { colonne: "date_reglement".to_owned() },
        ),
        (
            "code_titre;code titre;date_reglement;montant_cash;bic_svt;code_sygma_svt\n".to_owned(),
            ErreurAttendus::ColonneEnDouble { colonne: "code_titre".to_owned() },
        ),
        ("x;\"a\"b;c\n".to_owned(), ErreurAttendus::TexteApresGuillemet { ligne: 1 }),
        ("x;\"abc\n".to_owned(), ErreurAttendus::GuillemetNonFerme { ligne: 1 }),
        (sous("CM1;12/03/2026;1;B;8208;en trop"), ErreurAttendus::ChampsEnTrop { ligne: 2 }),
        (sous(";12/03/2026;1;B;8208"), ErreurAttendus::ChampVide { ligne: 2, colonne: "code_titre" }),
        (sous("CM1;12/03/2026;1;B;"), ErreurAttendus::ChampVide { ligne: 2, colonne: "code_sygma_svt" }),
        (sous("CM1;2026-03-12;1;B;8208"), ErreurAttendus::DateInvalide { ligne: 2, date: "2026-03-12".to_owned() }),
        (sous("CM1;31/02/2026;1;B;8208"), ErreurAttendus::DateInvalide { ligne: 2, date: "31/02/2026".to_owned() }),
        (sous("CM1;1/3/2026;1;B;8208"), ErreurAttendus::DateInvalide { ligne: 2, date: "1/3/2026".to_owned() }),
        (sous("XX1;12/03/2026;1;B;8208"), ErreurAttendus::PaysInconnu { ligne: 2, pays: "XX".to_owned() }),
    ];
    for (contenu, attendu) in cas {
        let obtenu = lire_attendus(contenu.as_bytes()).unwrap_err();
        assert_eq!(obtenu, attendu, "contenu {contenu:?}");
        assert!(!obtenu.to_string().is_empty());
    }
    match lire_attendus(sous("CM1;12/03/2026;1.234;B;8208").as_bytes()).unwrap_err() {
        ErreurAttendus::MontantRefuse { ligne: 2, motif } => assert!(motif.contains("1.234"), "motif {motif}"),
        autre => panic!("montant refusé attendu : {autre:?}"),
    }
}

#[test]
fn piece_csv_lue_par_le_connecteur_des_attendus() {
    let lue = lire_piece(ATTENDUS.as_bytes(), "attendus.csv").unwrap();
    assert_eq!(lue.connecteur, "attendus-csv");
    assert_eq!(lue.signature, Signature::Texte);
    let Piece::Attendus { lignes, anomalies } = lue.piece else { panic!("attendus attendus") };
    assert_eq!(lignes, lire_attendus(ATTENDUS.as_bytes()).unwrap());
    assert!(anomalies.is_empty());

    let rejet = lire_piece(b"code_titre;montant\n", "faux.csv").unwrap_err();
    assert_eq!((rejet.connecteur, rejet.motif), ("attendus-csv", "contenu"));
    assert!(rejet.message.contains("faux.csv"), "{}", rejet.message);
}

#[test]
fn releve_pdf_rendu_en_mouvements_canoniques() {
    let octets = fixture("pdf", "parent_beac.pdf");
    let releve = rc_ingest::pdf::parse_pdf(&octets, "parent_beac.pdf").unwrap();
    let lue = lire_piece(&octets, "parent_beac.pdf").unwrap();
    assert_eq!((lue.connecteur, lue.signature), ("releve-pdf", Signature::Pdf));
    let Piece::Mouvements { pays, periode, transactions } = lue.piece else { panic!("mouvements attendus") };
    assert_eq!(pays, releve.pays);
    assert_eq!(periode, releve.periode);
    let attendues: Vec<_> = releve.transactions.iter().map(|t| t.transaction_pdf()).collect();
    assert!(!attendues.is_empty());
    assert_eq!(transactions, attendues);
}

#[test]
fn rejets_nommes_du_releve_conserves() {
    let image = lire_piece(&fixture("pdf", "image_seule.pdf"), "image_seule.pdf").unwrap_err();
    assert_eq!((image.connecteur, image.motif), ("releve-pdf", "image"));
    let chiffre = lire_piece(&fixture("pdf", "chiffre.pdf"), "chiffre.pdf").unwrap_err();
    assert_eq!(chiffre.motif, "chiffre");
}

#[test]
#[cfg(feature = "sygma")]
fn classeur_sygma_rendu_en_attendus_canoniques() {
    let octets = fixture("xls", "aucsett.xlsx");
    let lue = lire_piece(&octets, "aucsett.xlsx").unwrap();
    assert_eq!((lue.connecteur, lue.signature), ("sygma", Signature::ClasseurZip));
    let (lignes_sygma, anomalies_sygma) = rc_ingest::sygma::parse_xls(&octets, "aucsett.xlsx").unwrap();
    let Piece::Attendus { lignes, anomalies } = lue.piece else { panic!("attendus attendus") };
    assert_eq!(lignes, lignes_sygma.iter().map(|l| l.ligne_xls()).collect::<Vec<_>>());
    assert_eq!(anomalies, anomalies_sygma);
}

#[test]
fn image_et_format_inconnu_rejetes_sans_lecture_optique() {
    let png = lire_piece(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", "scan.png").unwrap_err();
    assert_eq!((png.connecteur, png.motif), ("aucun", "image"));
    assert!(png.message.contains("scan.png") && png.message.contains("OCR"), "{}", png.message);
    let html = lire_piece(b"<html><table></table></html>", "export.xls").unwrap_err();
    assert_eq!((html.connecteur, html.motif), ("aucun", "format"));
    assert!(html.message.contains("export.xls") && html.message.contains("HTML"), "{}", html.message);
    let inconnu = lire_piece(&[0, 1, 2, 0, 3], "x.bin").unwrap_err();
    assert_eq!((inconnu.connecteur, inconnu.motif), ("aucun", "format"));
}

#[test]
fn lecture_deterministe() {
    let octets = fixture("pdf", "parent_beac.pdf");
    assert_eq!(lire_piece(&octets, "a.pdf").unwrap(), lire_piece(&octets, "a.pdf").unwrap());
    assert_eq!(lire_piece(ATTENDUS.as_bytes(), "a.csv").unwrap(), lire_piece(ATTENDUS.as_bytes(), "a.csv").unwrap());
}

#[test]
fn attendus_lus_selon_la_correspondance_d_un_profil() {
    let piece =
        "Réf. titre;Date valeur;Montant;BIC;Compte;Libellé\nCM1100001383;12/03/2026;1500,50;AFRICMCX;008208;x\n";
    let correspondance = Correspondance::nouvelle([
        ("code_titre", "Réf. titre"),
        ("date_reglement", "Date valeur"),
        ("montant_cash", "Montant"),
        ("bic_svt", "BIC"),
        ("code_sygma_svt", "Compte"),
    ])
    .unwrap();
    let lignes = lire_attendus_selon(piece.as_bytes(), &correspondance).unwrap();
    assert_eq!((lignes[0].code_titre.as_str(), lignes[0].montant_cash), ("CM1100001383", d("1500.50")));
    assert_eq!(lignes[0].code_sygma_svt, "008208");
    // Une colonne sans correspondance garde son nom canonique ; une colonne nommée par le profil doit exister
    let partielle = Correspondance::nouvelle([("date_reglement", "Date valeur")]).unwrap();
    assert_eq!(
        lire_attendus_selon(piece.as_bytes(), &partielle).unwrap_err(),
        ErreurAttendus::ColonneManquante { colonne: "code_titre".to_owned() }
    );
    let absente = Correspondance::nouvelle([("date_reglement", "Date opération")]).unwrap();
    assert_eq!(
        lire_attendus_selon(ATTENDUS.as_bytes(), &absente).unwrap_err(),
        ErreurAttendus::ColonneManquante { colonne: "date_operation".to_owned() }
    );
    assert_eq!(
        lire_attendus_selon(ATTENDUS.as_bytes(), &Correspondance::default()),
        lire_attendus(ATTENDUS.as_bytes())
    );
}

#[test]
fn correspondance_refusee_si_elle_nomme_mal_les_colonnes() {
    for (paires, cause) in [
        (vec![("montant", "Montant")], "montant"),
        (vec![("bic_svt", " ")], "bic_svt"),
        (vec![("bic_svt", "Code"), ("code_sygma_svt", "code")], "code"),
        (vec![("bic_svt", "A"), ("bic_svt", "B")], "bic_svt"),
    ] {
        let erreur = Correspondance::nouvelle(paires).unwrap_err();
        assert!(erreur.contains(cause), "{erreur}");
    }
}
