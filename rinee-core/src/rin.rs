//! Local files as Rin addresses them.

/// `path`, a file's path, as an address Rin reads: `%`, whitespace,
/// parentheses and angle brackets percent-encoded, which an address may
/// not hold as they are.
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

/// An image's path, as its string writes it, if it names a file of the
/// document's own, relative to its folder: nothing in it is decoded. It
/// stays in the folder: it can't start with `/` or `\`, go up with `..` or
/// name a drive or a stream with `:`, so a document shows and exports only
/// files it comes with, and never reaches a network share. It is on one
/// line, as a string is.
pub fn own_image_path(path: &str) -> Option<&str> {
    let inside = !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && !path.contains([':', '\n'])
        && path.split(['/', '\\']).all(|part| part != "..");
    inside.then_some(path)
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
    fn image_paths_are_taken_as_written() {
        for path in ["my pics/a (1)%20.png", "%2e%2e/x.png", "%5C%5Chost/a.png", "a..b/c.png", "assets\\a.png"] {
            assert_eq!(own_image_path(path), Some(path), "{path}");
        }
        let outside = [
            "",
            "/Users/me/a.png",
            "../a.png",
            "assets/../../a.png",
            "a\\..\\..\\b.png",
            "//host/share/a.png",
            "\\\\host\\share\\a.png",
            "C:\\a.png",
            "C:a.png",
            "file:///a.png",
            "a.png:stream",
            "a\nb.png",
        ];
        for path in outside {
            assert_eq!(own_image_path(path), None, "{path}");
        }
    }
}
