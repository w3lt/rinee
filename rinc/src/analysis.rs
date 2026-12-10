//! What rinc knows about a text: its syntax tree, what it means and what
//! is wrong with it, made once and never changed.

use std::sync::Arc;

use crate::Diagnostic;
use crate::ast::Document;
use crate::scope::{Scope, ScopeId};
use crate::semantics::Semantics;

/// A Rin text and everything rinc reads from it. Only [`analyze`] makes
/// one, so its parts always belong to its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub(crate) text: Arc<str>,
    pub(crate) document: Document,
    pub(crate) semantics: Semantics,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// Its scopes, the root first, in order of their content's start.
    pub(crate) scopes: Vec<Scope>,
}

/// Reads `text`, a Rin document whose line endings are `\n`.
pub fn analyze(text: impl Into<Arc<str>>) -> Analysis {
    let text = text.into();
    let (document, mut scopes, mut diagnostics) = crate::block::parse(&text);
    crate::scope::link(&mut scopes);
    let semantics = crate::semantics::read(&document);
    crate::front_matter::check(&document, &mut diagnostics);
    crate::sources::check(&document, &mut diagnostics);
    crate::references::check(&document, &semantics, &mut diagnostics);
    // In source order; a stable sort, so of two on one span the syntax's
    // comes first.
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    Analysis { text, document, semantics, diagnostics, scopes }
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

    /// Its scopes, in one table: the root first (holding the whole text),
    /// then each scope after the one holding it, in order of where their
    /// content starts. See [`crate::scope`].
    pub fn scopes(&self) -> &[Scope] {
        &self.scopes
    }

    /// The innermost scope holding `pos`, a place between characters of
    /// the text: the root ([`crate::scope::ROOT`]) when no other does. A
    /// scope holds the places in its content, from its start to its end,
    /// but not those on the lines of its delimiters, when they are lines of
    /// their own.
    pub fn scope_at(&self, pos: usize) -> ScopeId {
        crate::scope::at(&self.scopes, &self.text, pos)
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
