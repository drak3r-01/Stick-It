# Stick-It

<img src="assets/logo/png/icon-128.png" width="96" alt="logo">

Post-it de bureau ultra légers, écrits en Rust (egui/glow, ~6 Mo, aucune dépendance runtime lourde).

- **Une fenêtre par note**, sans bordure, déplaçable (barre du haut) et redimensionnable (coin bas-droit), absente de la barre des tâches et posée sur le bureau (option « Toujours au premier plan » dans le menu ≡).
- **Arrière-plan** : icône dans la zone de notification (Windows) — clic gauche : fenêtre principale, clic droit : menu. On peut fermer la fenêtre principale sans fermer les notes ; « Quitter » est dans le menu de l'icône.
- **Markdown en direct** : `# titre`, `**gras**`, `*italique*`, `++souligné++`, `~~barré~~`, `==surligné==`, `` `code` ``, listes, `- [ ]` cases, `>` citations. Les marqueurs sont masqués et réapparaissent sur la ligne en cours d'édition ; cases à cocher cliquables, Entrée prolonge les listes.
- **Raccourcis** : Ctrl+B / I / U / H (gras, italique, souligné, surligné) + barre d'outils.
- **Personnalisation** par note (menu ≡) : couleur (palette ou sélecteur libre), taille du texte, toujours au premier plan.
- **Stockage** : un fichier `.md` par note (front matter simple pour couleur/position/taille) dans `Documents/Stick-It` par défaut. Le dossier se change dans la fenêtre principale ; les notes y sont déplacées. Un `.md` déposé dans le dossier apparaît comme note. Supprimer une note la déplace dans `.corbeille/`.

```
cargo run --release
```
Logo : `assets/logo` (kit complet) — icône des fenêtres, de la zone de notification et de l'exécutable Windows (`app.ico`).

Linux : nécessite X11 ou Wayland (libxkbcommon). Windows/macOS : `cargo build --release`.
