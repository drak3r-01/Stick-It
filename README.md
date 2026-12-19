# Stick-It

<img src="assets/logo/png/icon-128.png" width="96" alt="logo">

Post-it de bureau pour Windows, avec markdown en direct. Interface **Slint** en rendu logiciel (aucun GPU), éditeur de texte écrit sur mesure, un seul `.exe`. Le processus dort tant qu'on ne fait rien : le curseur arrête de clignoter après quelques secondes, plus aucun réveil.

## Notes
- **Une fenêtre par note** : coins arrondis, ombre et liseré de Windows 11, absente de la barre des tâches et d'Alt+Tab, posée **sur le bureau** (sous les autres fenêtres) mais **toujours visible quand on affiche le bureau** (Win+D, geste à trois doigts, bouton « Afficher le bureau ») et au survol de ce bouton (Aero Peek). « Garder au premier plan » dans le menu ⋯ (un point de couleur le signale dans le bandeau).
- **Nom de la note** : double-clic sur le bandeau, F2 ou ⋯ › Renommer. Il s'affiche en haut de la note et dans la fenêtre « Notes » ; sans nom, le titre est la première ligne.
- **Bandeau discret** : les boutons (liste de tâches, format, nouvelle note, ⋯, fermer) n'apparaissent qu'au survol ou quand la note est active, avec infobulles et raccourcis.
- **Markdown en direct** façon Obsidian : les marqueurs sont masqués, visibles seulement sur les lignes en cours d'édition. `# titres`, `**gras**`, `*italique*`, `++souligné++`, `~~barré~~`, `==surligné==`, `` `code` ``, blocs ```` ``` ````, listes à puces, numérotées et imbriquées, `- [ ]` cases à cocher (clic pour cocher), `>` citations, `---`, liens `[texte](url)` et adresses nues (clic pour ouvrir).
- **Barre de format contextuelle** au-dessus de la sélection ; menu du clic droit personnalisé (couleur, taille, format, paragraphes, premier plan, nom), ouvert aussi par « Aa » et ⋯.
- **Emojis en couleur** (Noto Color Emoji 2D, Unicode 18) : séquences, drapeaux et teintes de peau comptent pour un seul caractère (curseur, suppression, sélection). Les autres symboles et les écritures asiatiques passent par les polices de Windows.
- **Couleurs** : six pastels, « Système » (clair ou très foncé selon le thème de Windows, il suit le changement en direct) et une couleur personnalisée (sélecteur teinte/saturation + code hexadécimal). Le gestionnaire a aussi son clic droit (couleur, renommer sur place, premier plan, masquer, corbeille). Le curseur, la sélection et les cases prennent la teinte de la note.

## Éditeur
Écrit pour Stick-It (`src/editor.rs`, `src/text.rs`, `src/note.rs`) :
- sélection à la souris (clic, double-clic mot, triple-clic ligne, Maj+clic, glisser avec défilement automatique) et au clavier ;
- déplacements par ligne affichée (retour à la ligne automatique), Début intelligent (après la puce, puis début de ligne) ;
- Alt+↑ / Alt+↓ déplacent les lignes sélectionnées, Alt+Maj+↑ / ↓ les dupliquent (comme VS Code) ;
- annuler / rétablir regroupés par mot, presse-papiers, collage d'une adresse sur une sélection = lien ;
- Entrée prolonge les listes (ou en sort sur un élément vide), Tab / Maj+Tab indentent, « [] » + espace crée une case ;
- méthode de saisie (IME) et touches mortes, lecteurs d'écran (rôle et contenu accessibles).

Mise en page ligne par ligne avec cache, rendu des seules lignes visibles, glyphes rastérisés une fois : moins d'une milliseconde par frappe sur une note de 300 lignes.

| Raccourci | Action |
|---|---|
| Ctrl+B / I / U | gras, italique, souligné |
| Ctrl+Maj+X / Ctrl+Maj+H / Ctrl+E | barré, surligné, code |
| Ctrl+K | lien |
| Ctrl+1 / 2 / 3 / 0 | titre, sous-titre, intertitre, texte |
| Ctrl+Maj+L / 8 / 7 / . | tâches, puces, numéros, citation |
| Ctrl+Entrée | cocher / décocher |
| Ctrl+= / Ctrl+- | taille du texte |
| Ctrl+N / Ctrl+W | nouvelle note, fermer la note |
| F2 | renommer la note |
| Alt+↑ / Alt+↓ | déplacer les lignes (Alt+Maj : dupliquer) |

## Application
- **Icône de notification** : clic : toutes les notes ; menu : nouvelle note, afficher toutes les notes, quitter. Une seule instance : relancer l'exécutable affiche la fenêtre des notes.
- **Fenêtre « Notes »** : recherche, afficher / masquer, corbeille avec « Annuler », dossier des notes modifiable (les notes sont déplacées). Suit le thème clair ou sombre de Windows.
- **Stockage** : un fichier `.md` par note (petit en-tête pour couleur, position, taille) dans `Documents\Stick-It` ; écriture atomique, faite en arrière-plan pour ne jamais ralentir la frappe. Un `.md` déposé dans le dossier devient une note. La corbeille est le sous-dossier `.corbeille\`.

## Construire
```
cargo build --release      # target\release\stick-it.exe
cargo test                 # moteur markdown, éditeur, stockage (tout OS)
```
Le workflow `bench` (GitHub Actions, Windows) construit, teste, mesure RAM et CPU et capture l'écran à chaque étape. Un tag `v*` publie le zip Windows.

Logo : `assets/logo`. Polices intégrées : Inter et JetBrains Mono (licence OFL). Emojis : [Noto Color Emoji](https://github.com/googlefonts/noto-emoji) 2D, Unicode 18, © Google (licences dans `assets/emoji`), réencodés par `tools/pack_emoji.py`.
