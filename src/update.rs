//! What windows show of updates: the backend keeps the one update state
//! (see `src-tauri/src/update`) and sends every change as an `update`
//! event. The Check for Updates window is this page in the window
//! labelled `WINDOW`.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};

use crate::tauri;

/// The label of the Check for Updates window.
pub const WINDOW: &str = "updates";

/// The update state, as the backend sends it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// Counts changes: a higher one is newer.
    revision: u64,
    /// The app's name, as it calls itself.
    app_name: String,
    /// The running version.
    version: String,
    include_dev: bool,
    /// When a check last succeeded, in milliseconds since the Unix epoch.
    last_checked: Option<f64>,
    status: Status,
    /// What document windows say, if anything.
    notice: Option<NoticeKind>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum NoticeKind {
    Available { version: String },
    Ready { version: String },
    DownloadFailed { error: String },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Status {
    UpToDate,
    Checking,
    Available { offer: Offer },
    Downloading { offer: Offer, percent: Option<u8> },
    Ready { offer: Offer },
    Failed { error: String, offer: Option<Offer> },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Offer {
    version: String,
}

/// The update state, kept current: `None` until the backend answers (or
/// ever, outside the app).
pub fn state() -> RwSignal<Option<View>> {
    let state = RwSignal::new(None);
    // Whichever comes later, the answer or an event, the newer one wins.
    let take = move |view: View| {
        if state.with_untracked(|s: &Option<View>| s.as_ref().is_none_or(|s| s.revision < view.revision)) {
            state.set(Some(view));
        }
    };
    tauri::listen("update", move |payload| {
        if let Ok(view) = serde_wasm_bindgen::from_value(payload) {
            take(view);
        }
    });
    spawn_local(async move {
        if let Ok(view) = tauri::invoke("update_state", &()).await {
            take(view);
        }
    });
    state
}

/// Runs a backend command that takes no arguments.
fn run(cmd: &'static str) {
    spawn_local(async move {
        let _: Result<(), _> = tauri::invoke(cmd, &()).await;
    });
}

/// What the state is, in a line.
fn status_line(view: &View) -> String {
    let app = &view.app_name;
    match &view.status {
        Status::UpToDate => format!("{app} is up to date."),
        Status::Checking => "Checking for updates…".to_owned(),
        Status::Available { offer } => format!("{app} {} is available.", offer.version),
        Status::Downloading { offer, percent: Some(p) } => format!("Downloading {app} {}… {p}%", offer.version),
        Status::Downloading { offer, percent: None } => format!("Downloading {app} {}…", offer.version),
        Status::Ready { offer } => format!("{app} {} is ready.", offer.version),
        Status::Failed { error, .. } => error.clone(),
    }
}

/// `hh:mm` of a time in milliseconds since the Unix epoch, in local time.
fn clock(ms: f64) -> String {
    let date = js_sys::Date::new(&ms.into());
    format!("{:02}:{:02}", date.get_hours(), date.get_minutes())
}

/// The Check for Updates window.
#[component]
pub fn UpdatesWindow() -> impl IntoView {
    let state = state();
    view! {
        <main class="updates">
            {move || state.get().map(|view| {
                let checked = view.last_checked.map(|ms| format!(" · checked {}", clock(ms))).unwrap_or_default();
                // A release is offered: its notes can be read.
                let notes = matches!(
                    view.status,
                    Status::Available { .. } | Status::Downloading { .. } | Status::Ready { .. } | Status::Failed { offer: Some(_), .. }
                );
                let busy = matches!(view.status, Status::Checking | Status::Downloading { .. } | Status::Ready { .. });
                // The button for what comes next: its label and command.
                let action = match &view.status {
                    Status::Available { .. } | Status::Failed { offer: Some(_), .. } => Some(("Download", "download_update")),
                    Status::Ready { .. } => Some(("Restart to Update", "restart_to_update")),
                    _ => None,
                };
                let include_dev = view.include_dev;
                view! {
                    <p class="updates-running">{format!("{} {}{checked}", view.app_name, view.version)}</p>
                    <p class="updates-status" class:failed=matches!(view.status, Status::Failed { .. }) role="status">
                        {status_line(&view)}
                        {notes.then(|| view! {
                            " "
                            <a href="#" class="updates-notes" on:click=|ev| {
                                ev.prevent_default();
                                run("open_release_notes");
                            }>"Release notes ↗"</a>
                        })}
                    </p>
                    <label class="updates-dev">
                        <input type="checkbox" prop:checked=include_dev on:change=move |ev| {
                            #[derive(Serialize)]
                            struct Args {
                                include: bool,
                            }
                            let include = event_target_checked(&ev);
                            spawn_local(async move {
                                let _: Result<(), _> = tauri::invoke("set_include_dev", &Args { include }).await;
                            });
                        }/>
                        "Include dev versions"
                    </label>
                    <div class="updates-actions">
                        <button class="find-btn wide" disabled=busy on:click=|_| run("check_for_updates")>"Refresh"</button>
                        {action.map(|(label, cmd)| view! {
                            <button class="find-btn wide default" on:click=move |_| run(cmd)>{label}</button>
                        })}
                    </div>
                }
            })}
        </main>
    }
}

/// What a document window says of updates: that one is available or
/// ready, or failed to download. Closing it closes it in every window.
#[component]
pub fn Notice() -> impl IntoView {
    let state = state();
    move || {
        let view = state.get()?;
        let app = view.app_name;
        let (text, action) = match view.notice? {
            NoticeKind::Available { version } => {
                (format!("A new version of {app} is available ({version})"), Some(("Download", "download_update")))
            }
            NoticeKind::Ready { version } => {
                (format!("{app} {version} is ready"), Some(("Restart to Update", "restart_to_update")))
            }
            NoticeKind::DownloadFailed { error } => (error, None),
        };
        Some(view! {
            <div class="update-notice" role="status">
                <span class="update-notice-text">{text}</span>
                {action.map(|(label, cmd)| view! {
                    <button class="find-btn wide default" on:click=move |_| run(cmd)>{label}</button>
                })}
                <button class="find-btn update-notice-close" title="Close" aria-label="Close"
                    on:click=|_| run("dismiss_update_notice")>"×"</button>
            </div>
        })
    }
}
