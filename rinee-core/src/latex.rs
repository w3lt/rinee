//! LaTeX math to Rin math, for formulas pasted from elsewhere or written
//! before Rin: `\frac{a}{b}` becomes `a/b`, `x^{2n}` becomes `x^@(2n)`,
//! `\alpha` becomes `@alpha`. It groups freely, then drops the groups Rin
//! doesn't need.

use rinc::math::library::{self, Class};

/// Whether `math` is written in LaTeX rather than Rin: it has a command
/// (`\alpha`) or a braced script (`x^{2}`).
pub fn looks_like_latex(math: &str) -> bool {
    math.as_bytes()
        .windows(2)
        .any(|w| (w[0] == b'\\' && w[1].is_ascii_alphabetic()) || (matches!(w[0], b'^' | b'_') && w[1] == b'{'))
}

/// The Rin math for LaTeX `math`, or why it can't be converted: the
/// commands Rin has nothing for, or the error in what it became.
pub fn to_rin(math: &str, display: bool) -> Result<String, Vec<String>> {
    let mut c = Conv { toks: tokens(math), pos: 0, unknown: Vec::new(), display };
    let body = c.seq(&Stop::End, false);
    let out = c.lines(&body);
    if !c.unknown.is_empty() {
        let mut problems: Vec<String> = Vec::new();
        for cmd in c.unknown {
            let p = format!("{cmd} has no Rin math");
            if !problems.contains(&p) {
                problems.push(p);
            }
        }
        return Err(problems);
    }
    let mode = crate::math::mode(display);
    match rinc::math::parse(&out, mode).errors().next() {
        Some(e) => Err(vec![e.message.clone()]),
        None => Ok(rinc::math::without_needless_groups(&out, mode)),
    }
}

/// LaTeX commands Rin writes otherwise. The others Rin's library names
/// alike: `\alpha` is `@alpha`.
pub const ALIASES: &[(&str, &str)] = &[
    // LaTeX's \epsilon and \phi are the alternate forms.
    ("epsilon", "@varepsilon"),
    ("varepsilon", "@epsilon"),
    ("phi", "@varphi"),
    ("varphi", "@phi"),
    ("le", "<="),
    ("leq", "<="),
    ("ge", ">="),
    ("geq", ">="),
    ("ne", "!="),
    ("neq", "!="),
    ("to", "->"),
    ("rightarrow", "->"),
    ("leftarrow", "<-"),
    ("gets", "<-"),
    ("Rightarrow", "=>"),
    ("implies", "=>"),
    ("leftrightarrow", "<->"),
    ("Leftrightarrow", "<=>"),
    ("iff", "<=>"),
    ("cdot", "*"),
    ("ldots", "..."),
    ("dots", "..."),
    ("mid", "|"),
    ("vert", "|"),
    ("rvert", "|"),
    ("colon", ":"),
    ("prime", "'"),
    ("infty", "@infinity"),
    ("varnothing", "@emptyset"),
    ("neg", "@not"),
    ("lnot", "@not"),
    ("land", "@wedge"),
    ("lor", "@vee"),
    ("bmod", "@mod"),
    ("lbrack", "["),
    ("rbrack", "]"),
    ("lbrace", "{"),
    ("rbrace", "}"),
    ("{", "{"),
    ("}", "}"),
    ("rVert", "\\|\\|"),
];

/// Commands taking one argument, and the Rin name they become.
pub const WRAPPERS: &[(&str, &str)] = &[
    ("mathbb", "bb"),
    ("mathbf", "bold"),
    ("boldsymbol", "bold"),
    ("bm", "bold"),
    ("mathcal", "cal"),
    ("mathscr", "cal"),
    ("mathfrak", "frak"),
    ("hat", "hat"),
    ("widehat", "hat"),
    ("tilde", "tilde"),
    ("widetilde", "tilde"),
    ("bar", "bar"),
    ("overline", "bar"),
    ("vec", "arrow"),
    ("overrightarrow", "arrow"),
    ("dot", "dot"),
    ("ddot", "ddot"),
    ("abs", "abs"),
    ("norm", "norm"),
];

/// Commands that only change sizes, spacing or numbering, which Rin leaves
/// to the typesetting.
const IGNORED: &[&str] = &[
    "displaystyle",
    "textstyle",
    "scriptstyle",
    "limits",
    "nolimits",
    "nonumber",
    "notag",
    "big",
    "Big",
    "bigg",
    "Bigg",
    "bigl",
    "bigr",
    "Bigl",
    "Bigr",
    "biggl",
    "biggr",
    "Biggl",
    "Biggr",
    "middle",
    "quad",
    "qquad",
    ",",
    ":",
    ">",
    ";",
    " ",
    "!",
    "/",
];

/// Where `&` and `\\` stood, until an environment lays out its cells.
const CELL: char = '\u{1}';
const ROW: char = '\u{2}';

/// The Rin for a LaTeX command that is a symbol.
fn symbol(name: &str) -> Option<String> {
    if let Some((_, r)) = ALIASES.iter().find(|(l, _)| *l == name) {
        return Some((*r).to_owned());
    }
    // LaTeX's `\not` negates what follows; Rin's `@not` is ¬.
    let e = library::named(name).filter(|e| !matches!(e.class, Class::Structure(_)) && name != "not")?;
    Some(format!("@{}", e.name))
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Cmd(String),
    Open,
    Close,
    Char(char),
    Space,
}

fn tokens(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek().copied() {
                Some(n) if n.is_ascii_alphabetic() => {
                    let mut name = String::new();
                    while let Some(&n) = chars.peek().filter(|n| n.is_ascii_alphabetic()) {
                        name.push(n);
                        chars.next();
                    }
                    out.push(Tok::Cmd(name));
                }
                Some(n) => {
                    chars.next();
                    out.push(Tok::Cmd(n.to_string()));
                }
                None => {}
            },
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '%' => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {
                if out.last() != Some(&Tok::Space) {
                    out.push(Tok::Space);
                }
            }
            c => out.push(Tok::Char(c)),
        }
    }
    out
}

enum Stop {
    End,
    /// This token, taken.
    Tok(Tok),
    Env(String),
    /// `\right`, left for the caller.
    Right,
}

struct Conv {
    toks: Vec<Tok>,
    pos: usize,
    unknown: Vec<String>,
    display: bool,
}

impl Conv {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(&Tok::Space) {
            self.pos += 1;
        }
    }

    /// Converts up to `stop`. In `args`, commas and semicolons are
    /// characters, not the separators of the Rin call the result goes into.
    fn seq(&mut self, stop: &Stop, args: bool) -> String {
        let mut out = String::new();
        while let Some(t) = self.peek().cloned() {
            match (stop, &t) {
                (Stop::Tok(s), t) if s == t => {
                    self.pos += 1;
                    break;
                }
                (Stop::Right, Tok::Cmd(n)) if n == "right" => break,
                (Stop::Env(name), Tok::Cmd(n)) if n == "end" => {
                    self.pos += 1;
                    let end = self.raw_group();
                    if &end == name {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            match t {
                Tok::Space => {
                    self.pos += 1;
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                Tok::Char(c @ ('^' | '_')) => {
                    self.pos += 1;
                    out.truncate(out.trim_end().len());
                    self.skip_spaces();
                    if c == '^' && matches!(self.peek(), Some(Tok::Cmd(n)) if n == "prime") {
                        self.pos += 1;
                        out.push('\'');
                        continue;
                    }
                    let script = tidy(&self.atom(false));
                    if !script.is_empty() {
                        out.push(c);
                        out.push_str(&format!("@({script})"));
                    }
                }
                Tok::Char('&') => {
                    self.pos += 1;
                    out.push(CELL);
                }
                Tok::Cmd(n) if n == "\\" => {
                    self.pos += 1;
                    out.push(ROW);
                }
                Tok::Char(c) if c.is_ascii_digit() => {
                    // A number is one atom: `12.5`, not `1 2 . 5`.
                    let mut num = String::new();
                    while let Some(Tok::Char(d)) = self.peek().cloned() {
                        let next_digit =
                            matches!(self.toks.get(self.pos + 1), Some(Tok::Char(n)) if n.is_ascii_digit());
                        if d.is_ascii_digit() || (d == '.' && next_digit && !num.is_empty()) {
                            num.push(d);
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    push(&mut out, &num);
                }
                _ => {
                    let atom = self.atom(args);
                    push(&mut out, &atom);
                }
            }
        }
        out
    }

    /// One unit: a group, a command with its arguments, or a character.
    fn atom(&mut self, args: bool) -> String {
        match self.next() {
            Some(Tok::Open) => group(&tidy(&self.seq(&Stop::Tok(Tok::Close), args))),
            Some(Tok::Char('|')) => self.pair(Tok::Char('|'), "abs", args).unwrap_or_else(|| "|".into()),
            Some(Tok::Char(c)) => char_atom(c, args),
            Some(Tok::Cmd(name)) => self.command(&name, args),
            Some(Tok::Space) => self.atom(args),
            Some(Tok::Close) | None => String::new(),
        }
    }

    /// The argument of a command.
    fn arg(&mut self) -> String {
        self.skip_spaces();
        tidy(&self.atom(true))
    }

    /// `@name(…)` up to `close`, when `close` comes before the group ends:
    /// `|x|` is `@abs(x)`, while `P(A | B)` has a bar.
    fn pair(&mut self, close: Tok, name: &str, args: bool) -> Option<String> {
        let (mut depth, mut seen) = (0usize, false);
        for t in &self.toks[self.pos..] {
            match t {
                Tok::Space => continue,
                t if depth == 0 && *t == close => break,
                Tok::Open | Tok::Char('(' | '[') => depth += 1,
                Tok::Close | Tok::Char(')' | ']') if depth == 0 => return None,
                Tok::Close | Tok::Char(')' | ']') => depth -= 1,
                Tok::Char('&') if depth == 0 => return None,
                Tok::Cmd(n) if depth == 0 && matches!(n.as_str(), "\\" | "right" | "end") => return None,
                _ => {}
            }
            seen = true;
        }
        if !seen || !self.toks[self.pos..].contains(&close) {
            return None;
        }
        let body = self.seq(&Stop::Tok(close), args);
        Some(format!("@{name}({})", tidy(&body)))
    }

    /// The text of a `{…}` group, for names and words.
    fn raw_group(&mut self) -> String {
        self.skip_spaces();
        if self.peek() != Some(&Tok::Open) {
            return match self.next() {
                Some(Tok::Char(c)) => c.to_string(),
                _ => String::new(),
            };
        }
        self.pos += 1;
        let mut out = String::new();
        let mut depth = 0;
        while let Some(t) = self.next() {
            match t {
                Tok::Open => depth += 1,
                Tok::Close if depth == 0 => break,
                Tok::Close => depth -= 1,
                Tok::Char(c) => out.push(c),
                Tok::Space => out.push(' '),
                Tok::Cmd(n) if n.len() == 1 => out.push_str(&n),
                Tok::Cmd(_) => {}
            }
        }
        out
    }

    /// `[…]` after a command, if there is one.
    fn optional(&mut self) -> Option<String> {
        self.skip_spaces();
        if self.peek() != Some(&Tok::Char('[')) {
            return None;
        }
        self.pos += 1;
        Some(tidy(&self.seq(&Stop::Tok(Tok::Char(']')), true)))
    }

    /// The delimiter after `\left` or `\right`, as its character (`""` for
    /// `.`), or the LaTeX of one Rin has no bracket for.
    fn delimiter(&mut self) -> Result<&'static str, String> {
        self.skip_spaces();
        Ok(match self.next() {
            Some(Tok::Char('.')) | None => "",
            Some(Tok::Char('(')) => "(",
            Some(Tok::Char(')')) => ")",
            Some(Tok::Char('[')) => "[",
            Some(Tok::Char(']')) => "]",
            Some(Tok::Char('|')) => "|",
            Some(Tok::Cmd(n)) => match n.as_str() {
                "{" | "lbrace" => "{",
                "}" | "rbrace" => "}",
                "lbrack" => "[",
                "rbrack" => "]",
                "vert" | "lvert" | "rvert" => "|",
                "|" | "Vert" | "lVert" | "rVert" => "‖",
                "lfloor" => "⌊",
                "rfloor" => "⌋",
                "lceil" => "⌈",
                "rceil" => "⌉",
                _ => return Err(format!("\\{n}")),
            },
            Some(Tok::Char(c)) => return Err(c.to_string()),
            Some(_) => "",
        })
    }

    fn command(&mut self, name: &str, args: bool) -> String {
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (a, b) = (self.arg(), self.arg());
                format!("@(@({a})/@({b}))")
            }
            "binom" | "dbinom" | "tbinom" => {
                let (a, b) = (self.arg(), self.arg());
                format!("@binom({a}, {b})")
            }
            "sqrt" => match self.optional() {
                Some(n) => format!("@root({n}, {})", self.arg()),
                None => format!("@sqrt({})", self.arg()),
            },
            "text" | "textrm" | "textnormal" | "textit" | "textbf" | "mbox" | "mathrm" | "operatorname" => {
                let text = self.raw_group();
                match text.as_str() {
                    "d" if name == "mathrm" => self.differential(),
                    "" => String::new(),
                    _ => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
                }
            }
            "mathit" => group(&self.arg()),
            "pmod" => format!("(\"mod\" {})", self.arg()),
            "left" => {
                let open = self.delimiter();
                let body = tidy(&self.seq(&Stop::Right, args));
                self.pos += 1;
                match (open, self.delimiter()) {
                    (Ok(o), Ok(c)) => fence(o, c, &body).unwrap_or_else(|e| {
                        self.unknown.push(e);
                        String::new()
                    }),
                    (Err(e), _) | (_, Err(e)) => {
                        self.unknown.push(e);
                        String::new()
                    }
                }
            }
            "right" => {
                let _ = self.delimiter();
                String::new()
            }
            "|" | "Vert" | "lVert" => {
                let close = if name == "lVert" { "rVert" } else { name };
                self.pair(Tok::Cmd(close.to_owned()), "norm", args).unwrap_or_else(|| "\\|\\|".into())
            }
            "lvert" => self.pair(Tok::Cmd("rvert".into()), "abs", args).unwrap_or_else(|| "|".into()),
            "lfloor" | "lceil" => {
                let (close, s) = if name == "lfloor" { ("rfloor", "floor") } else { ("rceil", "ceil") };
                self.pair(Tok::Cmd(close.into()), s, args).unwrap_or_else(|| {
                    self.unknown.push(format!("\\{name}"));
                    String::new()
                })
            }
            "label" | "tag" => {
                self.raw_group();
                String::new()
            }
            "begin" => {
                let env = self.raw_group();
                self.environment(&env)
            }
            "end" => {
                self.raw_group();
                String::new()
            }
            "%" | "&" | "#" | "$" | "_" => format!("\\{name}"),
            _ => {
                if let Some((_, f)) = WRAPPERS.iter().find(|(l, _)| *l == name) {
                    return format!("@{f}({})", self.arg());
                }
                if let Some(s) = symbol(name) {
                    return s;
                }
                // Spacing reads as a space, which separates and nothing more.
                if matches!(name, "," | ":" | ">" | ";" | " " | "quad" | "qquad") {
                    return " ".into();
                }
                if !IGNORED.contains(&name) {
                    self.unknown.push(format!("\\{name}"));
                }
                String::new()
            }
        }
    }

    /// `\mathrm{d}`, with the letter it differentiates: `@dx`.
    fn differential(&mut self) -> String {
        self.skip_spaces();
        match self.peek() {
            Some(&Tok::Char(c)) if c.is_ascii_alphabetic() => {
                self.pos += 1;
                format!("@d{c}")
            }
            _ => "@d".into(),
        }
    }

    fn environment(&mut self, env: &str) -> String {
        let base = env.trim_end_matches('*');
        // Column specs and counts: `{cc}`, `{2}`.
        if matches!(base, "array" | "alignat" | "alignedat") {
            self.raw_group();
        }
        let args = matches!(base, "pmatrix" | "cases" | "dcases");
        let body = self.seq(&Stop::Env(env.to_owned()), args);
        match base {
            "pmatrix" => format!("@mat({})", grid(&body, ", ", "; ")),
            "cases" | "dcases" => format!("@cases({})", grid(&body, ", ", "; ")),
            "aligned" | "align" | "alignat" | "alignedat" | "split" | "gathered" | "gather" | "equation"
            | "multline" | "eqnarray" => self.lines(&body),
            _ => {
                self.unknown.push(format!("\\begin{{{env}}}"));
                String::new()
            }
        }
    }

    /// Rows as lines of display math, which align on their first relation.
    fn lines(&mut self, body: &str) -> String {
        let lines = grid(body, " ", "\n");
        if !self.display && lines.contains('\n') {
            self.unknown.push("\\\\".into());
        }
        lines
    }
}

/// `@(s)`, or nothing for nothing.
fn group(s: &str) -> String {
    if s.is_empty() { String::new() } else { format!("@({s})") }
}

/// Cells joined by `cell` and rows by `row`, an empty last row dropped.
fn grid(body: &str, cell: &str, row: &str) -> String {
    let mut rows: Vec<Vec<String>> = body.split(ROW).map(|r| r.split(CELL).map(tidy).collect()).collect();
    while rows.len() > 1 && rows.last().is_some_and(|r| r.iter().all(String::is_empty)) {
        rows.pop();
    }
    let rows: Vec<String> = rows.iter().map(|r| tidy(&r.join(cell))).collect();
    rows.join(row)
}

/// `\left` and `\right` around `body`: a bracket, a bar pair, or a side
/// shown alone, as its character.
fn fence(open: &str, close: &str, body: &str) -> Result<String, String> {
    let structure = match (open, close) {
        ("|", "|") => Some("abs"),
        ("‖", "‖") => Some("norm"),
        ("⌊", "⌋") => Some("floor"),
        ("⌈", "⌉") => Some("ceil"),
        _ => None,
    };
    if let Some(s) = structure {
        return Ok(format!("@{s}({body})"));
    }
    let bracket = |d: &str| matches!(d, "(" | "[" | "{" | ")" | "]" | "}");
    if bracket(open) && bracket(close) {
        return Ok(format!("{open}{body}{close}"));
    }
    let alone = |d: &str| match d {
        "" => Ok(String::new()),
        "|" => Ok("\\|".into()),
        "‖" => Ok("\\|\\|".into()),
        d if bracket(d) => Ok(format!("\\{d}")),
        "⌊" => Err("\\lfloor".to_owned()),
        "⌋" => Err("\\rfloor".to_owned()),
        "⌈" => Err("\\lceil".to_owned()),
        _ => Err("\\rceil".to_owned()),
    };
    Ok(format!("{} {body} {}", alone(open)?, alone(close)?))
}

fn char_atom(c: char, args: bool) -> String {
    match c {
        ',' | ';' if args => format!("\\{c}"),
        // A slash in LaTeX is the character, not a fraction.
        '/' | '"' | '#' | '$' | '@' | '`' => format!("\\{c}"),
        '*' => "@ast".into(),
        '~' => String::new(),
        c if c.is_ascii() => c.to_string(),
        c => library::spelling_of(c).unwrap_or_else(|| format!("\"{c}\"")),
    }
}

/// Appends `atom`, with a space where the two would read as one token:
/// `@alpha x`, not `@alphax`; `1 2`, not `12`.
fn push(out: &mut String, atom: &str) {
    let Some(first) = atom.chars().next() else { return };
    let digits = out.ends_with(|c: char| c.is_ascii_digit()) && first.is_ascii_digit();
    let name = out.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let in_name = name.len() < out.len() && name.ends_with('@');
    if digits || (in_name && first.is_ascii_alphabetic()) {
        out.push(' ');
    }
    out.push_str(atom);
}

/// Whitespace runs collapsed, ends trimmed, line by line.
fn tidy(s: &str) -> String {
    let lines: Vec<String> =
        s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(latex: &str) -> String {
        to_rin(latex, true).unwrap_or_else(|e| panic!("{latex}: {e:?}"))
    }

    #[test]
    fn tells_latex_from_rin() {
        assert!(looks_like_latex(r"\alpha + 1") && looks_like_latex("x^{2}"));
        assert!(!looks_like_latex("@(a+b)/2 + @alpha") && !looks_like_latex(r"a \, b"));
        assert!(!looks_like_latex("{x | x > 0}"));
    }

    #[test]
    fn fractions_roots_and_scripts() {
        assert_eq!(t(r"\frac{a+b}{2}"), "@(a+b)/2");
        assert_eq!(t(r"2\frac{a}{b}"), "2@(a/b)");
        assert_eq!(t(r"\sqrt{x^2+1} + \sqrt[3]{y}"), "@sqrt(x^2+1) + @root(3, y)");
        assert_eq!(t(r"x^{2n} + x_i^2 + e^{-x^2}"), "x^@(2n) + x_i^2 + e^@(-x^2)");
        assert_eq!(t(r"x^23 + f^\prime"), "x^2 3 + f'");
        assert_eq!(
            t(r"\int_0^\infty e^{-x} \mathrm{d}x = \frac{\sqrt\pi}{2}"),
            "@int_0^@infinity e^-x @dx = @sqrt(@pi)/2"
        );
        assert_eq!(t(r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}"), "@sum_@(i=1)^n i = n(n+1)/2");
        assert_eq!(t(r"\frac{\mathrm{d}y}{\mathrm{d}x}"), "@dy/@dx");
        assert_eq!(t(r"3.14 \cdot 12 \times 2"), "3.14 * 12 @times 2");
    }

    #[test]
    fn letters_names_and_text() {
        assert_eq!(t(r"xy + \alpha x + \alpha(x)"), "xy + @alpha x + @alpha(x)");
        assert_eq!(t(r"f(x) = \sin(x) \le \epsilon"), "f(x) = @sin(x) <= @varepsilon");
        assert_eq!(t(r"\mathbb{R}^n, \mathbf{v}, \hat x, \vec{v}"), "@bb(R)^n, @bold(v), @hat(x), @arrow(v)");
        assert_eq!(t(r"x \text{ if } x > 0"), "x \" if \" x > 0");
        assert_eq!(t(r"\operatorname{rank}(A) + \mathrm{max}"), "\"rank\"(A) + \"max\"");
        assert_eq!(t(r"a/b * c"), "a\\/b @ast c");
    }

    #[test]
    fn delimiters_and_environments() {
        assert_eq!(t(r"\left( \frac{a}{b} \right)^2"), "(a/b)^2");
        assert_eq!(t(r"\left\{ x \right."), "\\{ x");
        assert_eq!(
            t(r"|x| + \left| y \right| + \|v\| + \lfloor z \rfloor"),
            "@abs(x) + @abs(y) + @norm(v) + @floor(z)"
        );
        assert_eq!(t(r"P(A | B) + \{x \mid x > 0\}"), "P(A | B) + {x | x > 0}");
        assert_eq!(t(r"\begin{pmatrix} a & b \\ c & d \\ \end{pmatrix}"), "@mat(a, b; c, d)");
        assert_eq!(
            t(r"|x| = \begin{cases} x, & x \ge 0 \\ -x, & \text{otherwise} \end{cases}"),
            "@abs(x) = @cases(x\\,, x >= 0; -x\\,, \"otherwise\")"
        );
        assert_eq!(t("\\begin{aligned} a &= b \\\\ &= c \\end{aligned}"), "a = b\n= c");
        assert_eq!(t(r"\frac{a, b}{c}"), "a\\, b/c");
    }

    #[test]
    fn what_rin_lacks_is_reported() {
        let no = |s: &str| to_rin(s, false).unwrap_err();
        assert_eq!(no(r"\foo{x} + \foo + \bar{y}"), ["\\foo has no Rin math"]);
        assert_eq!(no(r"\begin{bmatrix}1\end{bmatrix}"), ["\\begin{bmatrix} has no Rin math"]);
        assert_eq!(no(r"\langle u, v \rangle"), ["\\langle has no Rin math", "\\rangle has no Rin math"]);
        assert_eq!(no("\\begin{aligned} a &= b \\\\ &= c \\end{aligned}"), ["\\\\ has no Rin math"]);
        assert_eq!(no(r"x^{2}^{3}").len(), 1);
        assert_eq!(t(r"\displaystyle \Big( x \Big) \label{eq} \, \quad"), "( x )");
    }

    #[test]
    fn every_command_converts() {
        for name in ALIASES.iter().map(|(l, _)| *l) {
            let latex = match name {
                "{" | "lbrace" => format!("\\{name} x \\}}"),
                "}" | "rbrace" => format!("\\{{ x \\{name}"),
                "lbrack" => r"\lbrack x ]".to_owned(),
                "rbrack" => r"[ x \rbrack".to_owned(),
                "prime" => r"f \prime".to_owned(),
                _ => format!("a \\{name} b"),
            };
            to_rin(&latex, true).unwrap_or_else(|e| panic!("{latex}: {e:?}"));
        }
        for (name, _) in WRAPPERS {
            t(&format!("\\{name}{{x}}"));
        }
    }
}
