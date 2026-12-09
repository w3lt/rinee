//! Local files as Rin addresses them.

/// `path`, a file's path, as an address Rin reads: `%`, whitespace,
/// parentheses and angle brackets percent-encoded, which an address can't
/// hold as they are.
pub fn address(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_whitespace() || "%()<>".contains(c) {
            let mut buf = [0; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The path of the file a local address names: its `%xx` escapes decoded,
/// undoing [`address`].
pub fn local_path(url: &str) -> String {
    let b = url.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        if b[i] == b'%'
            && let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| url.to_owned())
}

/// The path, relative to the document's folder, of the file of its own a
/// local address names, decoded as [`local_path`]: `None` unless the path
/// [stays in that folder](inside).
pub fn own_path(url: &str) -> Option<String> {
    Some(local_path(url)).filter(|p| inside(p))
}

/// An image's path, as its string writes it, if it names a file of the
/// document's own: one that [stays in its folder](inside), and on one
/// line, as a string is. Nothing in it is decoded.
pub fn own_image_path(path: &str) -> Option<&str> {
    Some(path).filter(|p| inside(p) && !p.contains('\n'))
}

/// Whether `path`, relative to the document's folder, stays in it. It
/// can't start with `/` or `\`, go up with `..` or name a drive or a
/// stream with `:`, so a document shows and exports only files it comes
/// with, and never reaches a network share.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && !path.contains(':')
        && path.split(['/', '\\']).all(|part| part != "..")
}

#[cfg(test)]
mod tests {

    use super::*;
    use rinc::ast::{BlockKind, InlineKind};

    #[test]
    fn paths_and_addresses() {
        assert_eq!(address("my pics/a (1)<2>%.png"), "my%20pics/a%20%281%29%3C2%3E%25.png");
        assert_eq!(local_path("my%20pics/a%20%281%29%3C2%3E%25.png"), "my pics/a (1)<2>%.png");
        assert_eq!(address("日本 語.png"), "日本%20語.png");
        assert_eq!(local_path("%E4%B8%96 100% %zz"), "世 100% %zz");
        // An address made of a path reads back as a link to that path.
        let analysis = rinc::analyze(format!("[a]({})", address("a (b).rin")));
        let doc = analysis.document();
        let BlockKind::Paragraph(p) = &doc.blocks[0].kind else { panic!("{doc:?}") };
        assert!(matches!(&p[0].kind, InlineKind::Link { url, .. } if local_path(url) == "a (b).rin"), "{p:?}");
    }

    #[test]
    fn own_paths_stay_in_the_documents_folder() {
        for url in ["a.png", "assets/a%20b.png", "./a.png", "a..b/c.png", "assets\\a.png"] {
            assert!(own_path(url).is_some(), "{url}");
        }
        let outside = [
            "",
            "/Users/me/a.png",
            "../a.png",
            "assets/../../a.png",
            "%2E%2E/a.png",
            "a\\..\\..\\b.png",
            "//host/share/a.png",
            "\\\\host\\share\\a.png",
            "%5C%5Chost/share/a.png",
            "C:\\a.png",
            "C:a.png",
            "file:///a.png",
            "a.png:stream",
        ];
        for url in outside {
            assert_eq!(own_path(url), None, "{url}");
        }
    }

    #[test]
    fn image_paths_are_taken_as_written() {
        for path in ["my pics/a (1)%20.png", "%2e%2e/x.png", "%5C%5Chost/a.png", "a..b/c.png", "assets\\a.png"] {
            assert_eq!(own_image_path(path), Some(path), "{path}");
        }
        let outside =
            ["", "/x.png", "../x.png", "a\\..\\..\\b.png", "\\\\host\\a.png", "C:x.png", "a.png:s", "a\nb.png"];
        for path in outside {
            assert_eq!(own_image_path(path), None, "{path}");
        }
    }
}
