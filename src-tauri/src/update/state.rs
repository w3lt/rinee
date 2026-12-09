//! The app's one update state: what every window shows of updates.

use serde::Serialize;

use super::version::Version;

/// A release to update to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub version: Version,
    /// The release's page on GitHub.
    pub notes_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Status {
    UpToDate,
    Checking,
    Available {
        offer: Offer,
    },
    /// `percent` is unknown when the size is.
    Downloading {
        offer: Offer,
        percent: Option<u8>,
    },
    /// Downloaded and verified: applied by restarting.
    Ready {
        offer: Offer,
    },
    /// A check failed, or a download (then `offer` is what to download
    /// again).
    Failed {
        error: String,
        offer: Option<Offer>,
    },
}

/// What every document window says of updates, until it is closed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Notice {
    Available { version: Version },
    Ready { version: Version },
    DownloadFailed { error: String },
}

/// The notices closed, which stay closed until the app quits.
#[derive(Debug, Default)]
struct Dismissed {
    /// The newest version whose "available" notice was closed: it shows
    /// again for a newer one only.
    available: Option<Version>,
    ready: bool,
    /// The last failed download's.
    failure: bool,
}

#[derive(Debug)]
pub struct State {
    pub status: Status,
    /// When a check last succeeded, in milliseconds since the Unix epoch.
    pub last_checked: Option<u64>,
    /// A check was asked for while one ran: it runs once that one ends.
    again: bool,
    dismissed: Dismissed,
}

impl Default for State {
    fn default() -> Self {
        State { status: Status::UpToDate, last_checked: None, again: false, dismissed: Dismissed::default() }
    }
}

impl State {
    /// Starts a check, unless one runs already (then it runs again once
    /// that one ends) or an update is downloading or ready.
    pub fn begin_check(&mut self) -> bool {
        match self.status {
            Status::Checking => {
                self.again = true;
                false
            }
            Status::Downloading { .. } | Status::Ready { .. } => false,
            Status::UpToDate | Status::Available { .. } | Status::Failed { .. } => {
                self.status = Status::Checking;
                true
            }
        }
    }

    /// Ends a check with what it found, at `now` (milliseconds since the
    /// Unix epoch).
    pub fn checked(&mut self, found: Result<Option<Offer>, String>, now: u64) {
        match found {
            Ok(offer) => {
                self.status = offer.map_or(Status::UpToDate, |offer| Status::Available { offer });
                self.last_checked = Some(now);
            }
            Err(error) => self.status = Status::Failed { error, offer: None },
        }
    }

    /// The release offered, downloading or ready, if any.
    pub fn offer(&self) -> Option<&Offer> {
        match &self.status {
            Status::Available { offer }
            | Status::Downloading { offer, .. }
            | Status::Ready { offer }
            | Status::Failed { offer: Some(offer), .. } => Some(offer),
            Status::UpToDate | Status::Checking | Status::Failed { offer: None, .. } => None,
        }
    }

    /// Starts downloading the update offered, if one is; returns it.
    pub fn begin_download(&mut self) -> Option<Offer> {
        if !matches!(self.status, Status::Available { .. } | Status::Failed { offer: Some(_), .. }) {
            return None;
        }
        let offer = self.offer()?.clone();
        self.status = Status::Downloading { offer: offer.clone(), percent: None };
        Some(offer)
    }

    /// How far the download is.
    pub fn progress(&mut self, done: Option<u8>) {
        if let Status::Downloading { percent, .. } = &mut self.status {
            *percent = done;
        }
    }

    /// Ends the download: the update is ready, or failed to download.
    pub fn downloaded(&mut self, result: Result<(), String>) {
        let Status::Downloading { offer, .. } = &self.status else { return };
        let offer = offer.clone();
        self.status = match result {
            Ok(()) => Status::Ready { offer },
            Err(error) => {
                self.dismissed.failure = false;
                Status::Failed { error, offer: Some(offer) }
            }
        };
    }

    /// The notice the windows show, if any.
    pub fn notice(&self) -> Option<Notice> {
        let dismissed = &self.dismissed;
        match &self.status {
            Status::Available { offer } if dismissed.available.as_ref().is_none_or(|v| offer.version > *v) => {
                Some(Notice::Available { version: offer.version.clone() })
            }
            Status::Ready { offer } if !dismissed.ready => Some(Notice::Ready { version: offer.version.clone() }),
            Status::Failed { error, offer: Some(_) } if !dismissed.failure => {
                Some(Notice::DownloadFailed { error: error.clone() })
            }
            _ => None,
        }
    }

    /// Closes the notice shown.
    pub fn dismiss(&mut self) {
        match self.notice() {
            Some(Notice::Available { version }) => self.dismissed.available = Some(version),
            Some(Notice::Ready { .. }) => self.dismissed.ready = true,
            Some(Notice::DownloadFailed { .. }) => self.dismissed.failure = true,
            None => {}
        }
    }

    /// Whether a check was asked for during the last one; asks only once.
    pub fn take_again(&mut self) -> bool {
        std::mem::take(&mut self.again)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::version::Version;

    pub(super) fn offer(version: &str) -> Offer {
        Offer { version: Version::parse(version).unwrap(), notes_url: format!("notes/{version}") }
    }

    #[test]
    fn a_check_finds_an_update_or_none() {
        let mut state = State::default();
        assert_eq!(state.status, Status::UpToDate);
        assert!(state.begin_check());
        assert_eq!(state.status, Status::Checking);
        state.checked(Ok(Some(offer("0.3.0"))), 10);
        assert_eq!(state.status, Status::Available { offer: offer("0.3.0") });
        assert_eq!(state.last_checked, Some(10));
        assert!(state.begin_check());
        state.checked(Ok(None), 20);
        assert_eq!((state.status.clone(), state.last_checked), (Status::UpToDate, Some(20)));
    }

    #[test]
    fn a_failed_check_says_why_and_keeps_when_it_last_succeeded() {
        let mut state = State::default();
        assert!(state.begin_check());
        state.checked(Ok(None), 10);
        assert!(state.begin_check());
        state.checked(Err("offline".to_owned()), 20);
        assert_eq!(state.status, Status::Failed { error: "offline".to_owned(), offer: None });
        assert_eq!(state.last_checked, Some(10));
        assert!(state.begin_check());
    }

    #[test]
    fn a_check_asked_for_during_one_runs_after_it() {
        let mut state = State::default();
        assert!(state.begin_check());
        assert!(!state.take_again());
        assert!(!state.begin_check());
        state.checked(Ok(None), 10);
        assert!(state.take_again());
        assert!(!state.take_again());
    }

    #[test]
    fn a_download_makes_the_update_ready() {
        let mut state = State::default();
        assert_eq!(state.begin_download(), None);
        assert!(state.begin_check());
        state.checked(Ok(Some(offer("0.3.0"))), 10);
        assert_eq!(state.begin_download(), Some(offer("0.3.0")));
        assert_eq!(state.status, Status::Downloading { offer: offer("0.3.0"), percent: None });
        assert_eq!(state.begin_download(), None);
        state.progress(Some(42));
        assert_eq!(state.status, Status::Downloading { offer: offer("0.3.0"), percent: Some(42) });
        // Checks wait for the restart now.
        assert!(!state.begin_check());
        state.downloaded(Ok(()));
        assert_eq!(state.status, Status::Ready { offer: offer("0.3.0") });
        assert!(!state.begin_check());
        assert!(!state.take_again());
        assert_eq!(state.begin_download(), None);
    }

    #[test]
    fn a_failed_download_can_be_tried_again() {
        let mut state = State::default();
        assert!(state.begin_check());
        state.checked(Ok(Some(offer("0.3.0"))), 10);
        state.begin_download();
        state.downloaded(Err("disk full".to_owned()));
        assert_eq!(state.status, Status::Failed { error: "disk full".to_owned(), offer: Some(offer("0.3.0")) });
        assert_eq!(state.begin_download(), Some(offer("0.3.0")));
        // A check after a failed download may find the same update again.
        state.downloaded(Err("disk full".to_owned()));
        assert!(state.begin_check());
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn found(state: &mut State, version: &str) {
        assert!(state.begin_check());
        state.checked(Ok(Some(offer(version))), 0);
    }

    #[test]
    fn a_dismissed_update_stays_hidden_until_a_newer_one() {
        let mut state = State::default();
        assert_eq!(state.notice(), None);
        found(&mut state, "0.3.0");
        assert_eq!(state.notice(), Some(Notice::Available { version: v("0.3.0") }));
        state.dismiss();
        assert_eq!(state.notice(), None);
        // The next hourly check finds it again: no nagging.
        found(&mut state, "0.3.0");
        assert_eq!(state.notice(), None);
        found(&mut state, "0.3.1");
        assert_eq!(state.notice(), Some(Notice::Available { version: v("0.3.1") }));
    }

    #[test]
    fn a_ready_update_and_a_failed_download_each_say_so_until_dismissed() {
        let mut state = State::default();
        found(&mut state, "0.3.0");
        state.begin_download();
        assert_eq!(state.notice(), None);
        state.downloaded(Err("disk full".to_owned()));
        assert_eq!(state.notice(), Some(Notice::DownloadFailed { error: "disk full".to_owned() }));
        state.dismiss();
        assert_eq!(state.notice(), None);
        state.begin_download();
        state.downloaded(Err("offline".to_owned()));
        assert_eq!(state.notice(), Some(Notice::DownloadFailed { error: "offline".to_owned() }));
        state.begin_download();
        state.downloaded(Ok(()));
        assert_eq!(state.notice(), Some(Notice::Ready { version: v("0.3.0") }));
        state.dismiss();
        assert_eq!(state.notice(), None);
        // A failed check says nothing: it shows in the window only.
        let mut state = State::default();
        assert!(state.begin_check());
        state.checked(Err("offline".to_owned()), 0);
        assert_eq!(state.notice(), None);
    }

    #[test]
    fn the_release_offered_is_the_one_downloading_or_ready() {
        let mut state = State::default();
        assert_eq!(state.offer(), None);
        found(&mut state, "0.3.0");
        assert_eq!(state.offer(), Some(&offer("0.3.0")));
        state.begin_download();
        assert_eq!(state.offer(), Some(&offer("0.3.0")));
        state.downloaded(Err("offline".to_owned()));
        assert_eq!(state.offer(), Some(&offer("0.3.0")));
        state.begin_download();
        state.downloaded(Ok(()));
        assert_eq!(state.offer(), Some(&offer("0.3.0")));
        let mut state = State::default();
        assert!(state.begin_check());
        assert_eq!(state.offer(), None);
        state.checked(Err("offline".to_owned()), 0);
        assert_eq!(state.offer(), None);
    }
}
