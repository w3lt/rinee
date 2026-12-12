//! The state of the clicks the editor is in: one pending (pressed, not
//! yet released), or the presses a completed one absorbs.

use super::{Absorb, Action, Interaction};
use crate::session::Version;

/// The clicks on the document, as the editor drives them: presses,
/// releases, and what interrupts them.
#[derive(Default)]
pub struct Clicks {
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// Pressed and claimed, in `version`: performed if released within
    /// its interaction's region, in the same version.
    Pending { interaction: Interaction, count: u32, version: Version },
    /// A click that absorbs further presses was completed, the `count`th
    /// of its multi-click, its outcome leaving `version`.
    Absorbing { absorbs: Absorb, count: u32, version: Version },
}

/// What became of a press.
#[derive(Debug, PartialEq, Eq)]
pub enum Press {
    /// It continues a click that absorbs it: claimed, nothing to do.
    Absorbed,
    /// A target claimed it: pending until released.
    Claimed,
    /// No target claimed it: the editor's default applies.
    Unclaimed,
}

/// A click completed: its action to perform, and what the editor tells
/// [`Clicks::performed`] once it has carried out the outcome.
pub struct Completed {
    pub action: Box<dyn Action>,
    pub absorbs: Absorb,
    pub count: u32,
}

impl Clicks {
    /// A press, the `count`th of its multi-click, in `version`: absorbed by
    /// the click it continues, else claimed by what `dispatch` gives, or
    /// not. Whatever was pending is dropped.
    pub fn press(&mut self, count: u32, version: Version, dispatch: impl FnOnce() -> Option<Interaction>) -> Press {
        if let State::Absorbing { absorbs, count: last, version: v } = self.state
            && count == last + 1
            && version == v
        {
            self.state = match absorbs {
                Absorb::Sequence => State::Absorbing { absorbs, count, version },
                _ => State::Idle,
            };
            return Press::Absorbed;
        }
        match dispatch() {
            Some(interaction) => {
                self.state = State::Pending { interaction, count, version };
                Press::Claimed
            }
            None => {
                self.state = State::Idle;
                Press::Unclaimed
            }
        }
    }

    /// A release at source position `at` (`None` outside the document), in
    /// `version`: the click it completes, if any. A pending click ends
    /// either way; absorbing goes on.
    pub fn release(&mut self, at: Option<usize>, version: Version) -> Option<Completed> {
        let (interaction, count, v) = match std::mem::take(&mut self.state) {
            State::Pending { interaction, count, version } => (interaction, count, version),
            // Nothing pending: what was there stays.
            other => {
                self.state = other;
                return None;
            }
        };
        let inside = at.is_some_and(|at| interaction.completes_within.contains(&at));
        (inside && version == v).then_some(Completed {
            action: interaction.action,
            absorbs: interaction.absorbs,
            count,
        })
    }

    /// The outcome of a completed click, the `count`th of its multi-click,
    /// was carried out, leaving `version`: absorb what `absorbs` says.
    pub fn performed(&mut self, absorbs: Absorb, count: u32, version: Version) {
        self.state = match absorbs {
            Absorb::Nothing => State::Idle,
            _ => State::Absorbing { absorbs, count, version },
        };
    }

    /// A key, a composition or lost focus interrupts: nothing is pending or
    /// absorbed any more.
    pub fn cancel(&mut self) {
        self.state = State::Idle;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ops::Range;

    use super::*;
    use crate::interact::{Absorb, Action, Interaction, Outcome};
    use crate::session::{SessionId, State, Version};

    struct Nothing;
    impl Action for Nothing {
        fn perform(&self, _: &State) -> Option<Outcome> {
            None
        }
    }

    fn v(revision: u64) -> Version {
        Version { session: SessionId(1), revision }
    }

    fn claim(region: Range<usize>, absorbs: Absorb) -> Option<Interaction> {
        Some(Interaction { action: Box::new(Nothing), completes_within: region, absorbs })
    }

    /// A pending click on 2..5, absorbing `absorbs`.
    fn pending(absorbs: Absorb) -> Clicks {
        let mut c = Clicks::default();
        assert_eq!(c.press(1, v(0), || claim(2..5, absorbs)), Press::Claimed);
        c
    }

    /// After a completed click of `count` whose outcome left version 1.
    fn absorbing(absorbs: Absorb, count: u32) -> Clicks {
        let mut c = Clicks::default();
        c.performed(absorbs, count, v(1));
        c
    }

    /// Whether a press of `count` at version `rev` reaches dispatch.
    fn dispatched(c: &mut Clicks, count: u32, rev: u64) -> bool {
        let called = Cell::new(false);
        c.press(count, v(rev), || {
            called.set(true);
            None
        });
        called.get()
    }

    #[test]
    fn release_inside_completes() {
        let done = pending(Absorb::Sequence).release(Some(2), v(0)).unwrap();
        assert_eq!((done.absorbs, done.count), (Absorb::Sequence, 1));
    }

    #[test]
    fn release_at_marker_end_does_not_complete() {
        assert!(pending(Absorb::Nothing).release(Some(5), v(0)).is_none());
    }

    #[test]
    fn release_outside_or_elsewhere_cancels() {
        let mut c = pending(Absorb::Nothing);
        assert!(c.release(None, v(0)).is_none());
        // Dropped: a release back on it later completes nothing.
        assert!(c.release(Some(3), v(0)).is_none());
        assert!(pending(Absorb::Nothing).release(Some(9), v(0)).is_none());
    }

    #[test]
    fn a_new_version_cancels() {
        assert!(pending(Absorb::Nothing).release(Some(3), v(1)).is_none());
    }

    #[test]
    fn cancel_drops_the_pending_click() {
        let mut c = pending(Absorb::Nothing);
        c.cancel();
        assert!(c.release(Some(3), v(0)).is_none());
    }

    #[test]
    fn a_new_press_replaces_the_pending_click() {
        let mut c = pending(Absorb::Nothing);
        assert_eq!(c.press(1, v(0), || None), Press::Unclaimed);
        assert!(c.release(Some(3), v(0)).is_none());
    }

    #[test]
    fn next_press_absorbs_one() {
        let mut c = absorbing(Absorb::NextPress, 1);
        assert!(!dispatched(&mut c, 2, 1));
        assert!(dispatched(&mut c, 3, 1));
    }

    #[test]
    fn sequence_absorbs_all() {
        let mut c = absorbing(Absorb::Sequence, 1);
        assert_eq!(c.press(2, v(1), || panic!("absorbed")), Press::Absorbed);
        assert_eq!(c.press(3, v(1), || panic!("absorbed")), Press::Absorbed);
    }

    #[test]
    fn absorbing_ends_on_anything_else() {
        // A single press, a count out of sequence, a version change.
        for (count, rev) in [(1, 1), (3, 1), (2, 2)] {
            let mut c = absorbing(Absorb::Sequence, 1);
            assert!(dispatched(&mut c, count, rev), "{count} at {rev}");
            assert!(dispatched(&mut c, count + 1, 1), "after {count} at {rev}");
        }
        // A keydown, a composition, focus lost.
        let mut c = absorbing(Absorb::Sequence, 1);
        c.cancel();
        assert!(dispatched(&mut c, 2, 1));
    }

    #[test]
    fn nothing_records_nothing() {
        let mut c = absorbing(Absorb::Nothing, 1);
        assert!(dispatched(&mut c, 2, 1));
    }

    #[test]
    fn a_release_does_not_end_absorbing() {
        let mut c = absorbing(Absorb::Sequence, 1);
        assert!(!dispatched(&mut c, 2, 1));
        assert!(c.release(Some(3), v(1)).is_none());
        assert!(!dispatched(&mut c, 3, 1));
    }
}
