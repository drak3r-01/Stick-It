//! Persistance : une note = un fichier `.md` (front matter simple + texte markdown).
use std::{fs, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

pub struct Note {
    pub id: String,
    pub text: String,
    /// Nom donné à la note (vide : le titre est la première ligne du texte).
    pub title: String,
    pub color: [u8; 3],
    /// Couleur « Système » : papier clair ou sombre selon le thème de Windows (`color` n'est alors pas utilisée).
    pub system: bool,
    pub pos: Option<[f32; 2]>,
    pub size: [f32; 2],
    pub font: f32,
    pub pinned: bool,
    pub open: bool,
}

pub const PALETTE: [[u8; 3]; 6] = [
    [0xFF, 0xF1, 0xA6], [0xFF, 0xC9, 0xDB], [0xBF, 0xE0, 0xFF], [0xC6, 0xEF, 0xC0],
    [0xDD, 0xCB, 0xFF], [0xFF, 0xD7, 0xA8],
];
/// Papier de la couleur « Système » : blanc en thème clair, gris très foncé en thème sombre.
pub const SYSTEM_LIGHT: [u8; 3] = [0xF8, 0xF8, 0xF6];
pub const SYSTEM_DARK: [u8; 3] = [0x1E, 0x1F, 0x24];

impl Note {
    pub fn new(text: &str, color: [u8; 3], pos: Option<[f32; 2]>) -> Self {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        Note { id: format!("note-{ms}"), text: text.into(), title: String::new(), color, system: false, pos, size: [300.0, 320.0],
               font: 16.0, pinned: false, open: true }
    }

    /// Couleur du papier ; `os_dark` : le thème de Windows est sombre.
    pub fn paper(&self, os_dark: bool) -> [u8; 3] {
        match (self.system, os_dark) { (false, _) => self.color, (true, false) => SYSTEM_LIGHT, (true, true) => SYSTEM_DARK }
    }

    /// Lignes de texte sans les marqueurs markdown les plus courants.
    fn plain_lines(&self) -> impl Iterator<Item = String> + '_ {
        self.text.lines().map(|l| {
            let l = l.trim_start_matches(['#', '>', '-', '*', '+', ' ', '\t']);
            let l = l.strip_prefix("[ ] ").or_else(|| l.strip_prefix("[x] ")).unwrap_or(l);
            l.replace(['*', '=', '~', '`'], "").replace("++", "").trim().to_string()
        }).filter(|l| !l.is_empty() && !l.starts_with("``"))
    }

    /// Le nom de la note, sinon sa première ligne.
    pub fn title(&self) -> String {
        if !self.title.is_empty() { return self.title.clone(); }
        self.plain_lines().next().map_or("Note vide".into(), |l| l.chars().take(60).collect())
    }

    /// Aperçu : la ligne qui suit le titre (la première ligne si la note a un nom).
    pub fn preview(&self) -> String {
        let skip = usize::from(self.title.is_empty());
        self.plain_lines().nth(skip).map_or(String::new(), |l| l.chars().take(80).collect())
    }

    /// Nom saisi par l'utilisateur : sur une seule ligne, sans espaces superflus, 60 caractères au plus.
    pub fn clean_title(t: &str) -> String {
        t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
    }

    fn serialize(&self) -> String {
        let [r, g, b] = self.color;
        let color = if self.system { "system".to_string() } else { format!("#{r:02X}{g:02X}{b:02X}") };
        let pos = self.pos.map_or(String::new(), |p| format!("pos: {:.0},{:.0}\n", p[0], p[1]));
        let title = if self.title.is_empty() { String::new() } else { format!("title: {}\n", self.title) };
        format!("---\n{title}color: {color}\n{pos}size: {:.0},{:.0}\nfont: {}\npinned: {}\nopen: {}\n---\n{}",
            self.size[0], self.size[1], self.font, self.pinned, self.open, self.text)
    }

    fn parse(id: String, raw: &str) -> Self {
        let raw: &str = &raw.replace("\r\n", "\n"); // fichiers édités avec le Bloc-notes
        let mut n = Note::new("", PALETTE[0], None);
        n.id = id;
        let (head, body) = match raw.strip_prefix("---\n").and_then(|r| r.split_once("\n---\n")) {
            Some((h, b)) => (h, b),
            None => ("", raw), // fichier .md ordinaire : tout est du texte
        };
        n.text = body.to_string();
        for line in head.lines() {
            let Some((k, v)) = line.split_once(':') else { continue };
            let v = v.trim();
            // Valeurs finies et raisonnables : un fichier modifié à la main (ou malveillant) ne doit pas réclamer une fenêtre
            // de plusieurs gigaoctets ni une position NaN.
            let pair = |s: &str, lo: f32, hi: f32| s.split_once(',').and_then(|(a, b)| {
                let p: [f32; 2] = [a.trim().parse().ok()?, b.trim().parse().ok()?];
                p.iter().all(|v| v.is_finite()).then(|| p.map(|v| v.clamp(lo, hi)))
            });
            match k.trim() {
                "title" => n.title = Note::clean_title(v),
                "color" if v == "system" => n.system = true,
                // Anciens gris clair et graphite : fusionnés dans la couleur « Système ».
                "color" => if let Some(c) = parse_hex(v) { if c == [0xE8; 3] || c == [0x33, 0x36, 0x3F] { n.system = true } else { n.color = c } },
                "pos" => n.pos = pair(v, -100_000.0, 100_000.0),
                "size" => if let Some(s) = pair(v, 140.0, 8000.0) { n.size = s },
                "font" => if let Ok(f) = v.parse::<f32>() { if f.is_finite() { n.font = f.clamp(9.0, 48.0) } },
                "pinned" => n.pinned = v == "true",
                "open" => n.open = v != "false",
                _ => {}
            }
        }
        n
    }

    /// Enregistre tout de suite (attend les écritures en arrière-plan déjà demandées, pour garder l'ordre).
    pub fn save(&mut self, dir: &Path) -> std::io::Result<()> {
        flush();
        write_atomic(dir, &self.id, &self.serialize())
    }

    /// Enregistre en arrière-plan : le disque (antivirus, partage réseau) ne ralentit jamais la saisie.
    pub fn save_later(&self, dir: &Path) {
        let job = Job::Write(dir.to_path_buf(), self.id.clone(), self.serialize());
        if worker().send(job).is_err() { let _ = write_atomic(dir, &self.id, &self.serialize()); }
    }

    /// Déplace la note dans `.corbeille` plutôt que de la détruire.
    pub fn trash(&self, dir: &Path) -> std::io::Result<()> {
        let t = dir.join(".corbeille");
        fs::create_dir_all(&t)?;
        fs::rename(dir.join(format!("{}.md", self.id)), t.join(format!("{}.md", self.id)))
    }

    /// Sort la note de la corbeille.
    pub fn untrash(&self, dir: &Path) -> std::io::Result<()> {
        fs::rename(dir.join(".corbeille").join(format!("{}.md", self.id)), dir.join(format!("{}.md", self.id)))
    }
}

/// Écriture atomique : un arrêt brutal ne laisse jamais une note à moitié écrite.
fn write_atomic(dir: &Path, id: &str, data: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{id}.md.tmp"));
    {
        use std::io::Write;
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data.as_bytes())?;
        // Données sur le disque avant le renommage : après une coupure de courant, l'ancienne version ou la nouvelle, jamais un fichier vide.
        f.sync_all()?;
    }
    fs::rename(&tmp, dir.join(format!("{id}.md")))
}

enum Job { Write(PathBuf, String, String), Flush(std::sync::mpsc::Sender<()>) }

/// Fil d'écriture : traite les demandes dans l'ordre, une note à la fois.
fn worker() -> &'static std::sync::mpsc::Sender<Job> {
    static W: std::sync::OnceLock<std::sync::mpsc::Sender<Job>> = std::sync::OnceLock::new();
    W.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::spawn(move || for job in rx {
            match job {
                Job::Write(dir, id, data) => { let _ = write_atomic(&dir, &id, &data); }
                Job::Flush(done) => { let _ = done.send(()); }
            }
        });
        tx
    })
}

/// Attend que les écritures en arrière-plan soient terminées (avant de quitter, déplacer ou supprimer).
pub fn flush() {
    let (tx, rx) = std::sync::mpsc::channel();
    if worker().send(Job::Flush(tx)).is_ok() { let _ = rx.recv(); }
}

pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#').unwrap_or(s);
    let v = u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 6)?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

const MAX_NOTE_BYTES: u64 = 16 << 20;

pub fn load_dir(dir: &Path) -> Vec<Note> {
    let mut notes: Vec<Note> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        // Pas un texte de note : un fichier énorme déposé dans le dossier ne doit pas épuiser la mémoire.
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file() && m.len() <= MAX_NOTE_BYTES))
        .filter_map(|e| {
            let id = e.path().file_stem()?.to_string_lossy().into_owned();
            Some(Note::parse(id, &fs::read_to_string(e.path()).ok()?))
        }).collect();
    notes.sort_by(|a, b| a.id.cmp(&b.id));
    notes
}

// --- Réglages : un simple fichier texte contenant le dossier des notes ---
fn config_file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("stick-it").join("dossier.txt")
}

pub fn default_dir() -> PathBuf {
    dirs::document_dir().or_else(|| dirs::home_dir().map(|h| h.join("Documents"))).unwrap_or_else(|| PathBuf::from(".")).join("Stick-It")
}

pub fn notes_dir() -> PathBuf {
    // Variable d'environnement : démonstrations et bancs d'essai.
    if let Some(d) = std::env::var_os("STICKIT_DIR") { return PathBuf::from(d); }
    fs::read_to_string(config_file()).ok().map(|s| PathBuf::from(s.trim())).filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(default_dir)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn set_notes_dir(p: &Path) -> std::io::Result<()> {
    let f = config_file();
    fs::create_dir_all(f.parent().unwrap())?;
    fs::write(f, p.to_string_lossy().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hostile_geometry_is_clamped() {
        let n = Note::parse("x".into(), "---\nsize: 1e30,NaN\npos: inf,5\nfont: NaN\n---\nt");
        assert_eq!((n.size, n.pos, n.font), (Note::new("", PALETTE[0], None).size, None, Note::new("", PALETTE[0], None).font));
        let n = Note::parse("x".into(), "---\nsize: 99999,1\npos: -1e9,20\n---\nt");
        assert_eq!((n.size, n.pos), ([8000.0, 140.0], Some([-100_000.0, 20.0])));
    }

    #[test]
    fn crlf() {
        let n = Note::parse("x".into(), "---\r\ncolor: #FFC9DB\r\nsize: 300,200\r\n---\r\nsalut\r\nbis");
        assert_eq!((n.color, n.text.as_str()), ([0xFF, 0xC9, 0xDB], "salut\nbis"));
    }

    #[test]
    fn roundtrip() {
        let mut n = Note::new("# Salut\n**gras**\n---\nfin", [1, 2, 3], Some([10.0, 20.0]));
        n.pinned = true;
        let m = Note::parse("x".into(), &n.serialize());
        assert_eq!((m.text.as_str(), m.color, m.pos, m.pinned), (n.text.as_str(), [1, 2, 3], Some([10.0, 20.0]), true));
    }
    #[test]
    fn system_color() {
        let mut n = Note::new("x", [1, 2, 3], None);
        n.system = true;
        let m = Note::parse("x".into(), &n.serialize());
        assert!(m.system);
        assert_eq!((m.paper(false), m.paper(true)), (SYSTEM_LIGHT, SYSTEM_DARK));
        // Anciens gris et graphite : devenus « Système » ; une autre couleur reste telle quelle.
        assert!(Note::parse("x".into(), "---\ncolor: #E8E8E8\n---\n").system);
        assert!(Note::parse("x".into(), "---\ncolor: #33363F\n---\n").system);
        let c = Note::parse("x".into(), "---\ncolor: #123456\n---\n");
        assert_eq!((c.system, c.paper(true)), (false, [0x12, 0x34, 0x56]));
    }

    #[test]
    fn title_and_preview() {
        let n = Note::new("# Courses\n\n- [ ] **Pain** frais\n", [0; 3], None);
        assert_eq!((n.title().as_str(), n.preview().as_str()), ("Courses", "Pain frais"));
        assert_eq!(Note::new("", [0; 3], None).title(), "Note vide");
    }

    #[test]
    fn custom_title_roundtrip() {
        let mut n = Note::new("# Courses\nlait", [1, 2, 3], None);
        n.title = Note::clean_title("  Mon\tnom : spécial \n ");
        let m = Note::parse("x".into(), &n.serialize());
        assert_eq!((m.title.as_str(), m.title().as_str(), m.preview().as_str()), ("Mon nom : spécial", "Mon nom : spécial", "Courses"));
        assert_eq!(Note::parse("x".into(), "---\ncolor: #FFFFFF\n---\nsalut").title, "");
    }

    #[test]
    fn background_save_keeps_order() {
        let dir = std::env::temp_dir().join(format!("stickit-test-{}", std::process::id()));
        let mut n = Note::new("un", [1, 2, 3], None);
        n.save_later(&dir);
        n.text = "deux".into();
        n.save_later(&dir);
        n.text = "trois".into();
        n.save(&dir).unwrap();
        assert!(fs::read_to_string(dir.join(format!("{}.md", n.id))).unwrap().ends_with("trois"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_md() {
        assert_eq!(Note::parse("x".into(), "juste du texte").text, "juste du texte");
    }
}
