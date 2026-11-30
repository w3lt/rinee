//! Rin math: the formulas between `$` and `$`, or `$$` lines.
//!
//! [`parse`] turns a formula's source into a [`Formula`] tree and
//! diagnostics. The syntax, and the examples it is tested against, are in
//! `spec/math.md`. The tree records structure only; drawing it is up to a
//! backend, which lowers from it and the [`library`].

pub mod ast;
mod lexer;
pub mod library;
mod parser;

pub use ast::Formula;

use crate::{Diagnostic, Severity};

pub type Span = std::ops::Range<usize>;

/// Inline math is one line; display math may hold several.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Inline,
    Display,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub formula: Formula,
    pub diagnostics: Vec<Diagnostic>,
}

impl Parsed {
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.severity == Severity::Error)
    }

    /// Whether it parsed without errors, so its tree can be drawn.
    pub fn is_ok(&self) -> bool {
        self.errors().next().is_none()
    }
}

/// Where offset `at` of a formula is in its document, when the formula's
/// lines (which it joins with `\n`) stand at `lines` there.
pub fn in_source(lines: &[Span], at: usize) -> usize {
    let mut start = 0;
    for line in lines {
        let len = line.end - line.start;
        if at <= start + len {
            return line.start + (at - start);
        }
        start += len + 1;
    }
    lines.last().map_or(0, |l| l.end)
}

/// Parses a formula: the text between `$` and `$`, or between `$$` lines.
pub fn parse(src: &str, mode: Mode) -> Parsed {
    let mut parsed = parser::parse(src, mode);
    if parsed.is_ok() {
        let warnings = needless_groups(src, mode, &parsed.formula);
        parsed.diagnostics.extend(warnings);
    }
    parsed
}

/// `src` without the groups `parse` warns about: what a formula written by
/// a converter, which groups freely, becomes.
pub fn without_needless_groups(src: &str, mode: Mode) -> String {
    let mut src = src.to_owned();
    loop {
        let parsed = parse(&src, mode);
        let Some(d) = parsed.diagnostics.iter().find(|d| d.severity == Severity::Warning) else { return src };
        let (start, end) = (d.span.start, d.span.end);
        let inner = src[start + 2..end - 1].to_owned();
        // Keep tokens apart that the group's brackets separated: `@pi@(r)`.
        let joins = |a: Option<char>, b: Option<char>| {
            a.is_some_and(|c| c.is_ascii_alphanumeric()) && b.is_some_and(|c| c.is_ascii_alphanumeric())
        };
        let before = if joins(src[..start].chars().next_back(), inner.chars().next()) { " " } else { "" };
        let after = if joins(inner.chars().next_back(), src[end..].chars().next()) { " " } else { "" };
        src = format!("{}{before}{inner}{after}{}", &src[..start], &src[end..]);
    }
}

/// Warnings for the groups that change nothing: parsing the formula with a
/// group's brackets blanked out gives the same structure.
fn needless_groups(src: &str, mode: Mode, formula: &Formula) -> Vec<Diagnostic> {
    let mut groups = Vec::new();
    for line in &formula.lines {
        line.expr.walk(&mut |e| {
            if matches!(e.kind, ast::ExprKind::Group(_)) {
                groups.push(e.span.clone());
            }
        });
    }
    let shape = formula.shape_with(false);
    let mut out = Vec::new();
    for g in groups {
        let blanked = format!("{}  {} {}", &src[..g.start], &src[g.start + 2..g.end - 1], &src[g.end..]);
        let other = parser::parse(&blanked, mode);
        if other.is_ok() && other.formula.shape_with(false) == shape {
            let inner = src[g.start + 2..g.end - 1].trim();
            out.push(Diagnostic::warning(g, "`@(…)` changes nothing here").help(format!("write `{inner}`")));
        }
    }
    out
}
