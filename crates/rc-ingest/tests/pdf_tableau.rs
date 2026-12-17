//! Reconstruction des tableaux d'une page à partir de ses traits, et texte d'un groupe de caractères.
//! Mêmes règles que `pdfplumber` (stratégie par traits, tolérances de 3 points), vérifiées sur des pages construites
//! à la main ; la parité sur fichiers complets est dans `parite_pdf.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rc_ingest::pdf_tableau::{
    lire_page, lire_page_selon, sans_doublons, tableaux, texte, Glyphe, GrilleTropDense, Segment, Tableau, POINT,
};

const LARGEUR: i64 = 5;
const TAILLE: i64 = 8;

/// Caractères d'un mot, 5 points de large chacun, ligne de base à `base` points du haut de la page.
fn mot(x: i64, base: i64, lettres: &str) -> Vec<Glyphe> {
    lettres
        .chars()
        .enumerate()
        .map(|(rang, c)| {
            let x0 = (x + rang as i64 * LARGEUR) * POINT;
            Glyphe { x0, x1: x0 + LARGEUR * POINT, base: base * POINT, taille: TAILLE * POINT, texte: c.to_string() }
        })
        .collect()
}

fn h(y: i64, x0: i64, x1: i64) -> Segment {
    Segment { x0: x0 * POINT, y0: y * POINT, x1: x1 * POINT, y1: y * POINT }
}

fn v(x: i64, y0: i64, y1: i64) -> Segment {
    Segment { x0: x * POINT, y0: y0 * POINT, x1: x * POINT, y1: y1 * POINT }
}

/// Tableaux en textes : une cellule absente est rendue vide, comme le fait la référence.
fn textes(glyphes: &[Glyphe], segments: &[Segment]) -> Vec<Vec<Vec<String>>> {
    tableaux(glyphes, segments).unwrap().iter().map(Tableau::textes).collect()
}

/// Grille de 2 colonnes (0, 100, 200) et 2 rangées (0, 20, 40), traits d'un seul tenant.
fn grille() -> Vec<Segment> {
    vec![h(0, 0, 200), h(20, 0, 200), h(40, 0, 200), v(0, 0, 40), v(100, 0, 40), v(200, 0, 40)]
}

fn glyphes(mots: &[(i64, i64, &str)]) -> Vec<Glyphe> {
    mots.iter().flat_map(|(x, base, lettres)| mot(*x, *base, lettres)).collect()
}

#[test]
fn cellules_d_une_grille_simple() {
    let page =
        glyphes(&[(5, 12, "No"), (105, 12, "NRT"), (5, 32, "1"), (105, 28, "7131519"), (105, 37, "R2472761/103")]);
    assert_eq!(textes(&page, &grille()), vec![vec![vec!["No", "NRT"], vec!["1", "7131519\nR2472761/103"]]]);
}

#[test]
fn cellule_vide_et_texte_hors_tableau_ignore() {
    let page = glyphes(&[(5, 12, "A"), (5, 32, "B"), (105, 32, "C"), (5, 60, "dehors"), (300, 12, "loin")]);
    assert_eq!(textes(&page, &grille()), vec![vec![vec!["A", ""], vec!["B", "C"]]]);
}

#[test]
fn mots_separes_par_une_espace_ou_un_ecart_de_plus_de_3_points() {
    let mut page = mot(5, 12, "975");
    page.extend(mot(20, 12, " "));
    page.extend(mot(25, 12, "000"));
    // Écart de 4 points sans caractère d'espace, puis écart de 2 points seulement
    page.extend(mot(44, 12, "XAF"));
    page.extend(mot(61, 12, "net"));
    assert_eq!(texte(&page.iter().collect::<Vec<_>>()), "975 000 XAFnet");
}

#[test]
fn lignes_du_texte_de_haut_en_bas_puis_de_gauche_a_droite() {
    let page = glyphes(&[(50, 40, "12.03.2026"), (5, 10, "TRESOR"), (40, 10, "PUBLIC"), (5, 70, "bas"), (75, 12, "!")]);
    // Lignes de base à moins de 3 points : même ligne, ordonnée par abscisse
    assert_eq!(texte(&page.iter().collect::<Vec<_>>()), "TRESOR PUBLIC !\n12.03.2026\nbas");
    assert_eq!(texte(&[]), "");
}

#[test]
fn traits_morceles_ou_decales_de_moins_de_3_points_reunis() {
    let traits = vec![
        h(0, 0, 100),
        h(0, 100, 200),
        h(20, 0, 99),
        h(21, 101, 200),
        h(40, 0, 200),
        v(0, 0, 40),
        v(100, 0, 20),
        v(101, 20, 40),
        v(200, 0, 40),
    ];
    let page = glyphes(&[(5, 12, "A"), (110, 12, "B"), (5, 33, "C"), (110, 33, "D")]);
    assert_eq!(textes(&page, &traits), vec![vec![vec!["A", "B"], vec!["C", "D"]]]);
}

#[test]
fn rectangles_remplis_comptes_comme_traits() {
    // Deux rectangles accolés (fonds de rangée) et un trait vertical de séparation
    let mut traits = Vec::new();
    for (haut, bas) in [(0, 20), (20, 40)] {
        traits.extend([h(haut, 0, 200), h(bas, 0, 200), v(0, haut, bas), v(200, haut, bas)]);
    }
    traits.push(v(100, 0, 40));
    let page = glyphes(&[(5, 12, "A"), (110, 12, "B"), (5, 33, "C"), (110, 33, "D")]);
    assert_eq!(textes(&page, &traits), vec![vec![vec!["A", "B"], vec!["C", "D"]]]);
}

#[test]
fn cellule_fusionnee_rend_une_colonne_vide() {
    // La séparation verticale s'arrête à la première rangée : la seconde rangée est une seule cellule
    let traits = vec![h(0, 0, 200), h(20, 0, 200), h(40, 0, 200), v(0, 0, 40), v(100, 0, 20), v(200, 0, 40)];
    let page = glyphes(&[(5, 12, "A"), (110, 12, "B"), (5, 33, "Total"), (150, 33, "9")]);
    assert_eq!(textes(&page, &traits), vec![vec![vec!["A", "B"], vec!["Total 9", ""]]]);
}

#[test]
fn deux_tableaux_dans_l_ordre_de_la_page() {
    let mut traits = grille();
    traits.extend([h(100, 0, 200), h(120, 0, 200), v(0, 100, 120), v(100, 100, 120), v(200, 100, 120)]);
    let page = glyphes(&[(5, 112, "bas"), (5, 12, "haut")]);
    let lus = textes(&page, &traits);
    assert_eq!(lus.len(), 2);
    assert_eq!(lus[0][0][0], "haut");
    assert_eq!(lus[1], vec![vec!["bas", ""]]);
}

#[test]
fn sans_grille_aucun_tableau() {
    let page = glyphes(&[(5, 12, "texte")]);
    assert!(textes(&page, &[]).is_empty());
    // Un cadre seul, des traits trop courts ou des traits sans croisement ne font pas un tableau
    let cadre = vec![h(0, 0, 200), h(20, 0, 200), v(0, 0, 20), v(200, 0, 20)];
    assert!(textes(&page, &cadre).is_empty());
    assert!(textes(&page, &[h(0, 0, 2), v(0, 0, 2), h(50, 0, 200), h(70, 0, 200)]).is_empty());
}

#[test]
fn quadrillage_trop_dense_refuse() {
    // 101 traits dans chaque sens : 10 201 croisements, au-delà de la limite de 10 000
    let traits: Vec<Segment> = (0..101).flat_map(|rang| [h(rang * 10, 0, 1000), v(rang * 10, 0, 1000)]).collect();
    assert_eq!(tableaux(&[], &traits), Err(GrilleTropDense { limite: 10_000 }));
    // 100 traits dans chaque sens : 10 000 croisements, 9 801 cellules lues
    let traits: Vec<Segment> = (0..100).flat_map(|rang| [h(rang * 10, 0, 990), v(rang * 10, 0, 990)]).collect();
    let lus = tableaux(&[], &traits).unwrap();
    assert_eq!((lus.len(), lus[0].lignes.len(), lus[0].lignes[0].len()), (1, 99, 99));
}

#[test]
fn cellule_absente_distinguee_d_une_cellule_vide() {
    // Rangée du bas fusionnée : une seule cellule, la seconde colonne n'en a pas
    let traits = vec![h(0, 0, 200), h(20, 0, 200), h(40, 0, 200), v(0, 0, 40), v(100, 0, 20), v(200, 0, 40)];
    let page = glyphes(&[(10, 14, "A"), (10, 34, "Total")]);
    let lus = tableaux(&page, &traits).unwrap();
    let some = |texte: &str| Some(texte.to_owned());
    assert_eq!(lus[0].lignes, vec![vec![some("A"), some("")], vec![some("Total"), None]]);
    assert_eq!(lus[0].debords, [0, 0]);
}

#[test]
fn caractere_du_tableau_hors_de_toute_cellule_compte_sur_sa_ligne() {
    // Tableau en L : la case du bas à droite n'est pas fermée, le montant qui s'y trouve serait perdu
    let traits = vec![h(0, 0, 200), h(20, 0, 200), h(40, 0, 100), v(0, 0, 40), v(100, 0, 40), v(200, 0, 20)];
    let page = glyphes(&[(10, 14, "A"), (110, 14, "B"), (10, 34, "C"), (110, 34, "975")]);
    let lus = tableaux(&page, &traits).unwrap();
    assert_eq!(lus[0].textes(), vec![vec!["A", "B"], vec!["C", ""]]);
    assert_eq!(lus[0].debords, [0, 3]);
    // Le même texte sous le tableau, hors de son emprise, n'est pas un débord
    let page = glyphes(&[(10, 14, "A"), (110, 64, "975")]);
    assert_eq!(tableaux(&page, &traits).unwrap()[0].debords, [0, 0]);
}

#[test]
fn texte_qui_sort_par_le_bord_du_tableau_compte_sur_sa_ligne() {
    // « 9200 » dans la dernière colonne, à cheval sur le bord droit (x = 200) : « 92 » dedans, « 00 » dehors.
    // Sans ce compte, la cellule serait lue « 92 » et la suite perdue.
    let page = glyphes(&[(5, 12, "A"), (190, 32, "9200")]);
    let lus = tableaux(&page, &grille()).unwrap();
    assert_eq!(lus[0].textes(), vec![vec!["A", ""], vec!["", "92"]]);
    assert_eq!(lus[0].debords[0], 0);
    assert!(lus[0].debords[1] > 0, "{:?}", lus[0].debords);
    // Suite d'un texte séparée par une espace, entièrement hors du tableau, à la hauteur de la première ligne
    let page = glyphes(&[(180, 12, "92"), (204, 12, "000")]);
    assert_eq!(tableaux(&page, &grille()).unwrap()[0].debords, [3, 0]);
    // De même à gauche du tableau
    let traits: Vec<Segment> =
        grille().iter().map(|t| Segment { x0: t.x0 + 50 * POINT, x1: t.x1 + 50 * POINT, ..*t }).collect();
    let page = glyphes(&[(35, 32, "R24"), (50, 32, "72")]);
    let lus = tableaux(&page, &traits).unwrap();
    assert_eq!(lus[0].textes(), vec![vec!["", ""], vec!["72", ""]]);
    assert!(lus[0].debords[1] > 0, "{:?}", lus[0].debords);
}

#[test]
fn texte_hors_des_cellules_separe_par_le_haut_du_premier_tableau() {
    let page = glyphes(&[(5, -10, "titre"), (5, 12, "A"), (300, 12, "cote"), (5, 32, "B"), (5, 60, "pied")]);
    let lue = lire_page(&page, &grille()).unwrap();
    assert_eq!(lue.tableaux[0].textes(), vec![vec!["A", ""], vec!["B", ""]]);
    assert_eq!((lue.texte_avant.as_str(), lue.texte_apres.as_str()), ("titre", "cote\npied"));
    // Sans tableau, tout le texte est au-dessus
    let lue = lire_page(&page, &[]).unwrap();
    assert!(lue.tableaux.is_empty());
    assert_eq!((lue.texte_avant.as_str(), lue.texte_apres.as_str()), ("titre\nA cote\nB\npied", ""));
}

#[test]
fn texte_au_dessus_ou_au_dessous_du_tableau_sans_effet_sur_ses_lignes() {
    let page = glyphes(&[(5, 32, "B"), (300, -5, "titre"), (300, 60, "pied")]);
    assert_eq!(tableaux(&page, &grille()).unwrap()[0].debords, [0, 0]);
}

#[test]
fn texte_d_un_autre_tableau_a_la_meme_hauteur_sans_effet() {
    // Deux tableaux côte à côte : le texte de l'un n'est pas un débord de l'autre
    let mut traits = grille();
    traits.extend(grille().iter().map(|t| Segment { x0: t.x0 + 300 * POINT, x1: t.x1 + 300 * POINT, ..*t }));
    let page = glyphes(&[(5, 12, "A"), (305, 12, "B"), (305, 32, "C")]);
    let lus = tableaux(&page, &traits).unwrap();
    assert_eq!(lus.len(), 2);
    assert_eq!((lus[0].debords.clone(), lus[1].debords.clone()), (vec![0, 0], vec![0, 0]));
}

#[test]
fn caractere_coupe_par_un_trait_vertical_compte() {
    let glyphe = |x0: i64, x1: i64| Glyphe { x0, x1, base: 14 * POINT, taille: 8 * POINT, texte: "7".to_owned() };
    assert_eq!(tableaux(&[glyphe(95 * POINT, 105 * POINT)], &grille()).unwrap()[0].debords, [1, 0]);
    assert_eq!(tableaux(&[glyphe(100 * POINT, 106 * POINT)], &grille()).unwrap()[0].debords, [0, 0]);
}

#[test]
fn texte_qui_se_poursuit_dans_la_cellule_voisine_compte() {
    // « 1234 » à cheval sur le trait de x = 100 sans qu'aucun chiffre soit coupé : 12 à gauche, 34 à droite
    let chiffre = |x: i64, c: &str| Glyphe {
        x0: x * POINT,
        x1: (x + 5) * POINT,
        base: 34 * POINT,
        taille: 8 * POINT,
        texte: c.to_owned(),
    };
    let deborde = [chiffre(90, "1"), chiffre(95, "2"), chiffre(100, "3"), chiffre(105, "4")];
    let lus = tableaux(&deborde, &grille()).unwrap();
    assert_eq!(lus[0].textes(), vec![vec!["", ""], vec!["12", "34"]]);
    assert_eq!(lus[0].debords, [0, 1]);
    // Deux cellules voisines séparées par leurs marges : aucun débord
    let separes = [chiffre(85, "1"), chiffre(90, "2"), chiffre(104, "3"), chiffre(109, "4")];
    assert_eq!(tableaux(&separes, &grille()).unwrap()[0].debords, [0, 0]);
}

// ── Partage du texte hors cellule ───────────────────────────────────────────

#[test]
fn seul_le_tableau_retenu_partage_le_texte_hors_cellule() {
    // Cartouche de 0 à 40, date à 60, tableau de 100 à 140, pied à 160
    let mut segments = grille();
    segments.extend([
        h(100, 0, 200),
        h(120, 0, 200),
        h(140, 0, 200),
        v(0, 100, 140),
        v(100, 100, 140),
        v(200, 100, 140),
    ]);
    let page = glyphes(&[
        (5, 12, "Compte"),
        (5, 60, "date"),
        (5, 112, "No"),
        (5, 132, "1"),
        (5, 160, "pied"),
        (300, 12, "loin"),
    ]);
    let tous = lire_page(&page, &segments).unwrap();
    assert_eq!((tous.texte_avant.as_str(), tous.texte_apres.as_str()), ("", "loin\ndate\npied"));
    let numerote = |tableau: &Tableau| tableau.textes().iter().any(|ligne| ligne[0] == "1");
    let lue = lire_page_selon(&page, &segments, numerote).unwrap();
    assert_eq!(lue.tableaux, tous.tableaux);
    assert_eq!((lue.texte_avant.as_str(), lue.texte_apres.as_str()), ("loin\ndate", "pied"));
    // Aucun tableau retenu : tout le texte hors cellule est « avant »
    let aucun = lire_page_selon(&page, &segments, |_| false).unwrap();
    assert_eq!((aucun.texte_avant.as_str(), aucun.texte_apres.as_str()), ("loin\ndate\npied", ""));
}

// ── Faux gras ───────────────────────────────────────────────────────────────

/// Copie des caractères décalée de `dx` et `dy` millièmes de point.
fn decales(glyphes: &[Glyphe], dx: i64, dy: i64) -> Vec<Glyphe> {
    glyphes.iter().map(|g| Glyphe { x0: g.x0 + dx, x1: g.x1 + dx, base: g.base + dy, ..g.clone() }).collect()
}

#[test]
fn caracteres_dessines_deux_fois_lus_une_fois() {
    let simple = mot(5, 12, "975 000");
    for (dx, dy) in [(0, 0), (300, 0), (-300, 0), (300, 300), (2_400, 0), (0, -800), (0, 800)] {
        let mut double = simple.clone();
        double.extend(decales(&simple, dx, dy));
        let (gardes, retires) = sans_doublons(&double);
        assert_eq!(retires, 6, "décalage {dx}, {dy}");
        assert_eq!(texte(&gardes.iter().collect::<Vec<_>>()), "975 000", "décalage {dx}, {dy}");
    }
}

#[test]
fn caracteres_voisins_ou_differents_jamais_pris_pour_des_doublons() {
    // Lettres égales qui se suivent, même texte une ligne plus bas, même place mais autre lettre ou autre taille
    let mut page = mot(5, 12, "000 RR 11");
    page.extend(mot(5, 21, "000 RR 11"));
    page.extend(mot(5, 12, "999 XX 77"));
    page.extend(decales(&mot(5, 12, "0"), 2_500, 0));
    page.extend(decales(&mot(5, 12, "0"), 0, 900));
    page.push(Glyphe { taille: 9 * POINT, ..mot(5, 12, "0").remove(0) });
    let (gardes, retires) = sans_doublons(&page);
    assert_eq!((gardes.len(), retires), (page.len(), 0));
    assert_eq!(sans_doublons(&[]), (Vec::new(), 0));
}
