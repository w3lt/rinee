//! The font family a PDF's front matter names, found for rinpdf (which
//! finds no fonts itself): in the `fonts` folder beside the document, then
//! among the fonts installed on this computer.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use rinee_core::pdf::Family;

use crate::beneath::{Dir, Kind};

/// The faces of `family` in `root`'s `fonts` folder, if any are there;
/// otherwise those installed.
pub fn find(root: &Path, family: &str) -> Option<Family> {
    if let Some(found) = Family::find(family, read(own_fonts(root))) {
        return Some(found);
    }
    // Files named for the family first, which spares reading all the rest
    // unless the family is incomplete without them.
    let key = squash(family);
    let (named, rest): (Vec<Font>, Vec<Font>) = installed_dirs()
        .iter()
        .flat_map(|dir| font_files(dir))
        .partition(|f| f.rel.file_stem().is_some_and(|s| squash(&s.to_string_lossy()).contains(&key)));
    let found = Family::find(family, read(named.clone()));
    let complete = found.as_ref().is_some_and(|f| f.bold.is_some() && f.italic.is_some() && f.bold_italic.is_some());
    if complete { found } else { Family::find(family, read(named.into_iter().chain(rest))).or(found) }
}

/// As [`find`], remembered for the editor, which asks for each formula it
/// shows: a family that isn't found costs a read of every installed font.
/// One added later is found once rinee starts again.
pub fn remembered(root: &Path, family: &str) -> Option<Family> {
    type Found = HashMap<(PathBuf, String), Option<Family>>;
    static FOUND: LazyLock<Mutex<Found>> = LazyLock::new(Mutex::default);
    // Held while looking, so the formulas waiting for a family wait for one
    // look.
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    found.entry((root.to_path_buf(), family.to_owned())).or_insert_with(|| find(root, family)).clone()
}

/// A name's letters and digits, lowercase, for comparing it with a file's.
fn squash(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// The most bytes of a font read: more than the largest installed, Apple
/// Color Emoji at 190 MB.
const MAX_FONT_BYTES: u64 = 256 << 20;

/// A font file found, read only once it is needed: the folder it was found
/// under, its path from there, and whether a link as its last part may be
/// followed.
#[derive(Clone)]
struct Font {
    under: Rc<(PathBuf, Dir)>,
    rel: PathBuf,
    follow: bool,
}

/// The fonts `fonts`, read one at a time as they are needed, each opened
/// from the folder it was found under, never by its path: only files, so a
/// font that is a device such as /dev/zero, or a FIFO, is neither read
/// without end nor waited on, and none larger than [`MAX_FONT_BYTES`].
fn read(fonts: impl IntoIterator<Item = Font>) -> impl Iterator<Item = Arc<Vec<u8>>> {
    fonts.into_iter().filter_map(|font| {
        let file = font.under.1.walked_file(&font.rel, font.follow).ok()?;
        crate::files::read_at_most(file, MAX_FONT_BYTES).ok().flatten().map(Arc::new)
    })
}

/// The fonts in `root`'s `fonts` folder, as [`font_files`] finds them but
/// with no link followed, the folder's own included: a document's folder
/// lends only fonts it holds, as one link could lead anywhere, and many to
/// one large font would have it read again and again.
fn own_fonts(root: &Path) -> Vec<Font> {
    match Dir::open(root).and_then(|r| r.dir("fonts".as_ref())) {
        Ok(fonts) => walk(root.join("fonts"), fonts, false),
        Err(_) => Vec::new(),
    }
}

/// The TrueType and OpenType fonts and collections in `dir` and the
/// folders in it, in order. Links to fonts are kept, as macOS installs
/// some, but no linked folder is walked: a few links to a folder holding
/// them would have the walk read it more times than it could.
fn font_files(dir: &Path) -> Vec<Font> {
    Dir::open(dir).map(|d| walk(dir.to_path_buf(), d, true)).unwrap_or_default()
}

/// The fonts in `dir`, at `path`, and the folders in it, six deep at most,
/// in the order of their paths; links to fonts only if `links`.
fn walk(path: PathBuf, dir: Dir, links: bool) -> Vec<Font> {
    let mut found = Vec::new();
    dir.walk(6, &mut |folder, _, listed| {
        let mut folders = Vec::new();
        for (name, kind) in listed {
            let font = Path::new(&name)
                .extension()
                .is_some_and(|e| matches!(e.to_ascii_lowercase().to_str(), Some("ttf" | "otf" | "ttc" | "otc")));
            match kind {
                Kind::Dir => folders.push(name),
                Kind::File if font => found.push(folder.join(name)),
                Kind::Link if font && links => found.push(folder.join(name)),
                _ => {}
            }
        }
        ControlFlow::Continue(folders)
    });
    // In the order of their paths, as a walk into each folder in turn,
    // names sorted, would find them.
    found.sort();
    let under = Rc::new((path, dir));
    found.into_iter().map(|rel| Font { under: under.clone(), rel, follow: links }).collect()
}

/// Where this system keeps the fonts installed: the user's, then everyone's.
fn installed_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(home.map(|h| h.join("Library/Fonts")));
        dirs.extend(["/Library/Fonts", "/System/Library/Fonts", "/System/Library/AssetsV2"].map(PathBuf::from));
    } else if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        dirs.extend(local.map(|l| l.join("Microsoft/Windows/Fonts")));
        let windir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        dirs.push(windir.join("Fonts"));
    } else {
        dirs.extend(home.iter().flat_map(|h| [h.join(".local/share/fonts"), h.join(".fonts")]));
        dirs.extend(["/usr/local/share/fonts", "/usr/share/fonts"].map(PathBuf::from));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where `font` was found.
    #[cfg(unix)]
    fn path(font: &Font) -> PathBuf {
        font.under.0.join(&font.rel)
    }

    #[test]
    fn finds_a_family_in_the_documents_fonts_folder_first() {
        let root = std::env::temp_dir().join(format!("rinee-fonts-{}", std::process::id()));
        std::fs::create_dir_all(root.join("fonts/more")).unwrap();
        let mono = include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf");
        std::fs::write(root.join("fonts/more/Mono.TTF"), mono).unwrap();
        let family = find(&root, "noto sans mono").unwrap();
        assert_eq!(family.regular.map(|f| f.data.len()), Some(mono.len()));
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_font_linked_to_a_device_is_not_read() {
        let root = std::env::temp_dir().join(format!("rinee-fonts-device-{}", std::process::id()));
        std::fs::create_dir_all(root.join("fonts")).unwrap();
        // Read first, in name order: without end, were it read.
        std::os::unix::fs::symlink("/dev/zero", root.join("fonts/A.ttf")).unwrap();
        let mono = include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf");
        std::fs::write(root.join("fonts/Mono.ttf"), mono).unwrap();
        let family = find(&root, "noto sans mono").unwrap();
        assert_eq!(family.regular.map(|f| f.data.len()), Some(mono.len()));
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_font_that_is_a_fifo_is_not_waited_on() {
        use crate::beneath::tests::{mkfifo, temp_dir, within};
        let fonts = temp_dir("fonts-fifo");
        mkfifo(&fonts.join("A.ttf"));
        std::os::unix::fs::symlink("A.ttf", fonts.join("B.ttf")).unwrap();
        std::fs::write(fonts.join("C.ttf"), b"x").unwrap();
        let fifo = fonts.join("A.ttf");
        let read = within(&fifo, move || read(font_files(&fonts)).map(|f| f.len()).collect::<Vec<_>>());
        assert_eq!(read, [1]);
        std::fs::remove_dir_all(fifo.parent().unwrap()).ok();
    }

    #[cfg(unix)]
    #[test]
    fn walks_into_no_linked_folders() {
        let fonts = std::env::temp_dir().join(format!("rinee-fonts-loops-{}", std::process::id()));
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::write(fonts.join("Mono.ttf"), b"x").unwrap();
        // Were they followed, the font would be found 1,093 times.
        for n in 0..3 {
            std::os::unix::fs::symlink(".", fonts.join(format!("loop{n}"))).unwrap();
        }
        assert_eq!(font_files(&fonts).iter().map(path).collect::<Vec<_>>(), [fonts.join("Mono.ttf")]);
        std::fs::remove_dir_all(fonts).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_documents_folder_lends_no_linked_fonts() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("rinee-fonts-own-{}", std::process::id()));
        let (fonts, elsewhere) = (root.join("doc/fonts"), root.join("elsewhere"));
        std::fs::create_dir_all(&fonts).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("Large.ttf"), b"x").unwrap();
        std::fs::write(fonts.join("Own.ttf"), b"x").unwrap();
        for n in 0..3 {
            symlink(elsewhere.join("Large.ttf"), fonts.join(format!("Copy{n}.ttf"))).unwrap();
        }
        let own = |root: &Path| own_fonts(root).iter().map(path).collect::<Vec<_>>();
        assert_eq!(own(&root.join("doc")), [fonts.join("Own.ttf")]);
        // Nor a fonts folder that is a link.
        std::fs::create_dir_all(root.join("other")).unwrap();
        symlink(&elsewhere, root.join("other/fonts")).unwrap();
        assert_eq!(own(&root.join("other")), Vec::<PathBuf>::new());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn reads_no_font_larger_than_the_largest_installed() {
        let dir = std::env::temp_dir().join(format!("rinee-fonts-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (large, small) = (dir.join("Large.ttf"), dir.join("Small.ttf"));
        // Its size set, not written.
        std::fs::File::create(&large).unwrap().set_len(MAX_FONT_BYTES + 1).unwrap();
        std::fs::write(&small, b"x").unwrap();
        assert_eq!(read(font_files(&dir)).map(|f| f.len()).collect::<Vec<_>>(), [1]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn names_compare_by_their_letters() {
        assert_eq!(squash("Helvetica Neue"), "helveticaneue");
        assert!(squash("HelveticaNeue-Bold").contains(&squash("Helvetica Neue")));
    }
}
