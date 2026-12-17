//! C4 : cas de `tests/test_reconciliation.py` et `tests/test_gaps.py`, et textes de diagnostic comparés à
//! ceux produits par la référence Python (générés le 2026-12-12 depuis `fix/axiom-hardening`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod commun;

use std::collections::HashSet;

use commun::{d, ligne, tx, DATE, PAYS};
use rc_core::domaine::{types, Sens, TransactionPdf};
use rc_core::rapprochement::{
    check_orphelins_pdf, compte_normalise, norm_compte, reconcilier_ligne, reconcilier_toutes, resume_rapprochements,
    NRT_INCONNU, REGLE_R1,
};

const TOL: &str = "10";

fn seul(transactions: &[TransactionPdf], montant: &str, compte: &str) -> rc_core::rapprochement::ResultatLigne {
    reconcilier_ligne(&ligne(montant, compte), Some(transactions), &HashSet::new(), d(TOL))
}

#[test]
fn rapproche_cote_credit() {
    let r = seul(&[tx("2501311/202", "8208", "0", "9200000000")], "9200000000", "8208");
    assert!(r.anomalie.is_none() && r.ligne.reconcilie());
    assert_eq!(r.ligne.nrt(), "2501311/202");
}

#[test]
fn rapproche_cote_debit() {
    let r = seul(&[tx("2501312/202", "8108", "2667565", "0")], "2667565", "8108");
    assert_eq!(r.ligne.nrt(), "2501312/202");
    assert_eq!(r.ligne.rapprochement.unwrap().cote.sens, Sens::Debit);
}

#[test]
fn pdf_manquant() {
    let r = reconcilier_ligne(&ligne("5", "8208"), None, &HashSet::new(), d(TOL));
    assert!(!r.ligne.reconcilie());
    let a = r.anomalie.unwrap();
    assert_eq!(a.type_anomalie, types::PDF_MANQUANT);
    assert_eq!(
        a.detail,
        "Aucun PDF enfant en base pour CG / 12/03/2026. Charger le PDF 4001 du CG via la page Gestion des PDF."
    );
    assert_eq!(a.montant_xls, Some(d("5")));
}

#[test]
fn mauvais_compte_ou_mauvais_montant_non_reconcilie() {
    for (compte_tx, credit) in [("9999", "9200000000"), ("8208", "1000")] {
        let r = seul(&[tx("2501311/202", compte_tx, "0", credit)], "9200000000", "8208");
        assert_eq!(r.anomalie.unwrap().type_anomalie, types::NON_RECONCILIE);
        assert_eq!(r.ligne.nrt(), NRT_INCONNU);
    }
}

#[test]
fn plusieurs_lignes() {
    let txs = vec![tx("NRT001", "8208", "0", "1000000"), tx("NRT002", "8404", "0", "2000000")];
    let lignes = vec![ligne("1000000", "8208"), ligne("2000000", "8404")];
    let (sortie, anomalies) = reconcilier_toutes(&lignes, |_, _| Some(txs.as_slice()), d(TOL));
    assert!(anomalies.is_empty());
    assert!(sortie.iter().all(|l| l.reconcilie()));
}

#[test]
fn rapprochement_exact_enregistre_un_ecart_nul() {
    let r = seul(&[tx("N1", "8208", "0", "1000000")], "1000000", "8208").ligne.rapprochement.unwrap();
    assert_eq!(r.cote.ecart, d("0"));
    assert_eq!(r.cote.montant_pdf, d("1000000"));
    assert_eq!(r.cote.sens.code(), "credit");
    assert_eq!((r.regle, REGLE_R1), ("R1_COMPTE_MONTANT", "R1_COMPTE_MONTANT"));
    assert_eq!(r.tolerance, d("10"));
}

#[test]
fn ecart_dans_la_tolerance_signe_et_garde() {
    for (montant_pdf, attendu) in [("1000007", "7"), ("999993", "-7"), ("1000010", "10")] {
        let r = seul(&[tx("N1", "8208", montant_pdf, "0")], "1000000", "8208").ligne.rapprochement.unwrap();
        assert_eq!(r.cote.ecart, d(attendu));
        assert_eq!(r.cote.sens, Sens::Debit);
    }
}

#[test]
fn ecart_exact_sur_montants_decimaux() {
    let r = seul(&[tx("N1", "8208", "0", "100.3")], "100.1", "8208").ligne.rapprochement.unwrap();
    assert_eq!(rc_core::montant::fmt_montant(r.cote.ecart), "0.2");
}

#[test]
fn ecart_hors_tolerance_non_reconcilie_avec_son_ecart() {
    let a = seul(&[tx("N1", "8208", "0", "1000011")], "1000000", "8208").anomalie.unwrap();
    assert_eq!(a.type_anomalie, types::NON_RECONCILIE);
    assert_eq!((a.montant_pdf, a.ecart, a.nrt.as_deref()), (Some(d("1000011")), Some(d("11")), Some("N1")));
    assert!(a.detail.contains("+11"));
}

#[test]
fn resume_compte_exacts_et_dans_la_tolerance() {
    let txs = vec![tx("N1", "8208", "0", "500"), tx("N2", "8208", "0", "1007"), tx("N3", "8208", "0", "1995")];
    let lignes = vec![ligne("500", "8208"), ligne("1000", "8208"), ligne("2000", "8208")];
    let (sortie, anomalies) = reconcilier_toutes(&lignes, |_, _| Some(txs.as_slice()), d(TOL));
    assert!(anomalies.is_empty());
    let resume = resume_rapprochements(&sortie, d(TOL));
    assert_eq!((resume.nb_rapproches_exacts, resume.nb_rapproches_dans_tolerance), (1, 2));
    assert_eq!(resume.somme_ecarts_absolus, d("12"));
    assert_eq!((resume.tolerance, resume.regle), (d("10"), REGLE_R1));
}

#[test]
fn le_candidat_le_plus_proche_l_emporte_sur_le_premier() {
    let txs = vec![tx("N1", "8208", "0", "1000008"), tx("N2", "8208", "0", "1000000")];
    let lignes = vec![ligne("1000000", "8208"), ligne("1000008", "8208")];
    let (sortie, anomalies) = reconcilier_toutes(&lignes, |_, _| Some(txs.as_slice()), d(TOL));
    assert!(anomalies.is_empty());
    let vus: Vec<(&str, _)> = sortie.iter().map(|l| (l.nrt(), l.rapprochement.as_ref().unwrap().cote.ecart)).collect();
    assert_eq!(vus, vec![("N2", d("0")), ("N1", d("0"))]);
}

#[test]
fn a_ecart_egal_l_ordre_du_releve_decide() {
    let r = seul(&[tx("N1", "8208", "0", "1000005"), tx("N2", "8208", "0", "999995")], "1000000", "8208");
    assert_eq!((r.ligne.nrt(), r.ligne.rapprochement.as_ref().unwrap().cote.ecart), ("N1", d("5")));
}

#[test]
fn un_cote_nul_n_est_jamais_rapproche() {
    let r = seul(&[tx("N1", "8208", "1000000", "0")], "8", "8208");
    assert_eq!(r.anomalie.unwrap().type_anomalie, types::NON_RECONCILIE);
}

#[test]
fn un_cote_nul_ne_bloque_pas_l_autre() {
    let r = seul(&[tx("N1", "8208", "0", "1000003")], "1000000", "8208").ligne.rapprochement.unwrap();
    assert_eq!((r.cote.sens, r.cote.ecart), (Sens::Credit, d("3")));
}

#[test]
fn un_nrt_n_est_consomme_qu_une_fois() {
    let txs = vec![tx("N1", "8208", "0", "500")];
    let lignes = vec![ligne("500", "8208"), ligne("500", "8208")];
    let (sortie, anomalies) = reconcilier_toutes(&lignes, |_, _| Some(txs.as_slice()), d(TOL));
    assert!(sortie[0].reconcilie() && !sortie[1].reconcilie());
    assert_eq!(anomalies.len(), 1);
}

#[test]
fn montant_illisible_jamais_rapproche() {
    let mut t = tx("N1", "8208", "0", "500");
    t.montants_illisibles = vec!["5OO".to_owned()];
    assert!(!seul(&[t], "500", "8208").ligne.reconcilie());
}

#[test]
fn compte_normalise_sans_zeros_de_tete() {
    assert_eq!(norm_compte(" 008208 "), "8208");
    assert_eq!(norm_compte("000"), "0");
    assert_eq!(norm_compte("AB12"), "AB12");
    assert_eq!(norm_compte(""), "");
    let r = seul(&[tx("N1", "008208", "0", "500")], "500", "8208");
    assert!(r.ligne.reconcilie());
}

#[test]
fn compte_normalise_emprunte_et_vaut_norm_compte() {
    for brut in [" 008208 ", "000", "0", "AB12", "", "  ", " 0012A ", "\t42\n", "00 12", "\u{a0}0042"] {
        assert_eq!(compte_normalise(brut), norm_compte(brut), "compte brut {brut:?}");
    }
    // Sans allocation : le compte normalisé est une tranche du texte reçu, ou la constante « 0 »
    let brut = String::from(" 008208 ");
    let normalise = compte_normalise(&brut);
    assert!(brut.as_ptr() <= normalise.as_ptr() && normalise.as_ptr() < brut.as_ptr().wrapping_add(brut.len()));
}

#[test]
fn la_ligne_d_entree_n_est_pas_modifiee() {
    let entree = ligne("500", "8208");
    let copie = entree.clone();
    let r = reconcilier_ligne(&entree, Some(&[tx("N1", "8208", "0", "500")]), &HashSet::new(), d(TOL));
    assert_eq!(entree, copie);
    assert_eq!(r.ligne.ligne, copie);
}

// ── Textes de diagnostic identiques à la référence ──────────────────────────

fn store_diagnostic() -> Vec<TransactionPdf> {
    let mut n3 = tx("N3", "", "1234567", "0");
    n3.source_resolution = Some("non_resolu".to_owned());
    let mut n4 = tx("N4", "8208", "0", "0");
    n4.montants_illisibles = vec!["6 OOO\u{a0}OOO".to_owned()];
    vec![tx("N1", "8208", "0", "1000011"), tx("N2", "00830", "0", "1234567.5"), n3, n4]
}

#[test]
fn diagnostic_compte_vide_illisible_et_plus_proche() {
    let a = seul(&store_diagnostic(), "1234567.4", "8208").anomalie.unwrap();
    assert_eq!(
        a.detail,
        "Aucune transaction PDF \u{2014} Compte XLS='8208' / Montant=1 234 567 XAF / CG / 12/03/2026. PDF: 4 tx, comptes disponibles: [8208, 830]. 1 tx PDF avec ce montant ont un compte vide \u{2014} compléter le référentiel SVT et refaire le matching PDF. Transaction(s) du même compte au montant illisible dans le PDF : N4. Écart le plus proche sur ce compte : -234556.4 XAF (NRT N1), hors tolérance de 10 XAF (R1_COMPTE_MONTANT)."
    );
}

#[test]
fn diagnostic_ecart_positif() {
    let a = seul(&store_diagnostic(), "1000000", "8208").anomalie.unwrap();
    assert_eq!(
        a.detail,
        "Aucune transaction PDF \u{2014} Compte XLS='8208' / Montant=1 000 000 XAF / CG / 12/03/2026. PDF: 4 tx, comptes disponibles: [8208, 830]. Transaction(s) du même compte au montant illisible dans le PDF : N4. Écart le plus proche sur ce compte : +11 XAF (NRT N1), hors tolérance de 10 XAF (R1_COMPTE_MONTANT)."
    );
}

#[test]
fn diagnostic_candidats_par_montant_sur_d_autres_comptes() {
    let mut n5 = tx("N5", "8401", "1234560", "0");
    n5.source_resolution = Some("db_bic".to_owned());
    let a = seul(&[tx("N2", "00830", "0", "1234567.5"), n5], "1234567.4", "8208").anomalie.unwrap();
    assert_eq!(
        a.detail,
        "Aucune transaction PDF \u{2014} Compte XLS='8208' / Montant=1 234 567 XAF / CG / 12/03/2026. PDF: 2 tx, comptes disponibles: [830, 8401]. Candidats par montant trouvés avec comptes PDF ['830', '8401'] \u{2260} compte XLS '8208'."
    );
    assert_eq!((a.montant_pdf, a.ecart, a.nrt), (None, None, None));
}

#[test]
fn diagnostic_releve_vide() {
    let a = seul(&[], "5", "8208").anomalie.unwrap();
    assert_eq!(
        a.detail,
        "Aucune transaction PDF \u{2014} Compte XLS='8208' / Montant=5 XAF / CG / 12/03/2026. PDF: 0 tx, comptes disponibles: [aucun]."
    );
}

#[test]
fn orphelins_et_montants_illisibles() {
    let mut n7 = tx("N7", "", "-300", "200");
    n7.source_resolution = None;
    let mut n8 = tx("N8", "8300", "0", "0");
    n8.montants_illisibles = vec!["it's".to_owned()];
    let txs = vec![tx("N1", "8208", "0", "5"), n7, n8];
    let (sortie, _) = reconcilier_toutes(&[ligne("5", "8208")], |_, _| Some(txs.as_slice()), d(TOL));
    let anomalies = check_orphelins_pdf(PAYS, DATE, Some(&txs), &sortie);
    let vus: Vec<(&str, &str, Option<_>)> =
        anomalies.iter().map(|a| (a.type_anomalie.as_str(), a.detail.as_str(), a.montant_pdf)).collect();
    assert_eq!(
        vus,
        vec![
            (
                "ORPHELIN_PDF_IGNORE",
                "Transaction PDF NRT=N7 / Compte=\u{2014} (source: non_resolu) ignorée \u{2014} aucune ligne XLS ne correspond à ce NRT pour CG / 12/03/2026. Transaction hors périmètre de l'opération traitée.",
                Some(d("-300")),
            ),
            (
                "MONTANT_ILLISIBLE",
                "Transaction PDF NRT=N8 (CG / 12/03/2026) : montant illisible \"it's\" ; jamais rapprochée, totaux du PDF enfant incomplets. Vérifier le relevé source.",
                None,
            ),
        ]
    );
    assert_eq!(anomalies[0].code_svt, None);
    assert_eq!(anomalies[1].code_svt.as_deref(), Some("8300"));
}

#[test]
fn montant_hors_plafond_jamais_rapproche_et_signale() {
    // Écart E12 : absent de la référence, même motif que le lecteur SYGMA
    let mut n1 = tx("N1", "8208", "0", "500");
    n1.montants_hors_plafond = vec!["2 000 000 000 000 000 000".to_owned()];
    let mut n2 = tx("N2", "8208", "0", "0");
    n2.montants_illisibles = vec!["5OO".to_owned()];
    n2.montants_hors_plafond = vec!["-3 000 000 000 000 000 000".to_owned()];
    assert!(n1.montant_refuse() && n2.montant_refuse() && !tx("N3", "8208", "0", "500").montant_refuse());
    let txs = vec![n1, n2];
    let (sortie, non_reconcilies) = reconcilier_toutes(&[ligne("500", "8208")], |_, _| Some(txs.as_slice()), d(TOL));
    assert!(!sortie[0].reconcilie());
    let detail = non_reconcilies[0].detail.as_str();
    assert!(detail.contains(" Transaction(s) du même compte au montant illisible dans le PDF : N1, N2."), "{detail}");
    let anomalies = check_orphelins_pdf(PAYS, DATE, Some(&txs), &sortie);
    let vus: Vec<(&str, &str)> = anomalies.iter().map(|a| (a.type_anomalie.as_str(), a.detail.as_str())).collect();
    assert_eq!(
        vus,
        vec![
            (
                "MONTANT_ILLISIBLE",
                "Transaction PDF NRT=N1 (CG / 12/03/2026) : montant '2 000 000 000 000 000 000' au-delà du plafond de lecture (1000000000000000000 XAF) ; jamais rapprochée, totaux du PDF enfant incomplets. Vérifier le relevé source.",
            ),
            (
                "MONTANT_ILLISIBLE",
                "Transaction PDF NRT=N2 (CG / 12/03/2026) : montant illisible '5OO' et montant '-3 000 000 000 000 000 000' au-delà du plafond de lecture (1000000000000000000 XAF) ; jamais rapprochée, totaux du PDF enfant incomplets. Vérifier le relevé source.",
            ),
        ]
    );
}

#[test]
fn orphelins_sans_releve_ou_releve_vide() {
    assert!(check_orphelins_pdf(PAYS, DATE, None, &[]).is_empty());
    assert!(check_orphelins_pdf(PAYS, DATE, Some(&[]), &[]).is_empty());
}

/// Générateur congruentiel à graine fixe : le même jeu à chaque exécution.
struct Graine(u64);

impl Graine {
    fn suivant(&mut self, borne: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % borne
    }
}

/// Corpus pseudo-aléatoire du contrôle d'équivalence : trois jours de 400 transactions et 900 lignes.
fn corpus() -> (Vec<Vec<TransactionPdf>>, Vec<rc_core::domaine::LigneXls>) {
    let mut graine = Graine(20_261_216);
    let comptes = ["8208", "008208", "8301", "8402", "", "AB12"];
    let jours: Vec<Vec<TransactionPdf>> = (0..3)
        .map(|jour| {
            (0..400)
                .map(|rang| {
                    let compte = comptes[graine.suivant(6) as usize];
                    let montant = (1_000 + graine.suivant(40) * 10).to_string();
                    let (debit, credit) =
                        if graine.suivant(2) == 0 { (montant.as_str(), "0") } else { ("0", montant.as_str()) };
                    let mut t = tx(&format!("N{jour}-{rang}"), compte, debit, credit);
                    if graine.suivant(50) == 0 {
                        t.montants_illisibles = vec!["1O0".to_owned()];
                    }
                    t
                })
                .collect()
        })
        .collect();
    let lignes: Vec<_> = (0..900)
        .map(|_| {
            let mut l = ligne(
                &(1_000 + graine.suivant(40) * 10 + graine.suivant(15)).to_string(),
                comptes[graine.suivant(4) as usize],
            );
            l.date_reglement = format!("0{}/03/2026", 1 + graine.suivant(4));
            l
        })
        .collect();
    (jours, lignes)
}

/// Empreinte FNV-1a 64 d'un texte, stable d'une version de Rust à l'autre.
fn fnv1a(texte: &str) -> u64 {
    texte.bytes().fold(0xcbf2_9ce4_8422_2325, |h, octet| (h ^ u64::from(octet)).wrapping_mul(0x0100_0000_01b3))
}

#[test]
fn rapprochement_par_lot_identique_a_la_boucle_ligne_par_ligne() {
    let (jours, lignes) = corpus();
    let du_jour = |_: &str, date: &str| match date {
        "01/03/2026" => Some(jours[0].as_slice()),
        "02/03/2026" => Some(jours[1].as_slice()),
        "03/03/2026" => Some(jours[2].as_slice()),
        _ => None,
    };
    let tolerance = d(TOL);
    let (lot, anomalies_lot) = reconcilier_toutes(&lignes, du_jour, tolerance);
    let mut utilises = HashSet::new();
    let (mut une_a_une, mut anomalies) = (Vec::new(), Vec::new());
    for l in &lignes {
        let r = reconcilier_ligne(l, du_jour(&l.pays, &l.date_reglement), &utilises, tolerance);
        if let Some(rapprochement) = &r.ligne.rapprochement {
            utilises.insert(rapprochement.nrt.clone());
        }
        anomalies.extend(r.anomalie);
        une_a_une.push(r.ligne);
    }
    assert!(lot.iter().filter(|l| l.reconcilie()).count() > 300, "jeu qui rapproche vraiment");
    assert!(anomalies.len() > 100, "jeu qui laisse des anomalies");
    assert_eq!(lot, une_a_une);
    assert_eq!(anomalies_lot, anomalies);
}

/// Oracle figé, indépendant du code d'aujourd'hui : empreinte du résultat de ce corpus calculée avec
/// l'implémentation d'avant l'index par compte (commit f2d9335, recherche linéaire), qui ne partage pas le
/// chemin indexé. À ne recalculer qu'avec une implémentation indépendante de celle qu'on contrôle. L'empreinte
/// porte sur le rendu `Debug` : ajouter ou renommer un champ des types du résultat la change sans être une
/// régression ; la recalculer alors avec l'ancienne recherche linéaire, jamais avec le code contrôlé.
#[test]
fn rapprochement_par_lot_egal_au_resultat_fige_d_avant_l_index() {
    let (jours, lignes) = corpus();
    let du_jour = |_: &str, date: &str| match date {
        "01/03/2026" => Some(jours[0].as_slice()),
        "02/03/2026" => Some(jours[1].as_slice()),
        "03/03/2026" => Some(jours[2].as_slice()),
        _ => None,
    };
    let (lot, anomalies) = reconcilier_toutes(&lignes, du_jour, d(TOL));
    let rapprochees = lot.iter().filter(|l| l.reconcilie()).count();
    let empreinte = fnv1a(&format!("{lot:?}{anomalies:?}"));
    assert_eq!((rapprochees, anomalies.len(), empreinte), FIGE);
}

const FIGE: (usize, usize, u64) = (551, 349, 9_691_188_817_302_933_209);

/// Cas limites de l'index, résultats écrits à la main : comptes « 000 » et « 0 », blancs et zéros de tête,
/// compte vide, jour sans transaction, même tranche servie à deux pays (un NRT n'est consommé qu'une fois).
#[test]
fn index_par_compte_cas_limites_figes() {
    let releve = vec![
        tx("Z", "000", "0", "100"),
        tx("B", " 8208 ", "200", "0"),
        tx("V", "", "0", "300"),
        tx("P", "8301", "0", "400"),
    ];
    let vide: Vec<TransactionPdf> = Vec::new();
    let mut lignes = vec![ligne("100", "0"), ligne("200", "008208"), ligne("300", ""), ligne("400", "8301")];
    let mut autre_pays = ligne("400", "8301");
    autre_pays.pays = "CM".to_owned();
    lignes.push(autre_pays);
    let mut jour_vide = ligne("100", "000");
    jour_vide.date_reglement = "13/03/2026".to_owned();
    lignes.push(jour_vide);
    let du_jour = |_: &str, date: &str| match date {
        DATE => Some(releve.as_slice()),
        "13/03/2026" => Some(vide.as_slice()),
        _ => None,
    };
    let (lot, anomalies) = reconcilier_toutes(&lignes, du_jour, d(TOL));
    let nrts: Vec<Option<&str>> = lot.iter().map(|l| l.rapprochement.as_ref().map(|r| r.nrt.as_str())).collect();
    assert_eq!(nrts, CAS_LIMITES_NRTS);
    let types_: Vec<&str> = anomalies.iter().map(|a| a.type_anomalie.as_str()).collect();
    assert_eq!(types_, CAS_LIMITES_ANOMALIES);
}

const CAS_LIMITES_NRTS: [Option<&str>; 6] = [Some("Z"), Some("B"), Some("V"), Some("P"), None, None];
/// Ligne du second pays (NRT déjà consommé) et ligne du jour sans transaction : non rapprochées, relevé présent.
const CAS_LIMITES_ANOMALIES: [&str; 2] = ["NON_RECONCILIE", "NON_RECONCILIE"];
