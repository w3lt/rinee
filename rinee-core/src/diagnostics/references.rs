//! References and what they name: `@ref(label)`s, labels, footnotes and
//! `#anchor` links.

use std::collections::{HashMap, HashSet};

use rinc::Diagnostic;

use crate::refs::Numbering;
use rinc::ast::{BlockKind, ContainerKind, Document, InlineKind, each_block, each_inline};

pub(super) fn check(analysis: &rinc::Analysis, numbering: &Numbering, out: &mut Vec<Diagnostic>) {
    let doc = analysis.document();
    labels(doc, numbering, out);
    footnotes(doc, numbering, out);
    let anchors = crate::outline::anchor_names(analysis);
    each_inline(&doc.blocks, &mut |i| match &i.kind {
        InlineKind::Ref(label) if !numbering.targets.contains_key(label) => out.push(
            Diagnostic::error(i.span.clone(), format!("nothing is labeled `{label}`"))
                .help(format!("label what this refers to with `{{#{label}}}`")),
        ),
        InlineKind::Link { url, .. } => {
            if let Some(anchor) = url.strip_prefix('#')
                && !anchors.contains(anchor)
            {
                out.push(
                    Diagnostic::error(i.span.clone(), format!("no heading is labeled or titled `#{anchor}`"))
                        .help("link to a heading's label, or to its title written as the outline shows it"),
                );
            }
        }
        _ => {}
    });
}

/// Labels given twice, and labels on what can't be referred to.
fn labels(doc: &Document, numbering: &Numbering, out: &mut Vec<Diagnostic>) {
    let mut seen = HashSet::new();
    for l in &doc.labels {
        if !seen.insert(&l.name) {
            out.push(
                Diagnostic::error(l.span.clone(), format!("`{}` labels something else already", l.name))
                    .help("give each label a name of its own"),
            );
        }
    }
    // Where a label stands that no `@` can reach.
    let mut unreachable = Vec::new();
    let mut figures = HashSet::new();
    each_block(&doc.blocks, &mut |b| match &b.kind {
        BlockKind::Container { kind, label: Some(_), .. } if kind.is_callout() || *kind == ContainerKind::Proof => {
            let what = format!("a `{}` block isn't numbered, so it can't be referred to", kind.name());
            unreachable.push((b.span.clone(), what));
        }
        BlockKind::Figure { image, .. } => {
            figures.insert(image.span.start);
        }
        _ => {}
    });
    each_inline(&doc.blocks, &mut |i| {
        if let InlineKind::Image { id: Some(_), .. } = &i.kind
            && !figures.contains(&i.span.start)
        {
            let what = "only an image alone in its paragraph is a figure, which a label can name".to_owned();
            unreachable.push((i.span.clone(), what));
        }
    });
    for (within, what) in unreachable {
        // The first label written in it is its own.
        if let Some(l) = doc.labels.iter().find(|l| within.contains(&l.span.start))
            && !numbering.targets.contains_key(&l.name)
        {
            out.push(Diagnostic::error(l.span.clone(), what).help("remove the label"));
        }
    }
}

/// Footnote references with no note, notes given twice, and notes nothing
/// refers to.
fn footnotes(doc: &Document, numbering: &Numbering, out: &mut Vec<Diagnostic>) {
    let mut defined: HashMap<&str, usize> = HashMap::new();
    each_block(&doc.blocks, &mut |b| {
        if let BlockKind::FootnoteDef { id, .. } = &b.kind {
            // `[^id]:`
            let head = b.span.start..b.span.start + id.len() + 4;
            let times = defined.entry(id).or_default();
            *times += 1;
            if *times > 1 {
                out.push(
                    Diagnostic::error(head, format!("the footnote `[^{id}]` is written twice"))
                        .help("give each footnote an id of its own"),
                );
            } else if numbering.footnotes.get(id.as_str()).is_none_or(|(n, _)| *n == 0) {
                out.push(
                    Diagnostic::warning(head, format!("nothing refers to the footnote `[^{id}]`"))
                        .help(format!("refer to it with `[^{id}]`, or remove it")),
                );
            }
        }
    });
    each_inline(&doc.blocks, &mut |i| {
        if let InlineKind::FootnoteRef(id) = &i.kind
            && !defined.contains_key(id.as_str())
        {
            out.push(
                Diagnostic::error(i.span.clone(), format!("there is no footnote `[^{id}]`"))
                    .help(format!("write it on a line of its own: `[^{id}]: …`")),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    fn found(src: &str) -> Vec<(bool, String, String)> {
        let analysis = rinc::analyze(src);
        super::super::check(&analysis)
            .into_iter()
            .map(|d| (d.is_error(), src[d.span.clone()].to_owned(), d.message))
            .collect()
    }

    #[test]
    fn a_reference_needs_a_label() {
        assert_eq!(
            found("# A {#sec-a}\n\nSee @ref(sec-a) and @ref(sec-b)."),
            [(true, "@ref(sec-b)".into(), "nothing is labeled `sec-b`".into())]
        );
    }

    #[test]
    fn a_label_is_given_once() {
        let d = found("# A {#x}\n\n# B {#x}\n\nSee @ref(x).");
        assert_eq!(d, [(true, "{#x}".into(), "`x` labels something else already".into())]);
    }

    #[test]
    fn a_label_must_be_reachable() {
        let d = found(
            "::: note N {#n}\nx\n:::\n\nText ![a](a.png){#img} here.\n\n::: theorem T {#t}\ny\n:::\n\nSee @ref(t).",
        );
        // (The image in text is also one the PDF doesn't draw.)
        let spans: Vec<&str> =
            d.iter().filter(|(_, _, m)| !m.starts_with("the PDF")).map(|(_, s, _)| s.as_str()).collect();
        assert_eq!(spans, ["{#n}", "#img"], "{d:?}");
    }

    #[test]
    fn footnotes_need_their_text_once_and_a_reference() {
        let d = found("A[^a] and B[^b].\n\n[^a]: One.\n\n[^a]: Again.\n\n[^c]: Unused.");
        assert_eq!(
            d,
            [
                (true, "[^b]".into(), "there is no footnote `[^b]`".into()),
                (true, "[^a]:".into(), "the footnote `[^a]` is written twice".into()),
                (false, "[^c]:".into(), "nothing refers to the footnote `[^c]`".into()),
            ]
        );
    }

    #[test]
    fn a_hash_link_needs_its_heading() {
        let d = found("# Next steps\n\n## Two {#two}\n\n[a](#next-steps) [b](#two) [c](#gone)");
        assert_eq!(d, [(true, "[c](#gone)".into(), "no heading is labeled or titled `#gone`".into())]);
    }
}
