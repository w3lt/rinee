//! Find and replace over the source text.

use std::ops::Range;

use crate::session::{Change, Edit, EditKind, Replace, Selection, State};

/// Options for matching.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// The query is a regular expression; replacements may use `$1` and
    /// `${name}` for what its groups matched.
    pub regex: bool,
}

/// The regular expression `query` stands for, with the options applied.
fn compile(query: &str, opts: FindOptions) -> Result<regex_lite::Regex, regex_lite::Error> {
    let flags = if opts.case_sensitive { "(?m)" } else { "(?mi)" };
    let body = if opts.whole_word { format!(r"\b(?:{query})\b") } else { query.to_owned() };
    regex_lite::Regex::new(&format!("{flags}{body}"))
}

/// Why `query` can't be searched for: an invalid regular expression.
pub fn query_error(query: &str, opts: FindOptions) -> Option<String> {
    if !opts.regex || query.is_empty() {
        return None;
    }
    compile(query, opts).err().map(|e| e.to_string().lines().last().unwrap_or("invalid pattern").trim().to_owned())
}

/// What replaces match `m` of `query` in `text`: `replacement`, with the
/// groups of a regular expression filled in.
pub fn expand(text: &str, m: Range<usize>, query: &str, replacement: &str, opts: FindOptions) -> String {
    let Some(caps) =
        opts.regex.then(|| compile(query, opts).ok()).flatten().and_then(|re| re.captures_at(text, m.start))
    else {
        return replacement.to_owned();
    };
    let mut out = String::new();
    caps.expand(replacement, &mut out);
    out
}

/// The byte ranges of all non-overlapping matches of `query` in `text`.
pub fn find_all(text: &str, query: &str, opts: FindOptions) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    if opts.regex {
        // Empty matches would replace between every character.
        return compile(query, opts)
            .map(|re| re.find_iter(text).filter(|m| !m.is_empty()).map(|m| m.range()).collect())
            .unwrap_or_default();
    }
    let fold = |c: char| if opts.case_sensitive { c } else { fold_case(c) };
    let needle: Vec<char> = query.chars().map(fold).collect();
    let mut pos = 0;
    while pos < text.len() {
        if let Some(end) = match_at(text, pos, &needle, fold)
            && (!opts.whole_word || is_word_boundary(text, pos) && is_word_boundary(text, end))
        {
            out.push(pos..end);
            pos = end;
            continue;
        }
        pos += text[pos..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// The index of the first match at or after `from` (wrapping around), or of
/// the last one before `from` when going backwards.
pub fn nearest(matches: &[Range<usize>], from: usize, backwards: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(if backwards {
        matches.iter().rposition(|m| m.start < from).unwrap_or(matches.len() - 1)
    } else {
        matches.iter().position(|m| m.start >= from).unwrap_or(0)
    })
}

/// Every match replaced, as one undoable change that puts the caret after
/// the last; and how many were. `None` when nothing matches.
pub fn replace_all(st: &State, query: &str, replacement: &str, opts: FindOptions) -> Option<(Edit, usize)> {
    let text = st.text();
    let matches = find_all(text, query, opts);
    let last = matches.last()?.end;
    let edits: Vec<Replace> = (matches.iter())
        .map(|m| Replace { range: m.clone(), text: expand(text, m.clone(), query, replacement, opts) })
        .collect();
    let growth: isize = edits.iter().map(|e| e.text.len() as isize - e.range.len() as isize).sum();
    let caret = Selection::caret((last as isize + growth) as usize);
    let change = Change::placing(st, edits, caret).ok()?;
    Some((Edit { change, kind: EditKind::Other }, matches.len()))
}

fn match_at(text: &str, pos: usize, needle: &[char], fold: impl Fn(char) -> char) -> Option<usize> {
    let mut chars = text[pos..].char_indices();
    for &n in needle {
        let (_, c) = chars.next()?;
        if fold(c) != n {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(i, _)| pos + i))
}

/// Simple case folding that keeps one character per character, so offsets
/// stay meaningful.
fn fold_case(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_word_boundary(text: &str, pos: usize) -> bool {
    let before = text[..pos].chars().next_back().is_some_and(is_word_char);
    let after = text[pos..].chars().next().is_some_and(is_word_char);
    before != after || !before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(text: &str) -> crate::session::Session {
        crate::session::Session::new(crate::session::SessionId(1), text.to_owned())
    }

    /// Replaces every match in `s`; how many there were.
    fn replace(s: &mut crate::session::Session, query: &str, replacement: &str, opts: FindOptions) -> usize {
        let Some((e, n)) = replace_all(&s.state(), query, replacement, opts) else { return 0 };
        s.commit(e.change, e.kind).unwrap();
        n
    }

    const CI: FindOptions = FindOptions { case_sensitive: false, whole_word: false, regex: false };
    const RE: FindOptions = FindOptions { regex: true, ..CI };

    #[test]
    fn regular_expressions() {
        assert_eq!(find_all("Fig. 3 and fig. 12", r"fig\. (\d+)", RE), vec![0..6, 11..18]);
        let cs = FindOptions { case_sensitive: true, ..RE };
        assert_eq!(find_all("Fig. 3 and fig. 12", r"fig\. \d+", cs), vec![11..18]);
        // Lines start and end where the text's do; empty matches are skipped.
        assert_eq!(find_all("# a\ntext\n# b", "^# ", RE), vec![0..2, 9..11]);
        assert!(find_all("abc", "x*", RE).is_empty());
        let ww = FindOptions { whole_word: true, ..RE };
        assert_eq!(find_all("cat concat", "c.t", ww), vec![0..3]);
        // A bad pattern finds nothing, and says why.
        assert!(find_all("a(b", "(", RE).is_empty());
        assert_eq!(query_error("(", RE).as_deref(), Some("found open group without closing ')'"));
        assert_eq!(query_error("(", CI), None);
    }

    #[test]
    fn replacements_fill_in_groups() {
        let mut s = session("See Fig. 3 and Fig. 12.");
        assert_eq!(replace(&mut s, r"Fig\. (\d+)", "@ref(fig-$1)", RE), 2);
        assert_eq!(s.state().text(), "See @ref(fig-3) and @ref(fig-12).");
        let text = "Ada Lovelace";
        let q = r"(?<first>\w+) (?<last>\w+)";
        assert_eq!(expand(text, 0..12, q, "${last}, ${first}", RE), "Lovelace, Ada");
        // Without regular expressions, `$1` is just text.
        assert_eq!(expand(text, 0..3, "Ada", "$1", CI), "$1");
    }

    #[test]
    fn finds_case_insensitively() {
        assert_eq!(find_all("Word word WORD", "word", CI), vec![0..4, 5..9, 10..14]);
        let cs = FindOptions { case_sensitive: true, ..CI };
        assert_eq!(find_all("Word word WORD", "word", cs), vec![5..9]);
    }

    #[test]
    fn finds_non_ascii_with_byte_offsets() {
        assert_eq!(find_all("Ärger ärger", "ärger", CI), vec![0..6, 7..13]);
        assert_eq!(find_all("世界 世界", "界", CI), vec![3..6, 10..13]);
        assert_eq!(find_all("a😀b", "😀B", CI), vec![1..6]);
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(find_all("aaaa", "aa", CI), vec![0..2, 2..4]);
        assert!(find_all("abc", "", CI).is_empty());
        assert!(find_all("ab", "abc", CI).is_empty());
    }

    #[test]
    fn whole_words() {
        let ww = FindOptions { whole_word: true, ..CI };
        assert_eq!(find_all("cat concat cat_x cat.", "cat", ww), vec![0..3, 17..20]);
        assert_eq!(find_all("a-b", "-", ww), vec![1..2]);
    }

    #[test]
    fn nearest_wraps() {
        let m = vec![2..3, 5..6, 9..10];
        assert_eq!(nearest(&m, 0, false), Some(0));
        assert_eq!(nearest(&m, 3, false), Some(1));
        assert_eq!(nearest(&m, 10, false), Some(0));
        assert_eq!(nearest(&m, 5, true), Some(0));
        assert_eq!(nearest(&m, 1, true), Some(2));
        assert_eq!(nearest(&[], 1, true), None);
    }

    #[test]
    fn replaces_all_in_one_undo_step() {
        let mut s = session("a cat, a Cat.");
        assert_eq!(replace(&mut s, "cat", "dog", CI), 2);
        assert_eq!(s.state().text(), "a dog, a dog.");
        assert_eq!(s.state().selection(), Selection::caret(12), "after the last");
        s.undo();
        assert_eq!(s.state().text(), "a cat, a Cat.");
        assert_eq!(replace(&mut s, "zebra", "x", CI), 0);
        assert_eq!(s.state().text(), "a cat, a Cat.");
    }
}
