# Publication vers un dépôt privé

Le dépôt est préparé en local, sans dépôt distant. Rien n'est poussé automatiquement : l'ajout du dépôt distant et la
première publication sont faits à la main, au moment choisi.

1. Créer, sur l'hébergeur retenu, un dépôt **privé** et **vide** (sans README, sans licence, sans `.gitignore`).
2. Depuis la racine de ce dépôt :

```
git remote add origin <URL du dépôt privé>
git remote -v
git push -u origin main
```

3. Vérifier sur l'hébergeur que le dépôt est bien privé.

Avant chaque publication, contrôler qu'aucun fichier ne porte de chemin du poste, de pièce réelle ni de secret :

```
git grep -nIiE "c:[\\/]users|\b[d-z]:[\\/]|password|secret|api[_-]?key" -- . ":!PUBLICATION.md"
```
