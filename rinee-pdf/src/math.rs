//! Renders single formulas to SVG for the live editor, with the same
//! fonts and math layout the PDF uses.

use typst::layout::{Abs, Frame, FrameItem};

use crate::Compiler;

/// The font size formulas are laid out at; sizes below are in em of it.
const SIZE_PT: f64 = 10.0;

/// A rendered formula.
#[derive(Clone, Debug, PartialEq)]
pub struct MathSvg {
    /// SVG markup sized in `em`, so it scales with the surrounding text,
    /// and drawn in `currentColor`.
    pub svg: String,
    pub width_em: f64,
    pub height_em: f64,
    /// How far the formula reaches below the text baseline.
    pub descent_em: f64,
}

/// A Rin formula as Typst math, or why it can't be drawn.
fn lower(math: &str, display: bool) -> Result<String, String> {
    if math.trim().is_empty() {
        return Err("empty formula".into());
    }
    rinee_core::math::to_typst(math, display).map_err(|e| rinee_core::math::first_error(&e))
}

impl Compiler {
    /// Renders a Rin formula (`display` for a block equation) to SVG.
    pub fn math_svg(&self, math: &str, display: bool) -> Result<MathSvg, String> {
        let body = &lower(math, display)?;
        let equation = if display { format!("$ {body} $") } else { format!("${body}$") };
        let source = format!(
            "#set page(width: auto, height: auto, margin: 0pt, fill: none)\n\
             #set text(size: {SIZE_PT}pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n\
             {equation}\n"
        );
        let doc = self
            .compile_paged(&source, std::path::Path::new("/"))
            .map_err(|errs| errs.into_iter().filter(|e| e.error).map(|e| e.message).collect::<Vec<_>>().join("; "))?;
        let page = doc.pages().first().ok_or("no output")?;
        let size = page.frame.size();
        let height = size.y.to_pt();
        let baseline = find_baseline(&page.frame, Abs::zero()).map_or(height, Abs::to_pt);
        let width_em = size.x.to_pt() / SIZE_PT;
        let height_em = height / SIZE_PT;
        let descent_em = ((height - baseline) / SIZE_PT).max(0.0);
        let raw = typst_svg::svg(page, &typst_svg::SvgOptions::default());
        let style =
            format!(" style=\"width:{width_em:.3}em;height:{height_em:.3}em;vertical-align:-{descent_em:.3}em\"");
        let svg = raw
            .replacen("<svg", &format!("<svg{style}"), 1)
            .replace("fill=\"#000000\"", "fill=\"currentColor\"")
            .replace("stroke=\"#000000\"", "stroke=\"currentColor\"");
        Ok(MathSvg { svg, width_em, height_em, descent_em })
    }
}

/// The baseline of the first line in a frame, measured from its top.
impl Compiler {
    /// A Rin formula (`display` for a block equation) as a MathML `<math>`
    /// element, laid out by Typst's own rules.
    pub fn math_mathml(&self, math: &str, display: bool) -> Result<String, String> {
        let body = &lower(math, display)?;
        let equation = if display { format!("$ {body} $") } else { format!("${body}$") };
        let world = self.world(&equation, std::path::Path::new("/"));
        let doc = typst::compile::<typst_html::HtmlDocument>(&world)
            .output
            .map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))?;
        let html = typst_html::html(&doc, &typst_html::HtmlOptions::default())
            .map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))?;
        let start = html.find("<math").ok_or("no MathML")?;
        let end = html.rfind("</math>").ok_or("no MathML")? + "</math>".len();
        Ok(html[start..end].to_owned())
    }
}

fn find_baseline(frame: &Frame, offset: Abs) -> Option<Abs> {
    for (pos, item) in frame.items() {
        if let FrameItem::Group(g) = item {
            if g.frame.has_baseline() {
                return Some(offset + pos.y + g.frame.baseline());
            }
            if let Some(b) = find_baseline(&g.frame, offset + pos.y) {
                return Some(b);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    static COMPILER: LazyLock<Compiler> = LazyLock::new(Compiler::embedded_fonts_only);

    #[test]
    fn renders_inline_math() {
        let m = COMPILER.math_svg("x^2 + y_1", false).unwrap();
        assert!(m.svg.starts_with("<svg style=\"width:"));
        assert!(m.svg.contains("currentColor"));
        assert!(m.width_em > 1.0 && m.height_em > 0.5);
        assert!(m.descent_em > 0.0 && m.descent_em < m.height_em, "{m:?}");
    }

    #[test]
    fn rin_errors_are_the_failure() {
        let e = COMPILER.math_svg(r"x = \alpha + 1", false).unwrap_err();
        assert_eq!(e, "`\\` escapes ASCII punctuation only; write `@alpha`");
    }

    /// Every library entry, ASCII operator, escape and structure lowers to
    /// Typst that compiles.
    #[test]
    fn the_whole_library_compiles() {
        use rinee_core::math::library::{ASCII, Class, NAMED};
        let mut formulas: Vec<String> = Vec::new();
        for e in NAMED.iter().chain(ASCII) {
            let name =
                if e.name.bytes().all(|b| b.is_ascii_alphabetic()) { format!("@{}", e.name) } else { e.name.into() };
            formulas.push(match e.class {
                Class::Ordinary | Class::Function => format!("a {name} b"),
                Class::Sum | Class::Product | Class::Relation | Class::Arrow | Class::Separator => {
                    format!("a {name} b")
                }
                Class::Large => format!("{name}_@(i=1)^n x_i"),
                Class::Limit => format!("{name}_@(x->0) f(x)"),
                Class::Structure(s) => s.usage(e.name),
            });
        }
        for c in (b'!'..=b'~').filter(u8::is_ascii_punctuation) {
            formulas.push(format!("a \\{} b", c as char));
        }
        formulas.extend(
            [
                "x^@(+)y",
                "z^*",
                "f''_i",
                "n!",
                "@(a+b)^2",
                "@d^2 y/@dx^2",
                "[0, 1)",
                "{x | x > 0}",
                "f()",
                "\"say \\\"hi\\\"\"",
                "@max(a,b)/2",
                "x^-1",
            ]
            .map(String::from),
        );
        for display in [false, true] {
            for f in &formulas {
                if let Err(e) = COMPILER.math_svg(f, display) {
                    panic!("{f} (display: {display}): {e}");
                }
            }
        }
        let aligned = "(a+b)^2 = (a+b)(a+b)\n        = a^2 + 2ab + b^2\nc = d";
        COMPILER.math_svg(aligned, true).unwrap();
    }

    #[test]
    fn formulas_as_mathml() {
        let c = Compiler::embedded_fonts_only();
        assert_eq!(c.math_mathml("a/b", false).unwrap(), "<math><mfrac><mi>𝑎</mi><mi>𝑏</mi></mfrac></math>");
        assert!(c.math_mathml("x^2", true).unwrap().starts_with("<math display=\"block\"><msup>"));
        assert!(c.math_mathml("@sqrt(a", false).is_err());
        assert!(c.math_mathml(" ", false).is_err());
    }

    #[test]
    fn renders_display_math() {
        let m = COMPILER.math_svg("@sum_@(k=1)^n k = @(n(n+1))/2", true).unwrap();
        assert!(m.height_em > 1.5);
    }

    #[test]
    fn reports_errors() {
        assert!(COMPILER.math_svg("@sqrt(", false).is_err());
        assert!(COMPILER.math_svg("  ", false).is_err());
    }
}
