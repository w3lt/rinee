//! The tree of a Rin formula. It records structure only; how it is drawn is
//! up to each backend. Spans are byte ranges of the formula's source.

use std::fmt::Write;

use super::Span;
use super::library::{Class, Entry};

#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    pub lines: Vec<Line>,
}

/// A line of display math; inline math has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub expr: Expr,
    /// It starts with a relation or arrow, continuing the line before and
    /// lining up under its first relation.
    pub continues: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

/// An operator as written, and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub entry: &'static Entry,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Number(String),
    /// A single letter: a variable.
    Letter(char),
    /// A named symbol or function, or ASCII punctuation such as `...`.
    Symbol(&'static Entry),
    /// `"text"`, upright, as written.
    Text(String),
    /// `\x`: the character, with no meaning.
    Escape(char),
    /// An operator standing alone: a lone sign or `*` in a script, or a
    /// formula that is only an operator.
    Lone(&'static Entry),
    /// Atoms side by side, an implicit product.
    Juxt(Vec<Expr>),
    Frac {
        num: Box<Expr>,
        den: Box<Expr>,
    },
    Scripts {
        base: Box<Expr>,
        sub: Option<Box<Expr>>,
        sup: Option<Box<Expr>>,
    },
    Postfix {
        base: Box<Expr>,
        op: Postfix,
    },
    /// A sign before an operand: `-x`.
    Signed {
        sign: Op,
        operand: Box<Expr>,
    },
    /// `@(…)`: grouped, not drawn.
    Group(Box<Expr>),
    /// `(…)`, `[…]`, `{…}`, drawn; the closing bracket may differ.
    Fenced {
        open: char,
        close: char,
        body: Option<Box<Expr>>,
    },
    /// A function applied to what its `(…)` holds: `@sin(x)`, `@max(a, b)`,
    /// or `f(x)` where `f` is declared a function. The head is the function
    /// with its own primes and scripts (`@log_2`, `@sin^2`); `arg` is the
    /// bracket, a [`ExprKind::Fenced`] opened by `(`. It is one atom: a
    /// script after its `)` is on all of it.
    Apply {
        head: Box<Expr>,
        arg: Box<Expr>,
    },
    /// `@name(…)`: its rows of arguments (one row unless `;` separates more).
    Call {
        entry: &'static Entry,
        rows: Vec<Vec<Expr>>,
    },
    /// `@d(x)`, `@dx`, or `@d` alone.
    Differential(Option<Box<Expr>>),
    /// `@sum_i body`.
    Large {
        op: &'static Entry,
        sub: Option<Box<Expr>>,
        sup: Option<Box<Expr>>,
        body: Box<Expr>,
    },
    /// Operands joined by operators of one precedence row. `first` is
    /// missing only on a continued line: `= b`.
    Infix {
        first: Option<Box<Expr>>,
        rest: Vec<(Op, Expr)>,
    },
    /// What a parse error left; never in a formula without errors.
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Postfix {
    /// `'`, repeated.
    Primes(u8),
    /// `!`
    Factorial,
}

impl Formula {
    /// The structure as an S-expression, the notation of the spec's tests.
    pub fn shape(&self) -> String {
        self.shape_with(true)
    }

    /// As [`Formula::shape`]; without groups, it shows only what a group
    /// changes nothing about.
    pub(crate) fn shape_with(&self, groups: bool) -> String {
        let mut out = String::new();
        if self.lines.len() > 1 {
            out.push_str("(lines");
            for l in &self.lines {
                out.push(' ');
                l.expr.shape(groups, &mut out);
            }
            out.push(')');
        } else if let Some(l) = self.lines.first() {
            l.expr.shape(groups, &mut out);
        }
        out
    }
}

impl Expr {
    fn shape(&self, groups: bool, out: &mut String) {
        let list = |out: &mut String, head: &str, items: &[&Expr]| {
            out.push('(');
            out.push_str(head);
            for e in items {
                out.push(' ');
                e.shape(groups, out);
            }
            out.push(')');
        };
        let opt = |out: &mut String, e: &Option<Box<Expr>>| match e {
            Some(e) => {
                out.push(' ');
                e.shape(groups, out);
            }
            None => out.push_str(" _"),
        };
        match &self.kind {
            ExprKind::Number(n) => out.push_str(n),
            ExprKind::Letter(c) => out.push(*c),
            ExprKind::Symbol(e) => out.push_str(&spelled(e)),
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
            ExprKind::Lone(e) => out.push_str(&spelled(e)),
            ExprKind::Juxt(items) => {
                let mut flat = Vec::new();
                items.iter().for_each(|e| juxt_item(e, groups, &mut flat));
                list(out, "juxt", &flat);
            }
            ExprKind::Frac { num, den } => list(out, "frac", &[num, den]),
            ExprKind::Scripts { base, sub, sup } => match (sub, sup) {
                (Some(b), Some(t)) => list(out, "subsup", &[base, b, t]),
                (Some(b), None) => list(out, "sub", &[base, b]),
                (None, Some(t)) => list(out, "sup", &[base, t]),
                (None, None) => base.shape(groups, out),
            },
            ExprKind::Postfix { base, op: Postfix::Primes(n) } => list(out, &format!("prime {n}"), &[base]),
            ExprKind::Postfix { base, op: Postfix::Factorial } => list(out, "fact", &[base]),
            ExprKind::Signed { sign, operand } => list(out, &format!("sign {}", spelled(sign.entry)), &[operand]),
            ExprKind::Group(e) if groups => list(out, "group", &[e]),
            ExprKind::Group(e) => e.shape(groups, out),
            ExprKind::Fenced { open, close, body } => {
                let head = format!("fence \"{open}\" \"{close}\"");
                list(out, &head, &body.iter().map(|b| &**b).collect::<Vec<_>>());
            }
            ExprKind::Call { entry, rows } => {
                let _ = write!(out, "(call @{}", entry.name);
                if rows.len() == 1 {
                    for e in &rows[0] {
                        out.push(' ');
                        e.shape(groups, out);
                    }
                } else {
                    for row in rows {
                        out.push(' ');
                        list(out, "row", &row.iter().collect::<Vec<_>>());
                    }
                }
                out.push(')');
            }
            ExprKind::Apply { head, arg } => {
                out.push_str("(apply ");
                head.shape(groups, out);
                match &arg.kind {
                    ExprKind::Fenced { close: ')', body, .. } => {
                        if let Some(b) = body {
                            out.push(' ');
                            b.shape(groups, out);
                        }
                    }
                    _ => {
                        out.push(' ');
                        arg.shape(groups, out);
                    }
                }
                out.push(')');
            }
            ExprKind::Differential(None) => out.push_str("(d)"),
            ExprKind::Differential(Some(e)) => list(out, "d", &[e]),
            ExprKind::Large { op, sub, sup, body } => {
                let _ = write!(out, "(large @{}", op.name);
                opt(out, sub);
                opt(out, sup);
                out.push(' ');
                body.shape(groups, out);
                out.push(')');
            }
            ExprKind::Infix { first, rest } => {
                // Without groups, a group of the same row's operators joins
                // the line it sits in: `a + @(b+c)` is `a + b + c`.
                let class = rest.first().map(|(op, _)| op.entry.class);
                let mut parts = Vec::new();
                if let Some(f) = first {
                    infix_part(None, f, class, groups, &mut parts);
                }
                for (op, e) in rest {
                    infix_part(Some(op.entry), e, class, groups, &mut parts);
                }
                out.push('(');
                for (i, (op, e)) in parts.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    if let Some(op) = op {
                        out.push_str(&spelled(op));
                        out.push(' ');
                    }
                    e.shape(groups, out);
                }
                out.push(')');
            }
            ExprKind::Error => out.push_str("(error)"),
        }
    }

    /// Calls `f` on this expression and every one inside it.
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Expr)) {
        f(self);
        match &self.kind {
            ExprKind::Juxt(items) => items.iter().for_each(|e| e.walk(f)),
            ExprKind::Frac { num, den } => {
                num.walk(f);
                den.walk(f);
            }
            ExprKind::Scripts { base, sub, sup } => {
                base.walk(f);
                sub.iter().chain(sup).for_each(|e| e.walk(f));
            }
            ExprKind::Postfix { base, .. } => base.walk(f),
            ExprKind::Apply { head, arg } => {
                head.walk(f);
                arg.walk(f);
            }
            ExprKind::Signed { operand, .. } => operand.walk(f),
            ExprKind::Group(e) => e.walk(f),
            ExprKind::Fenced { body, .. } => body.iter().for_each(|e| e.walk(f)),
            ExprKind::Call { rows, .. } => rows.iter().flatten().for_each(|e| e.walk(f)),
            ExprKind::Differential(e) => e.iter().for_each(|e| e.walk(f)),
            ExprKind::Large { sub, sup, body, .. } => {
                sub.iter().chain(sup).for_each(|e| e.walk(f));
                body.walk(f);
            }
            ExprKind::Infix { first, rest } => {
                first.iter().for_each(|e| e.walk(f));
                rest.iter().for_each(|(_, e)| e.walk(f));
            }
            _ => {}
        }
    }
}

/// Adds an item of a row side by side; without groups, a grouped row is
/// spliced in.
fn juxt_item<'e>(e: &'e Expr, groups: bool, flat: &mut Vec<&'e Expr>) {
    match (&e.kind, groups) {
        (ExprKind::Group(inner), false) if matches!(inner.kind, ExprKind::Juxt(_)) => {
            let ExprKind::Juxt(more) = &inner.kind else { unreachable!() };
            flat.extend(more);
        }
        _ => flat.push(e),
    }
}

/// Adds an operand of an infix line, and the operator before it; without
/// groups, a grouped line of the same row's operators is spliced in.
fn infix_part<'e>(
    op: Option<&'static Entry>,
    e: &'e Expr,
    class: Option<Class>,
    groups: bool,
    parts: &mut Vec<(Option<&'static Entry>, &'e Expr)>,
) {
    if !groups
        && let ExprKind::Group(inner) = &e.kind
        && let ExprKind::Infix { first: Some(f), rest } = &inner.kind
        && rest.first().map(|(o, _)| o.entry.class) == class
    {
        infix_part(op, f, class, groups, parts);
        for (o, e) in rest {
            infix_part(Some(o.entry), e, class, groups, parts);
        }
    } else {
        parts.push((op, e));
    }
}

/// How a parent shows its children in the shape without groups.
#[derive(Clone, Copy)]
pub(crate) enum Shows {
    /// Each as it is.
    Plain,
    /// Side by side, with grouped rows side by side spliced in.
    Juxt,
    /// Joined by operators of a class, with grouped lines of them spliced in.
    Infix(Option<Class>),
}

/// The shape of `parts`, children with the operators before them, shown
/// as their parent shows them.
pub(crate) fn shown(how: Shows, parts: &[(Option<&'static Entry>, &Expr)]) -> String {
    let mut flat = Vec::new();
    for &(op, e) in parts {
        match how {
            Shows::Plain => flat.push((op, e)),
            Shows::Juxt => {
                let mut items = Vec::new();
                juxt_item(e, false, &mut items);
                flat.extend(items.into_iter().map(|e| (op, e)));
            }
            Shows::Infix(class) => infix_part(op, e, class, false, &mut flat),
        }
    }
    let mut out = String::new();
    for (op, e) in flat {
        if let Some(op) = op {
            out.push_str(&spelled(op));
            out.push(' ');
        }
        e.shape(false, &mut out);
        out.push(' ');
    }
    out
}

/// An entry as written: `@alpha`, `<=`.
fn spelled(e: &Entry) -> String {
    if e.name.bytes().all(|b| b.is_ascii_alphabetic()) { format!("@{}", e.name) } else { e.name.to_owned() }
}
