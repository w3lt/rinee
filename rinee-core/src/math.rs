//! Rin math, lowered from rinc's tree for the backends that draw it.
//!
//! The document keeps a formula's Rin source; it is parsed and lowered
//! where it meets a backend. The Typst lowering leaves nothing to Typst's
//! own precedence: fractions, scripts and brackets are explicit functions,
//! atoms are separated by spaces and symbols are written as Unicode.

use rinc::math::ast::{Expr, ExprKind, Formula, Postfix};
use rinc::math::library::{Class, Entry, Structure, Style};
use rinc::math::{Mode, Severity};

use crate::ast::{Block, BlockKind, DefItem, Document, Inline, InlineKind};

pub use rinc::math::{Diagnostic, library};

pub(crate) fn mode(display: bool) -> Mode {
    if display { Mode::Display } else { Mode::Inline }
}

/// The Typst math for the Rin formula `src`, without the `$`s, or its
/// errors.
pub fn to_typst(src: &str, display: bool) -> Result<String, Vec<Diagnostic>> {
    let parsed = rinc::math::parse(src, mode(display));
    if !parsed.is_ok() {
        return Err(parsed.errors().cloned().collect());
    }
    Ok(typst_formula(&parsed.formula))
}

/// The first error of a formula that doesn't parse, as one line.
pub fn first_error(errors: &[Diagnostic]) -> String {
    errors.first().map_or_else(|| "invalid formula".to_owned(), ToString::to_string)
}

/// A problem with a formula, and the line of the document it is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub error: bool,
    pub message: String,
}

/// The errors and warnings of every formula in `doc`, parsed from `src`.
pub fn problems(src: &str, doc: &Document) -> Vec<Problem> {
    let mut out = Vec::new();
    let line_of = |at: usize| src[..at.min(src.len())].matches('\n').count() + 1;
    let mut add = |math: &str, display: bool, first_line: usize| {
        for d in rinc::math::parse(math, mode(display)).diagnostics {
            let line = first_line + math[..d.span.start.min(math.len())].matches('\n').count();
            out.push(Problem { line, error: d.severity == Severity::Error, message: d.to_string() });
        }
    };
    walk_blocks(&doc.blocks, &mut |b| {
        if let BlockKind::MathBlock { math, .. } = &b.kind {
            add(math, true, line_of(b.span.start) + 1);
        }
    });
    walk_inlines(&doc.blocks, &mut |i| {
        if let InlineKind::Math { math, content } = &i.kind {
            add(math, false, line_of(content.start));
        }
    });
    out.sort_by_key(|p| p.line);
    out
}

fn walk_blocks(bs: &[Block], f: &mut impl FnMut(&Block)) {
    for b in bs {
        f(b);
        match &b.kind {
            BlockKind::Quote(inner)
            | BlockKind::FootnoteDef { blocks: inner, .. }
            | BlockKind::Container { blocks: inner, .. } => walk_blocks(inner, f),
            BlockKind::List(l) => l.items.iter().for_each(|it| walk_blocks(&it.blocks, f)),
            BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| walk_blocks(bs, f)),
            _ => {}
        }
    }
}

fn walk_inlines(bs: &[Block], f: &mut impl FnMut(&Inline)) {
    fn each(is: &[Inline], f: &mut impl FnMut(&Inline)) {
        for i in is {
            f(i);
            each(i.children(), f);
        }
    }
    walk_blocks(bs, &mut |b| match &b.kind {
        BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } | BlockKind::Container { title: i, .. } => {
            each(i, f)
        }
        BlockKind::Table(t) => {
            for row in std::iter::once(&t.header).chain(&t.rows) {
                row.iter().for_each(|c| each(&c.content, f));
            }
            if let Some(c) = &t.caption {
                each(c, f);
            }
        }
        _ => {}
    });
}

/// How a backend writes an expression and an operator.
struct Lowering {
    expr: fn(&Expr, &mut String),
    symbol: fn(&Entry) -> String,
}

const TYPST: Lowering = Lowering { expr: typst, symbol: typst_symbol };

/// Each line of `f`; when a line continues another, every line gets `&`
/// before its first relation. Whether any did.
fn lines(f: &Formula, l: &Lowering) -> (Vec<String>, bool) {
    let aligned = f.lines.iter().any(|line| line.continues);
    let lines = f
        .lines
        .iter()
        .map(|line| {
            let mut out = String::new();
            if aligned {
                align(&line.expr, &mut out, l);
            } else {
                (l.expr)(&line.expr, &mut out);
            }
            out
        })
        .collect();
    (lines, aligned)
}

/// A line with `&` before its first relation; whether it placed one.
fn align(e: &Expr, out: &mut String, l: &Lowering) -> bool {
    let ExprKind::Infix { first, rest } = &e.kind else {
        (l.expr)(e, out);
        return false;
    };
    let class = rest.first().map(|(op, _)| op.entry.class);
    let aligns = matches!(class, Some(Class::Relation | Class::Arrow));
    let mut placed = match first {
        None => false,
        Some(f) if aligns || class == Some(Class::Separator) => align(f, out, l),
        Some(f) => {
            (l.expr)(f, out);
            false
        }
    };
    for (op, x) in rest {
        if !out.is_empty() {
            out.push(' ');
        }
        if aligns && !placed {
            out.push_str("& ");
            placed = true;
        }
        out.push_str(&(l.symbol)(op.entry));
        out.push(' ');
        (l.expr)(x, out);
    }
    placed
}

fn typst_formula(f: &Formula) -> String {
    lines(f, &TYPST).0.join(" \\ ")
}

fn typst(e: &Expr, out: &mut String) {
    match &e.kind {
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::Letter(c) => out.push(*c),
        ExprKind::Symbol(entry) | ExprKind::Lone(entry) if entry.name == "*" => out.push('∗'),
        ExprKind::Symbol(entry) | ExprKind::Lone(entry) => out.push_str(&typst_symbol(entry)),
        ExprKind::Text(t) => {
            out.push('"');
            for c in t.chars() {
                if matches!(c, '"' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push('"');
        }
        ExprKind::Escape(c) => {
            out.push('\\');
            out.push(*c);
        }
        ExprKind::Juxt(items) => {
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                typst(x, out);
            }
        }
        ExprKind::Frac { num, den } => call(out, "frac", &[(None, num), (None, den)]),
        ExprKind::Scripts { base, sub, sup } => {
            let mut args = vec![(None, &**base)];
            args.extend(sub.as_deref().map(|s| (Some("b"), s)));
            args.extend(sup.as_deref().map(|s| (Some("t"), s)));
            call(out, "attach", &args);
        }
        ExprKind::Postfix { base, op } => {
            let simple = matches!(base.kind, ExprKind::Letter(_) | ExprKind::Number(_) | ExprKind::Symbol(_));
            let mark = match op {
                Postfix::Primes(n) => "'".repeat(usize::from(*n)),
                Postfix::Factorial => "!".to_owned(),
            };
            if simple {
                typst(base, out);
                out.push_str(&mark);
            } else {
                out.push_str("attach(");
                typst(base, out);
                out.push_str(", tr: ");
                out.push_str(&mark.replace('\'', "′"));
                out.push(')');
            }
        }
        ExprKind::Signed { sign, operand } => {
            out.push_str(&typst_symbol(sign.entry));
            typst(operand, out);
        }
        ExprKind::Group(inner) => typst(inner, out),
        ExprKind::Fenced { open, close, body } => {
            out.push_str("lr(\\");
            out.push(*open);
            if let Some(b) = body {
                out.push(' ');
                typst(b, out);
            }
            out.push_str(" \\");
            out.push(*close);
            out.push(')');
        }
        ExprKind::Call { entry, rows } => typst_call(entry, rows, out),
        ExprKind::Differential(arg) => {
            out.push_str("dif");
            if let Some(a) = arg {
                out.push(' ');
                typst(a, out);
            }
        }
        ExprKind::Large { op, sub, sup, body } => {
            let base = typst_symbol(op);
            if sub.is_some() || sup.is_some() {
                out.push_str("attach(");
                out.push_str(&base);
                for (key, s) in [("b", sub), ("t", sup)] {
                    if let Some(s) = s {
                        out.push_str(", ");
                        out.push_str(key);
                        out.push_str(": ");
                        typst(s, out);
                    }
                }
                out.push(')');
            } else {
                out.push_str(&base);
            }
            out.push(' ');
            typst(body, out);
        }
        ExprKind::Infix { first, rest } => {
            if let Some(f) = first {
                typst(f, out);
            }
            for (op, x) in rest {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&typst_symbol(op.entry));
                out.push(' ');
                typst(x, out);
            }
        }
        ExprKind::Error => {}
    }
}

/// `name(arg, key: arg, …)`.
fn call(out: &mut String, name: &str, args: &[(Option<&str>, &Expr)]) {
    out.push_str(name);
    out.push('(');
    for (i, (key, e)) in args.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if let Some(k) = key {
            out.push_str(k);
            out.push_str(": ");
        }
        typst(e, out);
    }
    out.push(')');
}

fn typst_call(entry: &Entry, rows: &[Vec<Expr>], out: &mut String) {
    let Class::Structure(s) = entry.class else { return };
    let cells: Vec<(Option<&str>, &Expr)> = rows.iter().flatten().map(|e| (None, e)).collect();
    let name = match s {
        Structure::Sqrt => "sqrt",
        Structure::Root => "root",
        Structure::Abs => "abs",
        Structure::Norm => "norm",
        Structure::Floor => "floor",
        Structure::Ceil => "ceil",
        Structure::Binom => "binom",
        Structure::Vec => "vec",
        Structure::Accent(c) => match c {
            '\u{302}' => "hat",
            '\u{303}' => "tilde",
            '\u{304}' => "macron",
            '\u{307}' => "dot",
            '\u{308}' => "dot.double",
            _ => "arrow",
        },
        Structure::Style(Style::Bold) => "bold",
        Structure::Style(Style::DoubleStruck) => "bb",
        Structure::Style(Style::Calligraphic) => "cal",
        Structure::Style(Style::Fraktur) => "frak",
        Structure::Mat | Structure::Cases => {
            let mat = s == Structure::Mat;
            out.push_str(if mat { "mat(" } else { "cases(" });
            for (r, row) in rows.iter().enumerate() {
                if r > 0 {
                    out.push_str(if mat { "; " } else { ", " });
                }
                for (c, cell) in row.iter().enumerate() {
                    if c > 0 {
                        out.push_str(if mat { ", " } else { " & " });
                    }
                    typst(cell, out);
                }
            }
            out.push(')');
            return;
        }
        Structure::Differential => {
            out.push_str("dif");
            for c in cells {
                out.push(' ');
                typst(c.1, out);
            }
            return;
        }
    };
    call(out, name, &cells);
}

/// A library entry as Typst math.
fn typst_symbol(e: &Entry) -> String {
    match e.class {
        Class::Limit => format!("op(\"{}\", limits: #true)", e.text),
        Class::Function => format!("op(\"{}\")", e.text),
        _ if e.text.chars().all(|c| c.is_ascii_alphabetic()) => format!("op(\"{}\")", e.text),
        // Typst would read these as argument separators, named arguments
        // or paired bars.
        Class::Separator => "\\,".to_owned(),
        _ if matches!(e.text, "|" | ":") => format!("\\{}", e.text),
        _ => e.text.to_owned(),
    }
}

/// The LaTeX for the Rin formula `src`, as MathJax and KaTeX read it, or
/// `None` when it has errors.
pub fn to_latex(src: &str, display: bool) -> Option<String> {
    let parsed = rinc::math::parse(src, mode(display));
    if !parsed.is_ok() {
        return None;
    }
    let (lines, aligned) = lines(&parsed.formula, &LATEX);
    Some(match (lines.len(), aligned) {
        (_, true) => format!("\\begin{{aligned}} {} \\end{{aligned}}", lines.join(" \\\\ ")),
        (2.., false) => format!("\\begin{{gathered}} {} \\end{{gathered}}", lines.join(" \\\\ ")),
        _ => lines.concat(),
    })
}

const LATEX: Lowering = Lowering { expr: latex, symbol: latex_symbol };

fn latex(e: &Expr, out: &mut String) {
    let braced = |e: &Expr, out: &mut String| {
        out.push('{');
        latex(e, out);
        out.push('}');
    };
    match &e.kind {
        ExprKind::Number(n) => out.push_str(n),
        ExprKind::Letter(c) => out.push(*c),
        ExprKind::Symbol(entry) | ExprKind::Lone(entry) if entry.name == "*" => out.push_str("\\ast"),
        ExprKind::Symbol(entry) | ExprKind::Lone(entry) => out.push_str(&latex_symbol(entry)),
        ExprKind::Text(t) => {
            out.push_str("\\text{");
            for c in t.chars() {
                match c {
                    '\\' => out.push_str("\\textbackslash{}"),
                    '^' | '~' => {
                        out.push('\\');
                        out.push(c);
                        out.push_str("{}");
                    }
                    '{' | '}' | '%' | '$' | '&' | '#' | '_' => {
                        out.push('\\');
                        out.push(c);
                    }
                    _ => out.push(c),
                }
            }
            out.push('}');
        }
        ExprKind::Escape(c) => out.push_str(&latex_char(*c)),
        ExprKind::Juxt(items) => {
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                latex(x, out);
            }
        }
        ExprKind::Frac { num, den } => {
            out.push_str("\\frac");
            braced(num, out);
            braced(den, out);
        }
        ExprKind::Scripts { base, sub, sup } => {
            // A command or bracket is one atom to LaTeX already.
            let atom = matches!(
                base.kind,
                ExprKind::Letter(_)
                    | ExprKind::Number(_)
                    | ExprKind::Symbol(_)
                    | ExprKind::Text(_)
                    | ExprKind::Call { .. }
                    | ExprKind::Fenced { .. }
            );
            if atom {
                latex(base, out)
            } else {
                braced(base, out)
            }
            if let Some(s) = sub {
                out.push('_');
                braced(s, out);
            }
            if let Some(s) = sup {
                out.push('^');
                braced(s, out);
            }
        }
        ExprKind::Postfix { base, op } => {
            latex(base, out);
            match op {
                Postfix::Primes(n) => out.push_str(&"'".repeat(usize::from(*n))),
                Postfix::Factorial => out.push('!'),
            }
        }
        ExprKind::Signed { sign, operand } => {
            out.push_str(&latex_symbol(sign.entry));
            latex(operand, out);
        }
        ExprKind::Group(inner) => latex(inner, out),
        ExprKind::Fenced { open, close, body } => {
            out.push_str("\\left");
            out.push_str(&latex_char(*open));
            if let Some(b) = body {
                out.push(' ');
                latex(b, out);
            }
            out.push_str(" \\right");
            out.push_str(&latex_char(*close));
        }
        ExprKind::Call { entry, rows } => latex_call(entry, rows, out),
        ExprKind::Differential(arg) => {
            out.push_str("\\mathrm{d}");
            if let Some(a) = arg {
                out.push(' ');
                latex(a, out);
            }
        }
        ExprKind::Large { op, sub, sup, body } => {
            out.push_str(&latex_symbol(op));
            if let Some(s) = sub {
                out.push('_');
                braced(s, out);
            }
            if let Some(s) = sup {
                out.push('^');
                braced(s, out);
            }
            out.push(' ');
            latex(body, out);
        }
        ExprKind::Infix { first, rest } => {
            if let Some(f) = first {
                latex(f, out);
            }
            for (op, x) in rest {
                if !out.is_empty() && op.entry.class != Class::Separator {
                    out.push(' ');
                }
                out.push_str(&latex_symbol(op.entry));
                out.push(' ');
                latex(x, out);
            }
        }
        ExprKind::Error => {}
    }
}

fn latex_call(entry: &Entry, rows: &[Vec<Expr>], out: &mut String) {
    let Class::Structure(s) = entry.class else { return };
    let one = |out: &mut String, cmd: &str| {
        out.push_str(cmd);
        for e in rows.iter().flatten() {
            out.push('{');
            latex(e, out);
            out.push('}');
        }
    };
    let fence = |out: &mut String, open: &str, close: &str| {
        out.push_str("\\left");
        out.push_str(open);
        out.push(' ');
        rows.iter().flatten().for_each(|e| latex(e, out));
        out.push_str(" \\right");
        out.push_str(close);
    };
    let env = |out: &mut String, name: &str, rows: &[Vec<&Expr>]| {
        out.push_str(&format!("\\begin{{{name}}} "));
        for (r, row) in rows.iter().enumerate() {
            if r > 0 {
                out.push_str(" \\\\ ");
            }
            for (c, cell) in row.iter().enumerate() {
                if c > 0 {
                    out.push_str(" & ");
                }
                latex(cell, out);
            }
        }
        out.push_str(&format!(" \\end{{{name}}}"));
    };
    let grid: Vec<Vec<&Expr>> = rows.iter().map(|r| r.iter().collect()).collect();
    match s {
        Structure::Sqrt => one(out, "\\sqrt"),
        Structure::Root => {
            if let [n, x] = rows.first().map(Vec::as_slice).unwrap_or_default() {
                out.push_str("\\sqrt[");
                latex(n, out);
                out.push_str("]{");
                latex(x, out);
                out.push('}');
            }
        }
        Structure::Abs => fence(out, "\\vert", "\\vert"),
        Structure::Norm => fence(out, "\\Vert", "\\Vert"),
        Structure::Floor => fence(out, "\\lfloor", "\\rfloor"),
        Structure::Ceil => fence(out, "\\lceil", "\\rceil"),
        Structure::Binom => one(out, "\\binom"),
        Structure::Vec => {
            let column: Vec<Vec<&Expr>> = rows.iter().flatten().map(|e| vec![e]).collect();
            env(out, "pmatrix", &column);
        }
        Structure::Mat => env(out, "pmatrix", &grid),
        Structure::Cases => env(out, "cases", &grid),
        Structure::Accent(c) => one(
            out,
            match c {
                '\u{302}' => "\\hat",
                '\u{303}' => "\\tilde",
                '\u{304}' => "\\bar",
                '\u{307}' => "\\dot",
                '\u{308}' => "\\ddot",
                _ => "\\vec",
            },
        ),
        Structure::Style(st) => one(
            out,
            match st {
                Style::Bold => "\\mathbf",
                Style::DoubleStruck => "\\mathbb",
                Style::Calligraphic => "\\mathcal",
                Style::Fraktur => "\\mathfrak",
            },
        ),
        Structure::Differential => {
            out.push_str("\\mathrm{d}");
            for e in rows.iter().flatten() {
                out.push(' ');
                latex(e, out);
            }
        }
    }
}

/// A character written by an escape, as LaTeX math.
fn latex_char(c: char) -> String {
    match c {
        '{' | '}' | '%' | '$' | '&' | '#' | '_' => format!("\\{c}"),
        '\\' => "\\backslash".into(),
        '|' => "\\vert".into(),
        '^' => "\\hat{}".into(),
        '~' => "\\sim".into(),
        '\'' => "\\text{'}".into(),
        _ => c.to_string(),
    }
}

/// A library entry as LaTeX. Rin's names are mostly LaTeX's; letters LaTeX
/// has no command for are written as themselves.
fn latex_symbol(e: &Entry) -> String {
    let cmd = match e.name {
        "<=" => "leq",
        ">=" => "geq",
        "!=" => "neq",
        "->" => "to",
        "<-" => "leftarrow",
        "<->" => "leftrightarrow",
        "=>" => "Rightarrow",
        "<=>" => "Leftrightarrow",
        "*" => "cdot",
        "..." => "ldots",
        "|" => "mid",
        "%" => "%",
        "infinity" => "infty",
        "epsilon" => "varepsilon",
        "varepsilon" => "epsilon",
        "phi" => "varphi",
        "varphi" => "phi",
        "not" => "neg",
        "mod" => "bmod",
        "degree" => "circ",
        "sgn" | "lcm" | "tr" => return format!("\\operatorname{{{}}}", e.name),
        "argmax" => return "\\operatorname*{arg\\,max}".into(),
        "argmin" => return "\\operatorname*{arg\\,min}".into(),
        "omicron" => return "o".into(),
        "Alpha" | "Beta" | "Epsilon" | "Zeta" | "Eta" | "Iota" | "Kappa" | "Mu" | "Nu" | "Omicron" | "Rho" | "Tau"
        | "Chi" => return format!("\\mathrm{{{}}}", e.text),
        name if name.bytes().all(|b| b.is_ascii_alphabetic()) => name,
        // The other ASCII operators mean in LaTeX what they mean in Rin.
        name => return name.to_owned(),
    };
    format!("\\{cmd}")
}

/// The formula `src` for rinpdf to typeset; set as written if it has
/// errors, or holds what rinpdf doesn't typeset yet.
pub(crate) fn to_pdf(src: &str, display: bool) -> rinpdf::doc::Formula {
    use rinpdf::doc::Formula;
    let parsed = rinc::math::parse(src, mode(display));
    let lines = &parsed.formula.lines;
    let set = match lines.as_slice() {
        _ if !parsed.is_ok() => None,
        [line] => pdf(&line.expr),
        // Lined up at their first relations if one continues another, as
        // the Typst export has them.
        _ if lines.iter().any(|l| l.continues) => {
            let parts = |l: &rinc::math::ast::Line| {
                let (mut left, mut right) = (Vec::new(), Vec::new());
                pdf_aligned(&l.expr, &mut left, &mut right)?;
                Some((rinpdf::doc::Math::Row(left), rinpdf::doc::Math::Row(right)))
            };
            lines.iter().map(parts).collect::<Option<_>>().map(rinpdf::doc::Math::Aligned)
        }
        _ => lines.iter().map(|l| pdf(&l.expr)).collect::<Option<_>>().map(rinpdf::doc::Math::Lines),
    };
    set.map_or_else(|| Formula::Written(src.split_whitespace().collect::<Vec<_>>().join(" ")), Formula::Set)
}

/// `e` as rinpdf's formula, if rinpdf typesets all of it.
fn pdf(e: &Expr) -> Option<rinpdf::doc::Math> {
    use rinpdf::doc::{Class as C, Math, Variant};
    let atom = |text: &str, class, variant| Math::Atom { text: text.to_owned(), class, variant };
    Some(match &e.kind {
        ExprKind::Number(n) => atom(n, C::Ordinary, Variant::Upright),
        ExprKind::Letter(c) => atom(&c.to_string(), C::Ordinary, Variant::Italic),
        ExprKind::Escape(c) => atom(&c.to_string(), C::Ordinary, Variant::Upright),
        ExprKind::Text(t) => Math::Text(t.clone()),
        // An operator alone, as a sign is: `*` is then the asterisk.
        ExprKind::Lone(entry) if entry.name == "*" => atom("∗", C::Ordinary, Variant::Upright),
        ExprKind::Lone(entry) => atom(entry.text, C::Ordinary, Variant::Upright),
        ExprKind::Symbol(entry) => {
            let (class, variant) = match entry.class {
                // Letters slant, as variables do; symbols have no slant.
                Class::Ordinary => (C::Ordinary, Variant::Italic),
                Class::Function | Class::Limit => (C::Operator, Variant::Upright),
                _ => (pdf_class(entry.class)?, Variant::Upright),
            };
            atom(entry.text, class, variant)
        }
        // A differential after something has a thin space before it.
        ExprKind::Juxt(items) => {
            let mut row = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 && matches!(item.kind, ExprKind::Differential(_)) {
                    row.push(Math::Space(3.0));
                }
                row.push(pdf(item)?);
            }
            Math::Row(row)
        }
        ExprKind::Differential(arg) => {
            let d = atom("d", C::Ordinary, Variant::Upright);
            match arg {
                Some(a) => Math::Row(vec![d, pdf(a)?]),
                None => d,
            }
        }
        ExprKind::Large { op, sub, sup, body } => {
            let script = |s: &Option<Box<Expr>>| match s {
                None => Some(None),
                Some(e) => pdf(e).map(|m| Some(Box::new(m))),
            };
            // Integrals' limits are beside them, as in the Typst and LaTeX
            // exports.
            let beside = matches!(op.name, "int" | "iint" | "iiint" | "oint");
            let large = Math::Large { text: op.text.to_owned(), sub: script(sub)?, sup: script(sup)?, beside };
            Math::Row(vec![large, pdf(body)?])
        }
        ExprKind::Group(inner) => pdf(inner)?,
        ExprKind::Scripts { base, sub, sup } => {
            // No script, or one rinpdf typesets.
            let script = |s: &Option<Box<Expr>>| match s {
                None => Some(None),
                Some(e) => pdf(e).map(|m| Some(Box::new(m))),
            };
            Math::Scripts { base: Box::new(pdf(base)?), sub: script(sub)?, sup: script(sup)? }
        }
        // Primes are a superscript, as they are written by hand.
        ExprKind::Postfix { base, op: Postfix::Primes(n) } => {
            let primes = match n {
                1 => "′".to_owned(),
                2 => "″".to_owned(),
                3 => "‴".to_owned(),
                n => "′".repeat(usize::from(*n)),
            };
            let sup = Some(Box::new(atom(&primes, C::Ordinary, Variant::Upright)));
            Math::Scripts { base: Box::new(pdf(base)?), sub: None, sup }
        }
        ExprKind::Postfix { base, op: Postfix::Factorial } => {
            Math::Row(vec![pdf(base)?, atom("!", C::Closing, Variant::Upright)])
        }

        ExprKind::Fenced { open, close, body } => {
            let body = match body {
                Some(b) => pdf(b)?,
                None => Math::Row(Vec::new()),
            };
            Math::Fenced { open: Some(*open), close: Some(*close), body: Box::new(body) }
        }
        ExprKind::Call { entry, rows } => {
            let Class::Structure(structure) = entry.class else { return None };
            let only = || match rows.as_slice() {
                [row] => match row.as_slice() {
                    [e] => pdf(e),
                    _ => None,
                },
                _ => None,
            };
            let fence =
                |open, close| Some(Math::Fenced { open: Some(open), close: Some(close), body: Box::new(only()?) });
            match structure {
                Structure::Abs => fence('|', '|')?,
                Structure::Norm => fence('‖', '‖')?,
                Structure::Floor => fence('⌊', '⌋')?,
                Structure::Ceil => fence('⌈', '⌉')?,
                Structure::Style(s) => {
                    let variant = match s {
                        Style::Bold => Variant::Bold,
                        Style::DoubleStruck => Variant::DoubleStruck,
                        Style::Calligraphic => Variant::Calligraphic,
                        Style::Fraktur => Variant::Fraktur,
                    };
                    restyle(only()?, variant)
                }
                Structure::Vec | Structure::Mat | Structure::Cases => {
                    let cells = |r: &Vec<Expr>| r.iter().map(pdf).collect::<Option<Vec<_>>>();
                    let mut table: Vec<Vec<Math>> = rows.iter().map(cells).collect::<Option<_>>()?;
                    if structure == Structure::Vec {
                        // A vector's entries are one row, set as a column.
                        table = table.into_iter().flatten().map(|c| vec![c]).collect();
                    }
                    let cases = structure == Structure::Cases;
                    let align = if cases { rinpdf::doc::Align::Left } else { rinpdf::doc::Align::Center };
                    let body = Box::new(Math::Table { rows: table, align });
                    let (open, close) = if cases { ('{', None) } else { ('(', Some(')')) };
                    Math::Fenced { open: Some(open), close, body }
                }
                Structure::Binom => match rows.as_slice() {
                    [row] => match row.as_slice() {
                        [n, k] => {
                            let body = Box::new(Math::Stack { top: Box::new(pdf(n)?), bottom: Box::new(pdf(k)?) });
                            Math::Fenced { open: Some('('), close: Some(')'), body }
                        }
                        _ => return None,
                    },
                    _ => return None,
                },
                Structure::Accent(accent) => Math::Accent { accent, base: Box::new(only()?) },
                Structure::Sqrt => Math::Radical { index: None, body: Box::new(only()?) },
                Structure::Root => match rows.as_slice() {
                    [row] => match row.as_slice() {
                        [n, x] => Math::Radical { index: Some(Box::new(pdf(n)?)), body: Box::new(pdf(x)?) },
                        _ => return None,
                    },
                    _ => return None,
                },
                _ => return None,
            }
        }
        ExprKind::Frac { num, den } => {
            Math::Fraction { numerator: Box::new(pdf(num)?), denominator: Box::new(pdf(den)?) }
        }
        ExprKind::Signed { sign, operand } => {
            Math::Row(vec![atom(sign.entry.text, C::Binary, Variant::Upright), pdf(operand)?])
        }
        ExprKind::Infix { first, rest } => {
            let mut row = Vec::new();
            if let Some(first) = first {
                row.push(pdf(first)?);
            }
            for (op, operand) in rest {
                row.push(atom(op.entry.text, pdf_class(op.entry.class)?, Variant::Upright));
                row.push(pdf(operand)?);
            }
            Math::Row(row)
        }
        _ => return None,
    })
}

/// `e` in two parts, `left` of its first relation and `right` from it on:
/// the relation of its outermost chain of relations, or of its first item
/// if that is a list. Whether it has one.
fn pdf_aligned(e: &Expr, left: &mut Vec<rinpdf::doc::Math>, right: &mut Vec<rinpdf::doc::Math>) -> Option<bool> {
    use rinpdf::doc::{Math, Variant};
    let ExprKind::Infix { first, rest } = &e.kind else {
        left.push(pdf(e)?);
        return Some(false);
    };
    let class = rest.first().map(|(op, _)| op.entry.class);
    let aligns = matches!(class, Some(Class::Relation | Class::Arrow));
    let mut placed = match first {
        None => false,
        Some(f) if aligns || class == Some(Class::Separator) => pdf_aligned(f, left, right)?,
        Some(f) => {
            left.push(pdf(f)?);
            false
        }
    };
    for (op, x) in rest {
        placed |= aligns;
        let side = if placed { &mut *right } else { &mut *left };
        let text = op.entry.text.to_owned();
        side.push(Math::Atom { text, class: pdf_class(op.entry.class)?, variant: Variant::Upright });
        side.push(pdf(x)?);
    }
    Some(placed)
}

/// `m` with its letters and digits in `variant`'s alphabet.
fn restyle(m: rinpdf::doc::Math, variant: rinpdf::doc::Variant) -> rinpdf::doc::Math {
    use rinpdf::doc::{Class as C, Math};
    let all = |items: Vec<Math>| items.into_iter().map(|m| restyle(m, variant)).collect();
    let boxed = |m: Box<Math>| Box::new(restyle(*m, variant));
    match m {
        Math::Atom { text, class: C::Ordinary, .. } => Math::Atom { text, class: C::Ordinary, variant },
        Math::Row(items) => Math::Row(all(items)),
        Math::Fraction { numerator, denominator } => {
            Math::Fraction { numerator: boxed(numerator), denominator: boxed(denominator) }
        }
        Math::Scripts { base, sub, sup } => {
            Math::Scripts { base: boxed(base), sub: sub.map(boxed), sup: sup.map(boxed) }
        }
        Math::Fenced { open, close, body } => Math::Fenced { open, close, body: boxed(body) },
        Math::Radical { index, body } => Math::Radical { index: index.map(boxed), body: boxed(body) },
        Math::Large { text, sub, sup, beside } => {
            Math::Large { text, sub: sub.map(boxed), sup: sup.map(boxed), beside }
        }
        Math::Accent { accent, base } => Math::Accent { accent, base: boxed(base) },
        Math::Stack { top, bottom } => Math::Stack { top: boxed(top), bottom: boxed(bottom) },
        Math::Table { rows, align } => Math::Table { rows: rows.into_iter().map(all).collect(), align },
        Math::Lines(lines) => Math::Lines(all(lines)),
        Math::Aligned(lines) => {
            Math::Aligned(lines.into_iter().map(|(a, b)| (restyle(a, variant), restyle(b, variant))).collect())
        }
        other => other,
    }
}

/// How an operator of `class` is spaced.
fn pdf_class(class: Class) -> Option<rinpdf::doc::Class> {
    use rinpdf::doc::Class as C;
    Some(match class {
        Class::Sum | Class::Product => C::Binary,
        Class::Relation | Class::Arrow => C::Relation,
        Class::Separator => C::Punctuation,
        Class::Ordinary => C::Ordinary,
        Class::Function | Class::Limit => C::Operator,
        Class::Large | Class::Structure(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(src: &str) -> String {
        to_typst(src, true).unwrap_or_else(|e| panic!("{src}: {}", first_error(&e)))
    }

    #[test]
    fn structure_is_explicit() {
        assert_eq!(t("x^2+y^2"), "attach(x, t: 2) + attach(y, t: 2)");
        assert_eq!(t("@(a+b)/2"), "frac(a + b, 2)");
        assert_eq!(t("(a+b)/2"), "frac(lr(\\( a + b \\)), 2)");
        assert_eq!(t("[0, 1)"), "lr(\\[ 0 \\, 1 \\))");
        assert_eq!(t("x_i^2"), "attach(x, b: i, t: 2)");
        assert_eq!(t("e^-x"), "attach(e, t: −x)");
        assert_eq!(t("z^*"), "attach(z, t: ∗)");
    }

    #[test]
    fn symbols_and_names() {
        assert_eq!(t("@alpha <= @infinity"), "α ≤ ∞");
        assert_eq!(t("@sin x"), "op(\"sin\") x");
        assert_eq!(t("P(A | B)"), "P lr(\\( A \\| B \\))");
        assert_eq!(t("x \"if\" x"), "x \"if\" x");
        assert_eq!(t("a\\/b"), "a \\/ b");
        assert_eq!(t("f''"), "f''");
        assert_eq!(t("a @mod n"), "a op(\"mod\") n");
    }

    #[test]
    fn large_operators_and_differentials() {
        assert_eq!(t("@sum_@(i=1)^n i"), "attach(∑, b: i = 1, t: n) i");
        assert_eq!(t("@lim_@(x->0) f"), "attach(op(\"lim\", limits: #true), b: x → 0) f");
        assert_eq!(t("@int_0^1 1/x @dx"), "attach(∫, b: 0, t: 1) frac(1, x) dif x");
        assert_eq!(t("@dy/@dx"), "frac(dif y, dif x)");
    }

    #[test]
    fn structures() {
        assert_eq!(t("@sqrt(x)"), "sqrt(x)");
        assert_eq!(t("@root(3, x)"), "root(3, x)");
        assert_eq!(t("@mat(1, 2; 3, 4)"), "mat(1, 2; 3, 4)");
        assert_eq!(t("@cases(1, \"if\" x; 0)"), "cases(1 & \"if\" x, 0)");
        assert_eq!(t("@bb(R) @bar(x)"), "bb(R) macron(x)");
    }

    #[test]
    fn continued_lines_align() {
        assert_eq!(t("a = b\n  = c"), "a & = b \\ & = c");
        assert_eq!(t("a = b\nc = d"), "a = b \\ c = d");
    }

    #[test]
    fn errors_are_returned() {
        let e = to_typst("e^-x^2", false).unwrap_err();
        assert_eq!(first_error(&e), "two superscripts on one base; write `e^@(-x^2)`");
    }

    #[test]
    fn problems_carry_document_lines() {
        let src = "# T\n\nSee $a/b/c$ and $@(x)$.\n\n$$\nx = 1\n@foo\n$$\n";
        let doc = crate::parse(src);
        let p = problems(src, &doc);
        let lines: Vec<(usize, bool)> = p.iter().map(|p| (p.line, p.error)).collect();
        assert_eq!(lines, [(3, true), (3, false), (7, true)], "{p:?}");
    }

    fn tex(src: &str) -> String {
        to_latex(src, true).unwrap_or_else(|| format!("<none: {src}>"))
    }

    #[test]
    fn rin_math_becomes_latex() {
        assert_eq!(tex("x^2 + y_1"), "x^{2} + y_{1}");
        assert_eq!(tex("e^@(i@pi) = -1"), "e^{i \\pi} = -1");
        assert_eq!(tex("@(a + b)/2"), "\\frac{a + b}{2}");
        assert_eq!(tex("@sqrt(x) + @root(3, y)"), "\\sqrt{x} + \\sqrt[3]{y}");
        assert_eq!(tex("@sum_@(i=1)^n i = @(n(n+1))/2"), "\\sum_{i = 1}^{n} i = \\frac{n \\left( n + 1 \\right)}{2}");
        assert_eq!(tex("@int_0^@infinity e^-x @dx"), "\\int_{0}^{\\infty} e^{-x} \\mathrm{d} x");
        assert_eq!(tex("@alpha <= @beta -> @gamma"), "\\alpha \\leq \\beta \\to \\gamma");
        assert_eq!(tex("@sin x + @cos(y)"), "\\sin x + \\cos \\left( y \\right)");
        assert_eq!(tex("@bb(R)^n, @bold(v), @hat(x)"), "\\mathbb{R}^{n}, \\mathbf{v}, \\hat{x}");
        assert_eq!(tex("x \"if\" x > 0"), "x \\text{if} x > 0");
        assert_eq!(tex("@abs(x) * @norm(v)"), "\\left\\vert x \\right\\vert \\cdot \\left\\Vert v \\right\\Vert");
        assert_eq!(tex("@mat(1, 2; 3, 4)"), "\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}");
        assert_eq!(tex("@cases(1, \"if\" x > 0; 0)"), "\\begin{cases} 1 & \\text{if} x > 0 \\\\ 0 \\end{cases}");
        assert_eq!(tex("a = b\n  = c"), "\\begin{aligned} a & = b \\\\ & = c \\end{aligned}");
        assert_eq!(tex("a = b\nc"), "\\begin{gathered} a = b \\\\ c \\end{gathered}");
        assert_eq!(tex("{1, 2}"), "\\left\\{ 1, 2 \\right\\}");
        assert_eq!(tex("@argmax_x f"), "\\operatorname*{arg\\,max}_{x} f");
        assert_eq!(to_latex("@foo", false), None);
    }

    #[test]
    fn formulas_lower_to_rinpdfs_structure_or_stay_as_written() {
        use rinpdf::doc::{Class as C, Formula, Math, Variant as V};
        let atom = |t: &str, c, v| Math::Atom { text: t.into(), class: c, variant: v };
        let Formula::Set(Math::Row(row)) = to_pdf("2x + @alpha = -@sin y", false) else { panic!() };
        assert_eq!(
            row,
            [
                Math::Row(vec![
                    Math::Row(vec![atom("2", C::Ordinary, V::Upright), atom("x", C::Ordinary, V::Italic)]),
                    atom("+", C::Binary, V::Upright),
                    atom("α", C::Ordinary, V::Italic),
                ]),
                atom("=", C::Relation, V::Upright),
                Math::Row(vec![
                    atom("−", C::Binary, V::Upright),
                    Math::Row(vec![atom("sin", C::Operator, V::Upright), atom("y", C::Ordinary, V::Italic)]),
                ]),
            ]
        );
        assert_eq!(to_pdf("a  +\n b ^", true), Formula::Written("a + b ^".into()), "an error");
        let Formula::Set(Math::Aligned(lines)) = to_pdf("a = b\n  = c\nd -> e", true) else { panic!() };
        let texts: Vec<(String, String)> = lines.iter().map(|(l, r)| (l.text(), r.text())).collect();
        assert_eq!(texts, [("a".into(), "=b".into()), ("".into(), "=c".into()), ("d".into(), "→e".into())]);
        let Formula::Set(Math::Lines(lines)) = to_pdf("a = b\nc = d", true) else { panic!() };
        assert_eq!(lines.len(), 2);
        let text = |src| match to_pdf(src, false) {
            Formula::Set(f) => f.text(),
            Formula::Written(w) => panic!("{w}"),
        };
        assert_eq!(text("@(a+b)/c"), "(a+b)/c");
        assert_eq!(text("x_i^2 + f'' + n!"), "x_i^2+f^″+n!");
        assert_eq!(text("f(x) = [0, 1) + @abs(@floor(y))"), "f(x)=[0,1)+|⌊y⌋|");
        assert_eq!(text("@sqrt(2) + @root(3, x+1)"), "√2+3√(x+1)");
        let Formula::Set(Math::Row(row)) = to_pdf("@bb(R)^n + @bold(v_1) + \"if x\"", false) else { panic!() };
        let scripts = |base, sub: Option<Math>, sup: Option<Math>| Math::Scripts {
            base: Box::new(base),
            sub: sub.map(Box::new),
            sup: sup.map(Box::new),
        };
        assert_eq!(
            row[0],
            scripts(atom("R", C::Ordinary, V::DoubleStruck), None, Some(atom("n", C::Ordinary, V::Italic)))
        );
        assert_eq!(row[2], scripts(atom("v", C::Ordinary, V::Bold), Some(atom("1", C::Ordinary, V::Bold)), None));
        assert_eq!(row[4], Math::Text("if x".into()));
        assert_eq!(
            text("@binom(n, k) + @vec(1, 2) + @mat(a, b; c, d) + @cases(1, x > 0; 0)"),
            "(n¦k)+(1; 2)+(a, b; c, d)+{1, x>0; 0"
        );
        assert_eq!(text("@sum_(i=1)^n i + @int_0^1 x @dx"), "∑_(i=1)^ni+∫_0^1x dx");
    }
}
