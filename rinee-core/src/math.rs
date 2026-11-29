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

fn mode(display: bool) -> Mode {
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

fn typst_formula(f: &Formula) -> String {
    let aligned = f.lines.iter().any(|l| l.continues);
    let lines: Vec<String> = f
        .lines
        .iter()
        .map(|l| {
            let mut out = String::new();
            if aligned {
                typst_aligned(&l.expr, &mut out);
            } else {
                typst(&l.expr, &mut out);
            }
            out
        })
        .collect();
    lines.join(" \\ ")
}

/// A line with `&` before its first relation; whether it placed one.
fn typst_aligned(e: &Expr, out: &mut String) -> bool {
    let ExprKind::Infix { first, rest } = &e.kind else {
        typst(e, out);
        return false;
    };
    let class = rest.first().map(|(op, _)| op.entry.class);
    let aligns = matches!(class, Some(Class::Relation | Class::Arrow));
    let mut placed = match first {
        None => false,
        Some(f) if aligns || class == Some(Class::Separator) => typst_aligned(f, out),
        Some(f) => {
            typst(f, out);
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
        out.push_str(&typst_symbol(op.entry));
        out.push(' ');
        typst(x, out);
    }
    placed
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
}
