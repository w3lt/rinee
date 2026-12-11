//! References and what they name: `@ref(label)`s, labels, footnotes and
//! `#anchor` links.

use std::collections::{BTreeMap, BTreeSet};

use crate::Diagnostic;
use crate::ast::{BlockKind, ContainerKind, Document, InlineKind, each_block, each_inline};
use crate::semantics::Semantics;

/// What is wrong with what the document refers to, by what it means.
pub(crate) fn check(doc: &Document, semantics: &Semantics, out: &mut Vec<Diagnostic>) {
    labels(doc, semantics, out);
    footnotes(doc, semantics, out);
    let anchors = semantics.anchor_index();
    each_inline(&doc.blocks, &mut |i| match &i.kind {
        InlineKind::Ref(label) if semantics.target(label).is_none() => out.push(
            Diagnostic::error(i.span.clone(), format!("nothing is labeled `{label}`"))
                .help(format!("label what this refers to with `{{#{label}}}`")),
        ),
        InlineKind::Link { url, .. } => {
            if let Some(anchor) = url.strip_prefix('#')
                && anchors.get(anchor).is_none()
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
fn labels(doc: &Document, semantics: &Semantics, out: &mut Vec<Diagnostic>) {
    let mut seen = BTreeSet::new();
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
    each_block(&doc.blocks, &mut |b| match &b.kind {
        BlockKind::Container { kind: Some(kind), label: Some(_), .. }
            if kind.is_callout() || *kind == ContainerKind::Proof =>
        {
            let what = format!("a `{}` block isn't numbered, so it can't be referred to", kind.name());
            unreachable.push((b.span.clone(), what));
        }
        _ => {}
    });
    for (within, what) in unreachable {
        // The first label written in it is its own. Labels are in source
        // order.
        let first = doc.labels.partition_point(|l| l.span.start < within.start);
        if let Some(l) = doc.labels.get(first).filter(|l| within.contains(&l.span.start))
            && semantics.target(&l.name).is_none()
        {
            out.push(Diagnostic::error(l.span.clone(), what).help("remove the label"));
        }
    }
}

/// Footnote references with no note, notes given twice, and notes nothing
/// refers to.
fn footnotes(doc: &Document, semantics: &Semantics, out: &mut Vec<Diagnostic>) {
    let mut defined: BTreeMap<&str, usize> = BTreeMap::new();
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
            } else if semantics.footnote(id).is_none_or(|f| f.number.is_none()) {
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
        let analysis = crate::analyze(src);
        (analysis.diagnostics().iter())
            .map(|d| (d.is_error(), src[d.span.clone()].to_owned(), d.message.clone()))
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
            "@callout(note) {#n}\n@title(N)\nx\n@end(callout)\n\n@callout(theorem) {#t}\n@title(T)\ny\n@end(callout)\n\n\
             See @ref(t).",
        );
        let spans: Vec<&str> = d.iter().map(|(_, s, _)| s.as_str()).collect();
        assert_eq!(spans, ["{#n}"], "{d:?}");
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

    #[test]
    fn hash_links_find_their_heading_without_a_search() {
        // Each link searched every heading.
        let n = 50_000;
        let headings: String = (0..n).map(|i| format!("# h{i}\n\n")).collect();
        let links: String = (0..n).map(|i| format!("[x](#h{i})\n\n")).collect();
        let src = format!("{headings}{links}[x](#gone)");
        let t = std::time::Instant::now();
        let d = found(&src);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!(d, [(true, "[x](#gone)".into(), "no heading is labeled or titled `#gone`".into())]);
    }
}
