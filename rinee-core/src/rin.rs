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
        // An address made of a path reads back as an image of that path.
        let analysis = rinc::analyze(format!("![]({})", address("a (b).png")));
        let doc = analysis.document();
        let BlockKind::Figure { image, .. } = &doc.blocks[0].kind else { panic!("{doc:?}") };
        assert!(matches!(&image.kind, InlineKind::Image { url, .. } if local_path(url) == "a (b).png"));
    }
}
