//! A formula as SVG, to show it outside a PDF: laid out and drawn with the
//! same fonts and glyphs as in the PDF, each glyph traced from its outline.

use std::fmt::Write;

use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, OutlineGlyphs, SvgSink};
use read_fonts::types::GlyphId;

use crate::doc::Math;
use crate::font::{Font, Fonts};
use crate::math::{self, Item};
use crate::pdf::num;

/// The size formulas are laid out at: lengths in the SVG are thousandths
/// of an em.
const EM: f32 = 1000.0;

/// `math` as an SVG image, set in display style, as a formula of its own,
/// or in text style, as one in a line of text. It is sized in `em`s of the
/// text around it, sits on that text's baseline and is drawn in its color.
pub fn formula(math: &Math, display: bool) -> String {
    let fonts = Fonts::default();
    let laid = math::lay_out(&fonts, math, EM, display);
    let (width, height) = (laid.width, laid.ascent + laid.descent);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}em\" height=\"{}em\" viewBox=\"0 {} {} {}\" \
         style=\"vertical-align:{}em\" fill=\"currentColor\">",
        em(width),
        em(height),
        num(-laid.ascent),
        num(width),
        num(height),
        em(-laid.descent)
    );
    let mut outlines: Vec<(Font, OutlineGlyphs)> = Vec::new();
    for item in &laid.items {
        match item {
            Item::Glyph { x, y, size, font, glyph } => {
                if !outlines.iter().any(|(f, _)| f == font) {
                    outlines.push((*font, fonts.face(*font).outline_glyphs()));
                }
                let Some((_, glyphs)) = outlines.iter().find(|(f, _)| f == font) else { continue };
                let Some(outline) = glyphs.get(GlyphId::new(glyph.id.into())) else { continue };
                let mut path = SvgSink::with_precision(1);
                if outline.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path).is_err() || path.is_empty() {
                    continue;
                }
                // Font units, up from the baseline, to the image's, down.
                let k = num(size / f32::from(fonts.face(*font).units_per_em()));
                let _ =
                    write!(out, "<path transform=\"matrix({k} 0 0 -{k} {} {})\" d=\"{}\"/>", num(*x), num(-y), &*path);
            }
            Item::Rule { x, y, width, height } => {
                let _ = write!(
                    out,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>",
                    num(*x),
                    num(-(y + height)),
                    num(*width),
                    num(*height)
                );
            }
        }
    }
    out.push_str("</svg>");
    out
}

/// A length in ems, to the thousandth.
fn em(v: f32) -> String {
    let s = format!("{:.3}", v / EM);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Class, Variant};

    fn x() -> Math {
        Math::Atom { text: "x".into(), class: Class::Ordinary, variant: Variant::Italic }
    }

    /// The value of `name="…"` in `svg`'s first element that has it.
    fn attr<'a>(svg: &'a str, name: &str) -> &'a str {
        let at = svg.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
        &svg[at..at + svg[at..].find('"').unwrap()]
    }

    #[test]
    fn a_letter_is_its_glyphs_outline() {
        let svg = formula(&x(), false);
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\"") && svg.ends_with("</svg>"), "{svg}");
        assert_eq!(svg.matches("<path ").count(), 1, "{svg}");
        assert!(attr(&svg, "d").starts_with('M'), "{svg}");
        // About half an em wide, on the baseline, in the text's color.
        let width: f32 = attr(&svg, "width").trim_end_matches("em").parse().unwrap();
        assert!(width > 0.3 && width < 0.7, "{svg}");
        assert!(attr(&svg, "style").starts_with("vertical-align:"), "{svg}");
        assert_eq!(attr(&svg, "fill"), "currentColor");
    }

    #[test]
    fn a_fractions_bar_is_a_rectangle() {
        let half = Math::Fraction {
            numerator: Box::new(Math::atom("1", Class::Ordinary)),
            denominator: Box::new(Math::atom("2", Class::Ordinary)),
        };
        let svg = formula(&half, true);
        assert_eq!((svg.matches("<path ").count(), svg.matches("<rect ").count()), (2, 1), "{svg}");
        // It reaches below the baseline, so the image does.
        let below: f32 =
            attr(&svg, "style").trim_start_matches("vertical-align:").trim_end_matches("em").parse().unwrap();
        assert!(below < -0.2, "{svg}");
    }

    #[test]
    fn display_style_is_bigger() {
        let sum = |display| {
            let svg = formula(&Math::Large { text: "∑".into(), sub: None, sup: None, beside: false }, display);
            attr(&svg, "height").trim_end_matches("em").parse::<f32>().unwrap()
        };
        assert!(sum(true) > sum(false), "{} {}", sum(true), sum(false));
    }
}
