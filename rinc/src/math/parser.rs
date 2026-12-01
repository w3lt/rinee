//! Recursive descent over the precedence table of `spec/math.md`, weakest
//! first: separators, arrows, relations, sums, large operators and explicit
//! products, fractions, chains, scripts, postfix, atoms.

use super::ast::{Expr, ExprKind, Formula, Line, Op, Postfix};
use super::lexer::{Tok, lex};
use super::library::{self, Class, Entry, Structure};
use super::{Mode, Parsed, Span};
use crate::{Diagnostic, MAX_NESTING};

pub(crate) fn parse(src: &str, mode: Mode) -> Parsed {
    let mut diags = Vec::new();
    let toks = lex(src, &mut diags);
    let mut lines = Vec::new();
    for seg in toks.split(|(t, _)| *t == Tok::Newline) {
        if seg.is_empty() {
            continue;
        }
        let mut p = Parser { src, toks: seg, pos: 0, diags: &mut diags, depth: 0, deepest: 0 };
        let first = lines.is_empty() || mode == Mode::Inline;
        lines.push(p.line(first));
    }
    Parsed { formula: Formula { lines }, diagnostics: diags }
}

struct Parser<'a, 'd> {
    src: &'a str,
    toks: &'a [(Tok, Span)],
    pos: usize,
    diags: &'d mut Vec<Diagnostic>,
    /// How many groups, brackets, arguments and large operators' bodies
    /// hold the token here.
    depth: usize,
    /// The most that held any token parsed yet, of the base before
    /// postfix operators: each nests it one deeper.
    deepest: usize,
}

/// Parses an operand at one precedence level.
type Level<'a, 'd> = fn(&mut Parser<'a, 'd>) -> Expr;

impl<'a, 'd> Parser<'a, 'd> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.0)
    }

    fn peek_at(&self, i: usize) -> Option<&Tok> {
        self.toks.get(i).map(|t| &t.0)
    }

    /// The current token's span, or an empty one where the line ends.
    fn here(&self) -> Span {
        match self.toks.get(self.pos) {
            Some((_, s)) => s.clone(),
            None => {
                let end = self.toks.last().map_or(0, |t| t.1.end);
                end..end
            }
        }
    }

    fn bump(&mut self) -> Span {
        let s = self.here();
        self.pos += 1;
        s
    }

    fn fail(&mut self, d: Diagnostic) -> Expr {
        let span = d.span.clone();
        self.diags.push(d);
        Expr { kind: ExprKind::Error, span }
    }

    fn text(&self, span: &Span) -> &'a str {
        &self.src[span.clone()]
    }

    /// The operator of one of `classes` at token `i`.
    fn op_at(&self, i: usize, classes: &[Class]) -> Option<&'static Entry> {
        let e = match self.peek_at(i)? {
            Tok::Op(e) => e,
            Tok::Comma => library::COMMA,
            Tok::Name(n) => library::named(n)?,
            _ => return None,
        };
        classes.contains(&e.class).then_some(e)
    }

    fn sign_here(&self) -> Option<&'static Entry> {
        self.op_at(self.pos, &[Class::Sum]).filter(|e| matches!(e.name, "+" | "-" | "pm" | "mp"))
    }

    fn starts_atom(&self, i: usize) -> bool {
        match self.peek_at(i) {
            Some(Tok::Number(_) | Tok::Letter(_) | Tok::Text(_) | Tok::Escape(_) | Tok::GroupOpen | Tok::Open(_)) => {
                true
            }
            Some(Tok::Op(e)) => e.class == Class::Ordinary,
            Some(Tok::Name(n)) => match library::named(n) {
                _ if library::differential_shorthand(n).is_some() => true,
                None => true,
                Some(e) => match e.class {
                    Class::Ordinary | Class::Function | Class::Structure(_) => true,
                    Class::Limit => self.peek_at(i + 1) == Some(&Tok::Open('(')),
                    _ => false,
                },
            },
            _ => false,
        }
    }

    fn large_at(&self, i: usize) -> bool {
        let Some(Tok::Name(n)) = self.peek_at(i) else { return false };
        match library::named(n).map(|e| e.class) {
            Some(Class::Large) => true,
            Some(Class::Limit) => self.peek_at(i + 1) != Some(&Tok::Open('(')),
            _ => false,
        }
    }

    fn differential_at(&self, i: usize) -> bool {
        matches!(self.peek_at(i), Some(Tok::Name(n)) if n == "d" || library::differential_shorthand(n).is_some())
    }

    fn operand_starts(&self) -> bool {
        self.starts_atom(self.pos) || self.large_at(self.pos) || self.sign_here().is_some()
    }

    /// `operand` one level deeper, opened at `open`: when that is deeper
    /// than [`MAX_NESTING`], an error, its tokens skipped.
    fn nested(&mut self, open: &Span, operand: Level<'a, 'd>) -> Expr {
        if self.depth == MAX_NESTING {
            return self.too_deep(open);
        }
        self.depth += 1;
        self.deepest = self.deepest.max(self.depth);
        let e = operand(self);
        self.depth -= 1;
        e
    }

    /// An error at `open`, which nests too deep, and its tokens skipped to
    /// the bracket closing the level, past the levels it holds.
    fn too_deep(&mut self, open: &Span) -> Expr {
        let mut depth = 0usize;
        while let Some(t) = self.peek() {
            match t {
                Tok::GroupOpen | Tok::Open(_) => depth += 1,
                Tok::Close(_) if depth == 0 => break,
                Tok::Close(_) => depth -= 1,
                _ => {}
            }
            self.pos += 1;
        }
        self.fail(Diagnostic::error(open.clone(), format!("a formula nests at most {MAX_NESTING} deep")))
    }

    /// An operator alone before a closing bracket or the end: `@(+)`, `$=$`.
    fn lone(&mut self) -> Option<Expr> {
        let e = self.op_at(
            self.pos,
            &[Class::Sum, Class::Product, Class::Relation, Class::Arrow, Class::Large, Class::Limit],
        )?;
        if !matches!(self.peek_at(self.pos + 1), None | Some(Tok::Close(_))) {
            return None;
        }
        let span = self.bump();
        Some(Expr { kind: ExprKind::Lone(e), span })
    }

    fn line(&mut self, first: bool) -> Line {
        let (expr, continues) = if let Some(e) = self.lone() {
            (e, false)
        } else if let Some(e) = self.op_at(self.pos, &[Class::Relation, Class::Arrow]) {
            if first {
                let d = Diagnostic::error(
                    self.here(),
                    format!("a line starting with `{}` continues the line above, and there is none", e.name),
                );
                self.diags.push(d);
            }
            let cont = self.infix_rest(None, &[Class::Relation, Class::Arrow], Self::sum);
            (self.infix_rest(Some(cont), &[Class::Separator], Self::arrow), true)
        } else {
            (self.seq(), false)
        };
        if self.pos < self.toks.len() {
            self.unexpected();
        }
        Line { expr, continues }
    }

    /// Reports the current token, which nothing can take.
    fn unexpected(&mut self) -> Expr {
        let span = self.here();
        let d = match self.peek() {
            Some(Tok::Semi) => Diagnostic::error(span, "`;` separates the rows of `@mat` and `@cases`")
                .help("write `\\;` for the character"),
            Some(Tok::Close(c)) => Diagnostic::error(span, format!("unmatched `{c}`")),
            Some(_) => Diagnostic::error(span.clone(), format!("unexpected `{}`", self.text(&span))),
            None => Diagnostic::error(span, "expected an operand"),
        };
        self.fail(d)
    }

    fn infix(&mut self, classes: &[Class], operand: Level<'a, 'd>) -> Expr {
        let first = operand(self);
        self.infix_rest(Some(first), classes, operand)
    }

    fn infix_rest(&mut self, first: Option<Expr>, classes: &[Class], operand: Level<'a, 'd>) -> Expr {
        let mut rest = Vec::new();
        while let Some(entry) = self.op_at(self.pos, classes) {
            let span = self.bump();
            let rhs = if self.operand_starts() {
                operand(self)
            } else {
                self.fail(Diagnostic::error(span.clone(), format!("`{}` needs an operand after it", entry.name)))
            };
            rest.push((Op { entry, span }, rhs));
        }
        match (first, rest.is_empty()) {
            (Some(f), true) => f,
            (first, _) => {
                let start = first.as_ref().map_or(rest[0].0.span.start, |f| f.span.start);
                let end = rest.last().map_or(start, |(_, e)| e.span.end);
                Expr { kind: ExprKind::Infix { first: first.map(Box::new), rest }, span: start..end }
            }
        }
    }

    fn seq(&mut self) -> Expr {
        self.infix(&[Class::Separator], Self::arrow)
    }

    fn arrow(&mut self) -> Expr {
        self.infix(&[Class::Arrow], Self::rel)
    }

    fn rel(&mut self) -> Expr {
        self.infix(&[Class::Relation], Self::sum)
    }

    fn sum(&mut self) -> Expr {
        self.infix(&[Class::Sum], Self::term)
    }

    /// An operand that may start with a sign, over `operand`.
    fn signed(&mut self, operand: Level<'a, 'd>) -> Expr {
        let Some(entry) = self.sign_here() else { return operand(self) };
        let span = self.bump();
        let inner = if self.starts_atom(self.pos) || self.large_at(self.pos) {
            operand(self)
        } else {
            self.fail(Diagnostic::error(span.clone(), format!("`{}` needs an operand after it", entry.name)))
        };
        let whole = span.start..inner.span.end;
        Expr { kind: ExprKind::Signed { sign: Op { entry, span }, operand: Box::new(inner) }, span: whole }
    }

    fn term(&mut self) -> Expr {
        self.signed(Self::product)
    }

    fn product(&mut self) -> Expr {
        self.infix(&[Class::Product], |p| p.signed(Self::juxt))
    }

    /// Factors side by side: a chain or fraction, then any large operators
    /// and differentials that ended it.
    fn juxt(&mut self) -> Expr {
        let mut items = vec![self.factor()];
        while self.large_at(self.pos) || self.differential_at(self.pos) {
            items.push(self.factor());
        }
        juxt(items)
    }

    fn factor(&mut self) -> Expr {
        if self.large_at(self.pos) { self.large() } else { self.frac() }
    }

    fn large(&mut self) -> Expr {
        let Some(Tok::Name(name)) = self.peek().cloned() else { return self.unexpected() };
        let Some(op) = library::named(&name) else { return self.unexpected() };
        let span = self.bump();
        let (sub, sup) = self.scripts(&span);
        let body = if self.operand_starts() {
            self.nested(&span, Self::term)
        } else {
            self.fail(Diagnostic::error(span.clone(), format!("`@{name}` needs a body")))
        };
        let whole = span.start..body.span.end;
        Expr { kind: ExprKind::Large { op, sub, sup, body: Box::new(body) }, span: whole }
    }

    fn frac(&mut self) -> Expr {
        let num = self.chain();
        if self.peek() != Some(&Tok::Slash) {
            return num;
        }
        let slash = self.bump();
        let den = self.denominator(&slash);
        let mut e = frac(num, den);
        if self.peek() == Some(&Tok::Slash) {
            let second = self.bump();
            let third = self.denominator(&second);
            let help = format!("write `@({})/{}`", self.text(&e.span), self.text(&third.span));
            self.diags.push(Diagnostic::error(second, "chained fractions need grouping").help(help));
            e = frac(e, third);
        }
        e
    }

    fn denominator(&mut self, slash: &Span) -> Expr {
        if self.large_at(self.pos) {
            self.large()
        } else if self.starts_atom(self.pos) {
            self.chain()
        } else {
            self.fail(Diagnostic::error(slash.clone(), "`/` needs an operand after it"))
        }
    }

    /// Atoms side by side; a differential ends the chain before it.
    fn chain(&mut self) -> Expr {
        let mut items = Vec::new();
        while self.starts_atom(self.pos) && (items.is_empty() || !self.differential_at(self.pos)) {
            items.push(self.scripted());
        }
        if items.is_empty() {
            return match self.peek() {
                Some(Tok::Semi | Tok::Close(_)) => self.unexpected(),
                _ => self.fail(Diagnostic::error(self.here(), "expected an operand")),
            };
        }
        juxt(items)
    }

    fn scripted(&mut self) -> Expr {
        let outer = std::mem::replace(&mut self.deepest, self.depth);
        let errors = self.diags.len();
        let mut base = self.atom();
        // How deep the base nests, and each postfix operator one deeper.
        let mut levels = self.deepest;
        loop {
            let at = self.here();
            if levels == MAX_NESTING && matches!(self.peek(), Some(Tok::Prime | Tok::Bang)) {
                // Past the rest too, so that nothing more is reported; nor
                // this, when the base already has an error, such as that.
                while matches!(self.peek(), Some(Tok::Prime | Tok::Bang)) {
                    self.bump();
                }
                if self.diags.len() == errors {
                    let d = Diagnostic::error(at, format!("a formula nests at most {MAX_NESTING} deep"));
                    base = self.fail(d);
                }
                break;
            }
            let op = match self.peek() {
                Some(Tok::Prime) => {
                    let mut n = 0u8;
                    while self.peek() == Some(&Tok::Prime) {
                        self.bump();
                        n = n.saturating_add(1);
                    }
                    Postfix::Primes(n)
                }
                Some(Tok::Bang) => {
                    self.bump();
                    Postfix::Factorial
                }
                _ => break,
            };
            let span = base.span.start..self.toks[self.pos - 1].1.end;
            base = Expr { kind: ExprKind::Postfix { base: Box::new(base), op }, span };
            levels += 1;
        }
        self.deepest = outer.max(levels);
        let (sub, sup) = self.scripts(&base.span);
        if sub.is_none() && sup.is_none() {
            return base;
        }
        let end = sub.iter().chain(&sup).map(|e| e.span.end).max().unwrap_or(base.span.end);
        let span = base.span.start..end;
        Expr { kind: ExprKind::Scripts { base: Box::new(base), sub, sup }, span }
    }

    /// The `_` and `^` after a base, at most one of each.
    fn scripts(&mut self, base: &Span) -> (Option<Box<Expr>>, Option<Box<Expr>>) {
        let (mut sub, mut sup): (Option<Box<Expr>>, Option<Box<Expr>>) = (None, None);
        while let Some(t @ (Tok::Caret | Tok::Underscore)) = self.peek() {
            let is_sup = *t == Tok::Caret;
            let mark = if is_sup { "^" } else { "_" };
            let span = self.bump();
            let operand = self.script(mark, &span);
            let slot = if is_sup { &mut sup } else { &mut sub };
            match slot {
                Some(prev) => {
                    let help = format!(
                        "write `{}{mark}@({}{mark}{})`",
                        self.text(base),
                        self.text(&prev.span),
                        self.text(&operand.span)
                    );
                    let what = if is_sup { "superscripts" } else { "subscripts" };
                    self.diags.push(Diagnostic::error(span, format!("two {what} on one base")).help(help));
                }
                None => *slot = Some(Box::new(operand)),
            }
        }
        (sub, sup)
    }

    /// One atom, a signed atom, or a lone sign or `*`.
    fn script(&mut self, mark: &str, mark_span: &Span) -> Expr {
        if let Some(entry) = self.sign_here() {
            let span = self.bump();
            if self.sign_here().is_some() {
                let d = Diagnostic::error(self.here(), "a script takes one sign");
                self.bump();
                return self.fail(d);
            }
            if !self.starts_atom(self.pos) {
                return Expr { kind: ExprKind::Lone(entry), span };
            }
            let operand = self.atom();
            let whole = span.start..operand.span.end;
            return Expr {
                kind: ExprKind::Signed { sign: Op { entry, span }, operand: Box::new(operand) },
                span: whole,
            };
        }
        if let Some(Tok::Op(e)) = self.peek()
            && e.name == "*"
        {
            let e = *e;
            let span = self.bump();
            return Expr { kind: ExprKind::Lone(e), span };
        }
        if self.starts_atom(self.pos) {
            return self.atom();
        }
        let d = match self.peek() {
            None | Some(Tok::Close(_) | Tok::Comma | Tok::Semi) => {
                Diagnostic::error(mark_span.clone(), format!("`{mark}` needs an atom after it"))
            }
            _ => Diagnostic::error(self.here(), format!("`{mark}` takes one atom"))
                .help("group a longer script with `@(…)`"),
        };
        self.fail(d)
    }

    fn atom(&mut self) -> Expr {
        let Some((tok, span)) = self.toks.get(self.pos).cloned() else { return self.unexpected() };
        let kind = match tok {
            Tok::Number(n) => ExprKind::Number(n),
            Tok::Letter(c) => ExprKind::Letter(c),
            Tok::Text(t) => ExprKind::Text(t),
            Tok::Escape(c) => ExprKind::Escape(c),
            Tok::Op(e) if e.class == Class::Ordinary => ExprKind::Symbol(e),
            Tok::GroupOpen => return self.group(span),
            Tok::Open(open) => return self.fenced(open, span),
            Tok::Name(n) => return self.name(&n, span),
            _ => return self.unexpected(),
        };
        self.bump();
        Expr { kind, span }
    }

    /// What a bracket or group holds: a lone operator, or an expression.
    fn body(&mut self) -> Expr {
        self.lone().unwrap_or_else(|| self.seq())
    }

    fn group(&mut self, open: Span) -> Expr {
        self.bump();
        if let Some(Tok::Close(_)) = self.peek() {
            let close = self.bump();
            return self.fail(Diagnostic::error(open.start..close.end, "empty group"));
        }
        let inner = self.nested(&open, Self::body);
        match self.peek() {
            Some(Tok::Close(')')) => {
                let close = self.bump();
                Expr { kind: ExprKind::Group(Box::new(inner)), span: open.start..close.end }
            }
            Some(Tok::Close(_)) => {
                let close = self.bump();
                self.fail(Diagnostic::error(close, "`@(` closes with `)`"))
            }
            None => self.fail(Diagnostic::error(open, "unclosed `@(`")),
            Some(_) => self.unexpected(),
        }
    }

    fn fenced(&mut self, open: char, span: Span) -> Expr {
        self.bump();
        let body = (!matches!(self.peek(), Some(Tok::Close(_)))).then(|| Box::new(self.nested(&span, Self::body)));
        match self.peek() {
            Some(&Tok::Close(close)) => {
                let end = self.bump().end;
                Expr { kind: ExprKind::Fenced { open, close, body }, span: span.start..end }
            }
            None => self.fail(Diagnostic::error(span, format!("unclosed `{open}`"))),
            Some(_) => self.unexpected(),
        }
    }

    fn name(&mut self, name: &str, span: Span) -> Expr {
        self.bump();
        if let Some(c) = library::differential_shorthand(name) {
            let letter = Expr { kind: ExprKind::Letter(c), span: span.end - 1..span.end };
            return Expr { kind: ExprKind::Differential(Some(Box::new(letter))), span };
        }
        let Some(entry) = library::named(name) else {
            return self.fail(Diagnostic::error(span, format!("unknown name `@{name}`")));
        };
        let structure = match entry.class {
            Class::Ordinary | Class::Function | Class::Limit | Class::Large => {
                return Expr { kind: ExprKind::Symbol(entry), span };
            }
            Class::Structure(s) => s,
            _ => return self.fail(Diagnostic::error(span, format!("`@{name}` is an operator, not an operand"))),
        };
        if self.peek() != Some(&Tok::Open('(')) {
            if structure == Structure::Differential {
                return Expr { kind: ExprKind::Differential(None), span };
            }
            let d = Diagnostic::error(span, format!("`@{name}` takes arguments"))
                .help(format!("write `{}`", structure.usage(name)));
            return self.fail(d);
        }
        let (rows, end) = match self.args() {
            Ok(r) => r,
            Err(e) => return e,
        };
        let whole = span.start..end;
        if let Some(d) = check_args(structure, name, &rows, &whole) {
            return self.fail(d);
        }
        if structure == Structure::Differential {
            let arg = rows.into_iter().flatten().next().map(Box::new);
            return Expr { kind: ExprKind::Differential(arg), span: whole };
        }
        Expr { kind: ExprKind::Call { entry, rows }, span: whole }
    }

    /// `(…)` after a structure's name: rows of cells, and where it ends.
    fn args(&mut self) -> Result<(Vec<Vec<Expr>>, usize), Expr> {
        let open = self.bump();
        if self.peek() == Some(&Tok::Close(')')) {
            return Ok((Vec::new(), self.bump().end));
        }
        if self.depth == MAX_NESTING {
            // Past the `)` too, so that nothing more is reported.
            let e = self.too_deep(&open);
            if self.peek().is_some() {
                self.bump();
            }
            return Err(e);
        }
        self.depth += 1;
        self.deepest = self.deepest.max(self.depth);
        let rows = self.cells(open);
        self.depth -= 1;
        rows
    }

    /// The cells after the `(` at `open`, and where they end.
    fn cells(&mut self, open: Span) -> Result<(Vec<Vec<Expr>>, usize), Expr> {
        let mut rows = vec![Vec::new()];
        loop {
            let cell = if self.operand_starts() { self.arrow() } else { self.unexpected() };
            if let Some(row) = rows.last_mut() {
                row.push(cell);
            }
            match self.peek() {
                Some(Tok::Comma) => {
                    self.bump();
                }
                Some(Tok::Semi) => {
                    self.bump();
                    rows.push(Vec::new());
                }
                Some(Tok::Close(')')) => return Ok((rows, self.bump().end)),
                Some(Tok::Close(_)) => {
                    let close = self.bump();
                    return Err(self.fail(Diagnostic::error(close, "arguments close with `)`")));
                }
                None => return Err(self.fail(Diagnostic::error(open, "unclosed `(`"))),
                Some(_) => return Err(self.unexpected()),
            }
        }
    }
}

/// Whether a structure's rows of arguments fit it.
fn check_args(s: Structure, name: &str, rows: &[Vec<Expr>], span: &Span) -> Option<Diagnostic> {
    let semi = || {
        Diagnostic::error(span.clone(), "`;` separates the rows of `@mat` and `@cases`")
            .help("write `\\;` for the character")
    };
    let usage = || format!("write `{}`", s.usage(name));
    match s {
        Structure::Mat => {
            let n = rows.first().map_or(0, Vec::len);
            (n == 0 || rows.iter().any(|r| r.len() != n))
                .then(|| Diagnostic::error(span.clone(), "every row of `@mat` needs the same number of cells"))
        }
        Structure::Cases => (rows.is_empty() || rows.iter().any(|r| r.is_empty() || r.len() > 2))
            .then(|| Diagnostic::error(span.clone(), "a row of `@cases` holds a value and a condition")),
        _ if rows.len() > 1 => Some(semi()),
        Structure::Gap => match rows.first().map(Vec::as_slice) {
            Some([Expr { kind: ExprKind::Number(_), .. }]) => None,
            _ => Some(
                Diagnostic::error(span.clone(), "`@gap` takes a width in em: one number, such as `1` or `0.5`")
                    .help(usage()),
            ),
        },
        Structure::Vec => rows
            .first()
            .is_none_or(Vec::is_empty)
            .then(|| Diagnostic::error(span.clone(), "`@vec` takes 1 or more arguments").help(usage())),
        _ => {
            let want = s.arity().unwrap_or(1);
            let got = rows.first().map_or(0, Vec::len);
            let plural = if want == 1 { "argument" } else { "arguments" };
            (got != want)
                .then(|| Diagnostic::error(span.clone(), format!("`@{name}` takes {want} {plural}")).help(usage()))
        }
    }
}

fn juxt(mut items: Vec<Expr>) -> Expr {
    if items.len() == 1 {
        return items.remove(0);
    }
    let span = items[0].span.start..items[items.len() - 1].span.end;
    Expr { kind: ExprKind::Juxt(items), span }
}

fn frac(num: Expr, den: Expr) -> Expr {
    let span = num.span.start..den.span.end;
    Expr { kind: ExprKind::Frac { num: Box::new(num), den: Box::new(den) }, span }
}
