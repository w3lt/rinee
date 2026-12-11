//! Recursive descent over the precedence table of `spec/math.md`, weakest
//! first: separators, arrows, relations, sums, large operators and explicit
//! products, fractions, chains, scripts, postfix, atoms.

use super::ast::{Expr, ExprKind, Formula, Line, Op, Postfix, Shows, shown};
use super::lexer::{Tok, lex};
use super::library::{self, Class, Entry, Structure};
use super::{Mode, Parsed, Span};
use crate::{Diagnostic, MAX_NESTING};

/// Parses `src`, where the letters `functions` are declared functions.
pub(crate) fn parse(src: &str, mode: Mode, functions: &[char]) -> Parsed {
    let mut diags = Vec::new();
    let toks = lex(src, &mut diags, &mut Vec::new());
    parse_tokens(src, &toks, mode, diags, functions)
}

/// Parses `src`, lexed as `toks`, with the diagnostics lexing made, where
/// the letters `functions` are declared functions.
pub(crate) fn parse_tokens(
    src: &str,
    toks: &[(Tok, Span)],
    mode: Mode,
    mut diags: Vec<Diagnostic>,
    functions: &[char],
) -> Parsed {
    let mut lines = Vec::new();
    for seg in toks.split(|(t, _)| *t == Tok::Newline) {
        if seg.is_empty() {
            continue;
        }
        let mut p = Parser::new(src, seg, &mut diags, functions);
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
    /// When checking whether a group is needless: its `@(` and `)`, left
    /// out; else `usize::MAX`.
    skip: (usize, usize),
    /// When checking a group: the token after the region parsed again. It
    /// may be looked at; once taken (`over`), the region parsed another way
    /// and nothing after matters, so the tokens end there.
    stop: usize,
    over: bool,
    /// The letters declared functions where the formula is: `f` in a plot
    /// that defines `f(x)`. None in a document's formulas.
    functions: &'a [char],
}

/// Parses an operand at one precedence level.
type Level<'a, 'd> = fn(&mut Parser<'a, 'd>) -> Expr;

impl<'a, 'd> Parser<'a, 'd> {
    fn new(src: &'a str, toks: &'a [(Tok, Span)], diags: &'d mut Vec<Diagnostic>, functions: &'a [char]) -> Self {
        Parser {
            src,
            toks,
            pos: 0,
            diags,
            depth: 0,
            deepest: 0,
            skip: (usize::MAX, usize::MAX),
            stop: usize::MAX,
            over: false,
            functions,
        }
    }

    /// Token `i`, past the tokens skipped.
    fn tok(&self, i: usize) -> Option<&'a (Tok, Span)> {
        let (open, close) = self.skip;
        let i = if i < open {
            i
        } else if i + 1 < close {
            i + 1
        } else {
            i + 2
        };
        if self.over { None } else { self.toks.get(i) }
    }

    fn len(&self) -> usize {
        if self.skip.0 == usize::MAX { self.toks.len() } else { self.toks.len() - 2 }
    }

    fn peek(&self) -> Option<&Tok> {
        self.tok(self.pos).map(|t| &t.0)
    }

    fn peek_at(&self, i: usize) -> Option<&Tok> {
        self.tok(i).map(|t| &t.0)
    }

    /// The current token's span, or an empty one where the line ends.
    fn here(&self) -> Span {
        match self.tok(self.pos) {
            Some((_, s)) => s.clone(),
            None => {
                let end = self.len().checked_sub(1).and_then(|i| self.tok(i)).map_or(0, |t| t.1.end);
                end..end
            }
        }
    }

    fn bump(&mut self) -> Span {
        let s = self.here();
        self.over |= self.pos >= self.stop;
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
            let cont = self.infix_rest(None, &[Class::Relation, Class::Arrow]);
            (self.infix_rest(Some(cont), &[Class::Separator]), true)
        } else {
            (self.seq(), false)
        };
        if self.pos < self.len() {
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

    /// The level of the operands that operators of `class` join, the
    /// precedence table's row below theirs.
    fn operands(class: Class) -> Level<'a, 'd> {
        match class {
            Class::Separator => Self::arrow,
            Class::Arrow => Self::rel,
            Class::Relation => Self::sum,
            Class::Sum => Self::term,
            _ => |p| p.signed(Self::juxt),
        }
    }

    /// Operands joined by operators of `classes`, the first of which
    /// gives the operands' level.
    fn infix(&mut self, classes: &[Class]) -> Expr {
        let first = Self::operands(classes[0])(self);
        self.infix_rest(Some(first), classes)
    }

    fn infix_rest(&mut self, first: Option<Expr>, classes: &[Class]) -> Expr {
        let mut rest = Vec::new();
        while let Some(part) = self.infix_op(classes) {
            rest.push(part);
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

    /// An operator of `classes` here and the operand after it.
    fn infix_op(&mut self, classes: &[Class]) -> Option<(Op, Expr)> {
        let entry = self.op_at(self.pos, classes)?;
        let span = self.bump();
        let rhs = if self.operand_starts() {
            Self::operands(classes[0])(self)
        } else {
            self.fail(Diagnostic::error(span.clone(), format!("`{}` needs an operand after it", entry.name)))
        };
        Some((Op { entry, span }, rhs))
    }

    fn seq(&mut self) -> Expr {
        self.infix(&[Class::Separator])
    }

    fn arrow(&mut self) -> Expr {
        self.infix(&[Class::Arrow])
    }

    fn rel(&mut self) -> Expr {
        self.infix(&[Class::Relation])
    }

    fn sum(&mut self) -> Expr {
        self.infix(&[Class::Sum])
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
        self.infix(&[Class::Product])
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
        while self.chain_goes_on(items.is_empty()) {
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

    /// Whether a chain goes on with the atom here: a differential only
    /// starts one.
    fn chain_goes_on(&self, first: bool) -> bool {
        self.starts_atom(self.pos) && (first || !self.differential_at(self.pos))
    }

    /// An atom with its postfix operators and scripts. A function with
    /// them and the `(…)` after it are an application, an atom that takes
    /// its own postfix operators and scripts.
    fn scripted(&mut self) -> Expr {
        let outer = std::mem::replace(&mut self.deepest, self.depth);
        let errors = self.diags.len();
        let mut base = self.atom();
        // How deep the base nests, and each postfix operator one deeper.
        let mut levels = self.deepest;
        loop {
            base = self.postfixed(base, &mut levels, errors);
            self.deepest = self.deepest.max(outer).max(levels);
            let (sub, sup) = self.scripts(&base.span);
            if sub.is_some() || sup.is_some() {
                let end = sub.iter().chain(&sup).map(|e| e.span.end).max().unwrap_or(base.span.end);
                let span = base.span.start..end;
                base = Expr { kind: ExprKind::Scripts { base: Box::new(base), sub, sup }, span };
            }
            if self.peek() != Some(&Tok::Open('(')) || !self.applies(&base) {
                return base;
            }
            let before = std::mem::replace(&mut self.deepest, self.depth);
            let arg = self.atom();
            levels = levels.max(self.deepest);
            self.deepest = self.deepest.max(before);
            let span = base.span.start..arg.span.end;
            base = Expr { kind: ExprKind::Apply { head: Box::new(base), arg: Box::new(arg) }, span };
        }
    }

    /// Whether `head` is a function, so that a `(…)` after it applies it: a
    /// library function, with any primes and scripts; a limit operator
    /// alone (with a script, it is a large operator); or a letter declared
    /// a function, with any primes and scripts.
    fn applies(&self, head: &Expr) -> bool {
        let mut inner = head;
        while let ExprKind::Scripts { base, .. } | ExprKind::Postfix { base, op: Postfix::Primes(_) } = &inner.kind {
            inner = base;
        }
        match &inner.kind {
            ExprKind::Symbol(e) => e.class == Class::Function || (e.class == Class::Limit && inner == head),
            ExprKind::Letter(c) => self.functions.contains(c),
            _ => false,
        }
    }

    /// `base` with the postfix operators after it, `levels` deep with them;
    /// `errors` is how many diagnostics there were before the base.
    fn postfixed(&mut self, mut base: Expr, levels: &mut usize, errors: usize) -> Expr {
        loop {
            let at = self.here();
            if *levels == MAX_NESTING && matches!(self.peek(), Some(Tok::Prime | Tok::Bang)) {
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
            let span = base.span.start..self.tok(self.pos - 1).map_or(base.span.end, |t| t.1.end);
            base = Expr { kind: ExprKind::Postfix { base: Box::new(base), op }, span };
            *levels += 1;
        }
        base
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
            let operand = self.applied();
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
            return self.applied();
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

    /// An atom, or a function and the `(…)` right after it: an application,
    /// one atom too, as a script is: `2^@sin(x)`.
    fn applied(&mut self) -> Expr {
        let head = self.atom();
        if self.peek() != Some(&Tok::Open('(')) || !self.applies(&head) {
            return head;
        }
        let arg = self.atom();
        let span = head.span.start..arg.span.end;
        Expr { kind: ExprKind::Apply { head: Box::new(head), arg: Box::new(arg) }, span }
    }

    fn atom(&mut self) -> Expr {
        let Some((tok, span)) = self.tok(self.pos).cloned() else { return self.unexpected() };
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

/// Where an expression sits in its parent: which level parsed it there.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Line,
    /// An operand of a row of operators: `Some(k)` after the `k`th.
    Operand(Option<usize>),
    /// The `j`th factor side by side.
    Item(usize),
    Num,
    Den,
    /// What a group or bracket holds.
    Body,
    /// A large operator's body.
    Large,
    Cell,
    /// What a sign is before.
    Signed,
    /// A base or a script: parsed with its parent.
    Part,
}

/// What the check parses again, for the expression `path[i]`.
#[derive(Clone, Copy)]
enum Region {
    Line,
    /// The expression in its slot.
    Slot(usize),
    /// Its row of operators, from the `k`th operator, the one before it.
    Row(usize, usize),
    /// Its chain of atoms, from the item before it, its `j`th.
    Chain(usize, usize),
}

enum Redone {
    Same,
    Differs,
    /// The region parsed another way, and ended elsewhere.
    Diverged,
}

/// Expressions from a line's down to one inside it, and their slots.
type Path<'e> = [(&'e Expr, Slot)];

/// The groups of `formula`, parsed from `src`, that change nothing: without
/// a group's brackets, the formula parses the same, but for groups.
///
/// The parser runs again only over a region around each group: from a
/// token before the group, which may look ahead at it, to where its level
/// parsed the same tokens as before. Leaving out a group changes nothing
/// before it; after the region, each level goes on as it did.
pub(crate) fn needless_groups(src: &str, mode: Mode, formula: &Formula, functions: &[char]) -> Vec<Span> {
    let toks = lex(src, &mut Vec::new(), &mut Vec::new());
    let segs = toks.split(|(t, _)| *t == Tok::Newline).filter(|s| !s.is_empty());
    let mut diags = Vec::new();
    let mut out = Vec::new();
    for (n, (seg, line)) in segs.zip(&formula.lines).enumerate() {
        let mut p = Parser::new(src, seg, &mut diags, functions);
        let first = n == 0 || mode == Mode::Inline;
        // How many brackets hold each token, and the end.
        let mut depths = Vec::with_capacity(seg.len() + 1);
        let mut depth = 0usize;
        for (t, _) in seg {
            depths.push(depth);
            match t {
                Tok::GroupOpen | Tok::Open(_) => depth += 1,
                Tok::Close(_) => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        depths.push(depth);
        // In the order of `Expr::walk`, keeping the path to each.
        let mut path: Vec<(&Expr, Slot)> = Vec::new();
        let mut todo = vec![(&line.expr, Slot::Line, 0)];
        while let Some((e, slot, at)) = todo.pop() {
            path.truncate(at);
            path.push((e, slot));
            if matches!(e.kind, ExprKind::Group(_)) && p.needless(&path, &depths, first) {
                out.push(e.span.clone());
            }
            let mut inside: Vec<(&Expr, Slot)> = Vec::new();
            match &e.kind {
                ExprKind::Juxt(items) => inside.extend(items.iter().enumerate().map(|(j, e)| (e, Slot::Item(j)))),
                ExprKind::Frac { num, den } => inside.extend([(&**num, Slot::Num), (&**den, Slot::Den)]),
                ExprKind::Scripts { base, sub, sup } => {
                    inside.push((base, Slot::Part));
                    inside.extend(sub.iter().chain(sup).map(|e| (&**e, Slot::Part)));
                }
                ExprKind::Postfix { base, .. } => inside.push((base, Slot::Part)),
                ExprKind::Apply { head, arg } => inside.extend([(&**head, Slot::Part), (&**arg, Slot::Part)]),
                ExprKind::Signed { operand, .. } => inside.push((operand, Slot::Signed)),
                ExprKind::Group(e) => inside.push((e, Slot::Body)),
                ExprKind::Fenced { body, .. } => inside.extend(body.iter().map(|e| (&**e, Slot::Body))),
                ExprKind::Call { rows, .. } => inside.extend(rows.iter().flatten().map(|e| (e, Slot::Cell))),
                ExprKind::Differential(e) => inside.extend(e.iter().map(|e| (&**e, Slot::Cell))),
                ExprKind::Large { sub, sup, body, .. } => {
                    inside.extend(sub.iter().chain(sup).map(|e| (&**e, Slot::Part)));
                    inside.push((body, Slot::Large));
                }
                ExprKind::Infix { first, rest } => {
                    inside.extend(first.iter().map(|e| (&**e, Slot::Operand(None))));
                    inside.extend(rest.iter().enumerate().map(|(k, (_, e))| (e, Slot::Operand(Some(k)))));
                }
                _ => {}
            }
            todo.extend(inside.into_iter().rev().map(|(e, s)| (e, s, at + 1)));
        }
    }
    out
}

/// Where the check goes on when `region` parsed another way: the
/// expression around it, when the levels parsing that began where the
/// region does. Otherwise they went on from inside what they parsed before,
/// to parse it another way, and the formula is different.
fn up(path: &Path, region: Region) -> Option<Region> {
    let (i, start) = match region {
        Region::Line => return None,
        Region::Slot(i) => (i, path[i].0.span.start),
        Region::Row(i, k) => match &path[i - 1].0.kind {
            ExprKind::Infix { rest, .. } => (i, rest[k].0.span.start),
            _ => return None,
        },
        Region::Chain(i, j) => match &path[i - 1].0.kind {
            ExprKind::Juxt(items) => (i, items[j - 1].span.start),
            _ => return None,
        },
    };
    if start != path[i - 1].0.span.start {
        return None;
    }
    match i - 1 {
        0 => Some(Region::Line),
        i if path[i].1 != Slot::Part => Some(Region::Slot(i)),
        _ => None,
    }
}

/// How `path[k]` shows its children in the formula's shape. A row side by
/// side shows its items as they are when it is a group's spliced into a
/// row, unless that row is itself spliced into another.
fn shows(path: &Path, k: usize) -> Shows {
    match &path[k].0.kind {
        ExprKind::Juxt(_) => {
            let spliced = |k: usize| {
                k >= 2
                    && path[k].1 == Slot::Body
                    && matches!(path[k - 1].0.kind, ExprKind::Group(_))
                    && matches!(path[k - 1].1, Slot::Item(_))
                    && matches!(path[k - 2].0.kind, ExprKind::Juxt(_))
            };
            let mut n = 0;
            while spliced(k - 2 * n) {
                n += 1;
            }
            if n % 2 == 1 { Shows::Plain } else { Shows::Juxt }
        }
        ExprKind::Infix { rest, .. } => Shows::Infix(rest.first().map(|(o, _)| o.entry.class)),
        _ => Shows::Plain,
    }
}

impl<'a, 'd> Parser<'a, 'd> {
    /// The token at byte `at`, or the first after it.
    fn index(&self, at: usize) -> usize {
        self.toks.partition_point(|t| t.1.start < at)
    }

    /// Whether the line parses the same without the brackets of the group
    /// `path` ends at.
    fn needless(&mut self, path: &Path, depths: &[usize], first: bool) -> bool {
        let g = &path[path.len() - 1].0.span;
        let (open, close) = (self.index(g.start), self.index(g.end - 1));
        if self.splits(open, close, depths) {
            return false;
        }
        let mut region = self.region(path, g.start);
        loop {
            match self.redo(path, region, (open, close), first) {
                Redone::Same => return true,
                Redone::Differs => return false,
                Redone::Diverged => match up(path, region) {
                    Some(r) => region = r,
                    None => return false,
                },
            }
        }
    }

    /// Whether leaving out the brackets of the group from token `open` to
    /// `close` splits its line: it holds a line break outside brackets,
    /// with tokens on both sides.
    fn splits(&self, open: usize, close: usize, depths: &[usize]) -> bool {
        depths[open] == 0
            && (open..close).any(|i| {
                depths[i + 1] == 1
                    && self.src[self.toks[i].1.end..self.toks[i + 1].1.start].contains('\n')
                    && (open > 0 || i > open)
                    && (i + 1 < close || close + 1 < self.toks.len())
            })
    }

    /// The least to parse again for the group starting at byte `g`, `path`'s
    /// last: the expression holding it and a token before it, or, when the
    /// group begins it, its row or chain from the part before, or its
    /// argument, which a `(`, `,` or `;` before it doesn't change.
    fn region(&self, path: &Path, g: usize) -> Region {
        for i in (1..path.len()).rev() {
            let (e, slot) = path[i];
            if e.span.start < g {
                if slot != Slot::Part {
                    return Region::Slot(i);
                }
                continue;
            }
            match (slot, &path[i - 1].0.kind) {
                (Slot::Operand(Some(k)), ExprKind::Infix { .. }) => return Region::Row(i, k),
                (Slot::Item(j), ExprKind::Juxt(_)) if j > 0 => return Region::Chain(i, j),
                (Slot::Cell, _) => return Region::Slot(i),
                _ => {}
            }
        }
        Region::Line
    }

    /// The level that parsed `path[i]` in its slot, in a parent of `kind`.
    fn slot_level(&self, path: &Path, i: usize, kind: &ExprKind) -> Level<'a, 'd> {
        match (path[i].1, kind) {
            (Slot::Operand(_), ExprKind::Infix { first, rest }) => Self::operands(row(first.is_none(), rest)[0]),
            (Slot::Item(_), ExprKind::Juxt(items)) => {
                let second = self.index(items[1].span.start);
                if self.large_at(second) || self.differential_at(second) { Self::factor } else { Self::scripted }
            }
            (Slot::Num, _) => Self::chain,
            (Slot::Den, _) => |p| p.denominator(&(0..0)),
            (Slot::Large, _) => Self::term,
            (Slot::Cell, _) => Self::arrow,
            // A script's sign is before an atom, an application too; one
            // after an explicit product, before factors side by side.
            (Slot::Signed, _) => match (path[i - 1].1, i.checked_sub(2).map(|k| &path[k].0.kind)) {
                (Slot::Part, _) => Self::applied,
                (Slot::Operand(Some(_)), Some(ExprKind::Infix { rest, .. }))
                    if rest[0].0.entry.class == Class::Product =>
                {
                    Self::juxt
                }
                _ => Self::product,
            },
            _ => Self::body,
        }
    }

    /// Parses `region` again without the tokens `skip`, and compares it
    /// with what it was.
    fn redo(&mut self, path: &Path, region: Region, skip: (usize, usize), first: bool) -> Redone {
        let (i, parent) = match region {
            Region::Line => (0, None),
            Region::Slot(i) | Region::Row(i, _) | Region::Chain(i, _) => (i, Some(path[i - 1].0)),
        };
        // What a group holds shows as the group does in its parent.
        let grouped = matches!(region, Region::Slot(_)) && matches!(parent.map(|p| &p.kind), Some(ExprKind::Group(_)));
        let how = match (region, grouped) {
            (Region::Line, _) => Shows::Plain,
            (_, true) if i >= 2 => shows(path, i - 2),
            (_, true) => Shows::Plain,
            _ => shows(path, i - 1),
        };
        let e = path[i].0;
        let mut old = vec![(None, e)];
        let mut from = self.index(e.span.start);
        let mut level: Level<'a, 'd> = Self::body;
        let mut classes: &[Class] = &[];
        match (region, parent.map(|p| &p.kind)) {
            (Region::Line, _) => from = 0,
            (Region::Row(_, k), Some(ExprKind::Infix { first, rest })) => {
                old[0].0 = Some(rest[k].0.entry);
                from = self.index(rest[k].0.span.start);
                classes = row(first.is_none(), rest);
            }
            (Region::Chain(_, j), Some(ExprKind::Juxt(items))) => {
                old.insert(0, (None, &items[j - 1]));
                from = self.index(items[j - 1].span.start);
            }
            (Region::Slot(_), Some(kind)) => level = self.slot_level(path, i, kind),
            _ => return Redone::Diverged,
        }
        let end = if parent.is_none() { self.toks.len() } else { self.index(e.span.end) };

        self.skip = skip;
        self.pos = from;
        self.stop = end - 2;
        self.over = false;
        let errors = self.diags.len();
        let mut new = Vec::new();
        match region {
            Region::Line => new.push((None, self.line(first).expr)),
            Region::Slot(_) => new.push((None, level(self))),
            Region::Row(..) => {
                while self.pos < self.stop
                    && let Some((op, e)) = self.infix_op(classes)
                {
                    new.push((Some(op.entry), e));
                }
            }
            Region::Chain(_, j) => {
                while self.pos < self.stop && self.chain_goes_on(new.is_empty() && j == 1) {
                    new.push((None, self.scripted()));
                }
            }
        }
        let redone = if self.over {
            Redone::Diverged
        } else if self.diags.len() > errors {
            Redone::Differs
        } else if self.pos != self.stop {
            Redone::Diverged
        } else {
            if grouped && let (Some(g), Some((_, e))) = (parent, new.pop()) {
                old = vec![(None, g)];
                new = vec![(None, Expr { kind: ExprKind::Group(Box::new(e)), span: g.span.clone() })];
            }
            let new: Vec<_> = new.iter().map(|(op, e)| (*op, e)).collect();
            if shown(how, &old) == shown(how, &new) { Redone::Same } else { Redone::Differs }
        };
        self.diags.truncate(errors);
        self.skip = (usize::MAX, usize::MAX);
        self.stop = usize::MAX;
        self.over = false;
        redone
    }
}

/// The classes of operators joining a row: those of its first, or, on a
/// line continuing another, relations and arrows.
fn row(continued: bool, rest: &[(Op, Expr)]) -> &'static [Class] {
    if continued { &[Class::Relation, Class::Arrow] } else { std::slice::from_ref(&rest[0].0.entry.class) }
}

/// The widest `@gap`, in em: wider than any page, and small enough for any
/// backend to measure.
const MAX_GAP: f64 = 100.0;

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
            Some([Expr { kind: ExprKind::Number(n), .. }]) => n
                .parse::<f64>()
                .is_ok_and(|n| n > MAX_GAP)
                .then(|| Diagnostic::error(span.clone(), format!("`@gap` is at most {MAX_GAP} em wide"))),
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
