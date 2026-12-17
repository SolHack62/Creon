# Creon

Outil local de rapprochement des cotisations : il lit les pièces d'une journée (relevés PDF, export SYGMA ou attendus
CSV), les rapproche, range chaque fait dans une base SQLite locale avec un journal d'audit chaîné, et restitue le
résultat en JSON et en classeur xlsx.

Développé et conçu par **AFRIFLOW INTELLIGENCE**.

## Positionnement

- **Local** : un exécutable Windows (`recon.exe`) et un fichier de base SQLite ; aucun service réseau, aucune donnée
  envoyée hors du poste.
- **100 % déterministe** : mêmes pièces, même jeu de règles, même référentiel, même date de référence donnent le même
  résultat, octet pour octet ; le résultat rangé est identifié par son SHA-256.
- **Sans IA générative** : aucun modèle de langage, aucune heuristique apprise. Les règles sont écrites, versionnées et
  tracées au journal.

## Organisation du dépôt

| Dossier ou fichier | Contenu |
|---|---|
| `crates/rc-core` | Domaine pur : modèle canonique, rapprochement R1, contrôle SVT, sévérités |
| `crates/rc-ingest` | Connecteurs de lecture des pièces (PDF texte, SYGMA, attendus CSV) |
| `crates/rc-rules` | Jeu de règles TOML versionné et profils d'institution |
| `crates/rc-store` | Base SQLite embarquée, journal d'audit chaîné, statistiques |
| `crates/rc-report` | Restitution : synthèse JSON et classeur xlsx |
| `crates/rc-enclos` | Plafond mémoire des sous-processus (objet de travail Windows) |
| `crates/rc-cli` | Binaire `recon` |
| `scripts/` | Compilation reproductible |
| `demo/` | Dossier de démonstration (données fictives) |
| `assets/identite/` | Visuels de l'identité Creon |
| `ETAT_TECHNIQUE.md` | État détaillé de chaque crate, limites et relectures |
| `ECARTS_PARITE.md` | Écarts de comportement assumés avec l'implémentation de référence |

`ETAT_TECHNIQUE.md` et certains commentaires citent `crct-backend/...` et `docs/architecture/...` : ce sont les
fichiers de l'implémentation de référence en Python du dépôt d'origine, qui ne font pas partie de ce dépôt. Les sorties
de référence utiles aux tests sont figées dans `crates/*/tests/fixtures`.

## Fonctionnalités implémentées

### Connecteurs

Trois connecteurs, essayés dans un ordre fixe : `releve-pdf` (relevé PDF texte), `sygma` (export SYGMA en classeur,
optionnel : feature Cargo `sygma`, active par défaut) et `attendus-csv` (attendus au format CSV). Le format d'une pièce
est reconnu à ses premiers octets, jamais à son extension ; une image, un faux classeur HTML ou une pièce inconnue est
refusé avec sa cause.

### `recon lire <fichier>`

- Pièce qui n'est pas un fichier ordinaire (dossier, tube, périphérique) refusée avant d'en lire un octet.
- Format reconnu aux premiers octets, avant toute ouverture de la base.
- Lecture dans un sous-processus surveillé : délai (60 s par défaut) et plafond de mémoire (1024 Mio par défaut).
- `--profil P` (attendus CSV seulement) : profil d'institution en TOML (correspondance des colonnes), plafonné à
  64 Kio, validé avant toute ouverture de la base ; son identité (institution, version, SHA-256) est écrite dans la
  lecture rangée.
- Avec `--base B`, la pièce, la lecture et la ligne de journal sont rangées en une transaction.

`recon lire-pdf` et `recon lire-sygma` lisent un format désigné explicitement.

### `recon rapprocher`

`recon rapprocher --base B --export E [--releve R]... [--au JJ/MM/AAAA] [--regles F]` rapproche un export lu (format
`sygma` ou `attendus`) avec les relevés lus. `--regles F` applique un jeu de règles externe en TOML versionné : il est
rangé une fois avec sa version et son empreinte ; une version déjà rangée avec un autre contenu est refusée. Le
rapprochement d'un lot est indexé par jour et par compte ; son résultat est contrôlé contre une empreinte figée calculée
avec la recherche linéaire d'origine. Un rejeu identique n'écrit rien.

### `recon rapport`

`recon rapport --base B --rapprochement N [--vers F]` restitue un rapprochement rangé, après contrôle de la base :

- synthèse JSON : nombres de lignes, rapprochées, exactes, dans la tolérance, bloquées, anomalies, somme des écarts ;
- taux de rapprochement en nombre et en valeur (montants en valeur absolue) ;
- limite `L-SANS-REF` nommée quand la base n'a pas de référentiel SVT (taux alors sous-estimés) ;
- classeur xlsx en cinq feuilles fixes, octets identiques à chaque génération ;
- totaux de la synthèse sans perte de précision : en nombre quand une cellule les rend exactement, sinon en texte aux
  chiffres exacts.

Vitesse et gain de temps : l'API `rc-report` (`synthese_mesuree`, structure `Mesure`) les calcule à partir d'une durée
de traitement fournie par l'appelant et d'un temps manuel de référence de 60 000 ms par ligne par défaut, modifiable
dans `Mesure`. La base ne garde pas la durée des rapprochements : `recon rapport` laisse donc vitesse et gain vides.

### `recon stats`

`recon stats --base B --periode AAAA-MM|AAAA` rend un document JSON versionné (`format` `recon.stats`, `version` 1) :
nombres de la période, taux, anomalies par sévérité, tête du journal, et registre des mois chaîné par SHA-256. La
chaîne est ancrée au 1er janvier : un mois demandé seul porte la même entrée que dans le registre de son année.

Assiette de facturation, en mode `production` seulement : un export est compté une fois, dans le mois de son premier
rapprochement, avec les lignes de ce rapprochement, même si ce rapprochement est en attente du référentiel SVT.

Remarque : `recon stats` n'apparaît pas encore dans le texte d'aide affiché par le binaire.

### Autres commandes

`recon svt importer` (référentiel SVT), `recon journal verifier | tete | comparer` (intégrité du journal et têtes
notées hors de la base), `recon base etat`. Détail dans `ETAT_TECHNIQUE.md`.

## Compilation

Chaîne d'outils Rust stable, cible Windows MSVC :

```
cargo build --release --locked --offline -j 2 -p rc-cli
cargo test --workspace --locked --offline -j 2
```

### Compilation reproductible

```
scripts/compiler-reproductible.sh <dossier des sources> <dossier cible>
```

Le script (Git Bash) compile `recon.exe` avec l'éditeur de liens MSVC en `/Brepro`, réécrit les chemins absolus
(sources, dossier cible, registre Cargo) en préfixes fixes, passe ses drapeaux par `CARGO_ENCODED_RUSTFLAGS` (chemins
à espaces acceptés), résout les deux dossiers en chemins absolus avant de changer de dossier, neutralise `CDPATH`, et
écrit le SHA-256 du binaire.

Vérifié : un même commit compilé depuis deux dossiers sources et vers deux dossiers cibles différents donne le même
binaire, et le binaire ne contient aucun chemin du poste (voir `crates/rc-cli/CALIBRAGE.md`).

## Limites connues

- Reproductibilité vérifiée sur un seul poste, avec le `CARGO_HOME` par défaut ; non vérifiée d'un poste à l'autre ni
  avec une autre version de la chaîne d'outils.
- Le SQLite embarqué est compilé en C, hors de la réécriture des chemins de Rust : il n'inscrit aucun chemin dans la
  compilation vérifiée, sans que le script le garantisse.
- L'export SYGMA est lu entier en mémoire, pas en flux.
- Plafond mémoire des sous-processus sous Windows seulement.
- Aucune passe sur des pièces réelles complètes : la passe réelle du 23/03 attend l'export SYGMA et le référentiel SVT.
  Les délais et plafonds par défaut sont calibrés sur des jeux fictifs.

Liste complète, par crate : `ETAT_TECHNIQUE.md`.

## Identité visuelle

Monogramme géométrique en « C » : deux formes à angles coupés, reliées par un trait vert.

| Rôle | Couleur |
|---|---|
| Fond clair | `#F6F8F7` |
| Bleu nuit (monogramme, textes) | `#162B3A` |
| Vert (liaison, accent) | `#10A37F` |

Visuels dans `assets/identite/` :

| Fichier | Contenu |
|---|---|
| `creon-monogramme-palette.webp` | Monogramme sur fond clair et nuancier des trois couleurs |
| `creon-fond-sombre.webp` | Monogramme clair sur fond sombre texturé |
| `creon-icone-application.webp` | Icône d'application « Creon » en situation |
| `creon-verre.webp` | Monogramme en volume, effet verre |

Fichiers d'origine conservés dans le dossier de téléchargements du poste de conception.
