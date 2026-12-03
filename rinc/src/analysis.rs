//! What rinc knows about a text: its syntax tree, what it means and what
//! is wrong with it, made once and never changed.

use std::sync::Arc;

use crate::Diagnostic;
use crate::ast::Document;
use crate::semantics::Semantics;

/// A Rin text and everything rinc reads from it. Only [`analyze`] makes
/// one, so its parts always belong to its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub(crate) text: Arc<str>,
    pub(crate) document: Document,
    pub(crate) semantics: Semantics,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

/// Reads `text`, a Rin document whose line endings are `\n`.
pub fn analyze(text: impl Into<Arc<str>>) -> Analysis {
    let text = text.into();
    let (document, mut diagnostics) = crate::block::parse(&text);
    let semantics = crate::semantics::read(&document);
    crate::front_matter::check(&document, &mut diagnostics);
    crate::sources::check(&document, &mut diagnostics);
    crate::references::check(&document, &semantics, &mut diagnostics);
    // In source order; a stable sort, so of two on one span the syntax's
    // comes first.
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    Analysis { text, document, semantics, diagnostics }
}

impl Analysis {
    /// The text analyzed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its syntax tree, formulas' trees included.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// What it means: numbers, references and footnotes.
    pub fn semantics(&self) -> &Semantics {
        &self.semantics
    }

    /// What is wrong with it, in source order: its syntax, and Rin's
    /// meaning.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_analysis_holds_its_text_tree_and_diagnostics() {
        let a = analyze("# Title\n\nText $(x$.");
        assert_eq!(a.text(), "# Title\n\nText $(x$.");
        assert_eq!(a.document().blocks.len(), 2);
        let found: Vec<&str> = a.diagnostics().iter().map(|d| &a.text()[d.span.clone()]).collect();
        assert_eq!(found, ["("]);
    }
}
