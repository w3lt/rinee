//! The text a reader sees, without markup, and its words: what the
//! status bar counts.

use rinc::ast::{Block, BlockKind, Caption, CellPlace, DefItem, Document, plain_text};

/// The text a reader sees, one block a line: no markup, front matter or
/// formulas set apart. Words and characters are counted in it.
pub fn text(doc: &Document) -> String {
    of_blocks(&doc.blocks)
}

/// The text a reader sees in `bs`, as [`text`].
pub fn of_blocks(bs: &[Block]) -> String {
    fn blocks(bs: &[Block], out: &mut Vec<String>) {
        for b in bs {
            match &b.kind {
                BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => out.push(plain_text(i)),
                BlockKind::Figure(f) => out.extend(f.caption.as_ref().map(Caption::plain_text)),
                BlockKind::Chart(c) => out.extend(c.caption.as_ref().map(Caption::plain_text)),
                BlockKind::Plot(p) => out.extend(p.caption.as_ref().map(Caption::plain_text)),
                BlockKind::CodeBlock { code, .. } => out.push(code.trim_end().to_owned()),
                BlockKind::Quote(inner) | BlockKind::FootnoteDef { blocks: inner, .. } => blocks(inner, out),
                BlockKind::List(l) => l.items.iter().for_each(|it| blocks(&it.blocks, out)),
                BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| blocks(bs, out)),
                BlockKind::Table(t) => {
                    out.extend(t.caption.as_ref().map(Caption::plain_text));
                    // What a file holds isn't the document's text.
                    for row in t.grid().into_iter().flat_map(|g| &g.rows) {
                        let cells = row
                            .cells
                            .iter()
                            .filter(|c| matches!(c.place, CellPlace::Own { .. }))
                            .map(|c| plain_text(&c.content));
                        out.push(cells.collect::<Vec<_>>().join(" "));
                    }
                }
                BlockKind::Container { title, blocks: inner, .. } => {
                    out.extend(title.as_ref().map(|t| plain_text(&t.content)));
                    blocks(inner, out);
                }
                BlockKind::MathBlock { .. }
                | BlockKind::ThematicBreak
                | BlockKind::PageBreak
                | BlockKind::Source(_)
                | BlockKind::References => {}
            }
        }
    }
    let mut out = Vec::new();
    blocks(bs, &mut out);
    out.retain(|l| !l.trim().is_empty());
    out.join("\n")
}

/// Words as a word processor counts them: runs between spaces that hold a
/// letter or digit (a lone `—` is none), and each Chinese or Japanese
/// character on its own, those scripts having no spaces.
pub fn word_count(text: &str) -> usize {
    fn own_word(c: char) -> bool {
        matches!(c as u32,
            0x3040..=0x30FF       // Hiragana, Katakana
            | 0x3400..=0x4DBF     // CJK Extension A
            | 0x4E00..=0x9FFF     // CJK Unified Ideographs
            | 0xF900..=0xFAFF     // CJK Compatibility Ideographs
            | 0x20000..=0x3FFFF) // CJK Extensions B and on
    }
    let mut words = 0;
    for token in text.split_whitespace() {
        let mut in_word = false;
        for c in token.chars() {
            if own_word(c) {
                words += 1;
                in_word = false;
            } else if c.is_alphanumeric() {
                if !in_word {
                    words += 1;
                    in_word = true;
                }
            } else if in_word && !matches!(c, '\'' | '’' | '-' | '.' | ',' | '_' | '@' | '/' | ':') {
                // Punctuation inside a word (it's, e-mail, 1.5) keeps it one.
                in_word = false;
            }
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_counted_as_a_word_processor_does() {
        assert_eq!(word_count("It's a well-known fact — 1.5 times, e.g. so."), 8);
        assert_eq!(word_count("  "), 0);
        assert_eq!(word_count("Tiếng Việt có dấu"), 4);
        // Each Chinese or Japanese character is a word; Korean has spaces.
        assert_eq!(word_count("我爱你。"), 3);
        assert_eq!(word_count("日本語のテキスト"), 8);
        assert_eq!(word_count("Rust语言"), 3);
        assert_eq!(word_count("한국어 문장"), 2);
    }

    #[test]
    fn readable_text_leaves_the_markup_out() {
        let src = "---\ntitle: T\n---\n# Cover\n\n\\newpage\n\n- **Bold** [link](x.md) and `code`\n- [x] done\n\n> quoted\n\n@table(caption=\"Speeds\")\n@header(a; b)\n@row(1; <)\n@end(table)\n\n@callout(tip)\n@title(Hint)\nSay $x$.[^n]\n@end(callout)\n\n[^n]: A note.\n\n@math()\nx^2\n@end(math)\n\n@code()\nfn f()\n@end(code)\n";
        assert_eq!(
            text(rinc::analyze(src).document()),
            "Cover\nBold link and code\ndone\nquoted\nSpeeds\na b\n1\nHint\nSay x.\nA note.\nfn f()"
        );
    }
}
