//! Rin math, lowered from rinc's tree for the backends that draw it.
//!
//! The tree carries each formula parsed; it is lowered where it meets a
//! backend.

use rinc::math::Mode;
use rinc::math::ast::{Expr, ExprKind, Postfix};
use rinc::math::library::{Class, Structure, Style};

pub use rinc::math::library;

/// Formulas longer than this, in bytes, are shown as written: each glyph
/// of an SVG is an outline of its own, hundreds of bytes long, so a
/// formula as long as a document can be would take gigabytes.
const MAX_SVG_SOURCE: usize = 16 * 1024;

/// The Rin formula `formula` typeset as SVG, as the PDF sets it (see
/// `rinpdf::formula_svg`), its text in `font`, the family the front matter
/// names; `None` when the PDF sets it as written, because it has errors or
/// holds what rinpdf doesn't typeset yet, or when it is longer than
/// `MAX_SVG_SOURCE` bytes. A family that can't set the text leaves it in STIX
/// Two Text here; the PDF's export says why.
pub fn to_svg(formula: &rinc::math::Standalone, font: Option<&rinpdf::doc::Family>) -> Option<String> {
    if formula.source.len() > MAX_SVG_SOURCE {
        return None;
    }
    let display = formula.mode == Mode::Display;
    match typeset(&formula.source, &formula.parsed).0 {
        rinpdf::doc::Formula::Set(math) => {
            rinpdf::formula_svg(&math, display, font).or_else(|_| rinpdf::formula_svg(&math, display, None)).ok()
        }
        rinpdf::doc::Formula::Written(_) => None,
    }
}

/// The formula `src`, parsed as `parsed`, for rinpdf to typeset; set as
/// written if it has errors, or holds what rinpdf doesn't typeset yet. With
/// it, what of `src` the PDF can't typeset yet when it parses but is set as
/// written: the smallest part it can't set (its range in `src`), or the
/// whole formula when each part can be set but not together.
pub(crate) fn typeset(
    src: &str,
    parsed: &rinc::math::Parsed,
) -> (rinpdf::doc::Formula, Option<std::ops::Range<usize>>) {
    use rinpdf::doc::Formula;
    let lines = &parsed.formula.lines;
    let set = match lines.as_slice() {
        _ if !parsed.is_ok() => None,
        [line] => pdf(&line.expr),
        // Lined up at their first relations if one continues another.
        _ if lines.iter().any(|l| l.continues) => {
            let parts = |l: &rinc::math::ast::Line| {
                let (mut left, mut right) = (Vec::new(), Vec::new());
                pdf_aligned(&l.expr, &mut left, &mut right)?;
                Some((rinpdf::doc::Math::Row(left), rinpdf::doc::Math::Row(right)))
            };
            lines.iter().map(parts).collect::<Option<_>>().map(rinpdf::doc::Math::Aligned)
        }
        _ => lines.iter().map(|l| pdf(&l.expr)).collect::<Option<_>>().map(rinpdf::doc::Math::Lines),
    };
    match set {
        Some(set) => (Formula::Set(set), None),
        None => {
            let written = Formula::Written(src.split_whitespace().collect::<Vec<_>>().join(" "));
            if !parsed.is_ok() {
                return (written, None);
            }
            let mut smallest: Option<std::ops::Range<usize>> = None;
            for line in lines {
                line.expr.walk(&mut |e| {
                    if pdf(e).is_none() && smallest.as_ref().is_none_or(|s| e.span.len() < s.len()) {
                        smallest = Some(e.span.clone());
                    }
                });
            }
            (written, Some(smallest.unwrap_or(0..src.len())))
        }
    }
}

/// `e` as rinpdf's formula, if rinpdf typesets all of it.
fn pdf(e: &Expr) -> Option<rinpdf::doc::Math> {
    use rinpdf::doc::{Class as C, Math, Variant};
    let atom = |text: &str, class, variant| Math::Atom { text: text.to_owned(), class, variant };
    Some(match &e.kind {
        ExprKind::Number(n) => atom(n, C::Ordinary, Variant::Upright),
        ExprKind::Letter(c) => atom(&c.to_string(), C::Ordinary, Variant::Italic),
        ExprKind::Escape(c) => atom(&c.to_string(), C::Ordinary, Variant::Upright),
        ExprKind::Text(t) => Math::Text(t.clone()),
        // An operator alone, as a sign is: `*` is then the asterisk.
        ExprKind::Lone(entry) if entry.name == "*" => atom("∗", C::Ordinary, Variant::Upright),
        ExprKind::Lone(entry) => atom(entry.text, C::Ordinary, Variant::Upright),
        ExprKind::Symbol(entry) => {
            let (class, variant) = match entry.class {
                // Letters slant, as variables do; symbols have no slant.
                Class::Ordinary => (C::Ordinary, Variant::Italic),
                Class::Function | Class::Limit => (C::Operator, Variant::Upright),
                _ => (pdf_class(entry.class)?, Variant::Upright),
            };
            atom(entry.text, class, variant)
        }
        // A differential after something has a thin space before it. An
        // application in a chain of atoms is set in it as its parts.
        ExprKind::Juxt(items) => {
            let mut row = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 && matches!(item.kind, ExprKind::Differential(_)) {
                    row.push(Math::Space(3.0));
                }
                if ends_chain(items) { row.push(pdf(item)?) } else { row.extend(items_of(item)?) }
            }
            Math::Row(row)
        }
        _ if applied(e) => Math::Row(items_of(e)?),
        ExprKind::Differential(arg) => {
            let d = atom("d", C::Ordinary, Variant::Upright);
            match arg {
                Some(a) => Math::Row(vec![d, pdf(a)?]),
                None => d,
            }
        }
        ExprKind::Large { op, sub, sup, body } => {
            let script = |s: &Option<Box<Expr>>| match s {
                None => Some(None),
                Some(e) => pdf(e).map(|m| Some(Box::new(m))),
            };
            // Integrals' limits are beside them.
            let beside = matches!(op.name, "int" | "iint" | "iiint" | "oint");
            let large = Math::Large { text: op.text.to_owned(), sub: script(sub)?, sup: script(sup)?, beside };
            Math::Row(vec![large, pdf(body)?])
        }
        ExprKind::Group(inner) => pdf(inner)?,
        ExprKind::Scripts { base, sub, sup } => {
            // No script, or one rinpdf typesets.
            let script = |s: &Option<Box<Expr>>| match s {
                None => Some(None),
                Some(e) => pdf(e).map(|m| Some(Box::new(m))),
            };
            Math::Scripts { base: Box::new(pdf(base)?), sub: script(sub)?, sup: script(sup)? }
        }
        ExprKind::Postfix { base, op } => postfix(pdf(base)?, *op),

        ExprKind::Fenced { open, close, body } => {
            let body = match body {
                Some(b) => pdf(b)?,
                None => Math::Row(Vec::new()),
            };
            Math::Fenced { open: Some(*open), close: Some(*close), body: Box::new(body) }
        }
        ExprKind::Call { entry, rows } => {
            let Class::Structure(structure) = entry.class else { return None };
            let only = || match rows.as_slice() {
                [row] => match row.as_slice() {
                    [e] => pdf(e),
                    _ => None,
                },
                _ => None,
            };
            let fence =
                |open, close| Some(Math::Fenced { open: Some(open), close: Some(close), body: Box::new(only()?) });
            match structure {
                Structure::Abs => fence('|', '|')?,
                Structure::Norm => fence('‖', '‖')?,
                Structure::Floor => fence('⌊', '⌋')?,
                Structure::Ceil => fence('⌈', '⌉')?,
                Structure::Style(s) => {
                    let variant = match s {
                        Style::Bold => Variant::Bold,
                        Style::DoubleStruck => Variant::DoubleStruck,
                        Style::Calligraphic => Variant::Calligraphic,
                        Style::Fraktur => Variant::Fraktur,
                    };
                    restyle(only()?, variant)
                }
                Structure::Vec | Structure::Mat | Structure::Cases => {
                    let cells = |r: &Vec<Expr>| r.iter().map(pdf).collect::<Option<Vec<_>>>();
                    let mut table: Vec<Vec<Math>> = rows.iter().map(cells).collect::<Option<_>>()?;
                    if structure == Structure::Vec {
                        // A vector's entries are one row, set as a column.
                        table = table.into_iter().flatten().map(|c| vec![c]).collect();
                    }
                    let cases = structure == Structure::Cases;
                    let align = if cases { rinpdf::doc::Align::Left } else { rinpdf::doc::Align::Center };
                    let body = Box::new(Math::Table { rows: table, align });
                    let (open, close) = if cases { ('{', None) } else { ('(', Some(')')) };
                    Math::Fenced { open: Some(open), close, body }
                }
                Structure::Binom => match rows.as_slice() {
                    [row] => match row.as_slice() {
                        [n, k] => {
                            let body = Box::new(Math::Stack { top: Box::new(pdf(n)?), bottom: Box::new(pdf(k)?) });
                            Math::Fenced { open: Some('('), close: Some(')'), body }
                        }
                        _ => return None,
                    },
                    _ => return None,
                },
                Structure::Accent(accent) => Math::Accent { accent, base: Box::new(only()?) },
                Structure::Sqrt => Math::Radical { index: None, body: Box::new(only()?) },
                // rinpdf's spaces are in eighteenths of an em.
                Structure::Gap => match rows.as_slice() {
                    [row] => match row.as_slice() {
                        [Expr { kind: ExprKind::Number(n), .. }] => Math::Space(n.parse::<f32>().ok()? * 18.0),
                        _ => return None,
                    },
                    _ => return None,
                },
                Structure::Root => match rows.as_slice() {
                    [row] => match row.as_slice() {
                        [n, x] => Math::Radical { index: Some(Box::new(pdf(n)?)), body: Box::new(pdf(x)?) },
                        _ => return None,
                    },
                    _ => return None,
                },
                _ => return None,
            }
        }
        ExprKind::Frac { num, den } => {
            Math::Fraction { numerator: Box::new(pdf(num)?), denominator: Box::new(pdf(den)?) }
        }
        ExprKind::Signed { sign, operand } => {
            Math::Row(vec![atom(sign.entry.text, C::Binary, Variant::Upright), pdf(operand)?])
        }
        ExprKind::Infix { first, rest } => {
            let mut row = Vec::new();
            if let Some(first) = first {
                row.push(pdf(first)?);
            }
            for (op, operand) in rest {
                row.push(atom(op.entry.text, pdf_class(op.entry.class)?, Variant::Upright));
                row.push(pdf(operand)?);
            }
            Math::Row(row)
        }
        _ => return None,
    })
}

/// `base` with the postfix operator `op` after it. Primes are a
/// superscript, as they are written by hand.
fn postfix(base: rinpdf::doc::Math, op: Postfix) -> rinpdf::doc::Math {
    use rinpdf::doc::{Class as C, Math, Variant};
    let atom = |text: &str, class| Math::Atom { text: text.to_owned(), class, variant: Variant::Upright };
    match op {
        Postfix::Primes(n) => {
            let primes = match n {
                1 => "′".to_owned(),
                2 => "″".to_owned(),
                3 => "‴".to_owned(),
                n => "′".repeat(usize::from(n)),
            };
            Math::Scripts { base: Box::new(base), sub: None, sup: Some(Box::new(atom(&primes, C::Ordinary))) }
        }
        Postfix::Factorial => Math::Row(vec![base, atom("!", C::Closing)]),
    }
}

/// Whether `items`, side by side, are a chain and the large operators and
/// differentials that ended it, rather than a chain of atoms: atoms are
/// never these.
fn ends_chain(items: &[Expr]) -> bool {
    items.get(1).is_some_and(|e| matches!(e.kind, ExprKind::Large { .. } | ExprKind::Differential(_)))
}

/// Whether `e` is an application, or one with postfix operators and
/// scripts after it.
fn applied(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Apply { .. } => true,
        ExprKind::Scripts { base, .. } | ExprKind::Postfix { base, .. } => applied(base),
        _ => false,
    }
}

/// What `e` sets side by side in the row it is in. An application is its
/// head and its bracket, with what follows the bracket on the bracket, so
/// that it is set as a function beside a bracket always was, spaced in the
/// row as they are.
fn items_of(e: &Expr) -> Option<Vec<rinpdf::doc::Math>> {
    use rinpdf::doc::Math;
    let wrap = |base: &Expr, f: &dyn Fn(Math) -> Option<Math>| {
        let mut items = items_of(base)?;
        let last = items.pop()?;
        items.push(f(last)?);
        Some(items)
    };
    let script = |s: &Option<Box<Expr>>| match s {
        None => Some(None),
        Some(e) => pdf(e).map(|m| Some(Box::new(m))),
    };
    match &e.kind {
        ExprKind::Apply { head, arg } => Some(vec![pdf(head)?, pdf(arg)?]),
        ExprKind::Scripts { base, sub, sup } if applied(base) => {
            wrap(base, &|last| Some(Math::Scripts { base: Box::new(last), sub: script(sub)?, sup: script(sup)? }))
        }
        ExprKind::Postfix { base, op } if applied(base) => wrap(base, &|last| Some(postfix(last, *op))),
        _ => Some(vec![pdf(e)?]),
    }
}

/// `e` in two parts, `left` of its first relation and `right` from it on:
/// the relation of its outermost chain of relations, or of its first item
/// if that is a list. Whether it has one.
fn pdf_aligned(e: &Expr, left: &mut Vec<rinpdf::doc::Math>, right: &mut Vec<rinpdf::doc::Math>) -> Option<bool> {
    use rinpdf::doc::{Math, Variant};
    let ExprKind::Infix { first, rest } = &e.kind else {
        left.push(pdf(e)?);
        return Some(false);
    };
    let class = rest.first().map(|(op, _)| op.entry.class);
    let aligns = matches!(class, Some(Class::Relation | Class::Arrow));
    let mut placed = match first {
        None => false,
        Some(f) if aligns || class == Some(Class::Separator) => pdf_aligned(f, left, right)?,
        Some(f) => {
            left.push(pdf(f)?);
            false
        }
    };
    for (op, x) in rest {
        placed |= aligns;
        let side = if placed { &mut *right } else { &mut *left };
        let text = op.entry.text.to_owned();
        side.push(Math::Atom { text, class: pdf_class(op.entry.class)?, variant: Variant::Upright });
        side.push(pdf(x)?);
    }
    Some(placed)
}

/// `m` with its letters and digits in `variant`'s alphabet.
fn restyle(m: rinpdf::doc::Math, variant: rinpdf::doc::Variant) -> rinpdf::doc::Math {
    use rinpdf::doc::{Class as C, Math};
    let all = |items: Vec<Math>| items.into_iter().map(|m| restyle(m, variant)).collect();
    let boxed = |m: Box<Math>| Box::new(restyle(*m, variant));
    match m {
        Math::Atom { text, class: C::Ordinary, .. } => Math::Atom { text, class: C::Ordinary, variant },
        Math::Row(items) => Math::Row(all(items)),
        Math::Fraction { numerator, denominator } => {
            Math::Fraction { numerator: boxed(numerator), denominator: boxed(denominator) }
        }
        Math::Scripts { base, sub, sup } => {
            Math::Scripts { base: boxed(base), sub: sub.map(boxed), sup: sup.map(boxed) }
        }
        Math::Fenced { open, close, body } => Math::Fenced { open, close, body: boxed(body) },
        Math::Radical { index, body } => Math::Radical { index: index.map(boxed), body: boxed(body) },
        Math::Large { text, sub, sup, beside } => {
            Math::Large { text, sub: sub.map(boxed), sup: sup.map(boxed), beside }
        }
        Math::Accent { accent, base } => Math::Accent { accent, base: boxed(base) },
        Math::Stack { top, bottom } => Math::Stack { top: boxed(top), bottom: boxed(bottom) },
        Math::Table { rows, align } => Math::Table { rows: rows.into_iter().map(all).collect(), align },
        Math::Lines(lines) => Math::Lines(all(lines)),
        Math::Aligned(lines) => {
            Math::Aligned(lines.into_iter().map(|(a, b)| (restyle(a, variant), restyle(b, variant))).collect())
        }
        other => other,
    }
}

/// How an operator of `class` is spaced.
fn pdf_class(class: Class) -> Option<rinpdf::doc::Class> {
    use rinpdf::doc::Class as C;
    Some(match class {
        Class::Sum | Class::Product => C::Binary,
        Class::Relation | Class::Arrow => C::Relation,
        Class::Separator => C::Punctuation,
        Class::Ordinary => C::Ordinary,
        Class::Function | Class::Limit => C::Operator,
        Class::Large | Class::Structure(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `src` for rinpdf, parsed here.
    fn to_pdf(src: &str, display: bool) -> rinpdf::doc::Formula {
        typeset(src, &rinc::math::parse(src, mode(display))).0
    }

    /// What of `src`, parsed here, the PDF can't typeset yet.
    fn untypeset(src: &str, display: bool) -> Option<std::ops::Range<usize>> {
        typeset(src, &rinc::math::parse(src, mode(display))).1
    }

    /// `e` as the parser read it before applications: a function and its
    /// bracket side by side in the chain, what follows the bracket on it.
    fn unapplied(e: &Expr) -> Expr {
        let b = |e: &Expr| Box::new(unapplied(e));
        let o = |e: &Option<Box<Expr>>| e.as_deref().map(b);
        // The items of the chain an applied `e` was.
        let items = |e: &Expr| match unapplied(e).kind {
            ExprKind::Juxt(items) => items,
            _ => unreachable!("an application was a chain"),
        };
        let kind = match &e.kind {
            ExprKind::Apply { head, arg } => ExprKind::Juxt(vec![unapplied(head), unapplied(arg)]),
            ExprKind::Scripts { base, sub, sup } if applied(base) => {
                let mut items = items(base);
                let last = Box::new(items.pop().unwrap());
                let span = last.span.start..e.span.end;
                items.push(Expr { kind: ExprKind::Scripts { base: last, sub: o(sub), sup: o(sup) }, span });
                ExprKind::Juxt(items)
            }
            ExprKind::Postfix { base, op } if applied(base) => {
                let mut items = items(base);
                let last = Box::new(items.pop().unwrap());
                let span = last.span.start..e.span.end;
                items.push(Expr { kind: ExprKind::Postfix { base: last, op: *op }, span });
                ExprKind::Juxt(items)
            }
            ExprKind::Juxt(old) => {
                let mut new = Vec::new();
                for item in old {
                    if applied(item) && !ends_chain(old) { new.extend(items(item)) } else { new.push(unapplied(item)) }
                }
                ExprKind::Juxt(new)
            }
            ExprKind::Frac { num, den } => ExprKind::Frac { num: b(num), den: b(den) },
            ExprKind::Scripts { base, sub, sup } => ExprKind::Scripts { base: b(base), sub: o(sub), sup: o(sup) },
            ExprKind::Postfix { base, op } => ExprKind::Postfix { base: b(base), op: *op },
            ExprKind::Signed { sign, operand } => ExprKind::Signed { sign: sign.clone(), operand: b(operand) },
            ExprKind::Group(inner) => ExprKind::Group(b(inner)),
            ExprKind::Fenced { open, close, body } => ExprKind::Fenced { open: *open, close: *close, body: o(body) },
            ExprKind::Call { entry, rows } => {
                ExprKind::Call { entry, rows: rows.iter().map(|r| r.iter().map(unapplied).collect()).collect() }
            }
            ExprKind::Differential(arg) => ExprKind::Differential(o(arg)),
            ExprKind::Large { op, sub, sup, body } => ExprKind::Large { op, sub: o(sub), sup: o(sup), body: b(body) },
            ExprKind::Infix { first, rest } => ExprKind::Infix {
                first: o(first),
                rest: rest.iter().map(|(op, e)| (op.clone(), unapplied(e))).collect(),
            },
            other => other.clone(),
        };
        Expr { kind, span: e.span.clone() }
    }

    #[test]
    fn applications_are_drawn_as_a_function_beside_its_bracket_was() {
        let spec = include_str!("../../rinc/spec/math.md");
        let (_, cases) = spec.split_once("## Test cases").unwrap();
        let mut applied_formulas = 0;
        let extra = [
            "2@sin(x)^2@cos(x)!",
            "@sin(x)'^2_i y",
            "a@log_2(x)^3/@max(a,b)!",
            "-@sin(@sin(x)^2)^2",
            "@sin(x) @dx",
            "2@sin(x) @sum_i x_i",
            "@int @cos(t)^2 @dt",
        ];
        let sources = cases.lines().filter_map(|l| l.split_once(" ⟶ ")).map(|(src, _)| src.replace('⏎', "\n"));
        for src in sources.chain(extra.map(str::to_owned)) {
            for display in [false, true] {
                let parsed = rinc::math::parse(&src, mode(display));
                if !parsed.is_ok() {
                    continue;
                }
                let mut before = parsed.clone();
                for line in &mut before.formula.lines {
                    line.expr = unapplied(&line.expr);
                }
                if before != parsed {
                    applied_formulas += 1;
                }
                assert_eq!(typeset(&src, &parsed).0, typeset(&src, &before).0, "{src:?}");
            }
        }
        assert!(applied_formulas > 40, "only {applied_formulas} formulas apply a function");
        // Apart from the parser's reading: a group is drawn without its
        // brackets, and nothing in it applies to what is outside.
        let drawn = |src: &str| typeset(src, &rinc::math::parse(src, Mode::Inline)).0;
        assert_eq!(drawn("@sin(x)^2"), drawn("@(@sin)(x)^2"), "the script is on the bracket");
        assert_eq!(drawn("2^@sin(x)"), drawn("2^@(@sin(x))"), "the bracket is in the script");
    }

    fn mode(display: bool) -> Mode {
        if display { Mode::Display } else { Mode::Inline }
    }

    fn to_svg(src: &str, display: bool, font: Option<&rinpdf::doc::Family>) -> Option<String> {
        super::to_svg(&rinc::math::Standalone::parse(src, mode(display)), font)
    }

    #[test]
    fn formulas_become_svg_unless_written_out() {
        let svg = to_svg("@(a+b)/2", true, None).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains("<path ") && svg.contains("<rect "), "{svg}");
        assert_ne!(to_svg("@sum_i x_i", false, None), to_svg("@sum_i x_i", true, None));
        assert_eq!(to_svg("e^-x^2", false, None), None);
        // Its text in the document's font.
        let mono = std::sync::Arc::new(include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf").to_vec());
        let mono = rinpdf::doc::Family::find("Noto Sans Mono", [mono]).unwrap();
        assert_ne!(to_svg("\"if\" x", false, Some(&mono)), to_svg("\"if\" x", false, None));
    }

    #[test]
    fn formulas_too_long_to_draw_are_written_out() {
        // Each digit was a few hundred bytes of SVG, without end.
        let svg = to_svg(&"1".repeat(MAX_SVG_SOURCE), false, None).unwrap();
        assert!(svg.len() < 8 * 1024 * 1024, "{}", svg.len());
        let t = std::time::Instant::now();
        assert_eq!(to_svg(&"1".repeat(MAX_SVG_SOURCE + 1), false, None), None);
        assert_eq!(to_svg(&"1".repeat(1_000_000), true, None), None);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
    }

    #[test]
    fn every_formula_of_the_spec_is_typeset() {
        // The spec's formulas (`rinc/spec/math.md`), each that parses.
        let spec = include_str!("../../rinc/spec/math.md");
        let (_, tail) = spec.split_once("## Test cases").unwrap();
        let (_, block) = tail.split_once("```text\n").unwrap();
        let (block, _) = block.split_once("```").unwrap();
        let formulas: Vec<String> = block
            .lines()
            .filter_map(|l| l.split_once(" ⟶ ").map(|(src, _)| src.replace('⏎', "\n")))
            .filter(|src| rinc::math::parse(src, rinc::math::Mode::Display).is_ok())
            .collect();
        assert!(formulas.len() > 50, "{}", formulas.len());
        let unset: Vec<&String> = formulas.iter().filter(|f| untypeset(f, true).is_some()).collect();
        assert!(unset.is_empty(), "{unset:?}");
        assert_eq!(untypeset("x + (y", false), None, "an error says what is wrong");
    }

    #[test]
    fn formulas_lower_to_rinpdfs_structure_or_stay_as_written() {
        use rinpdf::doc::{Class as C, Formula, Math, Variant as V};
        let atom = |t: &str, c, v| Math::Atom { text: t.into(), class: c, variant: v };
        let Formula::Set(Math::Row(row)) = to_pdf("2x + @alpha = -@sin y", false) else { panic!() };
        assert_eq!(
            row,
            [
                Math::Row(vec![
                    Math::Row(vec![atom("2", C::Ordinary, V::Upright), atom("x", C::Ordinary, V::Italic)]),
                    atom("+", C::Binary, V::Upright),
                    atom("α", C::Ordinary, V::Italic),
                ]),
                atom("=", C::Relation, V::Upright),
                Math::Row(vec![
                    atom("−", C::Binary, V::Upright),
                    Math::Row(vec![atom("sin", C::Operator, V::Upright), atom("y", C::Ordinary, V::Italic)]),
                ]),
            ]
        );
        let e = |src| match to_pdf(src, false) {
            Formula::Set(m) => m,
            Formula::Written(w) => panic!("{w}"),
        };
        assert_eq!(e("@e"), e("e"), "Euler's number is drawn as `@pi` is: an italic letter");
        assert_eq!(e("@e"), atom("e", C::Ordinary, V::Italic));
        assert_eq!(to_pdf("a  +\n b ^", true), Formula::Written("a + b ^".into()), "an error");
        let Formula::Set(Math::Aligned(lines)) = to_pdf("a = b\n  = c\nd -> e", true) else { panic!() };
        let texts: Vec<(String, String)> = lines.iter().map(|(l, r)| (l.text(), r.text())).collect();
        assert_eq!(texts, [("a".into(), "=b".into()), ("".into(), "=c".into()), ("d".into(), "→e".into())]);
        let Formula::Set(Math::Lines(lines)) = to_pdf("a = b\nc = d", true) else { panic!() };
        assert_eq!(lines.len(), 2);
        let text = |src| match to_pdf(src, false) {
            Formula::Set(f) => f.text(),
            Formula::Written(w) => panic!("{w}"),
        };
        assert_eq!(text("@(a+b)/c"), "(a+b)/c");
        assert_eq!(text("x_i^2 + f'' + n!"), "x_i^2+f^″+n!");
        assert_eq!(text("f(x) = [0, 1) + @abs(@floor(y))"), "f(x)=[0,1)+|⌊y⌋|");
        assert_eq!(text("@sqrt(2) + @root(3, x+1)"), "√2+3√(x+1)");
        let Formula::Set(Math::Row(row)) = to_pdf("@bb(R)^n + @bold(v_1) + \"if x\"", false) else { panic!() };
        let scripts = |base, sub: Option<Math>, sup: Option<Math>| Math::Scripts {
            base: Box::new(base),
            sub: sub.map(Box::new),
            sup: sup.map(Box::new),
        };
        assert_eq!(
            row[0],
            scripts(atom("R", C::Ordinary, V::DoubleStruck), None, Some(atom("n", C::Ordinary, V::Italic)))
        );
        assert_eq!(row[2], scripts(atom("v", C::Ordinary, V::Bold), Some(atom("1", C::Ordinary, V::Bold)), None));
        assert_eq!(row[4], Math::Text("if x".into()));
        assert_eq!(
            text("@binom(n, k) + @vec(1, 2) + @mat(a, b; c, d) + @cases(1, x > 0; 0)"),
            "(n¦k)+(1; 2)+(a, b; c, d)+{1, x>0; 0"
        );
        assert_eq!(text("@sum_(i=1)^n i + @int_0^1 x @dx"), "∑_(i=1)^ni+∫_0^1x dx");
        // A gap is as wide as it says, in em; text keeps its spaces.
        let Formula::Set(Math::Row(row)) = to_pdf("@gap(1.5) \" if \"", false) else { panic!() };
        assert_eq!(row, [Math::Space(27.0), Math::Text(" if ".into())]);
    }

    #[test]
    fn a_gap_too_wide_is_written_out_in_the_preview_and_the_pdf() {
        let huge = format!("@gap(2{})", "0".repeat(37));
        assert_eq!(to_svg(&huge, false, None), None);
        assert_eq!(to_pdf(&huge, false), rinpdf::doc::Formula::Written(huge.clone()));
        let widest = to_svg("@gap(100)", false, None).unwrap();
        assert!(!widest.contains("inf") && !widest.contains("NaN"), "{widest}");
    }
}
