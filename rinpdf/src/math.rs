//! Formulas typeset in STIX Two Math, as OpenType math lays them out after
//! TeX: sizes and distances come from the font's MATH table.

use read_fonts::TableProvider;
use read_fonts::tables::glyf::Glyf;
use read_fonts::tables::loca::Loca;
use read_fonts::tables::math::{MathConstant as C, MathConstants, MathGlyphInfo, MathVariants, PartFlags, StretchAxis};
use read_fonts::types::GlyphId;

use crate::doc::{Align, Class, Math, Variant};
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
    /// How far its last glyph leans past its width, if it is a glyph: a
    /// superscript goes that much further right.
    italic: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A glyph of `font` (STIX Two Math, but for text) at `size` points,
    /// its baseline's left end at `x`, `y`.
    Glyph { x: f32, y: f32, size: f32, font: Font, glyph: Glyph },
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
            Item::Glyph { x: gx, y: gy, size, font, glyph } => Item::Glyph { x: gx + x, y: gy + y, size, font, glyph },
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

    /// The style of a superscript: a script's size, or a script's script's.
    fn superscript(self) -> Self {
        let level = if self.is_script() { Level::ScriptScript } else { Level::Script };
        Self { level, ..self }
    }

    /// The style of a subscript: as a superscript's, cramped.
    fn subscript(self) -> Self {
        Self { cramped: true, ..self.superscript() }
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
    glyphs: Option<MathGlyphInfo<'a>>,
    variants: Option<MathVariants<'a>>,
}

impl<'a> Setter<'a> {
    fn new(fonts: &'a Fonts, size: f32) -> Self {
        let face = fonts.face(Font::Math);
        let tables = face.tables();
        let outlines = tables.loca(None).ok().zip(tables.glyf().ok());
        let table = tables.math().ok();
        let constants = table.as_ref().and_then(|m| m.math_constants().ok());
        let glyphs = table.as_ref().and_then(|m| m.math_glyph_info().ok());
        let variants = table.as_ref().and_then(|m| m.math_variants().ok());
        let units_per_em = f32::from(face.units_per_em());
        Self { fonts, size, units_per_em, outlines, constants, glyphs, variants }
    }

    /// The size `style` sets at.
    fn size_of(&self, style: Style) -> f32 {
        self.size
            * match style.level {
                Level::Display | Level::Text => 1.0,
                Level::Script => self.percent(C::ScriptPercentScaleDown),
                Level::ScriptScript => self.percent(C::ScriptScriptPercentScaleDown),
            }
    }

    /// The font's `constant` that is a percentage, as a fraction.
    fn percent(&self, constant: C) -> f32 {
        self.constants.as_ref().map_or(100.0, |t| t.constant(constant) as f32) / 100.0
    }

    /// The font's `constant`, in points at `style`'s size.
    fn constant(&self, constant: C, style: Style) -> f32 {
        let units = self.constants.as_ref().map_or(0, |t| t.constant(constant));
        units as f32 / self.units_per_em * self.size_of(style)
    }

    /// Where `glyph`'s ink starts and ends, right of where it is drawn, in
    /// em.
    fn ink(&self, glyph: u16) -> (f32, f32) {
        let Some((loca, glyf)) = &self.outlines else { return (0.0, 0.0) };
        match loca.get_glyf(GlyphId::new(glyph.into()), glyf) {
            Ok(Some(g)) => (f32::from(g.x_min()) / self.units_per_em, f32::from(g.x_max()) / self.units_per_em),
            _ => (0.0, 0.0),
        }
    }

    /// Where an accent over `glyph` goes, or `glyph` as an accent is
    /// centered: the font's point, or the middle of its ink; in em.
    fn accent_point(&self, glyph: u16) -> f32 {
        let attachment = self.glyphs.as_ref().and_then(|g| g.math_top_accent_attachment()?.ok());
        match attachment.and_then(|a| a.attachment(GlyphId::new(glyph.into()))) {
            Some(units) => units as f32 / self.units_per_em,
            None => {
                let (left, right) = self.ink(glyph);
                (left + right) / 2.0
            }
        }
    }

    /// `base` with `accent` (a combining character) over it, as wide as it
    /// but for half an em if the font has one so wide, over its accent
    /// point; raised as far as it is taller than an x.
    fn accent(&self, accent: char, base: &Math, style: Style) -> Laid {
        let size = self.size_of(style);
        let base_laid = self.lay(base, Style { cramped: true, ..style });
        let glyph_point = |l: &Laid| match l.items.as_slice() {
            [Item::Glyph { x, size, font: Font::Math, glyph, .. }] => Some(x + self.accent_point(glyph.id) * size),
            _ => None,
        };
        let under = match base {
            Math::Atom { .. } => glyph_point(&base_laid),
            _ => None,
        }
        .unwrap_or((base_laid.width + base_laid.italic) / 2.0);
        // A bar over more than a letter is a line over it all.
        if accent == '\u{304}' && !matches!(base, Math::Atom { .. }) {
            let c = |constant| self.constant(constant, style);
            let (gap, bar) = (c(C::OverbarVerticalGap), c(C::OverbarRuleThickness));
            let mut laid = base_laid.clone();
            laid.rule(0.0, base_laid.ascent + gap, base_laid.width, bar);
            laid.ascent += c(C::OverbarExtraAscender);
            return laid;
        }
        let (mark, _) = self.stretched(accent, base_laid.width - size * 0.5, StretchAxis::Horizontal, style);
        let over = match mark.items.as_slice() {
            [_] => glyph_point(&mark).unwrap_or(mark.width / 2.0),
            _ => mark.width / 2.0,
        };
        let raise = (base_laid.ascent - self.constant(C::AccentBaseHeight, style)).max(0.0);
        let (width, italic) = (base_laid.width, base_laid.italic);
        let mut laid = Laid::default();
        laid.put(base_laid, 0.0, 0.0);
        laid.put(mark, under - over, raise);
        (laid.width, laid.italic) = (width, italic);
        laid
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
            Math::Scripts { base, sub, sup } => self.scripts(base, sub.as_deref(), sup.as_deref(), style),
            Math::Fenced { open, close, body } => self.fenced(*open, *close, body, style),
            Math::Radical { index, body } => self.radical(index.as_deref(), body, style),
            Math::Large { text, sub, sup, beside } => self.large(text, sub.as_deref(), sup.as_deref(), *beside, style),
            Math::Text(text) => self.text(text, style),
            Math::Accent { accent, base } => self.accent(*accent, base, style),
            Math::Stack { top, bottom } => self.stack(top, bottom, style),
            Math::Table { rows, align } => self.table(rows, *align, style),
            Math::Lines(lines) => {
                let lines: Vec<Laid> = lines.iter().map(|l| self.lay(l, style)).collect();
                let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
                let placed = lines.into_iter().map(|l| ((width - l.width) / 2.0, l)).collect();
                self.stacked(placed, width, style)
            }
            Math::Aligned(lines) => {
                let lines: Vec<(Laid, Laid)> =
                    lines.iter().map(|(a, b)| (self.lay(a, style), self.lay(b, style))).collect();
                let left = lines.iter().map(|(a, _)| a.width).fold(0.0, f32::max);
                // The space before a relation, whatever comes before it.
                let gap = space(Class::Ordinary, Class::Relation, style) * self.size_of(style) / 18.0;
                let mut width: f32 = 0.0;
                let placed = lines
                    .into_iter()
                    .map(|(a, b)| {
                        let mut line = Laid::default();
                        width = width.max(left + gap + b.width);
                        let aw = a.width;
                        line.put(a, left - aw, 0.0);
                        line.put(b, left + gap, 0.0);
                        (0.0, line)
                    })
                    .collect();
                self.stacked(placed, width, style)
            }
            Math::Space(mu) => Laid { width: mu * self.size_of(style) / 18.0, ..Laid::default() },
        }
    }

    /// `body` between brackets that reach as far above and below the math
    /// axis as it does, nearly.
    fn fenced(&self, open: Option<char>, close: Option<char>, body: &Math, style: Style) -> Laid {
        let body = self.lay(body, style);
        let axis = self.constant(C::AxisHeight, style);
        let reach = (body.ascent - axis).max(body.descent + axis);
        // As TeX: no shorter than 90% of it, nor by more than half an em.
        let height = (2.0 * reach * 0.901).max(2.0 * reach - self.size_of(style) * 0.5);
        let mut laid = Laid::default();
        let mut x = 0.0;
        if let Some(c) = open {
            let d = self.delimiter(c, height, style);
            x = d.width;
            laid.put(d, 0.0, 0.0);
        }
        let width = body.width;
        laid.put(body, x, 0.0);
        x += width;
        if let Some(c) = close {
            let d = self.delimiter(c, height, style);
            let w = d.width;
            laid.put(d, x, 0.0);
            x += w;
        }
        laid.width = x;
        laid
    }

    /// The bracket `c`, at least `height` tall if the font can make it so:
    /// as it is if that is tall enough, or else grown and centered on the
    /// math axis.
    fn delimiter(&self, c: char, height: f32, style: Style) -> Laid {
        let (laid, grown) = self.stretched(c, height, StretchAxis::Vertical, style);
        if !grown {
            return laid;
        }
        let shift = self.constant(C::AxisHeight, style) - (laid.ascent - laid.descent) / 2.0;
        let mut centered = Laid { width: laid.width, ..Laid::default() };
        centered.put(laid, 0.0, shift);
        centered
    }

    /// The glyph for `c`, at least `length` tall (or wide, along `axis`)
    /// if the font can make it so: as it is if that is long enough, or else
    /// a bigger version of it, or one built of pieces; and whether it is
    /// grown.
    fn stretched(&self, c: char, length: f32, axis: StretchAxis, style: Style) -> (Laid, bool) {
        let size = self.size_of(style);
        let plain = self.atom(&c.to_string(), Variant::Upright, style);
        let Some(Item::Glyph { glyph, .. }) = plain.items.first() else { return (plain, false) };
        let (left, right) = self.ink(glyph.id);
        let long = match axis {
            StretchAxis::Vertical => plain.ascent + plain.descent,
            StretchAxis::Horizontal => (right - left) * size,
        };
        if long >= length {
            return (plain, false);
        }
        let height = length;
        let em = |units: f32| units / self.units_per_em * size;
        let construction = self.variants.as_ref().and_then(|v| {
            let id = GlyphId::new(glyph.id.into());
            Some((v.glyph_construction(id, axis)?, v.min_connector_overlap()))
        });
        let Some((construction, overlap)) = construction else { return (plain, false) };
        let text = glyph.text.clone();
        let glyph_of =
            |id: u16, text: String| Glyph { id, advance: self.fonts.advance(Font::Math, id), offset: (0.0, 0.0), text };
        let mut laid = Laid::default();
        let variants = construction.math_glyph_variant_records();
        let tall = variants.iter().find(|v| em(f32::from(v.advance_measurement().to_u16())) >= height);
        let assembly = construction.glyph_assembly().and_then(Result::ok);
        match (tall, assembly) {
            (None, Some(assembly)) => {
                // Pieces from the bottom up (or left to right), the
                // extenders repeated until they reach, overlapping evenly.
                let parts: Vec<_> = assembly
                    .part_records()
                    .iter()
                    .map(|p| {
                        let extender = p.part_flags().contains(PartFlags::EXTENDER_FLAG);
                        let connectors = (
                            em(f32::from(p.start_connector_length().to_u16())),
                            em(f32::from(p.end_connector_length().to_u16())),
                        );
                        (p.glyph_id().to_u16(), em(f32::from(p.full_advance().to_u16())), connectors, extender)
                    })
                    .collect();
                let least = em(f32::from(overlap.to_u16()));
                let mut pieces = Vec::new();
                for repeats in 0..64 {
                    pieces =
                        parts.iter().flat_map(|p| std::iter::repeat_n(*p, if p.3 { repeats } else { 1 })).collect();
                    let longest: f32 = pieces.iter().map(|p| p.1).sum::<f32>() - least * (pieces.len() - 1) as f32;
                    if longest >= height {
                        break;
                    }
                }
                let joints = pieces.len().saturating_sub(1).max(1) as f32;
                let most = pieces.windows(2).map(|w| w[0].2.1.min(w[1].2.0)).fold(f32::INFINITY, f32::min);
                let total: f32 = pieces.iter().map(|p| p.1).sum();
                let overlap = ((total - height) / joints).clamp(least, most.max(least));
                let mut at = 0.0;
                for (i, (id, advance, _, _)) in pieces.into_iter().enumerate() {
                    let (up, below) = self.extent(id);
                    let text = if i == 0 { text.clone() } else { String::new() };
                    let glyph = glyph_of(id, text);
                    if axis == StretchAxis::Vertical {
                        laid.items.push(Item::Glyph { x: 0.0, y: at + below * size, size, font: Font::Math, glyph });
                        laid.width = laid.width.max(self.fonts.advance(Font::Math, id) * size / 1000.0);
                    } else {
                        laid.items.push(Item::Glyph { x: at, y: 0.0, size, font: Font::Math, glyph });
                        (laid.ascent, laid.descent) = (laid.ascent.max(up * size), laid.descent.max(below * size));
                    }
                    at += advance - overlap;
                }
                if axis == StretchAxis::Vertical {
                    laid.ascent = at + overlap;
                } else {
                    laid.width = at + overlap;
                }
            }
            _ => {
                let variant = tall.or(variants.last());
                let id = variant.map_or(glyph.id, |v| v.variant_glyph().to_u16());
                let (up, down) = self.extent(id);
                laid.items.push(Item::Glyph { x: 0.0, y: 0.0, size, font: Font::Math, glyph: glyph_of(id, text) });
                laid.width = self.fonts.advance(Font::Math, id) * size / 1000.0;
                (laid.ascent, laid.descent) = (up * size, down * size);
            }
        }
        (laid, true)
    }

    /// The root of `body` (the square root, without `index`): a radical
    /// sign as tall as it, its bar over it, the index in its crook.
    fn radical(&self, index: Option<&Math>, body: &Math, style: Style) -> Laid {
        let body = self.lay(body, Style { cramped: true, ..style });
        let c = |constant| self.constant(constant, style);
        let display = style.level == Level::Display;
        let mut gap = c(if display { C::RadicalDisplayStyleVerticalGap } else { C::RadicalVerticalGap });
        let bar = c(C::RadicalRuleThickness);
        let (sign, _) = self.stretched('√', body.ascent + body.descent + gap + bar, StretchAxis::Vertical, style);
        // A taller sign than needed leaves the body in its middle.
        let tall = sign.ascent + sign.descent;
        gap += ((tall - (body.ascent + body.descent + gap + bar)) / 2.0).max(0.0);
        let top = body.ascent + gap + bar;
        let shift = top - sign.ascent;
        let mut laid = Laid::default();
        let mut x = 0.0;
        if let Some(index) = index {
            let index = self.lay(index, Style { level: Level::ScriptScript, cramped: false });
            let before = c(C::RadicalKernBeforeDegree);
            let bottom = shift - sign.descent + self.percent(C::RadicalDegreeBottomRaisePercent) * tall;
            let width = index.width;
            laid.put(index, before, bottom);
            x = (before + width + c(C::RadicalKernAfterDegree)).max(0.0);
        }
        let sign_width = sign.width;
        laid.put(sign, x, shift);
        x += sign_width;
        laid.rule(x, top - bar, body.width, bar);
        let width = body.width;
        laid.put(body, x, 0.0);
        laid.ascent = laid.ascent.max(top + c(C::RadicalExtraAscender));
        laid.width = x + width;
        laid
    }

    /// `base` with its scripts at its right: the superscript raised past the
    /// top of its base, the subscript lowered, and apart if both.
    fn scripts(&self, base: &Math, sub: Option<&Math>, sup: Option<&Math>, style: Style) -> Laid {
        let base_laid = self.lay(base, style);
        let sup = sup.map(|s| self.lay(s, style.superscript()));
        let sub = sub.map(|s| self.lay(s, style.subscript()));
        self.attach(base_laid, matches!(base, Math::Atom { .. }), sub, sup, false, style)
    }

    /// `base_laid` with its scripts, laid out, at its right. A `glyph`'s
    /// scripts sit by where the font puts them; a bigger base's by its top
    /// and bottom. A large operator's advance already takes in its lean, so
    /// its superscript starts there and its subscript tucks in under it.
    fn attach(
        &self,
        base_laid: Laid,
        glyph: bool,
        sub: Option<Laid>,
        sup: Option<Laid>,
        large: bool,
        style: Style,
    ) -> Laid {
        let script = style.superscript();
        let (drop_up, drop_down) = if glyph {
            (0.0, 0.0)
        } else {
            (
                base_laid.ascent - self.constant(C::SuperscriptBaselineDropMax, script),
                base_laid.descent + self.constant(C::SubscriptBaselineDropMin, script),
            )
        };
        let c = |constant| self.constant(constant, style);
        let mut up = sup.as_ref().map_or(0.0, |s| {
            let shift = c(if style.cramped { C::SuperscriptShiftUpCramped } else { C::SuperscriptShiftUp });
            shift.max(drop_up).max(c(C::SuperscriptBottomMin) + s.descent)
        });
        let mut down =
            sub.as_ref().map_or(0.0, |s| c(C::SubscriptShiftDown).max(drop_down).max(s.ascent - c(C::SubscriptTopMax)));
        if let (Some(sup), Some(sub)) = (&sup, &sub) {
            let gap = (up - sup.descent) - (sub.ascent - down);
            let least = c(C::SubSuperscriptGapMin);
            if gap < least {
                down += least - gap;
                let lift = c(C::SuperscriptBottomMaxWithSubscript) - (up - sup.descent);
                if lift > 0.0 {
                    up += lift;
                    down -= lift;
                }
            }
        }
        let (width, italic) = (base_laid.width, base_laid.italic);
        let mut laid = Laid::default();
        laid.put(base_laid, 0.0, 0.0);
        let mut end = width;
        if let Some(s) = sup {
            let x = if large { width } else { width + italic };
            end = end.max(x + s.width);
            laid.put(s, x, up);
        }
        if let Some(s) = sub {
            let x = if large { width - italic } else { width };
            end = end.max(x + s.width);
            laid.put(s, x, -down);
        }
        laid.width = end + c(C::SpaceAfterScript);
        laid
    }

    /// A large operator: a symbol (bigger in display style, on the math
    /// axis) or a name, its limits below and above it in display style,
    /// or else at its right as scripts, as they always are `beside` it.
    fn large(&self, text: &str, sub: Option<&Math>, sup: Option<&Math>, beside: bool, style: Style) -> Laid {
        let display = style.level == Level::Display;
        let mut op = self.atom(text, Variant::Upright, style);
        let symbol = text.chars().count() == 1;
        if symbol {
            if display {
                let least = self.constants.as_ref().map_or(0.0, |t| {
                    f32::from(t.display_operator_min_height().to_u16()) / self.units_per_em * self.size_of(style)
                });
                let c = text.chars().next().unwrap_or(' ');
                let italic = op.italic;
                (op, _) = self.stretched(c, least, StretchAxis::Vertical, style);
                // A bigger glyph leans further.
                if let Some(Item::Glyph { glyph, size, .. }) = op.items.first() {
                    op.italic = self.italic(glyph.id) * size;
                } else {
                    op.italic = italic;
                }
            }
            let shift = self.constant(C::AxisHeight, style) - (op.ascent - op.descent) / 2.0;
            let mut centered = Laid { width: op.width, italic: op.italic, ..Laid::default() };
            centered.put(op, 0.0, shift);
            op = centered;
        }
        let sup = sup.map(|s| self.lay(s, style.superscript()));
        let sub = sub.map(|s| self.lay(s, style.subscript()));
        if !display || beside {
            // Its scripts by its top and bottom, as a big base's are.
            return self.attach(op, false, sub, sup, symbol, style);
        }
        // Limits, centered on it, a symbol's leaning as it does.
        let c = |constant| self.constant(constant, style);
        let width = [Some(op.width), sub.as_ref().map(|s| s.width), sup.as_ref().map(|s| s.width)]
            .into_iter()
            .flatten()
            .fold(0.0, f32::max);
        let (op_width, italic, top, bottom) = (op.width, op.italic, op.ascent, op.descent);
        let mut laid = Laid::default();
        if let Some(s) = sup {
            let rise = c(C::UpperLimitBaselineRiseMin).max(c(C::UpperLimitGapMin) + s.descent);
            let x = (width - s.width + italic) / 2.0;
            laid.put(s, x, top + rise);
        }
        if let Some(s) = sub {
            let drop = c(C::LowerLimitBaselineDropMin).max(c(C::LowerLimitGapMin) + s.ascent);
            let x = (width - s.width - italic) / 2.0;
            laid.put(s, x, -(bottom + drop));
        }
        laid.put(op, (width - op_width) / 2.0, 0.0);
        laid.width = width;
        laid
    }

    /// How far `glyph` leans past its width, in em.
    fn italic(&self, glyph: u16) -> f32 {
        let info = self.glyphs.as_ref().and_then(|g| g.math_italics_correction_info()?.ok());
        info.and_then(|i| i.correction(GlyphId::new(glyph.into()))).map_or(0.0, |v| v as f32 / self.units_per_em)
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

    /// `lines`, each at its own left, one under another, a little apart;
    /// the baseline is the first's.
    fn stacked(&self, lines: Vec<(f32, Laid)>, width: f32, style: Style) -> Laid {
        let size = self.size_of(style);
        let mut laid = Laid::default();
        let mut y = 0.0;
        for (i, (x, line)) in lines.into_iter().enumerate() {
            if i > 0 {
                y -= size * 0.4 + line.ascent.max(size * 0.75);
            }
            let down = line.descent.max(size * 0.25);
            laid.put(line, x, y);
            y -= down;
        }
        laid.width = width;
        laid
    }

    /// `top` over `bottom`, without a bar, as a binomial's numbers are.
    fn stack(&self, top: &Math, bottom: &Math, style: Style) -> Laid {
        let display = style.level == Level::Display;
        let pick = |d, t| self.constant(if display { d } else { t }, style);
        let top = self.lay(top, style.numerator());
        let bottom = self.lay(bottom, style.denominator());
        let mut up = pick(C::StackTopDisplayStyleShiftUp, C::StackTopShiftUp);
        let mut down = pick(C::StackBottomDisplayStyleShiftDown, C::StackBottomShiftDown);
        let gap = (up - top.descent) - (bottom.ascent - down);
        let least = pick(C::StackDisplayStyleGapMin, C::StackGapMin);
        if gap < least {
            up += (least - gap) / 2.0;
            down += (least - gap) / 2.0;
        }
        let pad = self.size_of(style) * 0.12;
        let inner = top.width.max(bottom.width);
        let (tw, bw) = (top.width, bottom.width);
        let mut laid = Laid::default();
        laid.put(top, pad + (inner - tw) / 2.0, up);
        laid.put(bottom, pad + (inner - bw) / 2.0, -down);
        laid.width = inner + 2.0 * pad;
        laid
    }

    /// `rows` of cells in columns, each cell aligned in its column as
    /// `align` says, an em between columns; centered on the math axis. In
    /// display style the cells are in text style.
    fn table(&self, rows: &[Vec<Math>], align: Align, style: Style) -> Laid {
        let style = if style.level == Level::Display { Style { level: Level::Text, ..style } } else { style };
        let size = self.size_of(style);
        let cells: Vec<Vec<Laid>> = rows.iter().map(|r| r.iter().map(|c| self.lay(c, style)).collect()).collect();
        let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<f32> =
            (0..columns).map(|j| cells.iter().filter_map(|r| r.get(j)).map(|c| c.width).fold(0.0, f32::max)).collect();
        // An em between columns, and a little room at either side.
        let (gap, pad) = (size, size * 0.12);
        // Rows a line apart at least, as text's are.
        let (strut_up, strut_down, between) = (size * 0.75, size * 0.25, size * 0.25);
        let mut laid = Laid::default();
        let mut y = 0.0;
        for (i, row) in cells.into_iter().enumerate() {
            let up = row.iter().map(|c| c.ascent).fold(strut_up, f32::max);
            let down = row.iter().map(|c| c.descent).fold(strut_down, f32::max);
            if i > 0 {
                y -= between + up;
            }
            let mut x = pad;
            for (j, cell) in row.into_iter().enumerate() {
                let room = widths[j] - cell.width;
                let at = match align {
                    Align::Left => x,
                    Align::Center => x + room / 2.0,
                    Align::Right => x + room,
                };
                laid.put(cell, at, y);
                x += widths[j] + gap;
            }
            if i == 0 {
                laid.ascent = laid.ascent.max(up);
            }
            y -= down;
        }
        laid.descent = laid.descent.max(-y);
        laid.width = widths.iter().sum::<f32>() + gap * columns.saturating_sub(1) as f32 + 2.0 * pad;
        let shift = self.constant(C::AxisHeight, style) - (laid.ascent - laid.descent) / 2.0;
        let mut centered = Laid { width: laid.width, ..Laid::default() };
        centered.put(laid, 0.0, shift);
        centered
    }

    /// `text`'s characters in `variant`'s alphabet, side by side.
    fn atom(&self, text: &str, variant: Variant, style: Style) -> Laid {
        let size = self.size_of(style);
        let text: String = text.chars().map(|c| alphabet(c, variant)).collect();
        let mut laid = Laid::default();
        let mut x = 0.0;
        // Scripts take the glyphs the font draws for their size.
        let ssty = match style.level {
            Level::Display | Level::Text => 0,
            Level::Script => 1,
            Level::ScriptScript => 2,
        };
        let features = [harfrust::Feature::new(harfrust::Tag::new(b"ssty"), ssty, ..)];
        for g in self.fonts.shape_with(Font::Math, &text, &features).glyphs {
            laid.italic = self.italic(g.id) * size;
            let (up, down) = self.extent(g.id);
            laid.ascent = laid.ascent.max(up * size);
            laid.descent = laid.descent.max(down * size);
            let (gx, gy) = (x + g.offset.0 * size / 1000.0, g.offset.1 * size / 1000.0);
            x += g.advance * size / 1000.0;
            laid.items.push(Item::Glyph { x: gx, y: gy, size, font: Font::Math, glyph: g });
        }
        laid.width = x;
        laid
    }

    /// `text` upright in the text's own font, as it reads in a line.
    fn text(&self, text: &str, style: Style) -> Laid {
        let size = self.size_of(style);
        let mut laid = Laid { ascent: size * 0.75, descent: size * 0.25, ..Laid::default() };
        let mut x = 0.0;
        for (part, font) in self.fonts.segments(Font::Regular, text) {
            for g in self.fonts.shape(font, part).glyphs {
                let (gx, gy) = (x + g.offset.0 * size / 1000.0, g.offset.1 * size / 1000.0);
                x += g.advance * size / 1000.0;
                laid.items.push(Item::Glyph { x: gx, y: gy, size, font, glyph: g });
            }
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
                x += space(classes[i - 1].1, classes[i].0, style) * mu;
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

/// The classes each of `items` is spaced as at its left and its right: a
/// scripted atom's are the atom's, a bracketed part's an opening and a
/// closing bracket's. A binary operator that lacks an operand on either
/// side is an ordinary atom, as a sign is.
fn classes(items: &[Math]) -> Vec<(Class, Class)> {
    fn class(m: &Math) -> (Class, Class) {
        match m {
            Math::Atom { class, .. } => (*class, *class),
            Math::Scripts { base, .. } | Math::Accent { base, .. } => class(base),
            Math::Fenced { .. } => (Class::Opening, Class::Closing),
            Math::Large { .. } => (Class::Operator, Class::Operator),
            _ => (Class::Ordinary, Class::Ordinary),
        }
    }
    let mut out: Vec<(Class, Class)> = items.iter().map(class).collect();
    for i in 0..out.len() {
        let before = i.checked_sub(1).map(|j| out[j].1);
        let after = out.get(i + 1).map(|c| c.0);
        let no_left = before.is_none_or(|c| {
            matches!(c, Class::Binary | Class::Operator | Class::Relation | Class::Opening | Class::Punctuation)
        });
        let no_right = after.is_none_or(|c| matches!(c, Class::Relation | Class::Closing | Class::Punctuation));
        if out[i].0 == Class::Binary && (no_left || no_right) {
            out[i] = (Class::Ordinary, Class::Ordinary);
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

    #[test]
    fn scripts_go_up_and_down_at_the_right_of_their_base() {
        let f = |sub: bool, sup: bool| {
            let x = Math::Atom { text: "f".into(), class: Class::Ordinary, variant: Variant::Italic };
            let script = |t: &str| Some(Box::new(atom(t, Class::Ordinary)));
            let m = Math::Scripts {
                base: Box::new(x),
                sub: if sub { script("i") } else { None },
                sup: if sup { script("2") } else { None },
            };
            laid(&m)
        };
        let base = laid(&Math::Atom { text: "f".into(), class: Class::Ordinary, variant: Variant::Italic });
        let at = |l: &Laid, n: usize| match &l.items[n] {
            Item::Glyph { x, y, size, .. } => (*x, *y, *size),
            i => panic!("{i:?}"),
        };
        let (sx, sy, size) = at(&f(false, true), 1);
        assert!(size == 7.0 && sy > 2.0, "a superscript is smaller and raised: {sy}");
        assert!(sx > base.width, "an italic f's superscript clears its lean: {sx} {}", base.width);
        let (bx, by, _) = at(&f(true, false), 1);
        assert!(by < 0.0 && (bx - base.width).abs() < 1e-4, "a subscript is lowered, right by its base");
        let both = f(true, true);
        let ((_, up, _), (_, down, _)) = (at(&both, 1), at(&both, 2));
        assert!(up >= sy && down <= by, "both, they are kept apart");
        let mu = 10.0 / 18.0;
        let row = |items| laid(&Math::Row(items));
        let sin2 = Math::Scripts {
            base: Box::new(atom("sin", Class::Operator)),
            sub: None,
            sup: Some(Box::new(atom("2", Class::Ordinary))),
        };
        let spaced = row(vec![sin2.clone(), atom("x", Class::Ordinary)]).width
            - laid(&sin2).width
            - laid(&atom("x", Class::Ordinary)).width;
        assert!((spaced - 3.0 * mu).abs() < 1e-3, "a scripted operator is spaced as one: {spaced}");
    }

    #[test]
    fn brackets_grow_with_what_they_hold() {
        let fonts = Fonts::default();
        let setter = Setter::new(&fonts, 10.0);
        let tall = |l: &Laid| l.ascent + l.descent;
        let plain = setter.delimiter('(', 1.0, Style::TEXT);
        assert_eq!(plain.items.len(), 1);
        let bigger = setter.delimiter('(', 20.0, Style::TEXT);
        assert!(bigger.items.len() == 1 && tall(&bigger) >= 20.0 && tall(&bigger) < 30.0, "a variant: {bigger:?}");
        let built = setter.delimiter('(', 100.0, Style::TEXT);
        assert!(built.items.len() > 2 && tall(&built) >= 99.0 && tall(&built) < 110.0, "pieces: {}", tall(&built));
        let axis = setter.constant(C::AxisHeight, Style::TEXT);
        assert!(((built.ascent - built.descent) / 2.0 - axis).abs() < 0.01, "centered on the axis");
        let texts: Vec<&str> = built
            .items
            .iter()
            .map(|i| match i {
                Item::Glyph { glyph, .. } => glyph.text.as_str(),
                Item::Rule { .. } => "",
            })
            .collect();
        assert_eq!(texts.iter().filter(|t| !t.is_empty()).collect::<Vec<_>>(), [&"("], "it copies once");
        // A fraction in display style takes taller brackets than a letter.
        let fenced = |body| Math::Fenced { open: Some('('), close: Some(')'), body: Box::new(body) };
        let frac = Math::Fraction {
            numerator: Box::new(atom("1", Class::Ordinary)),
            denominator: Box::new(atom("2", Class::Ordinary)),
        };
        let height = |m: &Math| tall(&lay_out(&fonts, m, 10.0, true));
        assert!(height(&fenced(frac.clone())) > height(&frac), "it covers the fraction");
        assert!(height(&fenced(atom("x", Class::Ordinary))) < 12.0);
        // sin(x): no space after the operator before a bracket.
        let sin = lay_out(
            &fonts,
            &Math::Row(vec![atom("sin", Class::Operator), fenced(atom("x", Class::Ordinary))]),
            10.0,
            false,
        );
        let apart = lay_out(&fonts, &atom("sin", Class::Operator), 10.0, false).width
            + lay_out(&fonts, &fenced(atom("x", Class::Ordinary)), 10.0, false).width;
        assert!((sin.width - apart).abs() < 1e-3);
    }

    #[test]
    fn a_root_covers_its_body_its_index_in_the_crook() {
        let fonts = Fonts::default();
        let x = atom("x", Class::Ordinary);
        let root = |index: Option<Math>, body: Math| {
            lay_out(&fonts, &Math::Radical { index: index.map(Box::new), body: Box::new(body) }, 10.0, false)
        };
        let sqrt = root(None, x.clone());
        let body = laid(&x);
        let Some(Item::Rule { x: bar_x, y: bar_y, width, height }) =
            sqrt.items.iter().find(|i| matches!(i, Item::Rule { .. })).cloned()
        else {
            panic!()
        };
        assert!(bar_y > body.ascent && (width - body.width).abs() < 1e-4 && height > 0.0, "the bar is over the body");
        assert!((sqrt.width - (bar_x + width)).abs() < 1e-4 && sqrt.ascent >= bar_y + height);
        let frac = Math::Fraction { numerator: Box::new(x.clone()), denominator: Box::new(x.clone()) };
        let tall = root(None, frac);
        assert!(tall.ascent + tall.descent > sqrt.ascent + sqrt.descent, "the sign grows");
        let cube = root(Some(atom("3", Class::Ordinary)), x.clone());
        let Item::Glyph { size, y, .. } = &cube.items[0] else { panic!() };
        assert!(*size < 7.0 && *y > 0.0, "the index is a script's script, raised: {size} {y}");
        assert!(cube.width > sqrt.width);
    }

    #[test]
    fn a_large_operator_takes_limits_in_display_style_and_scripts_inline() {
        let fonts = Fonts::default();
        let sum = |beside| Math::Large {
            text: "∑".into(),
            sub: Some(Box::new(atom("i", Class::Ordinary))),
            sup: Some(Box::new(atom("n", Class::Ordinary))),
            beside,
        };
        let glyphs = |l: &Laid| -> Vec<(f32, f32, f32)> {
            l.items
                .iter()
                .filter_map(|i| if let Item::Glyph { x, y, size, .. } = i { Some((*x, *y, *size)) } else { None })
                .collect()
        };
        let display = lay_out(&fonts, &sum(false), 10.0, true);
        let [(nx, ny, _), (ix, iy, _), (ox, _, osize)] = glyphs(&display)[..] else { panic!("{display:?}") };
        assert!(ny > 5.0 && iy < -5.0, "limits above and below: {ny} {iy}");
        assert!(nx > ox && ix > ox && osize == 10.0, "centered over it");
        let inline = lay_out(&fonts, &sum(false), 10.0, false);
        let [(ox, _, _), (nx, _, _), (ix, _, _)] = glyphs(&inline)[..] else { panic!("{inline:?}") };
        assert!(
            nx > ox && ix > ox && inline.ascent + inline.descent < display.ascent + display.descent,
            "beside, smaller"
        );
        let integral = lay_out(
            &fonts,
            &Math::Large {
                text: "∫".into(), sub: Some(Box::new(atom("0", Class::Ordinary))), sup: None, beside: true
            },
            10.0,
            true,
        );
        let [(ox, _, _), (zx, zy, _)] = glyphs(&integral)[..] else { panic!("{integral:?}") };
        assert!(zx > ox && zy < 0.0, "an integral's limits are beside it");
        // Its advance already takes in its lean: its upper limit starts
        // there, and its lower one tucks in under the lean.
        let integral = |sub: Option<&str>, sup: Option<&str>| {
            let script = |s: &str| Box::new(atom(s, Class::Ordinary));
            let large = Math::Large { text: "∫".into(), sub: sub.map(script), sup: sup.map(script), beside: true };
            lay_out(&fonts, &large, 10.0, true)
        };
        let after = Setter::new(&fonts, 10.0).constant(C::SpaceAfterScript, Style::DISPLAY);
        let advance = integral(None, None).width - after;
        let [_, (sup_x, _, _)] = glyphs(&integral(None, Some("1")))[..] else { panic!() };
        let [_, (sub_x, _, _)] = glyphs(&integral(Some("0"), None))[..] else { panic!() };
        assert!((sup_x - advance).abs() < 0.01, "upper limit at its advance: {sup_x} {advance}");
        assert!(sub_x < advance - 1.0, "lower limit tucked in: {sub_x} {advance}");
        let big = |text: &str| {
            let l =
                lay_out(&fonts, &Math::Large { text: text.into(), sub: None, sup: None, beside: false }, 10.0, true);
            l.ascent + l.descent
        };
        assert!(big("∑") > 12.0, "bigger in display style: {}", big("∑"));
        let axis = Setter::new(&fonts, 10.0).constant(C::AxisHeight, Style::DISPLAY);
        let alone = lay_out(&fonts, &Math::Large { text: "∑".into(), sub: None, sup: None, beside: false }, 10.0, true);
        assert!(((alone.ascent - alone.descent) / 2.0 - axis).abs() < 0.01, "on the axis");
    }

    #[test]
    fn an_accent_goes_over_its_base_and_widens_with_it() {
        let fonts = Fonts::default();
        let x = Math::Atom { text: "x".into(), class: Class::Ordinary, variant: Variant::Italic };
        let accent =
            |c: char, base: Math| lay_out(&fonts, &Math::Accent { accent: c, base: Box::new(base) }, 10.0, false);
        let hat = accent('\u{302}', x.clone());
        let plain = laid(&x);
        let Item::Glyph { x: hx, y: hy, glyph: ref mark, .. } = hat.items[1] else { panic!() };
        let setter = Setter::new(&fonts, 10.0);
        let (left, right) = setter.ink(mark.id);
        let middle = hx + (left + right) / 2.0 * 10.0;
        assert!(hat.width == plain.width && hy >= 0.0, "{hat:?}");
        assert!(middle > plain.width * 0.4 && middle < plain.width * 0.9, "its ink over the x, leaning: {middle}");
        assert!(hat.ascent > plain.ascent + 1.0);
        let xyz = Math::Row(
            ["x", "y", "z"]
                .map(|t| Math::Atom { text: t.into(), class: Class::Ordinary, variant: Variant::Italic })
                .into(),
        );
        let wide = accent('\u{302}', xyz.clone());
        let Item::Glyph { glyph: small, .. } = &hat.items[1] else { panic!() };
        let Item::Glyph { glyph: big, .. } = &wide.items[3] else { panic!() };
        assert!(big.advance > small.advance, "a wider hat");
        let bar = accent('\u{304}', xyz);
        let Some(Item::Rule { width, .. }) = bar.items.last() else { panic!("{bar:?}") };
        assert!((width - bar.width).abs() < 1e-4, "a bar over a row is a line over it all");
    }

    #[test]
    fn a_table_sets_its_cells_in_columns_on_the_axis() {
        let fonts = Fonts::default();
        let cell = |t: &str| atom(t, Class::Ordinary);
        let rows = vec![vec![cell("1"), cell("22")], vec![cell("333"), cell("4")]];
        let table = |align| lay_out(&fonts, &Math::Table { rows: rows.clone(), align }, 10.0, true);
        let starts = |l: &Laid| -> Vec<(f32, f32)> {
            l.items
                .iter()
                .filter_map(|i| {
                    if let Item::Glyph { x, y, glyph, .. } = i {
                        (!glyph.text.is_empty()).then_some((*x, *y))
                    } else {
                        None
                    }
                })
                .collect()
        };
        let left = starts(&table(Align::Left));
        // 1, 2, 2, 3, 3, 3, 4: the first of each cell's glyphs.
        let (one, two, three, four) = (left[0], left[1], left[3], left[6]);
        assert!(one.0 == three.0 && two.0 == four.0 && two.0 > one.0, "columns: {left:?}");
        assert!(one.1 == two.1 && three.1 < one.1, "rows, top down");
        let centered = starts(&table(Align::Center));
        assert!(centered[0].0 > one.0, "a narrow cell is centered in its column");
        let t = table(Align::Center);
        let axis = Setter::new(&fonts, 10.0).constant(C::AxisHeight, Style::TEXT);
        assert!(((t.ascent - t.descent) / 2.0 - axis).abs() < 0.01, "centered on the axis");
        let Item::Glyph { size, .. } = t.items[0] else { panic!() };
        assert_eq!(size, 10.0, "text style in display");
        let stack =
            lay_out(&fonts, &Math::Stack { top: Box::new(cell("n")), bottom: Box::new(cell("k")) }, 10.0, false);
        assert!(stack.items.iter().all(|i| matches!(i, Item::Glyph { .. })), "no bar");
        assert_eq!(Math::Table { rows, align: Align::Left }.text(), "1, 22; 333, 4");
    }

    #[test]
    fn lines_line_up_at_their_relations() {
        let fonts = Fonts::default();
        let rel = || atom("=", Class::Relation);
        let row = |items: Vec<Math>| Math::Row(items);
        let lines = Math::Aligned(vec![
            (row(vec![atom("aaa", Class::Ordinary)]), row(vec![rel(), atom("b", Class::Ordinary)])),
            (row(vec![]), row(vec![rel(), atom("c", Class::Ordinary)])),
        ]);
        let laid = lay_out(&fonts, &lines, 10.0, true);
        let equals: Vec<(f32, f32)> = laid
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Glyph { x, y, glyph, .. } if glyph.text == "=" => Some((*x, *y)),
                _ => None,
            })
            .collect();
        let [(x1, y1), (x2, y2)] = equals[..] else { panic!("{equals:?}") };
        assert!((x1 - x2).abs() < 1e-4 && y2 < y1 - 10.0, "one under the other: {equals:?}");
        let centered =
            lay_out(&fonts, &Math::Lines(vec![atom("a", Class::Ordinary), atom("aaa", Class::Ordinary)]), 10.0, true);
        let Item::Glyph { x, .. } = centered.items[0] else { panic!() };
        assert!(x > 0.0, "a shorter line is centered");
        assert_eq!(lines.text(), "aaa=b\n=c");
    }
}
