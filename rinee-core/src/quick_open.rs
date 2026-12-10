//! Quick Open's matching: which documents a few typed letters mean.

/// The `paths` (under folder `root`) that `query` matches, best first, as
/// their indices. A name starting with the query beats one containing
/// it, which beats a folder's name containing it, which beats the
/// query's letters merely appearing in order; shorter paths first within
/// each. Case is ignored; an empty query keeps the given order.
pub fn rank(query: &str, paths: &[String], root: &str) -> Vec<usize> {
    let q: String = query.split_whitespace().collect::<String>().to_lowercase();
    if q.is_empty() {
        return (0..paths.len()).collect();
    }
    let mut scored: Vec<(u8, usize, String, usize)> = paths
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let rel = relative(p, root).to_lowercase();
            let name = rel.rsplit(['/', '\\']).next().unwrap_or(&rel);
            let tier = if name.starts_with(&q) {
                0
            } else if name.contains(&q) {
                1
            } else if rel.contains(&q) {
                2
            } else if in_order(&q, &rel) {
                3
            } else {
                return None;
            };
            Some((tier, rel.chars().count(), rel.clone(), i))
        })
        .collect();
    scored.sort();
    scored.into_iter().map(|(.., i)| i).collect()
}

/// Documents under folder `dir` a link being given `typed` could go to:
/// each as the link writes it (relative, `/` between folders, encoded as
/// [`address`](crate::rin::address) encodes it) and its name. None for a
/// web address.
pub fn link_suggestions(typed: &str, paths: &[String], dir: &str) -> Vec<(String, String)> {
    if typed.contains(':') {
        return Vec::new();
    }
    let query = crate::rin::local_path(typed);
    rank(&query, paths, dir)
        .into_iter()
        .take(12)
        .map(|i| {
            let rel = relative(&paths[i], dir).replace('\\', "/");
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
            (crate::rin::address(&rel), name)
        })
        .collect()
}

/// Files under folder `dir` (images, or charts' data) a path being given
/// `typed`, in its string, could name: each as the string writes it
/// (relative, `/` between folders, its quotes and backslashes escaped) and
/// its name.
pub fn quoted_suggestions(typed: &str, paths: &[String], dir: &str) -> Vec<(String, String)> {
    let query = typed.replace("\\\"", "\"").replace("\\\\", "\\");
    rank(&query, paths, dir)
        .into_iter()
        .take(12)
        .map(|i| {
            let rel = relative(&paths[i], dir).replace('\\', "/");
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
            (rinc::args::escaped(&rel), name)
        })
        .collect()
}

/// `path` as seen from folder `root`.
pub fn relative<'a>(path: &'a str, root: &str) -> &'a str {
    path.strip_prefix(root).map_or(path, |rest| rest.trim_start_matches(['/', '\\']))
}

/// Whether the letters of `q` appear in `s` in order.
fn in_order(q: &str, s: &str) -> bool {
    let mut rest = s.chars();
    q.chars().all(|c| rest.any(|x| x == c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_names_then_folders_then_scattered_letters() {
        let paths: Vec<String> =
            ["/w/notes/plan.rin", "/w/Report.rin", "/w/reports/q4.rin", "/w/draft/pre-report.rin", "/w/rpt-old.rin"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        let names =
            |q: &str| -> Vec<&str> { rank(q, &paths, "/w").into_iter().map(|i| relative(&paths[i], "/w")).collect() };
        assert_eq!(names("rep"), ["Report.rin", "draft/pre-report.rin", "reports/q4.rin"]);
        assert_eq!(names("RPT"), ["rpt-old.rin", "Report.rin", "reports/q4.rin", "draft/pre-report.rin"]);
        assert_eq!(names("notes plan"), ["notes/plan.rin"]);
        assert_eq!(names("zzz"), Vec::<&str>::new());
        assert_eq!(rank("", &paths, "/w"), [0, 1, 2, 3, 4]);
        assert_eq!(relative("C:\\w\\a.rin", "C:\\w"), "a.rin");
    }

    #[test]
    fn links_to_documents_nearby() {
        let paths = ["/d/ideas.rin", "/d/sub/old notes.rin", "/d/plan.rin"].map(str::to_owned);
        let s = |t: &str| link_suggestions(t, &paths, "/d").into_iter().map(|(l, _)| l).collect::<Vec<_>>();
        assert_eq!(s(""), ["ideas.rin", "sub/old%20notes.rin", "plan.rin"]);
        assert_eq!(s("old%20n"), ["sub/old%20notes.rin"]);
        assert_eq!(link_suggestions("pl", &paths, "/d"), [("plan.rin".to_owned(), "plan.rin".to_owned())]);
        assert!(s("https:").is_empty());
        // What an address can't hold as it is is encoded, so a name can't
        // end the address or read as another file's.
        let paths = ["/d/x)\n\n# Gotcha.rin", "/d/a%41<b>.rin"].map(str::to_owned);
        let s = |t: &str| link_suggestions(t, &paths, "/d").into_iter().map(|(l, _)| l).collect::<Vec<_>>();
        assert_eq!(s(""), ["x%29%0A%0A#%20Gotcha.rin", "a%2541%3Cb%3E.rin"]);
        assert_eq!(s("a%25"), ["a%2541%3Cb%3E.rin"]);
        assert_eq!(s("x%29"), ["x%29%0A%0A#%20Gotcha.rin"]);
    }

    #[test]
    fn quoted_suggestions_are_written_in_their_string() {
        let paths = ["/d/my pics/a (1)%.png", "/d/say \"hi\".png", "/d/b\\c.png"].map(str::to_owned);
        let s = |t: &str| quoted_suggestions(t, &paths, "/d").into_iter().map(|(l, _)| l).collect::<Vec<_>>();
        assert_eq!(s("my pics/a (1)%"), ["my pics/a (1)%.png"]);
        assert_eq!(s("say \\\"h"), ["say \\\"hi\\\".png"]);
        assert_eq!(s("b"), ["b/c.png"]);
    }
}
