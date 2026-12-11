//! The document's elements that can be acted on, and what they do.

use std::ops::Range;

use rinc::ast::{Block, BlockKind, Inline, InlineKind, each_inline};

use super::{Absorb, Action, Effect, Gesture, GestureKind, Interaction, Outcome, Scroll, Target};
use crate::edit;
use crate::session::{Selection, State};

/// The targets whose spans `touches` accepts, innermost first.
pub(super) fn at(st: &State, touches: &dyn Fn(&Range<usize>) -> bool) -> Vec<Box<dyn Target>> {
    let doc = st.analysis().document();
    let mut out = Vec::new();
    blocks(&doc.blocks, touches, &mut out);
    // Inlines lie inside the blocks holding them, so they come after.
    each_inline(&doc.blocks, &mut |i| {
        if touches(&i.span)
            && let Some(t) = inline(i)
        {
            out.push(t);
        }
    });
    // Collected holders first.
    out.reverse();
    out
}

/// The block-level targets among `bs` that `touches` accepts, holders
/// before what they hold.
fn blocks(bs: &[Block], touches: &dyn Fn(&Range<usize>) -> bool, out: &mut Vec<Box<dyn Target>>) {
    for b in bs.iter().filter(|b| touches(&b.span)) {
        match &b.kind {
            BlockKind::List(list) => {
                for item in list.items.iter().filter(|i| touches(&i.span)) {
                    if item.task.is_some() {
                        out.push(Box::new(TaskItem { item: item.span.clone(), marker: item.marker.clone() }));
                    }
                    blocks(&item.blocks, touches, out);
                }
            }
            BlockKind::Quote(inner)
            | BlockKind::Container { blocks: inner, .. }
            | BlockKind::FootnoteDef { blocks: inner, .. } => blocks(inner, touches, out),
            BlockKind::DefList(items) => {
                for item in items {
                    blocks(std::slice::from_ref(&item.term), touches, out);
                    item.defs.iter().for_each(|d| blocks(&d.blocks, touches, out));
                }
            }
            _ => {}
        }
    }
}

/// The target an inline is, if any.
fn inline(i: &Inline) -> Option<Box<dyn Target>> {
    match &i.kind {
        InlineKind::Link { url, .. } => Some(Box::new(Link { span: i.span.clone(), url: url.clone() })),
        _ => None,
    }
}

/// A list item with a task box: its box is clicked, and the keyboard acts
/// on it anywhere in the item.
struct TaskItem {
    item: Range<usize>,
    /// The bullet and the box.
    marker: Range<usize>,
}

impl Target for TaskItem {
    fn span(&self) -> Range<usize> {
        self.item.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        let toggle = |absorbs| Interaction {
            action: Box::new(ToggleTask { marker: self.marker.clone() }),
            completes_within: self.marker.clone(),
            absorbs,
        };
        match &gesture.kind {
            // On the box, when drawn; a repeated click toggles once.
            GestureKind::Click { shift: false, command: false, drawn, .. } if drawn.contains(&self.marker) => {
                Some(toggle(Absorb::Sequence))
            }
            GestureKind::Act => Some(toggle(Absorb::Nothing)),
            _ => None,
        }
    }
}

/// Checks or unchecks a task's box, keeping the selection and the view.
struct ToggleTask {
    marker: Range<usize>,
}

impl Action for ToggleTask {
    fn perform(&self, st: &State) -> Option<Outcome> {
        let edit = edit::toggle_task(st, self.marker.clone())?;
        Some(Outcome { effect: Effect::Edit(edit), focus: true, scroll: Scroll::Still })
    }
}

/// A link: followed with ⌘ (Ctrl elsewhere) held, or from the keyboard.
struct Link {
    span: Range<usize>,
    url: String,
}

impl Target for Link {
    fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        match gesture.kind {
            GestureKind::Click { shift: false, command: true, .. } | GestureKind::Act => Some(Interaction {
                action: Box::new(FollowLink { url: self.url.clone() }),
                completes_within: self.span.clone(),
                absorbs: Absorb::Nothing,
            }),
            _ => None,
        }
    }
}

/// Goes to a heading of this document (`#name`), or opens a URL.
struct FollowLink {
    url: String,
}

impl Action for FollowLink {
    fn perform(&self, st: &State) -> Option<Outcome> {
        let Some(name) = self.url.strip_prefix('#') else {
            return Some(Outcome { effect: Effect::OpenUrl(self.url.clone()), focus: false, scroll: Scroll::Still });
        };
        // To the heading's text, past its `#` marks.
        let at = st.analysis().semantics().anchor_index().get(name)?.at;
        let caret = at + heading_marks(&st.text()[at..]);
        Some(Outcome { effect: Effect::Select(Selection::caret(caret)), focus: true, scroll: Scroll::BlockToTop })
    }
}

/// The length of a heading line's `#` marks and the space after them.
fn heading_marks(line: &str) -> usize {
    line.len() - line.trim_start_matches('#').trim_start_matches([' ', '\t']).len()
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::session::{Edit, Selection, Session, SessionId};

    fn state(text: &str) -> State {
        Session::new(SessionId(1), text.into()).state()
    }

    fn click(at: usize, drawn: Vec<Range<usize>>) -> Gesture {
        Gesture { at, kind: GestureKind::Click { shift: false, command: false, count: 1, drawn } }
    }

    fn command_click(at: usize) -> Gesture {
        Gesture { at, kind: GestureKind::Click { shift: false, command: true, count: 1, drawn: Vec::new() } }
    }

    fn act(at: usize) -> Gesture {
        Gesture { at, kind: GestureKind::Act }
    }

    fn spans(st: &State, g: &Gesture) -> Vec<Range<usize>> {
        targets_at(st, g).iter().map(|t| t.span()).collect()
    }

    /// The first task marker in `text`: `- [ ]` or `- [x]`.
    fn marker(text: &str) -> Range<usize> {
        let s = text.find("- [").unwrap();
        s..s + 5
    }

    #[test]
    fn each_task_item_is_its_own_target() {
        let text = "- [ ] a\n- [x] b";
        let st = state(text);
        assert_eq!(spans(&st, &click(text.find('b').unwrap(), vec![])), vec![8..15]);
        assert_eq!(spans(&st, &click(text.find('a').unwrap(), vec![])), vec![0..7]);
    }

    #[test]
    fn link_in_task_item_is_innermost() {
        let text = "- [ ] see [x](https://x.org)";
        let st = state(text);
        let x = text.find('x').unwrap();
        assert_eq!(spans(&st, &click(x, vec![])), vec![10..28, 0..28]);
    }

    #[test]
    fn a_click_is_on_a_character_and_the_caret_touches() {
        let text = "[l](u) after";
        let st = state(text);
        // The text right after a link is not in it for a click; the caret
        // there touches it.
        assert!(spans(&st, &click(6, vec![])).is_empty());
        assert_eq!(spans(&st, &act(6)), vec![0..6]);
    }

    #[test]
    fn task_item_clicks_only_its_drawn_box() {
        let text = "- [ ] write it";
        let st = state(text);
        let m = marker(text);
        let respond = |g: &Gesture| dispatch(&targets_at(&st, g), g, &st);
        let on_box = respond(&click(m.start, vec![m.clone()])).unwrap();
        assert_eq!(on_box.completes_within, m);
        assert_eq!(on_box.absorbs, Absorb::Sequence);
        // Its marker shown as source: no box to click.
        assert!(respond(&click(m.start, vec![])).is_none());
        assert!(respond(&click(text.find("it").unwrap(), vec![])).is_none());
        let modified = |shift, command| Gesture {
            at: m.start,
            kind: GestureKind::Click { shift, command, count: 1, drawn: vec![m.clone()] },
        };
        assert!(respond(&modified(true, false)).is_none());
        assert!(respond(&modified(false, true)).is_none());
        // The keyboard acts anywhere in the item, its end too.
        assert!(respond(&act(text.find("it").unwrap())).is_some());
        assert!(respond(&act(text.len())).is_some());
    }

    #[test]
    fn toggle_outcome_keeps_the_selection_without_scrolling() {
        let text = "- [ ] a";
        let st = state(text);
        let g = click(0, vec![marker(text)]);
        let i = dispatch(&targets_at(&st, &g), &g, &st).unwrap();
        let o = i.action.perform(&st).unwrap();
        assert!(matches!(o.effect, Effect::Edit(Edit { .. })));
        assert!(o.focus);
        assert_eq!(o.scroll, Scroll::Still);
    }

    #[test]
    fn links_follow_on_command_click_and_act() {
        let follow = |text: &str, g: &Gesture| {
            let st = state(text);
            dispatch(&targets_at(&st, g), g, &st).and_then(|i| {
                assert_eq!(i.absorbs, Absorb::Nothing);
                i.action.perform(&st)
            })
        };
        let text = "See [x](https://x.org) now";
        let x = text.find('x').unwrap();
        assert!(follow(text, &click(x, vec![])).is_none());
        let opened = Outcome { effect: Effect::OpenUrl("https://x.org".into()), focus: false, scroll: Scroll::Still };
        assert_eq!(follow(text, &command_click(x)), Some(opened.clone()));
        assert_eq!(follow(text, &act(x)), Some(opened));
        let text = "# Plan {#plan}\n\nSee [p](#plan)";
        let gone_to = Outcome { effect: Effect::Select(Selection::caret(2)), focus: true, scroll: Scroll::BlockToTop };
        assert_eq!(follow(text, &command_click(text.find("p]").unwrap())), Some(gone_to));
        assert_eq!(follow("[g](#gone)", &command_click(1)), None);
    }
}
