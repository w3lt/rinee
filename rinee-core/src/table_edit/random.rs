//! Random tables with nothing wrong, for the tests.

/// The next of the numbers below `n` that `seed` gives.
pub fn below(seed: &mut u64, n: usize) -> usize {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 33) as usize % n
}

const TEXTS: [&str; 11] =
    ["", "x", "two words", "**b**", "$x$", "`a;b`", "\\;", "(a; b)", "\\$5", "é", "[l](https://e.x)"];

/// Puts a cell at column `c` of the first of `rows`, sometimes over those
/// beside and below it: as far right as nothing is there, and down.
fn put(seed: &mut u64, rows: &mut [Vec<Option<&str>>], c: usize) {
    let free = rows[0][c..].iter().take_while(|cell| cell.is_none()).count();
    let (across, down) = match below(seed, 4) {
        0 => (1 + below(seed, free), 1 + below(seed, rows.len())),
        _ => (1, 1),
    };
    let up = below(seed, 2) == 0;
    for (i, row) in rows[..down].iter_mut().enumerate() {
        for (j, cell) in row[c..c + across].iter_mut().enumerate() {
            *cell = Some(match (i, j) {
                (0, 0) => TEXTS[below(seed, TEXTS.len())],
                (0, _) => "<",
                (_, 0) => "^",
                _ if up => "^",
                _ => "<",
            });
        }
    }
}

/// A table of one to five columns, one or two header rows and up to four
/// others, some of its cells merged, its rows spaced in several ways.
pub fn table(seed: &mut u64) -> String {
    let columns = 1 + below(seed, 5);
    let headers = 1 + below(seed, 2);
    let rows = headers + below(seed, 5);
    let mut cells: Vec<Vec<Option<&str>>> = vec![vec![None; columns]; rows];
    for (r, c) in (0..rows).flat_map(|r| (0..columns).map(move |c| (r, c))) {
        if cells[r][c].is_none() {
            let section = if r < headers { headers } else { rows };
            put(seed, &mut cells[r..section], c);
        }
    }
    let mut args = Vec::new();
    if below(seed, 3) == 0 {
        args.push("caption=\"Of (a), [b]\"".to_owned());
    }
    if below(seed, 2) == 0 {
        let words: Vec<&str> = (0..columns).map(|_| ["left", "center", "right"][below(seed, 3)]).collect();
        args.push(format!("align=[{}]", words.join(", ")));
    }
    let mut out = format!("@table({})\n", args.join(", "));
    for (r, row) in cells.iter().enumerate() {
        out.push_str(["", "", "\n"][below(seed, 3)]);
        out.push_str(if r < headers { "@header(" } else { "@row(" });
        let between = ["; ", "; ", ";", " ;  ", ";\n    "][below(seed, 5)];
        let texts: Vec<&str> = row.iter().map(|c| c.unwrap_or_default()).collect();
        out.push_str(&texts.join(between));
        out.push_str(")\n");
    }
    out + "@end(table)"
}
