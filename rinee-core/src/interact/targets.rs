//! The document's elements that can be acted on, and what they do.

use std::ops::Range;

use rinc::ast::{Block, BlockKind, Inline, InlineKind, each_inline};

use super::{Absorb, Action, Effect, Gesture, GestureKind, Interaction, Outcome, Scroll, Target};
use crate::session::{Selection, State};
use crate::{edit, table_edit};

/// Where the caret goes to edit what an element draws, which shows its
/// source: clicking where it is drawn puts the caret there.
mod edit_at {
    use rinc::ast::{Span, Table};

    /// A formula's, inline or displayed: before its closing `$` or
    /// `@end(math)` (at the end of its last line, or, with none, at the
    /// start of the closing line).
    pub fn formula(content: &Span) -> usize {
        content.end
    }

    /// A figure's: before its closing `)`, or the `}` of its label.
    pub fn figure(span: &Span) -> usize {
        span.end - 1
    }

    /// A chart's or plot's: before the closing `)` of its `@end(…)`.
    pub fn chart(span: &Span) -> usize {
        span.end.saturating_sub(1).max(span.start)
    }

    /// A file's table's: before the closing `)` of its arguments, or the
    /// `}` of its label.
    pub fn file(span: &Span) -> usize {
        figure(span)
    }

    /// What is over a table: before the end of its caption, or in its
    /// arguments, without one.
    pub fn caption(t: &Table, at: &Span) -> usize {
        if t.caption.is_some() { at.end - 1 } else { at.end }
    }

    /// The reference list's: at the end of `@references()`.
    pub fn references(span: &Span) -> usize {
        span.end
    }
}

/// The targets whose spans `touches` accepts, innermost first.
pub(super) fn at(st: &State, touches: &dyn Fn(&Range<usize>) -> bool) -> Vec<Box<dyn Target>> {
    let doc = st.analysis().document();
    let mut out = Vec::new();
    blocks(&doc.blocks, touches, &mut out);
    // Inlines lie inside the blocks holding them, so they come after.
    each_inline(&doc.blocks, &mut |i| {
        if touches(&i.span)
            && let Some(t) = inline(st, i)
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
        let span = b.span.clone();
        match &b.kind {
            BlockKind::MathBlock { content, .. } => {
                out.push(Box::new(Formula { span, edit_at: edit_at::formula(content) }))
            }
            BlockKind::Figure(_) => out.push(Box::new(Figure { edit_at: edit_at::figure(&span), span })),
            BlockKind::Chart(_) | BlockKind::Plot(_) => {
                out.push(Box::new(Chart { edit_at: edit_at::chart(&span), span }))
            }
            BlockKind::Table(t) => match t.grid() {
                Some(grid) => {
                    let at = table_edit::captioned(&span, t);
                    let mut part = |edit_at, span: Range<usize>| {
                        if touches(&span) {
                            out.push(Box::new(Table { span, edit_at }));
                        }
                    };
                    part(edit_at::caption(t, &at), at);
                    // What is said of it under the table stands for its first.
                    grid.omitted.first().into_iter().for_each(|first| part(first.start, first.clone()));
                    for row in &grid.rows {
                        let lacked = (0..row.cells.len()).find(|&c| !table_edit::written(row, c));
                        let lacked = lacked.map(|c| table_edit::missing(row, c));
                        lacked.into_iter().for_each(|at| part(at.start, at));
                    }
                }
                None => out.push(Box::new(Table { edit_at: edit_at::file(&span), span })),
            },
            BlockKind::References => out.push(Box::new(Bibliography { edit_at: edit_at::references(&span), span })),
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
fn inline(st: &State, i: &Inline) -> Option<Box<dyn Target>> {
    match &i.kind {
        InlineKind::Link { url, .. } => Some(Box::new(Link { span: i.span.clone(), url: url.clone() })),
        InlineKind::Math { content, .. } => {
            let (span, edit_at) = (i.span.clone(), edit_at::formula(content));
            // A table's caption has no cell for the caret.
            let of_table = table_edit::table_at(st, span.start).is_some();
            if of_table && table_edit::cell_at(st, span.start).is_none() {
                return Some(Box::new(Table { span, edit_at }));
            }
            Some(Box::new(Formula { span, edit_at }))
        }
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

/// A formula, inline or displayed: clicked where drawn, it shows its
/// source, the caret in it.
struct Formula {
    span: Range<usize>,
    edit_at: usize,
}

impl Target for Formula {
    fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        open_source(&self.span, self.edit_at, gesture)
    }
}

/// A figure: clicked where its image is drawn, it shows its source.
struct Figure {
    span: Range<usize>,
    edit_at: usize,
}

impl Target for Figure {
    fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        open_source(&self.span, self.edit_at, gesture)
    }
}

/// A chart or plot: clicked where drawn, it shows its source.
struct Chart {
    span: Range<usize>,
    edit_at: usize,
}

impl Target for Chart {
    fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        open_source(&self.span, self.edit_at, gesture)
    }
}

/// A file's table, or what of another isn't a cell to edit: its caption, a
/// cell that is missing, or the note under it of what it leaves out. Clicked
/// where drawn, the table shows its source.
struct Table {
    span: Range<usize>,
    edit_at: usize,
}

impl Target for Table {
    fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        show(&self.span, Effect::Source(self.edit_at), gesture)
    }
}

/// The list of references: clicked where drawn, it shows its source.
struct Bibliography {
    span: Range<usize>,
    edit_at: usize,
}

impl Target for Bibliography {
    fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    fn respond(&self, gesture: &Gesture, _: &State) -> Option<Interaction> {
        open_source(&self.span, self.edit_at, gesture)
    }
}

/// A plain click on an element drawn over `span` shows its source, the
/// caret at `edit_at`.
fn open_source(span: &Range<usize>, edit_at: usize, gesture: &Gesture) -> Option<Interaction> {
    show(span, Effect::Select(Selection::caret(edit_at)), gesture)
}

/// A plain click on an element drawn over `span` has the `effect`, which
/// puts the caret in its source. A double-click's second press lands on
/// that source: it keeps the caret, and a third press is a triple-click on
/// the source.
fn show(span: &Range<usize>, effect: Effect, gesture: &Gesture) -> Option<Interaction> {
    match &gesture.kind {
        GestureKind::Click { shift: false, command: false, drawn, .. } if drawn.contains(span) => Some(Interaction {
            action: Box::new(Show(effect)),
            completes_within: span.clone(),
            absorbs: Absorb::NextPress,
        }),
        _ => None,
    }
}

/// Puts the caret where an element's source is edited, in view.
struct Show(Effect);

impl Action for Show {
    fn perform(&self, _: &State) -> Option<Outcome> {
        Some(Outcome { effect: self.0.clone(), focus: true, scroll: Scroll::ToCaret })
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

    /// What a click at `at`, on the drawn regions `drawn`, does: where it
    /// puts the caret, and what it absorbs.
    fn opened(text: &str, at: usize, drawn: Vec<Range<usize>>) -> Option<(Outcome, Absorb)> {
        let st = state(text);
        let g = click(at, drawn);
        let i = dispatch(&targets_at(&st, &g), &g, &st)?;
        Some((i.action.perform(&st)?, i.absorbs))
    }

    fn caret_at(caret: usize) -> Outcome {
        Outcome { effect: Effect::Select(Selection::caret(caret)), focus: true, scroll: Scroll::ToCaret }
    }

    #[test]
    fn drawn_elements_open_their_source() {
        // Each element, and where its source is edited (as the renderer's
        // widgets say).
        for (text, edit_at) in [
            ("$a$", 2),
            ("@math()\na\n@end(math)", 9),
            ("@img(\"p.png\")", 12),
            ("@chart(\"d.csv\")\n@end(chart)", 26),
            ("@plot(xmin=0, xmax=1)\nf(x) = x\n@end(plot)", 40),
            ("@references()", 13),
        ] {
            let span = 0..text.len();
            assert_eq!(opened(text, 0, vec![span]), Some((caret_at(edit_at), Absorb::NextPress)), "{text}");
            // Its source shown: the click is the browser's.
            assert_eq!(opened(text, 0, vec![]), None, "{text}");
        }
    }

    fn source_at(caret: usize) -> Outcome {
        Outcome { effect: Effect::Source(caret), focus: true, scroll: Scroll::ToCaret }
    }

    #[test]
    fn a_formula_in_a_cell_opens_in_it() {
        let text = "@table()\n@header($b$; [x](u))\n@end(table)";
        let b = text.find("$b$").unwrap() + 1;
        let formula = b - 1..b + 2;
        assert_eq!(opened(text, b, vec![formula]).unwrap().0, caret_at(b + 1));
        // On the cell's text, the click is the browser's.
        assert_eq!(opened(text, text.find('x').unwrap(), vec![]), None);
    }

    #[test]
    fn a_files_table_opens_at_the_end_of_its_arguments() {
        let text = "@table(\"a.csv\", align=[left])\n\nText";
        let table = 0..text.find('\n').unwrap();
        assert_eq!(opened(text, 0, vec![table.clone()]).unwrap().0, source_at(table.end - 1));
    }

    #[test]
    fn a_click_on_a_caption_or_note_opens_the_source_there() {
        let text = "@table(caption=\"Cap\")\n@header(a; b)\n@row(1; 2; 3)\n@row(4)\n@end(table)";
        let at = |what: &str| text.find(what).unwrap();
        let caption = at("\"Cap\"")..at("\"Cap\"") + 5;
        assert_eq!(opened(text, caption.start, vec![caption.clone()]).unwrap().0, source_at(caption.end - 1));
        let extra = at("; 3")..at("; 3") + 3;
        assert_eq!(opened(text, extra.start, vec![extra.clone()]).unwrap().0, source_at(extra.start));
        // A cell its row lacks: where it goes.
        let missing = at("4)") + 1..at("4)") + 2;
        assert_eq!(opened(text, missing.start, vec![missing.clone()]).unwrap().0, source_at(missing.start));
        // Its number, without a caption: its arguments.
        let text = "@table()\n@header(a)\n@end(table)";
        let number = 0..7;
        assert_eq!(opened(text, 0, vec![number]).unwrap().0, source_at(7));
    }

    #[test]
    fn a_formula_in_a_caption_opens_the_tables_source() {
        for text in
            ["@table(\"s.csv\", caption=@format($x$))", "@table(caption=@format($x$))\n@header(a; b)\n@end(table)"]
        {
            let x = text.find("$x$").unwrap();
            let formula = x..x + 3;
            assert_eq!(opened(text, x, vec![formula]).unwrap().0, source_at(x + 2), "{text}");
        }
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
