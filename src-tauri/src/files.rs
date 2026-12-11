//! Reading and writing documents and loading images for the editor.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use crate::beneath::{Dir, Kind};

/// Documents larger than this are not opened: no hand-written document is
/// near it, and the editor would hang on one.
const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;

/// Images larger than this are neither shown nor exported.
const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

/// Whether `path` names a Rin document, the only kind rinee opens and
/// saves: its extension is `.rin`.
pub fn is_document(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rin"))
}

/// Why rinee won't open or save `path` as a document, if it won't.
pub fn not_a_document(path: &Path) -> Option<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    (!is_document(path)).then(|| format!("{name} is not a Rin document: rinee opens and saves only .rin files."))
}

/// Reads a document: UTF-8 text, its line endings made `\n` and a byte
/// order mark dropped, as rinc reads Rin.
pub fn read_document(path: &Path) -> Result<String, String> {
    if let Some(e) = not_a_document(path) {
        return Err(e);
    }
    let target = linked_document(path)?;
    let size = fs::metadata(target.as_deref().unwrap_or(path))
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))?
        .len();
    if size > MAX_DOCUMENT_BYTES {
        let mb = |n: u64| n.div_ceil(1024 * 1024);
        return Err(format!(
            "{} is too large to open ({} MB; rinee opens documents up to {} MB).",
            path.display(),
            mb(size),
            mb(MAX_DOCUMENT_BYTES)
        ));
    }
    let bytes =
        fs::read(target.as_deref().unwrap_or(path)).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|t| !t.contains('\0'))
        .ok_or_else(|| format!("{} is not UTF-8 text", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The folders and the documents in `dir`, each by name as people sort
/// them; hidden ones are left out, and a link is shown as what it leads to.
pub fn folder_entries(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let Ok(folder) = Dir::open(dir) else { return Default::default() };
    let Ok(listed) = folder.entries() else { return Default::default() };
    let (folders, docs) = sorted(&folder, listed, true, &|ext| ext == "rin");
    let paths = |names: Vec<OsString>| names.into_iter().map(|n| dir.join(n)).collect();
    (paths(folders), paths(docs))
}

/// What is in `folder`, `listed`: its folders, and its files whose
/// (lowercase) extension `keep` takes, each sorted by name, hidden ones and
/// those not named in Unicode left out, and links too unless `links`, which
/// shows each as what it leads to.
fn sorted(
    folder: &Dir,
    listed: Vec<(OsString, Kind)>,
    links: bool,
    keep: &dyn Fn(&str) -> bool,
) -> (Vec<OsString>, Vec<OsString>) {
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    for (name, kind) in listed {
        let Some(shown) = name.to_str().filter(|n| !n.starts_with('.')) else { continue };
        let ext = Path::new(shown).extension().and_then(|e| e.to_str()).map(str::to_lowercase);
        let kind = match kind {
            Kind::Link if links => folder.followed_kind(&name).unwrap_or(Kind::Other),
            kind => kind,
        };
        match kind {
            Kind::Dir => folders.push(name),
            Kind::File if ext.as_deref().is_some_and(keep) => files.push(name),
            _ => {}
        }
    }
    for list in [&mut folders, &mut files] {
        list.sort_by(|a, b| natural_order(&a.to_string_lossy(), &b.to_string_lossy()));
    }
    (folders, files)
}

/// Orders names as Finder does: without regard to case, and the numbers
/// in them by their value, so "Chapter 2" comes before "Chapter 10".
fn natural_order(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let ord = match (x.peek().copied(), y.peek().copied()) {
            // Alike but for case or leading zeros: in a fixed order still.
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Less,
            (Some(_), None) => return Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        n.push(c);
                    }
                    n.trim_start_matches('0').to_owned()
                };
                let (n, m) = (number(&mut x), number(&mut y));
                n.len().cmp(&m.len()).then_with(|| n.cmp(&m))
            }
            (Some(c), Some(d)) => {
                x.next();
                y.next();
                c.to_lowercase().cmp(d.to_lowercase())
            }
        };
        if ord != Equal {
            return ord;
        }
    }
}

/// The documents in `dir` and the folders under it, for Quick Open: at
/// most `limit` of them, nearer ones first, hidden folders and files left
/// out, and no deeper than 8 folders. No symbolic link is followed: a few
/// links to a folder holding them would have the walk read it more times
/// than it could, and others lead out of `dir`.
pub fn documents_under(dir: &Path, limit: usize) -> Vec<PathBuf> {
    files_under(dir, limit, &|ext| ext == "rin")
}

/// The pictures in `dir` and the folders under it, as `documents_under`
/// finds documents, for an image's address.
pub fn images_under(dir: &Path, limit: usize) -> Vec<PathBuf> {
    files_under(dir, limit, &|ext| matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp"))
}

/// The CSV files in `dir` and the folders under it, as `documents_under`
/// finds documents, for a chart's data file.
pub fn data_under(dir: &Path, limit: usize) -> Vec<PathBuf> {
    files_under(dir, limit, &|ext| ext == "csv")
}

fn files_under(dir: &Path, limit: usize, keep: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    each_file_under(dir, limit, keep, &mut |path, _, _| {
        found.push(path.to_path_buf());
        ControlFlow::Continue(())
    });
    found
}

/// Calls `found` with each file under `dir` that [`files_under`] lists, in
/// its order: its path, the folder it is in and its name there, to open it
/// from that folder, never by its path. Each folder is opened from the one
/// it is in (see [`Dir::walk`]). `found` may stop the walk.
pub fn each_file_under(
    dir: &Path,
    limit: usize,
    keep: &dyn Fn(&str) -> bool,
    found: &mut dyn FnMut(&Path, &Dir, &OsStr) -> ControlFlow<()>,
) {
    let Ok(root) = Dir::open(dir) else { return };
    let mut count = 0;
    root.walk(8, &mut |path, folder, listed| {
        let (folders, files) = sorted(folder, listed, false, keep);
        for name in files {
            if count == limit {
                return ControlFlow::Break(());
            }
            count += 1;
            found(&dir.join(path).join(&name), folder, &name)?;
        }
        ControlFlow::Continue(folders)
    });
}

/// Creates an empty document in `dir`, "Untitled.rin" or the first of
/// "Untitled 2.rin", "Untitled 3.rin", … not taken; returns its path.
/// Never writes over a file.
pub fn create_document(dir: &Path) -> Result<PathBuf, String> {
    for n in 1..1000 {
        let name = if n == 1 { "Untitled.rin".to_owned() } else { format!("Untitled {n}.rin") };
        let path = dir.join(name);
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Cannot create a document in {}: {e}", dir.display())),
        }
    }
    Err(format!("{} has too many untitled documents.", dir.display()))
}

/// Renames the document at `from` to `name` in the same folder, `.rin`
/// added unless `name` ends in it; returns the new path. Refuses a name
/// with a folder in it, and one another file already has (a change of
/// case alone is allowed).
pub fn rename_document(from: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        return Err(format!("“{name}” cannot be a file name."));
    }
    let to = if is_document(Path::new(name)) {
        from.with_file_name(name)
    } else {
        from.with_file_name(format!("{name}.rin"))
    };
    if to == from {
        return Ok(to);
    }
    let same_file = |a: &Path, b: &Path| fs::canonicalize(a).ok().is_some_and(|a| fs::canonicalize(b).ok() == Some(a));
    // On a disk that ignores case, a change of case finds the file itself.
    if to.exists() && !same_file(&to, from) {
        let shown = to.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("A file named “{shown}” is already in this folder."));
    }
    fs::rename(from, &to).map_err(|e| format!("Cannot rename {}: {e}", from.display()))?;
    Ok(to)
}

/// When a file was last modified, in milliseconds since the Unix epoch.
pub fn modified_ms(path: &Path) -> Option<u64> {
    let t = fs::metadata(path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// Writes a document the user saves, as [`write_atomic`] does, but through
/// a symbolic link: the file linked to is written, and the link stays.
pub fn write_document(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let target = linked_document(path)?;
    write_atomic(target.as_deref().unwrap_or(path), bytes)
}

/// The file the symbolic link `path` leads to, if it is a link that leads
/// to one: an error unless that is a document too, as only documents are
/// opened and saved, whatever a link's own name says.
fn linked_document(path: &Path) -> Result<Option<PathBuf>, String> {
    let linked = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = if linked { fs::canonicalize(path).ok() } else { None };
    match target.as_deref().and_then(not_a_document) {
        Some(e) => Err(e),
        None => Ok(target),
    }
}

/// Writes a file atomically: a crash mid-write never leaves it truncated.
/// A file made read-only is left alone, and one replaced keeps its
/// permissions. A symbolic link in its place is replaced, not written
/// through, so a link planted where a file is exported can't redirect it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().ok_or("Invalid file name")?.to_string_lossy();
    let old = fs::symlink_metadata(path).ok().filter(|m| !m.file_type().is_symlink());
    if old.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(format!("Cannot save {}: the file is read-only. Save As saves a copy.", path.display()));
    }
    // A writable file in a folder that isn't (no room for the temporary
    // copy) is written in place, as other editors do.
    let in_place = |old: &fs::Metadata| -> std::io::Result<()> {
        let mut f = open_in_place(path, old)?;
        f.set_len(0)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    let mut tmp = None;
    let result = (|| {
        let (made, mut f) = match (new_beside(path, &name, old.is_some()), &old) {
            (Err(e), Some(old)) if e.kind() == std::io::ErrorKind::PermissionDenied => return in_place(old),
            (made, _) => made?,
        };
        let made = tmp.insert(made);
        if let Some(old) = &old {
            fs::set_permissions(&*made, old.permissions())?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        match old {
            Some(_) => replace(made, path),
            None => fs::rename(&*made, path),
        }
    })();
    result.map_err(|e| {
        if let Some(tmp) = &tmp {
            let _ = fs::remove_file(tmp);
        }
        format!("Cannot save {}: {e}", path.display())
    })
}

/// Puts the file `new` in the place of the file at `path`. On Windows, it
/// takes that file's access control list, which a rename would leave for
/// the one the folder hands down, so a document only its owner could read
/// stays so. The old file is kept beside it until `new` has taken its
/// place, so a replace that fails midway puts it back, and never leaves
/// the place empty for a rename to fill with another list.
#[cfg(windows)]
fn replace(new: &Path, path: &Path) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut c_void,
            reserved: *mut c_void,
        ) -> i32;
    }
    // Named after `new`, whose name was free and can't be foreseen.
    let mut backup = new.as_os_str().to_owned();
    backup.push("-old");
    let backup = PathBuf::from(backup);
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (replaced, replacement, kept) = (wide(path), wide(new), wide(&backup));
    // SAFETY: the three names are NUL-terminated and outlive the call, which
    // is given null reserved pointers.
    let done = unsafe {
        ReplaceFileW(
            replaced.as_ptr(),
            replacement.as_ptr(),
            kept.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if done != 0 {
        let _ = fs::remove_file(&backup);
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: the old file is the backup now, and
    // `new` couldn't take its place. It is put back, over nothing that may
    // have been put there since (a link fails if its name is taken).
    if e.raw_os_error() == Some(1177) {
        match fs::hard_link(&backup, path) {
            Ok(()) => _ = fs::remove_file(&backup),
            Err(r) => return Err(std::io::Error::other(format!("{e}; the file is now {}: {r}", backup.display()))),
        }
    }
    Err(e)
}

/// Puts the file `new` in the place of the file at `path`.
#[cfg(not(windows))]
fn replace(new: &Path, path: &Path) -> std::io::Result<()> {
    fs::rename(new, path)
}

/// Opens the file at `path`, which `old` describes, to write it in place:
/// an error if something else is there now, such as a symbolic link put
/// in its place since, so that nothing is written through one.
fn open_in_place(path: &Path, old: &fs::Metadata) -> std::io::Result<fs::File> {
    open_as_found(fs::OpenOptions::new().write(true), path, old)?
        .ok_or_else(|| std::io::Error::other("the file was replaced while being saved"))
}

/// Opens the file at `path`, which `found` describes, with `options`:
/// `None` if something else is there now, such as a symbolic link put in
/// its place since, so that nothing is read or written through one.
fn open_as_found(
    options: &mut fs::OpenOptions,
    path: &Path,
    found: &fs::Metadata,
) -> std::io::Result<Option<fs::File>> {
    // FILE_FLAG_OPEN_REPARSE_POINT: a link is opened itself, not followed.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(options, 0x0020_0000);
    let f = options.open(path)?;
    let now = f.metadata()?;
    #[cfg(unix)]
    let same = {
        use std::os::unix::fs::MetadataExt;
        (now.dev(), now.ino()) == (found.dev(), found.ino())
    };
    #[cfg(not(unix))]
    let same = found.is_file() && now.is_file();
    Ok(same.then_some(f))
}

/// A new, hidden file beside `path`, whose name is `name`, for its next
/// contents. Its name can't be foreseen, and it must not exist yet, so
/// nothing put there before, such as a link to another file, is written
/// through. One `replacing` a file is made readable by its owner alone,
/// until it takes that file's permissions, so nobody can open it who
/// couldn't open the file.
fn new_beside(path: &Path, name: &str, replacing: bool) -> std::io::Result<(PathBuf, fs::File)> {
    use std::hash::{BuildHasher, Hasher};
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if replacing {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = replacing;
    let mut taken = None;
    for attempt in 0..16u32 {
        // Seeded at random for each process, and differently each time.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u32(attempt);
        let tmp = path.with_file_name(format!(".{name}.{:016x}.rinee-tmp", h.finish()));
        match options.open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => taken = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(taken.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))
}

/// The folder relative paths in a document resolve against.
pub fn document_root(doc_path: Option<&str>) -> PathBuf {
    document_folder(doc_path)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir()))
}

/// The folder a saved document is in; one not saved has none of its own.
pub fn document_folder(doc_path: Option<&str>) -> Option<&Path> {
    doc_path.map(Path::new).and_then(Path::parent).filter(|p| !p.as_os_str().is_empty())
}

/// An image as the webview shows it.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct ImageSrc {
    /// A data URL of its file.
    pub src: String,
    /// Its size in pixels, wide then high, for one the PDF draws.
    pub size: Option<(u32, u32)>,
}

/// The image file of the document's own at `path`, as the image writes
/// it, for the webview to display; images from the web are not fetched. A
/// document not saved yet has no files of its own.
pub fn image_src(doc_path: Option<&str>, path: &str) -> Result<ImageSrc, String> {
    let root = document_folder(doc_path).ok_or_else(|| format!("{path}: save the document to show its images"))?;
    // Its type by the name the document gives it, which a link keeps.
    let mime = mime_for(Path::new(path)).ok_or_else(|| format!("{path} is not a supported image"))?;
    let (found, file) = own_file(root, path)?;
    let bytes = read_image(&found, file)?;
    Ok(ImageSrc { src: format!("data:{mime};base64,{}", base64(&bytes)), size: rinee_core::pdf::image_size(&bytes) })
}

/// The bytes of the image `file`, opened at `path`, read no further than
/// [`MAX_IMAGE_BYTES`]: an error if it holds more.
pub fn read_image(path: &Path, file: fs::File) -> Result<Vec<u8>, String> {
    read_at_most(file, MAX_IMAGE_BYTES)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .ok_or_else(|| format!("{} is too large", path.display()))
}

/// The bytes of the data file of its own that the document at `doc_path`
/// names by `path`, found as an image is ([`own_file`]), and read no
/// further than a chart reads.
pub fn read_data(doc_path: Option<&str>, path: &str) -> Result<Vec<u8>, rinee_core::charts::Unread> {
    use rinee_core::charts::Unread;
    let root = document_folder(doc_path).ok_or(Unread::Missing)?;
    let (_, file) = own_file(root, path).map_err(|_| Unread::Missing)?;
    let limit = rinee_core::csv::MAX_BYTES as u64;
    read_at_most(file, limit).map_err(|_| Unread::Missing)?.ok_or(Unread::TooLarge)
}

/// The bytes of `file`, which must be a regular file, or `None` if it
/// holds more than `limit`: the read stops past it, so a file larger, or
/// one growing since it was found, is never read whole.
pub fn read_at_most(file: fs::File, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a file"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// The image file of its own that a document in `root` names by `image`
/// (see [`rinee_core::rin::own_image_path`]), found by
/// [`Dir::resolve`](crate::beneath::Dir::resolve): no link is followed out
/// of the folder, and one that names an absolute path, a drive or a share
/// is refused before anything there is touched, as is anything but a file.
/// Where it was found, and the file opened there, never by its path.
pub fn own_file(root: &Path, image: &str) -> Result<(PathBuf, fs::File), String> {
    use crate::beneath::Unresolved;
    let outside = || format!("{image} is not a file in the document's folder");
    let rel = rinee_core::rin::own_image_path(image).ok_or_else(outside)?;
    let shown = root.join(rel);
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{} was not found", shown.display()),
        std::io::ErrorKind::InvalidInput => outside(),
        _ => format!("{}: {e}", shown.display()),
    };
    let dir = Dir::open(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let (found, parent, name) = dir.resolve(Path::new(rel)).map_err(|e| match e {
        Unresolved::Outside => outside(),
        Unresolved::NotFound => format!("{} was not found", shown.display()),
        Unresolved::Io(e) => failed(e),
    })?;
    let file = parent.file(&name, false).map_err(failed)?;
    // Shown from the folder as the system names it, as before.
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    Ok((root.join(found), file))
}

/// Where pasted and dropped images are stored, next to the document.
const ASSETS_DIR: &str = "assets";

/// Saves an image given as a base64 data URL into the document's assets
/// folder; returns its path relative to the document.
pub fn save_image_data(doc_path: &str, name: &str, data_url: &str) -> Result<String, String> {
    let (mime, payload) =
        data_url.strip_prefix("data:").and_then(|r| r.split_once(";base64,")).ok_or("Not an image")?;
    let ext = ext_for(mime).ok_or_else(|| format!("{mime} is not a supported image"))?;
    let bytes = base64_decode(payload).ok_or("Corrupt image data")?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("The image is too large".to_owned());
    }
    let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    save_asset(doc_path, &format!("{stem}.{ext}"), &bytes)
}

/// An image file made usable from a document.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Imported {
    /// Its path relative to the document.
    pub path: String,
    /// Whether it was copied into the assets folder, rather than linked
    /// where it is.
    pub copied: bool,
}

/// Makes an image file usable from the document: files inside the
/// document's folder are referenced where they are, others are copied into
/// its assets folder.
pub fn import_image(doc_path: &str, src: &Path) -> Result<Imported, String> {
    if mime_for(src).is_none() {
        return Err(format!("{} is not a supported image", src.display()));
    }
    let root = document_root(Some(doc_path));
    let canonical = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let real = canonical(src);
    let inside = real.strip_prefix(canonical(&root)).ok();
    // One already in the folder is linked in place, if Rin can name it
    // there: a name with `:` (a `/` in the Finder) is copied.
    if let Some(rel) = inside
        && rinee_core::rin::own_image_path(&relative_url(rel)).is_some()
    {
        return Ok(Imported { path: relative_url(rel), copied: false });
    }
    // Any other file is copied, but not through a link out of the folder,
    // the file's own or a folder's: one planted in a folder could copy any
    // file into its assets.
    let linked = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?.file_type().is_symlink();
    let in_folder = src.starts_with(&root) || src.starts_with(canonical(&root));
    if (linked || in_folder) && inside.is_none() {
        return Err(format!("{} leads by a link out of the document's folder", src.display()));
    }
    if !fs::metadata(&real).is_ok_and(|m| m.is_file()) {
        return Err(format!("{} is not a file", src.display()));
    }
    let file = fs::File::open(&real).map_err(|e| format!("{}: {e}", real.display()))?;
    let bytes = read_image(&real, file)?;
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Imported { path: save_asset(doc_path, &name, &bytes)?, copied: true })
}

/// Writes `bytes` into the assets folder under a free variant of `name`.
/// The folder may be a link, but only to a folder in the document's: one
/// planted out of it would put images elsewhere.
fn save_asset(doc_path: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    let root = document_root(Some(doc_path));
    let dir = root.join(ASSETS_DIR);
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
            return Err(format!("Cannot create {}: {e}", dir.display()));
        }
        _ => {}
    }
    let root = fs::canonicalize(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let dir = fs::canonicalize(&dir)
        .ok()
        .filter(|d| d.starts_with(&root) && d.is_dir())
        .ok_or_else(|| format!("{ASSETS_DIR} is not a folder in the document's folder"))?;
    let path = unique_path(&dir, &sanitize_file_name(name));
    write_atomic(&path, bytes)?;
    Ok(format!("{ASSETS_DIR}/{}", path.file_name().unwrap_or_default().to_string_lossy()))
}

/// A file name safe in Rin links and on every platform.
fn sanitize_file_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let c = if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' };
        if !(c == '-' && out.ends_with('-')) {
            out.push(c);
        }
    }
    let (stem, ext) = match out.rsplit_once('.') {
        Some((stem, ext)) if !ext.is_empty() && !ext.contains('-') => (stem, Some(ext)),
        _ => (out.as_str(), None),
    };
    let stem = stem.trim_matches(['.', '-']);
    let stem = if stem.is_empty() { "image" } else { stem };
    match ext {
        Some(ext) => format!("{stem}.{ext}"),
        None => stem.to_owned(),
    }
}

/// `dir/name`, or `dir/stem-N.ext` for the first N that is not taken.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    if !path.exists() {
        return path;
    }
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..).map(|n| dir.join(format!("{stem}-{n}{ext}"))).find(|p| !p.exists()).expect("some name is free")
}

/// A relative path written with `/`, as Rin links use.
fn relative_url(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn ext_for(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        _ => return None,
    })
}

fn mime_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= u32::from(value(c)?) << (18 - 6 * i);
        }
        let bytes = n.to_be_bytes();
        match chunk.len() {
            4 => out.extend_from_slice(&bytes[1..4]),
            3 => out.extend_from_slice(&bytes[1..3]),
            2 => out.push(bytes[1]),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rinee-files-{name}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_are_ordered_as_finder_orders_them() {
        let mut names = ["ch10.rin", "Ch2.rin", "ch1.rin", "b", "a10b", "a2b", "a02c", "ch2.rin", "", "10", "9"];
        names.sort_by(|a, b| natural_order(a, b));
        assert_eq!(names, ["", "9", "10", "a2b", "a02c", "a10b", "b", "ch1.rin", "Ch2.rin", "ch2.rin", "ch10.rin"]);
    }

    #[test]
    fn lists_a_folders_folders_and_documents() {
        let d = temp_dir("beside");
        for name in ["b.rin", "A.rin", "c.md", "notes.txt", ".hidden.rin", "img.png", "Z.RIN", "b10.rin", "b9.rin"] {
            fs::write(d.join(name), "x").unwrap();
        }
        for folder in ["folder.rin", "Notes", ".git", "assets"] {
            fs::create_dir_all(d.join(folder)).unwrap();
        }
        let names = |list: Vec<PathBuf>| -> Vec<String> {
            list.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        let (folders, docs) = folder_entries(&d);
        assert_eq!(names(folders), ["assets", "folder.rin", "Notes"]);
        assert_eq!(names(docs), ["A.rin", "b.rin", "b9.rin", "b10.rin", "Z.RIN"]);
        assert_eq!(folder_entries(&d.join("missing")), (Vec::new(), Vec::new()));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn creates_untitled_documents() {
        let d = temp_dir("create");
        fs::write(d.join("Untitled 2.rin"), "kept").unwrap();
        let names: Vec<String> =
            (0..3).map(|_| create_document(&d).unwrap().file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Untitled.rin", "Untitled 3.rin", "Untitled 4.rin"]);
        assert_eq!(fs::read_to_string(d.join("Untitled 2.rin")).unwrap(), "kept");
        assert_eq!(fs::read_to_string(d.join("Untitled.rin")).unwrap(), "");
        assert!(create_document(&d.join("missing")).is_err());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn renames_a_document_in_its_folder() {
        let d = temp_dir("rename");
        let a = d.join("a.rin");
        fs::write(&a, "x").unwrap();
        fs::write(d.join("taken.rin"), "y").unwrap();
        let b = rename_document(&a, " b ").unwrap();
        assert_eq!(b, d.join("b.rin"));
        assert!(!a.exists() && fs::read_to_string(&b).unwrap() == "x");
        // A name stays a Rin document's, whatever it ends in.
        let c = rename_document(&b, "v1.2").unwrap();
        assert_eq!(c, d.join("v1.2.rin"));
        assert_eq!(rename_document(&c, "notes.md").unwrap(), d.join("notes.md.rin"));
        let c = rename_document(&d.join("notes.md.rin"), "c.rin").unwrap();
        assert_eq!(c, d.join("c.rin"));
        assert!(rename_document(&c, "taken").unwrap_err().contains("“taken.rin” is already"));
        for bad in ["", "x/y", "..", "a\\b"] {
            assert!(rename_document(&c, bad).is_err(), "{bad}");
        }
        let upper = rename_document(&c, "C.rin").unwrap();
        assert_eq!(upper.file_name().unwrap(), "C.rin");
        assert!(upper.exists());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn finds_documents_in_folders_below() {
        let d = temp_dir("under");
        for f in ["a.rin", "x/b.rin", "x/y/c.rin", ".hidden/d.rin", "x/notes.md", "x/Shot.PNG", "img/a.svg", "x/S.CSV"]
        {
            let p = d.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        let rel = |l: Vec<PathBuf>| -> Vec<String> {
            l.iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().replace('\\', "/")).collect()
        };
        assert_eq!(rel(documents_under(&d, 10)), ["a.rin", "x/b.rin", "x/y/c.rin"]);
        assert_eq!(rel(documents_under(&d, 2)), ["a.rin", "x/b.rin"]);
        assert_eq!(rel(images_under(&d, 10)), ["img/a.svg", "x/Shot.PNG"]);
        assert_eq!(rel(data_under(&d, 10)), ["x/S.CSV"]);
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn finds_no_documents_through_links() {
        use std::os::unix::fs::symlink;
        let (d, outside) = (temp_dir("under-links"), temp_dir("under-links-outside"));
        fs::create_dir_all(d.join("x")).unwrap();
        fs::write(d.join("a.rin"), "x").unwrap();
        fs::write(d.join("x/b.rin"), "x").unwrap();
        fs::write(outside.join("private.rin"), "x").unwrap();
        // Were links followed, each would hold all of `d` again, nested.
        for n in 0..4 {
            symlink(&d, d.join(format!("x/loop{n}"))).unwrap();
        }
        symlink(&outside, d.join("peek")).unwrap();
        symlink(outside.join("private.rin"), d.join("key.rin")).unwrap();
        let rel = |l: Vec<PathBuf>| -> Vec<String> {
            l.iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(rel(documents_under(&d, 5000)), ["a.rin", "x/b.rin"]);
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn files_under_a_folder_are_opened_from_theirs() {
        let d = temp_dir("each-under");
        fs::create_dir_all(d.join("x")).unwrap();
        fs::write(d.join("x").join("b.rin"), "b").unwrap();
        fs::write(d.join("a.rin"), "a").unwrap();
        let mut read = Vec::new();
        each_file_under(&d, 10, &|ext| ext == "rin", &mut |path, dir, name| {
            let text = std::io::read_to_string(dir.file(name, false).unwrap()).unwrap();
            read.push((path.to_path_buf(), text));
            std::ops::ControlFlow::Continue(())
        });
        assert_eq!(read, [(d.join("a.rin"), "a".to_owned()), (d.join("x").join("b.rin"), "b".to_owned())]);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_swapped_for_a_link_mid_walk_is_not_listed() {
        let (d, outside) = (temp_dir("under-swap"), temp_dir("under-swap-outside"));
        fs::create_dir_all(d.join("x")).unwrap();
        fs::write(d.join("a.rin"), "a").unwrap();
        fs::write(d.join("x").join("b.rin"), "b").unwrap();
        fs::write(outside.join("private.rin"), "private").unwrap();
        let mut found = Vec::new();
        let mut linked = true;
        each_file_under(&d, 10, &|ext| ext == "rin", &mut |path, _, _| {
            if path.ends_with("a.rin") {
                // `x` was listed as a folder; now it is a link out.
                fs::rename(d.join("x"), d.join("moved")).unwrap();
                linked = crate::beneath::tests::symlink(&outside, &d.join("x"));
            }
            found.push(path.to_path_buf());
            std::ops::ControlFlow::Continue(())
        });
        if linked {
            assert_eq!(found, [d.join("a.rin")]);
        }
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn base64_round_trips() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0, 255, 128, 7]] {
            assert_eq!(base64_decode(&base64(data)).as_deref(), Some(data));
        }
        assert_eq!(base64_decode("Zm9v!"), None);
        assert_eq!(base64_decode("Z"), None);
    }

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(sanitize_file_name("Screen Shot (2).png"), "Screen-Shot-2.png");
        assert_eq!(sanitize_file_name("../../etc/passwd.png"), "etc-passwd.png");
        assert_eq!(sanitize_file_name("图表.png"), "图表.png");
        assert_eq!(sanitize_file_name(".png"), "image.png");
        assert_eq!(sanitize_file_name("()"), "image");
    }

    #[test]
    fn pasted_images_go_to_the_assets_folder() {
        let dir = temp_dir("assets");
        let doc = dir.join("doc.rin").to_string_lossy().into_owned();
        let url = format!("data:image/png;base64,{}", base64(b"png-bytes"));
        assert_eq!(save_image_data(&doc, "image.png", &url).unwrap(), "assets/image.png");
        assert_eq!(save_image_data(&doc, "image.png", &url).unwrap(), "assets/image-1.png");
        assert_eq!(fs::read(dir.join("assets/image-1.png")).unwrap(), b"png-bytes");
        assert!(save_image_data(&doc, "x", "data:text/html;base64,PGI+").is_err());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn imported_images_are_copied_unless_already_beside_the_document() {
        let dir = temp_dir("import");
        let outside = temp_dir("import-src");
        fs::create_dir_all(dir.join("figs")).unwrap();
        fs::write(dir.join("figs/a b.png"), b"a").unwrap();
        fs::write(outside.join("chart.svg"), b"<svg/>").unwrap();
        fs::write(outside.join("notes.txt"), b"x").unwrap();
        let doc = dir.join("doc.rin").to_string_lossy().into_owned();
        let imported = |path: &str, copied| Imported { path: path.to_owned(), copied };
        assert_eq!(import_image(&doc, &dir.join("figs/a b.png")).unwrap(), imported("figs/a b.png", false));
        assert_eq!(import_image(&doc, &outside.join("chart.svg")).unwrap(), imported("assets/chart.svg", true));
        assert_eq!(fs::read(dir.join("assets/chart.svg")).unwrap(), b"<svg/>");
        assert!(import_image(&doc, &outside.join("notes.txt")).is_err());
        fs::remove_dir_all(dir).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[cfg(unix)]
    #[test]
    fn images_are_saved_only_in_the_documents_folder() {
        let d = temp_dir("assets-link");
        fs::create_dir_all(d.join("doc/media")).unwrap();
        fs::create_dir_all(d.join("shared")).unwrap();
        let doc = d.join("doc/doc.rin").to_string_lossy().into_owned();
        let url = format!("data:image/png;base64,{}", base64(b"png-bytes"));
        let refused = "assets is not a folder in the document's folder";
        for target in ["../shared", "../shared/new", "../../outside"] {
            std::os::unix::fs::symlink(target, d.join("doc/assets")).unwrap();
            assert_eq!(save_image_data(&doc, "image.png", &url).unwrap_err(), refused, "{target}");
            fs::remove_file(d.join("doc/assets")).unwrap();
        }
        assert_eq!(fs::read_dir(d.join("shared")).unwrap().count(), 0, "an image was saved outside");
        // A link to a folder in the document's own is used.
        std::os::unix::fs::symlink("media", d.join("doc/assets")).unwrap();
        assert_eq!(save_image_data(&doc, "image.png", &url).unwrap(), "assets/image.png");
        assert_eq!(fs::read(d.join("doc/media/image.png")).unwrap(), b"png-bytes");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_link_out_of_the_documents_folder_is_not_copied() {
        let d = temp_dir("import-link");
        fs::create_dir_all(d.join("doc/figs")).unwrap();
        fs::write(d.join("id_rsa"), b"secret").unwrap();
        fs::write(d.join("doc/figs/a.png"), b"a").unwrap();
        let root = d.join("doc");
        std::os::unix::fs::symlink("../id_rsa", root.join("chart.png")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", root.join("zero.png")).unwrap();
        std::os::unix::fs::symlink("figs/a.png", root.join("in.png")).unwrap();
        let doc = root.join("doc.rin").to_string_lossy().into_owned();
        // Or a file in a linked folder that leads out of it.
        fs::create_dir_all(d.join("private")).unwrap();
        fs::write(d.join("private/photo.png"), b"private").unwrap();
        std::os::unix::fs::symlink("../private", root.join("shared")).unwrap();
        for name in ["chart.png", "zero.png", "shared/photo.png"] {
            let err = import_image(&doc, &root.join(name)).unwrap_err();
            assert!(err.ends_with(&format!("{name} leads by a link out of the document's folder")), "{err}");
        }
        assert!(!root.join("assets").exists(), "nothing was copied");
        // A link within the folder is linked as the file it leads to.
        let imported = import_image(&doc, &root.join("in.png")).unwrap();
        assert_eq!(imported, Imported { path: "figs/a.png".to_owned(), copied: false });
        // Nor is anything but a file read, such as a FIFO.
        let fifo = d.join("pipe.png");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        assert!(import_image(&doc, &fifo).unwrap_err().ends_with("pipe.png is not a file"));
        fs::remove_dir_all(d).ok();
    }

    // Windows names can't hold `:`.
    #[cfg(unix)]
    #[test]
    fn an_image_beside_the_document_that_rin_cant_name_is_copied() {
        let dir = temp_dir("import-colon");
        fs::write(dir.join("2026:12:05.png"), b"a").unwrap();
        let doc = dir.join("doc.rin").to_string_lossy().into_owned();
        let imported = import_image(&doc, &dir.join("2026:12:05.png")).unwrap();
        assert_eq!(imported, Imported { path: "assets/2026-12-05.png".to_owned(), copied: true });
        assert!(image_src(Some(&doc), &imported.path).is_ok());
        // Nor can a string hold a line break.
        fs::write(dir.join("line\nbreak.png"), b"b").unwrap();
        assert!(import_image(&doc, &dir.join("line\nbreak.png")).unwrap().copied);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn base64_matches_rfc4648() {
        for (input, expected) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }

    #[test]
    fn reading_normalizes_line_endings_and_bom() {
        let d = temp_dir("read");
        let p = d.join("a.rin");
        fs::write(&p, "\u{feff}a\r\nb\rc").unwrap();
        assert_eq!(read_document(&p).unwrap(), "a\nb\nc");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn reading_takes_only_utf8_text() {
        let d = temp_dir("encodings");
        let read = |name: &str, bytes: &[u8]| {
            let p = d.join(name);
            fs::write(&p, bytes).unwrap();
            read_document(&p)
        };
        assert_eq!(read("u.rin", "Café – “ok”".as_bytes()).unwrap(), "Café – “ok”");
        // Windows-1252, UTF-16 and binary data are not Rin documents.
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("é".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for (name, bytes) in
            [("w.rin", &b"Caf\xe9"[..]), ("le.rin", &utf16), ("x.rin", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")]
        {
            let err = read(name, bytes).unwrap_err();
            assert!(err.ends_with(&format!("{name} is not UTF-8 text")), "{err}");
        }
        // Nor is a huge one (a log, a data dump): it would hang the editor.
        let big = d.join("big.rin");
        fs::File::create(&big).unwrap().set_len(MAX_DOCUMENT_BYTES + 1).unwrap();
        let err = read_document(&big).unwrap_err();
        assert!(err.ends_with("big.rin is too large to open (21 MB; rinee opens documents up to 20 MB)."), "{err}");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn atomic_write_replaces_contents() {
        let d = temp_dir("write");
        let p = d.join("a.rin");
        fs::write(&p, "old").unwrap();
        write_atomic(&p, b"new").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_document_is_written_through_symbolic_links() {
        let d = temp_dir("link");
        fs::create_dir_all(d.join("real")).unwrap();
        let real = d.join("real/notes.rin");
        fs::write(&real, "old").unwrap();
        let link = d.join("notes.rin");
        std::os::unix::fs::symlink("real/notes.rin", &link).unwrap();
        assert_eq!(read_document(&link).unwrap(), "old");
        write_document(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link was replaced");
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(fs::read_dir(d.join("real")).unwrap().count(), 1, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_named_as_a_document_to_another_file_is_neither_read_nor_written() {
        let d = temp_dir("link-other");
        fs::create_dir_all(d.join("proj")).unwrap();
        let other = d.join("target.txt");
        fs::write(&other, "keep").unwrap();
        let link = d.join("proj/x.rin");
        std::os::unix::fs::symlink("../target.txt", &link).unwrap();
        let refused = "target.txt is not a Rin document: rinee opens and saves only .rin files.";
        assert_eq!(read_document(&link).unwrap_err(), refused);
        assert_eq!(write_document(&link, b"new").unwrap_err(), refused);
        assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
        // A link to a link to it is refused too.
        std::os::unix::fs::symlink("x.rin", d.join("proj/y.rin")).unwrap();
        assert_eq!(read_document(&d.join("proj/y.rin")).unwrap_err(), refused);
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_replaces_a_symbolic_link() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("export-link");
        fs::create_dir_all(d.join("doc")).unwrap();
        let other = d.join("authorized_keys");
        fs::write(&other, "keep").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o444)).unwrap();
        // Where the export goes, a link planted beside the document.
        let out = d.join("doc/report.pdf");
        std::os::unix::fs::symlink("../authorized_keys", &out).unwrap();
        write_atomic(&out, b"%PDF").unwrap();
        assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
        assert!(fs::symlink_metadata(&out).unwrap().is_file(), "the link was kept");
        assert_eq!(fs::read(&out).unwrap(), b"%PDF");
        assert_eq!(fs::read_dir(d.join("doc")).unwrap().count(), 1, "temp file left behind");
        fs::set_permissions(&other, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_does_not_write_through_what_is_in_its_way() {
        let d = temp_dir("planted");
        let p = d.join("a.rin");
        fs::write(&p, "old").unwrap();
        let other = d.join("other.txt");
        fs::write(&other, "keep").unwrap();
        // Where the temporary copy once was, a link to another file.
        let planted = d.join(".a.rin.rinee-tmp");
        std::os::unix::fs::symlink(&other, &planted).unwrap();
        for _ in 0..3 {
            write_atomic(&p, b"new").unwrap();
        }
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
        assert!(fs::symlink_metadata(&planted).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 3, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_written_in_place_is_not_written_through_a_link_put_there() {
        let d = temp_dir("in-place-link");
        let p = d.join("a.rin");
        fs::write(&p, "old").unwrap();
        let old = fs::symlink_metadata(&p).unwrap();
        assert!(open_in_place(&p, &old).is_ok());
        // Swapped for a link once it was looked at.
        let other = d.join("other");
        fs::write(&other, "keep").unwrap();
        fs::remove_file(&p).unwrap();
        std::os::unix::fs::symlink("other", &p).unwrap();
        let err = open_in_place(&p, &old).unwrap_err();
        assert_eq!(err.to_string(), "the file was replaced while being saved");
        assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(windows)]
    #[test]
    fn atomic_write_keeps_a_files_access_list() {
        let d = temp_dir("acl");
        let p = d.join("private.rin");
        fs::write(&p, "old").unwrap();
        let icacls = |args: &[&str]| std::process::Command::new("icacls").arg(&p).args(args).output().unwrap();
        // Readable by its owner alone, whatever the folder hands down.
        let user = std::env::var("USERNAME").unwrap();
        assert!(icacls(&["/inheritance:r", "/grant:r", &format!("{user}:F")]).status.success());
        let before = icacls(&[]).stdout;
        write_atomic(&p, b"new").unwrap();
        assert_eq!(String::from_utf8_lossy(&icacls(&[]).stdout), String::from_utf8_lossy(&before));
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_permissions_and_read_only_files() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("perms");
        let p = d.join("shared.rin");
        fs::write(&p, "old").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o664)).unwrap();
        write_atomic(&p, b"new").unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o664);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        let err = write_atomic(&p, b"newer").unwrap_err();
        assert!(err.contains("the file is read-only"), "{err}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        // In a folder that can't be written, a writable file is written in
        // place.
        fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
        let written = write_atomic(&p, b"in place");
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        written.unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "in place");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_stays_private_while_saved() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("private");
        let p = d.join("private.rin");
        fs::write(&p, "old").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let (tmp, _) = new_beside(&p, "private.rin", true).unwrap();
        assert_eq!(fs::metadata(&tmp).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_file(tmp).unwrap();
        write_atomic(&p, b"new").unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn images_resolve_relative_to_document() {
        let d = temp_dir("img");
        fs::write(d.join("my pic.svg"), "<svg/>").unwrap();
        let doc = d.join("doc.rin");
        let shown = image_src(doc.to_str(), "my pic.svg").unwrap();
        assert!(shown.src.starts_with("data:image/svg+xml;base64,"));
        assert_eq!(shown.size, None, "not one the PDF draws");
        // A JPEG's header: SOI, then SOF0 of 8 bits, 3 high and 2 wide.
        fs::write(d.join("a.jpg"), [0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0, 3, 0, 2, 3]).unwrap();
        assert_eq!(image_src(doc.to_str(), "a.jpg").unwrap().size, Some((2, 3)));
        let missing = image_src(doc.to_str(), "missing.png").unwrap_err();
        assert!(missing.ends_with("missing.png was not found"), "{missing}");
        // A path is the file's name as written: nothing in it is decoded.
        let encoded = image_src(doc.to_str(), "my%20pic.svg").unwrap_err();
        assert!(encoded.ends_with("my%20pic.svg was not found"), "{encoded}");
        for url in ["https://x.y/a.png", "http://192.168.1.1/a.png"] {
            assert!(image_src(doc.to_str(), url).is_err(), "{url}");
        }
        // Not saved, it has no folder of its own, not even the app's.
        let unsaved = image_src(None, "my pic.svg").unwrap_err();
        assert!(unsaved.ends_with("save the document to show its images"), "{unsaved}");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn images_are_files_in_the_documents_folder() {
        let d = temp_dir("own");
        fs::create_dir_all(d.join("doc/assets")).unwrap();
        fs::write(d.join("secret.png"), "outside").unwrap();
        fs::write(d.join("doc/assets/a.png"), "inside").unwrap();
        let root = d.join("doc");
        assert!(own_file(&root, "assets/a.png").unwrap().0.ends_with("doc/assets/a.png"));
        let abs = d.join("secret.png");
        for url in ["../secret.png", "assets/../../secret.png", abs.to_str().unwrap(), "//host/share/a.png"] {
            let err = own_file(&root, url).unwrap_err();
            assert!(err.ends_with("is not a file in the document's folder"), "{url}: {err}");
            assert!(image_src(root.join("a.rin").to_str(), url).is_err(), "{url}");
        }
        // `%2E%2E` names a folder of that name, here none.
        let err = own_file(&root, "%2E%2E/secret.png").unwrap_err();
        assert!(err.ends_with("was not found"), "{err}");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn images_are_read_up_to_the_limit() {
        let d = temp_dir("big-image");
        let p = d.join("a.png");
        let f = fs::File::create(&p).unwrap();
        f.set_len(MAX_IMAGE_BYTES).unwrap();
        let read = || read_image(&p, fs::File::open(&p).unwrap());
        assert_eq!(read().unwrap().len() as u64, MAX_IMAGE_BYTES);
        f.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        let err = read().unwrap_err();
        assert!(err.ends_with("a.png is too large"), "{err}");
        assert!(image_src(d.join("doc.rin").to_str(), "a.png").unwrap_err().ends_with("a.png is too large"));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn data_is_read_up_to_a_charts_limit() {
        use rinee_core::charts::Unread;
        let d = temp_dir("data-files");
        let doc = d.join("doc.rin");
        let doc = doc.to_str();
        fs::write(d.join("s.csv"), "a,b\n1,2\n").unwrap();
        assert_eq!(read_data(doc, "s.csv").unwrap(), b"a,b\n1,2\n");
        let f = fs::File::create(d.join("big.csv")).unwrap();
        let limit = rinee_core::csv::MAX_BYTES as u64;
        f.set_len(limit).unwrap();
        assert_eq!(read_data(doc, "big.csv").unwrap().len() as u64, limit);
        f.set_len(limit + 1).unwrap();
        assert_eq!(read_data(doc, "big.csv"), Err(Unread::TooLarge));
        // Not there, not a file, outside the folder, or a document not saved.
        fs::create_dir_all(d.join("folder.csv")).unwrap();
        for path in ["gone.csv", "folder.csv", "../s.csv"] {
            assert_eq!(read_data(doc, path), Err(Unread::Missing), "{path}");
        }
        assert_eq!(read_data(None, "s.csv"), Err(Unread::Missing));
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn data_files_are_regular_files_in_the_documents_folder() {
        use rinee_core::charts::Unread;
        let d = temp_dir("data-links");
        let outside = temp_dir("data-outside");
        fs::write(outside.join("secret.csv"), "a\n1\n").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.csv"), d.join("peek.csv")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", d.join("zero.csv")).unwrap();
        let fifo = d.join("pipe.csv");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let doc = d.join("doc.rin");
        for path in ["peek.csv", "zero.csv", "pipe.csv"] {
            assert_eq!(read_data(doc.to_str(), path), Err(Unread::Missing), "{path}");
        }
        // A device opened where a file was found is not read.
        assert!(read_at_most(fs::File::open("/dev/zero").unwrap(), 16).is_err());
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_for_a_link_once_found_is_not_read_through_it() {
        let d = temp_dir("read-swapped");
        let outside = temp_dir("read-swapped-outside");
        fs::write(outside.join("secret.csv"), "a\n1\n").unwrap();
        let p = d.join("s.csv");
        fs::write(&p, "a\n2\n").unwrap();
        let found = fs::symlink_metadata(&p).unwrap();
        assert!(open_as_found(fs::OpenOptions::new().read(true), &p, &found).unwrap().is_some());
        // Swapped for a link out of the folder once it was found.
        fs::remove_file(&p).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.csv"), &p).unwrap();
        assert!(open_as_found(fs::OpenOptions::new().read(true), &p, &found).unwrap().is_none());
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[cfg(unix)]
    #[test]
    fn links_out_of_the_documents_folder_are_not_followed() {
        let d = temp_dir("own-links");
        fs::create_dir_all(d.join("doc/assets")).unwrap();
        fs::write(d.join("secret.png"), "outside").unwrap();
        fs::write(d.join("doc/assets/a.png"), "inside").unwrap();
        let root = d.join("doc");
        std::os::unix::fs::symlink("assets/a.png", root.join("in.png")).unwrap();
        std::os::unix::fs::symlink("../secret.png", root.join("out.png")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", root.join("zero.png")).unwrap();
        std::os::unix::fs::symlink("..", root.join("up")).unwrap();
        assert!(own_file(&root, "in.png").unwrap().0.ends_with("doc/assets/a.png"));
        // A link in the folder shows as the type its name says.
        fs::write(root.join("assets/blob"), "png bytes").unwrap();
        std::os::unix::fs::symlink("assets/blob", root.join("photo.png")).unwrap();
        let src = image_src(root.join("a.rin").to_str(), "photo.png").unwrap().src;
        assert!(src.starts_with("data:image/png;base64,"), "{src}");
        // Refused by what the link says, before anything it names is touched.
        std::os::unix::fs::symlink("//host/share/a.png", root.join("share.png")).unwrap();
        std::os::unix::fs::symlink("/no/such/folder/a.png", root.join("absolute.png")).unwrap();
        std::os::unix::fs::symlink("loop.png", root.join("loop.png")).unwrap();
        for url in ["out.png", "zero.png", "up/secret.png", "assets", "share.png", "absolute.png", "loop.png"] {
            let err = own_file(&root, url).unwrap_err();
            assert!(err.ends_with("is not a file in the document's folder"), "{url}: {err}");
        }
        fs::remove_dir_all(d).ok();
    }
}
