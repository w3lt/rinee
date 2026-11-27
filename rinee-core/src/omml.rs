//! Formulas as Word equations: MathML, as Typst lays a formula out, turned
//! into Office Math (OMML).

use std::fmt::Write;

/// The `<m:oMath>` equation for a MathML `<math>` element, or `None` when
/// it can't be read.
pub fn from_mathml(mathml: &str) -> Option<String> {
    let mut p = Parser { s: mathml, i: 0 };
    let root = p.element()?;
    if root.name != "math" {
        return None;
    }
    let mut out = String::from("<m:oMath>");
    seq(&mut out, &root.children);
    out.push_str("</m:oMath>");
    Some(out)
}

#[derive(Debug)]
struct El {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    El(El),
    Text(String),
}

impl El {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn elements(&self) -> impl Iterator<Item = &El> {
        self.children.iter().filter_map(|n| match n {
            Node::El(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// The text inside, for token elements.
    fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            match n {
                Node::Text(t) => s.push_str(t),
                Node::El(e) => s.push_str(&e.text()),
            }
        }
        s
    }

    /// The operator this element is, if it is a lone `<mo>`.
    fn operator(&self) -> Option<String> {
        (self.name == "mo").then(|| self.text())
    }
}

/// Just enough XML for the MathML Typst writes.
struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn element(&mut self) -> Option<El> {
        let rest = self.rest();
        let rest = rest.strip_prefix('<')?;
        let name_len = rest.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
        let name = rest[..name_len].to_owned();
        self.i += 1 + name_len;
        let mut attrs = Vec::new();
        loop {
            let trimmed = self.rest().trim_start();
            self.i = self.s.len() - trimmed.len();
            if let Some(r) = trimmed.strip_prefix("/>") {
                self.i = self.s.len() - r.len();
                return Some(El { name, attrs, children: Vec::new() });
            }
            if let Some(r) = trimmed.strip_prefix('>') {
                self.i = self.s.len() - r.len();
                break;
            }
            let eq = trimmed.find('=')?;
            let key = trimmed[..eq].trim().to_owned();
            let after = trimmed[eq + 1..].trim_start();
            let quote = after.chars().next().filter(|q| *q == '"' || *q == '\'')?;
            let end = after[1..].find(quote)?;
            attrs.push((key, unescape(&after[1..1 + end])));
            self.i = self.s.len() - after[end + 2..].len();
        }
        let mut children = Vec::new();
        loop {
            let rest = self.rest();
            if let Some(r) = rest.strip_prefix("</") {
                let end = r.find('>')?;
                if r[..end].trim() != name {
                    return None;
                }
                self.i = self.s.len() - r[end + 1..].len();
                return Some(El { name, attrs, children });
            }
            if rest.starts_with('<') {
                children.push(Node::El(self.element()?));
            } else {
                let end = rest.find('<')?;
                children.push(Node::Text(unescape(&rest[..end])));
                self.i += end;
            }
        }
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else { break };
        let entity = &rest[1..semi];
        let c = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .map(|h| u32::from_str_radix(h, 16))
                .or_else(|| entity.strip_prefix('#').map(str::parse))
                .and_then(Result::ok)
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Big operators, written as Word's n-ary structures.
const NARY: &str = "∑∏∐∫∬∭∮∯∰⋃⋂⋁⋀⨁⨂⨀⨄⨆";
const OPEN: &str = "([{⟨|‖⌊⌈⟦";
const CLOSE: &str = ")]}⟩|‖⌋⌉⟧";
/// Where the body of a big operator ends.
const RELATIONS: &str = "=<>≤≥≠≈≡∼≃≅∝→←↔⇒⇐⇔∈∉⊂⊃⊆⊇";

/// The big operator an element is, and whether its limits go above and
/// below: `∑` alone, or with scripts or limits.
fn nary(e: &El) -> Option<(String, bool)> {
    if let Some(op) = e.operator() {
        return NARY.contains(op.as_str()).then_some((op, false)).filter(|(op, _)| op.chars().count() == 1);
    }
    let limits = matches!(e.name.as_str(), "munder" | "mover" | "munderover");
    let scripts = matches!(e.name.as_str(), "msub" | "msup" | "msubsup");
    if !limits && !scripts {
        return None;
    }
    let op = e.elements().next()?.operator()?;
    (op.chars().count() == 1 && NARY.contains(op.as_str())).then_some((op, limits))
}

/// A row of elements.
fn seq(out: &mut String, nodes: &[Node]) {
    let els: Vec<&El> = nodes
        .iter()
        .filter_map(|n| match n {
            Node::El(e) => Some(e),
            Node::Text(_) => None,
        })
        .collect();
    seq_els(out, &els);
}

fn write_nary(out: &mut String, e: &El, op: &str, limits: bool, body: &[&El]) {
    let parts: Vec<&El> = e.elements().collect();
    // The scripts, by where MathML puts them.
    let (sub, sup) = match e.name.as_str() {
        "msub" | "munder" => (parts.get(1), None),
        "msup" | "mover" => (None, parts.get(1)),
        "msubsup" | "munderover" => (parts.get(1), parts.get(2)),
        _ => (None, None),
    };
    let _ = write!(
        out,
        "<m:nary><m:naryPr><m:chr m:val=\"{}\"/><m:limLoc m:val=\"{}\"/>",
        escape(op),
        if limits { "undOvr" } else { "subSup" }
    );
    if sub.is_none() {
        out.push_str("<m:subHide m:val=\"1\"/>");
    }
    if sup.is_none() {
        out.push_str("<m:supHide m:val=\"1\"/>");
    }
    out.push_str("</m:naryPr>");
    arg(out, "m:sub", sub.copied());
    arg(out, "m:sup", sup.copied());
    out.push_str("<m:e>");
    for b in body {
        element(out, b);
    }
    out.push_str("</m:e></m:nary>");
}

/// `<tag>`, holding `e` if there is one.
fn arg(out: &mut String, tag: &str, e: Option<&El>) {
    let _ = write!(out, "<{tag}>");
    if let Some(e) = e {
        element(out, e);
    }
    let _ = write!(out, "</{tag}>");
}

fn element(out: &mut String, e: &El) {
    let parts: Vec<&El> = e.elements().collect();
    let part = |i: usize| parts.get(i).copied();
    match e.name.as_str() {
        "mi" => {
            let (text, italic) = plain_letters(&e.text());
            run(out, &text, !italic);
        }
        "mn" => run(out, &e.text(), false),
        "mo" => {
            let text = e.text();
            run(out, &text, text.chars().any(|c| c.is_ascii_alphabetic()));
        }
        "mtext" | "ms" => run(out, &e.text(), true),
        "mrow" | "mstyle" | "mpadded" | "math" => row(out, e),
        "semantics" => {
            if let Some(first) = part(0) {
                element(out, first);
            }
        }
        "mspace" | "mphantom" | "annotation" | "annotation-xml" | "mprescripts" | "none" => {}
        "msub" | "msup" | "msubsup" if nary(e).is_some() => {
            let (op, limits) = nary(e).unwrap_or_default();
            write_nary(out, e, &op, limits, &[]);
        }
        "msub" => {
            out.push_str("<m:sSub>");
            arg(out, "m:e", part(0));
            arg(out, "m:sub", part(1));
            out.push_str("</m:sSub>");
        }
        "msup" => {
            out.push_str("<m:sSup>");
            arg(out, "m:e", part(0));
            arg(out, "m:sup", part(1));
            out.push_str("</m:sSup>");
        }
        "msubsup" => {
            out.push_str("<m:sSubSup>");
            arg(out, "m:e", part(0));
            arg(out, "m:sub", part(1));
            arg(out, "m:sup", part(2));
            out.push_str("</m:sSubSup>");
        }
        "mfrac" => {
            out.push_str("<m:f>");
            if e.attr("linethickness").is_some_and(|t| t.trim_end_matches(|c: char| c.is_alphabetic()) == "0") {
                out.push_str("<m:fPr><m:type m:val=\"noBar\"/></m:fPr>");
            }
            arg(out, "m:num", part(0));
            arg(out, "m:den", part(1));
            out.push_str("</m:f>");
        }
        "msqrt" => {
            out.push_str("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>");
            seq(out, &e.children);
            out.push_str("</m:e></m:rad>");
        }
        "mroot" => {
            out.push_str("<m:rad>");
            arg(out, "m:deg", part(1));
            arg(out, "m:e", part(0));
            out.push_str("</m:rad>");
        }
        "mover" | "munder" | "munderover" => over_under(out, e, &parts),
        "mtable" => table(out, e),
        // Anything else: what it holds.
        _ => seq(out, &e.children),
    }
}

/// A row, as a Word delimiter when fences open and close it.
fn row(out: &mut String, e: &El) {
    let parts: Vec<&El> = e.elements().collect();
    let fence = |el: Option<&&El>, set: &str| {
        el.and_then(|el| el.operator()).filter(|o| o.chars().count() == 1 && set.contains(o.as_str()))
    };
    let open = fence(parts.first(), OPEN);
    let close = fence(parts.last(), CLOSE).filter(|_| parts.len() > 1);
    // Only when the opening fence's partner is the last one.
    let balanced = || {
        let mut depth = 0i32;
        for (i, p) in parts.iter().enumerate() {
            match p.operator().as_deref() {
                Some(o) if OPEN.contains(o) && CLOSE.contains(o) => {}
                Some(o) if o.chars().count() == 1 && OPEN.contains(o) => depth += 1,
                Some(o) if o.chars().count() == 1 && CLOSE.contains(o) => {
                    depth -= 1;
                    if depth == 0 && i + 1 < parts.len() {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    };
    let inner = match (&open, &close) {
        (Some(_), Some(_)) if balanced() => &parts[1..parts.len() - 1],
        // A brace opening cases, with nothing to close it.
        (Some(o), None) if o == "{" && parts.len() == 2 && parts[1].name == "mtable" => &parts[1..],
        _ => {
            seq(out, &e.children);
            return;
        }
    };
    let beg = open.unwrap_or_default();
    let end = if inner.len() == parts.len() - 2 { close.unwrap_or_default() } else { String::new() };
    let _ = write!(
        out,
        "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr><m:e>",
        escape(&beg),
        escape(&end)
    );
    seq_els(out, inner);
    out.push_str("</m:e></m:d>");
}

/// A row of elements, where a big operator takes what follows it, up to
/// a relation, as its body.
fn seq_els(out: &mut String, els: &[&El]) {
    let mut i = 0;
    while i < els.len() {
        if let Some((op, limits)) = nary(els[i]) {
            let end = (i + 1..els.len())
                .find(|&j| els[j].operator().is_some_and(|o| !o.is_empty() && RELATIONS.contains(o.as_str())))
                .unwrap_or(els.len());
            write_nary(out, els[i], &op, limits, &els[i + 1..end]);
            i = end;
        } else {
            element(out, els[i]);
            i += 1;
        }
    }
}

fn over_under(out: &mut String, e: &El, parts: &[&El]) {
    if let Some((op, _)) = nary(e) {
        return write_nary(out, e, &op, true, &[]);
    }
    let base = parts.first().copied();
    let mark = |i: usize| parts.get(i).and_then(|p| p.operator());
    match e.name.as_str() {
        // Accents, bars and braces over or under the base.
        "mover" | "munder" if mark(1).is_some() => {
            let chr = mark(1).unwrap_or_default();
            let top = e.name == "mover";
            match chr.as_str() {
                "‾" | "¯" | "_" | "―" | "─" => {
                    let pos = if top { "top" } else { "bot" };
                    let _ = write!(out, "<m:bar><m:barPr><m:pos m:val=\"{pos}\"/></m:barPr>");
                    arg(out, "m:e", base);
                    out.push_str("</m:bar>");
                }
                "⏞" | "⏟" | "⎴" | "⎵" | "⏜" | "⏝" => {
                    let (pos, jc) = if top { ("top", "bot") } else { ("bot", "top") };
                    let _ = write!(
                        out,
                        "<m:groupChr><m:groupChrPr><m:chr m:val=\"{}\"/><m:pos m:val=\"{pos}\"/>\
                         <m:vertJc m:val=\"{jc}\"/></m:groupChrPr>",
                        escape(&chr)
                    );
                    arg(out, "m:e", base);
                    out.push_str("</m:groupChr>");
                }
                _ if top => {
                    let _ = write!(out, "<m:acc><m:accPr><m:chr m:val=\"{}\"/></m:accPr>", escape(&chr));
                    arg(out, "m:e", base);
                    out.push_str("</m:acc>");
                }
                _ => limit(out, "m:limLow", base, parts.get(1).copied()),
            }
        }
        "mover" => limit(out, "m:limUpp", base, parts.get(1).copied()),
        "munder" => limit(out, "m:limLow", base, parts.get(1).copied()),
        _ => {
            // Under, then over.
            out.push_str("<m:limUpp><m:e>");
            limit(out, "m:limLow", base, parts.get(1).copied());
            out.push_str("</m:e>");
            arg(out, "m:lim", parts.get(2).copied());
            out.push_str("</m:limUpp>");
        }
    }
}

fn limit(out: &mut String, tag: &str, base: Option<&El>, lim: Option<&El>) {
    let _ = write!(out, "<{tag}>");
    arg(out, "m:e", base);
    arg(out, "m:lim", lim);
    let _ = write!(out, "</{tag}>");
}

/// A Word matrix, every row as wide as the widest; cases line up left.
fn table(out: &mut String, e: &El) {
    let rows: Vec<Vec<&El>> =
        e.elements().filter(|r| r.name == "mtr").map(|r| r.elements().filter(|c| c.name == "mtd").collect()).collect();
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let jc =
        if e.attr("class").is_some_and(|c| c.split_whitespace().any(|c| c == "cases")) { "left" } else { "center" };
    let _ = write!(
        out,
        "<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val=\"{cols}\"/><m:mcJc m:val=\"{jc}\"/></m:mcPr></m:mc>\
         </m:mcs></m:mPr>"
    );
    for r in rows {
        out.push_str("<m:mr>");
        for c in 0..cols {
            out.push_str("<m:e>");
            if let Some(cell) = r.get(c) {
                seq(out, &cell.children);
            }
            out.push_str("</m:e>");
        }
        out.push_str("</m:mr>");
    }
    out.push_str("</m:m>");
}

/// A math run; `upright` turns off Word's italic letters.
fn run(out: &mut String, text: &str, upright: bool) {
    if text.is_empty() {
        return;
    }
    out.push_str("<m:r>");
    if upright {
        out.push_str("<m:rPr><m:sty m:val=\"p\"/></m:rPr>");
    }
    let _ = write!(
        out,
        "<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr>\
         <m:t xml:space=\"preserve\">{}</m:t></m:r>",
        escape(text)
    );
}

/// Math italic letters (𝑥, 𝛼) as plain ones, which Word sets in italic
/// itself; and whether they all were.
fn plain_letters(text: &str) -> (String, bool) {
    const GREEK_UPPER: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡϴΣΤΥΦΧΨΩ∇";
    const GREEK_LOWER: &str = "αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";
    let mut all = !text.is_empty();
    let s = text
        .chars()
        .map(|c| {
            let u = c as u32;
            let plain = match u {
                0x1D434..=0x1D44D => char::from_u32('A' as u32 + u - 0x1D434),
                0x1D44E..=0x1D467 => char::from_u32('a' as u32 + u - 0x1D44E),
                0x210E => Some('h'),
                0x1D6A4 => Some('ı'),
                0x1D6A5 => Some('ȷ'),
                0x1D6E2..=0x1D6FB => GREEK_UPPER.chars().nth((u - 0x1D6E2) as usize),
                0x1D6FC..=0x1D71B => GREEK_LOWER.chars().nth((u - 0x1D6FC) as usize),
                _ => None,
            };
            if plain.is_none() {
                all = false;
            }
            plain.unwrap_or(c)
        })
        .collect();
    (s, all)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The equation without run properties, for reading.
    fn omml(mathml: &str) -> String {
        from_mathml(mathml)
            .unwrap()
            .replace(
                "<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr><m:t xml:space=\"preserve\">",
                "",
            )
            .replace("</m:t>", "")
            .replace("<m:rPr><m:sty m:val=\"p\"/></m:rPr>", "^")
    }

    #[test]
    fn letters_numbers_and_operators() {
        assert_eq!(
            omml("<math><mi>𝛼</mi><mo>+</mo><mi>𝑥</mi><mn>2</mn><mi>sin</mi><mtext>if x</mtext></math>"),
            "<m:oMath><m:r>α</m:r><m:r>+</m:r><m:r>x</m:r><m:r>2</m:r><m:r>^sin</m:r><m:r>^if x</m:r></m:oMath>"
        );
        assert_eq!(omml("<math><mo>&lt;</mo></math>"), "<m:oMath><m:r>&lt;</m:r></m:oMath>");
        assert_eq!(from_mathml("<math><mi>x</mi>"), None);
        assert_eq!(from_mathml("<div/>"), None);
    }

    #[test]
    fn scripts_fractions_and_roots() {
        assert_eq!(
            omml("<math><msup><mi>𝑥</mi><mn>2</mn></msup><msub><mi>𝑎</mi><mi>𝑖</mi></msub></math>"),
            "<m:oMath><m:sSup><m:e><m:r>x</m:r></m:e><m:sup><m:r>2</m:r></m:sup></m:sSup>\
             <m:sSub><m:e><m:r>a</m:r></m:e><m:sub><m:r>i</m:r></m:sub></m:sSub></m:oMath>"
        );
        assert_eq!(
            omml("<math><mfrac><mi>𝑎</mi><mrow><mn>1</mn><mo>−</mo><mi>𝑟</mi></mrow></mfrac></math>"),
            "<m:oMath><m:f><m:num><m:r>a</m:r></m:num><m:den><m:r>1</m:r><m:r>−</m:r><m:r>r</m:r></m:den></m:f></m:oMath>"
        );
        assert!(omml("<math><mfrac linethickness=\"0\"><mi>𝑛</mi><mi>𝑘</mi></mfrac></math>").contains("noBar"));
        assert_eq!(
            omml("<math><msqrt><mi>𝑥</mi></msqrt><mroot><mi>𝑦</mi><mn>3</mn></mroot></math>"),
            "<m:oMath><m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:r>x</m:r></m:e></m:rad>\
             <m:rad><m:deg><m:r>3</m:r></m:deg><m:e><m:r>y</m:r></m:e></m:rad></m:oMath>"
        );
    }

    #[test]
    fn big_operators_take_their_body() {
        let sum = omml(
            "<math display=\"block\"><munderover><mo lspace=\"0em\">∑</mo><mrow><mi>𝑛</mi><mo>=</mo><mn>0</mn></mrow>\
             <mi>∞</mi></munderover><msup><mi>𝑟</mi><mi>𝑛</mi></msup><mo>=</mo><mn>1</mn></math>",
        );
        assert_eq!(
            sum,
            "<m:oMath><m:nary><m:naryPr><m:chr m:val=\"∑\"/><m:limLoc m:val=\"undOvr\"/></m:naryPr>\
             <m:sub><m:r>n</m:r><m:r>=</m:r><m:r>0</m:r></m:sub><m:sup><m:r>^∞</m:r></m:sup>\
             <m:e><m:sSup><m:e><m:r>r</m:r></m:e><m:sup><m:r>n</m:r></m:sup></m:sSup></m:e></m:nary>\
             <m:r>=</m:r><m:r>1</m:r></m:oMath>"
        );
        let integral = omml("<math><msubsup><mo>∫</mo><mn>0</mn><mn>1</mn></msubsup><mi>𝑓</mi></math>");
        assert!(integral.starts_with("<m:oMath><m:nary><m:naryPr><m:chr m:val=\"∫\"/><m:limLoc m:val=\"subSup\"/></m:naryPr><m:sub><m:r>0</m:r></m:sub>"), "{integral}");
        assert!(integral.ends_with("<m:e><m:r>f</m:r></m:e></m:nary></m:oMath>"), "{integral}");
        let bare = omml("<math><mo>∑</mo><mi>𝑥</mi></math>");
        assert!(bare.contains("<m:subHide m:val=\"1\"/><m:supHide m:val=\"1\"/></m:naryPr><m:sub></m:sub><m:sup></m:sup><m:e><m:r>x</m:r></m:e>"), "{bare}");
    }

    #[test]
    fn fences_matrices_and_cases() {
        assert_eq!(
            omml("<math><mi>𝑓</mi><mrow><mo>(</mo><mi>𝑥</mi><mo>)</mo></mrow></math>"),
            "<m:oMath><m:r>f</m:r><m:d><m:dPr><m:begChr m:val=\"(\"/><m:endChr m:val=\")\"/></m:dPr>\
             <m:e><m:r>x</m:r></m:e></m:d></m:oMath>"
        );
        // Two groups in one row stay apart.
        let two =
            omml("<math><mrow><mo>(</mo><mi>𝑎</mi><mo>)</mo><mo>+</mo><mo>(</mo><mi>𝑏</mi><mo>)</mo></mrow></math>");
        assert!(!two.contains("<m:d>"), "{two}");
        let mat = omml(
            "<math><mrow><mo>(</mo><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr>\
             <mtr><mtd><mn>3</mn></mtd></mtr></mtable><mo>)</mo></mrow></math>",
        );
        assert_eq!(
            mat,
            "<m:oMath><m:d><m:dPr><m:begChr m:val=\"(\"/><m:endChr m:val=\")\"/></m:dPr><m:e><m:m><m:mPr><m:mcs>\
             <m:mc><m:mcPr><m:count m:val=\"2\"/><m:mcJc m:val=\"center\"/></m:mcPr></m:mc></m:mcs></m:mPr>\
             <m:mr><m:e><m:r>1</m:r></m:e><m:e><m:r>2</m:r></m:e></m:mr><m:mr><m:e><m:r>3</m:r></m:e><m:e></m:e></m:mr>\
             </m:m></m:e></m:d></m:oMath>"
        );
        let cases = omml(
            "<math><mrow><mo>{</mo><mtable class=\"cases\"><mtr><mtd><mn>1</mn><mspace width=\"0.2222em\"/></mtd>\
             <mtd><mtext>if</mtext></mtd></mtr></mtable></mrow></math>",
        );
        assert!(
            cases.starts_with("<m:oMath><m:d><m:dPr><m:begChr m:val=\"{\"/><m:endChr m:val=\"\"/></m:dPr>"),
            "{cases}"
        );
        assert!(cases.contains("<m:mcJc m:val=\"left\"/>"), "{cases}");
    }

    #[test]
    fn accents_bars_and_limits() {
        assert_eq!(
            omml("<math><mover accent=\"true\"><mi>𝑥</mi><mo>\u{302}</mo></mover></math>"),
            "<m:oMath><m:acc><m:accPr><m:chr m:val=\"\u{302}\"/></m:accPr><m:e><m:r>x</m:r></m:e></m:acc></m:oMath>"
        );
        assert!(
            omml("<math><mover><mi>𝑥</mi><mo>‾</mo></mover></math>").contains("<m:bar><m:barPr><m:pos m:val=\"top\"/>")
        );
        assert!(
            omml("<math><munder><mi>𝑥</mi><mo>⏟</mo></munder></math>")
                .contains("<m:groupChr><m:groupChrPr><m:chr m:val=\"⏟\"/><m:pos m:val=\"bot\"/>")
        );
        assert_eq!(
            omml("<math><munder><mi>lim</mi><mrow><mi>𝑥</mi><mo>→</mo><mn>0</mn></mrow></munder></math>"),
            "<m:oMath><m:limLow><m:e><m:r>^lim</m:r></m:e><m:lim><m:r>x</m:r><m:r>→</m:r><m:r>0</m:r></m:lim></m:limLow></m:oMath>"
        );
    }

    #[test]
    fn entities_and_plain_letters() {
        assert_eq!(unescape("a&lt;b&#x3B1;&#946;&amp;&bogus;"), "a<bαβ&&bogus;");
        assert_eq!(plain_letters("𝑥ℎ𝛼"), ("xhα".to_owned(), true));
        assert_eq!(plain_letters("x"), ("x".to_owned(), false));
    }
}
