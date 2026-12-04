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

/// A formula on its own, with the source it was parsed from and how: what
/// a formula's frame carries (design §15), its spans offsets into
/// `source`. Rin's validation checks them against it, as it does a
/// formula's in an analysis.
#[derive(Clone, Debug, PartialEq)]
pub struct Standalone {
    pub source: std::sync::Arc<str>,
    pub mode: Mode,
    pub parsed: Parsed,
}

impl Standalone {
    /// `source` parsed in `mode`.
    pub fn parse(source: &str, mode: Mode) -> Standalone {
        Standalone { source: source.into(), mode, parsed: parse(source, mode) }
    }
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

/// Warnings for the groups that change nothing: the formula parses the
/// same without a group's brackets.
fn needless_groups(src: &str, mode: Mode, formula: &Formula) -> Vec<Diagnostic> {
    let groups = parser::needless_groups(src, mode, formula);
    groups
        .into_iter()
        .map(|g| {
            let inner = src[g.start + 2..g.end - 1].trim();
            Diagnostic::warning(g, "`@(…)` changes nothing here").help(format!("write `{inner}`"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check as it was: each group's brackets blanked out, the formula
    /// parsed again.
    fn reparsed(src: &str, mode: Mode, formula: &Formula) -> Vec<Span> {
        let mut groups = Vec::new();
        for line in &formula.lines {
            line.expr.walk(&mut |e| {
                if matches!(e.kind, ast::ExprKind::Group(_)) {
                    groups.push(e.span.clone());
                }
            });
        }
        let shape = formula.shape_with(false);
        groups.retain(|g| {
            let blanked = format!("{}  {} {}", &src[..g.start], &src[g.start + 2..g.end - 1], &src[g.end..]);
            let other = parser::parse(&blanked, mode);
            other.is_ok() && other.formula.shape_with(false) == shape
        });
        groups
    }

    /// Whether the check finds what parsing again finds, in `src` and with
    /// any run of its tokens grouped. Returns how many formulas parsed.
    fn agrees(src: &str, mode: Mode, regroup: bool) -> usize {
        let parsed = parser::parse(src, mode);
        if !parsed.is_ok() {
            return 0;
        }
        let found = parser::needless_groups(src, mode, &parsed.formula);
        assert_eq!(found, reparsed(src, mode, &parsed.formula), "{src:?} {mode:?}");
        if !regroup {
            return 1;
        }
        let toks = lexer::lex(src, &mut Vec::new());
        let mut n = 1;
        for (i, a) in toks.iter().enumerate() {
            for b in &toks[i..] {
                let (start, end) = (a.1.start, b.1.end);
                n += agrees(&format!("{}@({}){}", &src[..start], &src[start..end], &src[end..]), mode, false);
            }
        }
        n
    }

    /// A formula of random pieces, some in brackets of each kind.
    fn random(seed: &mut u64, depth: usize) -> String {
        const PIECES: &[&str] = &[
            "a", "x", "y", "2", "1.5", "@pi", "@infty", "\"t\"", "\\#", "...", "@dx", "@dy", "@d", "@sin", "@lim",
            "@sum", "@int", "+", "-", "*", "/", "=", "<=", "->", ",", ";", "@pm", "@cdot", "@in", "^", "_", "'", "!",
            "f", "@sum_i^n", "@lim_x", "\n= ", "\n-> ", "@max",
        ];
        const BRACKETS: &[(&str, &str)] = &[
            ("@(", ")"),
            ("@(", ")"),
            ("@(", ")"),
            ("(", ")"),
            ("[", "]"),
            ("@sqrt(", ")"),
            ("@d(", ")"),
            ("@root(2, ", ")"),
            ("@mat(a, ", "; b, c)"),
            ("x^@(", ")"),
            ("@(", ")_2"),
            ("@(", ")'"),
            ("@sum_@(", ")"),
            ("@lim(", ")"),
            ("@cases(", ", a)"),
            ("@vec(", ")"),
        ];
        let mut out = String::new();
        for _ in 0..1 + below(seed, 5) {
            out.push_str(["", "", " ", " ", "\n"][below(seed, 5)]);
            if depth > 0 && below(seed, 3) == 0 {
                let (open, close) = BRACKETS[below(seed, BRACKETS.len())];
                let inner = random(seed, depth - 1);
                out.push_str(&format!("{open}{inner}{close}"));
            } else {
                out.push_str(PIECES[below(seed, PIECES.len())]);
            }
        }
        out
    }

    /// A number below `n`, from a xorshift generator.
    fn below(seed: &mut u64, n: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % n as u64) as usize
    }

    #[test]
    fn needless_groups_are_those_parsing_again_finds() {
        let spec = include_str!("../../spec/math.md");
        let (_, cases) = spec.split_once("## Test cases").unwrap();
        let mut parsed = 0;
        for case in cases.lines().filter_map(|l| l.split_once(" ⟶ ")).map(|(src, _)| src.replace('⏎', "\n")) {
            for mode in [Mode::Inline, Mode::Display] {
                parsed += agrees(&case, mode, true);
            }
        }
        assert!(parsed > 2_000, "only {parsed} formulas parsed");
        let (mut seed, mut parsed) = (0x9e37_79b9_7f4a_7c15u64, 0);
        for _ in 0..20_000 {
            let src = random(&mut seed, 3);
            for mode in [Mode::Inline, Mode::Display] {
                parsed += agrees(&src, mode, src.len() < 24);
            }
        }
        assert!(parsed > 10_000, "only {parsed} random formulas parsed");
    }
}
