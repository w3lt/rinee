//! Mermaid diagrams: a code block whose language is `mermaid`, drawn as SVG.

use std::hash::{Hash, Hasher};

/// Whether a code block of `lang` is a diagram.
pub fn is_diagram(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("mermaid")
}

/// The diagram `code` draws, as SVG, or why it can't be drawn. Its ids
/// carry a hash of the code, so diagrams on one page don't take each
/// other's arrowheads, and the same code always gives the same SVG.
pub fn svg(code: &str) -> Result<String, String> {
    // Fonts every system has under one of these names, so the layout is
    // measured, shown and exported (Typst finds them too) in the same one.
    let theme = mermaid_rs_renderer::Theme {
        font_family: "Helvetica, Arial, \"Liberation Sans\", \"DejaVu Sans\", sans-serif".to_owned(),
        ..mermaid_rs_renderer::Theme::modern()
    };
    let options = mermaid_rs_renderer::RenderOptions { theme, layout: Default::default() };
    // The renderer runs inside every export: should it ever panic, the
    // diagram stays code rather than the export failing.
    let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mermaid_rs_renderer::render_with_options(code, options)
    }));
    let svg = rendered.map_err(|_| "the diagram could not be drawn".to_owned())?.map_err(|e| e.to_string())?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    code.hash(&mut h);
    let p = format!("m{:x}-", h.finish() & 0xffff_ffff);
    Ok(svg
        .replace("id=\"", &format!("id=\"{p}"))
        .replace("url(#", &format!("url(#{p}"))
        .replace("href=\"#", &format!("href=\"#{p}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_with_ids_of_its_own() {
        let a = svg("flowchart LR\n  A --> B").unwrap();
        let b = svg("flowchart LR\n  A --> C").unwrap();
        assert!(a.starts_with("<svg") && a.contains(">A<") && a.contains(">B<"), "{a}");
        let marker = |s: &str| s.split("<marker id=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        assert_ne!(marker(&a), marker(&b));
        assert_eq!(a, svg("flowchart LR\n  A --> B").unwrap());
        assert!(a.contains("font-family=\"Helvetica,Arial,"), "{a}");
        assert!(svg("not a diagram").is_err());
        assert!(is_diagram("Mermaid") && !is_diagram("rust"));
    }
}
