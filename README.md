# Stick-It

<img src="assets/logo/png/icon-128.png" width="96" alt="logo">

Post-it de bureau **natifs Windows** (Win32 + RichEdit, Rust). Un seul `.exe` d'environ 400 Ko, aucun GPU, aucune boucle de rendu : le processus dort tant qu'on ne fait rien.

- **Une fenêtre par note**, sans bordure, déplaçable (barre du haut) et redimensionnable (bords et coin), absente de la barre des tâches et de Alt+Tab, posée **sur le bureau** (sous les autres fenêtres ; « Toujours au premier plan » dans le menu ≡ pour l'inverse).
- **Arrière-plan** : icône dans la zone de notification — clic gauche : fenêtre de gestion, clic droit : afficher / nouvelle note / quitter. Fermer la fenêtre de gestion ne ferme pas les notes. Une seule instance.
- **Markdown en direct** façon Obsidian : marqueurs masqués, visibles seulement sur la ligne en édition. `# titre`, `**gras**`, `*italique*`, `++souligné++`, `~~barré~~`, `==surligné==`, `` `code` ``, blocs ```` ``` ````, listes (imbriquées, numérotées), `- [ ]` cases cliquables, `>` citations, `---`, liens `[texte](url)`. Entrée prolonge les listes.
- **Raccourcis** : Ctrl+B / I / U / H + barre d'outils défilante (molette, sans barre visible).
- **Réglages par note** (menu ≡, reste ouvert tant qu'on y travaille) : couleur (palette ou sélecteur libre), taille du texte, premier plan.
- **Stockage** : un fichier `.md` par note (petit front matter pour couleur/position/taille) dans `Documents\Stick-It` par défaut ; dossier modifiable dans « Gérer les notes » (les notes sont déplacées). Un `.md` déposé dans le dossier devient une note. Supprimer une note la déplace dans `.corbeille\`.

## Construire
```
cargo build --release      # Windows ; target\release\stick-it.exe
cargo test                 # moteur markdown et stockage (tout OS)
```
Un tag `v*` lance le workflow GitHub Actions qui publie le zip Windows.

Logo : `assets/logo` (icône de l'exécutable, des fenêtres et de la zone de notification).
