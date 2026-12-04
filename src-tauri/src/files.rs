//! Reading and writing documents and loading images for the editor.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Documents larger than this are not opened: no hand-written document is
/// near it, and the editor would hang on one.
const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;

/// Images larger than this are not read: not shown inline in the editor,
/// copied in, or drawn in a PDF.
pub const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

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
    let size = fs::metadata(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?.len();
    if size > MAX_DOCUMENT_BYTES {
        let mb = |n: u64| n.div_ceil(1024 * 1024);
        return Err(format!(
            "{} is too large to open ({} MB; rinee opens documents up to {} MB).",
            path.display(),
            mb(size),
            mb(MAX_DOCUMENT_BYTES)
        ));
    }
    let bytes = fs::read(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|t| !t.contains('\0'))
        .ok_or_else(|| format!("{} is not UTF-8 text", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The folders and the documents in `dir`, each by name as people sort
/// them; hidden ones are left out.
pub fn folder_entries(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    entries(dir, &|ext| ext == "rin")
}

/// The folders in `dir` and its files whose (lowercase) extension `keep`
/// takes, each sorted by name, hidden ones left out.
fn entries(dir: &Path, keep: &dyn Fn(&str) -> bool) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return (Vec::new(), Vec::new()) };
    let (mut folders, mut docs) = (Vec::new(), Vec::new());
    for p in entries.filter_map(Result::ok).map(|e| e.path()) {
        if p.file_name().and_then(|n| n.to_str()).is_none_or(|n| n.starts_with('.')) {
            continue;
        }
        let ext = p.extension().and_then(|e| e.to_str()).map(str::to_lowercase);
        if p.is_dir() {
            folders.push(p);
        } else if ext.as_deref().is_some_and(keep) && p.is_file() {
            docs.push(p);
        }
    }
    let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for list in [&mut folders, &mut docs] {
        list.sort_by(|p, q| natural_order(&name(p), &name(q)));
    }
    (folders, docs)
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
/// out, and no deeper than 8 folders.
pub fn documents_under(dir: &Path, limit: usize) -> Vec<PathBuf> {
    files_under(dir, limit, &|ext| ext == "rin")
}

/// The pictures in `dir` and the folders under it, as `documents_under`
/// finds documents, for an image's address.
pub fn images_under(dir: &Path, limit: usize) -> Vec<PathBuf> {
    files_under(dir, limit, &|ext| matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp"))
}

fn files_under(dir: &Path, limit: usize, keep: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..=8 {
        let mut next = Vec::new();
        for d in &level {
            let (folders, docs) = entries(d, keep);
            for doc in docs {
                if found.len() == limit {
                    return found;
                }
                found.push(doc);
            }
            next.extend(folders);
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    found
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

/// Writes a file atomically: a crash mid-write never leaves it truncated.
/// A file made read-only is left alone, and one replaced keeps its
/// permissions. Through a symbolic link it writes the file linked to, and
/// the link stays.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let linked = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = if linked { fs::canonicalize(path).ok() } else { None };
    let path = target.as_deref().unwrap_or(path);
    let name = path.file_name().ok_or("Invalid file name")?.to_string_lossy();
    let old = fs::metadata(path).ok();
    if old.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(format!("Cannot save {}: the file is read-only. Save As saves a copy.", path.display()));
    }
    // A writable file in a folder that isn't (no room for the temporary
    // copy) is written in place, as other editors do.
    let in_place = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).truncate(true).open(path)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    let mut tmp = None;
    let result = (|| {
        let (made, mut f) = match new_beside(path, &name) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && old.is_some() => return in_place(),
            made => made?,
        };
        let made = tmp.insert(made);
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Some(old) = &old {
            fs::set_permissions(&*made, old.permissions())?;
        }
        fs::rename(&*made, path)
    })();
    result.map_err(|e| {
        if let Some(tmp) = &tmp {
            let _ = fs::remove_file(tmp);
        }
        format!("Cannot save {}: {e}", path.display())
    })
}

/// A new, hidden file beside `path`, whose name is `name`, for its next
/// contents. Its name can't be foreseen, and it must not exist yet, so
/// nothing put there before, such as a link to another file, is written
/// through.
fn new_beside(path: &Path, name: &str) -> std::io::Result<(PathBuf, fs::File)> {
    use std::hash::{BuildHasher, Hasher};
    let mut taken = None;
    for attempt in 0..16u32 {
        // Seeded at random for each process, and differently each time.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u32(attempt);
        let tmp = path.with_file_name(format!(".{name}.{:016x}.rinee-tmp", h.finish()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => taken = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(taken.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))
}

/// The folder relative paths in a document resolve against.
pub fn document_root(doc_path: Option<&str>) -> PathBuf {
    doc_path
        .map(Path::new)
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir()))
}

/// `O_NONBLOCK` as `<fcntl.h>` gives it: `0x00000004` in the macOS SDK's
/// `sys/fcntl.h`, and `(1 << 11)` in Linux's
/// `include/uapi/asm-generic/fcntl.h`, which x86_64 and arm64 take
/// unchanged. Other Unix targets don't build until theirs is added here.
#[cfg(all(target_os = "macos", any(target_arch = "aarch64", target_arch = "x86_64")))]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "x86_64")))]
const O_NONBLOCK: i32 = 1 << 11;
#[cfg(all(
    unix,
    not(any(
        all(target_os = "macos", any(target_arch = "aarch64", target_arch = "x86_64")),
        all(target_os = "linux", any(target_arch = "aarch64", target_arch = "x86_64")),
    ))
))]
compile_error!("O_NONBLOCK is not known for this target: add its value from the platform's <fcntl.h>");

/// The file at `path`, opened for reading, and its metadata: a file only.
/// On Unix the open doesn't wait, so a pipe put at `path` after it was
/// checked is refused rather than waited on for a writer. A file reads
/// the same without waiting.
fn open_file(path: &Path) -> std::io::Result<(fs::File, fs::Metadata)> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, O_NONBLOCK);
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a file"));
    }
    Ok((file, meta))
}

/// The bytes of the image file at `path`, if it is a file of at most
/// `MAX_IMAGE_BYTES`, as [`read_file`] reads it.
pub fn read_image(path: &Path) -> std::io::Result<Vec<u8>> {
    read_file(path, MAX_IMAGE_BYTES)
}

/// The bytes of the file at `path`, if it is a file of at most `max`
/// bytes. A pipe or device is refused, which could wait or never end; one
/// not a file by its path isn't even opened. Room for it is asked for, so
/// a size there is no memory for is an error rather than an abort, and a
/// file that grows meanwhile is read no further than `max`.
pub fn read_file(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a file"));
    }
    let (file, meta) = open_file(path)?;
    if meta.len() > max {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(usize::try_from(meta.len()).unwrap_or(usize::MAX)).map_err(std::io::Error::other)?;
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// A URL the webview can display for an image referenced by a document:
/// web URLs pass through, local files become data URLs.
pub fn image_src(doc_path: Option<&str>, url: &str) -> Result<String, String> {
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("data:") {
        return Ok(url.to_owned());
    }
    let local = url.strip_prefix("file://").unwrap_or(url);
    let local = percent_decode(local);
    let path = Path::new(&local);
    let path = if path.is_absolute() { path.to_path_buf() } else { document_root(doc_path).join(path) };
    let mime = mime_for(&path).ok_or_else(|| format!("{} is not a supported image", path.display()))?;
    let bytes = read_image(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{} was not found", path.display()),
        std::io::ErrorKind::FileTooLarge => format!("{} is too large to preview", path.display()),
        _ => format!("{}: {e}", path.display()),
    })?;
    Ok(format!("data:{mime};base64,{}", base64(&bytes)))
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

/// Makes an image file usable from the document: files inside the
/// document's folder are referenced where they are, others are copied into
/// its assets folder. Returns the path relative to the document.
pub fn import_image(doc_path: &str, src: &Path) -> Result<String, String> {
    if mime_for(src).is_none() {
        return Err(format!("{} is not a supported image", src.display()));
    }
    let root = document_root(Some(doc_path));
    let canonical = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if let Ok(rel) = canonical(src).strip_prefix(canonical(&root)) {
        return Ok(relative_url(rel));
    }
    let bytes = read_image(src).map_err(|e| match e.kind() {
        std::io::ErrorKind::FileTooLarge => format!("{} is too large", src.display()),
        _ => format!("{}: {e}", src.display()),
    })?;
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    save_asset(doc_path, &name, &bytes)
}

/// Writes `bytes` into the assets folder under a free variant of `name`.
fn save_asset(doc_path: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    let dir = document_root(Some(doc_path)).join(ASSETS_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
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

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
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
        for f in ["a.rin", "x/b.rin", "x/y/c.rin", ".hidden/d.rin", "x/notes.md", "x/Shot.PNG", "img/a.svg"] {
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
        fs::remove_dir_all(d).ok();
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
        assert_eq!(import_image(&doc, &dir.join("figs/a b.png")).unwrap(), "figs/a b.png");
        assert_eq!(import_image(&doc, &outside.join("chart.svg")).unwrap(), "assets/chart.svg");
        assert_eq!(fs::read(dir.join("assets/chart.svg")).unwrap(), b"<svg/>");
        assert!(import_image(&doc, &outside.join("notes.txt")).is_err());
        fs::remove_dir_all(dir).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%20b%2Fc"), "a b/c");
        assert_eq!(percent_decode("%E4%B8%96"), "世");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%世界"), "%世界");
        assert_eq!(percent_decode("%zz"), "%zz");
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
    fn atomic_write_goes_through_symbolic_links() {
        let d = temp_dir("link");
        fs::create_dir_all(d.join("real")).unwrap();
        let real = d.join("real/notes.rin");
        fs::write(&real, "old").unwrap();
        let link = d.join("notes.rin");
        std::os::unix::fs::symlink("real/notes.rin", &link).unwrap();
        write_atomic(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link was replaced");
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(fs::read_dir(d.join("real")).unwrap().count(), 1, "temp file left behind");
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

    #[test]
    fn images_resolve_relative_to_document() {
        let d = temp_dir("img");
        fs::write(d.join("my pic.svg"), "<svg/>").unwrap();
        let doc = d.join("doc.rin");
        let src = image_src(doc.to_str(), "my%20pic.svg").unwrap();
        assert!(src.starts_with("data:image/svg+xml;base64,"));
        let missing = image_src(doc.to_str(), "missing.png").unwrap_err();
        assert!(missing.ends_with("missing.png was not found"), "{missing}");
        assert_eq!(image_src(None, "https://x.y/a.png").unwrap(), "https://x.y/a.png");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn images_are_read_only_from_files_up_to_the_limit() {
        let d = temp_dir("img-limit");
        let doc = d.join("doc.rin");
        let at_limit = fs::File::create(d.join("full.png")).unwrap();
        at_limit.set_len(MAX_IMAGE_BYTES).unwrap();
        assert_eq!(read_image(&d.join("full.png")).unwrap().len() as u64, MAX_IMAGE_BYTES);
        at_limit.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        assert_eq!(read_image(&d.join("full.png")).unwrap_err().kind(), std::io::ErrorKind::FileTooLarge);
        let big = image_src(doc.to_str(), "full.png").unwrap_err();
        assert!(big.ends_with("full.png is too large to preview"), "{big}");
        fs::create_dir(d.join("folder.png")).unwrap();
        assert!(image_src(doc.to_str(), "folder.png").is_err());
        fs::remove_dir_all(d).ok();
    }

    /// A pipe has no end to read to: it is refused, not waited on.
    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_read_as_an_image() {
        let d = temp_dir("img-pipe");
        let pipe = d.join("pipe.png");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        assert_eq!(read_image(&pipe).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        let elsewhere = temp_dir("img-pipe-doc");
        assert!(import_image(&elsewhere.join("doc.rin").to_string_lossy(), &pipe).is_err());
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(elsewhere).ok();
    }

    /// A pipe put where a file was checked is refused at once, not waited
    /// on for a writer.
    #[cfg(unix)]
    #[test]
    fn opening_a_pipe_does_not_wait() {
        let d = temp_dir("open-pipe");
        let pipe = d.join("pipe.png");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let (sent, opened) = std::sync::mpsc::channel();
        let path = pipe.clone();
        std::thread::spawn(move || sent.send(open_file(&path).map(|_| ()).map_err(|e| e.kind())));
        let opened = opened.recv_timeout(std::time::Duration::from_secs(5)).expect("the open waited for a writer");
        assert_eq!(opened, Err(std::io::ErrorKind::InvalidInput));
        fs::write(d.join("a.png"), b"png").unwrap();
        let (mut file, _) = open_file(&d.join("a.png")).unwrap();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"png");
        fs::remove_dir_all(d).ok();
    }
}
