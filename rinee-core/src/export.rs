//! Clean HTML for documents leaving rinee: pasted into mail or a word
//! processor, or saved as a web page. Styles are inline, since pasting
//! drops style sheets. Math stays as its source.

use std::collections::HashMap;
use std::fmt::Write;

use crate::ast::{Block, BlockKind, Cell, ContainerKind, Document, Inline, InlineKind, Merge, Table};
use crate::html::escape;
use crate::quotes::{Quoter, Quotes};
use crate::refs::{Numbering, numbering};

/// What an exported page draws with.
pub trait PageResources {
    /// Rendered markup (SVG) for a formula, `true` for a display one, when
    /// available; formulas without it are written as their source.
    fn math(&self, _math: &str, _display: bool) -> Option<String> {
        None
    }

    /// A Mermaid diagram's SVG, when drawn; without it the code is written.
    fn diagram(&self, _code: &str) -> Option<String> {
        None
    }

    /// Where the page finds the image the document calls `url`.
    fn image_url(&self, url: &str) -> String {
        url.to_owned()
    }

    /// How a citation of bibliography entry `key` reads, as HTML, when the
    /// citations have been formatted; uncited, it reads `@key`.
    fn cite(&self, _key: &str) -> Option<String> {
        None
    }

    /// The bibliography's entries, as HTML, closing the page.
    fn bibliography(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Citations formatted elsewhere: how each cited key reads, and the
/// bibliography's entries, as HTML.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Citations {
    pub cites: HashMap<String, String>,
    pub entries: Vec<String>,
    /// Cited keys the bibliography has no entry for.
    pub missing: Vec<String>,
    /// Every key of the bibliography, with how its entry reads in short.
    pub available: Vec<(String, String)>,
}

/// Formulas as source and images from `image_src` (as written when it has
/// none), citing `citations`; `bibliography` adds their entries at the end.
struct Copied<'a> {
    citations: &'a Citations,
    image_src: ImageSrc<'a>,
    bibliography: bool,
}

/// What an image the document calls `url` can be found at once pasted
/// elsewhere, such as its data URL, when known.
pub type ImageSrc<'a> = &'a dyn Fn(&str) -> Option<String>;

impl PageResources for Copied<'_> {
    fn image_url(&self, url: &str) -> String {
        (self.image_src)(url).unwrap_or_else(|| url.to_owned())
    }
    fn cite(&self, key: &str) -> Option<String> {
        self.citations.cites.get(key).cloned()
    }
    fn bibliography(&self) -> Vec<String> {
        if self.bibliography { self.citations.entries.clone() } else { Vec::new() }
    }
}

/// The document's body as an HTML fragment.
pub fn to_html(doc: &Document) -> String {
    to_html_cited(doc, &Citations::default(), &|_| None)
}

/// The document's body as an HTML fragment, citing `citations` and ending
/// with their bibliography.
pub fn to_html_cited(doc: &Document, citations: &Citations, image_src: ImageSrc) -> String {
    write_html(doc, numbering(doc), doc, &Copied { citations, image_src, bibliography: true }, false)
}

/// HTML for `part`, the text of `whole` from byte `offset` on (a copied
/// selection): numbers, references and footnotes read as in the whole.
pub fn to_html_part(whole: &Document, offset: usize, part: &Document) -> String {
    to_html_part_cited(whole, offset, part, &Citations::default(), &|_| None)
}

/// As `to_html_part`, citing `citations` (without the bibliography).
pub fn to_html_part_cited(
    whole: &Document,
    offset: usize,
    part: &Document,
    citations: &Citations,
    image_src: ImageSrc,
) -> String {
    let mut n = numbering(whole);
    n.blocks = n.blocks.into_iter().filter_map(|(at, label)| Some((at.checked_sub(offset)?, label))).collect();
    write_html(part, n, whole, &Copied { citations, image_src, bibliography: false }, false)
}

/// `toc` adds a table of contents linking to the top-level headings.
fn write_html(
    doc: &Document,
    numbering: Numbering,
    footnotes_from: &Document,
    res: &dyn PageResources,
    toc: bool,
) -> String {
    let mut w = Writer {
        numbering,
        res,
        doc,
        heading_ids: crate::outline::heading_ids(doc).into_iter().collect(),
        footnotes: Vec::new(),
        defs: HashMap::new(),
        out: String::new(),
        quotes: Quotes::for_lang(doc.front_matter.as_ref().and_then(|f| f.get("lang")).unwrap_or("")),
        quoter: Quoter::new(Quotes::for_lang("")),
        inline_depth: 0,
    };
    collect_footnotes(&footnotes_from.blocks, &mut w.defs);
    if toc {
        w.toc(&doc.blocks, crate::locale::of(doc).outline);
    }
    w.blocks(&doc.blocks);
    w.footnotes();
    w.bibliography(crate::locale::of(doc).bibliography);
    w.out
}

/// Escaped code, colored as the editor colors it, with inline styles that
/// survive pasting into an email or a word processor.
fn highlighted(lang: &str, code: &str) -> String {
    use crate::highlight::Token;
    let mut out = String::with_capacity(code.len());
    let mut pos = 0;
    for (r, token) in crate::highlight::highlight(lang, code) {
        out.push_str(&escape(&code[pos..r.start]));
        let style = match token {
            Token::Keyword => "color:#a626a4",
            Token::String => "color:#2f7d32",
            Token::Number => "color:#b45309",
            Token::Comment => "color:#8b949e;font-style:italic",
            Token::Inserted => "color:#2f7d32",
            Token::Deleted => "color:#c62828",
        };
        let _ = write!(out, "<span style=\"{style}\">{}</span>", escape(&code[r.clone()]));
        pos = r.end;
    }
    out.push_str(&escape(&code[pos..]));
    out
}

/// A standalone web page holding the document, drawn with `res`.
pub fn to_html_page(doc: &Document, res: &dyn PageResources) -> String {
    let fm = doc.front_matter.as_ref();
    // As the PDF reads it.
    let toc = fm
        .and_then(|f| f.get("toc"))
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1"));
    let title = crate::outline::title(doc).unwrap_or_else(|| "Untitled".to_owned());
    let lang = fm.and_then(|f| f.get("lang")).unwrap_or("en");
    let mut head = String::new();
    if let Some(f) = fm {
        if let Some(t) = f.get("title") {
            let _ = writeln!(head, "<h1 class=\"title\">{}</h1>", escape(t));
        }
        let byline: Vec<&str> = ["subtitle", "author", "date"].iter().filter_map(|k| f.get(k)).collect();
        if !byline.is_empty() {
            let _ = writeln!(head, "<p class=\"byline\">{}</p>", escape(&byline.join(" · ")));
        }
        if let Some(a) = f.get("abstract").map(str::trim).filter(|a| !a.is_empty()) {
            let _ = writeln!(
                head,
                "<section class=\"abstract\"><p class=\"abstract-name\">{}</p><p>{}</p></section>",
                escape(crate::locale::of(doc).abstract_),
                escape(a)
            );
        }
    }
    format!(
        "<!doctype html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n\
         <style>{PAGE_CSS}</style>\n</head>\n<body>\n{head}{}</body>\n</html>\n",
        escape(lang),
        escape(&title),
        write_html(doc, numbering(doc), doc, res, toc)
    )
}

/// `url`, an image path in the document at `doc_path`, as a path from a
/// page saved at `out_path`. URLs and absolute paths are kept.
pub fn rebase_image(url: &str, doc_path: &str, out_path: &str) -> String {
    let has_scheme = url.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.chars().all(char::is_alphanumeric));
    let is_drive = url.as_bytes().get(1) == Some(&b':');
    if has_scheme || is_drive || url.starts_with(['/', '\\']) {
        return url.to_owned();
    }
    let parts = |p: &str| -> Vec<String> { p.split(['/', '\\']).map(str::to_owned).collect() };
    let dir = |p: &str| {
        let mut v = parts(p);
        v.pop();
        v
    };
    let mut target = dir(doc_path);
    for part in parts(url) {
        match part.as_str() {
            "." | "" => {}
            ".." if target.len() > 1 => {
                target.pop();
            }
            _ => target.push(part),
        }
    }
    let from = dir(out_path);
    let common = from.iter().zip(&target).take_while(|(a, b)| a == b).count();
    // Nothing shared, as on another drive: only the full path works.
    if common == 0 {
        return target.join("/");
    }
    let mut rel = vec![".."; from.len() - common].join("/");
    for part in &target[common..] {
        if !rel.is_empty() {
            rel.push('/');
        }
        rel.push_str(part);
    }
    rel
}

const PAGE_CSS: &str = "body{max-width:46rem;margin:3rem auto;padding:0 1.5rem;\
font:17px/1.6 'Iowan Old Style',Charter,Georgia,serif;color:#24292f}\
.title{margin-bottom:.2em}.byline{color:#6e7781;margin-top:0}\
.abstract{margin:1.5em 2em;font-size:.95em}.abstract-name{font-weight:bold;text-align:center;margin-bottom:.3em}\
code,pre{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:.88em}\
.diagram{text-align:center;margin:1em 0}.diagram svg{max-width:100%;height:auto}\
kbd{font:.8em ui-monospace,Menlo,Consolas,monospace;padding:.1em .4em;border:1px solid #d0d7de;\
border-bottom-width:2px;border-radius:4px;background:#f6f8fa;color:#24292f}\
img{max-width:100%}";

struct Writer<'a> {
    numbering: Numbering,
    res: &'a dyn PageResources,
    doc: &'a Document,
    /// Each top-level heading's id, for the table of contents and `#anchor`
    /// links to reach.
    heading_ids: HashMap<usize, String>,
    /// Footnote ids in the order first referenced.
    footnotes: Vec<String>,
    defs: HashMap<String, Vec<Block>>,
    out: String,
    /// Quotes curled as in the PDF, a paragraph at a time.
    quotes: Quotes,
    quoter: Quoter,
    /// How deep in inline content: at 0 a new paragraph's text starts.
    inline_depth: usize,
}

fn collect_footnotes(blocks: &[Block], defs: &mut HashMap<String, Vec<Block>>) {
    for b in blocks {
        match &b.kind {
            BlockKind::FootnoteDef { id, blocks } => {
                defs.entry(id.clone()).or_insert_with(|| blocks.clone());
            }
            BlockKind::Quote(inner)
            | BlockKind::Container { blocks: inner, .. }
            | BlockKind::Aligned { blocks: inner, .. } => collect_footnotes(inner, defs),
            BlockKind::List(l) => l.items.iter().for_each(|i| collect_footnotes(&i.blocks, defs)),
            BlockKind::DefList(items) => {
                items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| collect_footnotes(bs, defs))
            }
            _ => {}
        }
    }
}

impl Writer<'_> {
    /// A heading's id: its label, or one made up when every heading needs one.
    fn heading_id(&self, b: &Block, label: &Option<String>) -> Option<String> {
        label.clone().or_else(|| self.heading_ids.get(&b.span.start).cloned())
    }

    /// A list linking to each top-level heading, under `title`.
    fn toc(&mut self, blocks: &[Block], title: &str) {
        let _ = write!(
            self.out,
            "<nav class=\"toc\"><p><strong>{}</strong></p>\n<ul style=\"list-style:none;padding:0\">\n",
            escape(title)
        );
        for b in blocks {
            let BlockKind::Heading { level, content, label, .. } = &b.kind else { continue };
            let Some(id) = self.heading_id(b, label) else { continue };
            let indent = f32::from(level.saturating_sub(1)) * 1.5;
            let number =
                self.numbering.blocks.get(&b.span.start).map(|n| format!("{} ", escape(n))).unwrap_or_default();
            let _ = writeln!(
                self.out,
                "<li style=\"margin-left:{indent}em\"><a href=\"#{}\">{number}{}</a></li>",
                escape(&id),
                escape(&crate::ast::plain_text(content))
            );
        }
        self.out.push_str("</ul></nav>\n");
    }

    fn blocks(&mut self, blocks: &[Block]) {
        for b in blocks {
            self.block(b, false);
        }
    }

    fn block(&mut self, b: &Block, tight: bool) {
        let num = self.numbering.blocks.get(&b.span.start).cloned();
        match &b.kind {
            BlockKind::Paragraph(inl) if tight => {
                self.inlines(inl);
                self.out.push('\n');
            }
            BlockKind::Paragraph(inl) => self.wrap("p", "", inl),
            BlockKind::Heading { level, content, label, align } => {
                let level = (*level).clamp(1, 6);
                let id = match self.heading_id(b, label) {
                    Some(id) => format!(" id=\"{}\"", escape(&id)),
                    None => String::new(),
                };
                let style = match align {
                    crate::ast::Align::None => String::new(),
                    a => format!(" style=\"text-align:{}\"", a.name()),
                };
                let _ = write!(self.out, "<h{level}{id}{style}>");
                if let Some(n) = &num {
                    let _ = write!(self.out, "{} ", escape(n));
                }
                self.inlines(content);
                let _ = writeln!(self.out, "</h{level}>");
            }
            BlockKind::Figure { image, label } => {
                let id = label.as_ref().map(|l| format!(" id=\"{}\"", escape(l))).unwrap_or_default();
                let _ = write!(self.out, "<figure{id} style=\"margin:1em 0;text-align:center\">");
                self.inline(image);
                if let InlineKind::Image { alt, .. } = &image.kind
                    && !alt.trim().is_empty()
                {
                    let caption = match &num {
                        Some(n) => format!("{n}: {}", alt.trim()),
                        None => alt.trim().to_owned(),
                    };
                    let _ = write!(self.out, "<figcaption>{}</figcaption>", escape(&caption));
                }
                self.out.push_str("</figure>\n");
            }
            BlockKind::CodeBlock { code, lang, .. }
                if let Some(svg) = crate::diagram::is_diagram(lang).then(|| self.res.diagram(code)).flatten() =>
            {
                let _ = writeln!(self.out, "<div class=\"diagram\">{svg}</div>");
            }
            BlockKind::CodeBlock { code, lang, .. } => {
                let class =
                    if lang.is_empty() { String::new() } else { format!(" class=\"language-{}\"", escape(lang)) };
                let _ = writeln!(
                    self.out,
                    "<pre style=\"background:#f4f4f2;padding:12px 16px;border-radius:6px;overflow:auto\">\
                     <code{class}>{}</code></pre>",
                    highlighted(lang, code.trim_end_matches('\n'))
                );
            }
            BlockKind::MathBlock { math, label } => {
                let id = label.as_ref().map(|l| format!(" id=\"{}\"", escape(l))).unwrap_or_default();
                let n = num.map(|n| format!(" <span>{}</span>", escape(&n))).unwrap_or_default();
                let body = self.res.math(math, true).unwrap_or_else(|| format!("<code>{}</code>", escape(math.trim())));
                let _ = writeln!(self.out, "<p{id} class=\"math\" style=\"text-align:center\">{body}{n}</p>");
            }
            BlockKind::Aligned { align: crate::ast::Align::None, blocks } => self.blocks(blocks),
            BlockKind::Aligned { align, blocks } => {
                let _ = writeln!(self.out, "<div style=\"text-align:{}\">", align.name());
                self.blocks(blocks);
                self.out.push_str("</div>\n");
            }
            BlockKind::Quote(inner) => {
                self.out.push_str(
                    "<blockquote style=\"border-left:3px solid #d0d7de;margin:0;padding-left:1em;color:#57606a\">\n",
                );
                self.blocks(inner);
                self.out.push_str("</blockquote>\n");
            }
            BlockKind::List(l) => {
                let tag = if l.ordered { "ol" } else { "ul" };
                let start = if l.ordered && l.start != 1 { format!(" start=\"{}\"", l.start) } else { String::new() };
                let _ = writeln!(self.out, "<{tag}{start}>");
                for item in &l.items {
                    let mark = item.task.map(|done| if done { "☑" } else { "☐" });
                    let boxed = mark.is_some() && !l.ordered;
                    self.out.push_str(if boxed { "<li style=\"list-style:none\">" } else { "<li>" });
                    let at = self.out.len();
                    for b in &item.blocks {
                        self.block(b, l.tight);
                    }
                    if let Some(mark) = mark {
                        // At the start of the item's text, in its paragraph if
                        // loose; where the bullet was, as in the editor.
                        let at = if self.out[at..].starts_with("<p>") { at + 3 } else { at };
                        let mark = if boxed {
                            format!(
                                "<span style=\"display:inline-block;width:1.25em;margin-left:-1.25em\">{mark}</span>"
                            )
                        } else {
                            format!("{mark} ")
                        };
                        self.out.insert_str(at, &mark);
                    }
                    self.out.push_str("</li>\n");
                }
                let _ = writeln!(self.out, "</{tag}>");
            }
            BlockKind::DefList(items) => {
                self.out.push_str("<dl>\n");
                for it in items {
                    self.out.push_str("<dt>");
                    self.inlines(it.term_inlines());
                    self.out.push_str("</dt>\n");
                    for d in &it.defs {
                        self.out.push_str("<dd>");
                        for b in &d.blocks {
                            self.block(b, d.blocks.len() == 1);
                        }
                        self.out.push_str("</dd>\n");
                    }
                }
                self.out.push_str("</dl>\n");
            }
            BlockKind::Table(t) => self.table(t, num.as_deref()),
            BlockKind::Container { kind, title, label, blocks, .. } => self.container(*kind, title, label, blocks, num),
            // Written at the end, in reference order.
            BlockKind::FootnoteDef { .. } => {}
            BlockKind::ThematicBreak => self.out.push_str("<hr>\n"),
            BlockKind::PageBreak => self.out.push_str("<div style=\"break-after:page\"></div>\n"),
            BlockKind::Contents => {
                let doc = self.doc;
                self.toc(&doc.blocks, crate::locale::of(doc).outline);
            }
            BlockKind::LinkDef { .. } | BlockKind::Comment => {}
        }
    }

    fn container(
        &mut self,
        kind: ContainerKind,
        title: &[Inline],
        label: &Option<String>,
        blocks: &[Block],
        num: Option<String>,
    ) {
        let id = label.as_ref().map(|l| format!(" id=\"{}\"", escape(l))).unwrap_or_default();
        if kind == ContainerKind::Details {
            // Folded, as on GitHub.
            let _ = write!(self.out, "<details{id}><summary>");
            if title.is_empty() {
                self.out.push_str(kind.display_name());
            } else {
                self.inlines(title);
            }
            self.out.push_str("</summary>\n");
            self.blocks(blocks);
            self.out.push_str("</details>\n");
            return;
        }
        let color = match kind {
            ContainerKind::Note => "#2563eb",
            ContainerKind::Tip => "#059669",
            ContainerKind::Warning => "#d97706",
            ContainerKind::Important => "#7c3aed",
            ContainerKind::Caution => "#dc2626",
            _ => "#8b949e",
        };
        let style = if kind.is_callout() {
            format!("border-left:4px solid {color};background:#f6f8fa;padding:8px 14px;margin:1em 0")
        } else {
            "margin:1em 0".to_owned()
        };
        let _ = write!(self.out, "<div{id} class=\"{}\" style=\"{style}\"><p><strong>", kind.name());
        let name = num.unwrap_or_else(|| kind.display_name().to_owned());
        self.out.push_str(&escape(&name));
        self.out.push_str("</strong>");
        if !title.is_empty() {
            self.out.push_str(if kind.is_callout() { ": " } else { " (" });
            self.inlines(title);
            if !kind.is_callout() {
                self.out.push(')');
            }
        }
        self.out.push_str("</p>\n");
        self.blocks(blocks);
        self.out.push_str("</div>\n");
    }

    fn table(&mut self, t: &Table, num: Option<&str>) {
        self.out.push_str("<table style=\"border-collapse:collapse;margin:1em auto\">\n");
        if let Some(caption) = &t.caption {
            self.out.push_str("<caption>");
            if let Some(n) = num {
                let _ = write!(self.out, "{}: ", escape(n));
            }
            self.inlines(caption);
            self.out.push_str("</caption>\n");
        }
        let cell = |w: &mut Self, tag: &str, align: crate::ast::Align, content: &[Inline], spans: (usize, usize)| {
            let align = match align {
                crate::ast::Align::Left => "text-align:left;",
                crate::ast::Align::Center => "text-align:center;",
                crate::ast::Align::Right => "text-align:right;",
                crate::ast::Align::None => "",
            };
            let mut span = String::new();
            if spans.0 > 1 {
                let _ = write!(span, " colspan=\"{}\"", spans.0);
            }
            if spans.1 > 1 {
                let _ = write!(span, " rowspan=\"{}\"", spans.1);
            }
            let _ = write!(w.out, "<{tag}{span} style=\"{align}border:1px solid #d0d7de;padding:4px 10px\">");
            w.inlines(content);
            let _ = write!(w.out, "</{tag}>");
        };
        let mut rows: Vec<&[Cell]> = vec![&t.header];
        rows.extend(t.rows.iter().map(Vec::as_slice));
        for (r, row) in rows.iter().enumerate() {
            let head = r == 0 && !t.headless;
            self.out.push_str(match (r, head) {
                (0, true) => "<thead><tr>",
                (0, false) => "<tbody>\n<tr>",
                _ => "<tr>",
            });
            for (c, d) in row.iter().enumerate() {
                // Merged cells: the one they join spans them.
                if d.merge != Merge::None {
                    continue;
                }
                let colspan = 1 + row[c + 1..].iter().take_while(|x| x.merge == Merge::Left).count();
                let rowspan = if r == 0 {
                    1
                } else {
                    1 + rows[r + 1..].iter().take_while(|row| row.get(c).is_some_and(|x| x.merge == Merge::Up)).count()
                };
                let tag = if head { "th" } else { "td" };
                let align = t.aligns.get(c).copied().unwrap_or(crate::ast::Align::None);
                cell(self, tag, align, &d.content, (colspan, rowspan));
            }
            self.out.push_str(if head { "</tr></thead>\n<tbody>\n" } else { "</tr>\n" });
        }
        self.out.push_str("</tbody>\n</table>\n");
    }

    fn bibliography(&mut self, title: &str) {
        let entries = self.res.bibliography();
        if entries.is_empty() {
            return;
        }
        let _ = writeln!(
            self.out,
            "<h1>{}</h1>\n<ul class=\"bibliography\" style=\"list-style:none;padding:0\">",
            escape(title)
        );
        for e in entries {
            let _ = writeln!(self.out, "<li>{e}</li>");
        }
        self.out.push_str("</ul>\n");
    }

    fn footnotes(&mut self) {
        if self.footnotes.is_empty() {
            return;
        }
        self.out.push_str("<hr>\n<ol class=\"footnotes\" style=\"font-size:.9em\">\n");
        let mut i = 0;
        // Footnotes may reference further footnotes.
        while i < self.footnotes.len() {
            let id = self.footnotes[i].clone();
            let _ = write!(self.out, "<li id=\"fn-{}\">", escape(&id));
            if let Some(blocks) = self.defs.get(&id).cloned() {
                // A note of paragraphs keeps them apart.
                for b in &blocks {
                    self.block(b, blocks.len() == 1);
                }
            }
            // Back to the text, at the end of its last paragraph.
            let back = format!(" <a href=\"#fnref-{}\" class=\"footnote-back\">↩</a>", escape(&id));
            let end = ["</p>\n", "\n"].iter().find(|e| self.out.ends_with(*e)).map_or(0, |e| e.len());
            self.out.insert_str(self.out.len() - end, &back);
            self.out.push_str("</li>\n");
            i += 1;
        }
        self.out.push_str("</ol>\n");
    }

    fn wrap(&mut self, tag: &str, attrs: &str, inl: &[Inline]) {
        let _ = write!(self.out, "<{tag}{attrs}>");
        self.inlines(inl);
        let _ = writeln!(self.out, "</{tag}>");
    }

    fn inlines(&mut self, inl: &[Inline]) {
        if self.inline_depth == 0 {
            self.quoter = Quoter::new(self.quotes);
        }
        self.inline_depth += 1;
        for i in inl {
            self.inline(i);
        }
        self.inline_depth -= 1;
    }

    fn element(&mut self, tag: &str, style: &str, children: &[Inline]) {
        let _ = write!(self.out, "<{tag}{style}>");
        self.inlines(children);
        let _ = write!(self.out, "</{tag}>");
    }

    fn inline(&mut self, i: &Inline) {
        // Formulas, pictures and notes stand as objects before what follows.
        if matches!(
            i.kind,
            InlineKind::Math { .. } | InlineKind::Image { .. } | InlineKind::Note { .. } | InlineKind::FootnoteRef(_)
        ) {
            self.quoter.skip(Some('\u{FFFC}'));
        }
        match &i.kind {
            InlineKind::Text(t) => {
                let t = self.quoter.text(t);
                self.out.push_str(&escape(&t));
            }
            // An escaped quote stays straight.
            InlineKind::Escape(c) => {
                self.quoter.skip(Some(*c));
                self.out.push_str(&escape(&c.to_string()));
            }
            InlineKind::Emoji(e) => {
                self.quoter.skip(e.chars().next_back());
                self.out.push_str(e);
            }
            InlineKind::Comment | InlineKind::Anchor(_) | InlineKind::Tag => {}
            InlineKind::SoftBreak => {
                self.quoter.skip(Some(' '));
                self.out.push('\n');
            }
            InlineKind::HardBreak => {
                self.quoter.skip(Some('\n'));
                self.out.push_str("<br>\n");
            }
            InlineKind::Code { code, .. } => {
                self.quoter.skip(code.chars().last());
                let _ = write!(self.out, "<code>{}</code>", escape(code));
            }
            InlineKind::Math { math, .. } => match self.res.math(math, false) {
                Some(svg) => self.out.push_str(&svg),
                None => {
                    let _ = write!(self.out, "<code class=\"math\">{}</code>", escape(math));
                }
            },
            InlineKind::Emph(c) => self.element("em", "", c),
            InlineKind::Strong(c) => self.element("strong", "", c),
            InlineKind::Strike(c) => self.element("s", "", c),
            InlineKind::Highlight(c) => self.element("mark", "", c),
            InlineKind::Underline(c) => self.element("u", "", c),
            InlineKind::Kbd(c) => self.element("kbd", "", c),
            InlineKind::Sub(c) => self.element("sub", "", c),
            InlineKind::Sup(c) => self.element("sup", "", c),
            InlineKind::Color { color, background, children } => {
                self.element("span", &format!(" style=\"{}\"", color.export_css(*background)), children);
            }
            // A link that would run script when clicked: its text.
            InlineKind::Link { url, children, .. } if runs_script(url, false) => self.inlines(children),
            InlineKind::Link { url, title, children } => {
                // `#anchor` goes to the heading the editor goes to.
                let target = crate::outline::anchor_target(self.doc, url).and_then(|at| self.heading_ids.get(&at));
                let href = target.map_or_else(|| url.clone(), |id| format!("#{id}"));
                let title = title.as_ref().map(|t| format!(" title=\"{}\"", escape(t))).unwrap_or_default();
                self.element("a", &format!(" href=\"{}\"{title}", escape(&href)), children);
            }
            InlineKind::Image { url, alt, title, attrs, .. } => {
                let width = attrs
                    .iter()
                    .find(|(k, _)| k == "width")
                    .and_then(|(_, v)| crate::html::css_length(v))
                    .map(|w| format!(" style=\"width:{w}\""))
                    .unwrap_or_default();
                let src = if runs_script(url, true) { String::new() } else { self.res.image_url(url) };
                let title = title.as_ref().map(|t| format!(" title=\"{}\"", escape(t))).unwrap_or_default();
                let _ = write!(self.out, "<img src=\"{}\" alt=\"{}\"{title}{width}>", escape(&src), escape(alt));
            }
            InlineKind::Ref(label) => match self.numbering.targets.get(label) {
                Some(t) => {
                    self.quoter.skip(t.text.chars().last());
                    let _ = write!(self.out, "<a href=\"#{}\">{}</a>", escape(label), escape(&t.text));
                }
                None => match self.res.cite(label) {
                    Some(html) => {
                        let _ = write!(self.out, "<span class=\"cite\">{html}</span>");
                    }
                    None => {
                        let _ = write!(self.out, "@{}", escape(label));
                    }
                },
            },
            InlineKind::FootnoteRef(id) | InlineKind::Note { id, .. } => {
                if let InlineKind::Note { content, .. } = &i.kind {
                    let note = Block { kind: BlockKind::Paragraph(content.clone()), span: i.span.clone() };
                    self.defs.entry(id.clone()).or_insert_with(|| vec![note]);
                }
                // The first reference is where the note's ↩ leads back to.
                let (n, back) = match self.footnotes.iter().position(|f| f == id) {
                    Some(n) => (n + 1, String::new()),
                    None => {
                        self.footnotes.push(id.clone());
                        (self.footnotes.len(), format!(" id=\"fnref-{}\"", escape(id)))
                    }
                };
                let _ = write!(self.out, "<sup{back}><a href=\"#fn-{}\">{n}</a></sup>", escape(id));
            }
        }
    }
}

/// Whether `url` would run script in a page (`javascript:`, `vbscript:`,
/// or `data:` but for a picture's), read as a browser reads it: case,
/// spaces and control characters aside. Shared pages leave such links out.
fn runs_script(url: &str, image: bool) -> bool {
    let s: String = url
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_ascii_control())
        .collect::<String>()
        .to_ascii_lowercase();
    s.starts_with("javascript:")
        || s.starts_with("vbscript:")
        || (s.starts_with("data:") && !(image && s.starts_with("data:image/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Formulas as source, image paths as written.
    struct Plain;
    impl PageResources for Plain {}
    use crate::parse;

    fn html(src: &str) -> String {
        to_html(&parse(src))
    }

    #[test]
    fn prose_and_inline_styles() {
        assert_eq!(
            html("A **bold** *move* with {red}color{/}, `code` and [a link](https://x.io)."),
            "<p>A <strong>bold</strong> <em>move</em> with <span style=\"color:#ff0000\">color</span>, \
             <code>code</code> and <a href=\"https://x.io\">a link</a>.</p>\n"
        );
        assert_eq!(html("H~2~O, m^2^"), "<p>H<sub>2</sub>O, m<sup>2</sup></p>\n");
        assert_eq!(
            html("API\n: *Interface*.\n: Word.\n\nSLA\n: Level."),
            "<dl>\n<dt>API</dt>\n<dd><em>Interface</em>.\n</dd>\n<dd>Word.\n</dd>\n<dt>SLA</dt>\n<dd>Level.\n</dd>\n</dl>\n"
        );
        assert_eq!(
            html("He said \"it's *fine*\" and `'x'`, \\\"so\\\"."),
            "<p>He said “it’s <em>fine</em>” and <code>'x'</code>, &quot;so&quot;.</p>\n"
        );
        let out = html("Fast^[In *tests*.] code.");
        assert!(out.starts_with("<p>Fast<sup id=\"fnref-^1\"><a href=\"#fn-^1\">1</a></sup> code.</p>"), "{out}");
        assert!(out.contains("<li id=\"fn-^1\">In <em>tests</em>."), "{out}");
    }

    #[test]
    fn numbers_and_references_read_as_in_the_pdf() {
        let out =
            html("# Intro {#sec-i}\n\n| a |\n|--:|\n| 1 |\n: Speed {#tbl-s}\n\nSee @tbl-s and @sec-i, not @nope.");
        assert!(out.contains("<h1 id=\"sec-i\">1 Intro</h1>"), "{out}");
        assert!(out.contains("<caption>Table 1: Speed</caption>"), "{out}");
        assert!(out.contains("text-align:right;"), "{out}");
        assert!(
            out.contains("See <a href=\"#tbl-s\">Table 1</a> and <a href=\"#sec-i\">Section 1</a>, not @nope."),
            "{out}"
        );
    }

    #[test]
    fn lists_callouts_and_footnotes() {
        let head = html("<h1 align=\"center\">App</h1>");
        assert!(head.contains("<h1 id=\"app\" style=\"text-align:center\">1 App</h1>"), "{head}");
        assert!(html("<p>Plain</p>").starts_with("<p>Plain</p>"), "{}", html("<p>Plain</p>"));
        // A bare width is pixels, as in an <img> tag; a bad one is left out.
        let sized =
            html("a <img src=\"x.png\" width=\"40\"> b ![c](y.png){width=50%} <img src=\"z.png\" width=\"big\">");
        assert!(sized.contains("<img src=\"x.png\" alt=\"\" style=\"width:40px\">"), "{sized}");
        assert!(sized.contains("style=\"width:50%\""), "{sized}");
        assert!(sized.contains("<img src=\"z.png\" alt=\"\">"), "{sized}");
        let centered = html("<p align=\"center\">\n  <b>Hi</b>\n</p>");
        assert!(
            centered.contains("<div style=\"text-align:center\">\n<p><strong>Hi</strong></p>\n</div>"),
            "{centered}"
        );
        let out = html("- [x] done\n- two\n\n::: tip Ship it\nNow[^a].\n:::\n\n[^a]: Really.\n");
        assert!(
            out.contains(
                "<ul>\n<li style=\"list-style:none\"><span style=\"display:inline-block;width:1.25em;\
                 margin-left:-1.25em\">☑</span>done\n</li>\n<li>two\n</li>\n</ul>"
            ),
            "{out}"
        );
        let loose = to_html(&parse("- [ ] a\n\n- [x] b"));
        assert!(loose.contains("<li style=\"list-style:none\"><p><span"), "{loose}");
        let numbered = to_html(&parse("1. [ ] call"));
        assert!(numbered.contains("<ol>\n<li>☐ call\n</li>"), "{numbered}");
        assert!(out.contains("<p><strong>Tip</strong>: Ship it</p>"), "{out}");
        assert!(out.contains("Now<sup id=\"fnref-a\"><a href=\"#fn-a\">1</a></sup>."), "{out}");
        assert!(
            out.ends_with("<li id=\"fn-a\">Really. <a href=\"#fnref-a\" class=\"footnote-back\">↩</a>\n</li>\n</ol>\n"),
            "{out}"
        );
        // Referenced again: only the first reference is returned to; a
        // note of paragraphs ends its last one with the way back.
        let again = html("A[^b] and B[^b].\n\n[^b]: One.\n\n    Two.");
        assert_eq!(again.matches("id=\"fnref-b\"").count(), 1, "{again}");
        assert!(again.contains("<p>Two. <a href=\"#fnref-b\" class=\"footnote-back\">↩</a></p>\n</li>"), "{again}");
    }

    #[test]
    fn code_and_math_are_escaped() {
        let out = html("```rust\nlet a = b < c;\n```\n\n$$ x < y $$ {#eq-1}");
        assert!(
            out.contains("<code class=\"language-rust\"><span style=\"color:#a626a4\">let</span> a = b &lt; c;</code>"),
            "{out}"
        );
        assert!(
            out.contains(
                "<p id=\"eq-1\" class=\"math\" style=\"text-align:center\"><code>x &lt; y</code> <span>(1)</span></p>"
            ),
            "{out}"
        );
    }

    #[test]
    fn copied_parts_keep_the_whole_documents_numbers() {
        let src = "# One\n\n# Two {#sec-two}\n\nSee @tbl-t[^n].\n\n# Three\n\n| a |\n|---|\n| 1 |\n: T {#tbl-t}\n\n[^n]: Note.\n";
        let from = src.find("# Two").unwrap();
        let to = src.find("# Three").unwrap();
        let out = to_html_part(&parse(src), from, &parse(&src[from..to]));
        assert!(out.starts_with("<h1 id=\"sec-two\">2 Two</h1>"), "{out}");
        assert!(out.contains("See <a href=\"#tbl-t\">Table 1</a><sup id=\"fnref-n\">"), "{out}");
        assert!(
            out.contains("<li id=\"fn-n\">Note. <a href=\"#fnref-n\" class=\"footnote-back\">↩</a>\n</li>"),
            "{out}"
        );
    }

    #[test]
    fn pages_draw_the_formulas_they_can() {
        struct Svg;
        impl PageResources for Svg {
            fn math(&self, m: &str, display: bool) -> Option<String> {
                (m == "x").then(|| format!("<svg d={display}/>"))
            }
            fn image_url(&self, url: &str) -> String {
                format!("../{url}")
            }
            fn diagram(&self, code: &str) -> Option<String> {
                (code == "A").then(|| "<svg m/>".to_owned())
            }
        }
        let page = to_html_page(
            &parse("A $x$ and $y$ ![](a.png).\n\n$$ x $$\n\n```mermaid\nA\n```\n\n```mermaid\nB\n```"),
            &Svg,
        );
        assert!(page.contains("<div class=\"diagram\"><svg m/></div>"), "{page}");
        assert!(page.contains("<code class=\"language-mermaid\">B</code>"), "{page}");
        assert!(page.contains("<img src=\"../a.png\" alt=\"\">"), "{page}");
        assert!(page.contains("<p>A <svg d=false/> and <code class=\"math\">y</code> <img"), "{page}");
        assert!(page.contains("<p class=\"math\" style=\"text-align:center\"><svg d=true/></p>"), "{page}");
    }

    #[test]
    fn image_paths_follow_the_page() {
        let r = |url| rebase_image(url, "/home/me/docs/report.md", "/home/me/site/out/report.html");
        assert_eq!(r("assets/shot 1.png"), "../../docs/assets/shot 1.png");
        assert_eq!(r("./a.png"), "../../docs/a.png");
        assert_eq!(r("../pics/a.png"), "../../pics/a.png");
        assert_eq!(rebase_image("a.png", "/d/r.md", "/d/r.html"), "a.png");
        assert_eq!(rebase_image("img/a.png", "/d/r.md", "/d/sub/r.html"), "../img/a.png");
        for kept in ["https://x.io/a.png", "data:image/png;base64,AA", "/abs/a.png", "C:\\a.png"] {
            assert_eq!(r(kept), kept);
        }
        assert_eq!(rebase_image("a.png", "C:\\docs\\r.md", "D:\\out\\r.html"), "C:/docs/a.png");
        assert_eq!(rebase_image("a.png", "C:\\docs\\r.md", "C:\\out\\r.html"), "../docs/a.png");
    }

    #[test]
    fn emoji_shortcodes_become_emoji() {
        let page = to_html_page(&parse("Shipped :tada:"), &Plain);
        assert!(page.contains("<p>Shipped 🎉</p>"), "{page}");
        let page = to_html_page(&parse("<b>Bold</b> H<sub>2</sub>O"), &Plain);
        assert!(page.contains("<p><strong>Bold</strong> H<sub>2</sub>O</p>"), "{page}");
        let page = to_html_page(&parse("A\n\n<!-- secret\nnote -->\n\nB"), &Plain);
        assert!(!page.contains("secret") && page.contains("<p>A</p>\n<p>B</p>"), "{page}");
        let page = to_html_page(&parse("A <!-- secret --> B"), &Plain);
        assert!(page.contains("<p>A B</p>"), "{page}");
        let page = to_html_page(&parse("<u>Under</u> <kbd>S</kbd>"), &Plain);
        assert!(page.contains("<p><u>Under</u> <kbd>S</kbd></p>") && page.contains("kbd{"), "{page}");
    }

    #[test]
    fn tables_keep_merged_cells() {
        let grid = html("<table><tr><td>a</td></tr><tr><td>b</td></tr></table>");
        assert!(!grid.contains("<th") && grid.contains("<tbody>\n<tr><td"), "{grid}");
        let out = html("| A | B | C |\n|---|:-:|---|\n| 1 | < | 2 |\n| 3 | 4 | ^ |\n");
        let cell = "border:1px solid #d0d7de;padding:4px 10px\"";
        assert!(
            out.contains(&format!("<thead><tr><th style=\"{cell}>A</th><th style=\"text-align:center;{cell}>B</th>")),
            "{out}"
        );
        assert!(
            out.contains(&format!(
                "<tr><td colspan=\"2\" style=\"{cell}>1</td><td rowspan=\"2\" style=\"{cell}>2</td></tr>"
            )),
            "{out}"
        );
        assert!(
            out.contains(&format!("<tr><td style=\"{cell}>3</td><td style=\"text-align:center;{cell}>4</td></tr>")),
            "{out}"
        );
    }

    #[test]
    fn toc_lines_become_tables_of_contents() {
        let page = to_html_page(&parse("# Intro\n\n[TOC]\n\n## Scope"), &Plain);
        let toc = page.find("<nav class=\"toc\">").expect(&page);
        assert!(page.find("<h1").unwrap() < toc && toc < page.find("<h2").unwrap(), "{page}");
        assert!(page.contains("<a href=\"#scope\">1.1 Scope</a>") && !page.contains("[TOC]"), "{page}");
    }

    #[test]
    fn pages_can_open_with_a_table_of_contents() {
        let page = to_html_page(&parse("---\ntoc: yes\n---\n# Intro\n\n## Scope {#sec-scope}\n\nText"), &Plain);
        assert!(page.contains("<li style=\"margin-left:0em\"><a href=\"#intro\">1 Intro</a></li>"), "{page}");
        assert!(page.contains("<li style=\"margin-left:1.5em\"><a href=\"#sec-scope\">1.1 Scope</a></li>"), "{page}");
        assert!(page.contains("<h1 id=\"intro\">1 Intro</h1>"), "{page}");
        let page = to_html_page(&parse("---\ntoc: yes\nlang: de\n---\n# Einleitung"), &Plain);
        assert!(page.contains("<strong>Inhaltsverzeichnis</strong>"), "{page}");
        // Without `toc`, headings still have ids, for links to reach.
        let page = to_html_page(&parse("# Intro"), &Plain);
        assert!(!page.contains("class=\"toc\"") && page.contains("<h1 id=\"intro\">1 Intro</h1>"), "{page}");
    }

    #[test]
    fn code_keeps_its_colors() {
        let page = to_html_page(&parse("```rust\nlet s = \"<a>\"; // 1 < 2\n```\n\n```\nlet x\n```"), &Plain);
        assert!(
            page.contains(
                "<code class=\"language-rust\"><span style=\"color:#a626a4\">let</span> s = \
                 <span style=\"color:#2f7d32\">&quot;&lt;a&gt;&quot;</span>; \
                 <span style=\"color:#8b949e;font-style:italic\">// 1 &lt; 2</span></code>"
            ),
            "{page}"
        );
        assert!(page.contains("<code>let x</code>"), "{page}");
    }

    #[test]
    fn anchor_links_reach_their_heading() {
        let page = to_html_page(&parse("[a](#next-steps) [b](#plan) [c](#gone)\n\n# Next steps {#plan}\n"), &Plain);
        assert!(page.contains("<a href=\"#plan\">a</a> <a href=\"#plan\">b</a> <a href=\"#gone\">c</a>"), "{page}");
        assert!(page.contains("<h1 id=\"plan\">"), "{page}");
    }

    #[test]
    fn link_titles_are_tooltips() {
        let html = to_html(&parse("[a](u \"Say \\\"hi\\\"\") and [b][r]\n\n[r]: v 'Ref <title>'\n"));
        assert!(html.contains("<a href=\"u\" title=\"Say &quot;hi&quot;\">a</a>"), "{html}");
        assert!(html.contains("<a href=\"v\" title=\"Ref &lt;title&gt;\">b</a>"), "{html}");
        let html = to_html(&parse("![P](p.png \"A & pic\")"));
        assert!(html.contains("<img src=\"p.png\" alt=\"P\" title=\"A &amp; pic\">"), "{html}");
    }

    #[test]
    fn links_that_run_script_are_text() {
        let html = to_html(&parse(
            "[a](javascript:alert(1)) [c](<java\tscript:x>) [d](VBScript:x) [e](data:text/html,x) \
             <a href=\"javascript:y\">f</a> [g](https://ok.io)\n\n\
             Pics ![p](javascript:z) and ![q](data:image/png;base64,AA).",
        ));
        assert!(html.contains("<p>a c d e f <a href=\"https://ok.io\">g</a></p>"), "{html}");
        assert!(
            html.contains("Pics <img src=\"\" alt=\"p\"> and <img src=\"data:image/png;base64,AA\" alt=\"q\">"),
            "{html}"
        );
    }

    #[test]
    fn details_stay_folded() {
        let html = to_html(&parse(
            "<details>\n<summary>How to *install*</summary>\n\nRun it.\n</details>\n\n<details>\nX\n</details>",
        ));
        assert!(
            html.contains("<details><summary>How to <em>install</em></summary>\n<p>Run it.</p>\n</details>"),
            "{html}"
        );
        assert!(html.contains("<details><summary>Details</summary>"), "{html}");
    }

    #[test]
    fn pages_carry_the_front_matter() {
        let page = to_html_page(&parse("---\ntitle: Q4 <Report>\nauthor: Me\n---\nBody"), &Plain);
        assert!(page.starts_with("<!doctype html>"));
        assert!(page.contains("<title>Q4 &lt;Report&gt;</title>"), "{page}");
        let untitled = to_html_page(&parse("# Plan & *Budget*\n\nBody"), &Plain);
        assert!(untitled.contains("<title>Plan &amp; Budget</title>"), "{untitled}");
        assert!(to_html_page(&parse("Body"), &Plain).contains("<title>Untitled</title>"));
        assert!(page.contains("<p class=\"byline\">Me</p>"), "{page}");
        assert!(page.contains("<p>Body</p>"), "{page}");
        let page = to_html_page(&parse("---\nabstract: We find <b>.\nlang: fr\n---\nBody"), &Plain);
        assert!(
            page.contains("<section class=\"abstract\"><p class=\"abstract-name\">Résumé</p><p>We find &lt;b&gt;.</p>"),
            "{page}"
        );
    }

    #[test]
    fn citations_and_the_bibliography_come_from_the_resources() {
        struct Cited;
        impl PageResources for Cited {
            fn cite(&self, key: &str) -> Option<String> {
                (key == "knuth").then(|| "[1]".to_owned())
            }
            fn bibliography(&self) -> Vec<String> {
                vec!["[1] D. Knuth, <i>The TeXbook</i>.".to_owned()]
            }
        }
        let doc = parse("---\nlang: de\nbibliography: r.bib\n---\nAs @knuth and @other show.");
        let page = to_html_page(&doc, &Cited);
        assert!(page.contains("As <span class=\"cite\">[1]</span> and @other show."), "{page}");
        assert!(page.contains("<h1>Bibliografie</h1>"), "{page}");
        assert!(page.contains("<li>[1] D. Knuth, <i>The TeXbook</i>.</li>"), "{page}");
        // Copies cite too; a copied part has no bibliography.
        let c = Citations {
            cites: [("knuth".to_owned(), "[1]".to_owned())].into(),
            entries: vec!["[1] K.".to_owned()],
            ..Default::default()
        };
        let whole = to_html_cited(&doc, &c, &|_| None);
        assert!(whole.contains("<span class=\"cite\">[1]</span>") && whole.contains("<li>[1] K.</li>"), "{whole}");
        let at = doc.blocks[0].span.start;
        let part = to_html_part_cited(&doc, at, &parse("As @knuth"), &c, &|_| None);
        assert!(part.contains("<span class=\"cite\">[1]</span>") && !part.contains("<li>"), "{part}");
        // Without formatted citations, nothing changes.
        assert!(!to_html_page(&doc, &Plain).contains("Bibliografie"));
    }

    #[test]
    fn copies_carry_their_images() {
        let doc = parse("![Plot](img/p.png) and ![Far](https://x.org/f.png)");
        let src = |url: &str| (url == "img/p.png").then(|| "data:image/png;base64,AA==".to_owned());
        let html = to_html_cited(&doc, &Citations::default(), &src);
        assert!(html.contains("<img src=\"data:image/png;base64,AA==\" alt=\"Plot\">"), "{html}");
        assert!(html.contains("<img src=\"https://x.org/f.png\" alt=\"Far\">"), "{html}");
        let part = to_html_part_cited(&doc, 0, &parse("![Plot](img/p.png)"), &Citations::default(), &src);
        assert!(part.contains("data:image/png"), "{part}");
    }

    #[test]
    fn page_breaks() {
        assert_eq!(to_html(&parse("\\newpage")), "<div style=\"break-after:page\"></div>\n");
    }
}
