# Périmètre du lecteur PDF texte

Cadrage du 2026-12-12. Les décisions D-PDF-1 à D-PDF-9 ont été validées le 2026-12-12 (section 7). L'essai
technique de la section 5 est fait. Les sections 2 à 4 décrivent les règles que le lecteur applique.

## 1. Constats sur la référence Python

Vérifiés le 2026-12-12 par lecture de `app/services/pdf_parser.py` et `app/api/routes/pdf.py`, et par exécution de
`parse_pdf` et `detect_pays` sur deux PDF fictifs produits avec reportlab.

| # | Constat | Effet |
|---|---|---|
| P1 | Un PDF sans couche texte (image seule) donne `parse_pdf` = `([], '')`, sans erreur. Le pays n'est pas détecté | Refus 422 « pays non détecté » ; si le pays est forcé à l'envoi, la route poursuit avec zéro transaction (lu dans le code, non exécuté par HTTP) |
| P2 | Une couche texte invisible posée sur une image (PDF « cherchable » d'un scanner, mode de rendu 3) est lue comme du texte : le pays est détecté | Un texte produit par un OCR hors de notre contrôle serait lu comme une valeur sûre |
| P3 | Une page sans texte ni tableau est sautée sans trace | Document mixte : extraction partielle silencieuse |
| P4 | Une ligne de code 006 lue alors qu'aucune date n'est connue est abandonnée (`_parse_row` rend `None`) | Transaction perdue sans trace |
| P5 | Une ligne de moins de 6 colonnes, ou dont la première cellule n'est pas un nombre, est sautée | Perte silencieuse si la mise en page n'est pas celle attendue |
| P6 | Un tableau de format inconnu est lu comme le format parent | Aucun refus de format |
| P7 | `parse_pdf` n'a aucun test sur un vrai fichier : seules les fonctions de texte sont testées | La parité du lecteur complet reste à établir par un corpus |

P1 à P6 ne seront pas reproduits. Chacun sera consigné dans `rust/ECARTS_PARITE.md` quand le lecteur existera.

## 2. Classement d'un fichier

Le classement se fait page par page, puis pour le document. Une page est une page image dès qu'un texte y est
montré en mode de rendu invisible (3, ou 7 : découpe seule) ou placé hors de la boîte de la page. Sinon elle porte du
texte si elle contient au moins un caractère qui n'est pas un blanc. Sinon c'est une page image si une image ou un
tracé y est dessiné (scan, texte converti en courbes), et une page vide dans le cas contraire.

| Cas | Critère | Résultat |
|---|---|---|
| Fichier illisible | Structure PDF invalide, fichier tronqué, zéro page | Rejet du fichier, erreur `Illisible` avec la cause |
| Fichier chiffré | Mot de passe requis pour lire le contenu | Rejet du fichier, erreur `Chiffre` |
| PDF texte | Aucune page image ; au moins une page porte du texte | Lecture |
| PDF image | Toutes les pages non vides sont des pages image | Rejet du fichier, marque `PDF_IMAGE` |
| PDF mixte | Au moins une page image et au moins une page de texte | Rejet du fichier entier, marque `PDF_IMAGE`, numéros des pages image cités |
| Couche texte invisible | Au moins un texte de la page est montré en mode de rendu 3 ou 7, dans la page ou dans un formulaire qu'elle appelle, ou un texte non blanc y fait moins d'un point de haut (illisible à l'écran) | La page compte comme page image |
| Contenu de page non sûr | Flux compressé endommagé ou tronqué ; filtre autre que `FlateDecode` et `ASCII85Decode`, ou flux à `DecodeParms` ; contenu que l'analyseur ne lit pas jusqu'au bout (octet de contrôle, chaîne non fermée) ; entrée de `/Contents` absente ou qui n'est pas un flux référencé ; nombre de pages lisibles différent de celui qu'annonce le document (`/Count`) | Rejet du fichier, erreur `Illisible` avec la cause : une page lue à moitié perdrait des lignes sans trace |
| Objet dessiné non sûr | `Do` vers un objet qui n'est ni une image ni un formulaire, ou qui n'est pas un flux référencé ; formulaire qui montre du texte ou peint un tracé sous une transformation (`cm` ou `/Matrix`) ; un même nom de police pour deux polices différentes sur une page | Rejet du fichier, erreur `Illisible` avec la cause : la bibliothèque d'extraction placerait ou décoderait ce texte autrement que la page affichée |
| Page ou texte tourné | Page à `/Rotate` 90, 180 ou 270 : lue redressée, comme elle s'affiche. Autre angle, ou texte non blanc dont la ligne d'écriture n'est pas horizontale, en miroir ou à l'envers (mention verticale en marge, filigrane en travers) | Rejet du fichier, erreur `Illisible`, page citée : trié par abscisse, ce texte serait lu dans le désordre |
| Texte hors de la page | Au moins un caractère non blanc placé hors de la boîte de la page (`MediaBox`) | La page compte comme page image ; ce texte n'est jamais lu. Décision D-PDF-2 bis |
| Page de tracés | Aucun caractère, aucune image, mais des chemins tracés ou remplis | La page compte comme page image |
| Pages vides | Ni texte, ni image, ni tracé | Tolérées, comptées dans le compte rendu de lecture ; un document sans aucune autre page est rejeté (`Illisible`) |
| Fichier hors limites | Plus de 64 Mio, de 2 000 pages, de 50 000 caractères ou 20 000 traits sur une page, de 10 000 croisements de traits sur une page, de 2 000 000 d'opérations de dessin, de 64 Mio de contenus une fois décodés (cumul du document), de 8 formulaires imbriqués (même déjà parcourus) ; position à plus de 1 000 000 points de la page ; arbre des pages cyclique ou de plus de 64 niveaux | Rejet du fichier, erreur `Illisible` avec la limite dépassée |

Rejet du fichier : aucune transaction rendue, aucun PDF enfant, rien dans le magasin des transactions. Le rejet
n'est jamais silencieux : la crate qui assemble (`rc-cli` avec `rc-store`) enregistre une anomalie `PDF_IMAGE`
(nom du fichier, empreinte SHA-256, pages) et une ligne de journal. Aucun OCR dans le cœur : la lecture d'un scan
reste l'option `rc-ocr`, désactivée par défaut, valeurs en `LU_OCR_A_VALIDER` (architecture cible, section 4.4).

### Limites connues de la détection

Le classement repose sur le mode de rendu du texte, la position des caractères et la présence d'images ou de
tracés. Il ne voit pas, et lit donc comme du texte ordinaire :

- un texte rendu illisible autrement : couleur du fond, transparence, découpe (`W n`), rectangle opaque posé
  dessus, police de type 3 aux glyphes vides, calque optionnel éteint ;
- un scan en pleine page accompagné d'une couche de texte en mode visible : la page porte du texte, elle est lue ;
- un texte hors de la zone affichée (`CropBox`) mais dans la boîte de la page.

Il ne lit pas, et ne compte pas non plus : le contenu des annotations et des champs de formulaire (flux
d'apparence), les images portées par un motif de remplissage ou un masque. Une page dont tout le contenu serait
dans des annotations est une page vide.

Les ressources d'une page (polices, images, formulaires) sont prises comme le fait la bibliothèque d'extraction :
le dictionnaire de la page, sinon celui de l'ascendant le plus proche, direct ou référencé. Avant ce correctif,
une image appelée par des ressources héritées n'était pas vue et sa page passait pour vide.

Une page sans aucun caractère mais avec un tracé (cadre vide, filet de pied de page) compte comme page image et
rejette le fichier : choix prudent, qui peut refuser un relevé réel dont une page ne porte qu'un cadre.

Depuis la troisième relecture, la bibliothèque d'extraction ne reçoit plus le fichier tel quel. Le lecteur décode
et contrôle lui-même le contenu de chaque page et de chaque formulaire, puis remet à la bibliothèque exactement
ce qu'il a contrôlé : un seul flux en clair par page, les images vidées de leurs octets (elle les déroulerait
comme du contenu), et les opérateurs qu'elle ignore réécrits en opérateurs équivalents (`B`, `B*`, `b`, `b*`, `s`,
`f*` pour les tracés, `'` et `"` pour le texte). Sans cette réécriture, un tableau dessiné cellule par cellule
avec `re B` n'était pas vu, et un texte montré par `'` disparaissait.

Faux rejets connus, gardés par prudence tant qu'aucun relevé réel ne dit ce qui est normal :

- une mention verticale en marge ou un filigrane en travers rejettent le fichier (texte tourné) ;
- un formulaire à texte placé par `cm` (en-tête ou pied de page répété) rejette le fichier ;
- une date seule sur sa ligne en pied de page, ou une date d'impression « Date : » à côté de la date du bloc,
  rejettent la page (deux dates différentes, D-PDF-7) ;
- une phrase de synthèse du type « 2 transactions de code 006 sur 3 mouvements » placée hors du tableau, ou un
  tableau récapitulatif par code dont une ligne commence par un nombre, rejettent le fichier (ligne de
  transaction hors tableau, ligne numérotée d'un tableau qui n'a pas 8 colonnes) ;
- une zone affichée (`CropBox`) plus petite que la boîte de la page n'est pas prise en compte.

Le faux gras n'est reconnu que si les deux tracés d'un caractère sont à moins d'une demi-largeur l'un de l'autre.
Deux textes différents superposés, ou un double tracé plus écarté, sont lus tels quels.

Les limites de travail ne bornent pas le temps : ni celui de la bibliothèque d'extraction, ni celui de la
reconstruction des tableaux (jusqu'à 20 000 traits comparés deux à deux avant que la limite des croisements ne
joue). Mesures de la troisième relecture, en compilation de mise au point sur le poste de développement :
2 000 000 d'opérations de dessin lues en 57 s, 2 000 001 refusées après 29,7 s seulement, grille de 100 × 100
avec 49 500 caractères lue en 61 s. La crate qui assemble (`rc-cli`) doit lire un fichier dans un temps et une
mémoire bornés, dans un processus à part. L'échec de création du fil d'extraction n'a pas été simulé.

Un débordement de pile ne se rattrape pas (`catch_unwind` ne le contient pas). Les récursions connues de la
bibliothèque sont bornées avant qu'elle ne tourne (formulaires imbriqués, arbre des pages), l'analyseur de
`lopdf` borne lui-même la profondeur des objets, et l'extraction tourne sur un fil à pile fixe de 16 Mio. Une
récursion non connue de la bibliothèque arrêterait le programme : la crate qui assemble devra isoler la lecture
d'un fichier non sûr dans un processus à part si cette garantie est exigée.

## 3. Dans un PDF texte : aucune perte silencieuse

- Montants : règle commune déjà en place. Un côté illisible ou au-delà du plafond vaut 0, la transaction est gardée,
  jamais rapprochée, et donne `MONTANT_ILLISIBLE` avec le même motif que le lecteur SYGMA.
- Ligne de code 006 sans date connue, ou incomplète (colonnes manquantes) : rejet du fichier avec la page et la
  ligne citées. Une telle ligne signale une mise en page non comprise ; le reste de la lecture est alors douteux.
  Voir la décision D-PDF-4.
- Ligne dont une cellule porte le code 006 (une de ses lignes de texte commence par 006) : c'est une ligne de
  transaction, jamais écartée. Elle rejette le fichier si elle n'a pas 8 colonnes, si le code n'est pas dans la
  sixième ou n'y est pas seul (cellules réunies par un trait manquant : « 006 » deux fois, « 006 VIREMENT »), si
  son numéro n'est pas un nombre, si une de ses cellules n'est pas fermée par les traits (une cellule absente
  n'est jamais lue comme vide), ou si son texte déborde d'une cellule. Un autre code dans sa colonne (des
  chiffres seuls, ou plusieurs codes réunis par un trait manquant) met la ligne hors périmètre quoi que disent
  ses autres cellules.
- Ligne numérotée : elle rejette le fichier si la cellule du code n'existe pas, si elle porte autre chose que des
  chiffres (« XAF » : la colonne du code n'est pas à sa place), ou si son tableau n'a pas 8 colonnes (trait
  vertical manquant sur tout le tableau : « 12 500 006 » ne se distingue pas d'un montant).
  Limite : un tableau qui aurait perdu deux traits, dont celui du numéro de ligne, n'est pas reconnu.
- Colonne du code : la ligne d'en-têtes d'un tableau parent de 8 colonnes doit nommer le code dans la sixième
  (« Code type transaction »). Sinon le fichier est rejeté : 8 colonnes dans un autre ordre faisaient trier
  chaque ligne sur la mauvaise cellule et les écartaient toutes sans trace.
- Cellule de montant : si elle porte plusieurs lignes de texte (deux lignes réunies par un trait manquant, total
  écrit sous la dernière ligne), la ligne de transaction rejette le fichier, relevé parent comme enfant. Collées,
  les deux lignes étaient lues comme un seul nombre (« 975 000 » deux fois : 975 000 975 000).
- Cellule du NRT (relevé parent) : la ligne de la forme `R<chiffres>/<chiffres>` est retenue, sinon la première
  qui commence par `R`, sinon la première. La référence ne connaît que les deux dernières règles : « REF 7131519 »
  écrit au-dessus du NRT lui était préféré. Voir D-PDF-9, toujours en attente d'un relevé réel.
- Faux gras : un caractère dessiné une seconde fois au même endroit (même texte, même taille, à moins d'une
  demi-largeur et d'un dixième de la taille) est lu une fois. Le nombre de caractères ainsi retirés figure au
  compte rendu de lecture. Lu tel quel, « 975 000 » en faux gras valait 997 755 000 000, et une ligne entière en
  faux gras (code « 000066 ») passait pour hors périmètre.
- Texte qui déborde : caractère de la ligne hors de toute cellule, dans le tableau ou à sa gauche ou à sa droite
  (texte sorti par le bord), caractère coupé de plus d'un point par un trait vertical, texte qui se poursuit sans
  espace dans la cellule voisine. Sur une ligne hors périmètre (en-tête, autre code), le débord est sans effet.
  Limite : un montant qui déborde dans la cellule voisine en s'arrêtant exactement sur une espace, à plus d'un
  point du texte voisin, n'est pas vu.
- Date d'une page : elle est lue dans le seul texte hors des cellules, en-têtes « Date : » et dates seules sur
  leur ligne ; une remarque ou un libellé ne datent jamais la page. Deux dates différentes, une date qui
  n'existe pas dans le calendrier, ou une date placée sous le haut d'un tableau de transactions (elle ne vaudrait
  pas pour les lignes qui la précèdent) rejettent le fichier avec la page et les dates citées, même si la page ne
  porte aucune ligne. Une page sans date garde celle de la page d'avant. Voir la décision D-PDF-7.
  Un tableau de transactions a des en-têtes de relevé, une ligne numérotée ou une ligne qui commence par un NRT
  de relevé : un cartouche d'en-tête dessiné en tableau au-dessus de la date n'en est pas un.
  La mention « Date : » n'est reconnue qu'en début de mot (« Update : » n'en est pas une).
- Date d'un relevé parent : le jour d'un bloc y est seul sur sa ligne ; « Date : » est l'en-tête du relevé enfant.
  Une ligne de code 006 d'un tableau parent que seule une mention « Date : » date rejette le fichier : sur une
  page de suite, cette mention est une date d'édition et la ligne appartient au bloc de la page d'avant. Un
  relevé enfant est daté par la mention, ou à défaut par une date seule sur sa ligne, comme la référence.
- Ligne de transaction hors de tout tableau (ligne sous le dernier trait, page sans quadrillage) : une ligne du
  texte hors des cellules qui commence par un numéro et porte le mot 006, ou qui commence par un NRT de relevé,
  rejette le fichier. Limites : la reconnaissance tient à la forme du texte ; une ligne hors tableau dont le
  numéro n'est pas en tête de ligne n'est pas vue, et un texte ordinaire de cette forme (« 2026 006 ... ») rejette
  un fichier valide.
- Lignes enfant : seuls l'en-tête (`NRT`), la ligne `TOTAL` et une ligne entièrement vide sont écartés. Toute
  autre ligne doit être une transaction : elle rejette le fichier si elle n'a pas 5 colonnes, si une cellule est
  absente, si son texte déborde, si son NRT est vide ou ne commence pas par `R` suivi d'un chiffre (« Sous-total »,
  « TOTAL GENERAL », titre, NRT mal écrit). La référence abandonne ces lignes sans trace (filtre `^R\d`) ; les
  lire toutes, comme le faisait le lecteur après la contre-relecture, en faisait des transactions.
  Un tableau est un tableau enfant dès qu'une de ses lignes de 5 colonnes commence par un NRT de relevé (suite
  sur la page suivante), quoi que dise sa première ligne ; une ligne qui commence par un NRT de relevé dans un
  tableau lu comme un relevé parent rejette le fichier.
- Lignes hors périmètre par règle (code de transaction autre que 006, en-têtes, ligne TOTAL) : écartées comme la
  référence, et comptées dans un compte rendu de lecture (pages, tableaux, lignes vues, lignes écartées,
  caractères en faux gras lus une fois).
- Filtre des comptes 81 à 86 : il est dans la route Python, pas dans le lecteur. Il ira dans la crate qui assemble,
  avec le nombre de transactions écartées au journal.

## 4. Anomalies et jeu de règles

Alignement avec [FORMAT_JEU_DE_REGLES.md](../rc-rules/FORMAT_JEU_DE_REGLES.md) :

- `MONTANT_ILLISIBLE` fait partie des types bloquants verrouillés de S1 : sévérité `CRITICAL`. Rien à changer.
- `PDF_IMAGE` est un type nouveau. Il n'est ni dans `rc_core::domaine::types` ni dans `type_in` de S1. En l'état il
  serait `CRITICAL` par la règle par défaut S7, pas par la règle bloquante. Pour qu'il soit bloquant de façon
  explicite, il faut l'ajouter à S1 : le fichier change, donc version 3 du jeu livré (« toute modification du
  fichier impose une nouvelle version »), et ajout à la liste minimale verrouillée dans `rc-core`. Voir D-PDF-3.
- L'écriture des montants décrite dans FORMAT_JEU_DE_REGLES.md vaut pour le fichier de règles seul (pas de
  séparateur de milliers, pas de montant négatif). Les montants d'un relevé suivent la règle de lecture C5 de
  `rc_core::montant` (blancs et séparateurs de milliers acceptés). Les cas de test du lecteur PDF utilisent C5.

Cas de test prévus, chacun avec un fichier fictif du corpus :

| Cas | Attendu |
|---|---|
| Parent BEAC et enfant CRCT, texte | Mêmes transactions et même période que `parse_pdf` (corpus de parité) |
| Montant illisible, montant au-delà de 10^18 XAF | Transaction gardée, côté à 0, texte brut conservé ; anomalie `MONTANT_ILLISIBLE`, sévérité `CRITICAL` par S1 avec le jeu livré |
| Image seule, mixte, couche texte invisible | Rejet du fichier, `PDF_IMAGE`, pages citées, zéro transaction |
| Fichier tronqué, zéro octet, non PDF, chiffré | Rejet du fichier, erreur nommée |
| Ligne 006 sans date, ligne incomplète | Selon D-PDF-4 |
| Pages vides en fin de document | Lecture, pages comptées |

## 5. Extraction en Rust : essai du 2026-12-12

La référence s'appuie sur `pdfplumber.extract_tables()`, qui reconstruit les cellules d'un tableau à partir de ses
traits (une cellule peut contenir plusieurs lignes, par exemple le NRT).

Essai mené hors du dépôt sur les 17 fichiers fictifs de `tests/fixtures/pdf/` (texte natif en police standard et en
police incorporée, enfant CRCT, image seule, couche invisible, mixte, lignes 006 incomplètes, protégé, chiffré,
tronqué, contenu invalide), avec `pdf-extract` 0.12.1 et `lopdf` 0.42.0 qu'elle apporte.

| Point vérifié | Résultat |
|---|---|
| Positions des caractères | Abscisses de début et de fin identiques à celles de pdfplumber sur le relevé parent fictif (comparaison au centième de point), polices standard et incorporée |
| Traits des tableaux | Rendus par `pdf-extract` (tracés et remplissages) : la grille se reconstruit comme le fait pdfplumber |
| Mode de rendu du texte | `pdf-extract` ne l'expose pas. Une passe directe sur le contenu de la page avec `lopdf` suit l'opérateur `Tr` et compte les textes montrés en mode 3 : la couche invisible est détectée |
| Images | Détectées par la même passe (`Do` vers un objet de sous-type `Image`, images en ligne) |
| Fichier chiffré | `lopdf` ouvre seul un fichier protégé sans mot de passe d'ouverture ; avec mot de passe, le document reste marqué chiffré et sans page : rejet |
| Fichier tronqué, non PDF, zéro octet | Refusés au chargement, avec la cause |
| Contenu de page invalide | `pdf-extract` panique (`unexpected Tj operand`). Le code compte 31 `panic!`, 42 `unwrap` et 28 `expect` |

Choix : `pdf-extract` 0.12 (MIT, Rust pur) pour les caractères et les traits, `lopdf` (MIT) pour le classement des
pages. Conséquence du dernier point : l'appel à `pdf-extract` est isolé par `catch_unwind`, une panique devient un
rejet `Illisible`, et le profil de livraison ne peut plus être en `panic = "abort"`. `pdftotext` et PDFium ne sont
pas nécessaires sur ce corpus ; ils restent des replis si un relevé réel met `pdf-extract` en échec.

Crates écartées : `pdf_oxide` 0.3.78 (environ 200 crates tirées, dont traitement d'image et formats bureautiques),
`pdfium-render` (bibliothèque native à livrer), `mupdf` (AGPL-3.0).

Écart avec l'architecture cible (section 4.4) : elle prévoit des gabarits déclarés par abscisses de colonnes. Le
lecteur reconstruit la grille à partir des traits, comme la référence, ce qui donne la parité cellule par cellule.
Les gabarits par abscisses restent la voie pour un relevé sans traits.

Limite : le corpus est fictif (D-PDF-6). Le format parent n'est validé sur aucun relevé BEAC réel.

## 6. Découpage, un commit local par étape

1. Corpus fictif et sorties de la référence (`crct-backend/scripts/parity/pdf_fixtures.py`). Fait.
2. `PDF_IMAGE` bloquant, jeu livré en version 3. Fait.
3. Lecteur : fonctions de texte et de ligne (`releve`), tableaux (`pdf_tableau`), extraction (`pdf_extraction`),
   classement et rejets (`pdf`), tests sur fichiers complets (`tests/parite_pdf.rs`, `tests/pdf_rendu.rs`). Fait.

## 7. Décisions validées le 2026-12-12

| # | Décision |
|---|---|
| D-PDF-1 | PDF mixte : rejet du document entier, pages image citées |
| D-PDF-2 | Page image dès qu'un texte est en mode de rendu invisible, ou qu'une image couvre la page sans texte réel |
| D-PDF-3 | `PDF_IMAGE` parmi les types bloquants de S1, jeu livré en version 3 |
| D-PDF-4 | Ligne 006 sans date ou incomplète : rejet du fichier, page et ligne citées |
| D-PDF-5 | Essai sur un petit corpus avant d'ancrer la dépendance ; `pdftotext` ou PDFium seulement si la crate Rust manque un cas |
| D-PDF-6 | Parité sur corpus fictif tant qu'aucun relevé anonymisé n'est disponible ; limite tracée dans `ECARTS_PARITE.md` |
| D-PDF-2 bis | Un caractère non blanc hors de la boîte de la page fait une page image ; ce texte n'est jamais lu (E16) |
| D-PDF-7 | Une page qui porte deux dates différentes ou une date impossible rejette le fichier, page et dates citées (E22). À vérifier sur un relevé réel : si une page porte normalement plusieurs jours, restreindre le rejet |
| D-PDF-8 | Limites de travail (64 Mio, 2 000 pages, 50 000 caractères et 20 000 traits par page) gardées comme garde-fous provisoires ; à ajuster sur des mesures réelles : taille, pages, caractères, traits, temps et mémoire d'extraction |
| D-PDF-9 | NRT sur deux lignes : comportement de la référence gardé (seule la ligne qui commence par `R`) ; à trancher dès qu'un relevé réel anonymisé montre un NRT scindé |

## 8. Relectures du 2026-12-12 et points en attente d'un relevé réel

Une relecture indépendante du lecteur a conclu à un blocage ; ses constats fondés sont corrigés (un commit par
correctif) : extraction entièrement gardée contre les paniques et positions bornées, limites de travail, page de
tracés et texte hors page, ligne 006 jamais écartée ni mal lue à cause du quadrillage, suite d'un tableau enfant.
Le cas `montant_deborde` du corpus montre le risque : la référence lit un crédit de 9 200 000 000 comme un débit
de 92 quand le montant déborde de sa colonne.

Une contre-relecture indépendante, après ces correctifs, a de nouveau conclu à un blocage, constats reproduits
par exécution. Corrigés, un commit par constat :

| Constat | Correctif |
|---|---|
| Ressources héritées de l'arbre des pages non vues : page image lue comme vide, formulaire sans fin non borné | Ressources prises comme la bibliothèque d'extraction ; arbre des pages borné |
| Limite des formulaires imbriqués contournée par un formulaire déjà parcouru (débordement de pile) | Hauteur de chaque formulaire gardée ; fil d'extraction à pile fixe ; compilation refusée en `panic = "abort"` |
| Texte sorti par le bord du tableau tronqué sans rejet (NRT, montant) | Compté comme débord de sa ligne |
| Lignes 006 perdues quand un trait manquant réunit des cellules ; lignes enfant sans NRT abandonnées | Règles de cellule de la section 3 |
| Date placée sous des lignes de la veille, date dans une remarque ; ligne hors de tout tableau ignorée | Date lue hors des cellules et au-dessus du premier tableau ; ligne de transaction hors tableau rejetée |

Non corrigé, consigné comme limite (section 2) : page de tracés sans caractère rejetée, temps de reconstruction
des tableaux, débordement de pile par une récursion non connue de la bibliothèque.

### Troisième relecture (2026-12-12 et 13)

Relecture indépendante menée sur une copie du dépôt à `a6c870e`, chaque constat reproduit par exécution (PDF
bruts et essais dans la copie). Verdict : blocage, 27 constats. La preuve de l'échec avant correctif est
l'exécution du relecteur sur `a6c870e` ; les essais du dépôt affirment le comportement corrigé. Les correctifs
sont regroupés par famille de constats, un commit par famille.

| Constats | Défaut reproduit | Correctif |
|---|---|---|
| F1 à F3, F18, F24 | Arrêt du programme (débordement de pile) par une image dont les octets sont `/X1 Do`, par un flux sans sous-type, par un formulaire sans ressources mis en cache puis récursif ; octets d'une image lus comme du texte | Tout objet dessiné est contrôlé ; images vidées avant l'extraction ; objet ni image ni formulaire rejeté |
| F6 à F8 | Page coupée sans trace par un saut de page ou un octet nul dans le contenu ; flux compressé tronqué lu en partie (48 coupes sur 59) ; `/Length` faux, filtre `ASCIIHexDecode`, objet de page illisible : page vide ou perdue | Contenu décodé et contrôlé par le lecteur ; filtres pris en charge nommés ; pages lisibles comparées à `/Count` |
| F5, F15, F19 | Tableau peint par `re B` (ou `b`, `s`, `f*`) non vu : zéro transaction ou faux rejet ; texte montré par `'` perdu | Opérateurs réécrits avant l'extraction, contenu relu à l'identique |
| F16 | Formulaire dont une police porte le nom d'une police de la page : débit 24 999 lu 975 000 ; formulaire placé par `cm` lu une ligne trop bas | Deux polices sous un même nom, ou formulaire à texte sous une transformation : rejet |
| F4, F18, F22 | Page à `/Rotate 90` lue sans aucune transaction ; texte de 0,01 point qui date la page | Page lue redressée ; texte tourné ou en miroir rejeté ; texte de moins d'un point compté comme invisible |
| F9, F10, F12, F13, F26 | Huit colonnes dans un autre ordre : lignes toutes écartées ; suite d'un tableau enfant perdue ; deux montants collés ; sous-total et titre devenus des transactions ; « REF » pris pour le NRT | Règles de ligne de la section 3 |
| F17, F20, F27 | Date d'édition seule sur une page de suite ; cartouche d'en-tête qui fait rejeter un relevé valide ; « Update : » lu comme une date | Règles de date de la section 3 |
| F11, F14 | Faux gras : ligne perdue, débit 997 755 000 000 | Caractères doubles lus une fois, comptés |

Non corrigé, consigné comme limite (section 2) : faux rejets gardés (F20 en partie : date de pied de page, date
d'impression à côté de la date du bloc ; F21 : phrase de synthèse, tableau récapitulatif ; F22 : mention
verticale, filigrane, formulaire placé par `cm`, désormais rejetés avec une cause explicite ; F23 : page finale
réduite à un filet) ; temps non borné (F25, reporté à `rc-cli`) ; zone affichée (`CropBox`). Points tenus à la relecture : panique changée en rejet, profondeurs permises dans la pile de
16 Mio, limites exactes à leurs bornes, boîte de page à origine non nulle, pied de page ordinaire, mise à jour
incrémentale.

Aucune relecture n'a été faite après ces correctifs. Le lecteur n'a toujours été essayé sur aucun relevé BEAC
réel.

Les points D-PDF-2 bis et D-PDF-7 à D-PDF-9 ont été validés le 2026-12-12 (section 7). Ce qui attend un relevé
réel anonymisé (D-PDF-6) :

| # | À vérifier sur la pièce réelle | Suite prévue |
|---|---|---|
| D-PDF-7 | Une page de relevé porte-t-elle un seul jour ? Le corpus fictif le suppose, rien ne le prouve | Si plusieurs jours par page sont normaux, le rejet bloquerait des fichiers valides. L'assouplir daterait de nouveau des lignes du mauvais jour : la date devra être rattachée à chaque tableau par sa position sur la page |
| D-PDF-8 | Taille, nombre de pages, de caractères et de traits par page, temps et mémoire d'extraction d'un relevé mensuel | Ajuster les limites ; le temps et la mémoire de la bibliothèque d'extraction ne sont pas bornés par le lecteur (section 2) |
| D-PDF-9 | Un NRT est-il parfois scindé sur deux lignes dans sa cellule ? | Si oui, rejeter une cellule NRT qui porte plus d'une ligne commençant par `R`, ou les recoller, selon la pièce |
