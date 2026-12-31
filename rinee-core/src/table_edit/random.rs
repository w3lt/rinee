//! Random tables with nothing wrong, for the tests.

/// The next of the numbers below `n` that `seed` gives.
pub fn below(seed: &mut u64, n: usize) -> usize {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 33) as usize % n
}

const TEXTS: [&str; 11] =
    ["", "x", "two words", "**b**", "$x$", "`a;b`", "\\;", "(a; b)", "\\$5", "é", "[l](https://e.x)"];

/// A table of one to five columns, one or two header rows and up to four
/// others, some of its cells merged, its rows spaced in several ways.
pub fn table(seed: &mut u64) -> String {
    let columns = 1 + below(seed, 5);
    let headers = 1 + below(seed, 2);
    let rows = headers + below(seed, 5);
    let mut cells: Vec<Vec<Option<&str>>> = vec![vec![None; columns]; rows];
    for (from, to) in [(0, headers), (headers, rows)] {
        for r in from..to {
            for c in 0..columns {
                if cells[r][c].is_some() {
                    continue;
                }
                // As far right as nothing is there, and down in its section.
                let free = (c..columns).take_while(|&x| cells[r][x].is_none()).count();
                let (across, down) = match below(seed, 4) {
                    0 => (1 + below(seed, free), 1 + below(seed, to - r)),
                    _ => (1, 1),
                };
                let up = below(seed, 2) == 0;
                for (i, row) in cells[r..r + down].iter_mut().enumerate() {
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
