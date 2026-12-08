//! Updates: found among rinee's GitHub releases, then verified, fetched
//! and installed by tauri-plugin-updater, which only this module drives.
//!
//! The app keeps one update state; every change goes to every window as
//! an `update` event, and a window that opens asks for it.

mod github;
mod release;
mod schedule;
mod setting;
mod state;
mod version;

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

use github::Feed;
use release::Release;
use state::{Notice, Offer, State, Status};
use version::{Channel, Version};

/// The public key dev releases are verified with: `src-tauri/dev.key.pub`,
/// as `tauri signer generate` writes it. Stable releases are verified with
/// the `pubkey` of the updater's configuration, and never with this one.
const DEV_PUBKEY: &str = include_str!("../../dev.key.pub").trim_ascii();

/// The label of the Check for Updates window.
pub const WINDOW: &str = "updates";

/// The event that carries the state to the windows.
const EVENT: &str = "update";

/// How long a check of a release's manifest may take.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Updates {
    inner: Mutex<Inner>,
}

/// GitHub's last answer to a feed, and its ETag.
#[derive(Default)]
struct Answered {
    etag: Option<String>,
    releases: Vec<Release>,
}

#[derive(Default)]
struct Inner {
    state: State,
    /// Counts changes, so a window can tell which of two states is newer.
    revision: u64,
    include_dev: bool,
    /// GitHub's last answer to each feed.
    answers: HashMap<Feed, Answered>,
    /// The checked update the state offers.
    update: Option<Update>,
    /// The update downloaded, where it waits for the app to exit: a
    /// running app can't be replaced there.
    #[cfg(not(target_os = "macos"))]
    installer: Option<(Update, Vec<u8>)>,
}

/// What windows show of the state.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    revision: u64,
    /// The app's `productName`.
    app_name: String,
    /// The running version.
    version: String,
    include_dev: bool,
    last_checked: Option<u64>,
    status: Status,
    /// What document windows say, if anything.
    notice: Option<Notice>,
}

impl Updates {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn view<R: Runtime>(&self, app: &AppHandle<R>) -> View {
        self.lock().view(app)
    }

    /// Changes the state with `f`, then tells every window.
    fn change<R: Runtime, T>(&self, app: &AppHandle<R>, f: impl FnOnce(&mut Inner) -> T) -> T {
        let mut result = None;
        self.change_if(app, |i| {
            result = Some(f(i));
            true
        });
        result.unwrap()
    }

    /// Changes the state with `f`, which says whether it did; then, if it
    /// did, tells every window.
    fn change_if<R: Runtime>(&self, app: &AppHandle<R>, f: impl FnOnce(&mut Inner) -> bool) -> bool {
        let view = {
            let mut inner = self.lock();
            if !f(&mut inner) {
                return false;
            }
            inner.revision += 1;
            inner.view(app)
        };
        let _ = app.emit(EVENT, view);
        true
    }
}

impl Inner {
    /// The ETag of GitHub's last answer to `feed`.
    fn etag(&self, feed: Feed) -> Option<String> {
        self.answers.get(&feed).and_then(|a| a.etag.clone())
    }

    /// Takes GitHub's answer to `feed`; returns the newest release it
    /// lists newer than `running`.
    fn answered(&mut self, feed: Feed, answer: github::Answer, running: &Version) -> Option<Release> {
        let answered = self.answers.entry(feed).or_default();
        if let github::Answer::Changed { etag, releases } = answer {
            *answered = Answered { etag, releases };
        }
        release::newest(&answered.releases, running, feed == Feed::All).cloned()
    }

    /// Offers dev versions too, or stable ones only; returns whether it
    /// started a check, as a change of setting does. Started here, so no
    /// download of a release the setting no longer offers can begin first.
    fn set_include_dev(&mut self, include: bool) -> bool {
        self.include_dev = include;
        self.state.begin_check()
    }

    /// Ends the download; returns whether it started a check: Include dev
    /// versions was turned off during it (when no check could run), and
    /// the dev version failed to download, so a stable one may be offered.
    /// Started here, so no download of the dev version can begin first.
    fn downloaded(&mut self, result: Result<(), String>) -> bool {
        self.state.downloaded(result);
        let dev = |o: &Offer| o.version.channel() == Channel::Dev;
        let excluded =
            !self.include_dev && matches!(&self.state.status, Status::Failed { offer: Some(o), .. } if dev(o));
        excluded && self.state.begin_check()
    }

    fn view<R: Runtime>(&self, app: &AppHandle<R>) -> View {
        let info = app.package_info();
        View {
            revision: self.revision,
            app_name: info.name.clone(),
            version: info.version.to_string(),
            include_dev: self.include_dev,
            last_checked: self.state.last_checked,
            status: self.state.status.clone(),
            notice: self.state.notice(),
        }
    }
}

/// Checks for updates now, then every hour on the hour.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(dir) = crate::data_dir(app) {
        app.state::<Updates>().lock().include_dev = setting::include_dev(&dir);
    }
    check(app);
    let app = app.clone();
    let hourly = move || {
        let mut last = schedule::hour(now_ms() / 1000);
        loop {
            std::thread::sleep(schedule::wait(now_ms() / 1000));
            let hour = schedule::hour(now_ms() / 1000);
            if hour != last {
                last = hour;
                check(&app);
            }
        }
    };
    // Without it, rinee checks at launch only.
    let _ = std::thread::Builder::new().name("update checks".to_owned()).spawn(hourly);
}

/// Starts a check for an update in the background, unless one runs (it
/// then runs again once done) or an update is downloading or ready.
fn check<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<Updates>().change_if(app, |i| i.state.begin_check()) {
        tauri::async_runtime::spawn(checking(app.clone()));
    }
}

/// The check `check` started, and those asked for while it ran.
async fn checking<R: Runtime>(app: AppHandle<R>) {
    let updates = app.state::<Updates>();
    loop {
        let found = find(&app).await;
        let again = updates.change(&app, |i| {
            let (offer, update) = match found {
                Ok(Some((offer, update))) => (Ok(Some(offer)), Some(update)),
                Ok(None) => (Ok(None), None),
                Err(e) => (Err(e), None),
            };
            i.update = update;
            i.state.checked(offer, now_ms());
            i.state.take_again() && i.state.begin_check()
        });
        if !again {
            break;
        }
    }
}

/// The newest release to update to, checked: its manifest verified to
/// announce the tag's version, for the platform this runs on.
async fn find<R: Runtime>(app: &AppHandle<R>) -> Result<Option<(Offer, Update)>, String> {
    let info = app.package_info();
    let running = Version::parse(&info.version.to_string())
        .ok_or_else(|| format!("{} {} cannot be updated: its version is not a release's", info.name, info.version))?;
    let updates = app.state::<Updates>();
    let (feed, etag) = {
        let inner = updates.lock();
        let feed = Feed::of(inner.include_dev);
        (feed, inner.etag(feed))
    };
    let answer = github::fetch(feed, &format!("{}/{}", info.name, info.version), etag.as_deref()).await?;
    let Some(release) = updates.lock().answered(feed, answer, &running) else { return Ok(None) };
    let update = check_release(app, &release).await?;
    Ok(Some((Offer { version: release.version.clone(), notes_url: release.notes_url() }, update)))
}

/// The update `release` makes, from its manifest, verified with its
/// channel's key; refused unless the manifest announces the tag's version,
/// so the key the tag chose is the one its files are verified with.
async fn check_release<R: Runtime>(app: &AppHandle<R>, release: &Release) -> Result<Update, String> {
    let url = release.manifest_url().parse().map_err(|e| format!("{e}"))?;
    let mut builder = app.updater_builder().endpoints(vec![url]).map_err(|e| e.to_string())?.timeout(TIMEOUT);
    if release.channel() == Channel::Dev {
        builder = builder.pubkey(DEV_PUBKEY);
    }
    let checked = builder.build().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let tag = &release.tag;
    let update = checked.ok_or_else(|| format!("Release {tag} announces a version not newer than this one"))?;
    if Version::parse(&update.version).as_ref() != Some(&release.version) {
        return Err(format!("Release {tag} announces version {}", update.version));
    }
    Ok(update)
}

/// Downloads `update`, which the plugin verifies, and makes it ready.
async fn download<R: Runtime>(app: AppHandle<R>, update: Update) {
    let updates = app.state::<Updates>();
    let (mut received, mut shown) = (0u64, None);
    let on_chunk = |chunk: usize, total: Option<u64>| {
        received += chunk as u64;
        let percent = total.filter(|&t| t > 0).map(|t| (received.min(t) * 100 / t) as u8);
        if percent != shown {
            shown = percent;
            updates.change(&app, |i| i.state.progress(percent));
        }
    };
    let result = match update.download(on_chunk, || {}).await {
        Ok(bytes) => apply(&app, update, bytes).await,
        Err(e) => Err(e.to_string()),
    };
    if updates.change(&app, |i| i.downloaded(result)) {
        checking(app.clone()).await;
    }
}

/// Installs the update now: the app runs on from what it already loaded
/// and is the new version once restarted.
#[cfg(target_os = "macos")]
async fn apply<R: Runtime>(_app: &AppHandle<R>, update: Update, bytes: Vec<u8>) -> Result<(), String> {
    // Off the main thread: the plugin may need it to ask for a password.
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(bytes));
    installed.await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

/// Keeps the update until the app exits (see `on_exit`).
#[cfg(not(target_os = "macos"))]
async fn apply<R: Runtime>(app: &AppHandle<R>, update: Update, bytes: Vec<u8>) -> Result<(), String> {
    app.state::<Updates>().lock().installer = Some((update, bytes));
    Ok(())
}

/// Applies the update as the app exits: where it waits for the exit, its
/// installer runs once the app has exited (which the plugin does now),
/// then starts the app again with `restart`; elsewhere, `restart` starts
/// the updated app.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>, restart: bool) {
    #[cfg(not(target_os = "macos"))]
    {
        let installer = app.state::<Updates>().lock().installer.take();
        if let Some((update, bytes)) = installer {
            // Returns only if it failed, with no window left to say so:
            // the app then starts again as it was, if asked to.
            let _ = update.restart_after_install(restart).install(bytes);
        }
    }
    if restart {
        app.cleanup_before_exit();
        tauri::process::restart(&app.env());
    }
}

/// Whether an update is ready, to restart to.
pub fn is_ready<R: Runtime>(app: &AppHandle<R>) -> bool {
    matches!(app.state::<Updates>().lock().state.status, Status::Ready { .. })
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The update state, for a window that opens.
#[tauri::command]
pub fn update_state<R: Runtime>(app: AppHandle<R>) -> View {
    app.state::<Updates>().view(&app)
}

/// Checks for updates (the Check for Updates window's Refresh).
#[tauri::command]
pub fn check_for_updates<R: Runtime>(app: AppHandle<R>) {
    check(&app);
}

/// Downloads the update offered, in the background.
#[tauri::command]
pub fn download_update<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let started = app.state::<Updates>().change(&app, |i| {
        let update = i.update.clone()?;
        i.state.begin_download().map(|_| update)
    });
    let update = started.ok_or_else(|| "There is no update to download".to_owned())?;
    tauri::async_runtime::spawn(download(app, update));
    Ok(())
}

/// Offers dev versions too, or stable ones only, and checks again.
#[tauri::command]
pub fn set_include_dev<R: Runtime>(app: AppHandle<R>, include: bool) {
    // Remembered for the next launch; failing that, for this run only.
    if let Ok(dir) = crate::data_dir(&app) {
        let _ = setting::save(&dir, include);
    }
    if app.state::<Updates>().change(&app, |i| i.set_include_dev(include)) {
        tauri::async_runtime::spawn(checking(app));
    }
}

/// Closes the update notice, in every window.
#[tauri::command]
pub fn dismiss_update_notice<R: Runtime>(app: AppHandle<R>) {
    app.state::<Updates>().change(&app, |i| i.state.dismiss());
}

/// Opens the Check for Updates window, or brings it forward.
pub fn show_window<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.unminimize();
        return window.set_focus().map_err(|e| e.to_string());
    }
    tauri::WebviewWindowBuilder::new(app, WINDOW, tauri::WebviewUrl::default())
        .title("Check for Updates")
        .inner_size(440.0, 190.0)
        .resizable(false)
        .minimizable(false)
        .maximizable(false)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens the notes of the release offered in the browser.
#[tauri::command]
pub fn open_release_notes<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let url = app.state::<Updates>().lock().state.offer().map(|o| o.notes_url.clone());
    let url = url.ok_or_else(|| "There is no release to show".to_owned())?;
    tauri_plugin_opener::open_url(&url, None::<&str>).map_err(|e| format!("Cannot open {url}: {e}"))
}

/// For tests: puts the update state where it would be once `version` is
/// downloaded.
#[cfg(test)]
pub fn make_ready<R: Runtime>(app: &AppHandle<R>, version: &str) {
    let offer = Offer { version: Version::parse(version).unwrap(), notes_url: String::new() };
    app.state::<Updates>().change(app, |i| {
        assert!(i.state.begin_check());
        i.state.checked(Ok(Some(offer)), now_ms());
        i.state.begin_download();
        i.state.downloaded(Ok(()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state while `version` downloads, with dev versions `included`.
    fn downloading(version: &str, included: bool) -> Inner {
        let mut inner = Inner { include_dev: included, ..Inner::default() };
        let offer = Offer { version: Version::parse(version).unwrap(), notes_url: String::new() };
        assert!(inner.state.begin_check());
        inner.state.checked(Ok(Some(offer)), 0);
        inner.state.begin_download();
        inner
    }

    fn release(tag: &str) -> Release {
        let (_, version) = version::parse_tag(tag).unwrap();
        Release { tag: tag.to_owned(), version }
    }

    fn changed(tags: &[&str]) -> github::Answer {
        github::Answer::Changed { etag: Some(tags.concat()), releases: tags.iter().map(|t| release(t)).collect() }
    }

    #[test]
    fn each_feed_keeps_its_own_answer() {
        let mut inner = Inner::default();
        let running = Version::parse("0.2.0").unwrap();
        let mut newest = |feed, answer| inner.answered(feed, answer, &running).map(|r| r.tag);
        assert_eq!(newest(Feed::Stable, changed(&["v0.3.0"])), Some("v0.3.0".to_owned()));
        // The other feed's unchanged answer is of its own last list.
        assert_eq!(newest(Feed::All, github::Answer::Unchanged), None);
        assert_eq!(newest(Feed::All, changed(&["v0.4.0-dev.1", "v0.3.0"])), Some("v0.4.0-dev.1".to_owned()));
        assert_eq!(newest(Feed::Stable, github::Answer::Unchanged), Some("v0.3.0".to_owned()));
        assert_eq!(inner.etag(Feed::Stable), Some("v0.3.0".to_owned()));
        assert_eq!(inner.etag(Feed::All), Some("v0.4.0-dev.1v0.3.0".to_owned()));
    }

    #[test]
    fn a_dev_download_failing_after_dev_versions_are_turned_off_starts_a_check() {
        let mut inner = downloading("0.3.0-dev.1", false);
        assert!(inner.downloaded(Err("lost".to_owned())));
        // At once: no Download of the dev version can come in between.
        assert_eq!(inner.state.status, Status::Checking);
        assert_eq!(inner.state.begin_download(), None);
    }

    #[test]
    fn turning_dev_versions_off_starts_a_check_at_once() {
        let mut inner = downloading("0.3.0-dev.1", true);
        inner.downloaded(Err("lost".to_owned()));
        assert!(inner.set_include_dev(false));
        // No retry of the dev version can come in between.
        assert_eq!(inner.state.status, Status::Checking);
        assert_eq!(inner.state.begin_download(), None);
        assert!(!inner.include_dev);
    }

    #[test]
    fn other_downloads_ending_ask_for_no_check() {
        assert!(!downloading("0.3.0-dev.1", true).downloaded(Err("lost".to_owned())));
        assert!(!downloading("0.3.0", false).downloaded(Err("lost".to_owned())));
        // A ready update is kept: checks stop once one is.
        let mut ready = downloading("0.3.0-dev.1", false);
        assert!(!ready.downloaded(Ok(())));
        assert!(matches!(ready.state.status, Status::Ready { .. }));
    }
}
