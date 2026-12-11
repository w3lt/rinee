//! rinla: Rin language assistance. [`complete`] says what may be written
//! at a caret in an analyzed document: commands where they are valid, math
//! names in formulas, a source's unused fields and its `type`s, a person's
//! names, locators, labels, declared sources, anchors, an image's and a
//! chart's keys, a chart's series and closer, and a callout's title and
//! closer. It reads rinc's
//! own tables and semantics, so it offers only what Rin accepts there.
//!
//! [`complete`] is a pure function of an [`Analysis`] and a caret: rinla
//! keeps no state, and has no dependency but rinc.
//!
//! Offsets are UTF-8 byte offsets into the analyzed text; every range
//! returned falls on character boundaries.

use std::ops::Range;

use rinc::Analysis;

mod context;
mod offer;

/// What may be written at a caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// The whole token around the caret: accepting an item replaces it.
    pub range: Range<usize>,
    /// The token's start to the caret: what items are matched against.
    pub typed: Range<usize>,
    /// Best first. May be empty: a place in Rin with nothing to offer.
    pub items: Vec<Item>,
}

/// Something that may be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// As shown: `@cite`, `page`, `sec-intro`.
    pub label: String,
    /// What it is: a command's summary, a source's title, a label's number.
    pub detail: String,
    pub kind: Kind,
    /// What replaces [`Completion::range`].
    pub insert: String,
    /// Where the caret goes after accepting: a byte offset from the
    /// range's start in the resulting text. It may be past `insert`, after
    /// a `(` or `=` that already follows the range, and always falls on a
    /// character boundary of the resulting text.
    pub caret: usize,
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A command: `@cite`, or in a source, `@person`.
    Command,
    /// A name in a formula: `@alpha`, `@sqrt`.
    Math,
    /// A key: a source's field, a locator, one of a person's names.
    Key,
    /// A value a key takes: a source's `type`.
    Value,
    /// A label, which `@ref(…)` refers to. Its detail is its number (`1.2`)
    /// or, for a heading that isn't numbered, its title.
    Label,
    /// A declared source; its detail is its title.
    Source,
    /// A heading a link can go to; its detail is the heading's title.
    Anchor,
}

/// A caret that isn't in the text: a caller's mistake, never clamped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretError {
    /// Past the end of the text.
    PastEnd,
    /// Inside a character.
    NotOnCharacter,
}

/// What may be written at `caret` in `a`'s text.
///
/// - `Err`: `caret` isn't in the text.
/// - `Ok(None)`: no place in Rin to complete; an editor may try its own
///   (paths, emoji, a code fence's language).
/// - `Ok(Some(c))`: a place in Rin, with what may be written there. With
///   no items, there is nothing to offer, and nothing else should be.
pub fn complete(a: &Analysis, caret: usize) -> Result<Option<Completion>, CaretError> {
    let text = a.text();
    if caret > text.len() {
        return Err(CaretError::PastEnd);
    }
    if !text.is_char_boundary(caret) {
        return Err(CaretError::NotOnCharacter);
    }
    let Some(found) = context::at(a, caret) else { return Ok(None) };
    let after = &text[found.range.end..];
    let typed = text[found.typed.clone()].trim_start_matches('@').to_ascii_lowercase();
    let mut ranked: Vec<(bool, Item)> = Vec::new();
    for c in offer::candidates(a, &found.slot) {
        let name = c.name.to_ascii_lowercase();
        let substring = if name.starts_with(&typed) {
            false
        } else if name.contains(&typed) {
            true
        } else {
            continue;
        };
        let (insert, caret_at) = c.form.written(&c.insert, after);
        // An item that would change nothing isn't offered.
        if insert == text[found.range.clone()] && found.range.start + caret_at == caret {
            continue;
        }
        let item = Item { label: c.label, detail: c.detail, kind: c.kind, insert, caret: caret_at };
        ranked.push((substring, item));
    }
    // Stable: table or document order within prefix and substring matches.
    ranked.sort_by_key(|r| r.0);
    let items = ranked.into_iter().map(|r| r.1).collect();
    Ok(Some(Completion { range: found.range, typed: found.typed, items }))
}
