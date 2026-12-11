//! Rin math: the formulas between `$` and `$`, or in a math block,
//! between `@math()` and `@end(math)` lines.
//!
//! [`parse`] turns a formula's source into a [`Formula`] tree and
//! diagnostics. The syntax, and the examples it is tested against, are in
//! `spec/math.md`. The tree records structure only; drawing it is up to a
//! backend, which lowers from it and the [`library`].

pub mod ast;
pub mod eval;
mod lexer;
pub mod library;
mod parser;

pub use ast::Formula;

use crate::ast::BlockKind;
use crate::block::{Body, Opener};
use crate::commands::line_command;
use crate::scope::{Out, ScopeKind};
use crate::{Diagnostic, MAX_NESTING, Severity};
use lexer::Tok;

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

/// Parses a formula: the text between `$` and `$`, or a math block's body.
/// A document's formulas declare no functions.
pub fn parse(src: &str, mode: Mode) -> Parsed {
    parse_with(src, mode, &[])
}

/// Parses a formula where the letters `functions` are declared functions,
/// so that `f(x)` applies `f`, as `@sin(x)` applies `@sin`. The grammar
/// is the same everywhere; only what is declared differs.
pub fn parse_with(src: &str, mode: Mode, functions: &[char]) -> Parsed {
    let parsed = parser::parse(src, mode, functions);
    warn(src, mode, parsed, functions)
}

/// `parsed`, the formula `src` in `mode`, with warnings for the groups
/// that change nothing, if it has no errors.
fn warn(src: &str, mode: Mode, mut parsed: Parsed, functions: &[char]) -> Parsed {
    if parsed.is_ok() {
        let warnings = needless_groups(src, mode, &parsed.formula, functions);
        parsed.diagnostics.extend(warnings);
    }
    parsed
}

/// Parses the formula at `content` of `doc`, recording its scopes: its
/// text, and its brackets, groups and structures' arguments that pair.
/// The formula's spans are offsets into its own source, `doc[content]`.
pub(crate) fn read(doc: &str, content: Span, mode: Mode, out: &mut Out) -> Parsed {
    read_with(doc, content, mode, &[], out)
}

/// [`read`], where the letters `functions` are declared functions.
pub(crate) fn read_with(doc: &str, content: Span, mode: Mode, functions: &[char], out: &mut Out) -> Parsed {
    let src = &doc[content.clone()];
    let mut diags = Vec::new();
    let mut unclosed = Vec::new();
    let toks = lexer::lex(src, &mut diags, &mut unclosed);
    record(&toks, &unclosed, content.start, out);
    warn(src, mode, parser::parse_tokens(src, &toks, mode, diags, functions), functions)
}

/// A math block's body, its lines to `@end(math)`: one display formula.
/// Its span, and the formula parsed, what is wrong with it reported. A
/// line opening another formula is reported as that: the `@end(math)`
/// above it is missing.
pub(crate) fn block_body(b: &mut Body<'_, '_>) -> (Span, Parsed) {
    let content = b.rest();
    let src = b.src();
    let formula = read(src, content.clone(), Mode::Display, b.out);
    let mut openers = Vec::new();
    let mut at = content.start;
    for line in src[content.clone()].split('\n') {
        if line_command(line).is_some_and(|c| c.name == "math") {
            let opener = at..at + "@math".len();
            let d = Diagnostic::error(opener.clone(), "a formula can't open inside another");
            b.out.report(d.help("end the formula above with `@end(math)` on a line of its own"));
            openers.push(opener);
        }
        at += line.len() + 1;
    }
    // `openers` is in source order: looked up by halves, however many.
    let is_opener = |s: &Span| openers.binary_search_by(|o| (o.start, o.end).cmp(&(s.start, s.end))).is_ok();
    for d in &formula.diagnostics {
        let span = d.span.start + content.start..d.span.end + content.start;
        if !is_opener(&span) {
            b.out.report(Diagnostic { span, ..d.clone() });
        }
    }
    (content, formula)
}

/// The math block of `src` that `opener` opens, its body `read` as
/// [`block_body`] reads it: `None` when its arguments aren't closed, so it
/// holds nothing. `@math()` takes no arguments; what it is given goes to
/// `out`.
pub(crate) fn block(src: &str, opener: Opener, read: Option<(Span, Parsed)>, out: &mut Vec<Diagnostic>) -> BlockKind {
    if let (Some(first), Some(last)) = (opener.args.first(), opener.args.last()) {
        let d = Diagnostic::error(first.span.start..last.span.end, "`@math()` takes nothing");
        out.push(d.help("write `@math()`, and the formula on the lines under it"));
    }
    let (content, formula) = read.unwrap_or_else(|| (src.len()..src.len(), parse("", Mode::Display)));
    BlockKind::MathBlock { math: src[content.clone()].to_owned(), content, label: opener.label, formula }
}

/// Records the scopes of the formula at `content` of `doc` without parsing
/// it: what an unclosed formula holds.
pub(crate) fn read_scopes(doc: &str, content: Span, out: &mut Out) {
    let mut unclosed = Vec::new();
    let toks = lexer::lex(&doc[content.clone()], &mut Vec::new(), &mut unclosed);
    record(&toks, &unclosed, content.start, out);
}

/// Records the scopes of a formula lexed as `toks`, its text left open at
/// `unclosed`, the formula at `base` of its document. Any opening bracket
/// pairs with the next closing one at its depth; one left unpaired is no
/// scope, and nor is one nested deeper than [`MAX_NESTING`].
fn record(toks: &[(Tok, Span)], unclosed: &[Span], base: usize, out: &mut Out) {
    let at = |s: &Span| s.start + base..s.end + base;
    let mut open: Vec<(ScopeKind, Span)> = Vec::new();
    for (k, (tok, span)) in toks.iter().enumerate() {
        match tok {
            Tok::Text(_) => {
                let s = at(span);
                out.scope(ScopeKind::MathText, s.start..s.start + 1, s.start + 1..s.end - 1, Some(s.end - 1..s.end));
            }
            Tok::GroupOpen => open.push((ScopeKind::MathGroup, at(span))),
            Tok::Open(c) => {
                let structure = match k.checked_sub(1).map(|p| &toks[p]) {
                    Some((Tok::Name(n), name)) if *c == '(' => library::named(n)
                        .is_some_and(|e| matches!(e.class, library::Class::Structure(_)))
                        .then(|| at(&(name.start..span.end))),
                    _ => None,
                };
                open.push(match structure {
                    Some(s) => (ScopeKind::MathArguments, s),
                    None => (ScopeKind::MathBrackets, at(span)),
                });
            }
            Tok::Close(_) => {
                if let Some((kind, o)) = open.pop()
                    && open.len() < MAX_NESTING
                {
                    let close = at(span);
                    out.scope(kind, o.clone(), o.end..close.start, Some(close));
                }
            }
            _ => {}
        }
    }
    for u in unclosed {
        let s = at(u);
        out.scope(ScopeKind::MathText, s.start..s.start + 1, s.start + 1..s.end, None);
    }
}

/// Where the inline formula whose content starts at `from` of `b` ends,
/// up to `end` (the end of its line): the `$` closing it, if one does.
/// Text in it is read whole, so a `$` there closes nothing, and text left
/// open takes the rest of the line.
pub(crate) fn inline_close(b: &[u8], from: usize, end: usize) -> Option<usize> {
    let mut j = from;
    while j < end {
        match b[j] {
            b'\\' => j += 2,
            b'$' => return Some(j),
            b'"' => {
                j += 1;
                loop {
                    match b.get(j).filter(|_| j < end)? {
                        b'\\' => j += 2,
                        b'"' => break,
                        _ => j += 1,
                    }
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    None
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
fn needless_groups(src: &str, mode: Mode, formula: &Formula, functions: &[char]) -> Vec<Diagnostic> {
    let groups = parser::needless_groups(src, mode, formula, functions);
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
    fn reparsed(src: &str, mode: Mode, formula: &Formula, functions: &[char]) -> Vec<Span> {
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
            let other = parser::parse(&blanked, mode, functions);
            other.is_ok() && other.formula.shape_with(false) == shape
        });
        groups
    }

    /// Whether the check finds what parsing again finds, in `src` and with
    /// any run of its tokens grouped, where the letters `functions` are
    /// declared functions. Returns how many formulas parsed.
    fn agrees(src: &str, mode: Mode, regroup: bool, functions: &[char]) -> usize {
        let parsed = parser::parse(src, mode, functions);
        if !parsed.is_ok() {
            return 0;
        }
        let found = parser::needless_groups(src, mode, &parsed.formula, functions);
        assert_eq!(found, reparsed(src, mode, &parsed.formula, functions), "{src:?} {mode:?} {functions:?}");
        if !regroup {
            return 1;
        }
        let toks = lexer::lex(src, &mut Vec::new(), &mut Vec::new());
        let mut n = 1;
        for (i, a) in toks.iter().enumerate() {
            for b in &toks[i..] {
                let (start, end) = (a.1.start, b.1.end);
                let regrouped = format!("{}@({}){}", &src[..start], &src[start..end], &src[end..]);
                n += agrees(&regrouped, mode, false, functions);
            }
        }
        n
    }

    /// A formula of random pieces, some in brackets of each kind.
    fn random(seed: &mut u64, depth: usize) -> String {
        const PIECES: &[&str] = &[
            "a", "x", "y", "2", "1.5", "@pi", "@infty", "\"t\"", "\\#", "...", "@dx", "@dy", "@d", "@sin", "@lim",
            "@sum", "@int", "+", "-", "*", "/", "=", "<=", "->", ",", ";", "@pm", "@cdot", "@in", "^", "_", "'", "!",
            "f", "@sum_i^n", "@lim_x", "\n= ", "\n-> ", "@max", "@log_2", "@cos^2", "f'", "(x)", "@e",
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
    fn declared_functions_apply_as_library_ones_do() {
        let shape = |src: &str, functions: &[char]| {
            let parsed = parse_with(src, Mode::Display, functions);
            assert!(parsed.is_ok(), "{src}: {:?}", parsed.diagnostics);
            parsed.formula.shape()
        };
        let f = &['f'][..];
        assert_eq!(shape("f(x)^2", f), "(sup (apply f x) 2)");
        assert_eq!(shape("f(x)^2", &[]), "(juxt f (sup (fence \"(\" \")\" x) 2))", "not declared");
        assert_eq!(shape("g(x)^2", f), "(juxt g (sup (fence \"(\" \")\" x) 2))", "not declared");
        assert_eq!(shape("f'(x)", f), "(apply (prime 1 f) x)");
        assert_eq!(shape("f_1(x)", f), "(apply (sub f 1) x)");
        assert_eq!(shape("f(x) + 1", f), "((apply f x) + 1)");
        assert_eq!(shape("f(x+1)/2", f), "(frac (apply f (x + 1)) 2)");
        assert_eq!(shape("2f(x)", f), "(juxt 2 (apply f x))");
        assert_eq!(shape("f(f(x))", f), "(apply f (apply f x))");
        assert_eq!(shape("x(x+1)", f), "(juxt x (fence \"(\" \")\" (x + 1)))", "`x` is no function");
        assert_eq!(shape("f(x) = x^2", f), "((apply f x) = (sup x 2))");
        assert_eq!(shape("f!(x)", f), "(juxt (fact f) (fence \"(\" \")\" x))", "a factorial isn't a function");
    }

    #[test]
    fn applications_nest_as_far_as_brackets_do() {
        let deep = |n: usize| format!("{}x{}", "f(".repeat(n), ")".repeat(n));
        assert!(parse_with(&deep(MAX_NESTING), Mode::Display, &['f']).is_ok());
        let parsed = parse_with(&deep(MAX_NESTING + 1), Mode::Display, &['f']);
        let errors: Vec<&str> = parsed.errors().map(|d| d.message.as_str()).collect();
        assert_eq!(errors, [format!("a formula nests at most {MAX_NESTING} deep")]);
        // Postfix operators after an application nest one deeper each.
        let primes = format!("@sin(x){}", "!".repeat(MAX_NESTING + 1));
        let parsed = parse(&primes, Mode::Display);
        assert_eq!(parsed.errors().count(), 1, "{:?}", parsed.diagnostics);
        assert!(parse(&format!("@sin(x){}", "!".repeat(MAX_NESTING - 1)), Mode::Display).is_ok());
    }

    #[test]
    fn needless_groups_are_those_parsing_again_finds() {
        let spec = include_str!("../../spec/math.md");
        let (_, cases) = spec.split_once("## Test cases").unwrap();
        let mut parsed = 0;
        for case in cases.lines().filter_map(|l| l.split_once(" ⟶ ")).map(|(src, _)| src.replace('⏎', "\n")) {
            for mode in [Mode::Inline, Mode::Display] {
                parsed += agrees(&case, mode, true, &[]);
            }
            parsed += agrees(&case, Mode::Display, true, &['f', 'g']);
        }
        assert!(parsed > 2_000, "only {parsed} formulas parsed");
        let (mut seed, mut parsed) = (0x9e37_79b9_7f4a_7c15u64, 0);
        for n in 0..20_000 {
            let src = random(&mut seed, 3);
            let functions: &[char] = if n % 2 == 0 { &[] } else { &['f'] };
            for mode in [Mode::Inline, Mode::Display] {
                parsed += agrees(&src, mode, src.len() < 24, functions);
            }
        }
        assert!(parsed > 10_000, "only {parsed} random formulas parsed");
    }
}
