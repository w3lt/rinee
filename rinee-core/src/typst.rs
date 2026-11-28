//! Export to Typst source, which the Typst compiler turns into a PDF.
//!
//! The user never sees this output. Generated code favors robustness over
//! brevity: formatting uses function calls (`#strong[..];`) instead of markup
//! shorthands, and every embedded expression ends with `;` so following text
//! can never be parsed as part of it.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::ast::*;
use crate::color::Color;
use crate::refs::{self, Target};

/// Converts a parsed document to a complete Typst source file.
pub fn to_typst(doc: &Document) -> String {
    to_typst_with(doc, &|_| true)
}

/// As `to_typst`, an image for which `image_ok` is false (one Typst could
/// not read) drawn as a placeholder naming it instead.
pub fn to_typst_with(doc: &Document, image_ok: &dyn Fn(&str) -> bool) -> String {
    let mut w = Writer::new(doc, image_ok);
    w.preamble(crate::refs::top_heading_level(doc));
    w.title_block();
    for b in &doc.blocks {
        w.block(b);
    }
    // Labels for the headings `#anchor` links go to, last first so the
    // earlier spots stay put.
    let mut spots: Vec<(usize, usize)> =
        w.linked.iter().filter_map(|at| Some((*w.label_spots.get(at)?, *at))).collect();
    spots.sort_unstable_by(|a, b| b.cmp(a));
    for (pos, at) in spots {
        w.out.insert_str(pos, &format!(" <{}>", heading_label(at)));
    }
    if let Some(path) = &w.settings.bibliography {
        let style = w.settings.citation_style.as_deref().map(|s| format!(", style: {}", string(s))).unwrap_or_default();
        let _ = writeln!(w.out, "#bibliography({}{style})", string(path));
    }
    w.out
}

/// Document settings read from the front matter.
struct Settings {
    title: Option<String>,
    /// The PDF's title in its metadata: [`crate::outline::title`], so also
    /// the first heading when the front matter names none.
    doc_title: Option<String>,
    subtitle: Option<String>,
    author: Option<String>,
    date: Option<String>,
    /// A summary set under the title.
    abstract_: Option<String>,
    toc: bool,
    numbered: bool,
    paper: String,
    lang: String,
    font: Option<String>,
    font_size: String,
    /// The bibliography file (BibTeX or Hayagriva YAML), relative to the
    /// document; `@key` cites its entries.
    bibliography: Option<String>,
    /// A style Typst knows by name (`apa`, `chicago-author-date`, …) or a
    /// `.csl` file beside the document.
    citation_style: Option<String>,
}

impl Settings {
    fn from(fm: Option<&FrontMatter>) -> Self {
        let get = |k: &str| fm.and_then(|f| f.get(k)).map(str::trim).filter(|v| !v.is_empty());
        let flag = |k: &str, default: bool| {
            get(k).map_or(default, |v| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1"))
        };
        let paper = match get("paper").map(|p| p.to_ascii_lowercase()) {
            Some(p) if p == "letter" || p == "us-letter" => "us-letter".to_owned(),
            Some(p) if p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => p,
            _ => "a4".to_owned(),
        };
        let lang = get("lang")
            .filter(|l| l.len() <= 3 && l.chars().all(|c| c.is_ascii_alphabetic()))
            .unwrap_or("en")
            .to_ascii_lowercase();
        let font_size = get("fontsize")
            .and_then(|s| s.trim_end_matches("pt").trim().parse::<f64>().ok())
            .filter(|s| (6.0..=24.0).contains(s))
            .map_or("11pt".to_owned(), |s| format!("{s}pt"));
        Self {
            title: get("title").map(str::to_owned),
            doc_title: None,
            subtitle: get("subtitle").map(str::to_owned),
            author: get("author").map(str::to_owned),
            date: get("date").map(str::to_owned),
            abstract_: get("abstract").map(str::to_owned),
            toc: flag("toc", false),
            numbered: flag("numbering", true),
            paper,
            lang,
            font: get("font").map(str::to_owned),
            font_size,
            bibliography: get("bibliography").map(str::to_owned),
            citation_style: get("citation-style").map(str::to_owned),
        }
    }
}

struct Writer<'a> {
    out: String,
    settings: Settings,
    footnotes: HashMap<&'a str, &'a [Block]>,
    /// The footnotes being written, inside each other: one citing itself,
    /// or one around it, is left out so the export ends.
    open_notes: Vec<&'a str>,
    /// What references can point to.
    targets: HashMap<String, Target>,
    doc: &'a Document,
    /// Where each unlabelled heading's label would go in `out`.
    label_spots: HashMap<usize, usize>,
    /// Unlabelled headings that `#anchor` links go to.
    linked: std::collections::BTreeSet<usize>,
    image_ok: &'a dyn Fn(&str) -> bool,
    /// How many lists the writing is inside.
    list_depth: usize,
}

/// The label given to an unlabelled heading a link goes to.
fn heading_label(at: usize) -> String {
    format!("rinee-h-{at}")
}

impl<'a> Writer<'a> {
    fn new(doc: &'a Document, image_ok: &'a dyn Fn(&str) -> bool) -> Self {
        let mut w = Self {
            out: String::new(),
            settings: Settings { doc_title: crate::outline::title(doc), ..Settings::from(doc.front_matter.as_ref()) },
            footnotes: HashMap::new(),
            open_notes: Vec::new(),
            list_depth: 0,
            targets: refs::targets(doc),
            doc,
            label_spots: HashMap::new(),
            linked: std::collections::BTreeSet::new(),
            image_ok,
        };
        w.collect(&doc.blocks);
        w
    }

    /// Gathers footnote definitions, wherever they are.
    fn collect(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::Container { blocks, .. } | BlockKind::Quote(blocks) | BlockKind::Aligned { blocks, .. } => {
                    self.collect(blocks)
                }
                BlockKind::List(l) => {
                    for it in &l.items {
                        self.collect(&it.blocks);
                    }
                }
                BlockKind::DefList(items) => {
                    items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| self.collect(bs))
                }
                BlockKind::FootnoteDef { id, blocks } => {
                    self.footnotes.entry(id).or_insert(blocks);
                }
                _ => {}
            }
        }
    }

    /// The settings, numbering headings from level `top`.
    fn preamble(&mut self, top: u8) {
        let s = &self.settings;
        let mut p = String::new();
        let _ = writeln!(p, "// Generated by rinee. Do not edit.");
        let mut doc_args = Vec::new();
        if let Some(t) = &s.doc_title {
            doc_args.push(format!("title: {}", string(t)));
        }
        if let Some(a) = &s.author {
            doc_args.push(format!("author: {}", string(a)));
        }
        if !doc_args.is_empty() {
            let _ = writeln!(p, "#set document({})", doc_args.join(", "));
        }
        let _ = writeln!(p, "#set page(paper: {}, margin: (x: 2.2cm, y: 2.4cm), numbering: \"1\")", string(&s.paper));
        let fonts = match &s.font {
            Some(f) => format!("({}, \"Libertinus Serif\", \"New Computer Modern\")", string(f)),
            None => "(\"Libertinus Serif\", \"New Computer Modern\")".to_owned(),
        };
        let _ = writeln!(p, "#set text(font: {fonts}, size: {}, lang: {})", s.font_size, string(&s.lang));
        p.push_str(PREAMBLE);
        if s.numbered {
            if top <= 1 {
                p.push_str("#set heading(numbering: \"1.1\")\n");
            } else {
                let skip = top - 1;
                let _ = writeln!(p, "#set heading(numbering: (..n) => numbering(\"1.1\", ..n.pos().slice({skip})))");
            }
        }
        p.push_str(BODY_MARKER);
        self.out.push_str(&p);
    }

    fn title_block(&mut self) {
        let s = &self.settings;
        if s.title.is_none() && s.author.is_none() && s.date.is_none() && s.abstract_.is_none() {
            if s.toc {
                self.out.push_str("#rinee-toc();\n\n");
            }
            return;
        }
        let arg = |v: &Option<String>| v.as_ref().map_or("none".to_owned(), |t| format!("[{}]", escape_text(t, true)));
        let _ = writeln!(
            self.out,
            "#rinee-title({}, {}, {}, {}, {}, [{}]);\n",
            arg(&s.title),
            arg(&s.subtitle),
            arg(&s.author),
            arg(&s.date),
            arg(&s.abstract_),
            escape_text(crate::locale::words(&s.lang).abstract_, true)
        );
        if s.toc {
            self.out.push_str("#rinee-toc();\n\n");
        }
    }

    fn label(&mut self, label: &Option<String>) {
        if let Some(l) = label {
            let _ = write!(self.out, " <{l}>");
        }
    }

    fn block(&mut self, b: &Block) {
        match &b.kind {
            BlockKind::Paragraph(inl) => {
                self.inlines(inl);
                self.out.push_str("\n\n");
            }
            BlockKind::Heading { level, content, label, align } => {
                if *align != Align::None {
                    let _ = writeln!(self.out, "#align({})[", align.name());
                }
                for _ in 0..*level {
                    self.out.push('=');
                }
                self.out.push(' ');
                self.inlines(content);
                if label.is_none() {
                    self.label_spots.insert(b.span.start, self.out.len());
                }
                self.label(label);
                if *align != Align::None {
                    self.out.push_str("\n];");
                }
                self.out.push_str("\n\n");
            }
            BlockKind::Figure { image, label } => {
                let InlineKind::Image { url, alt, attrs, .. } = &image.kind else { return };
                // Its kind said outright: a placeholder is no image to Typst.
                let _ = write!(self.out, "#figure({}, kind: image", image_call(url, alt, attrs, (self.image_ok)(url)));
                if !alt.trim().is_empty() {
                    let _ = write!(self.out, ", caption: [{}]", escape_text(alt, true));
                }
                self.out.push(')');
                self.label(label);
                self.out.push_str("\n\n");
            }
            // A diagram, drawn (this runs natively, where the renderer can
            // time itself); one that can't be drawn stays code.
            BlockKind::CodeBlock { lang, code, .. }
                if let Some(svg) =
                    crate::diagram::is_diagram(lang).then(|| crate::diagram::svg(code).ok()).flatten() =>
            {
                let _ = write!(self.out, "#rinee-diagram(bytes({}))\n\n", string(&svg));
            }
            BlockKind::CodeBlock { lang, code, .. } => {
                let _ = write!(self.out, "#raw({}, block: true", string(code));
                if !lang.is_empty() {
                    let _ = write!(self.out, ", lang: {}", string(lang));
                }
                self.out.push_str(");\n\n");
            }
            BlockKind::MathBlock { math, label } => {
                let body = math.trim();
                if label.is_some() {
                    let _ = write!(self.out, "#[#set math.equation(numbering: \"(1)\")\n$ {body} $");
                    self.label(label);
                    self.out.push_str("]\n\n");
                } else {
                    let _ = write!(self.out, "$ {body} $\n\n");
                }
            }
            BlockKind::Aligned { align: Align::None, blocks } => blocks.iter().for_each(|b| self.block(b)),
            BlockKind::Aligned { align, blocks } => {
                let _ = write!(self.out, "#align({})[", align.name());
                self.blocks_content(blocks);
                self.out.push_str("];\n\n");
            }
            BlockKind::Quote(blocks) => {
                self.out.push_str("#quote(block: true)[");
                self.blocks_content(blocks);
                self.out.push_str("];\n\n");
            }
            BlockKind::List(l) => {
                self.list(l);
                self.out.push_str("\n\n");
            }
            BlockKind::DefList(items) => {
                let tight = items.iter().flat_map(|it| &it.defs).all(|d| d.blocks.len() <= 1);
                let _ = write!(self.out, "#terms(tight: {tight}");
                for it in items {
                    self.out.push_str(", terms.item[");
                    self.inlines(it.term_inlines());
                    self.out.push_str("][");
                    for (k, d) in it.defs.iter().enumerate() {
                        if k > 0 {
                            self.out.push_str("\n\n");
                        }
                        self.blocks_content(&d.blocks);
                    }
                    self.out.push(']');
                }
                self.out.push_str(");\n\n");
            }
            BlockKind::Table(t) => self.table(t),
            BlockKind::Container { kind, title, label, blocks, .. } => self.container(*kind, title, label, blocks),
            BlockKind::FootnoteDef { .. } => {}
            BlockKind::ThematicBreak => self.out.push_str("#rinee-rule();\n\n"),
            // Weak: none at the top of a page, as after the contents.
            BlockKind::PageBreak => self.out.push_str("#pagebreak(weak: true)\n\n"),
            BlockKind::Contents => self.out.push_str("#outline(indent: auto)\n\n"),
            BlockKind::LinkDef { .. } | BlockKind::Comment => {}
        }
    }

    /// Writes blocks as the body of a content block `[...]`, where Typst
    /// allows no page break.
    fn blocks_content(&mut self, blocks: &[Block]) {
        for (i, b) in blocks.iter().filter(|b| !matches!(b.kind, BlockKind::PageBreak)).enumerate() {
            if i > 0 {
                self.out.push_str("\n\n");
            }
            let before = self.out.len();
            self.block(b);
            // Trim the trailing blank line each block adds.
            while self.out.len() > before && self.out.ends_with('\n') {
                self.out.pop();
            }
        }
    }

    fn list(&mut self, l: &List) {
        let func = if l.ordered { "enum" } else { "list" };
        let _ = write!(self.out, "#{func}(tight: {}", l.tight);
        // Boxes replace bullets, as in the editor; in a list with some,
        // the other items draw their bullet the box's width.
        let tasks = l.items.iter().filter(|i| i.task.is_some()).count();
        let boxed = !l.ordered && tasks > 0;
        if boxed {
            self.out.push_str(", marker: []");
        }
        if l.ordered && l.start != 1 {
            let _ = write!(self.out, ", start: {}", l.start);
        }
        let depth = self.list_depth;
        self.list_depth += 1;
        for item in &l.items {
            self.out.push_str(", [");
            match item.task {
                Some(done) => _ = write!(self.out, "#rinee-task({done}); "),
                None if boxed => _ = write!(self.out, "#rinee-bullet({depth}); "),
                None => {}
            }
            self.blocks_content(&item.blocks);
            self.out.push(']');
        }
        self.list_depth -= 1;
        self.out.push_str(");");
    }

    fn table(&mut self, t: &Table) {
        let cols = t.aligns.len();
        let wrap = t.caption.is_some() || t.label.is_some();
        if wrap {
            self.out.push_str("#figure(\n  ");
        } else {
            self.out.push('#');
        }
        let _ = write!(self.out, "table(columns: {cols}, ");
        if t.headless {
            // No rule under a first row that is no header.
            self.out.push_str("stroke: (x, y) => if y == 0 { (top: 0.8pt) }, ");
        }
        self.out.push_str("align: (");
        for a in &t.aligns {
            self.out.push_str(match a {
                Align::None | Align::Left => "left, ",
                Align::Center => "center, ",
                Align::Right => "right, ",
            });
        }
        self.out.push_str("),\n");
        let mut rows: Vec<&[Cell]> = vec![&t.header];
        rows.extend(t.rows.iter().map(Vec::as_slice));
        for (r, row) in rows.iter().enumerate() {
            let head = r == 0 && !t.headless;
            self.out.push_str(if head { "  table.header(" } else { "  " });
            for (c, cell) in row.iter().enumerate() {
                if cell.merge != Merge::None {
                    continue;
                }
                let colspan = 1 + row[c + 1..].iter().take_while(|x| x.merge == Merge::Left).count();
                let rowspan =
                    1 + rows[r + 1..].iter().take_while(|row| row.get(c).is_some_and(|x| x.merge == Merge::Up)).count();
                // A header cell cannot span into the body.
                let rowspan = if r == 0 { 1 } else { rowspan };
                let (fill, content) = cell_fill(&cell.content);
                let mut args = Vec::new();
                if colspan > 1 {
                    args.push(format!("colspan: {colspan}"));
                }
                if rowspan > 1 {
                    args.push(format!("rowspan: {rowspan}"));
                }
                if let Some(f) = fill {
                    args.push(format!("fill: {}", color(f)));
                }
                if args.is_empty() {
                    self.out.push('[');
                } else {
                    let _ = write!(self.out, "table.cell({})[", args.join(", "));
                }
                let dark = fill.is_some_and(Color::is_dark);
                if dark {
                    let _ = write!(self.out, "#text(fill: {})[", light_text());
                }
                if head {
                    self.out.push_str("#strong[");
                }
                self.inlines(content);
                if head {
                    self.out.push_str("];");
                }
                if dark {
                    self.out.push_str("];");
                }
                self.out.push_str("], ");
            }
            self.out.push_str(if head { "),\n" } else { "\n" });
        }
        self.out.push(')');
        if wrap {
            if let Some(cap) = &t.caption {
                self.out.push_str(",\n  caption: [");
                self.inlines(cap);
                self.out.push(']');
            }
            self.out.push_str(",\n)");
            self.label(&t.label);
        } else {
            self.out.push(';');
        }
        self.out.push_str("\n\n");
    }

    fn container(&mut self, kind: ContainerKind, title: &[Inline], label: &Option<String>, blocks: &[Block]) {
        let title_arg = |w: &mut Self| {
            if title.is_empty() {
                w.out.push_str("none");
            } else {
                w.out.push('[');
                w.inlines(title);
                w.out.push(']');
            }
        };
        if kind.is_callout() {
            let _ = write!(self.out, "#rinee-callout({}, ", string(kind.name()));
            title_arg(self);
            self.out.push_str(")[");
            self.blocks_content(blocks);
            self.out.push(']');
            // Callouts are not numbered, so they cannot be referenced.
            self.out.push_str(";\n\n");
        } else if kind == ContainerKind::Proof {
            self.out.push_str("#rinee-proof(");
            title_arg(self);
            self.out.push_str(")[");
            self.blocks_content(blocks);
            self.out.push_str("];\n\n");
        } else {
            let _ = write!(
                self.out,
                "#figure(kind: {}, supplement: [{}], numbering: \"1\", outlined: false, caption: ",
                string(kind.name()),
                kind.display_name()
            );
            title_arg(self);
            self.out.push_str(")[");
            self.blocks_content(blocks);
            self.out.push(']');
            self.label(label);
            self.out.push_str("\n\n");
        }
    }

    fn inlines(&mut self, inlines: &[Inline]) {
        for i in inlines {
            self.inline(i);
        }
    }

    fn inline(&mut self, i: &Inline) {
        match &i.kind {
            InlineKind::Text(t) => {
                let at_start = self.at_line_start();
                self.out.push_str(&escape_text(t, at_start));
            }
            // An escaped quote stays straight.
            InlineKind::Escape(c @ ('"' | '\'')) => {
                self.out.push('\\');
                self.out.push(*c);
            }
            InlineKind::Escape(c) => {
                let mut b = [0; 4];
                let at_start = self.at_line_start();
                self.out.push_str(&escape_text(c.encode_utf8(&mut b), at_start));
            }
            InlineKind::Emoji(e) => self.out.push_str(e),
            InlineKind::Comment | InlineKind::Anchor(_) | InlineKind::Tag => {}
            InlineKind::SoftBreak => self.out.push(' '),
            InlineKind::HardBreak => self.out.push_str("#linebreak();"),
            InlineKind::Code { code, .. } => {
                let _ = write!(self.out, "#raw({});", string(code));
            }
            InlineKind::Math { math, .. } => {
                let _ = write!(self.out, "${}$", math.trim());
            }
            InlineKind::Emph(c) => self.wrap("#emph[", c),
            InlineKind::Strong(c) => self.wrap("#strong[", c),
            InlineKind::Strike(c) => self.wrap("#strike[", c),
            InlineKind::Highlight(c) => self.wrap("#highlight(fill: rgb(\"#fff3a3\"))[", c),
            InlineKind::Underline(c) => self.wrap("#underline[", c),
            InlineKind::Kbd(c) => self.wrap("#rinee-kbd[", c),
            InlineKind::Sub(c) => self.wrap("#sub[", c),
            InlineKind::Sup(c) => self.wrap("#super[", c),
            InlineKind::Color { color: col, background, children } => {
                let open = if *background {
                    // Text on a dark background is made light.
                    let light = if col.is_dark() { format!("#text(fill: {})[", light_text()) } else { String::new() };
                    format!("#highlight(fill: {}, extent: 1pt)[{light}", color(*col))
                } else {
                    format!("#text(fill: {})[", color(*col))
                };
                self.wrap(&open, children);
                if *background && col.is_dark() {
                    self.out.push_str("];");
                }
            }
            // A link within the document goes to its heading, or is text
            // when there is none.
            InlineKind::Link { url, children, .. } if url.starts_with('#') => {
                match crate::outline::anchor_target(self.doc, url) {
                    Some(at) => {
                        let own = self.doc.blocks.iter().find_map(|b| match &b.kind {
                            BlockKind::Heading { label, .. } if b.span.start == at => Some(label.clone()),
                            _ => None,
                        });
                        let label = own.flatten().unwrap_or_else(|| {
                            self.linked.insert(at);
                            heading_label(at)
                        });
                        self.wrap(&format!("#link(<{label}>)["), children);
                    }
                    None => self.inlines(children),
                }
            }
            InlineKind::Link { url, children, .. } => {
                let open = format!("#link({})[", string(url));
                self.wrap(&open, children);
            }
            InlineKind::Image { url, alt, attrs, .. } => {
                let _ = write!(self.out, "#box({});", image_call(url, alt, attrs, (self.image_ok)(url)));
            }
            InlineKind::Ref(label) => self.reference(label),
            InlineKind::Note { content, .. } => {
                self.out.push_str("#footnote[");
                self.inlines(content);
                self.out.push_str("];");
            }
            InlineKind::FootnoteRef(id) => {
                if let Some((&name, &blocks)) = self.footnotes.get_key_value(id.as_str())
                    && !self.open_notes.contains(&name)
                {
                    self.open_notes.push(name);
                    self.out.push_str("#footnote[");
                    self.blocks_content(blocks);
                    self.out.push_str("];");
                    self.open_notes.pop();
                }
            }
        }
    }

    fn wrap(&mut self, open: &str, children: &[Inline]) {
        self.out.push_str(open);
        self.inlines(children);
        self.out.push_str("];");
    }

    fn reference(&mut self, label: &str) {
        match self.targets.get(label) {
            // Not a label here: an entry of the bibliography.
            None if self.settings.bibliography.is_some() => {
                let _ = write!(self.out, "#cite(<{label}>);");
            }
            // A dangling reference would fail the whole build; show it instead.
            None => {
                let _ = write!(self.out, "#text(fill: red)[\\@{}];", escape_text(label, false));
            }
            // Unnumbered headings can't be referenced: link to them by title.
            Some(t) if t.heading && !self.settings.numbered => {
                let _ = write!(self.out, "#link(<{label}>)[{}];", escape_text(&t.text, false));
            }
            Some(_) => {
                let _ = write!(self.out, "#ref(<{label}>);");
            }
        }
    }

    /// Whether the next text starts a line of markup, where `-`, `+`, `=` and
    /// `1.` would start a list or heading.
    fn at_line_start(&self) -> bool {
        let tail = self.out.rsplit('\n').next().unwrap_or("");
        tail.trim().is_empty() || tail.ends_with('[')
    }
}

/// Typst cell fill when a cell's whole content is one background color tag.
fn cell_fill(content: &[Inline]) -> (Option<Color>, &[Inline]) {
    let non_space: Vec<&Inline> =
        content.iter().filter(|i| !matches!(&i.kind, InlineKind::Text(t) if t.trim().is_empty())).collect();
    if let [Inline { kind: InlineKind::Color { color, background: true, children }, .. }] = non_space.as_slice() {
        return (Some(*color), children);
    }
    (None, content)
}

/// The image, or when it can't be read (not `ok`), a placeholder its size.
/// Its `alt` text is what a screen reader says for it in the tagged PDF.
fn image_call(url: &str, alt: &str, attrs: &[(String, String)], ok: bool) -> String {
    let mut call = format!("{}({}", if ok { "image" } else { "rinee-missing" }, string(url));
    for (k, v) in attrs {
        if matches!(k.as_str(), "width" | "height")
            && let Some(len) = length(v)
        {
            let _ = write!(call, ", {k}: {len}");
        }
    }
    if ok && !alt.trim().is_empty() {
        let _ = write!(call, ", alt: {}", string(alt.trim()));
    }
    call.push(')');
    call
}

/// Validates a user length (`60%`, `5cm`, `120pt`, `3in`, `40mm`, `2em`, or a
/// bare number meaning pixels at 96 dpi).
fn length(v: &str) -> Option<String> {
    let v = v.trim();
    let units = ["%", "cm", "mm", "pt", "in", "em"];
    for u in units {
        if let Some(n) = v.strip_suffix(u)
            && let Ok(n) = n.trim().parse::<f64>()
            && n.is_finite()
            && n >= 0.0
        {
            return Some(format!("{n}{u}"));
        }
    }
    let px = v.strip_suffix("px").unwrap_or(v).trim().parse::<f64>().ok()?;
    (px.is_finite() && px >= 0.0).then(|| format!("{}pt", px * 0.75))
}

fn color(c: Color) -> String {
    format!("rgb(\"{}\")", c.to_hex())
}

/// Text on a dark background.
fn light_text() -> String {
    format!("rgb(\"{}\")", crate::color::LIGHT_TEXT)
}

/// A Typst string literal.
fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Escapes text for Typst markup.
fn escape_text(s: &str, at_line_start: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut line_start = at_line_start;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' | '*' | '_' | '`' | '#' | '$' | '@' | '<' | '>' | '[' | ']' | '~' | '/' => {
                out.push('\\');
                out.push(c);
            }
            // `--` and `---` would become dashes and `-?` a soft hyphen.
            '-' if line_start || matches!(chars.get(i + 1), Some('-' | '?')) => out.push_str("\\-"),
            '+' | '=' if line_start => {
                out.push('\\');
                out.push(c);
            }
            '.' if matches!(chars.get(i + 1), Some('.')) && matches!(chars.get(i + 2), Some('.')) => {
                // `...` would become an ellipsis; that is fine typographically.
                out.push(c);
            }
            d if line_start && d.is_ascii_digit() => {
                // `1.` at the start of a line would start a numbered list.
                let mut j = i;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    out.push(chars[j]);
                    j += 1;
                }
                if chars.get(j) == Some(&'.') {
                    out.push_str("\\.");
                    j += 1;
                }
                i = j;
                line_start = false;
                continue;
            }
            _ => out.push(c),
        }
        if !c.is_whitespace() {
            line_start = false;
        }
        i += 1;
    }
    out
}

/// Separates the generated preamble from the document body.
const BODY_MARKER: &str = "\n// Document\n";

/// Helper definitions every generated document starts with.
const PREAMBLE: &str = r##"#set par(justify: true, leading: 0.7em, spacing: 1.2em)
// A note's later paragraphs indented past its text, so they read as the
// note's, not the page's.
#show footnote.entry: set par(spacing: 0.7em, first-line-indent: 2em)
#let rinee-missing(name, width: auto, height: auto) = box(
  width: width, height: height, inset: 6pt, stroke: 0.6pt + rgb("#d1242f"),
  text(size: 0.85em, fill: rgb("#d1242f"))[Missing image: #text(font: "DejaVu Sans Mono", name)],
)
#set list(indent: 0.6em)
#set enum(indent: 0.6em)
#set table(
  stroke: (x, y) => if y == 0 { (top: 0.8pt, bottom: 0.5pt) },
  inset: (x: 8pt, y: 5pt),
)
#show table: it => block(stroke: (bottom: 0.8pt), it)
#show figure.where(kind: table): set figure.caption(position: top)
#show figure: set block(breakable: true)
#show heading: set block(above: 1.6em, below: 0.9em)
#show heading.where(level: 1): set text(size: 1.35em)
#show heading.where(level: 2): set text(size: 1.15em)
#show link: set text(fill: rgb("#1d4ed8"))
#show raw.where(block: false): box.with(fill: luma(242), inset: (x: 3pt, y: 0pt), outset: (y: 3pt), radius: 2pt)
#show raw.where(block: true): block.with(fill: luma(245), inset: 10pt, radius: 4pt, width: 100%)
#show raw: set text(font: "DejaVu Sans Mono", size: 0.9em)
#show quote.where(block: true): it => block(
  stroke: (left: 2pt + luma(200)), inset: (left: 12pt, y: 4pt), it.body,
)

#let rinee-title(title, subtitle, author, date, abstract, abstract-name) = {
  set align(center)
  block(below: 2em, {
    if title != none { text(size: 2em, weight: "bold", title); linebreak() }
    if subtitle != none { v(0.2em); text(size: 1.2em, fill: luma(80), subtitle); linebreak() }
    if author != none or date != none { v(0.6em) }
    if author != none { text(size: 1.05em, author); linebreak() }
    if date != none { text(fill: luma(100), date) }
    if abstract != none {
      v(1.2em)
      block(width: 85%, {
        text(weight: "bold", abstract-name)
        set par(justify: true)
        align(start, text(size: 0.92em, abstract))
      })
    }
  })
}

#let rinee-toc() = {
  outline(indent: auto)
  pagebreak(weak: true)
}

#let rinee-diagram(data) = align(center, layout(size => {
  let w = measure(image(data)).width
  block(above: 1.2em, below: 1.2em, image(data, width: calc.min(w, size.width)))
}))

#let rinee-kbd(body) = box(
  stroke: 0.5pt + luma(160),
  radius: 2pt,
  inset: (x: 3pt),
  outset: (y: 2.5pt),
  fill: luma(246),
  text(size: 0.82em, font: "DejaVu Sans Mono", body),
)

#let rinee-rule() = align(center, line(length: 30%, stroke: 0.6pt + luma(170)))

// Typst's own bullets, in a box as wide as a task's.
#let rinee-bullet(depth) = box(width: 0.8em, align(center, ([•], [‣], [–]).at(calc.rem(depth, 3))))

#let rinee-task(done) = box(
  width: 0.8em, height: 0.8em, stroke: 0.6pt, radius: 1.5pt, baseline: 0.1em,
  if done { align(center + horizon, text(size: 0.75em, sym.checkmark)) },
)

#let rinee-callout-colors = (
  note: rgb("#2563eb"), tip: rgb("#059669"), warning: rgb("#d97706"), important: rgb("#7c3aed"),
  caution: rgb("#dc2626"), details: rgb("#57606a"),
)
#let rinee-callout-names = (note: "Note", tip: "Tip", warning: "Warning", important: "Important", caution: "Caution", details: "Details")

#let rinee-callout(kind, title, body) = {
  let c = rinee-callout-colors.at(kind)
  block(
    width: 100%, inset: (x: 12pt, y: 10pt), radius: 4pt, breakable: true,
    fill: c.lighten(92%), stroke: (left: 3pt + c),
    {
      text(fill: c, weight: "bold", if title == none { rinee-callout-names.at(kind) } else { title })
      parbreak()
      body
    },
  )
}

#let rinee-proof(title, body) = block(width: 100%, breakable: true, {
  emph(if title == none [Proof.] else [Proof (#title).])
  [ ]
  body
  h(1fr)
  sym.wj
  sym.square.stroked
})

#let rinee-env(it) = block(width: 100%, breakable: true, above: 1.2em, below: 1.2em, align(left, {
  strong[#it.supplement #context it.counter.display(it.numbering)]
  if it.caption != none [ (#it.caption.body)]
  strong[.]
  [ ]
  if it.kind == "definition" or it.kind == "example" { it.body } else { emph(it.body) }
}))

#show figure.where(kind: "theorem"): it => rinee-env(it)
#show figure.where(kind: "lemma"): it => rinee-env(it)
#show figure.where(kind: "definition"): it => rinee-env(it)
#show figure.where(kind: "example"): it => rinee-env(it)
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn body(src: &str) -> String {
        let t = to_typst(&parse(src));
        let rest = &t[t.find(BODY_MARKER).unwrap() + BODY_MARKER.len()..];
        rest.trim().to_owned()
    }

    #[test]
    fn escapes_markup_characters() {
        assert_eq!(escape_text("a*b_c#d$e@f<g>[h]", false), "a\\*b\\_c\\#d\\$e\\@f\\<g\\>\\[h\\]");
        assert_eq!(escape_text("- not a list", true), "\\- not a list");
        assert_eq!(escape_text("1. not a list", true), "1\\. not a list");
        assert_eq!(escape_text("= no", true), "\\= no");
        assert_eq!(escape_text("a - b = c", false), "a - b = c");
        assert_eq!(escape_text("a--b", false), "a\\--b");
        assert_eq!(escape_text("http://x", false), "http:\\/\\/x");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }

    #[test]
    fn lengths() {
        assert_eq!(length("60%").as_deref(), Some("60%"));
        assert_eq!(length("5cm").as_deref(), Some("5cm"));
        assert_eq!(length("400").as_deref(), Some("300pt"));
        assert_eq!(length("400px").as_deref(), Some("300pt"));
        assert_eq!(length("big"), None);
        assert_eq!(length("-3cm"), None);
    }

    #[test]
    fn headings_and_paragraphs() {
        assert_eq!(body("# Intro {#sec-intro}\n\nHello *world*."), "= Intro <sec-intro>\n\nHello #emph[world];.");
    }

    #[test]
    fn colors_and_inline_formatting() {
        assert_eq!(
            body("{red}hot{/} {bg:#ff0}warm{/}"),
            "#text(fill: rgb(\"#ff0000\"))[hot]; #highlight(fill: rgb(\"#ffff00\"), extent: 1pt)[warm];"
        );
        assert_eq!(
            body("{bg:navy}night{/}"),
            "#highlight(fill: rgb(\"#000080\"), extent: 1pt)[#text(fill: rgb(\"#f6f8fa\"))[night];];"
        );
        assert_eq!(body("`a\"b` and $x^2$"), "#raw(\"a\\\"b\");and $x^2$".replace(";and", "; and"));
        assert_eq!(body("H~2~O, m^2^"), "H#sub[2];O, m#super[2];");
        assert_eq!(
            body("API\n: *Interface*.\n: Word.\n\nSLA\n: Level."),
            "#terms(tight: true, terms.item[API][#emph[Interface];.\n\nWord.], terms.item[SLA][Level.]);"
        );
        assert_eq!(body("\\\"so\\' \"curly\""), "\\\"so\\' \"curly\"");
        let t = to_typst(&parse("### Small"));
        assert!(t.contains("#set heading(numbering: (..n) => numbering(\"1.1\", ..n.pos().slice(2)))"), "{t}");
        assert_eq!(body("Fast^[In *tests*.] code."), "Fast#footnote[In #emph[tests];.]; code.");
    }

    #[test]
    fn anchor_links_go_to_their_heading() {
        let src = "[a](#next-steps), [b](#gone), [c](#sc)\n\n# Next steps\n\n## Scope {#sc}\n\n# Other\n";
        let t = to_typst(&parse(src));
        let at = src.find("# Next").unwrap();
        assert!(t.contains(&format!("#link(<rinee-h-{at}>)[a];, b, #link(<sc>)[c];")), "{t}");
        assert!(t.contains(&format!("= Next steps <rinee-h-{at}>\n")), "{t}");
        assert!(t.contains("== Scope <sc>\n") && t.contains("= Other\n"), "{t}");
    }

    #[test]
    fn unknown_refs_cite_the_bibliography() {
        let b = body("---\nbibliography: refs.bib\n---\n# A {#a}\n\nsee @a and @knuth:84");
        assert!(b.ends_with("see #ref(<a>); and #cite(<knuth:84>);\n\n#bibliography(\"refs.bib\")"), "{b}");
        let b = body("---\nbibliography: refs.bib\ncitation-style: apa\n---\nx");
        assert!(b.ends_with("#bibliography(\"refs.bib\", style: \"apa\")"), "{b}");
    }

    #[test]
    fn dangling_refs_do_not_break_the_build() {
        assert_eq!(body("see @nope"), "see #text(fill: red)[\\@nope];");
        // Callouts and proofs are not numbered, so their labels are no targets.
        let b = body("::: note {#n}\nx\n:::\n\n::: proof {#p}\ny\n:::\n\nsee @n @p");
        assert!(b.ends_with("see #text(fill: red)[\\@n]; #text(fill: red)[\\@p];"), "{b}");
        assert!(body("# A {#a}\n\nsee @a").ends_with("see #ref(<a>);"));
    }

    #[test]
    fn labeled_equations_are_numbered() {
        let b = body("$$\nx = 1\n$$ {#eq-x}\n\n$$ y $$");
        assert!(b.contains("#[#set math.equation(numbering: \"(1)\")\n$ x = 1 $ <eq-x>]"));
        assert!(b.ends_with("$ y $"));
    }

    #[test]
    fn tables_with_spans_fills_and_captions() {
        let b = body("| A | B |\n|---|--:|\n| {bg:#d4f7d4}1{/} | < |\n| ^ | 2 |\n: Cap {#tbl-x}");
        assert!(b.starts_with("#figure(\n  table(columns: 2, align: (left, right, ),"));
        assert!(b.contains("table.header([#strong[A];], [#strong[B];], ),"));
        // An HTML table with no <th>: no header, nor rule under its first row.
        let grid = body("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>");
        assert!(
            grid.contains("stroke: (x, y) => if y == 0 { (top: 0.8pt) }, ") && !grid.contains("table.header"),
            "{grid}"
        );
        assert!(grid.contains("  [a], [b], \n"), "{grid}");
        assert!(b.contains("table.cell(colspan: 2, rowspan: 2, fill: rgb(\"#d4f7d4\"))[1], "));
        assert!(b.contains("caption: [Cap]"));
        let dark = body("| A |\n|---|\n| {bg:navy}n{/} |");
        assert!(dark.contains("table.cell(fill: rgb(\"#000080\"))[#text(fill: rgb(\"#f6f8fa\"))[n];]"), "{dark}");
        assert!(b.ends_with(") <tbl-x>"));
    }

    #[test]
    fn footnotes_are_inlined() {
        assert_eq!(body("Claim[^1].\n\n[^1]: Source."), "Claim#footnote[Source.];.");
    }

    #[test]
    fn footnotes_citing_each_other_end() {
        assert_eq!(body("A[^a].\n\n[^a]: See[^a]."), "A#footnote[See.];.");
        assert_eq!(body("A[^a].\n\n[^a]: See[^b].\n\n[^b]: And[^a]."), "A#footnote[See#footnote[And.];.];.");
    }

    #[test]
    fn lists_use_functions() {
        assert_eq!(body("<p align=\"right\">*Me*</p>"), "#align(right)[#emph[Me];];");
        assert_eq!(body("<div>\n\n*Me*\n\n</div>"), "#emph[Me];");
        assert_eq!(body("<h1 align=\"center\">App</h1>"), "#align(center)[\n= App\n];");
        assert_eq!(
            body("- a\n- [x] b\n  - c\n  - [ ] d"),
            "#list(tight: true, marker: [], [#rinee-bullet(0); a], [#rinee-task(true); b\n\n#list(tight: true, \
             marker: [], [#rinee-bullet(1); c], [#rinee-task(false); d]);]);"
        );
        assert_eq!(body("- [ ] a"), "#list(tight: true, marker: [], [#rinee-task(false); a]);");
        assert_eq!(body("3. a\n4. b"), "#enum(tight: true, start: 3, [a], [b]);");
    }

    #[test]
    fn containers() {
        assert!(body("::: note\nHi\n:::").starts_with("#rinee-callout(\"note\", none)[Hi];"));
        assert_eq!(
            body("::: theorem Main {#thm}\nTrue.\n:::"),
            "#figure(kind: \"theorem\", supplement: [Theorem], numbering: \"1\", outlined: false, caption: [Main])[True.] <thm>"
        );
    }

    #[test]
    fn title_block_from_front_matter() {
        let t = to_typst(&parse("---\ntitle: Bench\nauthor: Me\ntoc: true\n---\nx"));
        assert!(t.contains("#set document(title: \"Bench\", author: \"Me\")"));
        assert!(t.contains("#rinee-title([Bench], none, [Me], none, none, [Abstract]);"));
        assert!(t.contains("#rinee-toc();"));
        let t = to_typst(&parse("# A\n\n[TOC]\n\nText"));
        assert!(t.contains("#outline(indent: auto)\n\n") && !t.contains("TOC"), "{t}");
        let t = to_typst(&parse("```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nnot one\n```"));
        assert!(t.contains("#rinee-diagram(bytes(\"<svg") && t.contains("#raw(\"not one\""), "{t}");
        let t = to_typst(&parse("A\n\n<!-- secret -->\n\nB <!-- secret --> C"));
        assert!(!t.contains("secret"), "{t}");
        let t = to_typst(&parse("<u>Under</u> <kbd>S</kbd>"));
        assert!(t.contains("#underline[Under]") && t.contains("#rinee-kbd[S]"), "{t}");
        let t = to_typst(&parse("Shipped :tada:"));
        assert!(t.contains("Shipped 🎉") && !t.contains(":tada:"), "{t}");
        let t = to_typst(&parse("---\nabstract: We *test* it.\nlang: de\n---\nx"));
        assert!(t.contains("#rinee-title(none, none, none, none, [We \\*test\\* it.], [Zusammenfassung]);"), "{t}");
    }

    #[test]
    fn the_first_heading_titles_an_untitled_pdf() {
        let t = to_typst(&parse("Intro\n\n# Q4 *Report*\n\n## Costs"));
        assert!(t.contains("#set document(title: \"Q4 Report\")"), "{t}");
        // Only in its metadata: no title block is added to the page.
        assert!(!t.contains("#rinee-title("), "{t}");
        assert!(!to_typst(&parse("Just text")).contains("#set document("));
    }

    #[test]
    fn page_breaks() {
        let t = to_typst(&parse("Cover\n\n\\newpage\n\n# One"));
        assert!(t.contains("Cover\n\n#pagebreak(weak: true)\n\n"), "{t}");
    }

    #[test]
    fn images_carry_their_alt_text() {
        let t = to_typst_with(&parse("![A \"bar\" chart](c.png){width=50%}\n\nLogo ![ ](l.png)"), &|_| true);
        assert!(t.contains("image(\"c.png\", width: 50%, alt: \"A \\\"bar\\\" chart\")"), "{t}");
        assert!(t.contains("#box(image(\"l.png\"));"), "{t}");
    }

    #[test]
    fn missing_images_have_a_placeholder() {
        let doc = parse("![Chart](gone.png){width=60% #fig-c}\n\nInline ![x](ok.png) and ![y](gone.png).");
        let t = to_typst_with(&doc, &|url| url != "gone.png");
        assert!(t.contains("#figure(rinee-missing(\"gone.png\", width: 60%), kind: image, caption: [Chart])"), "{t}");
        assert!(
            t.contains("#box(image(\"ok.png\", alt: \"x\"));") && t.contains("#box(rinee-missing(\"gone.png\"));"),
            "{t}"
        );
        assert!(t.contains("#let rinee-missing("), "{t}");
    }
}
