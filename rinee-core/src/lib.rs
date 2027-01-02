//! rinee-core: the document model, editing engine and PDF export. Documents
//! are written in Rin, which rinc parses.

pub mod cell_patch;
pub mod charts;
pub mod cite;
pub mod color;
pub mod csv;
pub mod diagnostics;
pub mod drawings;
pub mod edit;
pub mod emoji;
pub mod export;
pub mod find;
pub mod highlight;
pub mod html;
pub mod interact;
pub mod locale;
pub mod math;
pub mod outline;
pub mod pdf;
pub mod plots;
pub mod quick_open;
pub mod quotes;
pub mod readable;
pub mod refs;
pub mod rin;
pub mod session;
pub mod sources;
pub mod starters;
pub mod table_edit;
pub mod tables;
pub mod templates;

pub use diagnostics::{Diagnostic, Severity};
pub use rinc;
pub use session::{EditKind, Selection};

/// A document showing Rin, for the Help menu.
pub const GUIDE: &str = include_str!("guide.rin");

#[cfg(test)]
mod guide_tests {
    use rinc::ast::{Block, BlockKind, Inline, InlineKind};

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
                BlockKind::Quote(bs) | BlockKind::FootnoteDef { blocks: bs, .. } => refs(bs, out),
                BlockKind::Container { title, blocks, .. } => {
                    if let Some(title) = title {
                        inl(&title.content, out);
                    }
                    refs(blocks, out);
                }
                BlockKind::List(l) => l.items.iter().for_each(|it| refs(&it.blocks, out)),
                BlockKind::DefList(items) => {
                    items.iter().flat_map(rinc::ast::DefItem::parts).for_each(|bs| refs(bs, out))
                }
                _ => {}
            }
        }
    }

    #[test]
    fn the_guide_refers_only_to_what_it_defines() {
        let analysis = rinc::analyze(super::GUIDE);
        let doc = analysis.document();
        let targets = crate::refs::targets(&analysis);
        let mut used = Vec::new();
        refs(&doc.blocks, &mut used);
        assert!(used.len() >= 5, "{used:?}");
        for label in used {
            assert!(targets.contains_key(&label), "@{label} has no target");
        }
    }
}
