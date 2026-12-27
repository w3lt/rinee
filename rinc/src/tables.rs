//! Tables' merged cells: which cells join, found once for all that draws
//! them.

use crate::ast::{Cell, CellPlace};
use crate::diagnostic::Diagnostic;

/// How a cell joins another: one of only `<` its left neighbour, one of
/// only `^` the one above.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Join {
    Left,
    Up,
}

/// Merges the cells of `rows` that say so, all as wide as the first, the
/// first `headers` of them the header. `text` is the document's. A cell
/// that can't be merged is text, and an error.
pub(crate) fn merge(rows: &mut [Vec<Cell>], headers: usize, text: &str) -> Vec<Diagnostic> {
    let columns = rows.first().map_or(0, Vec::len);
    let at = |r: usize, c: usize| r * columns + c;
    let mut errors = Vec::new();
    // Each cell's group, by the place of the cell it began with; those are
    // the only ones that aren't joined. A cell joins one before it, so the
    // group is known by then.
    let mut groups: Vec<usize> = Vec::with_capacity(rows.len() * columns);
    // Each group's last row and column, how many cells it has, and the
    // first that joined it.
    let mut sizes: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(rows.len() * columns);
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let join = match &text[cell.span.clone()] {
                "<" => Some(Join::Left),
                "^" => Some(Join::Up),
                _ => None,
            };
            let to = match join {
                Some(Join::Left) if c > 0 => Ok(Some(at(r, c - 1))),
                Some(Join::Left) => Err("no cell on its left to join"),
                Some(Join::Up) if r == 0 => Err("no cell above to join"),
                Some(Join::Up) if r == headers => Err("a header cell can't join a row's"),
                Some(Join::Up) => Ok(Some(at(r - 1, c))),
                None => Ok(None),
            };
            let to = to.unwrap_or_else(|why| {
                errors.push(Diagnostic::error(cell.span.clone(), why));
                None
            });
            let here = at(r, c);
            let group = to.map_or(here, |to| groups[to]);
            groups.push(group);
            sizes.push((r, c, 1, here));
            if group != here {
                let (last_row, last_column, count, first) = &mut sizes[group];
                *last_row = r;
                *last_column = (*last_column).max(c);
                if *count == 1 {
                    *first = here;
                }
                *count += 1;
            }
        }
    }
    // A cell joins to the right of or below its group's first, so a group
    // with as many cells as its rows and columns hold is a rectangle.
    let size = |group: usize| {
        let (last_row, last_column, count, first) = sizes[group];
        let (rows, across) = (last_row - group / columns + 1, last_column - group % columns + 1);
        (rows * across == count).then_some((across, rows)).ok_or(first)
    };
    for (r, row) in rows.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            let (here, group) = (at(r, c), groups[at(r, c)]);
            cell.place = match size(group) {
                Ok((columns, rows)) if here == group => CellPlace::Own { columns, rows },
                Ok(_) => {
                    cell.content.clear();
                    CellPlace::Joined { row: group / columns, column: group % columns }
                }
                Err(first) => {
                    if here == first {
                        errors.push(Diagnostic::error(cell.span.clone(), "these merged cells don't form a rectangle"));
                    }
                    CellPlace::ONE
                }
            };
        }
    }
    errors
}

/// Whether the merged cells of `rows`, each of `columns` cells and the
/// first `headers` of them the header, are whole rectangles inside the
/// header or the body, which don't overlap: each cell one covers says so,
/// and no other does. It looks at each cell once.
pub(crate) fn merges_hold(rows: &[&[Cell]], columns: usize, headers: usize) -> bool {
    let (mut joined, mut covered) = (0, 0);
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let CellPlace::Own { columns: across, rows: down } = cell.place else {
                joined += 1;
                continue;
            };
            let last = if r < headers { headers } else { rows.len() };
            let (Some(right), Some(foot)) = (c.checked_add(across), r.checked_add(down)) else { return false };
            if across == 0 || down == 0 || right > columns || foot > last {
                return false;
            }
            for (i, row) in rows[r..foot].iter().enumerate() {
                // Past the first cell itself.
                for cell in &row[c + usize::from(i == 0)..right] {
                    if cell.place != (CellPlace::Joined { row: r, column: c }) {
                        return false;
                    }
                    covered += 1;
                }
            }
        }
    }
    joined == covered
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid of the cells in `text`, by line, and what is wrong with it.
    fn grid(text: &str, headers: usize) -> (Vec<Vec<Cell>>, Vec<(String, String)>) {
        let mut start = 0;
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        for line in text.lines() {
            let mut row = Vec::new();
            for word in line.split(' ') {
                let span = start..start + word.len();
                start = span.end + 1;
                row.push(Cell { span, content: Vec::new(), place: CellPlace::ONE });
            }
            rows.push(row);
        }
        let errors = merge(&mut rows, headers, text);
        let errors = errors.into_iter().map(|d| (format!("{:?}", d.span), d.message)).collect();
        (rows, errors)
    }

    /// Each cell as its size, or as the place of the one it joined.
    fn places(rows: &[Vec<Cell>]) -> String {
        let place = |c: &Cell| match c.place {
            CellPlace::Own { columns, rows } => format!("{columns}x{rows}"),
            CellPlace::Joined { row, column } => format!("{row},{column}"),
        };
        rows.iter().map(|r| r.iter().map(place).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
    }

    fn holds(rows: &[Vec<Cell>], headers: usize) -> bool {
        let rows: Vec<&[Cell]> = rows.iter().map(Vec::as_slice).collect();
        merges_hold(&rows, rows[0].len(), headers)
    }

    #[test]
    fn cells_merge_across_down_and_in_rectangles() {
        let (rows, errors) = grid("a b < c <\n^ d e f g\nh i < j k\nl ^ < m n", 2);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(places(&rows), "1x2 2x1 0,1 2x1 0,3\n0,0 1x1 1x1 1x1 1x1\n1x1 2x2 2,1 1x1 1x1\n1x1 2,1 2,1 1x1 1x1");
        // The inside of a rectangle is written either way.
        assert_eq!(places(&grid("a <\n^ ^", 0).0), places(&grid("a <\n^ <", 0).0));
        assert_eq!(places(&grid("a b\n^ ^", 0).0), "1x2 1x2\n0,0 0,1");
    }

    #[test]
    fn a_cell_that_cant_merge_is_text_and_an_error_once() {
        for (text, headers, want) in [
            ("< a", 1, vec![("0..1", "no cell on its left to join")]),
            ("a ^", 1, vec![("2..3", "no cell above to join")]),
            ("a b\n^ c", 1, vec![("4..5", "a header cell can't join a row's")]),
            ("a <\n^ b", 0, vec![("2..3", "these merged cells don't form a rectangle")]),
            ("a < <\n^ ^ b", 0, vec![("2..3", "these merged cells don't form a rectangle")]),
        ] {
            let (rows, errors) = grid(text, headers);
            let errors: Vec<_> = errors.iter().map(|(s, m)| (s.as_str(), m.as_str())).collect();
            assert_eq!(errors, want, "{text}");
            assert!(rows.iter().flatten().all(|c| c.place == CellPlace::ONE), "{text}: {}", places(&rows));
            assert!(holds(&rows, headers));
        }
        // What isn't merged with it is.
        assert_eq!(places(&grid("a < b\n^ c ^", 0).0), "1x1 1x1 1x2\n1x1 1x1 0,2");
    }

    #[test]
    fn random_grids_always_hold() {
        let mut seed = 7_u64;
        let mut pick = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        let mut merged = 0;
        for _ in 0..20_000 {
            let (rows, columns) = (1 + pick(5), 1 + pick(5));
            let cell = |n: u64| ["x", "<", "^", "x"][n as usize];
            let row =
                |pick: &mut dyn FnMut(u64) -> u64| (0..columns).map(|_| cell(pick(4))).collect::<Vec<_>>().join(" ");
            let text = (0..rows).map(|_| row(&mut pick)).collect::<Vec<_>>().join("\n");
            let headers = pick(rows + 1) as usize;
            let (grid, errors) = grid(&text, headers);
            assert!(holds(&grid, headers), "{text}\n{}", places(&grid));
            merged += usize::from(errors.is_empty() && text.contains(['<', '^']));
        }
        assert!(merged > 500, "{merged}");
    }

    #[test]
    fn a_grid_whose_merges_dont_hold_is_refused() {
        let (rows, _) = grid("a < b\n^ < c\nd e f", 0);
        assert!(holds(&rows, 0));
        let own = |columns, rows| CellPlace::Own { columns, rows };
        for (r, c, place) in [
            (0, 0, own(0, 1)),
            (0, 0, own(1, 0)),
            (0, 0, own(1, 2)),
            (0, 0, own(3, 2)),
            (0, 0, own(2, 4)),
            (0, 0, own(usize::MAX, 2)),
            (0, 0, own(2, usize::MAX)),
            (0, 1, CellPlace::ONE),
            (0, 1, CellPlace::Joined { row: 0, column: 1 }),
            (2, 2, CellPlace::Joined { row: 1, column: 2 }),
            (2, 2, CellPlace::Joined { row: 9, column: 9 }),
        ] {
            let mut bad = rows.clone();
            bad[r][c].place = place;
            assert!(!holds(&bad, 0), "{r},{c}: {place:?}");
        }
        assert!(!holds(&rows, 1), "over the header's end");
    }
}
