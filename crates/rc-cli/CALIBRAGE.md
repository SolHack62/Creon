# Calibrage des seuils de `recon lire-pdf`

Seuils par défaut : délai de 60 s, plafond de mémoire engagée de 1024 Mio. Ce sont des garde-fous provisoires
(décision D-PDF-8). Ce document fige un jeu de relevés fictifs et les mesures obtenues, pour savoir où ces seuils se
placent par rapport à ce que le lecteur accepte.

## Ce que ce jeu prouve, et ce qu'il ne prouve pas

- Les relevés sont fictifs, au format parent, de forme régulière (une ligne de transaction sur deux lignes de
  texte, environ 14 lignes par page). Ils mesurent le coût du lecteur selon le volume.
- Aucun relevé BEAC ou CRCT réel n'a été mesuré. Un relevé réel peut avoir des pages plus denses, des polices
  incorporées ou une autre mise en page : les seuils restent provisoires jusqu'à cette mesure.
- Mesures prises le 2026-12-13 sur le poste de développement, binaire `release`, une seule exécution par cas. Les
  durées dépendent de la machine ; le pic de mémoire beaucoup moins.

## Mesures

| Cas | Jours x lignes | Taille (Mio) | Pages | Transactions 006 | Résultat | Lecture (ms) | Commande entière (ms) | Pic mémoire (Mio) | SHA-256 (début) |
|---|---|---|---|---|---|---|---|---|---|
| `nominal` | 2 x 20 | 0.0 | 4 | 36 | lu | 46 | 78 | 2.3 | `7418bab2ec5802a0` |
| `mois_courant` | 22 x 60 | 0.2 | 88 | 1188 | lu | 380 | 453 | 15.9 | `fe5c5656d528c996` |
| `lourd` | 22 x 400 | 1.2 | 572 | 7920 | lu | 2187 | 2359 | 95.4 | `cb852382a9769ab0` |
| `limite_du_lecteur` | 31 x 950 | 3.9 | 1860 | 26505 | lu | 7564 | 7953 | 307.6 | `05cc5261dcd694bd` |
| `au_dela_du_lecteur` | 31 x 1200 | 4.9 |  | 0 | rejeté `illisible` | 121 | 218 | 23.5 | `a7d4270d948febc5` |
| `lourd_plafond_32_mio` | 22 x 400 | 1.2 |  | 0 | rejeté `memoire` | 913 | 1000 | 32.0 | `cb852382a9769ab0` |
| `lourd_delai_500_ms` | 22 x 400 | 1.2 |  | 0 | rejeté `delai` | 506 | 578 | 34.7 | `cb852382a9769ab0` |

`Lecture (ms)` et `Pic mémoire (Mio)` viennent du bloc `supervision` du document de sortie : durée du
sous-processus de lecture et plus grande mémoire engagée par lui. `Commande entière (ms)` ajoute le calcul de
l'empreinte et le lancement.

## Lecture des mesures

- Le coût est proportionnel au volume : environ 0,28 ms et 12 Kio par transaction lue.
- `limite_du_lecteur` (1 860 pages, juste sous les 2 000 pages que `rc-ingest` accepte) : 7,6 s et 308 Mio, soit
  un huitième du délai et moins d'un tiers du plafond. Pour cette forme de relevé, aucun fichier que le lecteur
  accepte n'atteint les seuils par défaut : le motif `memoire` ou `delai` n'y serait pas un faux rejet.
- `au_dela_du_lecteur` (2 356 pages) est refusé par le lecteur lui-même (`illisible`, limite de pages) en 0,1 s,
  avant tout travail lourd.
- `lourd_plafond_32_mio` et `lourd_delai_500_ms` relisent la pièce `lourd` sous des seuils serrés : rejets
  `memoire` et `delai`, code de sortie 2, aucune transaction rendue.

## Risques qui restent

- Les autres limites de `rc-ingest` (50 000 caractères et 20 000 traits par page, 2 000 000 d'opérations de
  dessin, 64 Mio de contenu décodé) ne sont pas atteintes par ce jeu. Un fichier construit pour les atteindre
  coûte plus cher : la troisième relecture a mesuré 57 s sur 2 000 000 d'opérations (constat F25), au bord du délai
  de 60 s. Ce n'est pas la forme d'un relevé, mais un tel fichier serait rejeté `delai` selon la machine.
- Le plafond s'applique juste après le lancement du sous-processus de lecture, pas avant.
- Fait le 2026-12-15 sur six relevés réels (section suivante). Pour tout nouveau format de relevé : relever
  `supervision.duree_ms` et `supervision.memoire_pic_octets` sur chaque pièce, puis régler les deux seuils.

## Relevés réels (2026-12-15)

Six relevés BEAC réels d'un mois entier (un par compte du Trésor, mars 2026), lus sur le poste par le binaire livré
(`release`, LTO), un à la fois, sans `--base`. Les pièces ne sortent pas du poste et ne sont pas dans le dépôt ; les
relevés sont numérotés ici par taille, sans compte ni pays. Toutes les lectures aboutissent (`lu`, code 0).

| Relevé | Taille (Mio) | Pages | Transactions 006 | Lignes écartées | Lecture (ms) | Pic mémoire (Mio) |
|---|---|---|---|---|---|---|
| 1 | 6,8 | 464 | 323 | 4 390 | 5 145 | 97,7 |
| 2 | 2,5 | 171 | 311 | 1 308 | 1 755 | 37,3 |
| 3 | 1,8 | 117 | 376 | 929 | 1 544 | 29,7 |
| 4 | 1,6 | 104 | 342 | 890 | 1 597 | 27,1 |
| 5 | 0,9 | 58 | 17 | 538 | 617 | 14,5 |
| 6 | 0,7 | 46 | 31 | 380 | 584 | 12,5 |

- Le plus gros relevé (464 pages) est lu en 5,1 s et 98 Mio : 9 % du délai par défaut et 10 % du plafond. Le relevé
  1 a été lu deux fois : commande entière en 4,2 s puis 5,4 s ; le tableau donne la lecture du second essai.
- Coût réel : environ 11 ms et 0,21 Mio par page, plus que sur le jeu fictif (4 ms et 0,17 Mio), les pages réelles
  portant plus de lignes. Rapporté à la limite de 2 000 pages de `rc-ingest`, cela donne de l'ordre de 22 s et
  420 Mio : sous les seuils par défaut, qui gardent donc leur sens sur la forme réelle des relevés.
- Aucune page n'est refusée parce qu'elle porterait deux jours : un relevé mensuel se lit en entier.
- Les transactions 006 lues sont, une à une (date et NRT), celles de l'extraction tabulaire du Trésor pour le même
  mois : 1 400 sur 1 400, aucun montant illisible ni hors plafond.

## Refaire les mesures

Depuis `crct-backend`, après `cargo build --release -p rc-cli` dans `rust/` :

```
OPENBLAS_NUM_THREADS=1 ../.venv/Scripts/python.exe scripts/parity/pdf_calibrage.py <dossier> ../rust/target/release/recon.exe <mesures.md>
```

Les PDF ne sont pas dans le dépôt (jusqu'à 4,9 Mio, régénérés à l'identique par le script). Empreintes SHA-256
des pièces mesurées :

- `calibrage_nominal.pdf` : `7418bab2ec5802a0069efb804ec559ea663312af4e357491fecda4692a7320cc`
- `calibrage_mois_courant.pdf` : `fe5c5656d528c996ea60341088aad2ee71f43ea6e3f77d00b5a149b3fcec9fe6`
- `calibrage_lourd.pdf` : `cb852382a9769ab041d139f611e5e7f025e0e9ca6b6adbaa09372fc692a4df6f`
- `calibrage_limite_du_lecteur.pdf` : `05cc5261dcd694bd18ba84d171181d7991a3b54123bd3638cc3e283f8b9e6194`
- `calibrage_au_dela_du_lecteur.pdf` : `a7d4270d948febc5cc04830d48bc69d8109eab645e8f973a5bf46434748323e8`

# Calibrage de la chaîne entière à gros volume

Script : `crct-backend/scripts/parity/chaine_calibrage.py` (données fictives, cohérentes et toujours les mêmes
octets : export, relevés et référentiel qui se rapprochent vraiment, 90 % au montant égal, 5 % dans la tolérance,
5 % hors tolérance, une transaction sur cinquante sans ligne, une ligne sur cent en erreur). Chaque commande est
jouée dans une base neuve ; durée vue de l'extérieur, pics de mémoire engagée et physique du processus `recon`
(`GetProcessMemoryInfo`), et pour les lecteurs le bloc `supervision` du sous-processus, seul soumis au délai et au
plafond. Mesures du 2026-12-13, poste de développement, binaire `release`, une exécution par cas.

| Cas | Lignes de l'export | Commande | Code | Résultat | Durée (ms) | Pic engagé (Mio) | Pic physique (Mio) | Lecteur sous enclos (durée, pic) |
|---|---|---|---|---|---|---|---|---|
| `nominal` | 40 | `lire-sygma` | 0 | lu, 40 enregistrements, 0.0 Mio | 343 | 1.9 | 7.9 | 34 ms, 0.9 Mio |
| `nominal` | 40 | `lire-pdf` | 0 | lu, 40 enregistrements, 0.0 Mio | 266 | 1.7 | 7.8 | 49 ms, 2.3 Mio |
| `nominal` | 40 | `svt importer` | 0 | `nouveau` | 141 | 1.7 | 7.3 |  |
| `nominal` | 40 | `rapprocher` | 2 | `fait`, 36 exacts, 2 dans la tolérance, 4 anomalies | 218 | 2.0 | 8.0 |  |
| `nominal` | 40 | `rapport` | 0 | `restitue`, classeur 0.0 Mio | 63 | 2.6 | 8.8 |  |
| `mois_courant` | 1298 | `lire-sygma` | 0 | lu, 1276 enregistrements, 0.1 Mio | 500 | 13.7 | 19.4 | 74 ms, 8.8 Mio |
| `mois_courant` | 1298 | `lire-pdf` | 0 | lu, 1320 enregistrements, 0.2 Mio | 766 | 8.9 | 14.8 | 560 ms, 17.0 Mio |
| `mois_courant` | 1298 | `svt importer` | 0 | `nouveau` | 187 | 1.7 | 7.4 |  |
| `mois_courant` | 1298 | `rapprocher` | 2 | `fait`, 1144 exacts, 66 dans la tolérance, 198 anomalies | 391 | 19.1 | 24.0 |  |
| `mois_courant` | 1298 | `rapport` | 0 | `restitue`, classeur 0.1 Mio | 328 | 16.7 | 22.5 |  |
| `lourd` | 8624 | `lire-sygma` | 0 | lu, 8536 enregistrements, 0.4 Mio | 1203 | 80.9 | 82.9 | 258 ms, 52.9 Mio |
| `lourd` | 8624 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 3453 | 47.1 | 50.4 | 3036 ms, 97.9 Mio |
| `lourd` | 8624 | `svt importer` | 0 | `nouveau` | 78 | 1.7 | 7.3 |  |
| `lourd` | 8624 | `rapprocher` | 2 | `fait`, 7656 exacts, 440 dans la tolérance, 1232 anomalies | 1516 | 108.4 | 110.0 |  |
| `lourd` | 8624 | `rapport` | 0 | `restitue`, classeur 0.8 Mio | 1953 | 85.9 | 84.9 |  |
| `limite_du_lecteur` | 28861 | `lire-sygma` | 0 | lu, 28551 enregistrements, 1.2 Mio | 3907 | 255.2 | 253.8 | 1551 ms, 167.9 Mio |
| `limite_du_lecteur` | 28861 | `lire-pdf` | 0 | lu, 29450 enregistrements, 3.9 Mio | 25172 | 147.7 | 142.4 | 22612 ms, 316.6 Mio |
| `limite_du_lecteur` | 28861 | `svt importer` | 0 | `nouveau` | 250 | 1.7 | 7.3 |  |
| `limite_du_lecteur` | 28861 | `rapprocher` | 2 | `fait`, 25606 exacts, 1488 dans la tolérance, 4123 anomalies | 15250 | 357.0 | 349.7 |  |
| `limite_du_lecteur` | 28861 | `rapport` | 1 | refusé : recon : feuille Journal_Piste_Audit, ligne 7, colonne Charge_JSON : texte de 82150 unités UTF-16, au-delà des 32767 qu'une cellule garde ; aucun classeur produit | 2281 | 251.1 | 248.8 |  |
| `trois_pays` | 25872 | `lire-sygma` | 0 | lu, 25608 enregistrements, 1.1 Mio | 3140 | 230.3 | 228.5 | 1064 ms, 151.7 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 7688 | 47.1 | 50.3 | 6672 ms, 98.5 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 6093 | 47.1 | 50.2 | 5288 ms, 98.0 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 5735 | 47.1 | 50.3 | 4804 ms, 98.0 Mio |
| `trois_pays` | 25872 | `svt importer` | 0 | `nouveau` | 218 | 1.7 | 7.2 |  |
| `trois_pays` | 25872 | `rapprocher` | 2 | `fait`, 22968 exacts, 1320 dans la tolérance, 3696 anomalies | 7766 | 320.6 | 314.4 |  |
| `trois_pays` | 25872 | `rapport` | 1 | refusé : recon : feuille Journal_Piste_Audit, ligne 9, colonne Charge_JSON : texte de 73721 unités UTF-16, au-delà des 32767 qu'une cellule garde ; aucun classeur produit | 2203 | 224.9 | 223.4 |  |
| `export_100k_sans_releve` | 98022 | `lire-sygma` | 0 | lu, 97030 enregistrements, 4.2 Mio | 12297 | 871.7 | 846.4 | 5378 ms, 577.8 Mio |
| `export_100k_sans_releve` | 98022 | `svt importer` | 0 | `nouveau` | 157 | 1.6 | 7.3 |  |
| `export_100k_sans_releve` | 98022 | `rapprocher` | 2 | `fait`, 0 exacts, 0 dans la tolérance, 98022 anomalies | 30953 | 1662.7 | 1542.0 |  |
| `export_100k_sans_releve` | 98022 | `rapport` | 1 | refusé : recon : feuille Journal_Piste_Audit, ligne 6, colonne Charge_JSON : texte de 1471910 unités UTF-16, au-delà des 32767 qu'une cellule garde ; aucun classeur produit | 10640 | 1022.7 | 995.7 |  |

## Lecture des mesures

- **Restitution refusée au-delà d'environ 2 300 anomalies.** La ligne de journal `rapprochement.fait` porte la liste
  des types de toutes les anomalies (une entrée par anomalie) ; sa charge dépasse les 32 767 caractères d'une cellule
  et `recon rapport` refuse tout le classeur (règle du texte trop long). Refus sur `limite_du_lecteur` (4 123
  anomalies), `trois_pays` (3 696) et `export_100k_sans_releve` (98 022, charge de 1,47 million de caractères). Le
  contrôle d'intégrité d'un rapprochement n'utilise que `anomalies_sha256` : la liste y est redondante. La ligne
  `piece.lecture` porte de même les types des anomalies de lecture (5 275 caractères pour 8 600 lignes à 1 %
  d'erreurs). **Corrigé le 2026-12-14** : les nouvelles lignes `rapprochement.fait` et `piece.lecture` comptent les
  anomalies par type (`anomalies_par_type`, une clé par type) à côté de leur empreinte ; leur taille ne dépend plus
  du nombre d'anomalies (moins de 2 000 caractères pour 10 000 anomalies, essai de `rc-store`). Le contrôle
  d'intégrité vérifie les comptes des nouvelles lignes et garde la vérification de la liste pour les lignes écrites
  avant : une base existante reste intègre.
- **Lecteurs dans les seuils.** `lire-sygma` : 100 000 lignes en 5,4 s et 578 Mio sous enclos (plus de la moitié du
  plafond de 1 024 Mio : un export d'environ 175 000 lignes de cette forme serait rejeté `memoire`). `lire-pdf` : 29 450
  transactions (1 860 pages) en 22,6 s et 317 Mio, plus lent que la mesure du lecteur seul ci-dessus (7,6 s) avec
  des libellés plus longs et toutes les lignes au code 006.
- **Rapprochement et restitution hors seuils** (mesure du 2026-12-13, corrigée le 2026-12-14, voir la section
  suivante). Ils ne tournaient pas sous enclos : aucun délai ni plafond ne s'y appliquait. 29 000 lignes : 15 s et 357 Mio. 100 000 lignes sans relevé (98 022 anomalies) : 31 s et 1 663 Mio
  engagés, au-delà des 1 024 Mio retenus pour les lecteurs ; la restitution du même cas monte à 1 023 Mio avant son
  refus. Le coût mémoire suit le nombre d'anomalies (environ 17 Kio par anomalie au rapprochement).
- Le processus parent de `lire-sygma` monte à 872 Mio sur 100 000 lignes (document de lecture reçu du sous-processus,
  puis rangé) : hors plafond, comme le rapprochement.

## Rapprochement et restitution bornés, mémoire réduite (2026-12-14)

`recon rapprocher` et `recon rapport` tournent désormais dans un sous-processus surveillé (`recon enclos ...`, le
même binaire), sous le même délai et le même plafond de mémoire engagée que les lecteurs (60 s et 1 024 Mio par
défaut, `--delai-ms` et `--memoire-mio`). Une borne atteinte arrête le sous-processus : code de sortie 5, aucun
document rendu. Le rapprochement ne tient plus d'arbre `Value` d'une pièce entière ni du document entier : les
lignes de l'export restent chacune dans leur texte rangé et sont analysées quand il le faut, les transactions d'un
relevé sont placées par jour puis relâchées, le document est écrit ligne par ligne dans sa forme canonique (celle
qui est rangée et rendue telle quelle). La restitution relit de même le document rangé ligne par ligne.

Mêmes données, même script, binaire `release` sans LTO (seuls l'optimisation entre crates et donc les durées
diffèrent du binaire livré), une exécution par cas, poste sans autre charge. La dernière colonne est le bloc
`supervision` du sous-processus, seul soumis au délai et au plafond.

| Cas | Lignes de l'export | Commande | Code | Résultat | Durée (ms) | Pic engagé (Mio) | Pic physique (Mio) | Sous-processus sous enclos (durée, pic) |
|---|---|---|---|---|---|---|---|---|
| `limite_du_lecteur` | 28861 | `lire-sygma` | 0 | lu, 28551 enregistrements, 1.2 Mio | 2312 | 255.0 | 260.8 | 693 ms, 168.0 Mio |
| `limite_du_lecteur` | 28861 | `lire-pdf` | 0 | lu, 29450 enregistrements, 3.9 Mio | 9781 | 147.8 | 142.7 | 8949 ms, 314.9 Mio |
| `limite_du_lecteur` | 28861 | `svt importer` | 0 | `nouveau` | 63 | 1.6 | 7.7 |  |
| `limite_du_lecteur` | 28861 | `rapprocher` | 2 | `fait`, 25606 exacts, 1488 dans la tolérance, 4123 anomalies, document 15.2 Mio | 5406 | 34.5 | 27.9 | 5304 ms, 85.7 Mio |
| `limite_du_lecteur` | 28861 | `rapport` | 0 | `restitue`, classeur 2.8 Mio | 3235 | 0.9 | 5.5 | 3186 ms, 173.7 Mio |
| `trois_pays` | 25872 | `lire-sygma` | 0 | lu, 25608 enregistrements, 1.1 Mio | 2047 | 230.5 | 229.0 | 948 ms, 151.7 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 3375 | 47.5 | 50.9 | 2991 ms, 98.5 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 3546 | 47.5 | 50.8 | 3043 ms, 97.4 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 0 | lu, 8800 enregistrements, 1.2 Mio | 3844 | 47.5 | 50.9 | 3433 ms, 97.5 Mio |
| `trois_pays` | 25872 | `svt importer` | 0 | `nouveau` | 62 | 1.7 | 7.7 |  |
| `trois_pays` | 25872 | `rapprocher` | 2 | `fait`, 22968 exacts, 1320 dans la tolérance, 3696 anomalies, document 13.6 Mio | 2579 | 34.5 | 27.9 | 2500 ms, 78.3 Mio |
| `trois_pays` | 25872 | `rapport` | 0 | `restitue`, classeur 2.5 Mio | 3219 | 0.9 | 5.5 | 3158 ms, 160.8 Mio |
| `export_100k_sans_releve` | 98022 | `lire-sygma` | 0 | lu, 97030 enregistrements, 4.2 Mio | 6625 | 870.3 | 845.8 | 2859 ms, 577.8 Mio |
| `export_100k_sans_releve` | 98022 | `svt importer` | 0 | `nouveau` | 172 | 1.7 | 7.7 |  |
| `export_100k_sans_releve` | 98022 | `rapprocher` | 2 | `fait`, 0 exacts, 0 dans la tolérance, 98022 anomalies, document 76.0 Mio | 9609 | 131.4 | 92.4 | 9254 ms, 632.9 Mio |
| `export_100k_sans_releve` | 98022 | `rapport` | 0 | `restitue`, classeur 9.9 Mio | 12625 | 0.9 | 5.5 | 12588 ms, 624.9 Mio |
| `cible_50k` | 48608 | `lire-sygma` | 0 | lu, 48112 enregistrements, 2.1 Mio | 2734 | 430.6 | 421.5 | 1172 ms, 285.2 Mio |
| `cible_50k` | 48608 | `lire-pdf` | 0 | lu, 24800 enregistrements, 3.3 Mio | 8406 | 120.8 | 122.8 | 7660 ms, 266.6 Mio |
| `cible_50k` | 48608 | `lire-pdf` | 0 | lu, 24800 enregistrements, 3.3 Mio | 8812 | 120.8 | 122.8 | 8016 ms, 266.1 Mio |
| `cible_50k` | 48608 | `svt importer` | 0 | `nouveau` | 218 | 1.7 | 7.7 |  |
| `cible_50k` | 48608 | `rapprocher` | 2 | `fait`, 43152 exacts, 2480 dans la tolérance, 6944 anomalies, document 25.6 Mio | 7110 | 66.8 | 49.4 | 6961 ms, 141.4 Mio |
| `cible_50k` | 48608 | `rapport` | 0 | `restitue`, classeur 4.7 Mio | 4891 | 0.9 | 5.5 | 4846 ms, 305.0 Mio |
| `cible_100k` | 97216 | `lire-sygma` | 0 | lu, 96224 enregistrements, 4.1 Mio | 5890 | 857.6 | 832.6 | 2503 ms, 569.0 Mio |
| `cible_100k` | 97216 | `lire-pdf` | 0 | lu, 24800 enregistrements, 3.3 Mio | 7954 | 120.8 | 122.8 | 7100 ms, 266.6 Mio |
| `cible_100k` | 97216 | `lire-pdf` | 0 | lu, 24800 enregistrements, 3.3 Mio | 8484 | 120.8 | 122.8 | 7633 ms, 266.1 Mio |
| `cible_100k` | 97216 | `lire-pdf` | 0 | lu, 24800 enregistrements, 3.3 Mio | 8531 | 120.8 | 122.8 | 7722 ms, 267.6 Mio |
| `cible_100k` | 97216 | `lire-pdf` | 0 | lu, 24800 enregistrements, 3.3 Mio | 9375 | 120.8 | 122.8 | 8548 ms, 268.6 Mio |
| `cible_100k` | 97216 | `svt importer` | 0 | `nouveau` | 62 | 1.7 | 7.7 |  |
| `cible_100k` | 97216 | `rapprocher` | 2 | `fait`, 86304 exacts, 4960 dans la tolérance, 13888 anomalies, document 51.3 Mio | 15906 | 131.5 | 92.5 | 15588 ms, 278.7 Mio |
| `cible_100k` | 97216 | `rapport` | 0 | `restitue`, classeur 9.4 Mio | 12891 | 0.9 | 5.5 | 12858 ms, 605.1 Mio |

Lecture :

- **Dans les seuils, avec de la marge.** 97 216 lignes et 13 888 anomalies (`cible_100k`, la cible de 50 000 à
  100 000 lignes et 5 000 à 10 000 anomalies, au-delà) : rapprochement en 15,6 s et 279 Mio sous enclos (946 Mio
  avant), restitution en 12,9 s et 605 Mio (938 Mio avant). 98 022 anomalies sans relevé (`export_100k_sans_releve`) :
  633 Mio et 625 Mio (1 663 Mio et 1 023 Mio avant, restitution alors refusée). Le plus haut pic mesuré est à
  62 % du plafond, la plus longue durée à 26 % du délai : les valeurs par défaut des lecteurs conviennent.
- **Toutes les restitutions aboutissent**, grâce au compactage des anomalies dans le journal (section précédente).
- Le coût mémoire suit désormais le volume de lignes plus que le nombre d'anomalies : environ 2,9 Kio par ligne au
  rapprochement avec relevés, 6,6 Kio par anomalie sans relevé ; la restitution, environ 6,4 Kio par ligne, est
  dominée par le classeur construit en mémoire avant d'être écrit d'un coup.
- **Rejeu identique.** Le nouveau binaire, relancé sur les bases de la mesure précédente (`trois_pays`,
  `cible_100k`), rend `deja_enregistre` : le document canonique écrit ligne par ligne est octet pour octet celui
  qui était rangé.
- Le processus appelant garde le document rendu par le sous-processus avant de le recopier (51 Mio de texte pour
  `cible_100k`, pic engagé de 132 Mio) : hors plafond, comme pour les lecteurs, et borné par la sortie maximale du
  sous-processus (1 Gio). Le processus parent de `lire-sygma` reste à 858 Mio sur 100 000 lignes : non traité ici
  (traité le 2026-12-15, section suivante).

## Lecteurs sans copie du document (2026-12-15)

Le processus lanceur de `lire-sygma` montait à 858 et 872 Mio sur 100 000 lignes, sans plafond. Décomposition,
mesurée en rejouant ses étapes sur la sortie du vrai lecteur (26,8 Mio de texte, export fictif
`export_100k_sans_releve`) : l'arbre `Value` d'un document de lecture coûte environ 9,5 fois son texte en mémoire
engagée (3 millions de petits blocs, 255 Mio), et cet arbre était tenu trois fois.

- La macro `json!` sérialise chaque expression qu'on lui donne (`to_value(&champ)`) : composer le document de sortie
  avec `json!({ ..., "lecture": lecture })` recopiait la lecture entière, l'original restant tenu jusqu'à la fin de
  la fonction (environ 225 Mio). Le sous-processus faisait de même pour la liste de ses lignes et de ses
  transactions.
- Le résultat rangé en base était une copie de la lecture, faite pour retirer `message` et ajouter `limite`, alors
  qu'une lecture lue n'a ni l'un ni l'autre (environ 225 Mio). Les anomalies rangées étaient aussi recopiées.

Correction : les documents sont composés en déplaçant leurs champs (`document::objet`), le résultat d'une lecture
lue est rangé emprunté (seul un rejet, petit, est recopié pour être retouché), et les anomalies rangées sont
empruntées au document de lecture (`AnomalieLue::contenu`, un `Cow`, possédé quand l'anomalie est relue de la base).
Les octets rangés et rendus ne changent pas : le nouveau binaire, relancé sur les bases de la mesure précédente
(`export_100k_sans_releve`, `cible_100k`), rend `deja_enregistre` ; résultats et codes du banc identiques à la mesure
précédente, banc de parité sans divergence nouvelle sur les cinq dossiers fictifs.

Mêmes données, même script, binaire livré (`release` avec LTO ; la mesure d'avant est sans LTO, les durées ne se
comparent donc pas finement). Pic engagé du processus lanceur, et bloc
`supervision` du sous-processus lecteur, avant (mesure du 2026-12-14) et après :

| Cas | Lignes de l'export | Commande | Lanceur avant (Mio) | Lanceur après (Mio) | Lecteur avant | Lecteur après |
|---|---|---|---|---|---|---|
| `limite_du_lecteur` | 28861 | `lire-sygma` | 255.0 | 105.0 | 693 ms, 168.0 Mio | 667 ms, 93.6 Mio |
| `limite_du_lecteur` | 28861 | `lire-pdf` | 147.8 | 77.2 | 8949 ms, 314.9 Mio | 9308 ms, 316.6 Mio |
| `trois_pays` | 25872 | `lire-sygma` | 230.5 | 95.5 | 948 ms, 151.7 Mio | 618 ms, 85.2 Mio |
| `trois_pays` | 25872 | `lire-pdf` | 47.5 | 26.1 | 2991 ms, 98.5 Mio | 3030 ms, 98.5 Mio |
| `export_100k_sans_releve` | 98022 | `lire-sygma` | 870.3 | 356.5 | 2859 ms, 577.8 Mio | 3564 ms, 322.8 Mio |
| `cible_50k` | 48608 | `lire-sygma` | 430.6 | 177.3 | 1172 ms, 285.2 Mio | 995 ms, 159.9 Mio |
| `cible_50k` | 48608 | `lire-pdf` | 120.8 | 60.9 | 7660 ms, 266.6 Mio | 8471 ms, 266.5 Mio |
| `cible_100k` | 97216 | `lire-sygma` | 857.6 | 351.2 | 2503 ms, 569.0 Mio | 2283 ms, 318.8 Mio |
| `cible_100k` | 97216 | `lire-pdf` | 120.8 | 60.9 | 7100 ms, 266.6 Mio | 7478 ms, 266.5 Mio |

Lecture :

- Le lanceur de `lire-sygma` tombe de 870 à 357 Mio sur 100 000 lignes (59 % de moins), celui de `lire-pdf` de
  moitié. Il tient désormais environ 13 fois la sortie du lecteur : l'arbre de la lecture, son texte reçu (tampon de
  32 Mio) et sa forme canonique rangée.
- Le lecteur SYGMA tombe de 578 à 323 Mio sous enclos (32 % du plafond de 1 024 Mio, contre 56 %) : un export de
  cette forme serait rejeté `memoire` vers 300 000 lignes au lieu d'environ 175 000. Le lecteur PDF ne change pas : sa
  mémoire est celle de l'analyse des pages, pas du document.
- Les durées varient de quelques centaines de millisecondes d'un lancement à l'autre (une exécution par cas).

## Sortie des lectures bornée à 64 Mio (2026-12-15)

Le processus lanceur d'une lecture n'a pas de plafond à lui : un plafond système (objet de travail) l'arrêterait net
au dépassement, sans rejet nommé ni trace en base. Sa mémoire suit la sortie du lecteur, environ 13 fois : c'est
elle qui est bornée. La taille maximale du document de lecture passe de 256 à 64 Mio (`LECTURE_SORTIE_MAX`, 2,4 fois
les 26,8 Mio mesurés sur 100 000 lignes SYGMA), pour `lire-pdf` comme pour `lire-sygma` ; au-delà, la pièce est
rejetée `sortie`, sans aucune ligne, et le rejet est rangé avec la borne appliquée (`limite.sortie_max_octets`),
comme `delai` et `memoire` : le même rejet sous une autre borne est un autre fait. Le rapprochement et la
restitution gardent leur propre borne de sortie (1 Gio), inchangée.

Exports SYGMA fictifs de forme régulière (`chaine_calibrage.export_xlsx`, un pays, 31 jours), binaire livré :

| Lignes de l'export | Commande | Code | Résultat | Durée (ms) | Lanceur, pic engagé (Mio) | Lecteur sous enclos (durée, pic) |
|---|---|---|---|---|---|---|
| 224812 | `lire-sygma` | 0 | lu, document de 61,6 Mio | 6843 | 656.2 | 4970 ms, 729.3 Mio |
| 224812 | `lire-sygma --base` | 0 | lu, rangé (`nouveau`) | 9860 | 800.3 | 5246 ms, 729.2 Mio |
| 246078 | `lire-sygma` | 2 | rejet `sortie` | 5766 | 194.2 | 5606 ms, 790.7 Mio |
| 246078 | `lire-sygma --base` | 2 | rejet `sortie`, rangé (`nouveau`) | 6156 | 210.8 | 5545 ms, 790.7 Mio |

Lecture :

- **Lanceur borné.** Juste sous la borne, il monte à 800 Mio avec `--base` (656 Mio sans) : environ 13 fois la
  sortie, comme mesuré sur 100 000 lignes. La borne le tient donc vers 830 Mio au plus, quelle que soit la pièce.
  Au-delà, il cesse de lire la sortie à 64 Mio et 1 octet et ne construit aucun arbre : environ 200 Mio.
- **Le lecteur reste sous son plafond avant d'atteindre la borne de sortie** (729 et 791 Mio pour 1 024) : pour
  un export SYGMA de cette forme, c'est la borne de sortie qui rejette, vers 234 000 lignes, avant le plafond
  mémoire du lecteur.
- Le banc de la chaîne entière, rejoué avec ce binaire, donne des résultats et des pics identiques à la section
  précédente : aucune pièce du banc n'approche la borne (la plus grosse sortie, 26,8 Mio).
- **Borne provisoire**, comme le délai et le plafond mémoire : mesurée sur des données fictives. Côté PDF, le
  relevé fictif `limite_du_lecteur` (1 860 pages, 29 450 transactions) rend 8,9 Mio de document, environ 4,9 Kio
  par page : un relevé de cette forme n'atteindrait la borne que vers 13 000 pages, bien au-delà de ce que le
  lecteur lit dans son délai. La taille du document rendu pour les relevés réels n'a pas été relevée.

## Rapprochement indexé et compilation reproductible (2026-12-16)

Le rapprochement d'un lot (`reconcilier_toutes`) construit une fois par jour l'index des transactions par compte
normalisé : la passe 1, l'écart le plus proche et les montants illisibles ne parcourent plus que le compte de la
ligne, et la liste des comptes cités est calculée une fois par jour. La recherche des candidats par montant, tous
comptes confondus, reste un parcours du jour pour chaque ligne non rapprochée.

Binaires comparés, tous deux compilés par `scripts/compiler-reproductible.sh` : avant l'index (`f2d9335`,
SHA-256 `852167d4…709a`) et après (`cf4fdf6`, `293b8e59…0446`). Cas `cible_100k` (97 216 lignes, 4 relevés de
24 800 transactions, 13 888 anomalies), même script `chaine_calibrage.py`, poste de développement.

| Mesure | Avant | Après |
|---|---|---|
| Chaîne entière, `rapprocher` sous enclos (une exécution) | 9 638 ms, 277,8 Mio | 7 017 ms, 277,5 Mio |
| `rapprocher` rejoué sur la même base, trois fois en alternance | 6 070, 6 578, 6 552 ms | 4 704, 5 255, 5 221 ms |
| Pic mémoire du rejeu sous enclos | 222,1 Mio | 223,1 Mio |
| Résultat | 86 304 exacts, 4 960 dans la tolérance, 13 888 anomalies, document 51,3 Mio | identique |

- **Gain du rapprochement : environ 20 %** (médianes 6 552 et 5 221 ms au rejeu), pour 1 Mio de mémoire en plus.
  Le rejeu calcule tout le rapprochement puis le trouve déjà rangé (`deja_enregistre`) : il ne mesure pas
  l'écriture en base.
- **Bruit du poste : de l'ordre de 20 %.** `rapport`, dont le code n'a pas changé, passe de 15,7 à 12,0 s d'une
  exécution de la chaîne à l'autre, et chaque `lire-pdf` varie de 6,5 à 9,2 s. Une mesure isolée ne suffit pas à
  attribuer un écart ; le gain ci-dessus tient sur trois exécutions alternées.
- **Le reste de la chaîne n'a pas changé** : lecteurs (`lire-sygma` 319 Mio sous enclos, `lire-pdf` 265 Mio) et
  restitution (605 Mio) dominent la mémoire, le rapprochement n'est plus l'étape la plus longue.

Compilation reproductible : le commit `cf4fdf6` compilé depuis le dépôt et depuis un worktree, dans deux dossiers
cibles différents, donne deux `recon.exe` au même SHA-256 (`293b8e59efb1cdd0ac57bfe160b18e1de290745f45294b39f7fb929d9a3d0446`).
Environ 6 minutes par compilation en `-j 2` (dépendances comprises, dossier cible neuf). Non vérifié : un autre poste,
une autre version de la chaîne d'outils, le binaire de `cargo build --release` ordinaire (sans le script, chemins non
réécrits).

Chemins inscrits dans le binaire (relecture, point 7, 2026-12-16) : `recon.exe` compilé par le script corrigé (dossiers
absolus, drapeaux par `CARGO_ENCODED_RUSTFLAGS`) vers un dossier cible dont le nom contient une espace, 8 min 48 s en
`-j 2` pendant d'autres tests. Chaînes ASCII et UTF-16 du binaire parcourues : 0 occurrence de `Users\`, de `.cargo`, du
dossier des sources ou du dossier cible ; 249 chaînes sous `/cargo\registry\src\...` (dépendances réécrites), 81 sous
`/rustc/` ; PDB nommé `recon.pdb`, sans dossier ; aucun chemin de `sqlite3.c` ni de son dossier de compilation (le C
compilé par `cc` ne passe pas par `--remap-path-prefix` : il n'en inscrit pas ici, sans que cela soit garanti par
le script). Non vérifié : un `CARGO_HOME` autre que celui par défaut, un autre poste.

Binaire de référence avant fusion (2026-12-16) : le commit `375ded6` compilé par `scripts/compiler-reproductible.sh`
depuis le dépôt (dossier cible `cibleA`) et depuis un worktree (dossier cible `cible B`, avec une espace) donne deux
`recon.exe` au même SHA-256 `fd30731af62bdbb6baab913d27b5035a5f5a955074eb2c0ac13c223a587e6ecc`, celui aussi du
binaire du relevé des chemins ci-dessus. Les commits suivants ne touchent ni le code compilé ni les drapeaux : tests,
script (`unset CDPATH`) et documentation. Non vérifié : un autre poste, un `CARGO_HOME` autre que celui par défaut.
