# Stick-It

Post-it de bureau ultra légers, écrits en Rust (egui/glow, ~6 Mo, aucune dépendance runtime lourde).

- **Une fenêtre par note**, sans bordure, déplaçable (barre du haut) et redimensionnable (coin bas-droit).
- **Markdown en direct** : `# titre`, `**gras**`, `*italique*`, `++souligné++`, `~~barré~~`, `==surligné==`, `` `code` ``, listes, `- [ ]` cases, `>` citations. Les marqueurs restent visibles mais atténués.
- **Raccourcis** : Ctrl+B / I / U / H (gras, italique, souligné, surligné) + barre d'outils.
- **Personnalisation** par note (menu ≡) : couleur (palette ou sélecteur libre), taille du texte, toujours au premier plan.
- **Stockage** : un fichier `.md` par note (front matter simple pour couleur/position/taille) dans `Documents/Stick-It` par défaut. Le dossier se change dans la fenêtre principale ; les notes y sont déplacées. Un `.md` déposé dans le dossier apparaît comme note. Supprimer une note la déplace dans `.corbeille/`.

```
cargo run --release
```
Linux : nécessite X11 ou Wayland (libxkbcommon). Windows/macOS : `cargo build --release`.
