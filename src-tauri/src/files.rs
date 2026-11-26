//! Reading and writing documents and loading images for the editor.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Images larger than this are not shown inline in the editor.
const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

/// Reads a document, normalizing line endings to `\n`.
pub fn read_document(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Writes a file atomically: a crash mid-write never leaves it truncated.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().ok_or("Invalid file name")?.to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.rinee-tmp"));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    result.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Cannot save {}: {e}", path.display())
    })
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
    let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > MAX_IMAGE_BYTES {
        return Err(format!("{} is too large to preview", path.display()));
    }
    let mime = mime_for(&path).ok_or_else(|| format!("{} is not a supported image", path.display()))?;
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("data:{mime};base64,{}", base64(&bytes)))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rinee-files-{name}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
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
        let p = d.join("a.md");
        fs::write(&p, "\u{feff}a\r\nb\rc").unwrap();
        assert_eq!(read_document(&p).unwrap(), "a\nb\nc");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn atomic_write_replaces_contents() {
        let d = temp_dir("write");
        let p = d.join("a.md");
        fs::write(&p, "old").unwrap();
        write_atomic(&p, b"new").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn images_resolve_relative_to_document() {
        let d = temp_dir("img");
        fs::write(d.join("my pic.svg"), "<svg/>").unwrap();
        let doc = d.join("doc.md");
        let src = image_src(doc.to_str(), "my%20pic.svg").unwrap();
        assert!(src.starts_with("data:image/svg+xml;base64,"));
        assert!(image_src(doc.to_str(), "missing.png").is_err());
        assert_eq!(image_src(None, "https://x.y/a.png").unwrap(), "https://x.y/a.png");
        fs::remove_dir_all(d).ok();
    }
}
