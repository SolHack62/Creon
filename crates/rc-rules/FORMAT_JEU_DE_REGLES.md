# Format d'un jeu de règles de sévérité (TOML)

Fichier lu par `rc_rules::lire_regles`. Exemple complet : [regles/severity_rules.toml](regles/severity_rules.toml).
Un fichier qui ne respecte pas ce format est refusé et le traitement n'a pas lieu ; il n'y a jamais de repli sur
des valeurs par défaut.

## Clés

| Clé | Type | Règle |
|---|---|---|
| `version` | entier | >= 1. Toute modification du fichier impose une nouvelle version |
| `levels` | liste | Exactement `["MINOR", "MAJOR", "CRITICAL"]` |
| `age_critical_days` | entier | >= 0 |
| `parameters.tolerance_r1` | montant | Tolérance du rapprochement R1, en XAF |
| `currency_thresholds.XAF.minor_max_gap` | montant | Strictement inférieur à `critical_min_gap` |
| `currency_thresholds.XAF.critical_min_gap` | montant | |
| `rules` | liste de tables | Non vide ; la première règle applicable l'emporte |

Chaque règle : `id` (texte non vide, unique), `severity` (un des niveaux), et une table `when` facultative.

| Condition de `when` | Valeur |
|---|---|
| `type_in` | Liste non vide de types d'anomalie |
| `age_days_gt` | `"age_critical_days"` ou un entier >= 0 |
| `abs_gap_gte`, `abs_gap_lte`, `abs_gap_gt`, `abs_gap_lt` | `"minor_max_gap"`, `"critical_min_gap"` ou un montant |

Toute autre condition est refusée.

## Écriture des montants

Un montant est positif ou nul et s'écrit de l'une de ces deux façons :

- un texte décimal simple entre guillemets : `"10"`, `"100000"`, `"0.5"` ;
- un entier TOML : `100000`.

Sont refusés : un nombre à virgule flottante (`100000.5` sans guillemets), un booléen, la notation à exposant
(`"1e5"`), les tirets bas (`"1_000"`), un séparateur de milliers, un montant négatif.

## Règles verrouillées

- `S1_BLOCKING_TYPE` puis `S2_AGE` ouvrent la liste, dans cet ordre, toutes deux `CRITICAL`.
- S1 porte sur `type_in` seul et couvre au moins : `PDF_MANQUANT`, `NON_RECONCILIE`, `SVT_INCONNU`, `SVT_INACTIF`,
  `SVT_INCOMPLET`, `ERREUR_STATUS`, `ERREUR_GENERATION`, `MONTANT_ILLISIBLE`, `PDF_IMAGE`. Un jeu dont S1 ne
  couvre pas toute cette liste est refusé.
- S2 porte sur `age_days_gt = "age_critical_days"` seul.
- La dernière règle est sans condition et `CRITICAL` ; elle seule est sans condition.

## Empreinte et version

L'empreinte est le SHA-256 du fichier, fins de ligne CRLF ramenées à LF : une copie Windows du même fichier garde
la même empreinte. Une version déjà enregistrée avec un autre contenu est refusée.

## Versions du jeu livré

| Version | Date | Contenu |
|---|---|---|
| 2 | 2026-12-12 | Traduction TOML du jeu YAML v1 de la référence Python, règles identiques |
| 3 | 2026-12-12 | `PDF_IMAGE` ajouté aux types bloquants de S1 (relevé PDF image, mixte ou à couche texte invisible, rejeté sans lecture). Type absent de la référence Python |
