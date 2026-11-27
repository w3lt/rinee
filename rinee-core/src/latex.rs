//! LaTeX math to Typst math, for formulas pasted from elsewhere: `\frac{a}{b}`
//! becomes `frac(a, b)`, `x^{2n}` becomes `x^(2n)`, `\alpha` becomes `alpha`.

/// Whether `math` is written in LaTeX rather than Typst: it has a command
/// (`\alpha`) or a brace group, which Typst math does not use.
pub fn looks_like_latex(math: &str) -> bool {
    let b = math.as_bytes();
    math.contains('{') || b.windows(2).any(|w| w[0] == b'\\' && w[1].is_ascii_alphabetic())
}

/// The Typst for LaTeX `math`, or the commands it does not know.
pub fn to_typst(math: &str) -> Result<String, Vec<String>> {
    let mut c = Conv { toks: tokens(math), pos: 0, unknown: Vec::new(), seps: Seps::PLAIN };
    let out = c.seq(&Stop::End, false);
    if c.unknown.is_empty() {
        Ok(tidy(&out))
    } else {
        c.unknown.dedup();
        Err(c.unknown)
    }
}

/// LaTeX commands with a Typst symbol of their own.
pub const SYMBOLS: &[(&str, &str)] = &[
    // Greek: LaTeX's \epsilon and \phi are Typst's alternates.
    ("alpha", "alpha"),
    ("beta", "beta"),
    ("gamma", "gamma"),
    ("delta", "delta"),
    ("epsilon", "epsilon.alt"),
    ("varepsilon", "epsilon"),
    ("zeta", "zeta"),
    ("eta", "eta"),
    ("theta", "theta"),
    ("vartheta", "theta.alt"),
    ("iota", "iota"),
    ("kappa", "kappa"),
    ("lambda", "lambda"),
    ("mu", "mu"),
    ("nu", "nu"),
    ("xi", "xi"),
    ("pi", "pi"),
    ("varpi", "pi.alt"),
    ("rho", "rho"),
    ("varrho", "rho.alt"),
    ("sigma", "sigma"),
    ("varsigma", "sigma.alt"),
    ("tau", "tau"),
    ("upsilon", "upsilon"),
    ("phi", "phi.alt"),
    ("varphi", "phi"),
    ("chi", "chi"),
    ("psi", "psi"),
    ("omega", "omega"),
    ("Gamma", "Gamma"),
    ("Delta", "Delta"),
    ("Theta", "Theta"),
    ("Lambda", "Lambda"),
    ("Xi", "Xi"),
    ("Pi", "Pi"),
    ("Sigma", "Sigma"),
    ("Upsilon", "Upsilon"),
    ("Phi", "Phi"),
    ("Psi", "Psi"),
    ("Omega", "Omega"),
    // Operators and relations.
    ("cdot", "dot.op"),
    ("times", "times"),
    ("div", "div"),
    ("pm", "plus.minus"),
    ("mp", "minus.plus"),
    ("ast", "ast"),
    ("star", "star"),
    ("circ", "compose"),
    ("bullet", "bullet"),
    ("oplus", "plus.o"),
    ("otimes", "times.o"),
    ("leq", "<="),
    ("le", "<="),
    ("geq", ">="),
    ("ge", ">="),
    ("neq", "!="),
    ("ne", "!="),
    ("approx", "approx"),
    ("equiv", "equiv"),
    ("sim", "tilde.op"),
    ("simeq", "tilde.eq"),
    ("cong", "tilde.equiv"),
    ("propto", "prop"),
    ("ll", "<<"),
    ("gg", ">>"),
    ("in", "in"),
    ("notin", "in.not"),
    ("ni", "in.rev"),
    ("subset", "subset"),
    ("subseteq", "subset.eq"),
    ("supset", "supset"),
    ("supseteq", "supset.eq"),
    ("mid", "divides"),
    ("parallel", "parallel"),
    ("perp", "perp"),
    // Arrows.
    ("to", "->"),
    ("rightarrow", "->"),
    ("leftarrow", "<-"),
    ("gets", "<-"),
    ("Rightarrow", "=>"),
    ("Leftarrow", "arrow.l.double"),
    ("leftrightarrow", "<->"),
    ("Leftrightarrow", "<=>"),
    ("iff", "<=>"),
    ("implies", "==>"),
    ("mapsto", "|->"),
    ("longrightarrow", "-->"),
    ("uparrow", "arrow.t"),
    ("downarrow", "arrow.b"),
    // Sets and logic.
    ("cup", "union"),
    ("cap", "inter"),
    ("bigcup", "union.big"),
    ("bigcap", "inter.big"),
    ("setminus", "without"),
    ("emptyset", "emptyset"),
    ("varnothing", "emptyset"),
    ("forall", "forall"),
    ("exists", "exists"),
    ("nexists", "exists.not"),
    ("neg", "not"),
    ("lnot", "not"),
    ("land", "and"),
    ("wedge", "and"),
    ("lor", "or"),
    ("vee", "or"),
    ("top", "top"),
    ("bot", "bot"),
    // Other symbols.
    ("infty", "infinity"),
    ("partial", "partial"),
    ("nabla", "nabla"),
    ("ell", "ell"),
    ("hbar", "planck"),
    ("Re", "Re"),
    ("Im", "Im"),
    ("aleph", "aleph"),
    ("angle", "angle"),
    ("prime", "prime"),
    ("dagger", "dagger"),
    ("degree", "degree"),
    // Large operators.
    ("sum", "sum"),
    ("prod", "product"),
    ("coprod", "product.co"),
    ("int", "integral"),
    ("iint", "integral.double"),
    ("iiint", "integral.triple"),
    ("oint", "integral.cont"),
    // Functions set upright.
    ("sin", "sin"),
    ("cos", "cos"),
    ("tan", "tan"),
    ("cot", "cot"),
    ("sec", "sec"),
    ("csc", "csc"),
    ("arcsin", "arcsin"),
    ("arccos", "arccos"),
    ("arctan", "arctan"),
    ("sinh", "sinh"),
    ("cosh", "cosh"),
    ("tanh", "tanh"),
    ("log", "log"),
    ("ln", "ln"),
    ("lg", "lg"),
    ("exp", "exp"),
    ("lim", "lim"),
    ("limsup", "limsup"),
    ("liminf", "liminf"),
    ("max", "max"),
    ("min", "min"),
    ("sup", "sup"),
    ("inf", "inf"),
    ("det", "det"),
    ("dim", "dim"),
    ("ker", "ker"),
    ("deg", "deg"),
    ("gcd", "gcd"),
    ("arg", "arg"),
    ("Pr", "Pr"),
    ("mod", "mod"),
    ("bmod", "mod"),
    // Dots and spaces.
    ("ldots", "dots.h"),
    ("dots", "dots.h"),
    ("cdots", "dots.c"),
    ("vdots", "dots.v"),
    ("ddots", "dots.down"),
    ("quad", "quad"),
    ("qquad", "wide"),
    // Delimiters.
    ("langle", "chevron.l"),
    ("rangle", "chevron.r"),
    ("lfloor", "floor.l"),
    ("rfloor", "floor.r"),
    ("lceil", "ceil.l"),
    ("rceil", "ceil.r"),
    ("vert", "|"),
    ("lvert", "|"),
    ("rvert", "|"),
    ("Vert", "||"),
    ("lVert", "||"),
    ("rVert", "||"),
];

/// Commands taking one argument, and the Typst function they become.
pub const WRAPPERS: &[(&str, &str)] = &[
    ("mathbb", "bb"),
    ("mathbf", "bold"),
    ("boldsymbol", "bold"),
    ("bm", "bold"),
    ("mathit", "italic"),
    ("mathcal", "cal"),
    ("mathscr", "cal"),
    ("mathfrak", "frak"),
    ("mathsf", "sans"),
    ("mathtt", "mono"),
    ("hat", "hat"),
    ("widehat", "hat"),
    ("tilde", "tilde"),
    ("widetilde", "tilde"),
    ("bar", "macron"),
    ("vec", "arrow"),
    ("dot", "dot"),
    ("ddot", "dot.double"),
    ("overline", "overline"),
    ("underline", "underline"),
    ("overbrace", "overbrace"),
    ("underbrace", "underbrace"),
];

/// Commands that only change sizes or numbering, which Typst does itself.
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
];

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
    Close,
    Char(char),
    Env(String),
    Right,
}

/// What `&` and `\\` become inside the environment being converted.
#[derive(Clone, Copy)]
struct Seps {
    cell: &'static str,
    row: &'static str,
}

impl Seps {
    const PLAIN: Seps = Seps { cell: " & ", row: " \\ " };
}

struct Conv {
    toks: Vec<Tok>,
    pos: usize,
    unknown: Vec<String>,
    seps: Seps,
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

    /// Converts up to `stop`. In `args`, commas and semicolons are text, not
    /// the separators of the Typst call the result goes into.
    fn seq(&mut self, stop: &Stop, args: bool) -> String {
        let mut out = String::new();
        while let Some(t) = self.peek().cloned() {
            match (stop, &t) {
                (Stop::Close, Tok::Close) => {
                    self.pos += 1;
                    break;
                }
                (Stop::Char(c), Tok::Char(d)) if c == d => {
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
                // Spaces stay, for the formula to read as written.
                Tok::Space => {
                    self.pos += 1;
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                Tok::Char(c @ ('^' | '_')) => {
                    self.pos += 1;
                    // A space would detach the script.
                    out.truncate(out.trim_end().len());
                    let script = self.script();
                    out.push(c);
                    out.push_str(&script);
                }
                Tok::Char('&') => {
                    self.pos += 1;
                    out.truncate(out.trim_end().len());
                    out.push_str(self.seps.cell);
                }
                Tok::Cmd(n) if n == "\\" => {
                    self.pos += 1;
                    out.truncate(out.trim_end().len());
                    out.push_str(self.seps.row);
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
            Some(Tok::Open) => self.seq(&Stop::Close, args),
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

    /// What `^` or `_` attach: one character, command or group, in
    /// parentheses when Typst would otherwise attach less.
    fn script(&mut self) -> String {
        self.skip_spaces();
        let s = tidy(&self.atom(false));
        if s.chars().all(|c| c.is_alphanumeric() || c == '.') || is_call(&s) || s.chars().count() == 1 {
            s
        } else {
            format!("({s})")
        }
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
        Some(tidy(&self.seq(&Stop::Char(']'), true)))
    }

    /// The delimiter after `\left` or `\right` (`.` for none).
    fn delimiter(&mut self) -> String {
        self.skip_spaces();
        match self.next() {
            Some(Tok::Char('.')) | None => String::new(),
            Some(Tok::Char(c)) => char_atom(c, false),
            Some(Tok::Cmd(name)) => self.command(&name, false),
            Some(_) => String::new(),
        }
    }

    fn command(&mut self, name: &str, args: bool) -> String {
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (a, b) = (self.arg(), self.arg());
                format!("frac({a}, {b})")
            }
            "binom" | "dbinom" | "tbinom" => {
                let (a, b) = (self.arg(), self.arg());
                format!("binom({a}, {b})")
            }
            "sqrt" => match self.optional() {
                Some(n) => {
                    let x = self.arg();
                    format!("root({n}, {x})")
                }
                None => format!("sqrt({})", self.arg()),
            },
            "text" | "textrm" | "textnormal" | "textit" | "textbf" | "mbox" | "mathrm" | "operatorname" => {
                let text = self.raw_group();
                let quoted = format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
                match name {
                    "operatorname" => format!("op({quoted})"),
                    "mathrm" if text.chars().count() == 1 => format!("upright({text})"),
                    "mathrm" => format!("upright({quoted})"),
                    _ => quoted,
                }
            }
            "pmod" => format!("(mod {})", self.arg()),
            "left" => {
                let open = self.delimiter();
                let body = self.seq(&Stop::Right, args);
                self.pos += 1;
                let close = self.delimiter();
                format!("{open}{}{close}", tidy(&body))
            }
            "right" => self.delimiter(),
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
            "{" => "\\{".into(),
            "}" => "\\}".into(),
            "|" => "||".into(),
            "," => "thin".into(),
            ":" | ">" | ";" => "med".into(),
            " " => "space".into(),
            "!" | "/" => String::new(),
            "%" | "&" | "#" | "$" | "_" => format!("\\{name}"),
            _ => {
                if let Some((_, f)) = WRAPPERS.iter().find(|(l, _)| *l == name) {
                    return format!("{f}({})", self.arg());
                }
                if let Some((_, t)) = SYMBOLS.iter().find(|(l, _)| *l == name) {
                    return (*t).to_owned();
                }
                if !IGNORED.contains(&name) {
                    self.unknown.push(format!("\\{name}"));
                }
                String::new()
            }
        }
    }

    fn environment(&mut self, env: &str) -> String {
        let base = env.trim_end_matches('*');
        let (seps, args) = match base {
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "smallmatrix" | "array" => {
                (Seps { cell: ", ", row: "; " }, true)
            }
            "cases" | "dcases" => (Seps { cell: " & ", row: ", " }, true),
            "aligned" | "align" | "alignat" | "alignedat" | "split" | "gathered" | "gather" | "equation"
            | "multline" | "eqnarray" => (Seps::PLAIN, false),
            _ => {
                self.unknown.push(format!("\\begin{{{env}}}"));
                (Seps::PLAIN, false)
            }
        };
        // Column specs and counts: `{cc}`, `{2}`.
        if matches!(base, "array" | "alignat" | "alignedat") {
            self.raw_group();
        }
        let outer = std::mem::replace(&mut self.seps, seps);
        let body = self.seq(&Stop::Env(env.to_owned()), args);
        self.seps = outer;
        let body = tidy(&body);
        let body = body.trim_end_matches([',', ';', '\\', ' ']);
        match base {
            "pmatrix" => format!("mat({body})"),
            "bmatrix" => format!("mat(delim: \"[\", {body})"),
            "Bmatrix" => format!("mat(delim: \"{{\", {body})"),
            "vmatrix" => format!("mat(delim: \"|\", {body})"),
            "Vmatrix" => format!("mat(delim: \"‖\", {body})"),
            "matrix" | "smallmatrix" | "array" => format!("mat(delim: #none, {body})"),
            "cases" | "dcases" => format!("cases({body})"),
            _ => body.to_owned(),
        }
    }
}

fn char_atom(c: char, args: bool) -> String {
    match c {
        ',' | ';' if args => format!("\\{c}"),
        '/' | '"' | '#' | '$' => format!("\\{c}"),
        '~' => String::new(),
        c => c.to_string(),
    }
}

/// Appends `atom`, with a space where Typst would otherwise read one name
/// (`x y`, not `xy`) or a call (`alpha (x)`, not `alpha(x)`).
fn push(out: &mut String, atom: &str) {
    if atom.is_empty() {
        return;
    }
    let last = out.chars().next_back();
    let first = atom.chars().next();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '"');
    let tail: String = out.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '.').collect();
    let named = tail.chars().count() > 1 && tail.chars().any(char::is_alphabetic);
    if (word(last) && word(first)) || (named && matches!(first, Some('(' | '['))) {
        out.push(' ');
    }
    out.push_str(atom);
}

/// Whether `s` is a single call, like `frac(a, b)`.
fn is_call(s: &str) -> bool {
    let Some(open) = s.find('(') else { return false };
    if open == 0 || !s[..open].chars().all(|c| c.is_alphanumeric() || c == '.') || !s.ends_with(')') {
        return false;
    }
    let mut depth = 0;
    for (i, c) in s.char_indices().skip(open) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i == s.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whitespace runs collapsed, ends trimmed.
fn tidy(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(latex: &str) -> String {
        to_typst(latex).unwrap_or_else(|e| panic!("{latex}: {e:?}"))
    }

    #[test]
    fn tells_latex_from_typst() {
        assert!(looks_like_latex(r"\alpha + 1") && looks_like_latex("x^{2}"));
        assert!(!looks_like_latex("frac(a, b) + alpha") && !looks_like_latex(r"a \, b"));
    }

    #[test]
    fn fractions_roots_and_scripts() {
        assert_eq!(t(r"\frac{a+b}{2}"), "frac(a+b, 2)");
        assert_eq!(t(r"\sqrt{x^2+1} + \sqrt[3]{y}"), "sqrt(x^2+1) + root(3, y)");
        assert_eq!(t(r"x^{2n} + x_i^2 + e^{-x^2}"), "x^(2 n) + x_i^2 + e^(-x^2)");
        assert_eq!(t(r"x^23"), "x^2 3");
        assert_eq!(
            t(r"\int_0^\infty e^{-x} dx = \frac{\sqrt\pi}{2}"),
            "integral_0^infinity e^(-x) d x = frac(sqrt(pi), 2)"
        );
        assert_eq!(t(r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}"), "sum_(i=1)^n i = frac(n(n+1), 2)");
        assert_eq!(t(r"3.14 \cdot 12"), "3.14 dot.op 12");
    }

    #[test]
    fn letters_names_and_text() {
        assert_eq!(t(r"xy + \alpha x"), "x y + alpha x");
        assert_eq!(t(r"\alpha(x)"), "alpha (x)");
        assert_eq!(t(r"f(x) = \sin(x)"), "f(x) = sin (x)");
        assert_eq!(
            t(r"\mathbb{R}^n, \mathbf{v}, \mathrm{d}x, \mathrm{max}"),
            "bb(R)^n, bold(v), upright(d)x, upright(\"max\")"
        );
        assert_eq!(t(r"x \text{ if } x > 0"), "x \" if \" x > 0");
        assert_eq!(t(r"\operatorname{rank}(A)"), "op(\"rank\")(A)");
        assert_eq!(t(r"a/b"), "a\\/b");
    }

    #[test]
    fn delimiters_and_environments() {
        assert_eq!(t(r"\left( \frac{a}{b} \right)^2"), "(frac(a, b))^2");
        assert_eq!(t(r"\left\{ x \right."), "\\{x");
        assert_eq!(t(r"\langle u, v \rangle"), "chevron.l u, v chevron.r");
        assert_eq!(t(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"), "mat(a, b; c, d)");
        assert_eq!(t(r"\begin{bmatrix} 1 & 0 \\ 0 & 1 \\ \end{bmatrix}"), "mat(delim: \"[\", 1, 0; 0, 1)");
        assert_eq!(
            t(r"|x| = \begin{cases} x, & x \ge 0 \\ -x, & \text{otherwise} \end{cases}"),
            "|x| = cases(x\\, & x >= 0, -x\\, & \"otherwise\")"
        );
        assert_eq!(t("\\begin{aligned} a &= b \\\\ &= c \\end{aligned}"), "a & = b \\ & = c");
        assert_eq!(t(r"\frac{a, b}{c}"), "frac(a\\, b, c)");
    }

    #[test]
    fn unknown_commands_are_reported() {
        assert_eq!(to_typst(r"\foo{x} + \foo + \bar{y}"), Err(vec!["\\foo".to_owned()]));
        assert_eq!(to_typst(r"\begin{tikzpicture}\end{tikzpicture}"), Err(vec!["\\begin{tikzpicture}".to_owned()]));
        assert_eq!(t(r"\displaystyle \Big( x \Big) \label{eq}"), "( x )");
    }
}
