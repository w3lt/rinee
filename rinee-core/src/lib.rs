//! rinee-core: the document model, editing engine and Typst export. Documents
//! are written in Rin, which rinc parses.

pub mod ast;
pub mod block;
pub mod buffer;
pub mod color;
pub mod diagram;
pub mod docx;
pub mod edit;
pub mod emoji;
pub mod export;
pub mod find;
pub mod highlight;
pub mod html;
pub mod inline;
pub mod latex;
pub mod locale;
pub mod markdown;
pub mod omml;
pub mod outline;
pub mod paste;
pub mod quick_open;
pub mod quotes;
pub mod refs;
pub mod rin;
pub mod starters;
pub mod templates;
pub mod to_latex;
pub mod typst;

pub use buffer::{Buffer, EditKind, Selection};
pub use color::Color;
pub use rin::parse;
pub use typst::{to_typst, to_typst_with};

/// A document showing rinee's Markdown, for the Help menu.
pub const GUIDE: &str = include_str!("guide.md");

#[cfg(test)]
mod guide_tests {
    use crate::ast::{Block, BlockKind, Inline, InlineKind};

    fn refs(blocks: &[Block], out: &mut Vec<String>) {
        fn inl(i: &[Inline], out: &mut Vec<String>) {
            for x in i {
                match &x.kind {
                    InlineKind::Ref(l) => out.push(l.clone()),
                    _ => inl(x.children(), out),
                }
            }
        }
        for b in blocks {
            match &b.kind {
                BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => inl(i, out),
                BlockKind::Quote(bs)
                | BlockKind::FootnoteDef { blocks: bs, .. }
                | BlockKind::Aligned { blocks: bs, .. } => refs(bs, out),
                BlockKind::Container { title, blocks, .. } => {
                    inl(title, out);
                    refs(blocks, out);
                }
                BlockKind::List(l) => l.items.iter().for_each(|it| refs(&it.blocks, out)),
                BlockKind::DefList(items) => {
                    items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| refs(bs, out))
                }
                _ => {}
            }
        }
    }

    #[test]
    fn the_guide_refers_only_to_what_it_defines() {
        let doc = crate::parse(super::GUIDE);
        let targets = crate::refs::targets(&doc);
        let mut used = Vec::new();
        refs(&doc.blocks, &mut used);
        assert!(used.len() >= 5, "{used:?}");
        for label in used {
            assert!(targets.contains_key(&label), "@{label} has no target");
        }
    }
}
