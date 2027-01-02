//! What gestures on the document's elements do.
//!
//! A gesture (a click, or the keyboard's "act") is offered to the targets
//! it is at, the elements that can be acted on, innermost first. The first
//! that responds handles it: its interaction holds the action to perform
//! and the policies that go with it. Performed, an action gives an outcome
//! that the editor carries out: a document edit, a selection, or something
//! outside the document. The editor knows outcomes, not targets or actions.

pub mod clicks;
mod targets;

use std::ops::Range;

use crate::session::{Edit, Selection, State};

/// What the user did, and at what source position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gesture {
    /// For a click, where the character pressed starts; for the keyboard,
    /// the caret.
    pub at: usize,
    pub kind: GestureKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GestureKind {
    /// A primary-button click: its modifiers, its place in a multi-click
    /// (1, 2, 3…), and the source spans of the drawn (non-editable)
    /// regions the press landed in, innermost first, as the view shows
    /// them.
    Click { shift: bool, command: bool, count: u32, drawn: Vec<Range<usize>> },
    /// The keyboard's "act on what the caret is in".
    Act,
}

/// A document element the user can act on.
pub trait Target {
    /// The source it stands for.
    fn span(&self) -> Range<usize>;
    /// What it does for `gesture` in `st`, if anything.
    fn respond(&self, gesture: &Gesture, st: &State) -> Option<Interaction>;
}

/// A target's answer to a gesture.
pub struct Interaction {
    pub action: Box<dyn Action>,
    /// For a click, where its release must land to complete it: the
    /// interaction's own region, which may be less than its target.
    pub completes_within: Range<usize>,
    /// Which further presses of the multi-click it completes in are
    /// claimed and do nothing.
    pub absorbs: Absorb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Absorb {
    /// None: each further press is dispatched as usual.
    Nothing,
    /// Only the press continuing it (its count + 1).
    NextPress,
    /// Every further press of the same multi-click.
    Sequence,
}

pub trait Action {
    /// What performing it does, worked out from `st` when it is performed;
    /// `None` when there is nothing to do.
    fn perform(&self, st: &State) -> Option<Outcome>;
}

/// What the editor carries out for a performed action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub effect: Effect,
    /// Focus the editor if it isn't, keeping its selection, not scrolling.
    pub focus: bool,
    /// How the view follows.
    pub scroll: Scroll,
}

/// An outcome's one effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// A document change. Its selection is part of it (`Change::keeping`
    /// maps the current one through the edit), so undo and redo restore
    /// it as for any edit.
    Edit(Edit),
    /// A selection change, with no revision.
    Select(Selection),
    /// The caret there, in a table, which shows its source.
    Source(usize),
    /// Outside the document.
    OpenUrl(String),
}

/// How the view follows an outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    /// It stays where it is.
    Still,
    /// Just enough to show the caret.
    ToCaret,
    /// The caret's block near the top, as going to a place does.
    BlockToTop,
}

/// The targets `gesture` is at, innermost first. A click is on the
/// character it pressed (an element's end is past it); the keyboard's
/// caret is in an element it touches (its end included), as the source
/// shown around the caret reads it.
pub fn targets_at(st: &State, gesture: &Gesture) -> Vec<Box<dyn Target>> {
    let at = gesture.at;
    let touches: fn(&Range<usize>, usize) -> bool = match gesture.kind {
        GestureKind::Click { .. } => |span, at| span.start <= at && at < span.end,
        GestureKind::Act => |span, at| span.start <= at && at <= span.end,
    };
    targets::at(st, &|span| touches(span, at))
}

/// What the first of `targets` that responds to `gesture` does.
pub fn dispatch(targets: &[Box<dyn Target>], gesture: &Gesture, st: &State) -> Option<Interaction> {
    targets.iter().find_map(|t| t.respond(gesture, st))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Session, SessionId};

    struct Nothing;
    impl Action for Nothing {
        fn perform(&self, _: &State) -> Option<Outcome> {
            None
        }
    }

    /// Responds to clicks (to shift-clicks only if `shift`), claiming its
    /// own span.
    struct Probe {
        span: Range<usize>,
        shift: bool,
    }
    impl Target for Probe {
        fn span(&self) -> Range<usize> {
            self.span.clone()
        }
        fn respond(&self, g: &Gesture, _: &State) -> Option<Interaction> {
            match g.kind {
                GestureKind::Click { shift, .. } if shift == self.shift => Some(Interaction {
                    action: Box::new(Nothing),
                    completes_within: self.span.clone(),
                    absorbs: Absorb::Nothing,
                }),
                _ => None,
            }
        }
    }

    fn click(shift: bool) -> Gesture {
        Gesture { at: 1, kind: GestureKind::Click { shift, command: false, count: 1, drawn: Vec::new() } }
    }

    fn probes(inner: bool, outer: bool) -> Vec<Box<dyn Target>> {
        vec![Box::new(Probe { span: 1..2, shift: inner }), Box::new(Probe { span: 0..3, shift: outer })]
    }

    #[test]
    fn dispatch_takes_the_first_responder() {
        let st = Session::new(SessionId(1), "abc".into()).state();
        let plain = dispatch(&probes(false, false), &click(false), &st).unwrap();
        assert_eq!(plain.completes_within, 1..2);
        // The inner one doesn't respond to a shift-click: it passes out.
        let shifted = dispatch(&probes(false, true), &click(true), &st).unwrap();
        assert_eq!(shifted.completes_within, 0..3);
    }

    #[test]
    fn a_shift_click_is_offered_to_targets() {
        let st = Session::new(SessionId(1), "abc".into()).state();
        assert!(dispatch(&probes(true, false), &click(true), &st).is_some());
        assert!(dispatch(&probes(false, false), &click(true), &st).is_none());
    }
}
