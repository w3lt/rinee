//! The drawings of a document's charts and plots, as the backend made
//! them, and which of them to show.
//!
//! What is drawn from a data file is drawn from one version of it (see
//! [`crate::csv::Snapshot`]). When a file is read again the old drawings
//! stay until every one from it is made anew, and then change together:
//! two versions of it never show side by side. A file is what one path names
//! ([`csv::name`]): one reached by a link too is another.

use std::collections::HashMap;

use rinc::Diagnostic;

use crate::csv;
use crate::tables::Cost;

/// How many drawings are kept before those of charts no longer in the
/// document (edited since) are let go.
const MOST: usize = 64;
/// How many bytes the drawings may take, the newest of each chart: one
/// past it isn't kept, and its chart shows as written.
const BUDGET: usize = 64 * 1024 * 1024;

/// What draws a chart or a plot: the bytes of its request, and by
/// [`csv::name`] the data file a chart draws from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Need {
    pub request: Vec<u8>,
    file: Option<String>,
}

impl Need {
    pub fn new(request: Vec<u8>, path: Option<&str>) -> Need {
        Need { request, file: path.map(csv::name) }
    }
}

/// What the backend made of a request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    /// `None` when there is nothing to show but the source.
    pub html: Option<String>,
    /// What is wrong with it, at places in its source.
    pub wrong: Vec<Diagnostic>,
    /// What a table takes of its document's budget.
    pub cost: Cost,
    /// A table's columns, by their names in the file.
    pub columns: Vec<String>,
}

impl Drawing {
    /// This table's drawing, its cells numbered as those of the columns
    /// `names` are.
    pub fn arranged(mut self, names: &[String]) -> Drawing {
        if self.columns == names || self.columns.is_empty() {
            return self;
        }
        let rows = self.cost.cells / self.columns.len();
        let now: Vec<Option<usize>> = self.columns.iter().map(|c| names.iter().position(|name| name == c)).collect();
        self.html = self.html.map(|html| renumbered(&html, &now));
        self.cost.cells = rows * names.len();
        self.columns = names.to_vec();
        self
    }
}

/// The table `html`, the cells of each column those of the one `now` says;
/// of none, they have no place, and are cells still where those are counted.
/// Its text has no `"` as it is.
fn renumbered(html: &str, now: &[Option<usize>]) -> String {
    const CELL: &str = " data-cell=\"";
    let mut parts = html.split(CELL);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let place = part.split_once('"').and_then(|(slot, rest)| {
            let (row, column) = slot.split_once(',')?;
            Some((row, *now.get(column.parse::<usize>().ok()?)?, rest))
        });
        match place {
            Some((row, Some(column), rest)) => out.extend([CELL, row, ",", &column.to_string(), "\"", rest]),
            Some((_, None, rest)) => out.extend([CELL, "\"", rest]),
            None => out.extend([CELL, part]),
        }
    }
    out
}

/// One request's drawings.
#[derive(Debug, Default)]
struct Entry {
    /// The data file it is drawn from, by its name.
    file: Option<String>,
    /// The version last asked for, and whether its drawing is on its way.
    version: u64,
    pending: bool,
    /// By version: the one shown, and the newest.
    made: Vec<(u64, Drawing)>,
}

impl Entry {
    fn made(&self, version: u64) -> Option<&Drawing> {
        self.made.iter().find(|(v, _)| *v == version).map(|(_, d)| d)
    }

    /// How many bytes its newest drawing takes.
    fn bytes(&self) -> usize {
        self.made.last().and_then(|(_, d)| d.html.as_ref()).map_or(0, String::len)
    }
}

/// The version of what reads no file.
const PLOT: u64 = 0;

#[derive(Debug, Default)]
pub struct Drawings {
    entries: HashMap<Vec<u8>, Entry>,
    /// The version of each data file the backend holds, by its name.
    held: HashMap<String, u64>,
    /// The version of each the document shows.
    shown: HashMap<String, u64>,
}

impl Drawings {
    /// The backend now holds these versions of the data files, by path,
    /// and no others.
    pub fn hold(&mut self, versions: impl IntoIterator<Item = (String, u64)>) {
        self.held = versions.into_iter().map(|(path, version)| (csv::name(&path), version)).collect();
    }

    /// Whether `need` was ever asked for.
    pub fn knows(&self, need: &Need) -> bool {
        self.entries.contains_key(&need.request)
    }

    /// The version to ask the backend for `need` at, unless it was asked
    /// for already, or its file hasn't been read.
    pub fn to_ask(&self, need: &Need) -> Option<u64> {
        let version = match &need.file {
            Some(file) => *self.held.get(file)?,
            None => PLOT,
        };
        self.entries.get(&need.request).is_none_or(|e| e.version != version).then_some(version)
    }

    /// Notes that `need` was asked for at `version`. `current` is what the
    /// document holds, looked at when old drawings must go.
    pub fn asked(&mut self, need: &Need, version: u64, current: &[Need]) {
        if !self.knows(need) && self.entries.len() >= MOST {
            self.let_go(current);
        }
        let entry = self.entries.entry(need.request.clone()).or_default();
        (entry.version, entry.pending) = (version, true);
        entry.file.clone_from(&need.file);
    }

    /// Shows `drawing`, of what `need` was before an edit, until that is
    /// drawn, if it isn't.
    pub fn stand_in(&mut self, need: &Need, drawing: Drawing) {
        let Some(shown) = self.version_shown(need).filter(|_| self.shown(need).is_none()) else { return };
        let entry = self.entries.entry(need.request.clone()).or_default();
        entry.file.clone_from(&need.file);
        if !entry.pending {
            // Of no version there is, so it is asked for.
            entry.version = u64::MAX;
        }
        entry.made.push((shown, drawing));
    }

    /// The columns of the table `need` draws, as they were when last drawn,
    /// of any version of its file.
    pub fn columns(&self, need: &Need) -> Option<&[String]> {
        self.entries.get(&need.request)?.made.last().map(|(_, d)| d.columns.as_slice())
    }

    /// Takes the answer to `request` at `version`; `None` if the backend no
    /// longer holds that version, and a newer one is on its way. An answer
    /// no longer waited for is dropped. [`Self::settle`] says what shows.
    pub fn answer(&mut self, request: &[u8], version: u64, drawing: Option<Drawing>, current: &[Need]) {
        if !self.entries.get(request).is_some_and(|e| e.pending && e.version == version) {
            return;
        }
        let bytes = drawing.as_ref().and_then(|d| d.html.as_ref()).map_or(0, String::len);
        if bytes > self.room(request) {
            self.let_go(current);
        }
        let fits = bytes <= self.room(request);
        let Some(entry) = self.entries.get_mut(request) else { return };
        entry.pending = false;
        if let Some(mut drawing) = drawing {
            drawing.html = drawing.html.filter(|_| fits);
            // Versions made while others of its file weren't never show.
            let shown = entry.file.as_ref().and_then(|file| self.shown.get(file));
            entry.made.retain(|(v, _)| *v != version && Some(v) == shown);
            entry.made.push((version, drawing));
        }
    }

    /// Shows a file's version once everything `current`, the document,
    /// draws from it is made: whether anything else shows now.
    pub fn settle(&mut self, current: &[Need]) -> bool {
        let mut waiting: Vec<&str> = Vec::new();
        for need in current {
            if let (Some(file), Some(entry)) = (&need.file, self.entries.get(&need.request))
                && self.held.get(file).is_some_and(|v| entry.made(*v).is_none())
            {
                waiting.push(file);
            }
        }
        let mut changed = false;
        for (file, version) in &self.held {
            if self.shown.get(file) != Some(version) && !waiting.contains(&file.as_str()) {
                self.shown.insert(file.clone(), *version);
                changed = true;
            }
        }
        if changed {
            for need in current {
                let shown = self.version_shown(need);
                if let Some(entry) = self.entries.get_mut(&need.request) {
                    let newest = entry.version;
                    entry.made.retain(|(v, _)| *v == newest || Some(*v) == shown);
                }
            }
        }
        changed
    }

    /// What to show of `need`.
    pub fn shown(&self, need: &Need) -> Option<&Drawing> {
        self.entries.get(&need.request)?.made(self.version_shown(need)?)
    }

    fn version_shown(&self, need: &Need) -> Option<u64> {
        need.file.as_ref().map_or(Some(PLOT), |file| self.shown.get(file).copied())
    }

    /// Lets go the drawings of what isn't in `current`, but for those on
    /// their way.
    fn let_go(&mut self, current: &[Need]) {
        let current: std::collections::HashSet<&[u8]> = current.iter().map(|n| n.request.as_slice()).collect();
        self.entries.retain(|request, e| e.pending || current.contains(request.as_slice()));
    }

    /// How many bytes `request`'s drawing may take beside the others'.
    fn room(&self, request: &[u8]) -> usize {
        let others = self.entries.iter().filter(|(r, _)| r.as_slice() != request);
        BUDGET.saturating_sub(others.map(|(_, e)| e.bytes()).sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_stands_in_until_its_own_is_made() {
        let (old, new) = (chart("a", "s.csv"), chart("b", "s.csv"));
        let mut d = Drawings::default();
        d.hold([("s.csv".to_owned(), 1)]);
        d.asked(&old, 1, &[]);
        d.answer(&old.request, 1, drawn("old"), &[]);
        d.settle(std::slice::from_ref(&old));
        let was = d.shown(&old).cloned().unwrap();
        d.stand_in(&new, was.clone());
        assert_eq!(d.shown(&new), Some(&was));
        assert_eq!(d.to_ask(&new), Some(1), "it is still to be made");
        d.asked(&new, 1, &[]);
        d.answer(&new.request, 1, drawn("new"), &[]);
        assert_eq!(d.shown(&new), drawn("new").as_ref());
        // Read again, it is drawn of a version that shows no more.
        d.hold([("s.csv".to_owned(), 2)]);
        d.asked(&old, 2, &[]);
        d.answer(&old.request, 2, drawn("old 2"), &[]);
        d.settle(std::slice::from_ref(&old));
        assert_eq!(d.shown(&new), None);
        d.stand_in(&new, was.clone());
        assert_eq!(d.shown(&new), Some(&was));
        assert_eq!(d.to_ask(&new), Some(2));
        d.asked(&new, 2, &[]);
        d.answer(&new.request, 2, drawn("new"), &[]);
        // One made already stays.
        d.stand_in(&new, was);
        assert_eq!(d.shown(&new), drawn("new").as_ref());
    }

    #[test]
    fn a_tables_drawing_stands_in_with_its_columns_where_they_are_now() {
        let cells = |of: [&str; 3]| {
            format!("<td{}>x</td><td{}>data-cell=&quot;1,0&quot;</td><td{}>z</td>", of[0], of[1], of[2])
        };
        let names = |of: &[&str]| of.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let was = Drawing {
            html: Some(cells([" data-cell=\"1,0\"", " data-cell=\"1,1\"", " data-cell=\"1,2\""])),
            columns: names(&["a", "b", "c"]),
            cost: Cost { cells: 6, ..Cost::default() },
            ..Drawing::default()
        };
        let moved = was.clone().arranged(&names(&["b", "c", "a"]));
        assert_eq!(moved.html, Some(cells([" data-cell=\"1,2\"", " data-cell=\"1,0\"", " data-cell=\"1,1\""])));
        assert_eq!((moved.columns, moved.cost.cells), (names(&["b", "c", "a"]), 6));
        // What a column deleted showed is no place's, but is counted still.
        let left = was.clone().arranged(&names(&["a", "c"]));
        assert_eq!(left.html, Some(cells([" data-cell=\"1,0\"", " data-cell=\"\"", " data-cell=\"1,1\""])));
        assert_eq!(left.cost.cells, 4);
        assert_eq!(was.clone().arranged(&was.columns), was);
    }

    #[test]
    fn a_tables_columns_are_known_after_its_file_is_read_again() {
        let (all, one) = (chart("all", "s.csv"), chart("one", "s.csv"));
        let of = |names: &[&str]| {
            let columns = names.iter().map(|n| (*n).to_owned()).collect();
            Some(Drawing { html: Some(String::new()), columns, ..Drawing::default() })
        };
        let mut d = Drawings::default();
        assert_eq!(d.columns(&all), None);
        hold(&mut d, &[("s.csv", 1)], std::slice::from_ref(&all));
        d.answer(&all.request, 1, of(&["a", "b"]), &[]);
        hold(&mut d, &[("s.csv", 2)], std::slice::from_ref(&one));
        d.answer(&one.request, 2, of(&["b"]), &[]);
        d.settle(std::slice::from_ref(&one));
        assert_eq!(d.shown(&all), None);
        assert_eq!(d.columns(&all), Some(&["a".to_owned(), "b".to_owned()][..]));
    }

    fn chart(name: &str, path: &str) -> Need {
        Need::new(name.as_bytes().to_vec(), Some(path))
    }

    fn drawn(svg: &str) -> Option<Drawing> {
        Some(Drawing { html: Some(svg.to_owned()), ..Drawing::default() })
    }

    /// Holds `versions` and asks for what `document` needs anew.
    fn hold(d: &mut Drawings, versions: &[(&str, u64)], document: &[Need]) {
        d.hold(versions.iter().map(|(p, v)| ((*p).to_owned(), *v)));
        ask(d, document);
    }

    fn ask(d: &mut Drawings, document: &[Need]) {
        for need in document {
            if let Some(v) = d.to_ask(need) {
                d.asked(need, v, document);
            }
        }
    }

    fn answer(d: &mut Drawings, need: &Need, version: u64, svg: &str, document: &[Need]) -> bool {
        d.answer(&need.request, version, drawn(svg), document);
        d.settle(document)
    }

    fn svg<'d>(d: &'d Drawings, need: &Need) -> Option<&'d str> {
        d.shown(need)?.html.as_deref()
    }

    #[test]
    fn whats_drawn_from_a_file_changes_together() {
        let mut d = Drawings::default();
        let doc = [chart("bars", "s.csv"), chart("points", "./s.csv"), chart("other", "t.csv")];
        ask(&mut d, &doc);
        assert!(!d.knows(&doc[0]), "its file hasn't been read");
        hold(&mut d, &[("s.csv", 1), ("t.csv", 1)], &doc);
        assert!(!answer(&mut d, &doc[0], 1, "bars 1", &doc), "the points are on their way");
        assert!(answer(&mut d, &doc[1], 1, "points 1", &doc));
        answer(&mut d, &doc[2], 1, "other 1", &doc);
        // Read again: `t.csv` is kept, and drawn from no more.
        hold(&mut d, &[("s.csv", 2), ("t.csv", 1)], &doc);
        assert_eq!(d.to_ask(&doc[2]), None);
        assert!(!answer(&mut d, &doc[1], 2, "points 2", &doc));
        assert_eq!([svg(&d, &doc[0]), svg(&d, &doc[1])], [Some("bars 1"), Some("points 1")]);
        assert!(answer(&mut d, &doc[0], 2, "bars 2", &doc));
        assert_eq!([svg(&d, &doc[0]), svg(&d, &doc[1])], [Some("bars 2"), Some("points 2")]);
        assert_eq!(svg(&d, &doc[2]), Some("other 1"));
        assert!(d.entries.values().all(|e| e.made.len() == 1), "the old ones are let go");
    }

    #[test]
    fn only_the_drawing_shown_and_the_newest_are_kept() {
        let mut d = Drawings::default();
        let doc = [chart("a", "s.csv"), chart("b", "s.csv")];
        for version in 1..=6 {
            hold(&mut d, &[("s.csv", version)], &doc);
            answer(&mut d, &doc[0], version, "a", &doc);
            if version == 2 {
                answer(&mut d, &doc[1], version, "b", &doc);
            }
        }
        let kept: Vec<u64> = d.entries[&doc[0].request].made.iter().map(|(v, _)| *v).collect();
        assert_eq!(kept, [2, 6]);
        assert!(answer(&mut d, &doc[1], 6, "b", &doc));
    }

    #[test]
    fn a_chart_taken_out_isnt_waited_for() {
        let mut d = Drawings::default();
        let doc = [chart("a", "s.csv"), chart("b", "s.csv")];
        hold(&mut d, &[("s.csv", 1)], &doc);
        assert!(!answer(&mut d, &doc[0], 1, "a", &doc));
        assert!(d.settle(&doc[..1]));
        assert_eq!(svg(&d, &doc[0]), Some("a"));
    }

    #[test]
    fn a_chart_put_back_shows_no_version_older_than_the_others() {
        let mut d = Drawings::default();
        let doc = [chart("a", "s.csv"), chart("b", "s.csv")];
        hold(&mut d, &[("s.csv", 1)], &doc);
        for need in &doc {
            answer(&mut d, need, 1, "1", &doc);
        }
        // Read again while `b` is out of the document.
        hold(&mut d, &[("s.csv", 2)], &doc[..1]);
        answer(&mut d, &doc[0], 2, "2", &doc[..1]);
        d.settle(&doc);
        assert_eq!([svg(&d, &doc[0]), svg(&d, &doc[1])], [Some("2"), None]);
        ask(&mut d, &doc);
        // Drawn at the version already shown, it shows at once.
        d.answer(&doc[1].request, 2, drawn("b 2"), &doc);
        assert_eq!(svg(&d, &doc[1]), Some("b 2"));
    }

    #[test]
    fn late_and_refused_answers_change_nothing() {
        let mut d = Drawings::default();
        let doc = [chart("a", "s.csv")];
        hold(&mut d, &[("s.csv", 1)], &doc);
        answer(&mut d, &doc[0], 1, "1", &doc);
        hold(&mut d, &[("s.csv", 2)], &doc);
        d.answer(&doc[0].request, 2, None, &doc);
        assert!(!d.settle(&doc), "version 2 is no longer held");
        hold(&mut d, &[("s.csv", 3)], &doc);
        assert!(!answer(&mut d, &doc[0], 2, "late", &doc));
        assert_eq!(svg(&d, &doc[0]), Some("1"));
        assert!(answer(&mut d, &doc[0], 3, "3", &doc));
        assert_eq!(svg(&d, &doc[0]), Some("3"));
    }

    #[test]
    fn a_plot_reads_no_file_and_is_asked_for_once() {
        let mut d = Drawings::default();
        let plot = [Need::new(b"plot".to_vec(), None)];
        ask(&mut d, &plot);
        d.answer(&plot[0].request, 0, drawn("plot"), &plot);
        assert_eq!(svg(&d, &plot[0]), Some("plot"));
        hold(&mut d, &[("s.csv", 9)], &plot);
        assert_eq!(d.to_ask(&plot[0]), None);
    }

    #[test]
    fn whats_wrong_shows_with_its_version() {
        let mut d = Drawings::default();
        let doc = [chart("a", "s.csv"), chart("b", "s.csv")];
        hold(&mut d, &[("s.csv", 1)], &doc);
        let wrong = Drawing { wrong: vec![Diagnostic::error(0..6, "no column")], ..Drawing::default() };
        d.answer(&doc[0].request, 1, Some(wrong.clone()), &doc);
        assert_eq!(d.shown(&doc[0]), None);
        answer(&mut d, &doc[1], 1, "b", &doc);
        assert_eq!(d.shown(&doc[0]), Some(&wrong));
    }

    #[test]
    fn drawings_past_the_budget_arent_kept_and_old_ones_go_first() {
        let mut d = Drawings::default();
        let large = "x".repeat(BUDGET / 2 + 1);
        let doc = [chart("a", "s.csv"), chart("b", "s.csv")];
        for version in [1, 2] {
            hold(&mut d, &[("s.csv", version)], &doc);
            answer(&mut d, &doc[0], version, &large, &doc);
            assert!(answer(&mut d, &doc[1], version, &large, &doc));
            // One already shown doesn't count against its own next version.
            assert!(svg(&d, &doc[0]).is_some() && svg(&d, &doc[1]).is_none());
        }
        // `a` was edited into `c`: its drawing makes room.
        let doc = [chart("c", "s.csv")];
        ask(&mut d, &doc);
        answer(&mut d, &doc[0], 2, &large, &doc);
        assert!(svg(&d, &doc[0]).is_some());
        assert_eq!(d.entries.len(), 1);
    }
}
