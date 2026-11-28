//! Markdown for pasted HTML: what a web page, an email or a word processor
//! puts on the clipboard. The host parses the HTML (a browser does that
//! best) into `Node`s; this turns them into the document's Markdown.

/// Parsed HTML: elements with lower-case tag and attribute names.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(String),
    Element { tag: String, attrs: Vec<(String, String)>, children: Vec<Node> },
}

impl Node {
    pub fn element(tag: &str, attrs: &[(&str, &str)], children: Vec<Node>) -> Node {
        Node::Element {
            tag: tag.to_owned(),
            attrs: attrs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            children,
        }
    }

    pub fn text(t: &str) -> Node {
        Node::Text(t.to_owned())
    }
}

/// Whether the HTML carries formatting plain text lacks. Code editors put
/// colored spans on the clipboard: their plain text is the better paste.
pub fn has_formatting(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(_) => false,
        Node::Element { tag, attrs, children } => {
            let marked = match tag.as_str() {
                "b" | "strong" => !style_says(attrs, "font-weight", &["normal", "400"]),
                "em" | "i" | "a" | "code" | "pre" | "ul" | "ol" | "dl" | "table" | "blockquote" | "del" | "s"
                | "strike" | "mark" | "sub" | "sup" | "hr" | "img" | "math" | "h1" | "h2" | "h3" | "h4" | "h5"
                | "h6" | "u" | "ins" | "kbd" => true,
                _ => bold(attrs) || italic(attrs) || underline(attrs),
            };
            marked || has_formatting(children)
        }
    })
}

/// Pasted plain text with its LaTeX math in rinee's form: `\( … \)` and
/// `\[ … \]` (as AI chats write them) become `$ … $` and `$$` blocks, and
/// LaTeX inside `$`s becomes Typst. Code is left alone. None when nothing
/// changes.
pub fn latex_text(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    let mut rest = text;
    let mut changed = false;
    while !rest.is_empty() {
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let line = &rest[..line_end];
        let trimmed = line.trim_start();
        if let Some(f) = fence {
            if trimmed.starts_with(f) {
                fence = None;
            }
            out.push_str(line);
            rest = &rest[line_end..];
            continue;
        }
        if let Some(f) = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f)) {
            fence = Some(f);
            out.push_str(line);
            rest = &rest[line_end..];
            continue;
        }
        // `\[` on a line of its own, maybe running over several lines.
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with(r"\[")
            && let Some(close) = rest.find(r"\]")
        {
            let math = &rest[indent + 2..close];
            let after = rest[close + 2..].find('\n').map_or(rest.len(), |i| close + 2 + i);
            out.push_str(&rest[..indent]);
            out.push_str(&format!("$$\n{}\n$$", convert(math.trim())));
            out.push_str(rest[close + 2..after].trim_end());
            rest = &rest[after..];
            changed = true;
            continue;
        }
        let (l, c) = inline_latex(line);
        changed |= c;
        out.push_str(&l);
        rest = &rest[line_end..];
    }
    changed.then_some(out)
}

/// One line with `\( … \)` and LaTeX `$ … $` converted, code spans kept.
fn inline_latex(line: &str) -> (String, bool) {
    let mut out = String::with_capacity(line.len());
    let mut changed = false;
    let mut i = 0;
    let b = line.as_bytes();
    while i < b.len() {
        match b[i] {
            b'`' => {
                let ticks = b[i..].iter().take_while(|&&c| c == b'`').count();
                let fence = &line[i..i + ticks];
                let end = line[i + ticks..].find(fence).map_or(line.len(), |e| i + ticks + e + ticks);
                out.push_str(&line[i..end]);
                i = end;
            }
            b'\\' if line[i..].starts_with(r"\(") => match line[i + 2..].find(r"\)") {
                Some(e) => {
                    out.push_str(&format!("${}$", convert(line[i + 2..i + 2 + e].trim())));
                    i += 2 + e + 2;
                    changed = true;
                }
                None => {
                    out.push_str(r"\(");
                    i += 2;
                }
            },
            b'\\' => {
                // An escaped character, `\$` among them, stays as it is.
                let n = line[i + 1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&line[i..i + 1 + n]);
                i += 1 + n;
            }
            b'$' => {
                let ticks = if line[i..].starts_with("$$") { 2 } else { 1 };
                let close = line[i + ticks..].find(&line[i..i + ticks]).map(|e| i + ticks + e);
                match close {
                    Some(e) if crate::latex::looks_like_latex(&line[i + ticks..e]) => {
                        let math = convert(line[i + ticks..e].trim());
                        let d = &line[i..i + ticks];
                        out.push_str(&if ticks == 2 { format!("{d} {math} {d}") } else { format!("{d}{math}{d}") });
                        i = e + ticks;
                        changed = true;
                    }
                    Some(e) => {
                        out.push_str(&line[i..e + ticks]);
                        i = e + ticks;
                    }
                    None => {
                        out.push_str(&line[i..]);
                        i = line.len();
                    }
                }
            }
            _ => {
                let n = line[i..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&line[i..i + n]);
                i += n;
            }
        }
    }
    (out, changed)
}

/// Typst for LaTeX, or the LaTeX as it is when it can't be converted.
fn convert(latex: &str) -> String {
    if crate::latex::looks_like_latex(latex) {
        crate::latex::to_typst(latex).unwrap_or_else(|_| latex.to_owned())
    } else {
        latex.to_owned()
    }
}

/// The Markdown for `nodes`, blocks separated by blank lines.
pub fn to_markdown(nodes: &[Node]) -> String {
    let mut blocks = Vec::new();
    Blocks.collect(nodes, &mut blocks);
    blocks.join("\n\n")
}

struct Blocks;

impl Blocks {
    /// Appends the blocks `nodes` make; runs of inline content between block
    /// elements make paragraphs.
    fn collect(&self, nodes: &[Node], out: &mut Vec<String>) {
        let mut run: Vec<&Node> = Vec::new();
        let flush = |run: &mut Vec<&Node>, out: &mut Vec<String>| {
            let text = paragraph(&inline_of(run));
            if !text.is_empty() {
                out.push(text);
            }
            run.clear();
        };
        for n in nodes {
            let Node::Element { tag, attrs, children } = n else {
                run.push(n);
                continue;
            };
            match tag.as_str() {
                "script" | "style" | "head" | "title" | "meta" | "link" | "template" => {}
                "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "body" | "html" | "center"
                | "figure" | "figcaption" | "dd" | "dt" => {
                    flush(&mut run, out);
                    self.collect(children, out);
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    flush(&mut run, out);
                    let level = usize::from(tag.as_bytes()[1] - b'0');
                    let text = single_line(&inline_of(&children.iter().collect::<Vec<_>>()));
                    if !text.is_empty() {
                        out.push(format!("{} {text}", "#".repeat(level)));
                    }
                }
                "dl" => {
                    flush(&mut run, out);
                    match self.definitions(children) {
                        Some(list) => out.push(list),
                        None => self.collect(children, out),
                    }
                }
                "ul" | "ol" => {
                    flush(&mut run, out);
                    let list = self.list(tag == "ol", attrs, children);
                    if !list.is_empty() {
                        out.push(list);
                    }
                }
                "blockquote" => {
                    flush(&mut run, out);
                    let mut inner = Vec::new();
                    self.collect(children, &mut inner);
                    let quoted =
                        inner.join("\n\n").lines().map(|l| format!("> {l}").trim_end().to_owned()).collect::<Vec<_>>();
                    if !quoted.is_empty() {
                        out.push(quoted.join("\n"));
                    }
                }
                "pre" => {
                    flush(&mut run, out);
                    out.push(code_block(n));
                }
                "table" => {
                    flush(&mut run, out);
                    if let Some(t) = table(children) {
                        out.push(t);
                    }
                }
                "hr" => {
                    flush(&mut run, out);
                    out.push("---".to_owned());
                }
                "math" if attr(attrs, "display") == Some("block") => {
                    flush(&mut run, out);
                    out.push(format!("$$\n{}\n$$", formula(n)));
                }
                _ => run.push(n),
            }
        }
        flush(&mut run, out);
    }

    /// A `<dl>` as a definition list: each term on its line, then its
    /// definitions after `: `, their further lines indented 4 spaces. None
    /// unless it has a term and a definition for it.
    fn definitions(&self, children: &[Node]) -> Option<String> {
        let mut items: Vec<(String, Vec<String>)> = Vec::new();
        for n in children {
            let Node::Element { tag, children, .. } = n else { continue };
            match tag.as_str() {
                "dt" => {
                    let term = line_start(&single_line(&inline_of(&children.iter().collect::<Vec<_>>())));
                    match items.last_mut() {
                        // Terms sharing definitions go on one line.
                        Some((t, defs)) if defs.is_empty() => *t = format!("{t}, {term}"),
                        _ => items.push((term, Vec::new())),
                    }
                }
                "dd" => {
                    let mut inner = Vec::new();
                    self.collect(children, &mut inner);
                    let body = inner.join("\n\n");
                    let lines: Vec<String> = (body.lines().enumerate())
                        .map(|(i, l)| match i {
                            0 => format!(": {l}"),
                            _ if l.is_empty() => String::new(),
                            _ => format!("    {l}"),
                        })
                        .collect();
                    let (_, defs) = items.last_mut()?;
                    defs.push(if lines.is_empty() { ":".to_owned() } else { lines.join("\n") });
                }
                _ => {}
            }
        }
        let complete = |(t, defs): &(String, Vec<String>)| !t.is_empty() && !defs.is_empty();
        (!items.is_empty() && items.iter().all(complete))
            .then(|| items.iter().map(|(t, defs)| format!("{t}\n{}", defs.join("\n"))).collect::<Vec<_>>().join("\n\n"))
    }

    fn list(&self, ordered: bool, attrs: &[(String, String)], items: &[Node]) -> String {
        let mut n: u64 = attr(attrs, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
        let mut out = Vec::new();
        for item in items {
            let Node::Element { tag, children, .. } = item else { continue };
            if tag != "li" {
                continue;
            }
            let marker = if ordered { format!("{n}. ") } else { "- ".to_owned() };
            n += 1;
            let mut inner = Vec::new();
            self.collect(children, &mut inner);
            let body = inner.join("\n\n");
            let pad = " ".repeat(marker.len());
            let lines: Vec<String> = body
                .lines()
                .enumerate()
                .map(|(i, l)| {
                    if i == 0 {
                        format!("{marker}{l}")
                    } else if l.is_empty() {
                        String::new()
                    } else {
                        format!("{pad}{l}")
                    }
                })
                .collect();
            out.push(if lines.is_empty() { marker.trim_end().to_owned() } else { lines.join("\n") });
        }
        out.join("\n")
    }
}

/// Inline Markdown for a run of nodes, its whitespace collapsed as HTML
/// shows it; `\n` stands for a line break.
fn inline_of(nodes: &[&Node]) -> String {
    let mut out = String::new();
    for n in nodes {
        inline(n, &mut out);
    }
    out
}

fn inline(n: &Node, out: &mut String) {
    match n {
        Node::Text(t) => out.push_str(&escape(&collapse(t))),
        Node::Element { tag, attrs, children } => {
            let inner = || inline_of(&children.iter().collect::<Vec<_>>());
            match tag.as_str() {
                "br" => out.push('\n'),
                "script" | "style" | "template" => {}
                // KaTeX draws a formula beside its MathML: keep the MathML.
                _ if attr(attrs, "class").is_some_and(|c| c.split_whitespace().any(|w| w == "katex-html")) => {}
                "b" | "strong" if !style_says(attrs, "font-weight", &["normal", "400"]) => wrap(out, "**", &inner()),
                "em" | "i" | "cite" => wrap(out, "*", &inner()),
                "del" | "s" | "strike" => wrap(out, "~~", &inner()),
                "mark" => wrap(out, "==", &inner()),
                "u" | "ins" => wrap_tag(out, "u", &inner()),
                "kbd" => wrap_tag(out, "kbd", &inner()),
                // `~` and `^` hold no spaces: one that does takes the tag.
                "sub" | "sup" => {
                    let text = inner();
                    if text.trim().contains(char::is_whitespace) {
                        wrap_tag(out, tag, &text);
                    } else {
                        wrap(out, if tag == "sub" { "~" } else { "^" }, &text);
                    }
                }
                "code" | "samp" => {
                    let code = text_of(n);
                    let code = code.trim();
                    if !code.is_empty() {
                        let ticks = if code.contains('`') { "``" } else { "`" };
                        out.push_str(&format!("{ticks}{code}{ticks}"));
                    }
                }
                "a" => {
                    let text = inner();
                    match attr(attrs, "href")
                        .filter(|h| !h.is_empty() && !h.starts_with('#') && !h.starts_with("javascript:"))
                    {
                        Some(href) if !text.trim().is_empty() => {
                            out.push_str(&format!(
                                "[{}]({})",
                                text.trim(),
                                href.replace(' ', "%20").replace(')', "%29")
                            ));
                        }
                        _ => out.push_str(&text),
                    }
                }
                "math" => out.push_str(&format!("${}$", formula(n))),
                // Wikipedia: MathML (which a copy may leave out) and a
                // picture whose alt text is the same LaTeX.
                "span" | "div" if attr(attrs, "class").is_some_and(|c| c.contains("mwe-math-element")) => {
                    let math = find(n, "math").map(formula);
                    let alt = || match find(n, "img")? {
                        Node::Element { attrs, .. } => attr(attrs, "alt").map(from_latex),
                        Node::Text(_) => None,
                    };
                    if let Some(f) = math.or_else(alt) {
                        out.push_str(&format!("${f}$"));
                    }
                }
                // Wikipedia's picture of the formula beside its MathML.
                "img" if attr(attrs, "class").is_some_and(|c| c.contains("mwe-math-fallback")) => {}
                "img" => {
                    if let Some(src) = attr(attrs, "src").filter(|s| !s.is_empty() && !s.starts_with("data:")) {
                        let alt = attr(attrs, "alt").unwrap_or_default();
                        out.push_str(&format!("![{}]({})", escape(&collapse(alt)), src.replace(' ', "%20")));
                    }
                }
                // Styled spans, as word processors write them.
                _ => {
                    let mark = match (bold(attrs), italic(attrs)) {
                        (true, true) => "***",
                        (true, false) => "**",
                        (false, true) => "*",
                        (false, false) => "",
                    };
                    let mut text = inner();
                    if !mark.is_empty() {
                        let mut marked = String::new();
                        wrap(&mut marked, mark, &text);
                        text = marked;
                    }
                    if underline(attrs) {
                        wrap_tag(out, "u", &text);
                    } else {
                        out.push_str(&text);
                    }
                }
            }
        }
    }
}

/// `text` between `mark`s, with spaces at its ends kept outside, where
/// Markdown needs them.
fn wrap(out: &mut String, mark: &str, text: &str) {
    let trimmed = text.trim_matches(|c| c == ' ' || c == '\n');
    if trimmed.is_empty() {
        out.push_str(text);
        return;
    }
    let lead = &text[..text.len() - text.trim_start_matches([' ', '\n']).len()];
    let tail = &text[text.trim_end_matches([' ', '\n']).len()..];
    out.push_str(&format!("{lead}{mark}{trimmed}{mark}{tail}"));
}

/// `text` in `<tag>` and `</tag>`, spaces at its ends left outside.
fn wrap_tag(out: &mut String, tag: &str, text: &str) {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let trimmed = text.trim_matches(|c| c == ' ' || c == '\n');
    if trimmed.is_empty() {
        out.push_str(text);
        return;
    }
    let lead = &text[..text.len() - text.trim_start_matches([' ', '\n']).len()];
    let tail = &text[text.trim_end_matches([' ', '\n']).len()..];
    out.push_str(&format!("{lead}{open}{trimmed}{close}{tail}"));
}

/// A paragraph from inline Markdown: spaces tidied, line breaks kept as
/// hard breaks, and a line start that would begin a block escaped.
fn paragraph(inline: &str) -> String {
    let lines: Vec<String> = inline.split('\n').map(|l| line_start(l.trim())).filter(|l| !l.is_empty()).collect();
    lines.join("\\\n")
}

fn single_line(inline: &str) -> String {
    inline.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Escapes what would start a heading, quote or list at a line's start.
fn line_start(line: &str) -> String {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let ordered = digits > 0 && matches!(line.as_bytes().get(digits), Some(b'.' | b')'));
    if ordered {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    match line.as_bytes().first() {
        Some(b'#' | b'>' | b'-' | b'+' | b':') => format!("\\{line}"),
        _ => line.to_owned(),
    }
}

/// Collapses whitespace runs to one space, as HTML shows text.
fn collapse(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut space = false;
    for c in t.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            space = true;
        } else {
            if space {
                out.push(' ');
            }
            space = false;
            out.push(if c == '\u{a0}' { ' ' } else { c });
        }
    }
    if space {
        out.push(' ');
    }
    out
}

/// Escapes what the editor would read as markup.
fn escape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut prev: Option<char> = None;
    for (i, c) in t.char_indices() {
        let starts_word = prev.is_none_or(|p| !p.is_alphanumeric());
        // `&copy;` written out stays so, not ©.
        if c == '&' && crate::inline::starts_entity(&t[i..]) {
            out.push('\\');
        }
        if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '$' | '<' | '{' | '~' | '^') || (c == '@' && starts_word) {
            out.push('\\');
        }
        // `==` marks text; one alone does not.
        if c == '=' && prev == Some(c) {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// A MathML formula as Typst math: from the LaTeX it carries (Wikipedia
/// and MathJax keep it), else its text.
fn formula(math: &Node) -> String {
    fn tex(n: &Node) -> Option<String> {
        let Node::Element { tag, attrs, children } = n else { return None };
        if tag == "annotation" && attr(attrs, "encoding") == Some("application/x-tex") {
            return Some(text_of(n));
        }
        children.iter().find_map(tex)
    }
    let Node::Element { attrs, .. } = math else { return String::new() };
    let Some(latex) = attr(attrs, "alttext").map(str::to_owned).or_else(|| tex(math)) else {
        return collapse(&text_of(math)).trim().to_owned();
    };
    from_latex(&latex)
}

/// Typst math for LaTeX, or the LaTeX when it can't be converted.
fn from_latex(latex: &str) -> String {
    let latex = latex.trim();
    // Wikipedia wraps each formula in `{\displaystyle …}`.
    let latex = latex.strip_prefix("{\\displaystyle").and_then(|l| l.strip_suffix('}')).unwrap_or(latex).trim();
    crate::latex::to_typst(latex).unwrap_or_else(|_| latex.to_owned())
}

/// The first `name` element under `n` (or `n`).
fn find<'a>(n: &'a Node, name: &str) -> Option<&'a Node> {
    let Node::Element { tag, children, .. } = n else { return None };
    if tag == name {
        return Some(n);
    }
    children.iter().find_map(|c| find(c, name))
}

fn text_of(n: &Node) -> String {
    match n {
        Node::Text(t) => t.clone(),
        Node::Element { tag, children, .. } if tag == "br" && children.is_empty() => "\n".to_owned(),
        Node::Element { children, .. } => children.iter().map(text_of).collect(),
    }
}

fn code_block(pre: &Node) -> String {
    let lang = match pre {
        Node::Element { attrs, children, .. } => {
            let class = |a: &[(String, String)]| attr(a, "class").map(str::to_owned);
            let inner = children.iter().find_map(|c| match c {
                Node::Element { tag, attrs, .. } if tag == "code" => class(attrs),
                _ => None,
            });
            inner
                .or_else(|| class(attrs))
                .and_then(|c| c.split_whitespace().find_map(|w| w.strip_prefix("language-").map(str::to_owned)))
                .unwrap_or_default()
        }
        Node::Text(_) => String::new(),
    };
    let code = text_of(pre);
    let code = code.trim_matches('\n');
    let fence = if code.contains("```") { "~~~~" } else { "```" };
    format!("{fence}{lang}\n{code}\n{fence}")
}

fn table(children: &[Node]) -> Option<String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    rows_of(children, &mut rows);
    let width = rows.iter().map(Vec::len).max()?;
    if width == 0 {
        return None;
    }
    let line = |cells: &[String]| {
        let mut cells = cells.to_vec();
        cells.resize(width, String::new());
        format!("| {} |", cells.join(" | "))
    };
    let mut out = vec![line(&rows[0]), line(&vec!["---".to_owned(); width])];
    out.extend(rows[1..].iter().map(|r| line(r)));
    Some(out.join("\n"))
}

fn rows_of(nodes: &[Node], rows: &mut Vec<Vec<String>>) {
    for n in nodes {
        let Node::Element { tag, children, .. } = n else { continue };
        match tag.as_str() {
            "tr" => {
                let cells = children
                    .iter()
                    .filter(|c| matches!(c, Node::Element { tag, .. } if tag == "td" || tag == "th"))
                    .map(|c| match c {
                        Node::Element { children, .. } => cell(children),
                        Node::Text(_) => String::new(),
                    })
                    .collect();
                rows.push(cells);
            }
            "thead" | "tbody" | "tfoot" => rows_of(children, rows),
            _ => {}
        }
    }
}

/// A table cell's Markdown on one line: its paragraphs and line breaks
/// (as word processors put them in cells) kept apart by `<br>`.
fn cell(children: &[Node]) -> String {
    fn lines(nodes: &[Node], out: &mut Vec<String>) {
        let mut run: Vec<&Node> = Vec::new();
        let flush = |run: &mut Vec<&Node>, out: &mut Vec<String>| {
            out.extend(inline_of(run).split('\n').map(|l| l.trim().to_owned()));
            run.clear();
        };
        for n in nodes {
            match n {
                Node::Element { tag, children, .. }
                    if matches!(
                        tag.as_str(),
                        "p" | "div" | "li" | "ul" | "ol" | "blockquote" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                    ) =>
                {
                    flush(&mut run, out);
                    lines(children, out);
                }
                _ => run.push(n),
            }
        }
        flush(&mut run, out);
    }
    let mut out = Vec::new();
    lines(children, &mut out);
    out.retain(|l| !l.is_empty());
    out.join("<br>").replace('|', "\\|")
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Whether the `style` attribute sets `prop` to one of `values`.
fn style_says(attrs: &[(String, String)], prop: &str, values: &[&str]) -> bool {
    attr(attrs, "style").is_some_and(|s| {
        s.split(';').filter_map(|d| d.split_once(':')).any(|(k, v)| {
            k.trim().eq_ignore_ascii_case(prop) && values.iter().any(|w| v.trim().eq_ignore_ascii_case(w))
        })
    })
}

fn bold(attrs: &[(String, String)]) -> bool {
    style_says(attrs, "font-weight", &["bold", "bolder", "600", "700", "800", "900"])
}

fn italic(attrs: &[(String, String)]) -> bool {
    style_says(attrs, "font-style", &["italic", "oblique"])
}

/// `text-decoration: underline` (or its `-line`), alone or among others.
fn underline(attrs: &[(String, String)]) -> bool {
    attr(attrs, "style").is_some_and(|s| {
        s.split(';').filter_map(|d| d.split_once(':')).any(|(k, v)| {
            let k = k.trim().to_ascii_lowercase();
            (k == "text-decoration" || k == "text-decoration-line")
                && v.split_whitespace().any(|w| w.eq_ignore_ascii_case("underline"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(tag: &str, children: Vec<Node>) -> Node {
        Node::element(tag, &[], children)
    }
    fn t(s: &str) -> Node {
        Node::text(s)
    }

    #[test]
    fn inline_formatting_and_links() {
        let html = [el(
            "p",
            vec![
                t("Ship "),
                el("strong", vec![t("today ")]),
                t("or "),
                el("em", vec![t("never")]),
                t(", see "),
                Node::element("a", &[("href", "https://x.org/a b")], vec![t("the plan")]),
                t(" and "),
                el("code", vec![t("cargo test")]),
                t("."),
            ],
        )];
        assert!(has_formatting(&html));
        assert_eq!(
            to_markdown(&html),
            "Ship **today** or *never*, see [the plan](https://x.org/a%20b) and `cargo test`."
        );
    }

    #[test]
    fn entity_text_stays_as_written() {
        // A page that shows "&copy;" pastes it so, not as ©.
        let html = [el("p", vec![t("Write &copy; or AT&T; ©")])];
        let md = to_markdown(&html);
        assert_eq!(md, "Write \\&copy; or AT&T; ©");
        assert_eq!(
            crate::ast::plain_text(&crate::inline::parse_inlines(&md, std::slice::from_ref(&(0..md.len())))),
            "Write &copy; or AT&T; ©"
        );
    }

    #[test]
    fn subscripts_and_superscripts() {
        let html = [el(
            "p",
            vec![
                t("CO"),
                el("sub", vec![t("2")]),
                t(" at 10"),
                el("sup", vec![t("-3")]),
                t(" bar, the "),
                el("sup", vec![t("two words")]),
                t(" and ~home~ or 2^n^"),
            ],
        )];
        assert!(has_formatting(&html));
        let md = to_markdown(&html);
        assert_eq!(md, "CO~2~ at 10^-3^ bar, the <sup>two words</sup> and \\~home\\~ or 2\\^n\\^");
        let doc = crate::parse(&md);
        let crate::ast::BlockKind::Paragraph(inlines) = &doc.blocks[0].kind else { panic!() };
        let kinds: Vec<_> = inlines.iter().filter(|i| !i.children().is_empty()).map(|i| &i.kind).collect();
        assert!(
            matches!(
                kinds[..],
                [crate::ast::InlineKind::Sub(_), crate::ast::InlineKind::Sup(_), crate::ast::InlineKind::Sup(_)]
            ),
            "{kinds:?}"
        );
    }

    #[test]
    fn underline_and_keys() {
        let span = |style: &str, text: &str| Node::element("span", &[("style", style)], vec![t(text)]);
        let html = [el(
            "p",
            vec![
                el("u", vec![t("under ")]),
                t("and "),
                span("text-decoration: underline solid", "styled"),
                t(", "),
                span("font-weight:700;text-decoration-line:underline", "both"),
                t(", press "),
                el("kbd", vec![t("Ctrl")]),
                t("+"),
                el("kbd", vec![t("S")]),
            ],
        )];
        assert!(has_formatting(&html));
        assert!(has_formatting(&[span("text-decoration:underline", "x")]));
        assert_eq!(
            to_markdown(&html),
            "<u>under</u> and <u>styled</u>, <u>**both**</u>, press <kbd>Ctrl</kbd>+<kbd>S</kbd>"
        );
    }

    #[test]
    fn text_that_looks_like_markup_stays_text() {
        let html = [el("p", vec![t("Costs $5 *each*, mail me@x.org or @bob\n  [not a link]")])];
        assert!(!has_formatting(&html));
        assert_eq!(to_markdown(&html), "Costs \\$5 \\*each\\*, mail me@x.org or \\@bob \\[not a link\\]");
        assert_eq!(
            to_markdown(&[el("p", vec![t("# not a heading")]), el("p", vec![t("1. not a list")])]),
            "\\# not a heading\n\n1\\. not a list"
        );
        let parsed = crate::parse(&to_markdown(&html));
        assert!(matches!(&parsed.blocks[0].kind, crate::ast::BlockKind::Paragraph(_)));
    }

    #[test]
    fn headings_lists_and_quotes() {
        let html = [
            el("h2", vec![t("Plan")]),
            el(
                "ul",
                vec![
                    el("li", vec![t("one")]),
                    el("li", vec![t("two"), Node::element("ol", &[("start", "3")], vec![el("li", vec![t("deep")])])]),
                ],
            ),
            el("blockquote", vec![el("p", vec![t("Quoted")]), el("p", vec![t("twice")])]),
            el("hr", vec![]),
        ];
        assert_eq!(to_markdown(&html), "## Plan\n\n- one\n- two\n\n  3. deep\n\n> Quoted\n>\n> twice\n\n---");
    }

    #[test]
    fn definition_lists() {
        let html = [el(
            "dl",
            vec![
                el("dt", vec![el("b", vec![t("API")])]),
                el("dd", vec![t("Interface.")]),
                el("dd", vec![el("p", vec![t("Also")]), el("p", vec![t("a word.")])]),
                el("dt", vec![t("SLA")]),
                el("dt", vec![t("SLO")]),
                el("dd", vec![t("Service level.")]),
            ],
        )];
        let md = to_markdown(&html);
        assert_eq!(md, "**API**\n: Interface.\n: Also\n\n    a word.\n\nSLA, SLO\n: Service level.");
        let crate::ast::BlockKind::DefList(items) = &crate::parse(&md).blocks[0].kind else { panic!("{md}") };
        assert_eq!(items.iter().map(|it| it.defs.len()).collect::<Vec<_>>(), [2, 1]);
        // Without terms, just the text.
        assert_eq!(to_markdown(&[el("dl", vec![el("dd", vec![t("Alone.")])])]), "Alone.");
    }

    #[test]
    fn code_blocks_and_tables() {
        let pre =
            el("pre", vec![Node::element("code", &[("class", "language-rust")], vec![t("fn main() {\n    *x\n}\n")])]);
        assert_eq!(to_markdown(&[pre]), "```rust\nfn main() {\n    *x\n}\n```");
        let table = el(
            "table",
            vec![el(
                "tbody",
                vec![
                    el("tr", vec![el("th", vec![t("Tool")]), el("th", vec![t("Time")])]),
                    el("tr", vec![el("td", vec![el("b", vec![t("Ours")])]), el("td", vec![t("1.2s | fast")])]),
                ],
            )],
        );
        assert_eq!(to_markdown(&[table]), "| Tool | Time |\n| --- | --- |\n| **Ours** | 1.2s \\| fast |");
        // Paragraphs and line breaks in a cell, as word processors write
        // them, stay apart.
        let table = el(
            "table",
            vec![
                el("tr", vec![el("th", vec![t("Step")])]),
                el(
                    "tr",
                    vec![el(
                        "td",
                        vec![el("p", vec![t("Run setup")]), el("p", vec![t("then "), el("em", vec![t("restart")])])],
                    )],
                ),
                el("tr", vec![el("td", vec![t("one"), el("br", vec![]), t("two")])]),
            ],
        );
        let md = to_markdown(&[table]);
        assert_eq!(md, "| Step |\n| --- |\n| Run setup<br>then *restart* |\n| one<br>two |");
        let crate::ast::BlockKind::Table(t) = &crate::parse(&md).blocks[0].kind else { panic!("{md}") };
        assert!(matches!(t.rows[0][0].content[1].kind, crate::ast::InlineKind::HardBreak));
    }

    #[test]
    fn google_docs_and_code_editors() {
        // Google Docs wraps everything in a bold that is not, and marks
        // formatting with styles.
        let docs = [Node::element(
            "b",
            &[("style", "font-weight:normal;"), ("id", "docs-internal-guid-1")],
            vec![el(
                "p",
                vec![
                    Node::element("span", &[("style", "font-weight:700")], vec![t("Bold")]),
                    t(" and "),
                    Node::element("span", &[("style", "font-style:italic")], vec![t("italic")]),
                ],
            )],
        )];
        assert!(has_formatting(&docs));
        assert_eq!(to_markdown(&docs), "**Bold** and *italic*");
        // VS Code: colored spans only, so plain text is pasted instead.
        let code = [el(
            "div",
            vec![
                Node::element("span", &[("style", "color: #569cd6;")], vec![t("let")]),
                t(" x = 1;"),
                el("br", vec![]),
            ],
        )];
        assert!(!has_formatting(&code));
    }

    #[test]
    fn formulas_come_from_their_latex() {
        // Wikipedia: MathML with its LaTeX, and a picture beside it.
        let wiki = [el(
            "p",
            vec![
                t("Energy "),
                Node::element(
                    "span",
                    &[("class", "mwe-math-element")],
                    vec![
                        Node::element("math", &[("alttext", "{\\displaystyle E=mc^{2}}")], vec![t("E=mc2")]),
                        Node::element(
                            "img",
                            &[("class", "mwe-math-fallback-image-inline"), ("src", "https://w/x.svg"), ("alt", "E")],
                            vec![],
                        ),
                    ],
                ),
                t(" holds."),
            ],
        )];
        assert!(has_formatting(&wiki));
        assert_eq!(to_markdown(&wiki), "Energy $E=m c^2$ holds.");
        // Without its MathML, the picture's alt text gives the formula.
        let img_only = [Node::element(
            "span",
            &[("class", "mwe-math-element")],
            vec![Node::element(
                "img",
                &[("class", "mwe-math-fallback-image-inline"), ("alt", "{\\displaystyle \\alpha }")],
                vec![],
            )],
        )];
        assert_eq!(to_markdown(&img_only), "$alpha$");
        // A display formula with an annotation, and one without any LaTeX.
        let block = Node::element(
            "math",
            &[("display", "block")],
            vec![el(
                "semantics",
                vec![
                    el("mrow", vec![t("x")]),
                    Node::element("annotation", &[("encoding", "application/x-tex")], vec![t("\\frac{1}{x}")]),
                ],
            )],
        );
        let bare = el("p", vec![el("math", vec![el("mi", vec![t("y")])])]);
        assert_eq!(to_markdown(&[block, bare]), "$$\nfrac(1, x)\n$$\n\n$y$");
        // LaTeX the converter does not know is kept as it was.
        let odd = [el("p", vec![Node::element("math", &[("alttext", "\\foo{x}")], vec![])])];
        assert_eq!(to_markdown(&odd), "$\\foo{x}$");
    }

    #[test]
    fn katex_formulas_are_pasted_once() {
        // ChatGPT, Notion and many sites: hidden MathML, then the drawing.
        let html = [el(
            "p",
            vec![
                t("So "),
                Node::element(
                    "span",
                    &[("class", "katex")],
                    vec![
                        Node::element(
                            "span",
                            &[("class", "katex-mathml")],
                            vec![el(
                                "math",
                                vec![el(
                                    "semantics",
                                    vec![
                                        el("mi", vec![t("x")]),
                                        Node::element(
                                            "annotation",
                                            &[("encoding", "application/x-tex")],
                                            vec![t("x^{2}")],
                                        ),
                                    ],
                                )],
                            )],
                        ),
                        Node::element("span", &[("class", "katex-html"), ("aria-hidden", "true")], vec![t("x2")]),
                    ],
                ),
                t("."),
            ],
        )];
        assert_eq!(to_markdown(&html), "So $x^2$.");
    }

    #[test]
    fn latex_in_plain_text_becomes_typst() {
        let chat =
            "The area is \\(\\pi r^2\\), so\n\n\\[\n\\int_0^1 x\\,dx = \\frac{1}{2}\n\\]\n\nand $\\alpha$ too.\n";
        assert_eq!(
            latex_text(chat).as_deref(),
            Some("The area is $pi r^2$, so\n\n$$\nintegral_0^1 x thin d x = frac(1, 2)\n$$\n\nand $alpha$ too.\n")
        );
        // One-line display math, and `$$` inline.
        assert_eq!(latex_text("\\[ x^{2} \\]").as_deref(), Some("$$\nx^2\n$$"));
        assert_eq!(latex_text("so $$\\beta_{1}$$ ok").as_deref(), Some("so $$ beta_1 $$ ok"));
        // Prices, Typst math, escapes and code stay.
        assert_eq!(latex_text("It costs $5 and $10, or $x^2$. \\$ \\{"), None);
        assert_eq!(latex_text("Use `$\\alpha$` here\n```\n\\(x\\)\n```\n"), None);
        // LaTeX it can't convert still gets rinee's delimiters.
        assert_eq!(latex_text("\\(\\foo{x}\\)").as_deref(), Some("$\\foo{x}$"));
    }

    #[test]
    fn line_breaks_and_images() {
        let html = [el(
            "p",
            vec![
                t("one"),
                el("br", vec![]),
                t("two"),
                Node::element("img", &[("src", "https://x.org/c.png"), ("alt", "Chart")], vec![]),
                Node::element("img", &[("src", "data:image/png;base64,AAAA")], vec![]),
            ],
        )];
        assert_eq!(to_markdown(&html), "one\\\ntwo![Chart](https://x.org/c.png)");
    }
}
