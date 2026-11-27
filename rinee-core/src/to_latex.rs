//! Typst math as LaTeX, for exports read by LaTeX-minded tools (GitHub's
//! Markdown). Only what it knows: anything else leaves the formula as is.

use std::collections::HashMap;
use std::sync::OnceLock;

/// `math` in LaTeX, or `None` when it uses something not converted.
pub fn to_latex(math: &str) -> Option<String> {
    let mut p = Parser { toks: tokens(math)?, pos: 0, aligned: false };
    let out = p.seq(&[])?;
    if p.pos < p.toks.len() {
        return None;
    }
    let out = out.trim().to_owned();
    // Lines or alignment points need an environment.
    Some(if p.aligned { format!("\\begin{{aligned}} {out} \\end{{aligned}}") } else { out })
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// A number, a single letter, a symbol name or shorthand: an atom.
    Word(String),
    Str(String),
    Open(char),
    Close(char),
    Comma,
    Semi,
    Caret,
    Under,
    Slash,
    Amp,
    Break,
    /// Whether there was space before the next token.
    Space,
}

/// Typst's shorthands, longest first.
const SHORTHANDS: &[&str] =
    &["<==>", "|->", "<=>", "==>", "<==", "...", "->", "<-", "=>", "<=", ">=", "!=", ":=", "<<", ">>", "=="];

fn tokens(s: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            if out.last() != Some(&Tok::Space) {
                out.push(Tok::Space);
            }
            i += 1;
            continue;
        }
        let rest: String = cs[i..cs.len().min(i + 4)].iter().collect();
        if let Some(sh) = SHORTHANDS.iter().find(|sh| rest.starts_with(**sh)) {
            out.push(Tok::Word((*sh).to_owned()));
            i += sh.chars().count();
            continue;
        }
        match c {
            '"' => {
                let end = cs[i + 1..].iter().position(|&c| c == '"')? + i + 1;
                out.push(Tok::Str(cs[i + 1..end].iter().collect()));
                i = end + 1;
                continue;
            }
            '\\' => match cs.get(i + 1) {
                Some(n) if !n.is_whitespace() => {
                    out.push(Tok::Word(n.to_string()));
                    i += 2;
                    continue;
                }
                _ => out.push(Tok::Break),
            },
            '(' | '[' | '{' => out.push(Tok::Open(c)),
            ')' | ']' | '}' => out.push(Tok::Close(c)),
            ',' => out.push(Tok::Comma),
            ';' => out.push(Tok::Semi),
            '^' => out.push(Tok::Caret),
            '_' => out.push(Tok::Under),
            '/' => out.push(Tok::Slash),
            '&' => out.push(Tok::Amp),
            c if c.is_ascii_digit() => {
                let mut j = i;
                while j < cs.len()
                    && (cs[j].is_ascii_digit() || (cs[j] == '.' && cs.get(j + 1).is_some_and(char::is_ascii_digit)))
                {
                    j += 1;
                }
                out.push(Tok::Word(cs[i..j].iter().collect()));
                i = j;
                continue;
            }
            c if c.is_alphabetic() => {
                // A name: letters, with `.` joining a symbol's variants.
                let mut j = i;
                while j < cs.len()
                    && (cs[j].is_alphabetic() || (cs[j] == '.' && cs.get(j + 1).is_some_and(|c| c.is_alphabetic())))
                {
                    j += 1;
                }
                out.push(Tok::Word(cs[i..j].iter().collect()));
                i = j;
                continue;
            }
            '#' | '$' => return None,
            c => out.push(Tok::Word(c.to_string())),
        }
        i += 1;
    }
    Some(out)
}

/// LaTeX for a Typst symbol name or shorthand.
fn symbol(name: &str) -> Option<String> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let mut m = HashMap::new();
        for (tex, typ) in crate::latex::SYMBOLS {
            m.entry(*typ).or_insert(*tex);
        }
        m
    });
    const OPERATORS: &[&str] = &[
        "sin", "cos", "tan", "cot", "sec", "csc", "sinh", "cosh", "tanh", "arcsin", "arccos", "arctan", "log", "ln",
        "lg", "exp", "lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "gcd", "arg", "deg", "dim", "ker",
        "hom", "Pr", "mod",
    ];
    if OPERATORS.contains(&name) {
        return Some(format!("\\{name}"));
    }
    let tex = match name {
        "dif" => "\\mathrm{d}",
        "<==>" => "\\iff",
        "==>" => "\\implies",
        "<==" => "\\impliedby",
        "|->" => "\\mapsto",
        ":=" => "\\coloneqq",
        "==" => "\\equiv",
        "*" => "\\ast",
        "'" => "'",
        n if n.chars().count() == 1 => return Some(escape_char(n)),
        n if n.chars().all(|c| c.is_ascii_digit() || c == '.') => return Some(n.to_owned()),
        n => match map.get(n) {
            Some(tex) if tex.chars().all(char::is_alphabetic) => return Some(format!("\\{tex}")),
            Some(tex) => tex,
            None => return None,
        },
    };
    Some(tex.to_owned())
}

fn escape_char(c: &str) -> String {
    match c {
        "{" | "}" | "%" | "_" | "&" | "#" => format!("\\{c}"),
        "|" => "\\vert".to_owned(),
        c => c.to_owned(),
    }
}

/// Whether `name(…)` calls a function this converts (else the parentheses
/// just group, as after `sin`).
fn is_function(name: &str) -> bool {
    const FUNCTIONS: &[&str] =
        &["frac", "binom", "sqrt", "root", "abs", "norm", "floor", "ceil", "lr", "op", "vec", "mat", "cases"];
    FUNCTIONS.contains(&name) || wrapper(name).is_some()
}

/// One-argument functions and their LaTeX commands.
fn wrapper(name: &str) -> Option<&'static str> {
    if name == "upright" {
        return Some("mathrm");
    }
    crate::latex::WRAPPERS.iter().find(|(_, typ)| *typ == name).map(|(tex, _)| *tex)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    /// Whether the formula has lines or alignment points of its own.
    aligned: bool,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn skip_space(&mut self) {
        while self.peek() == Some(&Tok::Space) {
            self.pos += 1;
        }
    }

    /// Items up to one of `stops` (not taken) or the end.
    fn seq(&mut self, stops: &[Tok]) -> Option<String> {
        let mut out = String::new();
        while let Some(t) = self.peek() {
            if stops.contains(t) {
                break;
            }
            match t {
                Tok::Space => {
                    self.pos += 1;
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                Tok::Amp => {
                    self.pos += 1;
                    self.aligned |= stops.is_empty();
                    out.push('&');
                }
                Tok::Break => {
                    self.pos += 1;
                    self.aligned |= stops.is_empty();
                    out.truncate(out.trim_end().len());
                    out.push_str(" \\\\ ");
                }
                // Outside a call's arguments, punctuation.
                Tok::Comma | Tok::Semi => {
                    let c = if *t == Tok::Comma { ',' } else { ';' };
                    self.pos += 1;
                    out.push(c);
                }
                Tok::Close(_) => return None,
                _ => {
                    let num = self.scripted()?;
                    self.skip_space_if(Tok::Slash);
                    if self.peek() == Some(&Tok::Slash) {
                        self.pos += 1;
                        self.skip_space();
                        let den = self.scripted()?;
                        push(&mut out, &format!("\\frac{{{}}}{{{}}}", strip(&num), strip(&den)));
                    } else {
                        push(&mut out, &num);
                    }
                }
            }
        }
        Some(out.trim_end().to_owned())
    }

    /// Skips spaces when what follows them is `t`.
    fn skip_space_if(&mut self, t: Tok) {
        let mut j = self.pos;
        while self.toks.get(j) == Some(&Tok::Space) {
            j += 1;
        }
        if self.toks.get(j) == Some(&t) {
            self.pos = j;
        }
    }

    /// An atom with its sub- and superscripts.
    fn scripted(&mut self) -> Option<String> {
        let mut out = self.atom()?;
        while let Some(t @ (Tok::Caret | Tok::Under)) = self.peek().cloned() {
            self.pos += 1;
            let script = self.atom()?;
            let sign = if t == Tok::Caret { '^' } else { '_' };
            out = format!("{out}{sign}{{{}}}", strip(&script));
        }
        Some(out)
    }

    fn atom(&mut self) -> Option<String> {
        let t = self.peek()?.clone();
        self.pos += 1;
        match t {
            Tok::Str(s) => {
                // Typst spaces words as written around them; LaTeX's \text
                // only inside.
                let space = |t: Option<&Tok>| if t == Some(&Tok::Space) { " " } else { "" };
                let (before, after) = (space(self.toks.get(self.pos.wrapping_sub(2))), space(self.peek()));
                Some(format!("\\text{{{before}{s}{after}}}"))
            }
            Tok::Open(o) => {
                let close = match o {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                };
                let inner = self.seq(&[Tok::Close(close)])?;
                (self.peek() == Some(&Tok::Close(close))).then_some(())?;
                self.pos += 1;
                Some(match o {
                    '{' => format!("\\{{{inner}\\}}"),
                    _ => format!("{o}{inner}{close}"),
                })
            }
            Tok::Word(w) if self.peek() == Some(&Tok::Open('(')) && is_function(&w) => self.call(&w),
            Tok::Word(w) => symbol(&w),
            _ => None,
        }
    }

    /// A function call's arguments: rows of comma-separated items.
    fn args(&mut self) -> Option<Vec<Vec<String>>> {
        self.pos += 1; // (
        let mut rows = vec![Vec::new()];
        loop {
            self.skip_space();
            let arg = self.seq(&[Tok::Comma, Tok::Semi, Tok::Close(')')])?;
            let row = rows.last_mut()?;
            row.push(arg);
            match self.peek()? {
                Tok::Comma => self.pos += 1,
                Tok::Semi => {
                    self.pos += 1;
                    rows.push(Vec::new());
                }
                Tok::Close(')') => {
                    self.pos += 1;
                    break;
                }
                _ => return None,
            }
        }
        // A trailing comma leaves an empty last item.
        for row in &mut rows {
            if row.len() > 1 && row.last().is_some_and(String::is_empty) {
                row.pop();
            }
        }
        // Named arguments (`delim: "["`) aren't converted.
        rows.iter().flatten().all(|a| !a.contains(':')).then_some(rows)
    }

    fn call(&mut self, name: &str) -> Option<String> {
        let rows = self.args()?;
        let one = |rows: &[Vec<String>]| (rows.len() == 1 && rows[0].len() == 1).then(|| rows[0][0].clone());
        let two = |rows: &[Vec<String>]| {
            (rows.len() == 1 && rows[0].len() == 2).then(|| (rows[0][0].clone(), rows[0][1].clone()))
        };
        let env = |env: &str, rows: &[Vec<String>]| {
            let body: Vec<String> = rows.iter().map(|r| r.join(" & ")).collect();
            format!("\\begin{{{env}}} {} \\end{{{env}}}", body.join(" \\\\ "))
        };
        Some(match name {
            "frac" => {
                let (a, b) = two(&rows)?;
                format!("\\frac{{{a}}}{{{b}}}")
            }
            "binom" => {
                let (a, b) = two(&rows)?;
                format!("\\binom{{{a}}}{{{b}}}")
            }
            "sqrt" => format!("\\sqrt{{{}}}", one(&rows)?),
            "root" => {
                let (n, x) = two(&rows)?;
                format!("\\sqrt[{n}]{{{x}}}")
            }
            "abs" => format!("\\left\\vert {}\\right\\vert", one(&rows)?),
            "norm" => format!("\\left\\Vert {}\\right\\Vert", one(&rows)?),
            "floor" => format!("\\left\\lfloor {}\\right\\rfloor", one(&rows)?),
            "ceil" => format!("\\left\\lceil {}\\right\\rceil", one(&rows)?),
            "lr" => one(&rows)?,
            "op" => format!("\\operatorname{{{}}}", one(&rows)?.strip_prefix("\\text{")?.strip_suffix('}')?),
            "vec" => env("pmatrix", &rows[0].iter().map(|a| vec![a.clone()]).collect::<Vec<_>>()),
            "mat" => env("pmatrix", &rows),
            "cases" => env("cases", &rows[0].iter().map(|a| vec![a.clone()]).collect::<Vec<_>>()),
            w => format!("\\{}{{{}}}", wrapper(w)?, one(&rows)?),
        })
    }
}

/// Appends `atom`, spaced from a command name it would run into.
fn push(out: &mut String, atom: &str) {
    let ends_in_command = out
        .rsplit('\\')
        .next()
        .is_some_and(|tail| out.contains('\\') && !tail.is_empty() && tail.chars().all(char::is_alphabetic));
    if ends_in_command && atom.starts_with(|c: char| c.is_alphanumeric()) {
        out.push(' ');
    }
    out.push_str(atom);
}

/// A group's parentheses dropped, as Typst drops them for a script or a
/// fraction's part.
fn strip(s: &str) -> &str {
    match s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        Some(inner) if balanced(inner) => inner,
        _ => s,
    }
}

fn balanced(s: &str) -> bool {
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(s: &str) -> String {
        to_latex(s).unwrap_or_else(|| format!("<none: {s}>"))
    }

    #[test]
    fn typst_math_becomes_latex() {
        assert_eq!(tex("x^2 + y_1"), "x^{2} + y_{1}");
        assert_eq!(tex("e^(i pi) = -1"), "e^{i \\pi} = -1");
        assert_eq!(tex("(a + b)/2"), "\\frac{a + b}{2}");
        assert_eq!(tex("a/b c"), "\\frac{a}{b} c");
        assert_eq!(tex("frac(1, n+1)"), "\\frac{1}{n+1}");
        assert_eq!(tex("sqrt(x) + root(3, y)"), "\\sqrt{x} + \\sqrt[3]{y}");
        assert_eq!(tex("sum_(i=1)^n i = (n(n+1))/2"), "\\sum_{i=1}^{n} i = \\frac{n(n+1)}{2}");
        assert_eq!(tex("integral_0^infinity e^(-x) dif x"), "\\int_{0}^{\\infty} e^{-x} \\mathrm{d} x");
        assert_eq!(tex("alpha <= beta -> gamma"), "\\alpha \\leq \\beta \\to \\gamma");
        assert_eq!(tex("sin x + cos(y)"), "\\sin x + \\cos(y)");
        assert_eq!(tex("bb(R)^n, bold(v), hat(x)"), "\\mathbb{R}^{n}, \\mathbf{v}, \\hat{x}");
        assert_eq!(tex("x \"if\" x > 0"), "x \\text{ if } x > 0");
        assert_eq!(tex("5\"m\""), "5\\text{m}");
        assert_eq!(
            tex("abs(x) dot.op norm(v) + |y|"),
            "\\left\\vert x\\right\\vert \\cdot \\left\\Vert v\\right\\Vert + \\vert y\\vert"
        );
        assert_eq!(tex("mat(1, 2; 3, 4)"), "\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}");
        assert_eq!(
            tex("f(x) = cases(1 \"if\" x > 0, 0)"),
            "f(x) = \\begin{cases} 1 \\text{ if } x > 0 \\\\ 0 \\end{cases}"
        );
        assert_eq!(tex("a &= b \\ &= c"), "\\begin{aligned} a &= b \\\\ &= c \\end{aligned}");
        assert_eq!(tex("{1, 2}"), "\\{1, 2\\}");
    }

    #[test]
    fn what_it_doesnt_know_is_left_alone() {
        assert_eq!(to_latex("frobnicate(x)"), None);
        assert_eq!(to_latex("xyz"), None);
        assert_eq!(to_latex("mat(delim: \"[\", 1, 2)"), None);
        assert_eq!(to_latex("#let x = 1"), None);
        assert_eq!(to_latex("(a"), None);
    }
}
