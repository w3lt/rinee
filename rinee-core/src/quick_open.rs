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
            ["/w/notes/plan.md", "/w/Report.md", "/w/reports/q4.md", "/w/draft/pre-report.rin", "/w/rpt-old.md"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        let names =
            |q: &str| -> Vec<&str> { rank(q, &paths, "/w").into_iter().map(|i| relative(&paths[i], "/w")).collect() };
        assert_eq!(names("rep"), ["Report.md", "draft/pre-report.rin", "reports/q4.md"]);
        assert_eq!(names("RPT"), ["rpt-old.md", "Report.md", "reports/q4.md", "draft/pre-report.rin"]);
        assert_eq!(names("notes plan"), ["notes/plan.md"]);
        assert_eq!(names("zzz"), Vec::<&str>::new());
        assert_eq!(rank("", &paths, "/w"), [0, 1, 2, 3, 4]);
        assert_eq!(relative("C:\\w\\a.md", "C:\\w"), "a.md");
    }
}
