//! The math library: every `@name`, and the ASCII operators, with what they
//! draw and how they combine. A backend lowers from an entry's class and
//! text; nothing here is specific to one.

/// A symbol, operator or structure.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// As written: `alpha`, `sqrt`, or an ASCII operator such as `<=`.
    pub name: &'static str,
    /// What it draws, as Unicode: `α`, `≤`, `sin`. Empty for structures.
    pub text: &'static str,
    pub class: Class,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// A letter or symbol standing alone: α, ∞, `.`.
    Ordinary,
    /// An upright function name: sin, log.
    Function,
    /// Joins the terms of a sum, or signs one: + − ±.
    Sum,
    /// Joins factors explicitly: · × ∘.
    Product,
    Relation,
    Arrow,
    /// `,`, between items.
    Separator,
    /// ∑, ∫: takes its scripts as limits, then a body.
    Large,
    /// lim, max: a large operator, or, with `(…)` and no script, a function.
    Limit,
    /// Takes arguments in `(…)`, which aren't drawn.
    Structure(Structure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Structure {
    Sqrt,
    Root,
    Abs,
    Norm,
    Floor,
    Ceil,
    Binom,
    Vec,
    Mat,
    Cases,
    /// An accent over its argument, as a combining character.
    Accent(char),
    Style(Style),
    Differential,
    /// A horizontal space, its width in em the argument: a number.
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Bold,
    DoubleStruck,
    Calligraphic,
    Fraktur,
}

impl Structure {
    /// How it is written, for messages: `@root(n, x)`.
    pub fn usage(self, name: &str) -> String {
        let args = match self {
            Self::Root => "n, x",
            Self::Binom => "n, k",
            Self::Vec => "a, b, c",
            Self::Mat => "a, b; c, d",
            Self::Cases => "value, condition; value, condition",
            Self::Gap => "1",
            _ => "x",
        };
        format!("@{name}({args})")
    }

    /// How many arguments it takes, when that is fixed.
    pub fn arity(self) -> Option<usize> {
        match self {
            Self::Vec | Self::Mat | Self::Cases => None,
            Self::Root | Self::Binom => Some(2),
            _ => Some(1),
        }
    }
}

use Class::*;

macro_rules! entries {
    ($($name:literal $text:literal $class:expr),* $(,)?) => {
        &[$(Entry { name: $name, text: $text, class: $class }),*]
    };
}

/// The ASCII operators and punctuation, longest first.
pub const ASCII: &[Entry] = entries![
    "<=>" "⇔" Arrow,
    "<->" "↔" Arrow,
    "..." "…" Ordinary,
    "<=" "≤" Relation,
    ">=" "≥" Relation,
    "!=" "≠" Relation,
    "->" "→" Arrow,
    "<-" "←" Arrow,
    "=>" "⇒" Arrow,
    "+" "+" Sum,
    "-" "−" Sum,
    "*" "⋅" Product,
    "=" "=" Relation,
    "<" "<" Relation,
    ">" ">" Relation,
    "|" "|" Relation,
    ":" ":" Relation,
    "." "." Ordinary,
    "?" "?" Ordinary,
    "%" "%" Ordinary,
];

/// `,` between items.
pub const COMMA: &Entry = &Entry { name: ",", text: ",", class: Separator };

/// The named entries.
pub const NAMED: &[Entry] = entries![
    // Greek, lower case.
    "alpha" "α" Ordinary,
    "beta" "β" Ordinary,
    "gamma" "γ" Ordinary,
    "delta" "δ" Ordinary,
    "epsilon" "ε" Ordinary,
    "varepsilon" "ϵ" Ordinary,
    "zeta" "ζ" Ordinary,
    "eta" "η" Ordinary,
    "theta" "θ" Ordinary,
    "vartheta" "ϑ" Ordinary,
    "iota" "ι" Ordinary,
    "kappa" "κ" Ordinary,
    "lambda" "λ" Ordinary,
    "mu" "μ" Ordinary,
    "nu" "ν" Ordinary,
    "xi" "ξ" Ordinary,
    "omicron" "ο" Ordinary,
    "pi" "π" Ordinary,
    "varpi" "ϖ" Ordinary,
    "rho" "ρ" Ordinary,
    "varrho" "ϱ" Ordinary,
    "sigma" "σ" Ordinary,
    "varsigma" "ς" Ordinary,
    "tau" "τ" Ordinary,
    "upsilon" "υ" Ordinary,
    "phi" "φ" Ordinary,
    "varphi" "ϕ" Ordinary,
    "chi" "χ" Ordinary,
    "psi" "ψ" Ordinary,
    "omega" "ω" Ordinary,
    // Greek, upper case.
    "Alpha" "Α" Ordinary,
    "Beta" "Β" Ordinary,
    "Gamma" "Γ" Ordinary,
    "Delta" "Δ" Ordinary,
    "Epsilon" "Ε" Ordinary,
    "Zeta" "Ζ" Ordinary,
    "Eta" "Η" Ordinary,
    "Theta" "Θ" Ordinary,
    "Iota" "Ι" Ordinary,
    "Kappa" "Κ" Ordinary,
    "Lambda" "Λ" Ordinary,
    "Mu" "Μ" Ordinary,
    "Nu" "Ν" Ordinary,
    "Xi" "Ξ" Ordinary,
    "Omicron" "Ο" Ordinary,
    "Pi" "Π" Ordinary,
    "Rho" "Ρ" Ordinary,
    "Sigma" "Σ" Ordinary,
    "Tau" "Τ" Ordinary,
    "Upsilon" "Υ" Ordinary,
    "Phi" "Φ" Ordinary,
    "Chi" "Χ" Ordinary,
    "Psi" "Ψ" Ordinary,
    "Omega" "Ω" Ordinary,
    // Other letters.
    "e" "e" Ordinary,
    "aleph" "ℵ" Ordinary,
    "hbar" "ℏ" Ordinary,
    "ell" "ℓ" Ordinary,
    "Re" "ℜ" Ordinary,
    "Im" "ℑ" Ordinary,
    // Symbols.
    "infinity" "∞" Ordinary,
    "partial" "∂" Ordinary,
    "nabla" "∇" Ordinary,
    "forall" "∀" Ordinary,
    "exists" "∃" Ordinary,
    "nexists" "∄" Ordinary,
    "emptyset" "∅" Ordinary,
    "angle" "∠" Ordinary,
    "degree" "°" Ordinary,
    "top" "⊤" Ordinary,
    "bot" "⊥" Ordinary,
    "cdots" "⋯" Ordinary,
    "vdots" "⋮" Ordinary,
    "ddots" "⋱" Ordinary,
    "therefore" "∴" Ordinary,
    "because" "∵" Ordinary,
    "not" "¬" Ordinary,
    "dagger" "†" Ordinary,
    // Functions.
    "sin" "sin" Function,
    "cos" "cos" Function,
    "tan" "tan" Function,
    "cot" "cot" Function,
    "sec" "sec" Function,
    "csc" "csc" Function,
    "arcsin" "arcsin" Function,
    "arccos" "arccos" Function,
    "arctan" "arctan" Function,
    "sinh" "sinh" Function,
    "cosh" "cosh" Function,
    "tanh" "tanh" Function,
    "coth" "coth" Function,
    "log" "log" Function,
    "ln" "ln" Function,
    "lg" "lg" Function,
    "exp" "exp" Function,
    "det" "det" Function,
    "dim" "dim" Function,
    "ker" "ker" Function,
    "deg" "deg" Function,
    "gcd" "gcd" Function,
    "lcm" "lcm" Function,
    "hom" "hom" Function,
    "arg" "arg" Function,
    "sgn" "sgn" Function,
    "tr" "tr" Function,
    "Pr" "Pr" Function,
    // Explicit products.
    "times" "×" Product,
    "div" "÷" Product,
    "circ" "∘" Product,
    "ast" "∗" Product,
    "star" "⋆" Product,
    "otimes" "⊗" Product,
    "odot" "⊙" Product,
    "mod" "mod" Product,
    // Sum operators.
    "pm" "±" Sum,
    "mp" "∓" Sum,
    "cup" "∪" Sum,
    "cap" "∩" Sum,
    "setminus" "∖" Sum,
    "wedge" "∧" Sum,
    "vee" "∨" Sum,
    "oplus" "⊕" Sum,
    "ominus" "⊖" Sum,
    // Relations.
    "approx" "≈" Relation,
    "equiv" "≡" Relation,
    "sim" "∼" Relation,
    "simeq" "≃" Relation,
    "cong" "≅" Relation,
    "propto" "∝" Relation,
    "ll" "≪" Relation,
    "gg" "≫" Relation,
    "prec" "≺" Relation,
    "succ" "≻" Relation,
    "in" "∈" Relation,
    "notin" "∉" Relation,
    "ni" "∋" Relation,
    "subset" "⊂" Relation,
    "subseteq" "⊆" Relation,
    "supset" "⊃" Relation,
    "supseteq" "⊇" Relation,
    "perp" "⊥" Relation,
    "parallel" "∥" Relation,
    "vdash" "⊢" Relation,
    "models" "⊨" Relation,
    // Arrows.
    "mapsto" "↦" Arrow,
    "Leftarrow" "⇐" Arrow,
    "uparrow" "↑" Arrow,
    "downarrow" "↓" Arrow,
    "hookrightarrow" "↪" Arrow,
    "rightleftharpoons" "⇌" Arrow,
    // N-ary operators.
    "sum" "∑" Large,
    "prod" "∏" Large,
    "coprod" "∐" Large,
    "int" "∫" Large,
    "iint" "∬" Large,
    "iiint" "∭" Large,
    "oint" "∮" Large,
    "bigcup" "⋃" Large,
    "bigcap" "⋂" Large,
    "bigvee" "⋁" Large,
    "bigwedge" "⋀" Large,
    "bigoplus" "⨁" Large,
    "bigotimes" "⨂" Large,
    // Limit operators.
    "lim" "lim" Limit,
    "limsup" "lim sup" Limit,
    "liminf" "lim inf" Limit,
    "max" "max" Limit,
    "min" "min" Limit,
    "sup" "sup" Limit,
    "inf" "inf" Limit,
    "argmax" "arg max" Limit,
    "argmin" "arg min" Limit,
    // Structures.
    "sqrt" "" Structure(Structure::Sqrt),
    "root" "" Structure(Structure::Root),
    "abs" "" Structure(Structure::Abs),
    "norm" "" Structure(Structure::Norm),
    "floor" "" Structure(Structure::Floor),
    "ceil" "" Structure(Structure::Ceil),
    "binom" "" Structure(Structure::Binom),
    "vec" "" Structure(Structure::Vec),
    "mat" "" Structure(Structure::Mat),
    "cases" "" Structure(Structure::Cases),
    "hat" "" Structure(Structure::Accent('\u{302}')),
    "bar" "" Structure(Structure::Accent('\u{304}')),
    "tilde" "" Structure(Structure::Accent('\u{303}')),
    "dot" "" Structure(Structure::Accent('\u{307}')),
    "ddot" "" Structure(Structure::Accent('\u{308}')),
    "arrow" "" Structure(Structure::Accent('\u{20D7}')),
    "bold" "" Structure(Structure::Style(Style::Bold)),
    "bb" "" Structure(Structure::Style(Style::DoubleStruck)),
    "cal" "" Structure(Structure::Style(Style::Calligraphic)),
    "frak" "" Structure(Structure::Style(Style::Fraktur)),
    "d" "" Structure(Structure::Differential),
    "gap" "" Structure(Structure::Gap),
];

/// The entry `@name` names. `@dx`-style shorthands are not entries.
pub fn named(name: &str) -> Option<&'static Entry> {
    NAMED.iter().find(|e| e.name == name)
}

/// The ASCII operator `src` starts with, longest first.
pub fn ascii_at(src: &str) -> Option<&'static Entry> {
    ASCII.iter().find(|e| src.starts_with(e.name))
}

/// The entry `name` (ASCII spelling or name), for messages and tests.
pub fn any(name: &str) -> Option<&'static Entry> {
    ASCII.iter().find(|e| e.name == name).or_else(|| named(name))
}

/// How to write the character `c`: `@alpha` for α, `<=` for ≤.
pub fn spelling_of(c: char) -> Option<String> {
    let mut buf = [0; 4];
    let s = &*c.encode_utf8(&mut buf);
    ASCII
        .iter()
        .find(|e| e.text == s && e.name != s)
        .map(|e| e.name.to_owned())
        .or_else(|| NAMED.iter().find(|e| e.text == s).map(|e| format!("@{}", e.name)))
}

/// Whether `@name` is a differential shorthand: `d` and one ASCII letter.
pub fn differential_shorthand(name: &str) -> Option<char> {
    let b = name.as_bytes();
    (b.len() == 2 && b[0] == b'd' && b[1].is_ascii_alphabetic()).then(|| b[1] as char)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_never_shorthands() {
        for (i, e) in NAMED.iter().enumerate() {
            assert!(NAMED[..i].iter().all(|o| o.name != e.name), "{} twice", e.name);
            assert!(differential_shorthand(e.name).is_none(), "{} clashes with a differential", e.name);
            assert!(e.name.bytes().all(|b| b.is_ascii_alphabetic()), "{}", e.name);
        }
    }

    #[test]
    fn ascii_is_longest_first() {
        for (i, e) in ASCII.iter().enumerate() {
            assert!(ASCII[..i].iter().all(|o| !e.name.starts_with(o.name)), "{} after a prefix", e.name);
        }
    }

    #[test]
    fn spellings() {
        assert_eq!(spelling_of('α').as_deref(), Some("@alpha"));
        assert_eq!(spelling_of('≤').as_deref(), Some("<="));
        assert_eq!(spelling_of('∑').as_deref(), Some("@sum"));
        assert_eq!(spelling_of('é'), None);
        assert_eq!(differential_shorthand("dx"), Some('x'));
        assert_eq!(differential_shorthand("dot"), None);
    }
}
