//! Find and replace over the source text.

use std::ops::Range;

use crate::buffer::{Buffer, EditKind, Selection};

/// Options for matching.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// The byte ranges of all non-overlapping matches of `query` in `text`.
pub fn find_all(text: &str, query: &str, opts: FindOptions) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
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

/// Replaces every match as one undoable edit; returns how many were replaced.
pub fn replace_all(buf: &mut Buffer, query: &str, replacement: &str, opts: FindOptions) -> usize {
    let matches = find_all(buf.text(), query, opts);
    let (Some(first), Some(last)) = (matches.first(), matches.last()) else { return 0 };
    let span = first.start..last.end;
    let mut text = String::with_capacity(span.len());
    let mut pos = span.start;
    for m in &matches {
        text.push_str(&buf.text()[pos..m.start]);
        text.push_str(replacement);
        pos = m.end;
    }
    let caret = span.start + text.len();
    buf.replace_with_selection(span, &text, Selection::caret(caret), EditKind::Other);
    buf.break_undo_group();
    matches.len()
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

fn is_word_char(c: char) -> bool {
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

    const CI: FindOptions = FindOptions { case_sensitive: false, whole_word: false };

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
        let mut buf = Buffer::new("a cat, a Cat.");
        assert_eq!(replace_all(&mut buf, "cat", "dog", CI), 2);
        assert_eq!(buf.text(), "a dog, a dog.");
        buf.undo();
        assert_eq!(buf.text(), "a cat, a Cat.");
        assert_eq!(replace_all(&mut buf, "zebra", "x", CI), 0);
        assert_eq!(buf.text(), "a cat, a Cat.");
    }
}
