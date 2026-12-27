//! Tables: their columns, and their rows on the page.

use super::{Font, GAP, LEADING, Layout, Style, Word, Words, inlines, line_width, wrap};
use crate::doc::{Align, Table};

impl Layout {
    pub(super) fn table(&mut self, table: &Table) {
        let columns = table.aligns.len().max(1);
        let pad = 4.0;
        let width = (self.right - self.left) / columns as f32;
        self.gap(GAP);
        let top = self.advance(pad);
        self.rule(self.left, self.right, top, 0.8);
        for (r, row) in std::iter::once(&table.header).chain(&table.rows).enumerate() {
            let style = Style::new(if r == 0 { Font::Bold } else { Font::Regular }, self.body);
            let cells: Vec<Vec<Word>> = row
                .iter()
                .map(|cell| {
                    let mut words = Words::new(&self.fonts);
                    inlines(cell, &style, &mut words);
                    words.out
                })
                .collect();
            let lines: Vec<Vec<&[Word]>> = cells.iter().map(|c| wrap(c, width - 2.0 * pad)).collect();
            let count = lines.iter().map(Vec::len).max().unwrap_or(0).max(1);
            let line_h = self.body * LEADING;
            let top = self.advance(count as f32 * line_h + pad);
            for (c, cell) in lines.iter().enumerate() {
                let align = table.aligns.get(c).copied().unwrap_or_default();
                let (x0, x1) = (self.left + c as f32 * width + pad, self.left + (c + 1) as f32 * width - pad);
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
            }
            if r == 0 {
                self.rule(self.left, self.right, self.y + pad / 2.0, 0.5);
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
