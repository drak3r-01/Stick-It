<h1>
<picture>
<source media="(prefers-color-scheme: dark)" srcset="assets/logo/svg/logo-dark.svg">
<img src="assets/logo/svg/logo.svg" width="320" alt="Stick-It">
</picture>
</h1>

Desktop sticky notes for Windows and Linux, with live markdown. The interface is made with **Slint** and drawn by the processor (no GPU needed), the text editor is written from scratch, and everything fits in one executable. The process sleeps while you do nothing: the caret stops blinking after a few seconds and nothing wakes up any more.

## Notes
- **One window per note**, out of the taskbar and of Alt+Tab. On Windows, notes rest **on the desktop**, under the other windows, and stay **visible when the desktop is shown** (Win+D, three-finger swipe, "Show desktop" button). "Keep on top" in the ⋯ menu puts a note above everything.
- **Name of a note**: double-click its header, press F2, or use ⋯ › Rename. Without a name, the first line is the title.
- **Folded corner**: pull it to resize the note.
- **Tasks**: the header shows how many are done, with a ring that fills up.
- **Quiet header**: the buttons (task list, format, new note, ⋯, hide) only appear under the pointer or while the note is active, with tooltips and shortcuts.
- **Live markdown**, in the manner of Obsidian: the markers are hidden, except on the lines being edited. `# titles`, `**bold**`, `*italic*`, `++underline++`, `~~strikethrough~~`, `==highlight==`, `` `code` ``, ```` ``` ```` blocks, bullets, numbers and nested lists, `- [ ]` tasks (click to check), `>` quotes, `---`, `[text](url)` links and bare addresses (click to open).
- **Format bar** above the selection, and a right-click menu with everything: format, paragraphs, color, text size, name.
- **Color emojis** (Noto Color Emoji, Unicode 18): sequences, flags and skin tones count as one character.
- **Print** (⋯ › Print…, Ctrl+P, or the menu of a card in the list): makes a PDF that looks like the note, in its real size on an A4 page, and opens it in your PDF reader. All the text is there, on several pages if needed.
- **Colors**: six pastels, "system" (light or dark, following the theme of the desktop) and any custom color. The caret, the selection and the boxes take the hue of the note.

## Editor
- Selection with the mouse (word, line, automatic scrolling) and the keyboard; movements follow the displayed rows; smart Home.
- Alt+↑ / Alt+↓ move the selected lines, with Shift they duplicate them.
- Undo and redo by word; pasting an address over a selection makes a link; typing `*`, `` ` ``, `"` or `(` over a selection surrounds it.
- Enter continues a list, or leaves it on an empty item; numbers are renumbered; Tab and Shift+Tab indent; `[]` then a space makes a task.
- Without a selection, copy and cut take the whole line.
- Input methods, dead keys and screen readers are supported.

| Shortcut | Action |
|---|---|
| Ctrl+B / I / U | bold, italic, underline |
| Ctrl+Shift+X / Ctrl+Shift+H / Ctrl+E | strikethrough, highlight, code |
| Ctrl+K | link |
| Ctrl+1 / 2 / 3 / 0 | title, heading, small heading, normal text |
| Ctrl+Shift+L / 8 / 7 / . | tasks, bullets, numbers, quote |
| Ctrl+Enter | check or uncheck |
| Ctrl+= / Ctrl+- | text size |
| Ctrl+N / Ctrl+W | new note, hide the note |
| Ctrl+F | search all the notes |
| Ctrl+P | print the note |
| F2 | rename the note |
| Alt+↑ / Alt+↓ | move lines (with Shift: duplicate) |

## Application
- **Notes window**: every note as a miniature, search, show or hide, rename, colors, and the trash with "Restore" and "Empty trash". It follows the light or dark theme, and works with the keyboard: arrows, Enter to open, F2 to rename, Delete.
- **A note moved to the trash by mistake** comes back with "Undo", in the message that takes its place.
- **Notification icon**: its menu creates a note, shows them all, opens the list and starts Stick-It with the session. On Linux it needs a desktop that shows such icons (KDE, XFCE, Cinnamon, MATE, Ubuntu; GNOME with the AppIndicator extension); without it, the application stops when its last window is closed.
- **One instance**: starting Stick-It again brings the notes to the front and opens the list. Hidden notes stay hidden.

## Files
Each note is a `.md` file with a small header (name, color, text size) in `Documents/Stick-It`, or in the folder chosen at the bottom of the notes window (on Linux, with `kdialog` or `zenity`). The environment variable `STICKIT_DIR` replaces it. A `.md` file dropped there becomes a note. Files are written atomically and in the background, so that typing never waits for the disk. Deleted notes go to the `.trash` subfolder until you empty the trash.

What Stick-It never does to your files:
- It only writes, moves or deletes notes (`.md` files) in the notes folder. Whatever else is there stays untouched.
- It never overwrites a change that it has not read, even one made by another program a moment before.
- If the folder disappears (unplugged drive, paused synchronization), nothing is taken for deleted and the folder is not created again somewhere else.
- What you type is saved within a second, when you leave the note, when the session ends, and after a crash. A crash leaves a report, `crash.txt`, in the local application data; it is not sent anywhere.

### The same notes on several computers
Choose a folder synchronized by OneDrive, Google Drive, Dropbox, Nextcloud or Syncthing on each computer. No account and no server are needed.
- Changes made elsewhere appear in the open notes within seconds.
- When a note is edited on two computers at the same time, both changes are combined line by line. If the same line was changed twice, the other version is kept in a separate note: nothing is lost.
- The copies that sync services create when they hesitate (`note (Ann's conflicted copy)`, `note-DESKTOP-1A2B3C`…) are merged the same way, then moved to the trash.
- The position, the size and the visibility of each window belong to each computer. They are stored in its local application data, not in the shared folder.

## Install
Download the archive of the last [release](https://github.com/drak3r-01/stick-it/releases).
- **Windows**: run `stick-it.exe`, there is nothing to install.
- **Linux** (glibc 2.39 or later, X11 or XWayland): run `stick-it`. To find it in the menu of the applications, copy `stick-it` to `~/.local/bin`, `stick-it.desktop` to `~/.local/share/applications` and `stick-it.png` to `~/.local/share/icons/hicolor/256x256/apps`.

## Build
```
cargo build --release      # target/release/stick-it
cargo test --release
STICKIT_RANDOM_TESTS=200 cargo test --release random   # many more random texts and actions
```
On Debian or Ubuntu, building needs `libfontconfig1-dev`. Under Wayland, Stick-It runs through XWayland, because Wayland does not let a window choose its place.

| Folder | Content |
|---|---|
| `src/app` | the application: windows, menu, list, synchronization |
| `src/note` | one note: display, keyboard and mouse, clipboard, printing |
| `src/editor` | the text being edited, markdown, formatting commands |
| `src/text` | text engine: fonts, line layout, drawing |
| `src/storage` | files, merge, state of this computer |
| `src/platform` | what depends on the operating system |
| `ui` | the interface, in Slint |
| `bench` | real use on Windows and Linux, with measurements and screenshots |

Three GitHub workflows: `ci` (format, lints, tests and build on Linux and Windows, then `bench/linux.sh` uses the application on a virtual screen), `bench` (memory, processor time, window order and screenshots on Windows) and `release` (a `v*` tag publishes the Windows and Linux archives).

Embedded fonts: Inter and JetBrains Mono (OFL license), prepared by `tools/subset_fonts.py`. Emojis: [Noto Color Emoji](https://github.com/googlefonts/noto-emoji), © Google (licenses in `assets/emoji`), packed by `tools/pack_emoji.py`. Logo: `assets/logo`.
