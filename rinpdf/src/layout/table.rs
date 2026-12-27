//! Tables: their columns, and their rows on the page.

use super::{Font, Fonts, GAP, LEADING, Layout, Run, Shown, Style, Word, Words, inlines, line_width, wrap};
use crate::Problem;
use crate::doc::{Align, Inline, Table};

/// The space at each side of a cell's text.
const PAD: f32 = 4.0;
/// A word breaks only in a column narrower than this many times the text's
/// size.
const LEAST: f32 = 6.0;
/// What rounding may add to a width.
const SLACK: f32 = 0.01;

/// How wide what a column holds is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Need {
    /// With its long words broken.
    floor: f32,
    /// With each word whole.
    words: f32,
    /// With each line whole.
    lines: f32,
}

impl Need {
    fn of(cell: &[Word], size: f32) -> Need {
        let mut need = Need::default();
        let mut line = 0.0;
        for (i, word) in cell.iter().enumerate() {
            // Added up as `wrap` does.
            line = if i == 0 || word.newline { word.width } else { line + word.space + word.width };
            need.lines = need.lines.max(line + SLACK);
            need.words = need.words.max(word.width + SLACK);
            let whole = word.parts.iter().flat_map(atoms).map(|a| a.width).fold(LEAST * size, f32::max);
            need.floor = need.floor.max(word.width.min(whole) + SLACK);
        }
        need
    }

    fn max(self, other: Need) -> Need {
        Need {
            floor: self.floor.max(other.floor),
            words: self.words.max(other.words),
            lines: self.lines.max(other.lines),
        }
    }
}

/// The width of each column, `width` in all: what its lines need and a
/// share of the rest; or, if that is too much, between that and what its
/// words need; or else between that and its floor. An error, what the
/// floors need, if even those don't fit.
fn widths(needs: &[Need], width: f32) -> Result<Vec<f32>, f32> {
    let sum = |of: fn(&Need) -> f32| needs.iter().map(of).sum::<f32>();
    let (floor, words, lines) = (sum(|n| n.floor), sum(|n| n.words), sum(|n| n.lines));
    if lines <= width {
        let more = (width - lines) / needs.len() as f32;
        return Ok(needs.iter().map(|n| n.lines + more).collect());
    }
    let between = |low: fn(&Need) -> f32, high: fn(&Need) -> f32, part: f32| {
        needs.iter().map(|n| low(n) + (high(n) - low(n)) * part).collect()
    };
    if words <= width {
        Ok(between(|n| n.words, |n| n.lines, (width - words) / (lines - words)))
    } else if floor <= width {
        Ok(between(|n| n.floor, |n| n.words, (width - floor) / (words - floor)))
    } else {
        Err(floor)
    }
}

/// What never breaks: what a reader sees as one character, as the font's
/// shaping has it, or a formula (`text` is empty).
struct Atom<'a> {
    text: &'a str,
    width: f32,
}

/// The atoms of `run`, in order.
fn atoms(run: &Run) -> Vec<Atom<'_>> {
    let Shown::Glyphs(shaped) = &run.shown else { return vec![Atom { text: "", width: run.width() }] };
    let mut out: Vec<Atom> = Vec::new();
    for glyph in &shaped.glyphs {
        let width = glyph.advance * run.style.size / 1000.0;
        match out.last_mut() {
            Some(last) if glyph.text.is_empty() => last.width += width,
            _ => out.push(Atom { text: &glyph.text, width }),
        }
    }
    out
}

/// `words`, those wider than `width` broken into words no wider, but for
/// one atom that is.
fn broken(fonts: &Fonts, words: Vec<Word>, width: f32) -> Vec<Word> {
    let mut out = Vec::with_capacity(words.len());
    for word in words {
        if word.width <= width {
            out.push(word);
            continue;
        }
        let mut piece = Word { parts: Vec::new(), width: 0.0, ..word };
        for run in word.parts {
            let atoms = atoms(&run);
            let mut from = 0;
            while from < atoms.len() {
                let mut used = piece.width;
                let fit = atoms[from..].iter().take_while(|a| {
                    used += a.width;
                    used <= width
                });
                let mut count = fit.count();
                // Shaped by itself, a part may be wider than it was.
                let part = loop {
                    let n = if piece.parts.is_empty() { count.max(1) } else { count };
                    let Some(part) = (n > 0).then(|| part(fonts, &run, &atoms[from..from + n])) else { break None };
                    if piece.width + part.width() <= width || n == 1 && piece.parts.is_empty() {
                        from += n;
                        break Some(part);
                    }
                    count = n - 1;
                };
                if let Some(part) = part {
                    piece.width += part.width();
                    piece.parts.push(part);
                }
                if from < atoms.len() {
                    let next = Word { parts: Vec::new(), width: 0.0, space: 0.0, newline: false };
                    out.push(std::mem::replace(&mut piece, next));
                }
            }
        }
        out.push(piece);
    }
    out
}

/// The run of `atoms`, some of `run`'s.
fn part(fonts: &Fonts, run: &Run, atoms: &[Atom]) -> Run {
    let Shown::Glyphs(whole) = &run.shown else { return run.clone() };
    let text: String = atoms.iter().map(|a| a.text).collect();
    let shown = if text == run.text { whole.clone() } else { fonts.shape(run.style.font, &text) };
    Run { text, shown: Shown::Glyphs(shown), style: run.style.clone() }
}

impl Layout {
    pub(super) fn table(&mut self, table: &Table) {
        let columns = table.aligns.len().max(1);
        let rows: Vec<Vec<Vec<Word>>> = std::iter::once(&table.header)
            .chain(&table.rows)
            .enumerate()
            .map(|(r, row)| {
                let style = Style::new(if r == 0 { Font::Bold } else { Font::Regular }, self.body);
                let words = |cell: &Vec<Inline>| {
                    let mut words = Words::new(&self.fonts);
                    inlines(cell, &style, &mut words);
                    words.out
                };
                row.iter().map(words).collect()
            })
            .collect();
        let mut needs = vec![Need::default(); columns];
        for row in &rows {
            for (need, cell) in needs.iter_mut().zip(row) {
                *need = need.max(Need::of(cell, self.body));
            }
        }
        let (width, pads) = (self.right - self.left, 2.0 * PAD * columns as f32);
        let widths = match widths(&needs, width - pads) {
            Ok(widths) => widths,
            Err(need) => {
                self.problems.push(Problem::TooWide { table: table.id, need: need + pads, room: width });
                return;
            }
        };
        self.gap(GAP);
        let top = self.advance(PAD);
        self.rule(self.left, self.right, top, 0.8);
        for (r, row) in rows.into_iter().enumerate() {
            let cells: Vec<Vec<Word>> =
                row.into_iter().zip(&widths).map(|(cell, w)| broken(&self.fonts, cell, *w)).collect();
            let lines: Vec<Vec<&[Word]>> = cells.iter().zip(&widths).map(|(c, w)| wrap(c, *w)).collect();
            let count = lines.iter().map(Vec::len).max().unwrap_or(0).max(1);
            let line_h = self.body * LEADING;
            let top = self.advance(count as f32 * line_h + PAD);
            let mut x0 = self.left + PAD;
            for (c, cell) in lines.iter().enumerate() {
                let align = table.aligns.get(c).copied().unwrap_or_default();
                let x1 = x0 + widths[c];
                for (i, line) in cell.iter().enumerate() {
                    let baseline = top - (i + 1) as f32 * line_h + self.body * 0.3;
                    let lw = line_width(line);
                    let x = match align {
                        Align::Left => x0,
                        Align::Center => (x0 + x1 - lw) / 2.0,
                        Align::Right => x1 - lw,
                    };
                    self.draw_words(line, x, baseline);
                }
                x0 = x1 + 2.0 * PAD;
            }
            if r == 0 {
                self.rule(self.left, self.right, self.y + PAD / 2.0, 0.5);
            }
        }
        self.rule(self.left, self.right, self.y, 0.8);
        if let Some(caption) = &table.caption {
            self.gap(GAP / 2.0);
            self.paragraph(caption, &Style::new(Font::Regular, self.body), Align::Center);
        }
        self.gap(GAP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Word> {
        let mut words = Words::new(&Fonts::default());
        words.text(text, &Style::new(Font::Regular, 10.0));
        words.out
    }

    fn need(floor: f32, words: f32, lines: f32) -> Need {
        Need { floor, words, lines }
    }

    #[test]
    fn columns_take_what_they_need_as_far_as_there_is_room() {
        let needs = [need(10.0, 20.0, 100.0), need(10.0, 40.0, 60.0)];
        assert_eq!(widths(&needs, 200.0), Ok(vec![120.0, 80.0]), "the rest is shared");
        assert_eq!(widths(&needs, 160.0), Ok(vec![100.0, 60.0]));
        assert_eq!(widths(&needs, 110.0), Ok(vec![60.0, 50.0]), "half way to the words");
        assert_eq!(widths(&needs, 60.0), Ok(vec![20.0, 40.0]));
        assert_eq!(widths(&needs, 40.0), Ok(vec![15.0, 25.0]), "half way to the floors");
        assert_eq!(widths(&needs, 20.0), Ok(vec![10.0, 10.0]));
        assert_eq!(widths(&needs, 19.0), Err(20.0));
    }

    #[test]
    fn a_long_word_needs_six_ems_and_a_short_one_itself() {
        let n = Need::of(&words("a cat"), 10.0);
        assert!(n.floor == n.words && n.words < n.lines, "{n:?}");
        let n = Need::of(&words(&"m".repeat(30)), 10.0);
        assert!((n.floor - 60.0).abs() < 0.1 && n.words > 200.0, "{n:?}");
        assert_eq!(Need::of(&[], 10.0), Need::default());
    }

    #[test]
    fn a_word_breaks_into_words_that_fit() {
        let fonts = Fonts::default();
        // Ligatures, accents apart and Chinese, whose font is another.
        for text in ["officefflinwafer".repeat(5), "e\u{301}".repeat(30), "ab汉字".repeat(20), "x".repeat(200)] {
            let whole: Vec<Word> = words(&text);
            let pieces = broken(&fonts, whole, 50.0);
            assert!(pieces.iter().all(|p| p.width <= 50.0 && !p.parts.is_empty()), "{text}");
            let said: String = pieces.iter().flat_map(|p| &p.parts).map(|r| r.text.as_str()).collect();
            assert_eq!(said, text);
            assert!(pieces.iter().all(|p| !p.parts[0].text.starts_with('\u{301}')));
        }
        // Too narrow for any: one at a time, never none.
        assert_eq!(broken(&fonts, words("mmm"), 1.0).len(), 3);
    }
}
