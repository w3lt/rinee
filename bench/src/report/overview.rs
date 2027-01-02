//! The differences at a glance: one row and one bar for each case, at the
//! top of the job summary and in the comment on the pull request.

use std::fmt::Write;

use super::markdown::{not_comparable, output_differs, percent, plus_minus, rounds, value};
use super::{
    ALLOCATED, Blocker, CaseInfo, Comparability, Header, Metric, PEAK_MEMORY, Rel, Stat, WALL_TIME, comparability, rel,
    reports, stat,
};
use crate::runner::{CaseRun, Rev, Run};

/// The cells on each side of a bar's axis: more make the table wider than
/// a comment.
const SIDE: usize = 5;

/// Keeps a number on one line with its unit or bar.
const NBSP: &str = "\u{a0}";

/// The least a full side stands for, in percent: when every difference is
/// small, the bars are too.
const LEAST_SPAN: f64 = 10.0;

/// The comment on the pull request: the overview, the cases whose output
/// differs, and why a case isn't compared. The workflow adds the link to
/// the whole report.
pub fn comment(h: &Header, infos: &[CaseInfo], run: Option<&Run>, blocker: Option<&Blocker>) -> String {
    let mut md = String::from("## Benchmarks: base vs PR\n\n");
    let _ = write!(md, "Base `{}`, PR merge commit `{}`", h.base_sha, h.merge_sha);
    if let Some(run) = run {
        let _ = write!(md, ", rounds run: {}", rounds(h, run));
    }
    md.push_str(".\n\n");
    if let Some(b) = blocker {
        let _ = writeln!(md, "Not measured: {}.\n", b.reason());
    }
    if let Some(run) = run {
        overview(&mut md, infos, run, blocker);
        output_differs(&mut md, run, blocker);
        not_comparable(&mut md, run, blocker);
    }
    md
}

/// The table of every case that is compared.
pub fn overview(md: &mut String, infos: &[CaseInfo], run: &Run, blocker: Option<&Blocker>) {
    let rows: Vec<Row> = infos
        .iter()
        .filter_map(|i| run.cases.iter().find(|c| c.id == i.id))
        .filter(|c| comparability(c, blocker) == Comparability::Compared)
        .filter_map(row)
        .collect();
    if rows.is_empty() {
        return;
    }
    let span = rows.iter().filter_map(|r| pct(r.wall)).map(f64::abs).fold(LEAST_SPAN, f64::max).ceil();
    let _ = writeln!(
        md,
        "Each bar is the PR's wall time against the base's: left of `┼` it took less time, right of it more, \
         and a full side is {span:.0}%. Spread is the wall time's range across rounds, the wider of the two \
         revisions'; a difference within it is noise.\n"
    );
    let _ = writeln!(md, "| Case | Base | Wall time Δ% | Spread | Peak memory Δ% | Allocated Δ% |");
    let _ = writeln!(md, "|---|--:|---|--:|--:|--:|");
    for r in rows {
        let bar = pct(r.wall).map_or(String::new(), |p| format!("`{}`{NBSP}", bar(p, span)));
        let _ = writeln!(
            md,
            "| `{}` | {} | {bar}{} | {} | {} | {} |",
            r.id,
            value(WALL_TIME.unit, r.base.median).replace(' ', NBSP),
            percent(r.wall),
            r.spread.map_or("n = 1".into(), |s| format!("±{s:.1}%")),
            r.peak_memory.map_or("unavailable".into(), percent),
            r.allocated.map_or("unavailable".into(), percent),
        );
    }
    md.push('\n');
}

struct Row<'a> {
    id: &'a str,
    base: Stat,
    wall: Rel,
    /// `None` with a single round.
    spread: Option<f64>,
    peak_memory: Option<Rel>,
    allocated: Option<Rel>,
}

fn row(c: &CaseRun) -> Option<Row<'_>> {
    let (base, pr) = (of(c, Rev::Base, &WALL_TIME)?, of(c, Rev::Pr, &WALL_TIME)?);
    let difference = |m: &Metric| Some(rel(of(c, Rev::Base, m)?.median, of(c, Rev::Pr, m)?.median));
    Some(Row {
        id: &c.id,
        base,
        wall: rel(base.median, pr.median),
        spread: (base.n >= 2 && pr.n >= 2).then(|| plus_minus(base).max(plus_minus(pr))),
        peak_memory: difference(&PEAK_MEMORY),
        allocated: difference(&ALLOCATED),
    })
}

fn of(c: &CaseRun, rev: Rev, m: &Metric) -> Option<Stat> {
    stat(&reports(c, rev).into_iter().filter_map(m.of).collect::<Vec<_>>())
}

fn pct(r: Rel) -> Option<f64> {
    match r {
        Rel::Pct(p) => Some(p),
        Rel::BaseZero | Rel::BothZero => None,
    }
}

/// `pct` drawn from the axis, to the left when negative.
fn bar(pct: f64, span: f64) -> String {
    let filled = ((pct.abs() / span * SIDE as f64).round() as usize).min(SIDE);
    let (full, rest, empty) = ("█".repeat(filled), "─".repeat(SIDE - filled), "─".repeat(SIDE));
    if pct < 0.0 { format!("{rest}{full}┼{empty}") } else { format!("{empty}┼{full}{rest}") }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::*;
    use crate::runner::{ChildResult, FailureKind};

    fn comment_of(c: CaseRun) -> String {
        let run = Run { cases: vec![c], rounds_run: 3, in_progress: None, stopped_for_budget: false };
        comment(&header(), &infos(), Some(&run), None)
    }

    #[test]
    fn bars_grow_from_the_axis() {
        assert_eq!(bar(0.0, 10.0), "─────┼─────");
        assert_eq!(bar(4.0, 10.0), "─────┼██───");
        assert_eq!(bar(-10.0, 10.0), "█████┼─────");
    }

    #[test]
    fn a_case_is_a_row_with_its_bar_and_spread() {
        let md = comment_of(case(oks(&[90, 100, 110]), oks(&[104, 104, 104])));
        assert!(
            md.contains("| `parse/analyze/mixed@40` | 100\u{a0}ns | `─────┼██───`\u{a0}+4.0% | ±10.0% | 0.0% | 0.0% |"),
            "{md}"
        );
        assert!(md.contains("a full side is 10%"), "{md}");
        assert!(md.contains("Base `aaaa`, PR merge commit `bbbb`, rounds run: 3 of 6."), "{md}");
    }

    #[test]
    fn the_largest_difference_fills_its_side() {
        let md = comment_of(case(oks(&[100, 100]), oks(&[150, 150])));
        assert!(md.contains("`─────┼█████`\u{a0}+50.0%"), "{md}");
        assert!(md.contains("a full side is 50%"), "{md}");
    }

    #[test]
    fn one_round_has_no_spread() {
        assert!(comment_of(case(oks(&[10]), oks(&[10]))).contains("| n = 1 |"));
    }

    #[test]
    fn unavailable_memory_is_never_zero() {
        let mut r = report(10);
        r.peak_rss = None;
        let md = comment_of(case(vec![ChildResult::Ok(r.clone())], vec![ChildResult::Ok(r)]));
        assert!(md.contains("| unavailable | 0.0% |"), "{md}");
    }

    #[test]
    fn a_case_whose_output_differs_is_listed() {
        let mut pr = report(10);
        pr.meta = vec![("pages".into(), vec![6])];
        let md = comment_of(case(oks(&[10]), vec![ChildResult::Ok(pr)]));
        assert!(md.contains("### Output differs\n\n- `parse/analyze/mixed@40`: pages 12 → 6"), "{md}");
        assert!(!comment_of(case(oks(&[10]), oks(&[10]))).contains("Output differs"));
    }

    #[test]
    fn a_case_that_is_not_comparable_has_no_bar_and_says_why() {
        let md = comment_of(case(oks(&[10]), vec![failed(FailureKind::Signal(11))]));
        assert!(!md.contains('┼'), "{md}");
        assert!(md.contains("- `parse/analyze/mixed@40`: PR: killed by signal 11 in round 1"), "{md}");
    }

    #[test]
    fn a_blocker_is_the_whole_comment() {
        let b = Blocker::PrBuildFailed("error[E0425]".into());
        let md = comment(&header(), &infos(), None, Some(&b));
        assert!(md.contains("Not measured: the suite doesn't build against the PR revision."), "{md}");
        assert!(!md.contains("E0425"), "{md}");
    }
}
