//! Formulas typeset in STIX Two Math, as OpenType math lays them out after
//! TeX: sizes and distances come from the font's MATH table.

use read_fonts::TableProvider;
use read_fonts::tables::glyf::Glyf;
use read_fonts::tables::loca::Loca;
use read_fonts::tables::math::{MathConstant as C, MathConstants};
use read_fonts::types::GlyphId;

use crate::doc::{Class, Math, Variant};
use crate::font::{Font, Fonts, Glyph};

/// A formula laid out: what it draws, from the left end of its baseline,
/// in points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    pub width: f32,
    /// How far it reaches above its baseline, and below it.
    pub ascent: f32,
    pub descent: f32,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A glyph of STIX Two Math at `size` points, its baseline's left end
    /// at `x`, `y`.
    Glyph { x: f32, y: f32, size: f32, glyph: Glyph },
    /// A filled rectangle, from its lower left corner: a fraction's bar.
    Rule { x: f32, y: f32, width: f32, height: f32 },
}

impl Laid {
    /// Draws `other` here too, its baseline's left end at `x`, `y`.
    fn put(&mut self, other: Laid, x: f32, y: f32) {
        self.ascent = self.ascent.max(other.ascent + y);
        self.descent = self.descent.max(other.descent - y);
        self.width = self.width.max(x + other.width);
        self.items.extend(other.items.into_iter().map(|item| match item {
            Item::Glyph { x: gx, y: gy, size, glyph } => Item::Glyph { x: gx + x, y: gy + y, size, glyph },
            Item::Rule { x: rx, y: ry, width, height } => Item::Rule { x: rx + x, y: ry + y, width, height },
        }));
    }

    /// A rule, reaching as far as it does.
    fn rule(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.ascent = self.ascent.max(y + height);
        self.descent = self.descent.max(-y);
        self.width = self.width.max(x + width);
        self.items.push(Item::Rule { x, y, width, height });
    }
}

/// `math` laid out at `size` points: in display style, as a formula of its
/// own, or as one in a line of text.
pub fn lay_out(fonts: &Fonts, math: &Math, size: f32, display: bool) -> Laid {
    let setter = Setter::new(fonts, size);
    setter.lay(math, if display { Style::DISPLAY } else { Style::TEXT })
}

/// How a part of a formula is set, as in TeX: in display style, as a
/// formula of its own; in text style, in a line of text; or smaller, in
/// scripts and fractions. Cramped, under a bar, superscripts rise less.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Style {
    level: Level,
    cramped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Display,
    Text,
    Script,
    ScriptScript,
}

impl Style {
    const DISPLAY: Self = Self { level: Level::Display, cramped: false };
    const TEXT: Self = Self { level: Level::Text, cramped: false };

    fn is_script(self) -> bool {
        self.level >= Level::Script
    }

    /// The style of a fraction's numerator: a size smaller, but for display
    /// style's.
    fn numerator(self) -> Self {
        let level = match self.level {
            Level::Display => Level::Text,
            Level::Text => Level::Script,
            Level::Script | Level::ScriptScript => Level::ScriptScript,
        };
        Self { level, ..self }
    }

    /// The style of a fraction's denominator: as the numerator, cramped.
    fn denominator(self) -> Self {
        Self { cramped: true, ..self.numerator() }
    }
}

struct Setter<'a> {
    fonts: &'a Fonts,
    /// The size of display and text style.
    size: f32,
    units_per_em: f32,
    outlines: Option<(Loca<'a>, Glyf<'a>)>,
    constants: Option<MathConstants<'a>>,
}

impl<'a> Setter<'a> {
    fn new(fonts: &'a Fonts, size: f32) -> Self {
        let face = fonts.face(Font::Math);
        let tables = face.tables();
        let outlines = tables.loca(None).ok().zip(tables.glyf().ok());
        let constants = tables.math().ok().and_then(|m| m.math_constants().ok());
        Self { fonts, size, units_per_em: f32::from(face.units_per_em()), outlines, constants }
    }

    /// The size `style` sets at.
    fn size_of(&self, style: Style) -> f32 {
        let percent = |c| self.constants.as_ref().map_or(100.0, |t| t.constant(c) as f32) / 100.0;
        self.size
            * match style.level {
                Level::Display | Level::Text => 1.0,
                Level::Script => percent(C::ScriptPercentScaleDown),
                Level::ScriptScript => percent(C::ScriptScriptPercentScaleDown),
            }
    }

    /// The font's `constant`, in points at `style`'s size.
    fn constant(&self, constant: C, style: Style) -> f32 {
        let units = self.constants.as_ref().map_or(0, |t| t.constant(constant));
        units as f32 / self.units_per_em * self.size_of(style)
    }

    /// How far `glyph` reaches above its baseline and below it, in em.
    fn extent(&self, glyph: u16) -> (f32, f32) {
        let Some((loca, glyf)) = &self.outlines else { return (0.0, 0.0) };
        match loca.get_glyf(GlyphId::new(glyph.into()), glyf) {
            Ok(Some(g)) => (f32::from(g.y_max()) / self.units_per_em, -f32::from(g.y_min()) / self.units_per_em),
            _ => (0.0, 0.0),
        }
    }

    fn lay(&self, math: &Math, style: Style) -> Laid {
        match math {
            Math::Atom { text, variant, .. } => self.atom(text, *variant, style),
            Math::Row(items) => self.row(items, style),
            Math::Fraction { numerator, denominator } => self.fraction(numerator, denominator, style),
        }
    }

    /// `numerator` over `denominator`, centered on the math axis, a bar
    /// between them.
    fn fraction(&self, numerator: &Math, denominator: &Math, style: Style) -> Laid {
        let display = style.level == Level::Display;
        let pick = |d, t| self.constant(if display { d } else { t }, style);
        let num = self.lay(numerator, style.numerator());
        let den = self.lay(denominator, style.denominator());
        let axis = self.constant(C::AxisHeight, style);
        let bar = self.constant(C::FractionRuleThickness, style);
        let up = pick(C::FractionNumeratorDisplayStyleShiftUp, C::FractionNumeratorShiftUp)
            .max(axis + bar / 2.0 + pick(C::FractionNumDisplayStyleGapMin, C::FractionNumeratorGapMin) + num.descent);
        let down = pick(C::FractionDenominatorDisplayStyleShiftDown, C::FractionDenominatorShiftDown).max(
            den.ascent + pick(C::FractionDenomDisplayStyleGapMin, C::FractionDenominatorGapMin) - (axis - bar / 2.0),
        );
        // A little room at either side, as TeX leaves.
        let pad = self.size_of(style) * 0.12;
        let inner = num.width.max(den.width);
        let mut laid = Laid::default();
        let (nw, dw) = (num.width, den.width);
        laid.put(num, pad + (inner - nw) / 2.0, up);
        laid.put(den, pad + (inner - dw) / 2.0, -down);
        laid.rule(pad, axis - bar / 2.0, inner, bar);
        laid.width = inner + 2.0 * pad;
        laid
    }

    /// `text`'s characters in `variant`'s alphabet, side by side.
    fn atom(&self, text: &str, variant: Variant, style: Style) -> Laid {
        let size = self.size_of(style);
        let text: String = text.chars().map(|c| alphabet(c, variant)).collect();
        let mut laid = Laid::default();
        let mut x = 0.0;
        for g in self.fonts.shape(Font::Math, &text).glyphs {
            let (up, down) = self.extent(g.id);
            laid.ascent = laid.ascent.max(up * size);
            laid.descent = laid.descent.max(down * size);
            let (gx, gy) = (x + g.offset.0 * size / 1000.0, g.offset.1 * size / 1000.0);
            x += g.advance * size / 1000.0;
            laid.items.push(Item::Glyph { x: gx, y: gy, size, glyph: g });
        }
        laid.width = x;
        laid
    }

    /// `items` side by side, with the space their classes call for.
    fn row(&self, items: &[Math], style: Style) -> Laid {
        let classes = classes(items);
        let mu = self.size_of(style) / 18.0;
        let mut laid = Laid::default();
        let mut x = 0.0;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                x += space(classes[i - 1], classes[i], style) * mu;
            }
            let part = self.lay(item, style);
            let width = part.width;
            laid.put(part, x, 0.0);
            x += width;
        }
        laid.width = x;
        laid
    }
}

/// The class each of `items` is spaced as: a binary operator that lacks an
/// operand on either side is an ordinary atom, as a sign is.
fn classes(items: &[Math]) -> Vec<Class> {
    let mut out: Vec<Class> = items
        .iter()
        .map(|m| match m {
            Math::Atom { class, .. } => *class,
            _ => Class::Ordinary,
        })
        .collect();
    for i in 0..out.len() {
        let before = i.checked_sub(1).map(|j| out[j]);
        let after = out.get(i + 1).copied();
        let no_left = before.is_none_or(|c| {
            matches!(c, Class::Binary | Class::Operator | Class::Relation | Class::Opening | Class::Punctuation)
        });
        let no_right = after.is_none_or(|c| matches!(c, Class::Relation | Class::Closing | Class::Punctuation));
        if out[i] == Class::Binary && (no_left || no_right) {
            out[i] = Class::Ordinary;
        }
    }
    out
}

/// The space between atoms of classes `left` and `right`, in eighteenths
/// of an em, as TeX sets it: thin, medium or thick, and in scripts only
/// the thin space around an operator.
fn space(left: Class, right: Class, style: Style) -> f32 {
    use Class::*;
    const THIN: f32 = 3.0;
    const MEDIUM: f32 = 4.0;
    const THICK: f32 = 5.0;
    let (space, in_scripts) = match (left, right) {
        (Ordinary | Closing, Operator) | (Operator, Ordinary | Operator) => (THIN, true),
        (Binary, _) | (_, Binary) => (MEDIUM, false),
        (Relation, Relation | Closing | Punctuation) | (Opening, Relation) => (0.0, false),
        (Relation, _) | (_, Relation) => (THICK, false),
        (Punctuation, _) => (THIN, false),
        _ => (0.0, false),
    };
    if style.is_script() && !in_scripts { 0.0 } else { space }
}

/// `c` in `variant`'s alphabet, from Unicode's mathematical alphanumeric
/// symbols; as it is if the alphabet lacks it.
fn alphabet(c: char, variant: Variant) -> char {
    let offset = |from: char, to: u32| char::from_u32(to + (c as u32 - from as u32)).unwrap_or(c);
    match (variant, c) {
        (Variant::Upright, _) => c,
        (Variant::Italic, 'h') => 'ℎ',
        (Variant::Italic, 'A'..='Z') => offset('A', 0x1D434),
        (Variant::Italic, 'a'..='z') => offset('a', 0x1D44E),
        (Variant::Italic, 'α'..='ω') => offset('α', 0x1D6FC),
        (Variant::Italic, 'ϵ') => '𝜖',
        (Variant::Italic, 'ϑ') => '𝜗',
        (Variant::Italic, 'ϰ') => '𝜘',
        (Variant::Italic, 'ϕ') => '𝜙',
        (Variant::Italic, 'ϱ') => '𝜚',
        (Variant::Italic, 'ϖ') => '𝜛',
        (Variant::Bold, 'A'..='Z') => offset('A', 0x1D400),
        (Variant::Bold, 'a'..='z') => offset('a', 0x1D41A),
        (Variant::Bold, '0'..='9') => offset('0', 0x1D7CE),
        (Variant::Bold, 'Α'..='Ω') => offset('Α', 0x1D6A8),
        (Variant::Bold, 'α'..='ω') => offset('α', 0x1D6C2),
        (Variant::DoubleStruck, _) => match c {
            'C' => 'ℂ',
            'H' => 'ℍ',
            'N' => 'ℕ',
            'P' => 'ℙ',
            'Q' => 'ℚ',
            'R' => 'ℝ',
            'Z' => 'ℤ',
            'A'..='Z' => offset('A', 0x1D538),
            'a'..='z' => offset('a', 0x1D552),
            '0'..='9' => offset('0', 0x1D7D8),
            _ => c,
        },
        (Variant::Calligraphic, _) => match c {
            'B' => 'ℬ',
            'E' => 'ℰ',
            'F' => 'ℱ',
            'H' => 'ℋ',
            'I' => 'ℐ',
            'L' => 'ℒ',
            'M' => 'ℳ',
            'R' => 'ℛ',
            'e' => 'ℯ',
            'g' => 'ℊ',
            'o' => 'ℴ',
            'A'..='Z' => offset('A', 0x1D49C),
            'a'..='z' => offset('a', 0x1D4B6),
            _ => c,
        },
        (Variant::Fraktur, _) => match c {
            'C' => 'ℭ',
            'H' => 'ℌ',
            'I' => 'ℑ',
            'R' => 'ℜ',
            'Z' => 'ℨ',
            'A'..='Z' => offset('A', 0x1D504),
            'a'..='z' => offset('a', 0x1D51E),
            _ => c,
        },
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(text: &str, class: Class) -> Math {
        Math::atom(text, class)
    }

    fn laid(math: &Math) -> Laid {
        lay_out(&Fonts::default(), math, 10.0, false)
    }

    #[test]
    fn letters_take_their_alphabet() {
        assert_eq!(alphabet('x', Variant::Italic), '𝑥');
        assert_eq!(alphabet('h', Variant::Italic), 'ℎ');
        assert_eq!(alphabet('β', Variant::Italic), '𝛽');
        assert_eq!(alphabet('Γ', Variant::Italic), 'Γ', "capital Greek stays upright");
        assert_eq!(alphabet('2', Variant::Italic), '2');
        assert_eq!(alphabet('R', Variant::DoubleStruck), 'ℝ');
        assert_eq!(alphabet('A', Variant::DoubleStruck), '𝔸');
        assert_eq!(alphabet('L', Variant::Calligraphic), 'ℒ');
        assert_eq!(alphabet('g', Variant::Fraktur), '𝔤');
        assert_eq!(alphabet('v', Variant::Bold), '𝐯');
        assert_eq!(alphabet('x', Variant::Upright), 'x');
    }

    #[test]
    fn an_atom_is_its_glyphs_and_their_extent() {
        let x = laid(&Math::Atom { text: "x".into(), class: Class::Ordinary, variant: Variant::Italic });
        let [Item::Glyph { glyph, size, .. }] = x.items.as_slice() else { panic!("{x:?}") };
        assert_eq!((glyph.text.as_str(), *size), ("𝑥", 10.0));
        assert!(glyph.id != 0 && x.width > 3.0 && x.ascent > 3.0 && x.ascent < 6.0 && x.descent < 0.5, "{x:?}");
    }

    #[test]
    fn atoms_are_spaced_by_their_classes() {
        // The space after each atom but the last, in eighteenths of an em.
        let gaps = |items: Vec<Math>| -> Vec<f32> {
            let l = laid(&Math::Row(items));
            let mu = 10.0 / 18.0;
            l.items
                .windows(2)
                .map(|w| match w {
                    [Item::Glyph { x: x0, size, glyph, .. }, Item::Glyph { x: x1, .. }] => {
                        ((x1 - x0 - glyph.advance * size / 1000.0) / mu * 100.0).round() / 100.0
                    }
                    _ => panic!("{w:?}"),
                })
                .collect()
        };
        let a = || atom("a", Class::Ordinary);
        let plus = || atom("+", Class::Binary);
        assert_eq!(gaps(vec![a(), plus(), a(), atom("=", Class::Relation), a()]), [4.0, 4.0, 5.0, 5.0]);
        assert_eq!(gaps(vec![plus(), a()]), [0.0], "a sign");
        assert_eq!(gaps(vec![a(), atom(",", Class::Punctuation), a()]), [0.0, 3.0]);
        assert_eq!(gaps(vec![atom("sin", Class::Operator), a()]), [0.0, 0.0, 3.0]);
        assert_eq!(gaps(vec![atom("(", Class::Opening), plus(), a(), atom(")", Class::Closing)]), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_fraction_stands_over_the_axis_a_bar_between() {
        let frac = |display| {
            let f = Math::Fraction {
                numerator: Box::new(atom("1", Class::Ordinary)),
                denominator: Box::new(Math::Row(vec![atom("2", Class::Ordinary), atom("x", Class::Ordinary)])),
            };
            lay_out(&Fonts::default(), &f, 10.0, display)
        };
        let (text, display) = (frac(false), frac(true));
        let ys = |l: &Laid| -> Vec<(f32, f32)> {
            l.items
                .iter()
                .map(|i| match i {
                    Item::Glyph { y, size, .. } => (*y, *size),
                    Item::Rule { y, height, .. } => (*y, *height),
                })
                .collect()
        };
        let [(up, num), (down, den), _, (bar, thick)] = ys(&text)[..] else { panic!("{text:?}") };
        assert!(up > bar + thick && down < bar && down < 0.0 && bar > 0.0, "{text:?}");
        assert!(num < 10.0 && num == den, "script size in text style: {num}");
        let [(dup, dnum), ..] = ys(&display)[..] else { panic!() };
        assert!(dup > up && dnum == 10.0, "display style is bigger and further apart");
        let Item::Rule { width, x, .. } = text.items[3] else { panic!() };
        assert!(x > 0.0 && (width + 2.0 * x - text.width).abs() < 1e-4, "the bar spans it, but for a little room");
        assert_eq!(
            Math::Fraction {
                numerator: Box::new(atom("1", Class::Ordinary)),
                denominator: Box::new(Math::Row(vec![]))
            }
            .text(),
            "1/()"
        );
    }
}
