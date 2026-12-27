//! The data files each window's document draws from, as last read. What
//! the window draws takes them from here, so everything drawn from a file
//! shows one version of it.
//!
//! A window's readings are numbered by its page. One is published only if
//! no higher number has arrived, and only for the page that asked: however
//! late it finishes, it never replaces a newer one, another document's or
//! another page's. No lock is held while a file is read.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rinee_core::csv::{Snapshot, Source, Unread};
use rinee_core::export::DataRequest;
use rinee_core::session::ResourceContext;

#[derive(Default)]
pub struct Snapshots {
    /// By the windows' labels: those with a page open.
    windows: Mutex<HashMap<String, Held>>,
    /// The pages opened so far, in every window.
    pages: AtomicU64,
}

/// What a window holds.
#[derive(Default)]
struct Held {
    /// The load of the window's page this is for. A page loaded again
    /// counts its requests from the start.
    page: u64,
    /// The highest number a request had.
    newest: u64,
    /// The context and generation `data` was read in.
    context: u64,
    generation: u64,
    data: Snapshot,
}

impl Snapshots {
    /// Starts afresh for `window`, whose page has loaded: the page's
    /// number, which its requests carry.
    pub fn open(&self, window: &str) -> u64 {
        let page = self.pages.fetch_add(1, Ordering::Relaxed) + 1;
        let held = Held { page, ..Held::default() };
        // Dropped with no lock held, as every snapshot let go is.
        let _old = self.windows.lock().unwrap().insert(window.to_owned(), held);
        page
    }

    /// Lets go of what `window` held: it closed, and another may take its
    /// label.
    pub fn close(&self, window: &str) {
        let _old = self.windows.lock().unwrap().remove(window);
    }

    /// Reads the files `request` names, by `open`, and holds them for
    /// `window`: each one's version, in the request's order. `None` when
    /// the request isn't its page's latest, or is no longer by the end.
    pub fn read(
        &self,
        window: &str,
        request: &DataRequest,
        open: impl Fn(&str, usize) -> Result<Vec<u8>, Unread>,
    ) -> Option<Vec<u64>> {
        let kept = self.arrived(window, request)?;
        let paths = request.paths.iter().map(String::as_str);
        let wanted = || self.is_latest(window, request);
        let read = Snapshot::read(paths, &kept, request.number, open, wanted)?;
        drop(kept);
        let versions = request.paths.iter().filter_map(|p| read.get(p)).map(|s| s.version).collect();
        self.publish(window, request, read).then_some(versions)
    }

    /// Notes that `request` came, if it is the latest of its page: what
    /// was read for the same context and generation, to read no more.
    fn arrived(&self, window: &str, request: &DataRequest) -> Option<Snapshot> {
        let mut windows = self.windows.lock().unwrap();
        let held = windows.get_mut(window).filter(|h| h.page == request.page && h.newest < request.number)?;
        held.newest = request.number;
        let same = (held.context, held.generation) == (request.context.id(), request.generation);
        Some(if same { held.data.clone() } else { Snapshot::default() })
    }

    fn is_latest(&self, window: &str, request: &DataRequest) -> bool {
        let windows = self.windows.lock().unwrap();
        windows.get(window).is_some_and(|h| (h.page, h.newest) == (request.page, request.number))
    }

    /// Holds `read` for `window`, if `request` is still its latest.
    fn publish(&self, window: &str, request: &DataRequest, read: Snapshot) -> bool {
        let mut windows = self.windows.lock().unwrap();
        let latest = windows.get_mut(window).filter(|h| (h.page, h.newest) == (request.page, request.number));
        let Some(held) = latest else { return false };
        (held.context, held.generation) = (request.context.id(), request.generation);
        let old = std::mem::replace(&mut held.data, read);
        drop(windows);
        drop(old);
        true
    }

    /// The file `path` as `window` holds it for `page`, in `context`, if
    /// it is that `version`.
    #[cfg_attr(not(test), expect(dead_code, reason = "charts are drawn from it in the next commit"))]
    pub fn get(
        &self,
        window: &str,
        page: u64,
        context: &ResourceContext,
        path: &str,
        version: u64,
    ) -> Option<Arc<Source>> {
        let windows = self.windows.lock().unwrap();
        let held = windows.get(window).filter(|h| (h.page, h.context) == (page, context.id()))?;
        held.data.get(path).filter(|s| s.version == version).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn context() -> ResourceContext {
        ResourceContext::new(Some("/docs/a.rin".to_owned()))
    }

    fn request(page: u64, number: u64, generation: u64, context: &ResourceContext, paths: &[&str]) -> DataRequest {
        let paths = paths.iter().map(|p| (*p).to_owned()).collect();
        DataRequest { page, number, generation, context: context.clone(), paths }
    }

    fn holding(cell: &str) -> impl Fn(&str, usize) -> Result<Vec<u8>, Unread> {
        move |_, _| Ok(format!("a\n{cell}\n").into_bytes())
    }

    fn never(path: &str, _: usize) -> Result<Vec<u8>, Unread> {
        panic!("{path} was read")
    }

    /// What `window` shows of `path`.
    fn cell(s: &Snapshots, window: &str, page: u64, c: &ResourceContext, path: &str, version: u64) -> Option<String> {
        let source = s.get(window, page, c, path, version)?;
        Some(source.table.as_ref().unwrap().cell(0, 0).to_owned())
    }

    #[test]
    fn only_the_latest_request_is_published_whatever_order_they_finish_in() {
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let s = Snapshots::default();
            let (page, c) = (s.open("main"), context());
            let answers = std::thread::scope(|scope| {
                // Each arrives and stops in its file until it is let go.
                let started: Vec<_> = (1..=3)
                    .map(|number| {
                        let (let_go, wait) = mpsc::channel::<()>();
                        let (arrived, arrival) = mpsc::channel::<()>();
                        let (s, c) = (&s, &c);
                        let reading = scope.spawn(move || {
                            s.read("main", &request(page, number, number, c, &["a.csv"]), |_, _| {
                                arrived.send(()).unwrap();
                                wait.recv().unwrap();
                                Ok(format!("a\n{number}\n").into_bytes())
                            })
                        });
                        arrival.recv().unwrap();
                        (let_go, Some(reading))
                    })
                    .collect();
                let mut started = started;
                let mut answers = [None, None, None];
                for i in order {
                    let (let_go, reading) = &mut started[i];
                    let_go.send(()).unwrap();
                    answers[i] = reading.take().unwrap().join().unwrap();
                }
                answers
            });
            assert_eq!(answers, [None, None, Some(vec![3])], "{order:?}");
            assert_eq!(cell(&s, "main", page, &c, "a.csv", 3).as_deref(), Some("3"));
        }
    }

    #[test]
    fn a_request_that_arrives_after_a_later_one_reads_nothing() {
        let s = Snapshots::default();
        let (page, c) = (s.open("main"), context());
        assert_eq!(s.read("main", &request(page, 2, 1, &c, &["a.csv"]), holding("new")), Some(vec![2]));
        for number in [1, 2] {
            assert_eq!(s.read("main", &request(page, number, 1, &c, &["a.csv"]), never), None);
        }
        assert_eq!(cell(&s, "main", page, &c, "a.csv", 2).as_deref(), Some("new"));
    }

    #[test]
    fn a_request_no_longer_the_latest_stops_at_its_next_file() {
        let s = Snapshots::default();
        let (page, c) = (s.open("main"), context());
        let first = s.read("main", &request(page, 1, 1, &c, &["a.csv", "b.csv"]), |path, _| {
            assert_eq!(path, "a.csv");
            // A refresh while it is read.
            assert_eq!(s.read("main", &request(page, 2, 2, &c, &["a.csv"]), holding("new")), Some(vec![2]));
            Ok(b"a\nold\n".to_vec())
        });
        assert_eq!(first, None);
        assert_eq!(cell(&s, "main", page, &c, "a.csv", 2).as_deref(), Some("new"));
    }

    #[test]
    fn a_path_added_reads_nothing_else_until_a_refresh() {
        let s = Snapshots::default();
        let (page, c) = (s.open("main"), context());
        s.read("main", &request(page, 1, 1, &c, &["a.csv"]), holding("1"));
        let b = |path: &str, _| if path == "b.csv" { Ok(b"b\n".to_vec()) } else { panic!("{path} was read") };
        assert_eq!(s.read("main", &request(page, 2, 1, &c, &["b.csv", "a.csv"]), b), Some(vec![2, 1]));
        assert_eq!(s.read("main", &request(page, 3, 2, &c, &["b.csv", "a.csv"]), holding("3")), Some(vec![3, 3]));
        assert!(s.get("main", page, &c, "a.csv", 1).is_none(), "an old version is held no more");
        // Removed, then added back, it is another version.
        s.read("main", &request(page, 4, 2, &c, &["b.csv"]), never);
        assert_eq!(s.read("main", &request(page, 5, 2, &c, &["a.csv"]), holding("5")), Some(vec![5]));
    }

    #[test]
    fn a_file_that_fails_leaves_the_others_refreshed() {
        let s = Snapshots::default();
        let (page, c) = (s.open("main"), context());
        s.read("main", &request(page, 1, 1, &c, &["a.csv", "b.csv"]), holding("1"));
        let open = |path: &str, _| if path == "a.csv" { Err(Unread::Missing) } else { Ok(b"b\n2\n".to_vec()) };
        assert_eq!(s.read("main", &request(page, 2, 2, &c, &["a.csv", "b.csv"]), open), Some(vec![2, 2]));
        assert_eq!(s.get("main", page, &c, "a.csv", 2).unwrap().table, Err(Unread::Missing));
        assert_eq!(cell(&s, "main", page, &c, "b.csv", 2).as_deref(), Some("2"));
    }

    /// The same relative path in another document, folder or window is
    /// another file.
    #[test]
    fn documents_and_windows_share_nothing() {
        let s = Snapshots::default();
        let (page, first) = (s.open("main"), context());
        s.read("main", &request(page, 1, 1, &first, &["a.csv"]), holding("first"));
        // Another document, Save As, a move: a new context, the generation
        // as it was. Until it is read, the old one shows nothing of the new.
        let second = context();
        assert!(s.get("main", page, &second, "a.csv", 1).is_none());
        assert_eq!(s.read("main", &request(page, 2, 1, &second, &["a.csv"]), holding("second")), Some(vec![2]));
        assert_eq!(cell(&s, "main", page, &second, "a.csv", 2).as_deref(), Some("second"));
        assert!(s.get("main", page, &first, "a.csv", 1).is_none());
        let missing = context();
        let gone = |_: &str, _| Err(Unread::Missing);
        s.read("main", &request(page, 3, 1, &missing, &["a.csv"]), gone);
        assert_eq!(s.get("main", page, &missing, "a.csv", 3).unwrap().table, Err(Unread::Missing));
        // Another window, its page counting from 1 as well.
        let other = s.open("doc-2");
        assert_ne!(other, page);
        assert!(s.get("doc-2", other, &missing, "a.csv", 3).is_none());
        assert_eq!(s.read("doc-2", &request(page, 9, 1, &missing, &["a.csv"]), never), None, "another's page");
    }

    #[test]
    fn a_page_loaded_again_starts_afresh() {
        let s = Snapshots::default();
        let (old, c) = (s.open("main"), context());
        s.read("main", &request(old, 5, 1, &c, &["a.csv"]), holding("old"));
        let late = s.read("main", &request(old, 6, 1, &c, &["b.csv"]), |_, _| {
            let new = s.open("main");
            assert_eq!(s.read("main", &request(new, 1, 1, &c, &["a.csv"]), holding("new")), Some(vec![1]));
            Ok(b"b\n".to_vec())
        });
        assert_eq!(late, None);
        assert_eq!(s.read("main", &request(old, 7, 1, &c, &["a.csv"]), never), None);
        assert_eq!(cell(&s, "main", old + 1, &c, "a.csv", 1).as_deref(), Some("new"));
        assert!(s.get("main", old, &c, "a.csv", 1).is_none());
        // The old page's numbers don't count for the new one.
        assert_eq!(s.read("main", &request(old + 1, 2, 2, &c, &["a.csv"]), holding("2")), Some(vec![2]));
    }

    #[test]
    fn a_window_closed_holds_nothing_whatever_comes_late() {
        let s = Snapshots::default();
        let (page, c) = (s.open("main"), context());
        let late = s.read("main", &request(page, 1, 1, &c, &["a.csv"]), |_, _| {
            s.close("main");
            Ok(b"a\n".to_vec())
        });
        assert_eq!(late, None);
        assert_eq!(s.read("main", &request(page, 2, 1, &c, &["a.csv"]), never), None);
        assert!(s.windows.lock().unwrap().is_empty());
    }

    /// Requests of two windows arriving, reading and finishing in any
    /// order, among edits, refreshes, other documents, reloads and closes.
    #[test]
    fn random_interleavings_never_mix_versions_documents_or_pages() {
        use std::collections::{HashMap, HashSet};
        const PATHS: [&str; 3] = ["a.csv", "b.csv", "c.csv"];
        #[derive(Clone)]
        struct Page {
            window: &'static str,
            page: u64,
            number: u64,
            generation: u64,
            context: ResourceContext,
            paths: Vec<&'static str>,
            /// When the generation began.
            since: u64,
        }
        struct Reading {
            window: &'static str,
            request: DataRequest,
            since: u64,
            kept: Snapshot,
            read: Option<Snapshot>,
        }
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut pick = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..3_000 {
            let s = Snapshots::default();
            let mut clock = 1_u64;
            // When each file read was last saved, and what each version held.
            let mut contents: HashMap<(u64, u64, String), String> = HashMap::new();
            let mut pages: Vec<Page> = Vec::new();
            let mut readings: Vec<Reading> = Vec::new();
            let mut closed: HashSet<u64> = HashSet::new();
            for step in 0..60 {
                clock += 1;
                let window = ["main", "doc-2"][pick(2)];
                let at = pages.iter().position(|p| p.window == window);
                let ask = |p: &mut Page, readings: &mut Vec<Reading>| {
                    p.number += 1;
                    let request = request(p.page, p.number, p.generation, &p.context, &p.paths);
                    let kept = s.arrived(p.window, &request).expect("the latest");
                    readings.push(Reading { window: p.window, request, since: p.since, kept, read: None });
                };
                match (pick(10), at) {
                    // A page loads, again or first.
                    (0, _) | (_, None) if step < 50 => {
                        if let Some(i) = at {
                            closed.insert(pages.remove(i).page);
                        }
                        let page = s.open(window);
                        let paths = PATHS[..pick(4)].to_vec();
                        pages.push(Page {
                            window,
                            page,
                            number: 0,
                            generation: 0,
                            context: context(),
                            paths,
                            since: clock,
                        });
                    }
                    (1, Some(i)) => {
                        s.close(window);
                        closed.insert(pages.remove(i).page);
                    }
                    (2, Some(i)) => {
                        (pages[i].context, pages[i].since) = (context(), clock);
                        ask(&mut pages[i], &mut readings);
                    }
                    (3, Some(i)) => {
                        pages[i].generation += 1;
                        pages[i].since = clock;
                        ask(&mut pages[i], &mut readings);
                    }
                    (4 | 5, Some(i)) => {
                        let path = PATHS[pick(3)];
                        match pages[i].paths.iter().position(|p| *p == path) {
                            Some(at) => drop(pages[i].paths.remove(at)),
                            None => pages[i].paths.push(path),
                        }
                        ask(&mut pages[i], &mut readings);
                    }
                    _ if !readings.is_empty() => {
                        let i = pick(readings.len());
                        if readings[i].read.is_none() {
                            // Each file holds the document it is in and when it was read.
                            let r = &mut readings[i];
                            let open =
                                |path: &str, _| Ok(format!("a\n{} {path} {clock}\n", r.request.context.id()).into());
                            let paths = r.request.paths.iter().map(String::as_str);
                            let wanted = || s.is_latest(r.window, &r.request);
                            r.read = Snapshot::read(paths, &r.kept, r.request.number, open, wanted);
                            if r.read.is_none() {
                                readings.remove(i);
                            }
                            continue;
                        }
                        let r = readings.remove(i);
                        let latest = pages.iter().any(|p| (p.page, p.number) == (r.request.page, r.request.number));
                        assert_eq!(s.publish(r.window, &r.request, r.read.unwrap()), latest);
                        assert!(!latest || !closed.contains(&r.request.page));
                        if !latest {
                            continue;
                        }
                        let windows = s.windows.lock().unwrap();
                        let held = &windows[r.window];
                        for path in &r.request.paths {
                            let source = held.data.get(path).expect("every file asked for");
                            let text = source.table.as_ref().unwrap().cell(0, 0).to_owned();
                            let mut parts = text.split(' ');
                            assert_eq!(parts.next().unwrap(), r.request.context.id().to_string(), "its document's");
                            assert_eq!(parts.next().unwrap(), path);
                            let read_at: u64 = parts.next().unwrap().parse().unwrap();
                            assert!(read_at >= r.since, "read before the refresh it is for");
                            let key = (r.request.page, source.version, path.clone());
                            assert_eq!(
                                contents.entry(key).or_insert_with(|| text.clone()),
                                &text,
                                "one content a version"
                            );
                        }
                    }
                    _ => {}
                }
                let windows = s.windows.lock().unwrap();
                assert_eq!(windows.len(), pages.len(), "a closed window holds nothing");
            }
        }
    }
}
