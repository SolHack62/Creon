//! Contenu de dessin des pages, lu par `parse_pdf` sur des PDF bruts : flux endommagés, octets que l'analyseur
//! ne comprend pas, pages perdues à l'ouverture.
//!
//! `lopdf` rend sans erreur le début d'un flux compressé tronqué, s'arrête sans erreur au premier octet de contenu
//! qu'il ne comprend pas, et écarte un objet qu'il ne sait pas lire. Avant la troisième relecture, le relevé était
//! alors lu en partie : lignes ou pages entières perdues sans rejet. Données fictives uniquement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_arithmetic)]

mod atelier;

use atelier::{alpha, beta, cause, cellule, d, dictionnaire, en_tete, grille, lire_une_page, lues, nom, rangees};
use atelier::{releve_parent, y_trait, Atelier, Montants, ALPHA, BETA, ENTETE, HORS, PAYSAGE, RANGEE, XS};
use pdf_extract::{Object, Stream};
use rc_ingest::pdf::parse_pdf;

/// Relevé de 14 lignes 006 dessiné rangée par rangée (cadres des cellules puis textes), avec ses transactions.
fn rangee_par_rangee() -> (String, Vec<Montants>) {
    let mut contenu = en_tete("12.03.2026");
    let mut attendues = Vec::new();
    let mut lignes: Vec<Vec<String>> = vec![ENTETE.iter().map(|c| (*c).to_owned()).collect()];
    for rang in 1..=14 {
        let nrt = format!("R24727{rang:02}/103");
        let ligne = [&rang.to_string(), "BANQUE", "", &format!("{rang} 000"), "", "006", "", &nrt];
        lignes.push(ligne.iter().map(|c| (*c).to_owned()).collect());
        attendues.push((nrt, d(&format!("{rang}000")), d("0")));
    }
    for (rang, ligne) in lignes.iter().enumerate() {
        for colonne in 0..8 {
            let (x, largeur) = (XS[colonne], XS[colonne + 1] - XS[colonne]);
            contenu += &format!("{x} {} {largeur} {RANGEE} re S\n", y_trait(rang + 1));
        }
        for (colonne, texte) in ligne.iter().enumerate() {
            contenu += &cellule(XS[colonne], rang, texte);
        }
    }
    (contenu, attendues)
}

/// PDF d'une page dont le contenu est le flux donné.
fn page_de_flux(flux: Stream) -> Vec<u8> {
    let mut atelier = Atelier::nouveau();
    let flux = atelier.ajouter(Object::Stream(flux));
    let ressources = atelier.ressources(Vec::new());
    atelier.page_de(Object::Reference(flux), ressources, PAYSAGE, Vec::new());
    atelier.octets()
}

/// Relevé de deux lignes 006 coupé par `octet` entre les deux.
fn coupe_par(octet: char) -> String {
    let lignes = [ENTETE.to_vec(), ALPHA.to_vec()];
    let debut = format!("{}{}{}", en_tete("12.03.2026"), grille(&XS, 3), rangees(&XS, &lignes));
    let suite: String = BETA.iter().enumerate().map(|(colonne, texte)| cellule(XS[colonne], 2, texte)).collect();
    format!("{debut}{octet}\n{suite}")
}

fn deux_pages() -> Atelier {
    let mut atelier = Atelier::nouveau();
    atelier.page(&releve_parent("12.03.2026", &[ALPHA]), Vec::new());
    atelier.page(&releve_parent("13.03.2026", &[BETA]), Vec::new());
    atelier
}

fn position(octets: &[u8], motif: &[u8]) -> usize {
    octets.windows(motif.len()).rposition(|fenetre| fenetre == motif).expect("motif présent")
}

#[test]
fn releve_de_base_lu() {
    let lecture = lire_une_page(&releve_parent("12.03.2026", &[ALPHA, HORS, BETA]));

    assert_eq!(lues(&lecture), [alpha(), beta()]);
    assert_eq!(lecture.unwrap().transactions[0].date, "12/03/2026");
}

#[test]
fn releve_dessine_rangee_par_rangee_lu_en_clair_et_compresse() {
    let (contenu, attendues) = rangee_par_rangee();
    let mut compresse = Stream::new(dictionnaire(Vec::new()), contenu.clone().into_bytes());
    compresse.compress().unwrap();

    assert_eq!(lues(&lire_une_page(&contenu)), attendues);
    assert_eq!(lues(&parse_pdf(&page_de_flux(compresse), "essai.pdf")), attendues);
}

#[test]
fn saut_de_page_dans_le_contenu_rejete_au_lieu_de_couper_la_page() {
    // Blanc légal en PDF, que l'analyseur de lopdf ne connaît pas : il s'arrêtait là sans erreur
    let lecture = lire_une_page(&coupe_par('\x0c'));

    assert!(cause(&lecture).contains("ne lit pas jusqu'au bout"), "{lecture:?}");
}

#[test]
fn octet_nul_dans_le_contenu_rejete_au_lieu_de_couper_la_page() {
    let lecture = lire_une_page(&coupe_par('\0'));

    assert!(cause(&lecture).contains("ne lit pas jusqu'au bout"), "{lecture:?}");
}

#[test]
fn chaine_non_fermee_en_fin_de_contenu_rejetee() {
    let contenu = format!("{}BT /F1 7 Tf 30 30 Td (suite perdue", releve_parent("12.03.2026", &[ALPHA]));

    let lecture = lire_une_page(&contenu);

    assert!(cause(&lecture).contains("ne lit pas jusqu'au bout"), "{lecture:?}");
}

#[test]
fn flux_compresse_tronque_rejete_a_toutes_les_positions() {
    let (contenu, _) = rangee_par_rangee();
    let mut entier = Stream::new(dictionnaire(Vec::new()), contenu.into_bytes());
    entier.compress().unwrap();
    let total = entier.content.len();

    for pas in 1..60 {
        let mut flux = entier.clone();
        flux.set_content(entier.content[..total * pas / 60].to_vec());

        let lecture = parse_pdf(&page_de_flux(flux), "essai.pdf");

        assert!(cause(&lecture).contains("flux compressé endommagé"), "coupe {pas}/60 : {lecture:?}");
    }
}

#[test]
fn longueur_de_flux_fausse_rejetee_au_lieu_d_une_page_vide() {
    // lopdf écarte l'objet dont la longueur déclarée est fausse : la page 2 n'avait plus de contenu
    let mut octets = deux_pages().octets();
    let marque = position(&octets, b"ref beta");
    let cle = b"/Length ";
    let debut = octets[..marque].windows(cle.len()).rposition(|f| f == cle).unwrap() + cle.len();
    let fin = debut + octets[debut..].iter().position(|o| !o.is_ascii_digit()).unwrap();
    let ancienne: usize = std::str::from_utf8(&octets[debut..fin]).unwrap().parse().unwrap();
    let nouvelle = (ancienne + 40).to_string();
    assert_eq!(nouvelle.len(), fin - debut, "même nombre de chiffres");
    octets[debut..fin].copy_from_slice(nouvelle.as_bytes());

    let lecture = parse_pdf(&octets, "essai.pdf");

    assert!(cause(&lecture).contains("page 2") && cause(&lecture).contains("contenu de page"), "{lecture:?}");
}

#[test]
fn objet_page_illisible_rejete_au_lieu_d_une_page_perdue() {
    // Chaîne non fermée dans le dictionnaire de la page 2 : lopdf l'écarte, `/Count` annonce toujours 2 pages
    let mut atelier = Atelier::nouveau();
    atelier.page(&releve_parent("12.03.2026", &[ALPHA]), Vec::new());
    let flux = atelier.flux(Vec::new(), releve_parent("13.03.2026", &[BETA]).as_bytes());
    let ressources = atelier.ressources(Vec::new());
    atelier.page_de(Object::Reference(flux), ressources, PAYSAGE, vec![("Marque", Object::Integer(424_242))]);
    let mut octets = atelier.octets();
    let marque = position(&octets, b"424242");
    octets[marque + 2] = b'(';

    let lecture = parse_pdf(&octets, "essai.pdf");

    assert!(cause(&lecture).contains("1 page(s) lisible(s) sur 2 annoncée(s)"), "{lecture:?}");
}

#[test]
fn filtre_que_le_lecteur_ne_verifie_pas_rejete_au_lieu_d_une_page_vide() {
    let mut atelier = Atelier::nouveau();
    atelier.page(&releve_parent("12.03.2026", &[ALPHA]), Vec::new());
    let clair = releve_parent("13.03.2026", &[BETA]);
    let hexa: String = clair.bytes().map(|octet| format!("{octet:02X}")).collect::<String>() + ">";
    let flux = atelier.flux(vec![("Filter", nom("ASCIIHexDecode"))], hexa.as_bytes());
    let ressources = atelier.ressources(Vec::new());
    atelier.page_de(Object::Reference(flux), ressources, PAYSAGE, Vec::new());

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert!(cause(&lecture).contains("filtre de flux ASCIIHexDecode non pris en charge"), "{lecture:?}");
}

#[test]
fn contenus_de_plus_de_64_mio_une_fois_decodes_rejetes() {
    let mut bombe = Stream::new(dictionnaire(Vec::new()), vec![b' '; 64 * 1024 * 1024 + 1]);
    bombe.compress().unwrap();
    assert!(bombe.content.len() < 1024 * 1024, "flux compressé de {} octets", bombe.content.len());

    let lecture = parse_pdf(&page_de_flux(bombe), "essai.pdf");

    assert!(cause(&lecture).contains("une fois décodés"), "{lecture:?}");
}

#[test]
fn boite_de_page_a_origine_non_nulle_lue() {
    let contenu = format!("1 0 0 1 1000 2000 cm\n{}", releve_parent("12.03.2026", &[ALPHA, HORS, BETA]));
    let mut atelier = Atelier::nouveau();
    let flux = atelier.flux(Vec::new(), contenu.as_bytes());
    let ressources = atelier.ressources(Vec::new());
    atelier.page_de(Object::Reference(flux), ressources, [1000, 2000, 1842, 2595], Vec::new());

    let lecture = parse_pdf(&atelier.octets(), "essai.pdf");

    assert_eq!(lues(&lecture), [alpha(), beta()]);
}

#[test]
fn mise_a_jour_incrementale_derniere_version_du_contenu_lue() {
    let mut atelier = Atelier::nouveau();
    let flux = atelier.flux(Vec::new(), releve_parent("12.03.2026", &[ALPHA]).as_bytes());
    let ressources = atelier.ressources(Vec::new());
    atelier.page_de(Object::Reference(flux), ressources, PAYSAGE, Vec::new());
    let mut octets = atelier.octets();
    let texte = String::from_utf8_lossy(&octets).into_owned();
    let apres = |cle: &str| texte[texte.rfind(cle).unwrap() + cle.len()..].to_owned();
    let ancien_xref: usize = apres("startxref").split_whitespace().next().unwrap().parse().unwrap();
    let taille: usize = apres("/Size ").split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
    let racine = apres("/Root ").split('R').next().unwrap().trim().to_owned();
    let corrige = releve_parent("12.03.2026", &[ALPHA]).replace("975 000", "123 456");
    let position = octets.len();
    let objet =
        format!("{} {} obj\n<</Length {}>>\nstream\n{corrige}\nendstream\nendobj\n", flux.0, flux.1, corrige.len());
    octets.extend_from_slice(objet.as_bytes());
    let xref = octets.len();
    let table = format!(
        "xref\n{} 1\n{position:010} {:05} n \ntrailer\n<</Size {taille}/Root {racine} R/Prev {ancien_xref}>>\n\
         startxref\n{xref}\n%%EOF\n",
        flux.0, flux.1
    );
    octets.extend_from_slice(table.as_bytes());

    let lecture = parse_pdf(&octets, "essai.pdf");

    assert_eq!(lues(&lecture), [("R2472761/103".to_owned(), d("123456"), d("0"))]);
}
