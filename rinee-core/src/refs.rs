//! Reference targets: what `@ref(label)` points to and how it reads. rinc
//! numbers them; this puts them in the words of the document's language,
//! as the PDF writes them.

use std::collections::{BTreeMap, HashMap};

use rinc::Analysis;
use rinc::ast::{BlockKind, each_block};
use rinc::semantics::{Kind, Refers};

/// Something `@ref(label)` can refer to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// How a reference to it reads, e.g. "Table 2" or "Section 1.3".
    pub text: String,
    /// For a heading in a document without heading numbers, `text` is its
    /// title (such references link to the heading instead of numbering it).
    pub heading: bool,
}

/// The numbers of a document's numbered blocks and its reference targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbering {
    /// Reference targets by label.
    pub targets: HashMap<String, Target>,
    /// How each numbered block is labeled where it stands, by the offset its
    /// span starts at: "1.2" for a heading, "Table 1", "Figure 3", "(2)" for
    /// an equation, "Theorem 1".
    pub blocks: BTreeMap<usize, String>,
    /// Each footnote's number (0 for one nothing read refers to) and its
    /// text.
    pub footnotes: HashMap<String, (usize, String)>,
}

/// All reference targets by label. Headings are numbered only when the
/// front matter says `numbering: true`.
pub fn targets(analysis: &Analysis) -> HashMap<String, Target> {
    numbering(analysis).targets
}

/// The analyzed document's numbers, in the words of its language, as the
/// PDF writes them.
pub fn numbering(analysis: &Analysis) -> Numbering {
    let (doc, semantics) = (analysis.document(), analysis.semantics());
    let words = crate::locale::of(doc);
    let word = |kind: Kind| match kind {
        Kind::Heading => words.heading,
        Kind::Figure => words.figure,
        Kind::Table => words.table,
        Kind::Equation => words.equation,
        Kind::Environment(k) => crate::locale::container_name(k),
    };
    let dotted = |n: &[u32]| n.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    let mut out = Numbering::default();
    for n in semantics.numbered() {
        let text = match n.kind {
            Kind::Heading => dotted(&n.number),
            Kind::Equation => format!("({})", dotted(&n.number)),
            kind => format!("{} {}", word(kind), dotted(&n.number)),
        };
        out.blocks.insert(n.at, text);
    }
    for t in semantics.targets() {
        let target = match &t.refers {
            Refers::Number { kind, number } => {
                Target { text: format!("{} {}", word(*kind), dotted(number)), heading: *kind == Kind::Heading }
            }
            Refers::Title(title) => Target { text: title.clone(), heading: true },
        };
        out.targets.insert(t.label.clone(), target);
    }
    let mut defined = HashMap::new();
    each_block(&doc.blocks, &mut |b| {
        if let BlockKind::FootnoteDef { blocks, .. } = &b.kind {
            defined.entry(b.span.clone()).or_insert(blocks);
        }
    });
    for f in semantics.footnotes() {
        let text = defined.get(&f.definition).map_or_else(String::new, |bs| crate::readable::of_blocks(bs));
        out.footnotes.insert(f.id.clone(), (f.number.map_or(0, |n| n as usize), text));
    }
    out
}

/// Labels to complete `prefix` with, and how each reads: those starting
/// with it first, then those containing it, ignoring case.
pub fn suggestions(targets: &HashMap<String, Target>, prefix: &str) -> Vec<(String, String)> {
    let prefix = prefix.to_ascii_lowercase();
    let mut found: Vec<(bool, &String, &String)> = targets
        .iter()
        .map(|(l, t)| (l, &t.text))
        .filter_map(|(label, reads)| {
            let l = label.to_ascii_lowercase();
            if l.starts_with(&prefix) {
                Some((false, label, reads))
            } else if l.contains(&prefix) {
                Some((true, label, reads))
            } else {
                None
            }
        })
        .collect();
    found.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    found.into_iter().map(|(_, l, r)| (l.clone(), r.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footnotes_chained_thousands_long_are_numbered_in_order() {
        let notes: String = (0..10_000).map(|k| format!("[^n{k}]: Note {k}[^n{}].\n", k + 1)).collect();
        let n = numbering(&rinc::analyze(format!("Start[^n0].\n\n{notes}")));
        assert_eq!(n.footnotes.get("n0").map(|f| f.0), Some(1));
        assert_eq!(n.footnotes.get("n9999").map(|f| f.0), Some(10_000));
    }

    #[test]
    fn footnotes_are_numbered_as_read() {
        let n = numbering(&rinc::analyze(
            "Later[^b] and first?[^a] Again[^b].\n\n[^a]: The *a* note.[^c]\n[^b]: B.\n[^c]: Inside.\n[^d]: Unused.\n\nMissing[^x].",
        ));
        let get = |id: &str| n.footnotes.get(id).cloned();
        assert_eq!(get("b"), Some((1, "B.".to_owned())));
        assert_eq!(get("a"), Some((2, "The a note.".to_owned())));
        assert_eq!(get("c"), Some((3, "Inside.".to_owned())));
        assert_eq!((get("d"), get("x")), (Some((0, "Unused.".to_owned())), None));
    }

    fn text(src: &str, label: &str) -> Option<String> {
        targets(&rinc::analyze(src)).get(label).map(|t| t.text.clone())
    }

    const DOC: &str = "---\nnumbering: true\n---\n# Intro {#sec-intro}\n\n## Sub {#sec-sub}\n\n# Next {#sec-next}\n\n\
        | a |\n|---|\n| 1 |\n\n| b |\n|---|\n| 2 |\n: T {#tbl-a}\n\n\
        ![Cap](x.png){#fig-a}\n\n$$\nx\n$$ {#eq-a}\n\n$$\ny\n$$\n\n$$\nz\n$$ {#eq-b}\n\n\
        ::: theorem {#thm-a}\nT.\n:::\n\n::: lemma {#lem-a}\nL.\n:::\n\n\
        ::: theorem {#thm-b}\n$$\nw\n$$ {#eq-c}\n:::\n\n::: note {#n}\nx\n:::\n\n::: proof {#p}\ny\n:::\n\n\
        - ![In a list](y.png){#fig-b}\n";

    #[test]
    fn numbers_like_the_pdf() {
        assert_eq!(text(DOC, "sec-intro").as_deref(), Some("Section 1"));
        assert_eq!(text(DOC, "sec-sub").as_deref(), Some("Section 1.1"));
        assert_eq!(text(DOC, "sec-next").as_deref(), Some("Section 2"));
        // The first table has neither caption nor label: not numbered.
        assert_eq!(text(DOC, "tbl-a").as_deref(), Some("Table 1"));
        assert_eq!(text(DOC, "fig-a").as_deref(), Some("Figure 1"));
        assert_eq!(text(DOC, "fig-b").as_deref(), Some("Figure 2"));
        assert_eq!(text(DOC, "eq-a").as_deref(), Some("Equation 1"));
        assert_eq!(text(DOC, "eq-b").as_deref(), Some("Equation 2"));
        assert_eq!(text(DOC, "eq-c").as_deref(), Some("Equation 3"));
        assert_eq!(text(DOC, "thm-a").as_deref(), Some("Theorem 1"));
        assert_eq!(text(DOC, "lem-a").as_deref(), Some("Lemma 1"));
        assert_eq!(text(DOC, "thm-b").as_deref(), Some("Theorem 2"));
    }

    #[test]
    fn numbers_blocks_where_they_stand() {
        let src = "---\nnumbering: true\n---\n# A\n\n## B\n\n| a |\n|---|\n| 1 |\n: Cap\n\n$$\nx\n$$ {#e}\n\n$$\ny\n$$\n\n::: lemma\nL.\n:::\n\n![](f.png)\n";
        let blocks: Vec<String> = numbering(&rinc::analyze(src)).blocks.into_values().collect();
        assert_eq!(blocks, ["1", "1.1", "Table 1", "(1)", "Lemma 1", "Figure 1"]);
        let plain = numbering(&rinc::analyze("---\nnumbering: no\n---\n# A\n"));
        assert!(plain.blocks.is_empty());
    }

    #[test]
    fn callouts_and_proofs_are_not_targets() {
        assert_eq!(text(DOC, "n"), None);
        assert_eq!(text(DOC, "p"), None);
        assert_eq!(text(DOC, "nope"), None);
    }

    #[test]
    fn headings_are_unnumbered_unless_asked() {
        assert!(numbering(&rinc::analyze("## Hello\n")).blocks.is_empty());
        assert_eq!(text("# The *Intro* {#i}\n", "i").as_deref(), Some("The Intro"));
    }

    #[test]
    fn unnumbered_headings_read_as_their_title() {
        let t = targets(&rinc::analyze("---\nnumbering: false\n---\n# The *Intro* {#i}\n"));
        assert_eq!(t["i"], Target { text: "The Intro".into(), heading: true });
    }

    #[test]
    fn headings_count_from_the_biggest_used() {
        // A document of smaller headings starts at 1, not 0.1.
        let deep = "---\nnumbering: true\n---\n## Deep {#d}\n\n### Deeper {#e}";
        assert_eq!(text(deep, "d").as_deref(), Some("Section 1"));
        assert_eq!(text(deep, "e").as_deref(), Some("Section 1.1"));
        // A level skipped below that still counts from zero.
        assert_eq!(text("---\nnumbering: true\n---\n# Top\n\n### Deep {#d}", "d").as_deref(), Some("Section 1.0.1"));
    }

    #[test]
    fn suggests_labels_starting_with_then_containing() {
        let t = targets(&rinc::analyze(DOC));
        let s = suggestions(&t, "THM");
        assert_eq!(s, [("thm-a".into(), "Theorem 1".into()), ("thm-b".into(), "Theorem 2".into())]);
        let a: Vec<String> = suggestions(&t, "-a").into_iter().map(|(l, _)| l).collect();
        assert_eq!(a, ["eq-a", "fig-a", "lem-a", "tbl-a", "thm-a"]);
        assert_eq!(suggestions(&t, "").len(), t.len());
    }

    #[test]
    fn names_follow_the_documents_language() {
        let de = DOC.replacen("---\n", "---\nlang: de\n", 1);
        assert_eq!(text(&de, "sec-sub").as_deref(), Some("Abschnitt 1.1"));
        assert_eq!(text(&de, "tbl-a").as_deref(), Some("Tabelle 1"));
        assert_eq!(text(&de, "fig-a").as_deref(), Some("Abbildung 1"));
        assert_eq!(text(&de, "eq-b").as_deref(), Some("Gleichung 2"));
        // Environments are named in English in the PDF too.
        assert_eq!(text(&de, "thm-a").as_deref(), Some("Theorem 1"));
        let numbering = numbering(&rinc::analyze(de.as_str()));
        assert!(numbering.blocks.values().any(|n| n == "Tabelle 1"));
    }

    #[test]
    fn the_first_definition_of_a_label_wins() {
        assert_eq!(text("---\nnumbering: true\n---\n# A {#x}\n\n# B {#x}", "x").as_deref(), Some("Section 1"));
    }
}
