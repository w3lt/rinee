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

impl Compiler {
    /// Renders Typst math (`display` for a block equation) to SVG.
    pub fn math_svg(&self, math: &str, display: bool) -> Result<MathSvg, String> {
        let body = math.trim();
        if body.is_empty() {
            return Err("empty formula".into());
        }
        let equation = if display { format!("$ {body} $") } else { format!("${body}$") };
        let source = format!(
            "#set page(width: auto, height: auto, margin: 0pt, fill: none)\n\
             #set text(size: {SIZE_PT}pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n\
             {equation}\n"
        );
        let doc = self.compile_paged(&source, std::path::Path::new("/")).map_err(|errs| {
            let message = errs.into_iter().filter(|e| e.error).map(|e| e.message).collect::<Vec<_>>().join("; ");
            match crate::latex_hint(body) {
                Some(hint) => format!("{message}. {hint}"),
                None => message,
            }
        })?;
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
    /// Typst math (`display` for a block equation) as a MathML `<math>`
    /// element, laid out by Typst's own rules.
    pub fn math_mathml(&self, math: &str, display: bool) -> Result<String, String> {
        let body = math.trim();
        if body.is_empty() {
            return Err("empty formula".into());
        }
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
    fn latex_commands_get_a_hint() {
        let e = COMPILER.math_svg(r"x = \alpha + 1", false).unwrap_err();
        assert!(
            e.ends_with(
                r"`\alpha` is LaTeX; Typst math writes `alpha`. Format › Convert LaTeX Math rewrites the formula."
            ),
            "{e}"
        );
    }

    #[test]
    fn formulas_as_mathml() {
        let c = Compiler::embedded_fonts_only();
        assert_eq!(c.math_mathml("a/b", false).unwrap(), "<math><mfrac><mi>𝑎</mi><mi>𝑏</mi></mfrac></math>");
        assert!(c.math_mathml("x^2", true).unwrap().starts_with("<math display=\"block\"><msup>"));
        assert!(c.math_mathml("frac(a", false).is_err());
        assert!(c.math_mathml(" ", false).is_err());
    }

    #[test]
    fn renders_display_math() {
        let m = COMPILER.math_svg("sum_(k=1)^n k = (n(n+1))/2", true).unwrap();
        assert!(m.height_em > 1.5);
    }

    #[test]
    fn reports_errors() {
        assert!(COMPILER.math_svg("frac(", false).is_err());
        assert!(COMPILER.math_svg("  ", false).is_err());
    }
}
