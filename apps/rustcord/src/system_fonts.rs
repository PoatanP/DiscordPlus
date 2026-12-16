//! Finds a font installed on this PC by its family name, for the font a
//! theme or QuickCSS names (`font-family`, `--font-primary`, `--font-code`).
//!
//! Font files are read for their name tables only (each is mapped, read and
//! unmapped), and only when a theme asks for a font.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One face of a font family: a file, and the face's index in it (`.ttc`
/// collections hold several).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub path: PathBuf,
    pub index: u32,
    pub weight: u16,
    pub italic: bool,
}

/// The installed faces of one family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    /// The name as the theme wrote it.
    pub name: String,
    pub faces: Vec<Face>,
}

impl Family {
    /// The face a browser picks for this weight and style (CSS Fonts' font
    /// matching): the style first, then the nearest weight in the direction
    /// CSS prefers. The family has at least one face.
    pub fn nearest(&self, weight: u16, italic: bool) -> &Face {
        let same_style = self.faces.iter().any(|f| f.italic == italic);
        self.faces.iter().filter(|f| !same_style || f.italic == italic).min_by_key(|f| weight_rank(weight, f.weight)).expect("a family has a face")
    }
}

/// How far a face's weight is from the one asked for, CSS's way: 400–500
/// look up to 500, then down, then above 500; lighter ones look down first;
/// heavier ones look up first.
fn weight_rank(want: u16, have: u16) -> (u8, u16) {
    if (400..=500).contains(&want) {
        if (want..=500).contains(&have) {
            (0, have - want)
        } else if have < want {
            (1, want - have)
        } else {
            (2, have - 500)
        }
    } else if want < 400 {
        if have <= want { (0, want - have) } else { (1, have - want) }
    } else if have >= want {
        (0, have - want)
    } else {
        (1, want - have)
    }
}

/// Which of RustCord's own fonts a generic family or Discord's own font
/// stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Message and UI text: gg sans, a sans-serif.
    Text,
    /// Code: gg mono, a monospace.
    Code,
}

/// Names that mean RustCord's own font.
fn is_default(name: &str, role: Use) -> bool {
    let own = ["gg sans", "gg sans normal", "rrsans", "whitney"];
    let generic: &[&str] = match role {
        Use::Text => &["sans-serif", "system-ui", "ui-sans-serif", "-apple-system", "blinkmacsystemfont", "inherit", "initial", "unset", "revert"],
        Use::Code => &["monospace", "ui-monospace", "gg mono", "gg sans mono", "rrsans mono", "inherit", "initial", "unset", "revert"],
    };
    own.iter().chain(generic).any(|n| n.eq_ignore_ascii_case(name))
}

/// What the other generic families are, as Chrome picks them on each system.
fn generic(name: &str) -> Option<&'static [&'static str]> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "serif" | "ui-serif" => &["Times New Roman", "Times", "Noto Serif", "DejaVu Serif", "Liberation Serif"],
        "monospace" | "ui-monospace" => &["Consolas", "Menlo", "Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"],
        "cursive" => &["Comic Sans MS", "Apple Chancery", "URW Chancery L"],
        "fantasy" => &["Impact", "Papyrus"],
        "sans-serif" | "system-ui" | "ui-sans-serif" => &["Segoe UI", "Helvetica", "Noto Sans", "DejaVu Sans", "Liberation Sans"],
        _ => return None,
    })
}

/// The answer to a theme's font list: the first family on this PC, or
/// RustCord's own font (`None`) when the list reaches a name that means it
/// or names nothing installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Family(Family),
    /// The list asks for RustCord's own font.
    Default,
    /// None of the names is installed.
    Missing,
}

/// Looks fonts up among the PC's; the font folders are read once, at the
/// first name that needs them.
pub struct Lookup {
    dirs: Vec<PathBuf>,
    installed: Option<Vec<Installed>>,
}

impl Lookup {
    pub fn new() -> Self {
        Self::in_dirs(font_dirs())
    }

    fn in_dirs(dirs: Vec<PathBuf>) -> Self {
        Self { dirs, installed: None }
    }

    /// The theme's font list, in its order, as a browser reads it.
    pub fn find(&mut self, names: &[String], role: Use) -> Found {
        if names.is_empty() {
            return Found::Default;
        }
        for name in names {
            if is_default(name, role) {
                return Found::Default;
            }
            let installed = self.installed.get_or_insert_with(|| scan(&self.dirs));
            let candidates: Vec<&str> = match generic(name) {
                Some(list) => list.to_vec(),
                None => vec![name.as_str()],
            };
            for candidate in candidates {
                let faces: Vec<Face> = installed.iter().filter(|f| f.families.iter().any(|n| n.eq_ignore_ascii_case(candidate))).map(|f| f.face.clone()).collect();
                if !faces.is_empty() {
                    return Found::Family(Family { name: candidate.to_string(), faces });
                }
            }
        }
        Found::Missing
    }
}

/// A face and the family names it goes by.
struct Installed {
    face: Face,
    families: Vec<String>,
    /// It has letters to write with (icon fonts don't).
    letters: bool,
}

/// The text fonts on this PC by name, for a picker; None while the first call
/// is still reading them on its own thread.
// ponytail: read once per run (and after `add`), so a font installed
// meanwhile shows after a restart.
pub fn families(ctx: &eframe::egui::Context) -> Option<Arc<Vec<String>>> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let names = family_names(&scan(&font_dirs()));
            *FAMILIES.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(names));
            ctx.request_repaint();
        });
    });
    FAMILIES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

static FAMILIES: Mutex<Option<Arc<Vec<String>>>> = Mutex::new(None);

/// Copies a font file into RustCord's own `fonts` folder, so that it can be
/// used without being installed; its family's name.
pub fn add(file: &Path) -> Result<String, String> {
    let dir = crate::paths::config_dir().ok_or("there's no folder to keep it in")?.join("fonts");
    let name = add_to(&dir, file)?;
    if let Some(names) = FAMILIES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            let names = Arc::make_mut(names);
            names.push(name.clone());
            names.sort_by_key(|n| n.to_ascii_lowercase());
        }
    }
    Ok(name)
}

fn add_to(dir: &Path, file: &Path) -> Result<String, String> {
    let mut faces = Vec::new();
    read_faces(file, &mut faces);
    let name = family_names(&faces).into_iter().next().ok_or("it isn't a text font Discord+ can read")?;
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let copy = dir.join(file.file_name().ok_or("it has no name")?);
    match std::fs::read(&copy) {
        Ok(there) if there == bytes => {}
        Ok(_) => return Err("another font file with this name was added before".into()),
        Err(_) => std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&copy, &bytes)).map_err(|e| e.to_string())?,
    }
    Ok(name)
}

/// One name per family: a face also goes by longer ones ("Segoe UI Semibold")
/// and by names in other languages.
fn family_names(installed: &[Installed]) -> Vec<String> {
    let shortest = |f: &Installed| f.families.iter().filter(|n| n.is_ascii()).min_by_key(|n| n.len()).cloned();
    let mut names: Vec<String> = installed.iter().filter(|f| f.letters).filter_map(shortest).collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Where fonts are installed: for everyone, for this user, and RustCord's
/// own `fonts` folder.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    dirs.extend(crate::paths::config_dir().map(|d| d.join("fonts")));
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    if cfg!(windows) {
        dirs.push(std::env::var_os("SystemRoot").map_or_else(|| "C:\\Windows".into(), PathBuf::from).join("Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft\\Windows\\Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        dirs.extend(["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from));
        dirs.extend(home.map(|h| h.join("Library/Fonts")));
    } else {
        dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        if let Some(h) = home {
            dirs.extend([h.join(".local/share/fonts"), h.join(".fonts")]);
        }
    }
    dirs
}

/// The font files read.
pub const EXTS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

/// Every face in the font files under these folders (and their subfolders,
/// a few levels down).
fn scan(dirs: &[PathBuf]) -> Vec<Installed> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, u8)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if depth < 4 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let ext = path.extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase);
            if ext.is_some_and(|x| EXTS.contains(&x.as_str())) {
                read_faces(&path, &mut out);
            }
        }
    }
    out
}

/// The faces in one font file.
fn read_faces(path: &Path, out: &mut Vec<Installed>) {
    let Ok(file) = std::fs::File::open(path) else { return };
    // SAFETY: the mapping is only read here and dropped before returning; a
    // font file being replaced meanwhile gives a parse error at worst.
    let Ok(map) = (unsafe { memmap2::Mmap::map(&file) }) else { return };
    let count = ttf_parser::fonts_in_collection(&map).unwrap_or(1).min(64);
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(&map, index) else { continue };
        let mut families: Vec<String> = Vec::new();
        for name in face.names() {
            if name.name_id == ttf_parser::name_id::TYPOGRAPHIC_FAMILY || name.name_id == ttf_parser::name_id::FAMILY {
                if let Some(n) = name.to_string() {
                    if !families.iter().any(|f| f.eq_ignore_ascii_case(&n)) {
                        families.push(n);
                    }
                }
            }
        }
        if families.is_empty() {
            continue;
        }
        let letters = face.glyph_index('a').is_some();
        let face = Face { path: path.to_path_buf(), index, weight: face.weight().to_number(), italic: face.is_italic() };
        out.push(Installed { face, families, letters });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(faces: &[(u16, bool)]) -> Family {
        Family { name: "x".into(), faces: faces.iter().map(|&(weight, italic)| Face { path: PathBuf::new(), index: 0, weight, italic }).collect() }
    }

    #[test]
    fn faces_are_matched_as_css_does() {
        let f = family(&[(300, false), (400, false), (700, false), (400, true)]);
        assert_eq!(f.nearest(400, false).weight, 400);
        // 500 looks down before up; 600 looks up first.
        assert_eq!(f.nearest(500, false).weight, 400);
        assert_eq!(f.nearest(600, false).weight, 700);
        assert_eq!(f.nearest(900, false).weight, 700);
        assert_eq!(f.nearest(200, false).weight, 300);
        // Italic wins over weight; without an italic, the upright face.
        assert!(f.nearest(700, true).italic);
        assert!(!family(&[(400, false)]).nearest(400, true).italic);
    }

    #[test]
    fn rustcords_own_font_and_generics() {
        // (No font folders: nothing is installed.)
        let mut fonts = Lookup::in_dirs(Vec::new());
        let mut find = |list: &[&str], role| fonts.find(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>(), role);
        assert_eq!(find(&[], Use::Text), Found::Default);
        assert_eq!(find(&["gg sans", "Arial"], Use::Text), Found::Default);
        assert_eq!(find(&["Not A Font", "sans-serif"], Use::Text), Found::Default);
        assert_eq!(find(&["Not A Font"], Use::Text), Found::Missing);
        // A monospace is the default for code, not for text.
        assert_eq!(find(&["monospace"], Use::Code), Found::Default);
        assert_eq!(find(&["monospace"], Use::Text), Found::Missing);
    }

    #[cfg(windows)]
    #[test]
    fn the_picker_lists_text_fonts_once() {
        let names = family_names(&scan(&font_dirs()));
        let count = |name: &str| names.iter().filter(|n| n.eq_ignore_ascii_case(name)).count();
        assert_eq!((count("Arial"), count("Segoe UI"), count("Segoe MDL2 Assets")), (1, 1, 0));
    }

    #[test]
    fn a_font_file_is_added_once_and_never_over_another() {
        let root = std::env::temp_dir().join(format!("rustcord-add-font-{}", std::process::id()));
        let (from, fonts) = (root.join("from"), root.join("fonts"));
        std::fs::create_dir_all(&from).unwrap();
        let picked = from.join("mine.ttf");
        std::fs::write(&picked, include_bytes!("../fonts/dns/dns8-8Bit.ttf")).unwrap();
        let name = add_to(&fonts, &picked).unwrap();
        assert!(matches!(Lookup::in_dirs(vec![fonts.clone()]).find(&[name.clone()], Use::Text), Found::Family(_)));
        // Again, and from the folder itself: still there, still whole.
        assert_eq!(add_to(&fonts, &picked), Ok(name.clone()));
        assert_eq!(add_to(&fonts, &fonts.join("mine.ttf")), Ok(name));
        let other = [include_bytes!("../fonts/dns/dns8-8Bit.ttf").as_slice(), &[0]].concat();
        std::fs::write(&picked, other).unwrap();
        assert!(add_to(&fonts, &picked).is_err());
        std::fs::write(&picked, b"not a font").unwrap();
        assert!(add_to(&fonts, &picked).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn finds_an_installed_family() {
        let mut fonts = Lookup::new();
        let names = vec!["Not A Font".to_string(), "arial".to_string()];
        let Found::Family(arial) = fonts.find(&names, Use::Text) else { panic!("Arial is installed on Windows") };
        assert_eq!(arial.name, "arial");
        let regular = arial.nearest(400, false);
        assert_eq!((regular.weight, regular.italic), (400, false));
        assert!(regular.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("arial.ttf")), "{:?}", regular.path);
        let bold_italic = arial.nearest(700, true);
        assert_eq!((bold_italic.weight, bold_italic.italic), (700, true));
        // Generic families map to the system's font.
        let Found::Family(serif) = fonts.find(&["serif".to_string()], Use::Text) else { panic!("Times New Roman is installed on Windows") };
        assert_eq!(serif.name, "Times New Roman");
    }
}
