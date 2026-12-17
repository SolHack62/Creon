//! Tableaux d'une page reconstruits à partir de ses traits, et texte d'un groupe de caractères.
//!
//! Mêmes règles que `pdfplumber` avec ses réglages par défaut, dont se sert la référence (`extract_tables`,
//! `extract_text`) : traits accrochés puis réunis à 3 points près, croisements, plus petite cellule fermée à
//! chaque croisement, cellules voisines groupées en tableaux, caractère rangé dans la cellule qui contient son
//! centre, mots séparés par une espace ou par un écart de plus de 3 points.
//!
//! Unités : millièmes de point, entiers ; l'axe vertical descend (0 en haut de la page). Aucun calcul flottant.
//!
//! Écart connu : le centre vertical d'un caractère est pris à 0,3 fois sa taille au-dessus de la ligne de base
//! (la hauteur réelle dépend de la police, que le lecteur ne connaît pas), et les lignes de texte sont groupées
//! par ligne de base. Sans effet tant qu'une cellule porte une seule taille de police.

use std::collections::{BTreeMap, BTreeSet};

/// Millièmes par point PDF.
pub const POINT: i64 = 1000;
/// Tolérance d'accrochage, de jonction, de croisement et d'écart entre mots : 3 points.
const TOLERANCE: i64 = 3 * POINT;
/// Longueur minimale d'un trait de tableau : 3 points.
const LONGUEUR_MIN: i64 = 3 * POINT;
/// Débord toléré d'un caractère sur le bord de sa cellule, et écart sous lequel deux caractères se suivent sans
/// espace : 1 point.
const DEBORD: i64 = POINT;
/// Nombre maximal de croisements de traits sur une page ; au-delà, la page n'est pas lue.
pub const CROISEMENTS_MAX: usize = 10_000;

/// Quadrillage de plus de [`CROISEMENTS_MAX`] croisements : la page est refusée plutôt que calculée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrilleTropDense {
    /// Limite dépassée.
    pub limite: usize,
}

impl std::fmt::Display for GrilleTropDense {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "quadrillage de plus de {} croisements de traits", self.limite)
    }
}

impl std::error::Error for GrilleTropDense {}

/// Caractère placé sur la page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyphe {
    /// Bord gauche.
    pub x0: i64,
    /// Bord droit.
    pub x1: i64,
    /// Ligne de base, mesurée depuis le haut de la page.
    pub base: i64,
    /// Taille de la police.
    pub taille: i64,
    /// Texte du caractère (plusieurs lettres pour une ligature).
    pub texte: String,
}

impl Glyphe {
    fn est_blanc(&self) -> bool {
        self.texte.chars().all(char::is_whitespace)
    }

    fn centre(&self) -> (i64, i64) {
        ((self.x0 + self.x1) / 2, self.base - self.taille * 3 / 10)
    }
}

/// Trait horizontal (`y0 == y1`) ou vertical (`x0 == x1`) ; tout autre segment est ignoré.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// Abscisse d'une extrémité.
    pub x0: i64,
    /// Ordonnée de cette extrémité, depuis le haut de la page.
    pub y0: i64,
    /// Abscisse de l'autre extrémité.
    pub x1: i64,
    /// Ordonnée de l'autre extrémité.
    pub y1: i64,
}

/// Trait rangé par direction : `position` sur l'axe transverse, étendue `[debut, fin]` sur son axe.
#[derive(Debug, Clone, Copy)]
struct Arete {
    position: i64,
    debut: i64,
    fin: i64,
}

/// Cellule fermée par quatre traits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cellule {
    y0: i64,
    x0: i64,
    y1: i64,
    x1: i64,
}

impl Cellule {
    fn coins(&self) -> [(i64, i64); 4] {
        [(self.x0, self.y0), (self.x0, self.y1), (self.x1, self.y0), (self.x1, self.y1)]
    }

    fn contient(&self, glyphe: &Glyphe) -> bool {
        let (x, y) = glyphe.centre();
        self.x0 <= x && x < self.x1 && self.y0 <= y && y < self.y1
    }
}

/// Groupes de valeurs triées dont chacune est à `TOLERANCE` au plus de la précédente.
fn grappes<T>(mut elements: Vec<T>, cle: impl Fn(&T) -> i64) -> Vec<Vec<T>> {
    elements.sort_by_key(|e| cle(e));
    let mut groupes: Vec<Vec<T>> = Vec::new();
    let mut precedente: Option<i64> = None;
    for element in elements {
        let valeur = cle(&element);
        match (groupes.last_mut(), precedente) {
            (Some(groupe), Some(p)) if valeur <= p + TOLERANCE => groupe.push(element),
            _ => groupes.push(vec![element]),
        }
        precedente = Some(valeur);
    }
    groupes
}

/// Texte d'un groupe de caractères : lignes de haut en bas, mots de gauche à droite séparés par une espace.
pub fn texte(glyphes: &[&Glyphe]) -> String {
    let visibles: Vec<&Glyphe> = glyphes.iter().copied().filter(|g| !g.texte.is_empty()).collect();
    let mut lignes: Vec<String> = Vec::new();
    for mut ligne in grappes(visibles, |g| g.base) {
        ligne.sort_by_key(|g| g.x0);
        let mut mots: Vec<String> = Vec::new();
        let mut mot = String::new();
        let mut dernier: Option<&Glyphe> = None;
        for glyphe in ligne {
            let coupe = glyphe.est_blanc() || dernier.is_some_and(|d| glyphe.x0 < d.x0 || glyphe.x0 > d.x1 + TOLERANCE);
            if coupe && !mot.is_empty() {
                mots.push(std::mem::take(&mut mot));
            }
            if glyphe.est_blanc() {
                dernier = None;
            } else {
                mot.push_str(&glyphe.texte);
                dernier = Some(glyphe);
            }
        }
        if !mot.is_empty() {
            mots.push(mot);
        }
        if !mots.is_empty() {
            lignes.push(mots.join(" "));
        }
    }
    lignes.join("\n")
}

/// Traits verticaux et horizontaux, accrochés puis réunis, de 3 points au moins.
fn aretes(segments: &[Segment]) -> (Vec<Arete>, Vec<Arete>) {
    let mut verticales = Vec::new();
    let mut horizontales = Vec::new();
    for s in segments {
        if s.x0 == s.x1 {
            verticales.push(Arete { position: s.x0, debut: s.y0.min(s.y1), fin: s.y0.max(s.y1) });
        } else if s.y0 == s.y1 {
            horizontales.push(Arete { position: s.y0, debut: s.x0.min(s.x1), fin: s.x0.max(s.x1) });
        }
    }
    (reunir(verticales), reunir(horizontales))
}

/// Accroche les traits voisins sur leur position moyenne, puis réunit ceux qui se suivent sur une même position.
fn reunir(aretes: Vec<Arete>) -> Vec<Arete> {
    let mut reunies = Vec::new();
    for groupe in grappes(aretes, |a| a.position) {
        let nombre = i64::try_from(groupe.len()).unwrap_or(1).max(1);
        let position = groupe.iter().map(|a| a.position).sum::<i64>() / nombre;
        let mut tries = groupe;
        tries.sort_by_key(|a| a.debut);
        let mut courante: Option<Arete> = None;
        for arete in tries {
            courante = match courante {
                Some(c) if arete.debut <= c.fin + TOLERANCE => Some(Arete { fin: c.fin.max(arete.fin), ..c }),
                Some(c) => {
                    reunies.push(c);
                    Some(Arete { position, ..arete })
                }
                None => Some(Arete { position, ..arete }),
            };
        }
        reunies.extend(courante);
    }
    reunies.into_iter().filter(|a| a.fin - a.debut >= LONGUEUR_MIN).collect()
}

/// Croisements `(x, y)` avec les rangs des traits verticaux et horizontaux qui y passent.
type Croisements = BTreeMap<(i64, i64), (BTreeSet<usize>, BTreeSet<usize>)>;

fn croisements(verticales: &[Arete], horizontales: &[Arete]) -> Result<Croisements, GrilleTropDense> {
    let mut points = Croisements::new();
    for (rang_v, v) in verticales.iter().enumerate() {
        for (rang_h, h) in horizontales.iter().enumerate() {
            let en_hauteur = v.debut <= h.position + TOLERANCE && v.fin >= h.position - TOLERANCE;
            let en_largeur = v.position >= h.debut - TOLERANCE && v.position <= h.fin + TOLERANCE;
            if en_hauteur && en_largeur {
                let (vs, hs) = points.entry((v.position, h.position)).or_default();
                vs.insert(rang_v);
                hs.insert(rang_h);
                if points.len() > CROISEMENTS_MAX {
                    return Err(GrilleTropDense { limite: CROISEMENTS_MAX });
                }
            }
        }
    }
    Ok(points)
}

/// Vrai si un même trait relie deux croisements alignés.
fn relies(points: &Croisements, a: (i64, i64), b: (i64, i64)) -> bool {
    let (Some((va, ha)), Some((vb, hb))) = (points.get(&a), points.get(&b)) else {
        return false;
    };
    (a.0 == b.0 && va.intersection(vb).next().is_some()) || (a.1 == b.1 && ha.intersection(hb).next().is_some())
}

/// Croisements rangés par colonne (ordonnées croissantes) et par rangée (abscisses croissantes).
#[derive(Default)]
struct Alignements {
    par_x: BTreeMap<i64, Vec<i64>>,
    par_y: BTreeMap<i64, Vec<i64>>,
}

impl Alignements {
    fn de(points: &Croisements) -> Self {
        let mut alignements = Self::default();
        for (x, y) in points.keys() {
            alignements.par_x.entry(*x).or_default().push(*y);
            alignements.par_y.entry(*y).or_default().push(*x);
        }
        alignements
    }

    fn dessous(&self, (x, y): (i64, i64)) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.par_x.get(&x).into_iter().flatten().filter(move |autre| **autre > y).map(move |autre| (x, *autre))
    }

    fn a_droite(&self, (x, y): (i64, i64)) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.par_y.get(&y).into_iter().flatten().filter(move |autre| **autre > x).map(move |autre| (*autre, y))
    }
}

/// Plus petite cellule fermée dont `coin` est le coin haut gauche.
fn cellule_en(points: &Croisements, alignements: &Alignements, coin: (i64, i64)) -> Option<Cellule> {
    for bas in alignements.dessous(coin).filter(|bas| relies(points, coin, *bas)) {
        for droite in alignements.a_droite(coin).filter(|droite| relies(points, coin, *droite)) {
            let oppose = (droite.0, bas.1);
            if relies(points, oppose, droite) && relies(points, oppose, bas) {
                return Some(Cellule { y0: coin.1, x0: coin.0, y1: bas.1, x1: droite.0 });
            }
        }
    }
    None
}

/// Cellules groupées en tableaux par coins communs ; un tableau a au moins deux cellules.
fn grouper(cellules: Vec<Cellule>) -> Vec<Vec<Cellule>> {
    let mut restantes = cellules;
    let mut tableaux: Vec<Vec<Cellule>> = Vec::new();
    while !restantes.is_empty() {
        let mut courant = vec![restantes.remove(0)];
        let mut coins: BTreeSet<(i64, i64)> = courant[0].coins().into_iter().collect();
        loop {
            let (voisines, autres): (Vec<Cellule>, Vec<Cellule>) =
                restantes.iter().partition(|c| c.coins().iter().any(|coin| coins.contains(coin)));
            if voisines.is_empty() {
                break;
            }
            coins.extend(voisines.iter().flat_map(Cellule::coins));
            courant.extend(voisines);
            restantes = autres;
        }
        tableaux.push(courant);
    }
    tableaux.retain(|t| t.len() > 1);
    tableaux.sort_by_key(|t| t.iter().min().copied());
    tableaux
}

/// Tableau lu : ses lignes, et pour chacune les indices de texte que la lecture par cellules perd ou déplace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tableau {
    /// Lignes, une entrée par colonne du tableau ; `None` là où la ligne n'a pas de cellule fermée par les traits.
    pub lignes: Vec<LigneTableau>,
    /// Pour chaque ligne, nombre d'indices de texte qui déborde : caractère non blanc de la ligne hors de toute
    /// cellule, dans le tableau ou à sa gauche ou à sa droite, caractère coupé de plus d'un point par le bord
    /// gauche ou droit de sa cellule, texte qui se poursuit sans espace d'une cellule à sa voisine.
    pub debords: Vec<usize>,
}

/// Ligne d'un tableau : texte de chaque cellule, sans blancs de bord, ou `None` si la cellule n'existe pas.
pub type LigneTableau = Vec<Option<String>>;

impl Tableau {
    /// Tableau fait de ses seules lignes, sans débord.
    pub fn de_lignes(lignes: Vec<LigneTableau>) -> Self {
        Self { debords: vec![0; lignes.len()], lignes }
    }

    /// Lignes en textes ; une cellule absente est rendue vide, comme le fait la référence.
    pub fn textes(&self) -> Vec<Vec<String>> {
        self.lignes.iter().map(|ligne| ligne.iter().map(|c| c.clone().unwrap_or_default()).collect()).collect()
    }
}

/// Plus petit rectangle qui contient toutes les cellules du tableau.
fn emprise(tableau: &[Cellule]) -> Option<Cellule> {
    Some(Cellule {
        y0: tableau.iter().map(|c| c.y0).min()?,
        x0: tableau.iter().map(|c| c.x0).min()?,
        y1: tableau.iter().map(|c| c.y1).max()?,
        x1: tableau.iter().map(|c| c.x1).max()?,
    })
}

/// Indices de texte qui déborde, pour chaque ligne du tableau ; `hauts` donne le haut de chaque ligne, croissant.
/// `toutes` sont les cellules de tous les tableaux de la page : un caractère placé à gauche ou à droite du
/// tableau, à la hauteur d'une de ses lignes, compte pour cette ligne s'il n'est dans aucune cellule (texte sorti
/// par le bord du tableau), jamais s'il appartient à un tableau voisin.
fn debords(tableau: &[Cellule], toutes: &[Cellule], hauts: &[i64], glyphes: &[Glyphe]) -> Vec<usize> {
    let mut par_ligne = vec![0; hauts.len()];
    let Some(emprise) = emprise(tableau) else { return par_ligne };
    let a_cote = |glyphe: &Glyphe| {
        let ordonnee = glyphe.centre().1;
        emprise.y0 <= ordonnee && ordonnee < emprise.y1 && !toutes.iter().any(|cellule| cellule.contient(glyphe))
    };
    let range: Vec<(&Glyphe, Option<&Cellule>)> = glyphes
        .iter()
        .filter(|glyphe| emprise.contient(glyphe) || a_cote(glyphe))
        .map(|glyphe| (glyphe, tableau.iter().find(|cellule| cellule.contient(glyphe))))
        .collect();
    // La ligne d'un caractère est celle de sa cellule, sinon la dernière ligne qui commence au-dessus de lui
    let mut noter = |glyphe: &Glyphe, cellule: Option<&Cellule>| {
        let haut = cellule.map(|c| c.y0).or_else(|| hauts.iter().rev().find(|y| **y <= glyphe.centre().1).copied());
        if let Some(rang) = haut.and_then(|y| hauts.binary_search(&y).ok()) {
            par_ligne[rang] += 1;
        }
    };
    for (glyphe, cellule) in range.iter().filter(|(glyphe, _)| !glyphe.est_blanc()) {
        let coupe = cellule.is_some_and(|c| glyphe.x0 < c.x0 - DEBORD || glyphe.x1 > c.x1 + DEBORD);
        if cellule.is_none() || coupe {
            noter(glyphe, *cellule);
        }
    }
    for mut ligne in grappes(range, |(glyphe, _)| glyphe.base) {
        ligne.sort_by_key(|(glyphe, _)| glyphe.x0);
        for paire in ligne.windows(2) {
            let ((gauche, cellule_gauche), (droite, cellule_droite)) = (paire[0], paire[1]);
            if droite.x0 - gauche.x1 < DEBORD && cellule_gauche != cellule_droite {
                noter(gauche, cellule_gauche.or(cellule_droite));
            }
        }
    }
    par_ligne
}

fn lire_tableau(tableau: &[Cellule], toutes: &[Cellule], glyphes: &[Glyphe]) -> Tableau {
    let colonnes: BTreeSet<i64> = tableau.iter().map(|c| c.x0).collect();
    let mut rangees: BTreeMap<i64, BTreeMap<i64, Cellule>> = BTreeMap::new();
    for cellule in tableau {
        rangees.entry(cellule.y0).or_default().insert(cellule.x0, *cellule);
    }
    let contenu = |cellule: &Cellule| {
        let dedans: Vec<&Glyphe> = glyphes.iter().filter(|g| cellule.contient(g)).collect();
        texte(&dedans).trim().to_owned()
    };
    let lignes = rangees.values().map(|rangee| colonnes.iter().map(|x| rangee.get(x).map(contenu)).collect()).collect();
    let hauts: Vec<i64> = rangees.keys().copied().collect();
    Tableau { lignes, debords: debords(tableau, toutes, &hauts, glyphes) }
}

/// Page lue : ses tableaux, et le texte qui n'est dans aucune de leurs cellules. Ce texte seul peut dater la
/// page, et une ligne de transaction qui s'y trouve a échappé aux tableaux.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageLue {
    /// Tableaux de la page, de haut en bas.
    pub tableaux: Vec<Tableau>,
    /// Texte hors de toute cellule placé au-dessus du premier tableau ; tout le texte d'une page sans tableau.
    pub texte_avant: String,
    /// Texte hors de toute cellule placé à la hauteur du premier tableau ou plus bas.
    pub texte_apres: String,
}

/// Tableaux et texte hors cellule d'une page. Un quadrillage de plus de [`CROISEMENTS_MAX`] croisements est
/// refusé.
pub fn lire_page(glyphes: &[Glyphe], segments: &[Segment]) -> Result<PageLue, GrilleTropDense> {
    lire_page_selon(glyphes, segments, |_| true)
}

/// Comme [`lire_page`], mais seul le haut du premier tableau retenu par `separe` partage le texte hors cellule
/// entre « avant » et « après » : un cartouche d'en-tête dessiné en tableau ne compte pas s'il n'est pas retenu.
/// Sans tableau retenu, tout le texte hors cellule est « avant ».
pub fn lire_page_selon(
    glyphes: &[Glyphe],
    segments: &[Segment],
    separe: impl Fn(&Tableau) -> bool,
) -> Result<PageLue, GrilleTropDense> {
    let (verticales, horizontales) = aretes(segments);
    let points = croisements(&verticales, &horizontales)?;
    let alignements = Alignements::de(&points);
    let cellules: Vec<Cellule> = points.keys().filter_map(|coin| cellule_en(&points, &alignements, *coin)).collect();
    let groupes = grouper(cellules);
    let toutes: Vec<Cellule> = groupes.iter().flatten().copied().collect();
    let tableaux: Vec<Tableau> = groupes.iter().map(|tableau| lire_tableau(tableau, &toutes, glyphes)).collect();
    let retenus = groupes.iter().zip(&tableaux).filter(|(_, tableau)| separe(tableau));
    let haut = retenus.flat_map(|(cellules, _)| cellules.iter().map(|cellule| cellule.y0)).min();
    let libres = glyphes.iter().filter(|glyphe| !toutes.iter().any(|cellule| cellule.contient(glyphe)));
    let (avant, apres): (Vec<&Glyphe>, Vec<&Glyphe>) =
        libres.partition(|glyphe| !haut.is_some_and(|haut| glyphe.centre().1 >= haut));
    Ok(PageLue { tableaux, texte_avant: texte(&avant), texte_apres: texte(&apres) })
}

/// Pas de la grille de recherche des doublons, en millièmes de point.
fn pas_de_doublon(taille: i64) -> i64 {
    (taille / 10).max(1)
}

/// Places (bord gauche, ligne de base) des caractères gardés, par texte, taille et rang de ligne de base.
type Places<'a> = BTreeMap<(&'a str, i64, i64), Vec<(i64, i64)>>;

/// Caractères de la page sans ceux qui sont dessinés une seconde fois au même endroit (faux gras : le même texte
/// tracé deux fois avec un décalage d'une fraction de point), et nombre de caractères retirés. Lus tels quels, ils
/// doublent chaque chiffre d'un montant et chaque lettre d'un NRT. Un caractère est un doublon s'il a le même
/// texte et la même taille qu'un caractère déjà gardé, un bord gauche à moins d'une demi-largeur du sien et une
/// ligne de base à un dixième de la taille au plus. Deux lettres égales qui se suivent sont à une largeur l'une
/// de l'autre : elles ne sont jamais confondues.
pub fn sans_doublons(glyphes: &[Glyphe]) -> (Vec<Glyphe>, usize) {
    let mut gardes: Vec<Glyphe> = Vec::with_capacity(glyphes.len());
    let mut places: Places<'_> = BTreeMap::new();
    let mut retires = 0;
    for glyphe in glyphes {
        let pas = pas_de_doublon(glyphe.taille);
        let rang = glyphe.base.div_euclid(pas);
        let largeur = (glyphe.x1 - glyphe.x0).max(1);
        let meme_place =
            |(x0, base): &(i64, i64)| (glyphe.x0 - x0).abs() * 2 < largeur && (glyphe.base - base).abs() <= pas;
        let voisins = [rang - 1, rang, rang + 1];
        let double = !glyphe.est_blanc()
            && voisins.iter().any(|voisin| {
                places.get(&(glyphe.texte.as_str(), glyphe.taille, *voisin)).is_some_and(|l| l.iter().any(meme_place))
            });
        if double {
            retires += 1;
        } else {
            places.entry((glyphe.texte.as_str(), glyphe.taille, rang)).or_default().push((glyphe.x0, glyphe.base));
            gardes.push(glyphe.clone());
        }
    }
    (gardes, retires)
}

/// Tableaux d'une page, de haut en bas. Un quadrillage de plus de [`CROISEMENTS_MAX`] croisements est refusé.
pub fn tableaux(glyphes: &[Glyphe], segments: &[Segment]) -> Result<Vec<Tableau>, GrilleTropDense> {
    lire_page(glyphes, segments).map(|page| page.tableaux)
}
