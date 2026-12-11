//! Evaluating formulas: real functions of `x`, as numbers.
//!
//! A formula is checked once, into a tree of what to compute, or into what
//! keeps it from being evaluated; then it is evaluated at any `x`. Checking
//! reads the same tree that drawing does: what a formula means is what it
//! shows.
//!
//! [`Functions`] holds functions of `x`, each defined in terms of `x`,
//! `@pi`, `@e` and the functions defined before it: `f(x) = x^2`, then
//! `g(x) = f(x) + 1`. A definition can't use itself, or one after it, so
//! no function depends on itself.
//!
//! Evaluating gives a finite number or nothing: nothing where the formula
//! has no real, finite value at that `x` (`@ln(-1)`, `1/0`, an overflow).
//! That is never an error: a formula is invalid only for what [`Functions::define`]
//! reports.
//!
//! The cost of evaluating a function at one `x` is bounded: see
//! [`MAX_COST`].

use super::ast::{Expr, ExprKind, Op, Postfix};
use super::library::{Class, Entry, Structure};
use crate::Diagnostic;

/// The most operations a function takes to evaluate at one `x`, those of
/// the functions it uses included. It keeps a short definition from
/// costing much: `g(x) = f(x+1) + f(x+2)`, `h(x) = g(x+1) + g(x+2)` … double
/// at each step.
pub const MAX_COST: u64 = 1_000;

/// Functions of `x`, each defined in terms of those before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Functions {
    defined: Vec<Function>,
}

#[derive(Clone, Debug, PartialEq)]
struct Function {
    name: char,
    /// What it computes; `None` if its definition is invalid.
    body: Option<Node>,
    /// The operations evaluating it at one `x` takes, saturating.
    cost: u64,
}

/// What a formula computes.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Number(f64),
    X,
    Neg(Box<Node>),
    Add(Box<Node>, Box<Node>),
    Sub(Box<Node>, Box<Node>),
    Mul(Box<Node>, Box<Node>),
    Div(Box<Node>, Box<Node>),
    Pow(Box<Node>, Box<Node>),
    /// The logarithm of the second to the base of the first.
    Log(Box<Node>, Box<Node>),
    /// The first-th root of the second.
    Root(Box<Node>, Box<Node>),
    Unary(Unary, Box<Node>),
    /// The function defined `n`th, applied.
    Defined(usize, Box<Node>),
}

/// The functions of one argument the library names, and its structures
/// that are functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unary {
    Sin,
    Cos,
    Tan,
    Cot,
    Sec,
    Csc,
    Arcsin,
    Arccos,
    Arctan,
    Sinh,
    Cosh,
    Tanh,
    Coth,
    Exp,
    Ln,
    Lg,
    Sgn,
    Sqrt,
    Abs,
    Floor,
    Ceil,
}

impl Unary {
    fn named(name: &str) -> Option<Unary> {
        use Unary::*;
        Some(match name {
            "sin" => Sin,
            "cos" => Cos,
            "tan" => Tan,
            "cot" => Cot,
            "sec" => Sec,
            "csc" => Csc,
            "arcsin" => Arcsin,
            "arccos" => Arccos,
            "arctan" => Arctan,
            "sinh" => Sinh,
            "cosh" => Cosh,
            "tanh" => Tanh,
            "coth" => Coth,
            "exp" => Exp,
            "ln" => Ln,
            "lg" => Lg,
            "sgn" => Sgn,
            _ => return None,
        })
    }

    /// Its value at `v`, NaN or infinite where it has no real finite one.
    fn at(self, v: f64) -> f64 {
        use Unary::*;
        match self {
            Sin => v.sin(),
            Cos => v.cos(),
            Tan => v.tan(),
            Cot => v.cos() / v.sin(),
            Sec => 1.0 / v.cos(),
            Csc => 1.0 / v.sin(),
            Arcsin => v.asin(),
            Arccos => v.acos(),
            Arctan => v.atan(),
            Sinh => v.sinh(),
            Cosh => v.cosh(),
            Tanh => v.tanh(),
            // Not `cosh / sinh`, which overflow, both, far from 0.
            Coth => 1.0 / v.tanh(),
            Exp => v.exp(),
            Ln if v > 0.0 => v.ln(),
            Lg if v > 0.0 => v.log10(),
            Ln | Lg => f64::NAN,
            Sgn if v > 0.0 => 1.0,
            Sgn if v < 0.0 => -1.0,
            Sgn => 0.0,
            Sqrt if v >= 0.0 => v.sqrt(),
            Sqrt => f64::NAN,
            Abs => v.abs(),
            Floor => v.floor(),
            Ceil => v.ceil(),
        }
    }
}

impl Functions {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many functions are defined.
    pub fn len(&self) -> usize {
        self.defined.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defined.is_empty()
    }

    /// The name of the function defined `n`th.
    pub fn name(&self, n: usize) -> char {
        self.defined[n].name
    }

    /// Defines `name(x)` as `body`, parsed from `src`, in terms of `x` and
    /// the functions defined so far; `later` are the names defined after
    /// it, which it can't use yet. What keeps it from being evaluated is
    /// returned, its spans in `src`; it is defined all the same, so that
    /// those after it may name it, but has no value anywhere.
    pub fn define(&mut self, name: char, src: &str, body: &Expr, later: &[char]) -> Vec<Diagnostic> {
        let mut check = Check { src, name, functions: self, later, parts: 0, out: Vec::new() };
        let node = check.expr(body);
        let (too_long, mut out) = (check.parts > MAX_COST, check.out);
        let cost = match &node {
            Some(n) if !too_long => self.operations(n),
            _ => 0,
        };
        let over = match too_long {
            true => Some(format!("more than {MAX_COST}")),
            false => (out.is_empty() && cost > MAX_COST).then(|| cost.to_string()),
        };
        let node = match over {
            Some(cost) => {
                let d = Diagnostic::error(
                    body.span.clone(),
                    format!("`{name}` takes {cost} operations to evaluate at each x, and at most {MAX_COST} may be"),
                );
                out.push(d.help("use the functions above it fewer times, or write it more simply"));
                None
            }
            None => node.filter(|_| out.is_empty()),
        };
        self.defined.push(Function { name, body: node, cost });
        out
    }

    /// The operations evaluating the function defined `n`th at one `x`
    /// takes, those of the functions it uses included; 0 for one whose
    /// definition is invalid.
    pub fn cost(&self, n: usize) -> u64 {
        match self.defined[n].body {
            Some(_) => self.defined[n].cost,
            None => 0,
        }
    }

    /// The operations `n` takes at one `x`: one for each part, and the
    /// cost of each function it applies.
    fn operations(&self, n: &Node) -> u64 {
        match n {
            Node::Number(_) | Node::X => 1,
            Node::Neg(a) | Node::Unary(_, a) => self.operations(a).saturating_add(1),
            Node::Add(a, b)
            | Node::Sub(a, b)
            | Node::Mul(a, b)
            | Node::Div(a, b)
            | Node::Pow(a, b)
            | Node::Log(a, b)
            | Node::Root(a, b) => self.operations(a).saturating_add(self.operations(b)).saturating_add(1),
            Node::Defined(f, a) => self.operations(a).saturating_add(self.defined[*f].cost).saturating_add(1),
        }
    }

    /// The value of the function defined `n`th at `x`: `None` where it has
    /// no real finite value, at any step, or its definition is invalid.
    pub fn evaluate(&self, n: usize, x: f64) -> Option<f64> {
        let body = self.defined.get(n)?.body.as_ref()?;
        finite(x)?;
        self.at(body, x)
    }

    fn at(&self, n: &Node, x: f64) -> Option<f64> {
        let v = match n {
            Node::Number(v) => *v,
            Node::X => x,
            Node::Neg(a) => -self.at(a, x)?,
            Node::Add(a, b) => self.at(a, x)? + self.at(b, x)?,
            Node::Sub(a, b) => self.at(a, x)? - self.at(b, x)?,
            Node::Mul(a, b) => self.at(a, x)? * self.at(b, x)?,
            Node::Div(a, b) => self.at(a, x)? / self.at(b, x)?,
            Node::Pow(a, b) => power(self.at(a, x)?, self.at(b, x)?),
            Node::Log(b, a) => {
                let (b, a) = (self.at(b, x)?, self.at(a, x)?);
                if b <= 0.0 || b == 1.0 || a <= 0.0 { f64::NAN } else { a.ln() / b.ln() }
            }
            Node::Root(n, a) => root(self.at(n, x)?, self.at(a, x)?),
            Node::Unary(f, a) => f.at(self.at(a, x)?),
            Node::Defined(f, a) => {
                let v = self.at(a, x)?;
                return self.at(self.defined[*f].body.as_ref()?, v);
            }
        };
        finite(v)
    }
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// `b^e`: of a negative `b`, only for a whole `e`.
fn power(b: f64, e: f64) -> f64 {
    if b < 0.0 && e.fract() != 0.0 { f64::NAN } else { b.powf(e) }
}

/// The `n`th root of `v`: of a negative `v`, only for an odd whole `n`.
fn root(n: f64, v: f64) -> f64 {
    if n == 0.0 {
        f64::NAN
    } else if v >= 0.0 {
        v.powf(1.0 / n)
    } else if n.fract() == 0.0 && n % 2.0 != 0.0 {
        -(-v).powf(1.0 / n)
    } else {
        f64::NAN
    }
}

/// Checking a definition: its tree into a [`Node`], and what keeps it from
/// being one into `out`.
struct Check<'a> {
    src: &'a str,
    /// The function being defined.
    name: char,
    functions: &'a Functions,
    later: &'a [char],
    /// The parts of the formula checked so far that are operations: all
    /// but brackets and signs, so that they are never more than its cost.
    /// Past [`MAX_COST`] it costs more than may be, and is checked no
    /// further: a long sum, `x + x + …`, never becomes a tree too deep to
    /// walk.
    parts: u64,
    out: Vec<Diagnostic>,
}

impl Check<'_> {
    fn text(&self, e: &Expr) -> &str {
        &self.src[e.span.clone()]
    }

    fn fail(&mut self, d: Diagnostic) -> Option<Node> {
        self.out.push(d);
        None
    }

    /// That `e` has no numeric meaning, or none yet.
    fn cannot(&mut self, e: &Expr, yet: bool) -> Option<Node> {
        let text = self.text(e).to_owned();
        let shown = if text.chars().count() > 24 { "this".to_owned() } else { format!("`{text}`") };
        let message =
            if yet { format!("{shown} can't be evaluated yet") } else { format!("{shown} can't be evaluated") };
        self.fail(Diagnostic::error(e.span.clone(), message))
    }

    /// Both of `a` and `b`, each checked, so that what is wrong with either
    /// is found.
    fn both(&mut self, a: &Expr, b: &Expr, f: fn(Box<Node>, Box<Node>) -> Node) -> Option<Node> {
        let (a, b) = (self.expr(a), self.expr(b));
        Some(f(Box::new(a?), Box::new(b?)))
    }

    fn expr(&mut self, e: &Expr) -> Option<Node> {
        if !matches!(e.kind, ExprKind::Group(_) | ExprKind::Fenced { .. } | ExprKind::Signed { .. }) {
            self.parts += 1;
            if self.parts > MAX_COST {
                return None;
            }
        }
        match &e.kind {
            ExprKind::Number(n) => match n.parse::<f64>().ok().filter(|v| v.is_finite()) {
                Some(v) => Some(Node::Number(v)),
                None => self.fail(Diagnostic::error(e.span.clone(), "this number is too large to compute with")),
            },
            ExprKind::Letter('x') => Some(Node::X),
            ExprKind::Letter(c) => self.letter(e, *c),
            ExprKind::Symbol(entry) => match (entry.name, entry.class) {
                ("pi", _) => Some(Node::Number(std::f64::consts::PI)),
                ("e", _) => Some(Node::Number(std::f64::consts::E)),
                ("log", _) => {
                    let d = Diagnostic::error(e.span.clone(), "`@log` is applied with its base");
                    self.fail(d.help("write `@log_b(x)` for base b, or `@ln(x)` or `@lg(x)`"))
                }
                (name, Class::Function) if Unary::named(name).is_some() => {
                    let d =
                        Diagnostic::error(e.span.clone(), format!("`@{name}` is applied to what `(…)` after it holds"));
                    self.fail(d.help(format!("write `@{name}(x)`")))
                }
                (_, Class::Function | Class::Limit | Class::Large) => self.cannot(e, true),
                _ => self.cannot(e, false),
            },
            ExprKind::Juxt(items) => {
                let mut nodes = Vec::new();
                for item in items {
                    nodes.push(self.expr(item));
                }
                let mut nodes = nodes.into_iter().collect::<Option<Vec<_>>>()?.into_iter();
                let first = nodes.next()?;
                Some(nodes.fold(first, |a, b| Node::Mul(Box::new(a), Box::new(b))))
            }
            ExprKind::Frac { num, den } => self.both(num, den, Node::Div),
            ExprKind::Scripts { base, sub: None, sup: Some(sup) } => self.both(base, sup, Node::Pow),
            ExprKind::Scripts { base, sub: Some(_), .. } if matches!(base.kind, ExprKind::Letter(_)) => {
                let d = Diagnostic::error(e.span.clone(), format!("`{}` isn't defined", self.text(e)));
                self.fail(d.help("use `x` and the functions defined above"))
            }
            ExprKind::Scripts { .. } | ExprKind::Postfix { .. } => self.cannot(e, true),
            ExprKind::Signed { sign, operand } => match sign.entry.name {
                "+" => self.expr(operand),
                "-" => Some(Node::Neg(Box::new(self.expr(operand)?))),
                _ => self.cannot(e, true),
            },
            ExprKind::Group(inner) => self.expr(inner),
            ExprKind::Fenced { .. } => self.bracket(e),
            ExprKind::Apply { head, arg } => self.apply(e, head, arg),
            ExprKind::Call { entry, rows } => self.call(e, entry, rows),
            ExprKind::Infix { first: Some(first), rest } => self.infix(first, rest),
            ExprKind::Large { .. } | ExprKind::Differential(_) => self.cannot(e, true),
            ExprKind::Infix { first: None, .. } | ExprKind::Text(_) | ExprKind::Escape(_) | ExprKind::Lone(_) => {
                self.cannot(e, false)
            }
            // A parse error, reported where the formula is parsed.
            ExprKind::Error => None,
        }
    }

    /// A structure applied to its arguments, `rows`, as `e` writes it:
    /// `@sqrt(x)`, `@root(3, x)`, `@abs(x)`.
    fn call(&mut self, e: &Expr, entry: &Entry, rows: &[Vec<Expr>]) -> Option<Node> {
        let (Class::Structure(s), [row]) = (entry.class, rows) else { return self.cannot(e, true) };
        let unary = match (s, row.as_slice()) {
            (Structure::Root, [n, v]) => return self.both(n, v, Node::Root),
            (Structure::Sqrt, [_]) => Unary::Sqrt,
            (Structure::Abs, [_]) => Unary::Abs,
            (Structure::Floor, [_]) => Unary::Floor,
            (Structure::Ceil, [_]) => Unary::Ceil,
            _ => return self.cannot(e, true),
        };
        Some(Node::Unary(unary, Box::new(self.expr(&row[0])?)))
    }

    /// `first`, then each operator and operand of `rest`, left to right.
    fn infix(&mut self, first: &Expr, rest: &[(Op, Expr)]) -> Option<Node> {
        let mut acc = self.expr(first);
        for (op, operand) in rest {
            let f: fn(Box<Node>, Box<Node>) -> Node = match (op.entry.class, op.entry.name) {
                (Class::Sum, "+") => Node::Add,
                (Class::Sum, "-") => Node::Sub,
                (Class::Product, "*" | "times") => Node::Mul,
                (Class::Product, "div") => Node::Div,
                (Class::Sum | Class::Product, _) => {
                    let d = Diagnostic::error(
                        op.span.clone(),
                        format!("`{}` can't be evaluated yet", self.src[op.span.clone()].to_owned()),
                    );
                    self.out.push(d);
                    acc = None;
                    continue;
                }
                _ => {
                    let what = &self.src[op.span.clone()];
                    let d = Diagnostic::error(op.span.clone(), format!("`{what}` can't be evaluated"));
                    self.out.push(d.help("a function's value is one expression, with no relation, arrow or `,`"));
                    return None;
                }
            };
            let b = self.expr(operand);
            acc = match (acc, b) {
                (Some(a), Some(b)) => Some(f(Box::new(a), Box::new(b))),
                _ => None,
            };
        }
        acc
    }

    /// A letter alone: `x`'s value, or a function's name, applied or not.
    fn letter(&mut self, e: &Expr, c: char) -> Option<Node> {
        if c == self.name {
            let d = Diagnostic::error(e.span.clone(), format!("`{c}` is defined in terms of itself"));
            return self.fail(d.help("a function uses `x` and the functions defined above it"));
        }
        if self.functions.defined.iter().any(|f| f.name == c) {
            let d = Diagnostic::error(e.span.clone(), format!("`{c}` is a function, applied to its argument"));
            return self.fail(d.help(format!("write `{c}(x)`")));
        }
        if self.later.contains(&c) {
            let d = Diagnostic::error(e.span.clone(), format!("`{c}` is defined below"));
            return self.fail(d.help(format!("define `{c}` above this line")));
        }
        let d = Diagnostic::error(e.span.clone(), format!("`{c}` isn't defined"));
        let help = if c == 'e' {
            "write `@e` for Euler's number"
        } else {
            "a function uses `x`, `@pi`, `@e` and the functions defined above it"
        };
        self.fail(d.help(help))
    }

    /// What `(…)` or `[…]` holds: one expression.
    fn bracket(&mut self, e: &Expr) -> Option<Node> {
        let ExprKind::Fenced { open, close, body } = &e.kind else { return self.cannot(e, true) };
        if !matches!((open, close), ('(', ')') | ('[', ']')) {
            return self.cannot(e, false);
        }
        match body {
            Some(b) if is_list(b) => {
                let d = Diagnostic::error(e.span.clone(), "brackets here hold one expression");
                self.fail(d.help("write one value, without `,`"))
            }
            Some(b) => self.expr(b),
            None => self.fail(Diagnostic::error(e.span.clone(), "empty brackets have no value")),
        }
    }

    /// The function `head` applied to what `arg`, its `(…)`, holds.
    fn apply(&mut self, e: &Expr, head: &Expr, arg: &Expr) -> Option<Node> {
        let name = self.text(head).to_owned();
        let one = |c: &mut Self| -> Option<Node> {
            match &arg.kind {
                ExprKind::Fenced { close: ')', body: Some(b), .. } if !is_list(b) => c.expr(b),
                ExprKind::Fenced { close: ')', .. } => {
                    let d = Diagnostic::error(arg.span.clone(), format!("`{name}` takes one argument"));
                    c.fail(d.help(format!("write `{name}(x)`")))
                }
                _ => c.cannot(arg, false),
            }
        };
        match &head.kind {
            ExprKind::Symbol(entry) => match Unary::named(entry.name) {
                Some(f) => Some(Node::Unary(f, Box::new(one(self)?))),
                None => {
                    if entry.name == "log" {
                        let d = Diagnostic::error(head.span.clone(), "`@log` is applied with its base");
                        return self.fail(d.help("write `@log_b(x)` for base b, or `@ln(x)` or `@lg(x)`"));
                    }
                    let d = Diagnostic::error(head.span.clone(), format!("`{name}` can't be evaluated yet"));
                    self.fail(d)
                }
            },
            // `@log_b(…)`: the one script on a function's name that is
            // evaluated, its base.
            ExprKind::Scripts { base, sub: Some(b), sup: None } if matches!(base.kind, ExprKind::Symbol(entry) if entry.name == "log") =>
            {
                let (b, v) = (self.expr(b), one(self));
                Some(Node::Log(Box::new(b?), Box::new(v?)))
            }
            ExprKind::Scripts { base, sup: Some(sup), sub: None } => {
                let what = format!("a power of a function, `{name}(…)`,");
                let d = Diagnostic::error(head.span.clone(), format!("{what} can't be evaluated yet"));
                let (base, power) = (self.text(base).to_owned(), self.text(sup).to_owned());
                let inner = match &arg.kind {
                    ExprKind::Fenced { body: Some(b), .. } => self.text(b).to_owned(),
                    _ => "x".to_owned(),
                };
                self.fail(d.help(format!("write `{base}({inner})^{power}`, the power after the brackets")))
            }
            ExprKind::Postfix { op: Postfix::Primes(_), .. } => {
                let d =
                    Diagnostic::error(head.span.clone(), format!("a derivative, `{name}(…)`, can't be evaluated yet"));
                self.fail(d)
            }
            ExprKind::Scripts { .. } | ExprKind::Postfix { .. } => {
                let d = Diagnostic::error(head.span.clone(), format!("`{name}(…)` can't be evaluated yet"));
                self.fail(d)
            }
            ExprKind::Letter(c) if *c == self.name => {
                let d = Diagnostic::error(head.span.clone(), format!("`{c}` is defined in terms of itself"));
                self.fail(d.help("a function uses `x` and the functions defined above it"))
            }
            ExprKind::Letter(c) => match self.functions.defined.iter().position(|f| f.name == *c) {
                Some(f) => Some(Node::Defined(f, Box::new(one(self)?))),
                None => self.letter(head, *c),
            },
            _ => self.cannot(e, true),
        }
    }
}

/// Whether `e` is a list: items joined by `,`.
fn is_list(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Infix { rest, .. } if rest.first().is_some_and(|(op, _)| op.entry.class == Class::Separator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Mode, parse_with};

    /// Functions defined by `lines`, `name(x) = body` each, with what each
    /// definition reports.
    fn defined(lines: &[&str]) -> (Functions, Vec<Vec<String>>) {
        let names: Vec<char> = lines.iter().map(|l| l.chars().next().unwrap()).collect();
        let mut functions = Functions::new();
        let mut reported = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let body = &line[line.find('=').unwrap() + 1..];
            let parsed = parse_with(body, Mode::Inline, &names[..=n]);
            assert!(parsed.is_ok(), "{line}: {:?}", parsed.diagnostics);
            let d = functions.define(names[n], body, &parsed.formula.lines[0].expr, &names[n + 1..]);
            let shown = |d: &Diagnostic| match &d.help {
                Some(h) => format!("{}: {}; {h}", &body[d.span.clone()], d.message),
                None => format!("{}: {}", &body[d.span.clone()], d.message),
            };
            reported.push(d.iter().map(shown).collect());
        }
        (functions, reported)
    }

    /// The value of `f(x) = body` at `x`.
    fn value(body: &str, x: f64) -> Option<f64> {
        let (f, reported) = defined(&[&format!("f(x) = {body}")]);
        assert!(reported[0].is_empty(), "{body}: {reported:?}");
        f.evaluate(0, x)
    }

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() <= 1e-12 * b.abs().max(1.0))
    }

    #[test]
    fn formulas_evaluate_as_they_read() {
        let cases: &[(&str, f64, f64)] = &[
            ("x^2", 3.0, 9.0),
            ("2x + 1", 3.0, 7.0),
            ("x/2 - 1", 3.0, 0.5),
            ("-x", 3.0, -3.0),
            ("+x", 3.0, 3.0),
            ("x * 2", 3.0, 6.0),
            ("x @times 2", 3.0, 6.0),
            ("x @div 2", 3.0, 1.5),
            ("1 - 2 + 3", 0.0, 2.0),
            ("2(x+1)", 1.0, 4.0),
            ("[x+1]^2", 1.0, 4.0),
            ("@(x+1)/2", 1.0, 1.0),
            ("@sin(@pi/2)", 0.0, 1.0),
            ("@sin(x)^2 + @cos(x)^2", 0.7, 1.0),
            ("@e^x", 1.0, std::f64::consts::E),
            ("@exp(x)", 0.0, 1.0),
            ("@ln(@e)", 0.0, 1.0),
            ("@lg(100)", 0.0, 2.0),
            ("@log_2(x)", 8.0, 3.0),
            ("@log_@(10)(1000)", 0.0, 3.0),
            ("@sqrt(x)", 4.0, 2.0),
            ("@root(3, x)", -8.0, -2.0),
            ("@root(2, x)", 9.0, 3.0),
            ("@abs(x)", -3.0, 3.0),
            ("@floor(x)", -1.5, -2.0),
            ("@ceil(x)", -1.5, -1.0),
            ("@sgn(x)", 0.0, 0.0),
            ("@sgn(x)", -0.1, -1.0),
            ("x^3", -2.0, -8.0),
            ("x^-1", 4.0, 0.25),
            ("2^@sin(x)", std::f64::consts::FRAC_PI_2, 2.0),
            ("@e^-@ln(x)", 4.0, 0.25),
            ("@cot(x)", std::f64::consts::FRAC_PI_4, 1.0),
            ("@sec(0) + @csc(@pi/2)", 0.0, 2.0),
            ("@tanh(0) + @cosh(0) + @sinh(0)", 0.0, 1.0),
            ("@coth(x)", 1.0, 1.0 / 1f64.tanh()),
            // Where `cosh` and `sinh` overflow.
            ("@coth(x)", 800.0, 1.0),
            ("@coth(x)", -800.0, -1.0),
            ("@arcsin(1) + @arccos(1) + @arctan(0)", 0.0, std::f64::consts::FRAC_PI_2),
        ];
        for &(body, x, want) in cases {
            assert!(near(value(body, x), want), "{body} at {x}: {:?}, not {want}", value(body, x));
        }
    }

    #[test]
    fn where_there_is_no_real_finite_value_there_is_none() {
        let cases: &[(&str, f64)] = &[
            ("@ln(x)", -1.0),
            ("@ln(x)", 0.0),
            ("@lg(x)", -1.0),
            ("@log_2(x)", 0.0),
            ("@log_1(x)", 2.0),
            ("@log_@(-2)(x)", 2.0),
            ("1/x", 0.0),
            ("1/(1/x)", 0.0),
            ("@sqrt(x)", -1.0),
            ("x^0.5", -1.0),
            ("x^-1", 0.0),
            ("@root(2, x)", -4.0),
            ("@root(0, x)", 4.0),
            ("@root(2.5, x)", -4.0),
            ("@arcsin(x)", 2.0),
            ("@arccos(x)", -2.0),
            ("@cot(x)", 0.0),
            ("@coth(x)", 0.0),
            ("@exp(x)", 1000.0),
            ("x * x", 1e200),
            ("x + x", f64::MAX),
            ("x", f64::INFINITY),
            ("x", f64::NAN),
        ];
        for &(body, x) in cases {
            assert_eq!(value(body, x), None, "{body} at {x}");
        }
        assert_eq!(value("x - x", f64::MAX), Some(0.0), "extremes that stay finite are values");
        assert_eq!(value("x / 2", f64::MIN_POSITIVE / 2.0), Some(f64::MIN_POSITIVE / 4.0), "subnormals too");
    }

    #[test]
    fn functions_use_those_defined_above_them() {
        let (f, reported) = defined(&["f(x) = x^2", "g(x) = f(x) + 1", "h(x) = g(f(x)) - f(2)"]);
        assert!(reported.iter().all(Vec::is_empty), "{reported:?}");
        assert_eq!(f.evaluate(2, 2.0), Some(17.0 - 4.0));
        assert_eq!((f.len(), f.name(1)), (3, 'g'));
        let (f, _) = defined(&["f(x) = @ln(x)", "g(x) = f(x - 1)"]);
        assert_eq!(f.evaluate(1, 1.0), None, "undefined inside a function used");
        assert!(near(f.evaluate(1, 3.0), 2f64.ln()));
    }

    #[test]
    fn what_cant_be_evaluated_is_reported() {
        let errors = |lines: &[&str]| defined(lines).1.into_iter().flatten().collect::<Vec<_>>();
        let one = |body: &str| errors(&[&format!("f(x) = {body}")]);
        assert_eq!(
            one("f(x) + 1"),
            ["f: `f` is defined in terms of itself; a function uses `x` and the functions defined above it"]
        );
        assert_eq!(
            one("2f"),
            ["f: `f` is defined in terms of itself; a function uses `x` and the functions defined above it"]
        );
        assert_eq!(
            one("y + 1"),
            ["y: `y` isn't defined; a function uses `x`, `@pi`, `@e` and the functions defined above it"]
        );
        assert_eq!(one("e^x"), ["e: `e` isn't defined; write `@e` for Euler's number"]);
        assert_eq!(errors(&["f(x) = h(x)", "h(x) = x"]), ["h: `h` is defined below; define `h` above this line"]);
        assert_eq!(errors(&["g(x) = x", "f(x) = g"]), ["g: `g` is a function, applied to its argument; write `g(x)`"]);
        assert_eq!(one("@sin x"), ["@sin: `@sin` is applied to what `(…)` after it holds; write `@sin(x)`"]);
        assert_eq!(
            one("@log(x)"),
            ["@log: `@log` is applied with its base; write `@log_b(x)` for base b, or `@ln(x)` or `@lg(x)`"]
        );
        assert_eq!(
            one("@sin^2(x+1)"),
            [
                "@sin^2: a power of a function, `@sin^2(…)`, can't be evaluated yet; write `@sin(x+1)^2`, the power after the brackets"
            ]
        );
        assert_eq!(errors(&["g(x) = x", "f(x) = g'(x)"]), ["g': a derivative, `g'(…)`, can't be evaluated yet"]);
        assert_eq!(one("@sin_2(x)"), ["@sin_2: `@sin_2(…)` can't be evaluated yet"]);
        assert_eq!(one("@log_2^3(x)"), ["@log_2^3: `@log_2^3(…)` can't be evaluated yet"]);
        assert_eq!(one("x_1"), ["x_1: `x_1` isn't defined; use `x` and the functions defined above"]);
        assert_eq!(one("@sum_i x"), ["@sum_i x: `@sum_i x` can't be evaluated yet"]);
        assert_eq!(one("x!"), ["x!: `x!` can't be evaluated yet"]);
        assert_eq!(one("@max(x, 1)"), ["@max: `@max` can't be evaluated yet"]);
        assert_eq!(one("@binom(x, 2)"), ["@binom(x, 2): `@binom(x, 2)` can't be evaluated yet"]);
        assert_eq!(one("@cases(1, x > 0; 0, \"else\")").len(), 1);
        assert_eq!(one("@infinity"), ["@infinity: `@infinity` can't be evaluated"]);
        assert_eq!(
            one("x = 1"),
            ["=: `=` can't be evaluated; a function's value is one expression, with no relation, arrow or `,`"]
        );
        assert_eq!(
            one("x, 1"),
            [",: `,` can't be evaluated; a function's value is one expression, with no relation, arrow or `,`"]
        );
        assert_eq!(one("x @pm 1"), ["@pm: `@pm` can't be evaluated yet"]);
        assert_eq!(one("\"t\" x"), ["\"t\": `\"t\"` can't be evaluated"]);
        assert_eq!(one("{x}"), ["{x}: `{x}` can't be evaluated"]);
        assert_eq!(one("(x, 1)"), ["(x, 1): brackets here hold one expression; write one value, without `,`"]);
        assert_eq!(one("()"), ["(): empty brackets have no value"]);
        assert_eq!(one("@sin(x, 1)"), ["(x, 1): `@sin` takes one argument; write `@sin(x)`"]);
        assert_eq!(errors(&["g(x) = x", "f(x) = g()"]), ["(): `g` takes one argument; write `g(x)`"]);
        assert_eq!(one("y + z").len(), 2, "each is reported");
        assert_eq!(one(&"9".repeat(400)), [format!("{}: this number is too large to compute with", "9".repeat(400))]);
        // A function that can't be evaluated is still defined, with no value.
        let (f, reported) = defined(&["f(x) = y", "g(x) = f(x) + 1"]);
        assert_eq!((reported[0].len(), reported[1].len()), (1, 0));
        assert_eq!((f.evaluate(0, 1.0), f.evaluate(1, 1.0)), (None, None));
    }

    #[test]
    fn evaluating_at_one_x_is_bounded() {
        let (f, _) = defined(&["f(x) = x", "g(x) = f(x)", "h(x) = g(x) + g(x)"]);
        // `g`: applying, `x`, and `f`'s 1; `h`: the sum, and `g`'s 1 + 1 + 3 twice.
        assert_eq!([f.defined[0].cost, f.defined[1].cost, f.defined[2].cost], [1, 3, 11]);
        assert_eq!([f.cost(0), f.cost(1), f.cost(2)], [1, 3, 11]);
        let (f, _) = defined(&["f(x) = x", "g(x) = y + f(x)"]);
        assert_eq!(f.cost(1), 0, "an invalid definition isn't evaluated");
        // A long sum costs too much, found before it is a tree too deep
        // to walk.
        let long = format!("f(x) = x{}", " + x".repeat(200_000));
        let (f, reported) = defined(&[&long]);
        assert_eq!(reported[0].len(), 1);
        assert!(reported[0][0].contains(": `f` takes more than 1000 operations to evaluate at each x"));
        assert_eq!((f.cost(0), f.evaluate(0, 1.0)), (0, None));
        let (_, reported) = defined(&[&format!("f(x) = x{}", " + x".repeat(499))]);
        assert!(reported[0].is_empty(), "a sum of 500 is 999 operations: {:?}", reported[0]);
        // Each function uses the one above it twice: the cost doubles.
        let names = ['a', 'b', 'c', 'd', 'g', 'h', 'k', 'm', 'n', 'p'];
        let mut lines = vec!["a(x) = x + 1".to_owned()];
        for w in names.windows(2) {
            lines.push(format!("{}(x) = {}(x + 1) * {}(x + 2)", w[1], w[0], w[0]));
        }
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (f, reported) = defined(&lines);
        let first = reported.iter().position(|r| !r.is_empty()).expect("one costs too much");
        assert!(f.defined[first - 1].cost <= MAX_COST && f.defined[first].cost > MAX_COST);
        assert!(reported[first][0].contains("operations to evaluate at each x"), "{:?}", reported[first]);
        assert_eq!(f.evaluate(first, 1.0), None, "it isn't evaluated");
        assert!(f.evaluate(first - 1, 0.0).is_some());
        // Costs saturate rather than overflow: each uses the one above four
        // times, 4⁵⁰ in all.
        let names: Vec<char> = ('a'..='z').chain('A'..='Z').filter(|&c| c != 'x').collect();
        let mut lines = vec![format!("{}(x) = x", names[0])];
        for w in names.windows(2) {
            let p = w[0];
            lines.push(format!("{}(x) = {p}(x) + {p}(x) + {p}(x) + {p}(x)", w[1]));
        }
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (f, _) = defined(&lines);
        assert_eq!(f.defined.last().unwrap().cost, u64::MAX);
    }
}
