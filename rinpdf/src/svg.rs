//! Formulas and charts as SVG, to show them outside a PDF: laid out and
//! drawn with the same fonts and glyphs as in the PDF, each glyph traced
//! from its outline.

use std::fmt::Write;

use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, OutlineGlyphs, SvgSink};
use read_fonts::types::GlyphId;

use crate::chart::{self, Ink, Seg};
use crate::doc::{Chart, Family, Math, Paper};
use crate::font::{Font, FontError, Fonts};
use crate::layout;
use crate::math::{self, Item};
use crate::pdf::num;

/// The size formulas are laid out at: lengths in the SVG are thousandths
/// of an em.
const EM: f32 = 1000.0;

/// `math` as an SVG image, set in display style, as a formula of its own,
/// or in text style, as one in a line of text. It is sized in `em`s of the
/// text around it, sits on that text's baseline and is drawn in its color.
/// Its text is set in `font`, as the document's, or else in STIX Two Text;
/// it fails only on that font.
pub fn formula(math: &Math, display: bool, font: Option<&Family>) -> Result<String, FontError> {
    let fonts = fonts(font)?;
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
    let mut outlines = Outlines::new(&fonts);
    for item in &laid.items {
        match item {
            Item::Glyph { x, y, size, font, glyph } => outlines.draw(&mut out, *font, glyph.id, (*x, -y), *size),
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
    Ok(out)
}

/// `chart` as an SVG image, laid out and drawn as in a PDF on `paper`,
/// with body text `font_size` points high (11 if none) in `font`, or else
/// in STIX Two Text; it fails only on that font, as a PDF would. It is as
/// wide, in percent of what holds it, as it is of the page's column. Its
/// text and axes take the color of the text around it.
pub fn chart(chart: &Chart, paper: Paper, font_size: Option<f32>, font: Option<&Family>) -> Result<String, FontError> {
    let fonts = fonts(font)?;
    let page = layout::page_size(paper);
    let body = layout::body_size(font_size);
    let drawing = chart::draw(&fonts, chart, page, body);
    let (w, h) = (drawing.width, drawing.height);
    let column = page.0 - 2.0 * layout::MARGIN_X;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}%\" viewBox=\"0 0 {} {}\" fill=\"currentColor\" \
         stroke-linejoin=\"round\" stroke-linecap=\"round\">",
        num(w / column * 100.0),
        num(w),
        num(h)
    );
    let mut outlines = Outlines::new(&fonts);
    for item in &drawing.items {
        match item {
            chart::Item::Fill(segs, ink) => {
                let fill = match ink {
                    Ink::Text => String::new(),
                    ink => format!(" fill=\"{}\"", color(*ink)),
                };
                let _ = write!(out, "<path d=\"{}\"{fill}/>", path(segs));
            }
            chart::Item::Stroke(segs, width, ink) => {
                let faint = if *ink == Ink::Grid { " stroke-opacity=\"0.15\"" } else { "" };
                let _ = write!(
                    out,
                    "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"{faint}/>",
                    path(segs),
                    color(*ink),
                    num(*width)
                );
            }
            chart::Item::Text { x, y, size, text, up } => {
                if *up {
                    let _ = write!(out, "<g transform=\"rotate(-90 {} {})\">", num(*x), num(*y));
                }
                // Set as a PDF sets it: in runs, each in the font that has
                // its characters, glyph by glyph where shaping puts them.
                let mut pen = *x;
                for (text, font) in fonts.segments(Font::Regular, text) {
                    for g in &fonts.shape(font, text).glyphs {
                        let (dx, dy) = (g.offset.0 * size / 1000.0, g.offset.1 * size / 1000.0);
                        outlines.draw(&mut out, font, g.id, (pen + dx, y - dy), *size);
                        pen += g.advance * size / 1000.0;
                    }
                }
                if *up {
                    out.push_str("</g>");
                }
            }
        }
    }
    out.push_str("</svg>");
    Ok(out)
}

fn fonts(font: Option<&Family>) -> Result<Fonts, FontError> {
    match font {
        Some(family) => Fonts::with_text(family),
        None => Ok(Fonts::default()),
    }
}

/// The glyphs' outlines of the fonts a drawing uses, as SVG paths.
struct Outlines<'f> {
    fonts: &'f Fonts,
    faces: Vec<(Font, OutlineGlyphs<'f>)>,
}

impl<'f> Outlines<'f> {
    fn new(fonts: &'f Fonts) -> Self {
        Self { fonts, faces: Vec::new() }
    }

    /// Writes glyph `id` of `font` to `out`, `size` high, its baseline's
    /// start at `at`, down from the image's top; nothing if it has no
    /// outline.
    fn draw(&mut self, out: &mut String, font: Font, id: u16, at: (f32, f32), size: f32) {
        if !self.faces.iter().any(|(f, _)| *f == font) {
            self.faces.push((font, self.fonts.face(font).outline_glyphs()));
        }
        let Some((_, glyphs)) = self.faces.iter().find(|(f, _)| *f == font) else { return };
        let Some(outline) = glyphs.get(GlyphId::new(id.into())) else { return };
        let mut path = SvgSink::with_precision(1);
        if outline.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path).is_err() || path.is_empty() {
            return;
        }
        // Font units, up from the baseline, to the image's, down; a scale
        // as small as a point's text in a font's units needs its digits.
        let k = format!("{:.6}", size / f32::from(self.fonts.face(font).units_per_em()));
        let k = k.trim_end_matches('0').trim_end_matches('.');
        let _ = write!(out, "<path transform=\"matrix({k} 0 0 -{k} {} {})\" d=\"{}\"/>", num(at.0), num(at.1), &*path);
    }
}

/// A chart's path as SVG path data.
fn path(segs: &[Seg]) -> String {
    let mut out = String::new();
    for seg in segs {
        let _ = match *seg {
            Seg::Move(x, y) => write!(out, "M{} {}", num(x), num(y)),
            Seg::Line(x, y) => write!(out, "L{} {}", num(x), num(y)),
            Seg::Curve(c) => write!(out, "C{}", c.map(num).join(" ")),
            Seg::Close => write!(out, "Z"),
        };
    }
    out
}

/// The color `ink` is drawn in: the text's, or its own.
fn color(ink: Ink) -> String {
    match ink {
        Ink::Text | Ink::Grid => "currentColor".to_owned(),
        Ink::Color([r, g, b, 255]) => format!("#{r:02x}{g:02x}{b:02x}"),
        Ink::Color([r, g, b, a]) => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
    }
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
        let svg = formula(&x(), false, None).unwrap();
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
        let svg = formula(&half, true, None).unwrap();
        assert_eq!((svg.matches("<path ").count(), svg.matches("<rect ").count()), (2, 1), "{svg}");
        // It reaches below the baseline, so the image does.
        let below: f32 =
            attr(&svg, "style").trim_start_matches("vertical-align:").trim_end_matches("em").parse().unwrap();
        assert!(below < -0.2, "{svg}");
    }

    #[test]
    fn display_style_is_bigger() {
        let sum = |display| {
            let large = Math::Large { text: "∑".into(), sub: None, sup: None, beside: false };
            let svg = formula(&large, display, None).unwrap();
            attr(&svg, "height").trim_end_matches("em").parse::<f32>().unwrap()
        };
        assert!(sum(true) > sum(false), "{} {}", sum(true), sum(false));
    }

    #[test]
    fn text_is_set_in_the_documents_font_and_the_rest_in_stix_two_math() {
        let data = std::sync::Arc::new(include_bytes!("../fonts/NotoSansMono-Regular.ttf").to_vec());
        let mono = Family::find("Noto Sans Mono", [data]).unwrap();
        let svg = |math: &Math, font| formula(math, false, font).unwrap();
        let width = |svg: &str| attr(svg, "width").trim_end_matches("em").parse::<f32>().unwrap();
        let text = Math::Text("if".into());
        // Two monospaced letters are 1.2 em wide; STIX Two Text's are half that.
        assert!((width(&svg(&text, Some(&mono))) - 1.2).abs() < 0.01, "{}", svg(&text, Some(&mono)));
        assert!(width(&svg(&text, None)) < 0.8, "{}", svg(&text, None));
        assert_eq!(svg(&x(), Some(&mono)), svg(&x(), None), "a letter stays in STIX Two Math");
    }
}
