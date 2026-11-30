//! Rin documents, parsed by rinc into rinee's document model.

use rinc::ast as rin;

use crate::ast::*;
use crate::color::Color;

/// Parses a Rin document. Line endings must be `\n`.
pub fn parse(src: &str) -> Document {
    let doc = rinc::parse(src);
    Document {
        front_matter: doc.front_matter,
        blocks: blocks(doc.blocks),
        labels: doc.labels,
        diagnostics: doc.diagnostics,
    }
}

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

fn blocks(bs: Vec<rin::Block>) -> Vec<Block> {
    bs.into_iter().map(block).collect()
}

fn block(b: rin::Block) -> Block {
    let kind = match b.kind {
        rin::BlockKind::Paragraph(i) => BlockKind::Paragraph(inlines(i)),
        rin::BlockKind::Heading { level, content, label } => {
            BlockKind::Heading { level, content: inlines(content), label }
        }
        rin::BlockKind::Figure { image, label } => BlockKind::Figure { image: inline(image), label },
        rin::BlockKind::CodeBlock { lang, code, code_span } => BlockKind::CodeBlock { lang, code, code_span },
        rin::BlockKind::MathBlock { math, lines, label } => BlockKind::MathBlock { math, lines, label },
        rin::BlockKind::Quote(bs) => BlockKind::Quote(blocks(bs)),
        rin::BlockKind::List(l) => BlockKind::List(List {
            ordered: l.ordered,
            start: l.start,
            tight: l.tight,
            items: l
                .items
                .into_iter()
                .map(|it| ListItem { span: it.span, marker: it.marker, task: it.task, blocks: blocks(it.blocks) })
                .collect(),
        }),
        rin::BlockKind::DefList(items) => BlockKind::DefList(
            items
                .into_iter()
                .map(|it| DefItem {
                    term: block(it.term),
                    defs: it
                        .defs
                        .into_iter()
                        .map(|d| Definition { span: d.span, marker: d.marker, blocks: blocks(d.blocks) })
                        .collect(),
                })
                .collect(),
        ),
        rin::BlockKind::Table(t) => BlockKind::Table(Table {
            aligns: t.aligns.into_iter().map(align).collect(),
            header: cells(t.header),
            rows: t.rows.into_iter().map(cells).collect(),
            caption: t.caption.map(inlines),
            label: t.label,
        }),
        rin::BlockKind::Container { kind, title, label, blocks: bs } => {
            BlockKind::Container { kind: container_kind(kind), title: inlines(title), label, blocks: blocks(bs) }
        }
        rin::BlockKind::FootnoteDef { id, blocks: bs } => BlockKind::FootnoteDef { id, blocks: blocks(bs) },
        rin::BlockKind::ThematicBreak => BlockKind::ThematicBreak,
        rin::BlockKind::PageBreak => BlockKind::PageBreak,
        rin::BlockKind::References => BlockKind::References,
        rin::BlockKind::Source(s) => {
            BlockKind::Source(Source { id: s.id, id_span: s.id_span, fields: s.fields.into_iter().map(arg).collect() })
        }
    };
    Block { kind, span: b.span }
}

fn align(a: rin::Align) -> Align {
    match a {
        rin::Align::Left => Align::None,
        rin::Align::Center => Align::Center,
        rin::Align::Right => Align::Right,
    }
}

fn cells(row: Vec<rin::Cell>) -> Vec<Cell> {
    row.into_iter()
        .map(|c| Cell {
            span: c.span,
            content: inlines(c.content),
            merge: match c.merge {
                rin::Merge::None => Merge::None,
                rin::Merge::Left => Merge::Left,
                rin::Merge::Up => Merge::Up,
            },
        })
        .collect()
}

fn container_kind(k: rin::ContainerKind) -> ContainerKind {
    match k {
        rin::ContainerKind::Note => ContainerKind::Note,
        rin::ContainerKind::Tip => ContainerKind::Tip,
        rin::ContainerKind::Warning => ContainerKind::Warning,
        rin::ContainerKind::Important => ContainerKind::Important,
        rin::ContainerKind::Caution => ContainerKind::Caution,
        rin::ContainerKind::Details => ContainerKind::Details,
        rin::ContainerKind::Theorem => ContainerKind::Theorem,
        rin::ContainerKind::Lemma => ContainerKind::Lemma,
        rin::ContainerKind::Definition => ContainerKind::Definition,
        rin::ContainerKind::Proof => ContainerKind::Proof,
        rin::ContainerKind::Example => ContainerKind::Example,
    }
}

fn inlines(is: Vec<rin::Inline>) -> Vec<Inline> {
    is.into_iter().map(inline).collect()
}

fn arg(a: rin::Arg) -> Arg {
    Arg { key: a.key, value: value(a.value), span: a.span }
}

fn value(v: rin::Value) -> Value {
    use rin::ValueKind as R;
    let kind = match v.kind {
        R::Name(n) => ValueKind::Name(n),
        R::Str(s) => ValueKind::Str(s),
        R::Number(n) => ValueKind::Number(n),
        R::List(items) => ValueKind::List(items.into_iter().map(value).collect()),
        R::Call { name, args } => ValueKind::Call { name, args: args.into_iter().map(arg).collect() },
        R::Format(i) => ValueKind::Format(inlines(i)),
    };
    Value { kind, span: v.span }
}

fn inline(i: rin::Inline) -> Inline {
    use rin::InlineKind as R;
    let kind = match i.kind {
        R::Text(t) => InlineKind::Text(t),
        R::Escape(c) => InlineKind::Escape(c),
        R::SoftBreak => InlineKind::SoftBreak,
        R::HardBreak => InlineKind::HardBreak,
        R::Code { code, content } => InlineKind::Code { code, content },
        R::Math { math, content } => InlineKind::Math { math, content },
        R::Emph(c) => InlineKind::Emph(inlines(c)),
        R::Strong(c) => InlineKind::Strong(inlines(c)),
        R::Strike(c) => InlineKind::Strike(inlines(c)),
        R::Highlight(c) => InlineKind::Highlight(inlines(c)),
        R::Sub(c) => InlineKind::Sub(inlines(c)),
        R::Sup(c) => InlineKind::Sup(inlines(c)),
        R::Color { color, background, children } => InlineKind::Color {
            color: Color { r: color.r, g: color.g, b: color.b, a: color.a },
            background,
            children: inlines(children),
        },
        R::Link { url, title, children } => InlineKind::Link { url, title, children: inlines(children) },
        R::Image { url, alt, title, attrs, id } => InlineKind::Image { url, alt, title, attrs, id },
        R::Ref(l) => InlineKind::Ref(l),
        R::Cite(cited) => InlineKind::Cite(
            cited
                .into_iter()
                .map(|c| Cited {
                    source: c.source,
                    source_span: c.source_span,
                    args: c.args.into_iter().map(arg).collect(),
                    span: c.span,
                })
                .collect(),
        ),
        R::FootnoteRef(id) => InlineKind::FootnoteRef(id),
    };
    Inline { kind, span: i.span }
}

#[cfg(test)]
mod tests {

    #[test]
    fn parse_diagnostics_carry_over() {
        let src = "Text $x + (y$.";
        let doc = crate::parse(src);
        let [d] = doc.diagnostics.as_slice() else { panic!("{:?}", doc.diagnostics) };
        assert!(d.is_error());
        assert_eq!(&src[d.span.clone()], "(");
    }
    use super::*;

    #[test]
    fn paths_and_addresses() {
        assert_eq!(address("my pics/a (1)<2>%.png"), "my%20pics/a%20%281%29%3C2%3E%25.png");
        assert_eq!(local_path("my%20pics/a%20%281%29%3C2%3E%25.png"), "my pics/a (1)<2>%.png");
        assert_eq!(address("日本 語.png"), "日本%20語.png");
        assert_eq!(local_path("%E4%B8%96 100% %zz"), "世 100% %zz");
        // An address made of a path reads back as an image of that path.
        let doc = parse(&format!("![]({})", address("a (b).png")));
        let BlockKind::Figure { image, .. } = &doc.blocks[0].kind else { panic!("{doc:?}") };
        assert!(matches!(&image.kind, InlineKind::Image { url, .. } if local_path(url) == "a (b).png"));
    }
}
