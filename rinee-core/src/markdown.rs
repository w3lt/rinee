//! Standard Markdown for other tools: the source as written, with rinee's
//! own syntax rewritten as what GitHub-flavored Markdown reads.

use std::collections::HashMap;

use crate::ast::{Block, BlockKind, ContainerKind, Document, Fence, Inline, InlineKind, Span};
use crate::refs::Numbering;

/// The document as Markdown other tools read, image paths rewritten by
/// `image_url` (to be found from where the file is saved).
pub fn export(src: &str, doc: &Document, image_url: &dyn Fn(&str) -> String) -> String {
    let numbering = crate::refs::numbering(doc);
    // GitHub makes anchors of the headings as written: numbered.
    let slugs = crate::outline::slugs_with(doc, |start| numbering.blocks.get(&start).cloned()).into_iter().collect();
    let w = Writer {
        src,
        doc,
        image_url,
        numbering,
        slugs,
        footnote_ids: footnote_ids(&doc.blocks),
        notes: Default::default(),
    };
    let mut edits: Vec<(Span, String)> = Vec::new();
    crate::edit::each_inlines(&doc.blocks, &mut |inl| {
        for i in inl {
            let out = w.inline(i);
            if out != src[i.span.clone()] {
                edits.push((i.span.clone(), out));
            }
        }
    });
    w.blocks(&doc.blocks, &mut edits);
    if let Some(toc) = w.contents() {
        let at = doc.front_matter.as_ref().map_or(0, |f| f.span.end);
        edits.push((at..at, toc));
    }
    let mut out = apply(src, 0..src.len(), edits);
    // Notes written in place, as footnotes at the end.
    let notes = w.notes.into_inner();
    if !notes.is_empty() {
        out.truncate(out.trim_end().len());
        out.push('\n');
        for (label, text) in notes.values() {
            out.push_str(&format!("\n[^{label}]: {text}"));
        }
        out.push('\n');
    }
    out
}

/// The ids of the document's footnotes.
fn footnote_ids(blocks: &[Block]) -> std::collections::HashSet<String> {
    let mut ids = std::collections::HashSet::new();
    for b in blocks {
        match &b.kind {
            BlockKind::FootnoteDef { id, blocks } => {
                ids.insert(id.clone());
                ids.extend(footnote_ids(blocks));
            }
            BlockKind::Quote(bs) | BlockKind::Container { blocks: bs, .. } | BlockKind::Aligned { blocks: bs, .. } => {
                ids.extend(footnote_ids(bs))
            }
            BlockKind::List(l) => l.items.iter().for_each(|it| ids.extend(footnote_ids(&it.blocks))),
            _ => {}
        }
    }
    ids
}

/// Text for an HTML attribute value.
fn attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;")
}

/// `src[range]` with `edits` (spans inside it, none overlapping) made.
fn apply(src: &str, range: Span, mut edits: Vec<(Span, String)>) -> String {
    // An insertion goes before a rewrite starting where it is.
    edits.sort_by_key(|(span, _)| (span.start, span.end));
    let mut out = String::with_capacity(range.len());
    let mut at = range.start;
    for (span, text) in edits {
        if span.start < at {
            continue;
        }
        out.push_str(&src[at..span.start]);
        out.push_str(&text);
        at = span.end;
    }
    out.push_str(&src[at..range.end]);
    out
}

struct Writer<'a> {
    src: &'a str,
    doc: &'a Document,
    image_url: &'a dyn Fn(&str) -> String,
    numbering: Numbering,
    /// Each heading's GitHub anchor, by where it starts.
    slugs: HashMap<usize, String>,
    footnote_ids: std::collections::HashSet<String>,
    /// Notes written in place, by number: their footnote label and text.
    notes: std::cell::RefCell<std::collections::BTreeMap<usize, (String, String)>>,
}

impl Writer<'_> {
    /// With `toc: true`, as the PDF has: a list linking to the headings,
    /// numbered, under the document language's "Contents".
    fn contents(&self) -> Option<String> {
        let fm = self.doc.front_matter.as_ref()?;
        let on = fm.get("toc").map(|v| v.trim().to_ascii_lowercase());
        if !matches!(on.as_deref(), Some("true" | "yes" | "on" | "1")) {
            return None;
        }
        // After the front matter's closing `---`, which ends its span.
        Some(format!("\n\n{}", self.contents_list()?))
    }

    /// The headings, numbered and linked, under the document language's
    /// "Contents"; `None` without headings.
    fn contents_list(&self) -> Option<String> {
        let entries = crate::outline::outline(self.doc, &self.numbering);
        let top = entries.iter().map(|e| e.level).min()?;
        let mut out = format!("**{}**\n\n", crate::locale::of(self.doc).outline);
        for e in &entries {
            let indent = "  ".repeat(usize::from(e.level - top));
            let text = e.number.as_ref().map_or(e.title.clone(), |n| format!("{n} {}", e.title));
            let text = text.replace('[', "\\[").replace(']', "\\]");
            let slug = self.slugs.get(&e.start).cloned().unwrap_or_default();
            out.push_str(&format!("{indent}- [{text}](#{slug})\n"));
        }
        Some(out)
    }

    /// Rewrites of rinee's own block syntax: labels, callouts and
    /// theorem-like environments, page breaks.
    fn blocks(&self, blocks: &[Block], edits: &mut Vec<(Span, String)>) {
        for b in blocks {
            match &b.kind {
                // An alert or `<details>`, which GitHub reads: as written.
                BlockKind::Container { blocks: inner, fence: Fence::Alert | Fence::Details, .. } => {
                    self.blocks(inner, edits)
                }
                BlockKind::Container { kind, title, blocks: inner, .. } => {
                    self.blocks(inner, edits);
                    let text = self.container(b, *kind, title, inner, edits);
                    edits.retain(|(s, _)| !(b.span.start <= s.start && s.end <= b.span.end));
                    edits.push((b.span.clone(), text));
                }
                BlockKind::Figure { image, .. } => edits.push((b.span.clone(), self.figure(b, image))),
                BlockKind::Table(t) => self.table(b, t, edits),
                BlockKind::Contents => {
                    let list = self.contents_list().unwrap_or_default();
                    edits.push((b.span.clone(), list.trim_end().to_owned()));
                }
                BlockKind::PageBreak => {
                    // Its line, and the blank one after it.
                    let rest = &self.src[b.span.end..];
                    let end = b.span.end + rest.len()
                        - rest.strip_prefix('\n').map_or(rest, |r| r.strip_prefix('\n').unwrap_or(r)).len();
                    edits.push((b.span.start..end, String::new()));
                }
                BlockKind::MathBlock { math, label } => {
                    if let Some(tex) = crate::to_latex::to_latex(math) {
                        // Numbered as in the PDF.
                        let tag = self.numbering.blocks.get(&b.span.start).map_or(String::new(), |n| {
                            format!(" \\tag{{{}}}", n.trim_start_matches('(').trim_end_matches(')'))
                        });
                        let at_line_start = b.span.start == 0 || self.src[..b.span.start].ends_with('\n');
                        let text =
                            if at_line_start { format!("```math\n{tex}{tag}\n```") } else { format!("$${tex}{tag}$$") };
                        edits.push((b.span.clone(), text));
                    } else if let Some(span) = label.as_ref().and_then(|l| self.label_span(b, l)) {
                        edits.push((span, String::new()));
                    }
                }
                // GitHub shows an HTML <dl> as it is.
                BlockKind::DefList(_) if self.src[b.span.clone()].trim_start().starts_with('<') => {}
                BlockKind::DefList(items) => {
                    for it in items {
                        self.definitions(it, edits);
                    }
                }
                BlockKind::Heading { label, content, .. } => {
                    if let Some(span) = label.as_ref().and_then(|l| self.label_span(b, l)) {
                        edits.push((span, String::new()));
                    }
                    // Numbered as in the PDF, so "Section 1.2" can be found.
                    if let (Some(n), Some(first)) = (self.numbering.blocks.get(&b.span.start), content.first()) {
                        edits.push((first.span.start..first.span.start, format!("{n} ")));
                    }
                }
                BlockKind::Quote(bs)
                | BlockKind::FootnoteDef { blocks: bs, .. }
                | BlockKind::Aligned { blocks: bs, .. } => self.blocks(bs, edits),
                BlockKind::List(l) => l.items.iter().for_each(|it| self.blocks(&it.blocks, edits)),
                _ => {}
            }
        }
    }

    /// A callout as a GitHub alert, and a theorem-like environment as a
    /// quote headed with its number, as the PDF heads it.
    fn container(
        &self,
        b: &Block,
        kind: ContainerKind,
        title: &[Inline],
        inner: &[Block],
        edits: &[(Span, String)],
    ) -> String {
        let title = self.children(title);
        let head = if kind.is_callout() {
            let alert = format!("[!{}]", kind.name().to_uppercase());
            if title.is_empty() { alert } else { format!("{alert}\n**{title}**") }
        } else {
            let name =
                self.numbering.blocks.get(&b.span.start).cloned().unwrap_or_else(|| kind.display_name().to_owned());
            let name = if title.is_empty() { name } else { format!("{name} ({title})") };
            if kind == ContainerKind::Proof { format!("*{name}.*") } else { format!("**{name}.**") }
        };
        let body = match (inner.first(), inner.last()) {
            (Some(first), Some(last)) => {
                let range = first.span.start..last.span.end;
                let inside =
                    edits.iter().filter(|(s, _)| range.start <= s.start && s.end <= range.end).cloned().collect();
                apply(self.src, range, inside)
            }
            _ => String::new(),
        };
        let mut text = head;
        let body = body.trim_end();
        if !body.is_empty() {
            text.push_str("\n\n");
            text.push_str(body);
        }
        if kind == ContainerKind::Proof {
            text.push_str(" ∎");
        }
        let mut quoted: String =
            text.lines().map(|l| if l.is_empty() { ">\n".to_owned() } else { format!("> {l}\n") }).collect();
        if !self.src[b.span.clone()].ends_with('\n') {
            quoted.pop();
        }
        quoted
    }

    /// A figure as an image (sized with HTML when it has a width), its
    /// caption under it numbered as in the PDF.
    fn figure(&self, b: &Block, image: &Inline) -> String {
        let InlineKind::Image { alt, .. } = &image.kind else { return self.src[b.span.clone()].to_owned() };
        let img = self.inline(image);
        let alt = alt.trim();
        if alt.is_empty() {
            return img;
        }
        match self.numbering.blocks.get(&b.span.start) {
            Some(n) => format!("{img}\n\n*{n}: {alt}*"),
            None => format!("{img}\n\n*{alt}*"),
        }
    }

    /// A table's caption as a line after it, numbered as in the PDF, and
    /// its merged cells empty.
    fn table(&self, b: &Block, t: &crate::ast::Table, edits: &mut Vec<(Span, String)>) {
        for c in t.rows.iter().flatten().chain(&t.header) {
            if c.merge != crate::ast::Merge::None {
                edits.push((c.span.clone(), String::new()));
            }
        }
        let Some(caption) = &t.caption else { return };
        let text = &self.src[b.span.clone()];
        let Some(line) = text.trim_end().rfind('\n').map(|i| i + 1) else { return };
        let caption = self.children(caption);
        let caption = match self.numbering.blocks.get(&b.span.start) {
            Some(n) => format!("{n}: {caption}"),
            None => caption,
        };
        let end = b.span.start + text.trim_end().len();
        edits.push((b.span.start + line..end, format!("\n*{caption}*")));
    }

    /// A term in bold and each definition as paragraphs under it, there
    /// being no definition lists in GitHub's Markdown.
    fn definitions(&self, it: &crate::ast::DefItem, edits: &mut Vec<(Span, String)>) {
        let term = self.children(it.term_inlines());
        edits.retain(|(s, _)| !(it.term.span.start <= s.start && s.end <= it.term.span.end));
        edits.push((it.term.span.clone(), format!("**{term}**")));
        for d in &it.defs {
            self.blocks(&d.blocks, edits);
            let (Some(first), Some(last)) = (d.blocks.first(), d.blocks.last()) else { continue };
            let range = first.span.start..last.span.end;
            let inside = edits.iter().filter(|(s, _)| range.start <= s.start && s.end <= range.end).cloned().collect();
            let body = apply(self.src, range.clone(), inside);
            // Further paragraphs are indented under the definition.
            let body: Vec<&str> = body.lines().map(|l| l.strip_prefix("    ").unwrap_or(l)).collect();
            edits.retain(|(s, _)| !(d.marker.start <= s.start && s.end <= range.end));
            edits.push((d.marker.start..range.end, format!("\n{}", body.join("\n"))));
        }
    }

    /// Where a block's `{#label}` is written, with the spaces before it.
    fn label_span(&self, b: &Block, label: &str) -> Option<Span> {
        let text = &self.src[b.span.clone()];
        let at = text.rfind(&format!("{{#{label}}}"))?;
        let start = text[..at].trim_end_matches([' ', '\t']).len();
        Some(b.span.start + start..b.span.start + at + label.len() + 3)
    }

    /// The anchor GitHub gives the heading a `#label` link names.
    fn heading_anchor(&self, anchor: &str) -> Option<&str> {
        let start = crate::outline::anchor_target(self.doc, anchor)?;
        self.slugs.get(&start).map(String::as_str)
    }

    /// An inline's source, its own syntax rewritten.
    fn inline(&self, i: &Inline) -> String {
        let tag = |name: &str, attrs: &str, c: &[Inline]| format!("<{name}{attrs}>{}</{name}>", self.children(c));
        match &i.kind {
            // Sized with HTML; a label or other attributes dropped.
            InlineKind::Image { url, alt, attrs, .. } => {
                let width = attrs
                    .iter()
                    .find(|(k, v)| k == "width" && v.trim_end_matches('%').parse::<f32>().is_ok())
                    .map(|(_, v)| v);
                let new_url = (self.image_url)(url);
                match width {
                    Some(w) => format!("<img src=\"{}\" alt=\"{}\" width=\"{w}\">", attr(&new_url), attr(alt)),
                    None if self.src[i.span.clone()].ends_with('}') || new_url != *url => {
                        let url = if new_url.contains(' ') { format!("<{new_url}>") } else { new_url };
                        format!("![{alt}]({url})")
                    }
                    None => self.src[i.span.clone()].to_owned(),
                }
            }
            // A note written in place becomes a footnote.
            InlineKind::Note { id, content } => {
                let n: usize = id.trim_start_matches('^').parse().unwrap_or(0);
                let mut label = format!("note-{n}");
                while self.footnote_ids.contains(&label) {
                    label.push('x');
                }
                let text = self.children(content);
                self.notes.borrow_mut().insert(n, (label.clone(), text));
                format!("[^{label}]")
            }
            // As GitHub reads math, when it converts.
            InlineKind::Math { math, .. } => match crate::to_latex::to_latex(math) {
                Some(tex) => format!("$`{tex}`$"),
                None => self.src[i.span.clone()].to_owned(),
            },
            InlineKind::Highlight(c) => tag("mark", "", c),
            InlineKind::Underline(c) => tag("u", "", c),
            InlineKind::Kbd(c) => tag("kbd", "", c),
            InlineKind::Sub(c) => tag("sub", "", c),
            InlineKind::Sup(c) => tag("sup", "", c),
            InlineKind::Color { color, background, children: c } => {
                tag("span", &format!(" style=\"{}\"", color.export_css(*background)), c)
            }
            // A reference reads as in the PDF; one to a section links to it.
            InlineKind::Ref(label) => match self.numbering.targets.get(label) {
                Some(t) => match self.labelled_heading(label) {
                    Some(slug) => format!("[{}](#{slug})", t.text),
                    None => t.text.clone(),
                },
                None => self.src[i.span.clone()].to_owned(),
            },
            // A link to a heading's label goes to its GitHub anchor.
            InlineKind::Link { url, children: c, .. }
                if url.starts_with('#') && self.heading_anchor(url).is_some_and(|s| s != &url[1..]) =>
            {
                format!("[{}](#{})", self.children(c), self.heading_anchor(url).unwrap_or_default())
            }
            _ => {
                // The inline as written, its children rewritten in place.
                let mut out = String::new();
                let mut at = i.span.start;
                for c in i.children() {
                    out.push_str(&self.src[at..c.span.start]);
                    out.push_str(&self.inline(c));
                    at = c.span.end;
                }
                out.push_str(&self.src[at..i.span.end]);
                out
            }
        }
    }

    /// The anchor of the heading labelled `label`, if one is.
    fn labelled_heading(&self, label: &str) -> Option<&str> {
        fn find(blocks: &[Block], label: &str) -> Option<usize> {
            blocks.iter().find_map(|b| match &b.kind {
                BlockKind::Heading { label: Some(l), .. } if l == label => Some(b.span.start),
                _ => None,
            })
        }
        self.slugs.get(&find(&self.doc.blocks, label)?).map(String::as_str)
    }

    /// Inlines in a row, rewritten, with what lies between them as written.
    fn children(&self, c: &[Inline]) -> String {
        let (Some(first), Some(last)) = (c.first(), c.last()) else { return String::new() };
        let mut out = String::new();
        let mut at = first.span.start;
        for i in c {
            out.push_str(&self.src[at..i.span.start]);
            out.push_str(&self.inline(i));
            at = i.span.end;
        }
        out.push_str(&self.src[at..last.span.end]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(src: &str) -> String {
        export(src, &crate::parse(src), &|u| u.to_owned())
    }

    #[test]
    fn comments_are_kept() {
        assert_eq!(md("A\n\n<!-- note\nhere -->\n\nB\n"), "A\n\n<!-- note\nhere -->\n\nB\n");
        assert_eq!(md("A <!-- *x* --> B\n"), "A <!-- *x* --> B\n");
    }

    #[test]
    fn escaped_pipes_in_tables_are_kept() {
        // GitHub needs the backslash, in code too.
        let src = "| a | b |\n|---|---|\n| `x \\| y` | p \\| q |\n";
        assert_eq!(md(src), src);
    }

    #[test]
    fn image_paths_are_rewritten() {
        let src = "![A](a.png)\n\nSee ![b](b.png) here.\n";
        let out = export(src, &crate::parse(src), &|u| format!("../doc/{u}"));
        assert_eq!(out, "![A](../doc/a.png)\n\n*Figure 1: A*\n\nSee ![b](../doc/b.png) here.\n");
    }

    #[test]
    fn standard_markdown_passes_through() {
        let src = "---\nnumbering: false\n---\n# Title\n\nSome **bold** and *it*, `code`, [a link](x.md).\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        assert_eq!(md(src), src);
    }

    #[test]
    fn rinee_inline_syntax_becomes_html() {
        assert_eq!(md("A ==key== point."), "A <mark>key</mark> point.");
        assert_eq!(md("H~2~O and m^2^"), "H<sub>2</sub>O and m<sup>2</sup>");
        assert_eq!(
            md("{red}stop{/} {bg:yellow}here{/}"),
            "<span style=\"color:#ff0000\">stop</span> <span style=\"background-color:#ffff00\">here</span>"
        );
        assert_eq!(md("{bg:navy}night{/}"), "<span style=\"background-color:#000080;color:#f6f8fa\">night</span>");
        // Nested, and inside standard syntax.
        assert_eq!(md("**a ==b ^c^==**"), "**a <mark>b <sup>c</sup></mark>**");
        assert_eq!(md("| ==x== |\n|---|\n"), "| <mark>x</mark> |\n|---|\n");
    }

    #[test]
    fn references_read_as_in_the_pdf_and_labels_go() {
        let src = "---\nnumbering: true\n---\n# Intro {#sec-intro}\n\nSee @sec-intro, [back](#sec-intro), [up](#intro), @fig-a and @nobody.\n\n![A plot](p.png){#fig-a}\n";
        let out = md(src);
        // Headings are numbered as in the PDF, and GitHub's anchors with them.
        assert!(out.contains("# 1 Intro\n"), "{out}");
        assert!(
            out.contains("See [Section 1](#1-intro), [back](#1-intro), [up](#1-intro), Figure 1 and @nobody."),
            "{out}"
        );
        // A figure's label that happens to be a heading's anchor stays a figure.
        let out = md("# Fig A\n\nSee @fig-a.\n\n![A plot](p.png){#fig-a}\n");
        assert!(out.contains("See Figure 1."), "{out}");
    }

    #[test]
    fn callouts_become_alerts_and_theorems_quotes() {
        assert_eq!(
            md("::: tip Recommendation\nUse ==this==.\n:::\n"),
            "> [!TIP]\n> **Recommendation**\n>\n> Use <mark>this</mark>.\n"
        );
        assert_eq!(md("::: warning\nOne.\n\nTwo.\n:::"), "> [!WARNING]\n>\n> One.\n>\n> Two.");
        assert_eq!(
            md("::: theorem Pythagoras {#thm-p}\n$a^2 + b^2 = c^2$\n:::\n\nBy @thm-p.\n"),
            "> **Theorem 1 (Pythagoras).**\n>\n> $`a^{2} + b^{2} = c^{2}`$\n\nBy Theorem 1.\n"
        );
        assert_eq!(md("::: proof\nClear.\n:::\n"), "> *Proof.*\n>\n> Clear. ∎\n");
        let folded = "<details>\n<summary>More</summary>\n\nText.\n</details>\n";
        assert_eq!(md(folded), folded);
        // One written as an alert stays as written.
        assert_eq!(md("> [!NOTE]\n> Use ==this==.\n"), "> [!NOTE]\n> Use <mark>this</mark>.\n");
        assert_eq!(md("One.\n\n\\newpage\n\nTwo.\n"), "One.\n\nTwo.\n");
    }

    #[test]
    fn figures_and_tables_get_numbered_captions() {
        assert_eq!(
            md("![A plot](p.png){width=60% #fig-a}\n"),
            "<img src=\"p.png\" alt=\"A plot\" width=\"60%\">\n\n*Figure 1: A plot*\n"
        );
        assert_eq!(md("![A plot](p.png)\n"), "![A plot](p.png)\n\n*Figure 1: A plot*\n");
        assert_eq!(md("![A plot](<my p.png>){#fig-p}\n"), "![A plot](<my p.png>)\n\n*Figure 1: A plot*\n");
        // In a paragraph, as written unless it has attributes.
        assert_eq!(
            md("An ![icon](i.png){width=5%} and ![dot](<d o.png> \"Dot\").\n"),
            "An <img src=\"i.png\" alt=\"icon\" width=\"5%\"> and ![dot](<d o.png> \"Dot\").\n"
        );
        assert_eq!(
            md("| a | b |\n|---|---|\n| 1 | < |\n: ==Fast== speeds {#tbl-s}\n\nSee @tbl-s.\n"),
            "| a | b |\n|---|---|\n| 1 |  |\n\n*Table 1: <mark>Fast</mark> speeds*\n\nSee Table 1.\n"
        );
    }

    #[test]
    fn notes_written_in_place_become_footnotes() {
        assert_eq!(
            md("One^[A ==short== note.] and two.[^a]\n\n[^a]: Kept.\n\nThree^[Last.]\n"),
            "One[^note-1] and two.[^a]\n\n[^a]: Kept.\n\nThree[^note-2]\n\n[^note-1]: A <mark>short</mark> note.\n[^note-2]: Last.\n"
        );
        // A label the document already uses isn't taken.
        assert!(md("A^[x]\n\n[^note-1]: Mine.\n").contains("A[^note-1x]"));
    }

    #[test]
    fn definition_lists_and_equation_labels() {
        // GitHub shows an HTML <dl> itself.
        let dl = "<dl>\n<dt>A</dt>\n<dd>B</dd>\n</dl>\n";
        assert_eq!(md(dl), dl);
        assert_eq!(
            md("Latency\n: The ==delay==.\n\n    More on it.\n: Or a wait.\n\nNext.\n"),
            "**Latency**\n\nThe <mark>delay</mark>.\n\nMore on it.\n\nOr a wait.\n\nNext.\n"
        );
        assert_eq!(md("$$ x^2 $$ {#eq-x}\n\nBy @eq-x.\n"), "```math\nx^{2} \\tag{1}\n```\n\nBy Equation 1.\n");
        // What doesn't convert stays as written, its label gone.
        assert_eq!(md("$$ foo(x) $$ {#eq-x}\n"), "$$ foo(x) $$\n");
    }

    #[test]
    fn math_becomes_latex_as_github_reads_it() {
        assert_eq!(md("Area $pi r^2$ and $foo(x)$.\n"), "Area $`\\pi r^{2}`$ and $foo(x)$.\n");
        assert_eq!(md("$$\nsum_(i=1)^n i\n$$\n"), "```math\n\\sum_{i=1}^{n} i\n```\n");
        assert_eq!(md("> $$ a/b $$\n"), "> $$\\frac{a}{b}$$\n");
    }

    #[test]
    fn toc_lines_become_contents_lists() {
        assert_eq!(
            md("# Intro\n\n[TOC]\n\n## Scope\n"),
            "# 1 Intro\n\n**Contents**\n\n- [1 Intro](#1-intro)\n  - [1.1 Scope](#11-scope)\n\n## 1.1 Scope\n"
        );
    }

    #[test]
    fn a_table_of_contents_when_asked_for() {
        let src = "---\ntoc: true\n---\n# Intro\n\n## Scope [draft]\n\nText\n\n# End\n";
        assert_eq!(
            md(src),
            "---\ntoc: true\n---\n\n**Contents**\n\n- [1 Intro](#1-intro)\n  - [1.1 Scope \\[draft\\]](#11-scope-draft)\n- [2 End](#2-end)\n\n# 1 Intro\n\n## 1.1 Scope [draft]\n\nText\n\n# 2 End\n"
        );
        assert!(
            md("---\nlang: de\ntoc: yes\nnumbering: false\n---\n# Einleitung\n")
                .contains("**Inhaltsverzeichnis**\n\n- [Einleitung](#einleitung)\n")
        );
        assert!(!md("---\ntitle: T\n---\n# Intro\n").contains("**Contents**"));
    }
}
