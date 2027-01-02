//! The report as Markdown, for the job summary.

use std::fmt::Write;

use super::{
    Blocker, CaseInfo, Comparability, Header, METHODOLOGY, METRICS, Rel, Stat, Unit, calibration_note, comparability,
    failed_rounds, overview, rel, reports, rounds_text, stat,
};
use crate::proto::ChildReport;
use crate::runner::FailureKind;
use crate::runner::{CaseRun, Rev, Run};

const README: &str = "https://github.com/w3lt/rinee/blob/main/bench/README.md";

/// The whole report. `run` is `None` when nothing was measured.
pub fn markdown(h: &Header, infos: &[CaseInfo], run: Option<&Run>, blocker: Option<&Blocker>) -> String {
    let mut md = String::new();
    header(&mut md, h, run);
    if let Some(b) = blocker {
        blocked(&mut md, b);
    }
    let Some(run) = run else {
        let ids = infos.iter().map(|i| (i.id.as_str(), blocker.map_or("not run".into(), Blocker::reason)));
        list(&mut md, "Not comparable", ids);
        return md;
    };
    overview(&mut md, infos, run, blocker);
    let case = |id: &str| run.cases.iter().find(|c| c.id == id);
    let mut benches: Vec<&str> = infos.iter().map(|i| i.bench).collect();
    benches.dedup();
    for bench in benches {
        let rows: Vec<(&CaseInfo, &CaseRun)> =
            infos.iter().filter(|i| i.bench == bench).filter_map(|i| Some((i, case(&i.id)?))).collect();
        if let Some((first, _)) = rows.first() {
            table(&mut md, bench, first.kind, &rows, blocker);
        }
    }
    not_comparable(&mut md, run, blocker);
    failures(&mut md, run, h.mem_cap_mib);
    let too_few = run.cases.iter().filter_map(|c| {
        let (b, p) = (reports(c, Rev::Base).len(), reports(c, Rev::Pr).len());
        (b < 2 || p < 2).then(|| (c.id.as_str(), format!("{b} on base, {p} on PR; spread needs at least 2")))
    });
    list(&mut md, "Too few observations", too_few);
    let calibration = run.cases.iter().filter_map(|c| Some((c.id.as_str(), calibration_note(&c.calibration)?)));
    list(&mut md, "Calibration", calibration);
    md
}

fn header(md: &mut String, h: &Header, run: Option<&Run>) {
    let _ = writeln!(md, "## Benchmarks: base vs PR\n");
    let _ = writeln!(
        md,
        "Measurements only: what a difference means is for reviewers to judge. \
         Values are medians across rounds; spread is the range across rounds. \
         Peak memory includes what the process held before the execution; \
         allocations are counted on the benchmark's own thread. \
         [Method and limitations]({README})\n"
    );
    let _ = writeln!(md, "| | |\n|---|---|");
    let _ = writeln!(md, "| Base | `{}` |", h.base_sha);
    let _ = writeln!(md, "| PR (merge commit) | `{}` |", h.merge_sha);
    if h.event_base_sha != h.base_sha {
        let _ = writeln!(md, "| Base the PR event names | `{}` (the base branch has moved since) |", h.event_base_sha);
    }
    let _ = writeln!(md, "| Toolchain | {} |", h.toolchain);
    let cpu = h.cpu_model.as_deref().unwrap_or("unknown CPU");
    let _ = writeln!(md, "| Runner | {cpu}, {} logical cores |", h.cores);
    if let Some(run) = run {
        let _ = writeln!(md, "| Rounds run | {} |", rounds(h, run));
    }
    let _ = writeln!(md, "| Samples per round | {} |", h.samples);
    let _ = writeln!(md, "| Limits per process | {} s, {} MiB of address space |", h.timeout_secs, h.mem_cap_mib);
    let _ = writeln!(md, "| Methodology | version {METHODOLOGY} |");
    if !h.added_packages.is_empty() {
        let added: Vec<String> = h.added_packages.iter().map(|(n, v)| format!("{n} {v}")).collect();
        let _ = writeln!(md, "| Packages only the bench crate uses | {} |", added.join(", "));
    }
    md.push('\n');
}

/// How many rounds ran, and why not all of them.
pub fn rounds(h: &Header, run: &Run) -> String {
    let stopped = if run.stopped_for_budget { ", stopped early to stay within the time budget" } else { "" };
    let running = run
        .in_progress
        .map_or(String::new(), |r| format!("; round {r} was still running when this report was written"));
    format!("{} of {}{stopped}{running}", run.rounds_run, h.rounds_planned)
}

fn blocked(md: &mut String, b: &Blocker) {
    let _ = writeln!(md, "### Not measured\n\n{}.\n", capitalized(&b.reason()));
    fenced(md, &b.details());
}

fn table(md: &mut String, bench: &str, kind: &str, rows: &[(&CaseInfo, &CaseRun)], blocker: Option<&Blocker>) {
    let _ = writeln!(md, "### {bench} ({kind})\n");
    let _ = writeln!(md, "| Case | Metric | Base | PR | Δ | Δ% | Base spread | PR spread |");
    let _ = writeln!(md, "|---|---|---|---|---|---|---|---|");
    let mut notes = Vec::new();
    for (info, c) in rows {
        let compared = comparability(c, blocker) == Comparability::Compared;
        let (base, pr) = (reports(c, Rev::Base), reports(c, Rev::Pr));
        let label = format!("`{}@{}` {}, k = {}", info.workload, info.scale, info.types.join(", "), c.calibration.k());
        for (i, m) in METRICS.iter().enumerate() {
            let (b, p) = (metric(&base, m.of), metric(&pr, m.of));
            let (d, r) = match (compared, b, p) {
                (true, Some(Some(b)), Some(Some(p))) => {
                    (delta(m.unit, p.median - b.median), percent(rel(b.median, p.median)))
                }
                _ => ("—".into(), "—".into()),
            };
            let case = if i == 0 { label.as_str() } else { "" };
            let _ = writeln!(
                md,
                "| {case} | {} | {} | {} | {d} | {r} | {} | {} |",
                m.name,
                median(m.unit, b),
                median(m.unit, p),
                spread(m.unit, b),
                spread(m.unit, p)
            );
        }
        notes.push(note(info, c, &base, &pr));
    }
    md.push('\n');
    for n in notes {
        let _ = writeln!(md, "- {n}");
    }
    md.push('\n');
}

/// `None`: no observation. `Some(None)`: observations, but the metric
/// couldn't be read.
fn metric(reports: &[&ChildReport], of: fn(&ChildReport) -> Option<f64>) -> Option<Option<Stat>> {
    if reports.is_empty() {
        return None;
    }
    let values: Vec<f64> = reports.iter().filter_map(|r| of(r)).collect();
    Some(stat(&values))
}

fn median(unit: Unit, s: Option<Option<Stat>>) -> String {
    match s {
        None => "—".into(),
        Some(None) => "unavailable".into(),
        Some(Some(s)) => value(unit, s.median),
    }
}

fn spread(unit: Unit, s: Option<Option<Stat>>) -> String {
    match s {
        Some(Some(s)) if s.n >= 2 => {
            let range = format!("{} – {}", value(unit, s.min), value(unit, s.max));
            if s.median == 0.0 { range } else { format!("{range} (±{:.1}%)", plus_minus(s)) }
        }
        Some(Some(_)) => "n = 1".into(),
        _ => "—".into(),
    }
}

/// Half the range, in percent of the median.
pub fn plus_minus(s: Stat) -> f64 {
    (s.max - s.min) / 2.0 / s.median * 100.0
}

/// Outcome, observations, and the output metadata where it differs.
fn note(info: &CaseInfo, c: &CaseRun, base: &[&ChildReport], pr: &[&ChildReport]) -> String {
    let outcome = |side: &[&ChildReport]| side.first().map_or("—", |r| r.outcome.label());
    let mut note = format!(
        "`{}@{}`: outcome {} on base, {} on PR; observations {}/{} base, {}/{} PR",
        info.workload,
        info.scale,
        outcome(base),
        outcome(pr),
        base.len(),
        c.results(Rev::Base).len(),
        pr.len(),
        c.results(Rev::Pr).len()
    );
    let output: Vec<String> = output(base, pr)
        .into_iter()
        .map(|(f, b, p)| if b == p { format!("{f} {b}") } else { format!("{f} {b} → {p}") })
        .collect();
    if !output.is_empty() {
        let _ = write!(note, "; output: {}", output.join(", "));
    }
    note
}

/// Each field of the output's metadata, with its values on base and on PR.
fn output(base: &[&ChildReport], pr: &[&ChildReport]) -> Vec<(String, String, String)> {
    let (bm, pm) = (meta(base), meta(pr));
    let mut fields: Vec<&str> = Vec::new();
    for (f, _) in bm.iter().chain(&pm) {
        if !fields.contains(&f.as_str()) {
            fields.push(f);
        }
    }
    let values = |m: &[(String, Vec<u64>)], f: &str| {
        m.iter().find(|(g, _)| g == f).map_or("—".into(), |(_, v)| {
            let mut v = v.clone();
            v.sort_unstable();
            v.iter().map(u64::to_string).collect::<Vec<_>>().join("/")
        })
    };
    fields.iter().map(|f| (f.to_string(), values(&bm, f), values(&pm, f))).collect()
}

/// The compared cases whose output differs, and how.
pub fn output_differs(md: &mut String, run: &Run, blocker: Option<&Blocker>) {
    let compared = run.cases.iter().filter(|c| comparability(c, blocker) == Comparability::Compared);
    let cases = compared.filter_map(|c| {
        let differ: Vec<String> = output(&reports(c, Rev::Base), &reports(c, Rev::Pr))
            .into_iter()
            .filter(|(_, b, p)| b != p)
            .map(|(f, b, p)| format!("{f} {b} → {p}"))
            .collect();
        (!differ.is_empty()).then(|| (c.id.as_str(), differ.join(", ")))
    });
    list(md, "Output differs", cases);
}

/// Each metadata field's distinct values across reports.
fn meta(reports: &[&ChildReport]) -> Vec<(String, Vec<u64>)> {
    let mut all: Vec<(String, Vec<u64>)> = Vec::new();
    for (field, values) in reports.iter().flat_map(|r| &r.meta) {
        let entry = match all.iter().position(|(f, _)| f == field) {
            Some(i) => &mut all[i].1,
            None => {
                all.push((field.clone(), Vec::new()));
                &mut all.last_mut().expect("just pushed").1
            }
        };
        for v in values {
            if !entry.contains(v) {
                entry.push(*v);
            }
        }
    }
    all
}

/// Each distinct failure of each case and revision, once, with its rounds
/// and the last stderr it left.
fn failures(md: &mut String, run: &Run, mem_cap_mib: u64) {
    let mut any = false;
    for c in &run.cases {
        for rev in [Rev::Base, Rev::Pr] {
            for (f, rounds) in failed_rounds(c, rev) {
                if !any {
                    let _ = writeln!(md, "### Failures\n");
                    any = true;
                }
                let cap = if matches!(f.kind, FailureKind::AllocFailure { .. }) {
                    format!(", under the {mem_cap_mib} MiB address-space cap")
                } else {
                    String::new()
                };
                let _ =
                    writeln!(md, "- `{}`, {}, {}: {}{cap}", c.id, rev.label(), rounds_text(&rounds), f.kind.label());
                if !f.stderr_tail.is_empty() {
                    fenced(md, &f.stderr_tail);
                }
            }
        }
    }
    if any {
        md.push('\n');
    }
}

/// The cases that aren't compared, and why.
pub fn not_comparable(md: &mut String, run: &Run, blocker: Option<&Blocker>) {
    let cases = run.cases.iter().filter_map(|c| match comparability(c, blocker) {
        Comparability::NotComparable(why) => Some((c.id.as_str(), why)),
        Comparability::Compared => None,
    });
    list(md, "Not comparable", cases);
}

fn list<'a>(md: &mut String, title: &str, items: impl Iterator<Item = (&'a str, String)>) {
    let items: Vec<(&str, String)> = items.collect();
    if items.is_empty() {
        return;
    }
    let _ = writeln!(md, "### {title}\n");
    for (id, text) in items {
        let _ = writeln!(md, "- `{id}`: {text}");
    }
    md.push('\n');
}

/// `text` in a fence no line of it can close.
fn fenced(md: &mut String, text: &str) {
    // Markdown closes a fence on a line of backticks indented up to three
    // spaces; any indentation is counted, to be safe.
    let longest = text.lines().map(|l| l.trim_start().chars().take_while(|&c| c == '`').count()).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let _ = writeln!(md, "  {fence}text");
    for line in text.lines() {
        let _ = writeln!(md, "  {line}");
    }
    let _ = writeln!(md, "  {fence}");
}

fn capitalized(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

pub fn value(unit: Unit, v: f64) -> String {
    match unit {
        Unit::Nanos => scaled(v, 1000.0, &["ns", "µs", "ms", "s"]),
        Unit::Bytes => scaled(v, 1024.0, &["B", "KiB", "MiB", "GiB"]),
        Unit::Count if v.fract() == 0.0 => format!("{v:.0}"),
        Unit::Count => format!("{v:.1}"),
        Unit::Percent => format!("{v:.1}%"),
    }
}

/// `v` in the largest unit it reaches; whole numbers in the smallest.
fn scaled(v: f64, step: f64, units: &[&str]) -> String {
    let mut v = v;
    let mut i = 0;
    while v.abs() >= step && i + 1 < units.len() {
        v /= step;
        i += 1;
    }
    if i == 0 { format!("{v:.0} {}", units[0]) } else { format!("{v:.2} {}", units[i]) }
}

/// The PR's value minus the base's. A difference of percentages is in
/// percentage points, not to be confused with the relative Δ%.
pub fn delta(unit: Unit, d: f64) -> String {
    match unit {
        Unit::Percent => signed(d, format!("{:.1} pp", d.abs())),
        _ => signed(d, value(unit, d.abs())),
    }
}

pub fn percent(r: Rel) -> String {
    match r {
        Rel::Pct(p) => signed(p, format!("{:.1}%", p.abs())),
        Rel::BaseZero => "n/a (base 0)".into(),
        Rel::BothZero => "0".into(),
    }
}

/// `magnitude` with the sign of `d`, unless it shows as zero.
fn signed(d: f64, magnitude: String) -> String {
    let shows_zero = magnitude.chars().filter(char::is_ascii_digit).all(|c| c == '0');
    if shows_zero || d == 0.0 {
        magnitude
    } else if d > 0.0 {
        format!("+{magnitude}")
    } else {
        format!("−{magnitude}")
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::header;
    use super::super::fixtures::*;
    use super::*;
    use crate::runner::{Calibration, ChildResult, Failure, FailureKind};

    fn md_of(c: CaseRun, rounds_run: u32) -> String {
        let run = Run { cases: vec![c], rounds_run, in_progress: None, stopped_for_budget: false };
        markdown(&header(), &infos(), Some(&run), None)
    }

    #[test]
    fn compared_cases_show_both_sides_and_the_difference() {
        let md = md_of(case(oks(&[10, 10, 10]), oks(&[11, 11, 11])), 3);
        assert!(
            md.contains("| `mixed@40` typical, k = 2 | wall time / execution | 10 ns | 11 ns | +1 ns | +10.0% |"),
            "{md}"
        );
        assert!(md.contains("3/3"));
    }

    #[test]
    fn spread_is_the_range_across_rounds() {
        let md = md_of(case(oks(&[90, 100, 110]), oks(&[100, 100, 100])), 3);
        assert!(md.contains("90 ns – 110 ns (±10.0%)"), "{md}");
    }

    #[test]
    fn a_zero_baseline_has_no_ratio() {
        let mut base = report(10);
        base.alloc = crate::alloc::Counts::default();
        let md = md_of(case(vec![ChildResult::Ok(base)], oks(&[10])), 1);
        assert!(md.contains("n/a (base 0)"), "{md}");
    }

    #[test]
    fn unavailable_readings_are_never_zero() {
        let mut r = report(10);
        r.peak_rss = None;
        let md = md_of(case(vec![ChildResult::Ok(r.clone())], vec![ChildResult::Ok(r)]), 1);
        assert!(md.contains("| peak memory | unavailable | unavailable |"), "{md}");
    }

    #[test]
    fn a_metadata_difference_is_a_note() {
        let mut pr = report(10);
        pr.meta = vec![("pages".into(), vec![11])];
        let md = md_of(case(oks(&[10]), vec![ChildResult::Ok(pr)]), 1);
        assert!(md.contains("pages 12 → 11"), "{md}");
    }

    #[test]
    fn each_output_field_is_listed_once() {
        let mut r = report(10);
        r.meta.push(("bytes".into(), vec![5]));
        let md = md_of(case(vec![ChildResult::Ok(r.clone())], vec![ChildResult::Ok(r)]), 1);
        assert_eq!(md.matches("pages 12").count(), 1, "{md}");
    }

    #[test]
    fn not_comparable_cases_keep_their_numbers_and_say_why() {
        let mut base = oks(&[10, 10]);
        base.insert(1, failed(FailureKind::Signal(11)));
        let md = md_of(case(base, oks(&[10, 10, 10])), 3);
        assert!(md.contains("| 10 ns | 10 ns | — | — |"), "{md}");
        assert!(md.contains("2/3"));
        assert!(md.contains("base: killed by signal 11 in round 2"));
        assert!(md.contains("it went wrong"));
    }

    #[test]
    fn budget_and_too_few_observations_are_stated() {
        let run = Run {
            cases: vec![case(oks(&[10]), oks(&[10]))],
            rounds_run: 1,
            in_progress: None,
            stopped_for_budget: true,
        };
        let md = markdown(&header(), &infos(), Some(&run), None);
        assert!(md.contains("1 of 6, stopped early to stay within the time budget"), "{md}");
        assert!(md.contains("Too few observations"));
    }

    #[test]
    fn calibration_fallbacks_are_stated() {
        let mut c = case(oks(&[10]), oks(&[10]));
        let f = Failure { kind: FailureKind::Timeout, stderr_tail: String::new() };
        c.calibration = Calibration::PrFallback(2, f);
        assert!(md_of(c, 1).contains("calibrated on the PR build"));
    }

    #[test]
    fn a_blocker_reports_every_case_without_measuring() {
        let b = Blocker::PrBuildFailed("error[E0425]: cannot find function `analyze`".into());
        let md = markdown(&header(), &infos(), None, Some(&b));
        assert!(md.contains("error[E0425]"), "{md}");
        assert!(md.contains("`parse/analyze/mixed@40`: the suite doesn't build against the PR revision"));
    }

    #[test]
    fn a_lagging_event_base_is_noted() {
        let mut h = header();
        h.event_base_sha = "cccc".into();
        assert!(markdown(&h, &infos(), None, None).contains("`cccc`"));
    }

    #[test]
    fn there_are_no_verdicts() {
        let md = md_of(case(oks(&[10, 50]), oks(&[90, 20])), 2).to_lowercase();
        for word in ["regression", "improvement", "significant", "score", "better", "worse", "🔴", "🟢", "✅", "❌"]
        {
            assert!(!md.contains(word), "{word}");
        }
    }

    #[test]
    fn a_round_in_progress_is_stated() {
        let run = Run {
            cases: vec![case(oks(&[10]), oks(&[10]))],
            rounds_run: 0,
            in_progress: Some(1),
            stopped_for_budget: false,
        };
        let md = markdown(&header(), &infos(), Some(&run), None);
        assert!(md.contains("| Rounds run | 0 of 6; round 1 was still running when this report was written |"), "{md}");
    }

    #[test]
    fn the_limits_in_force_are_stated() {
        let md = md_of(case(oks(&[10]), vec![failed(FailureKind::AllocFailure { bytes: 1024 })]), 1);
        assert!(md.contains("| Limits per process | 30 s, 4096 MiB of address space |"), "{md}");
        assert!(md.contains("allocation failure (1024 bytes), under the 4096 MiB address-space cap"), "{md}");
    }

    #[test]
    fn identical_failures_are_listed_once_with_their_rounds() {
        let md = md_of(case(oks(&[10, 10]), vec![failed(FailureKind::Exit(3)), failed(FailureKind::Exit(3))]), 2);
        assert!(md.contains("- `parse/analyze/mixed@40`, PR, rounds 1, 2: exit code 3"), "{md}");
        assert_eq!(md.matches("it went wrong").count(), 1, "{md}");
    }

    #[test]
    fn the_same_values_in_another_order_are_not_a_difference() {
        let (mut b, mut p) = (report(10), report(10));
        b.meta = vec![("pages".into(), vec![12, 13])];
        p.meta = vec![("pages".into(), vec![13, 12])];
        let md = md_of(case(vec![ChildResult::Ok(b)], vec![ChildResult::Ok(p)]), 1);
        assert!(md.contains("pages 12/13"), "{md}");
        assert!(!md.contains('→'), "{md}");
    }

    #[test]
    fn differing_bench_only_packages_are_named() {
        let b = Blocker::AddedPackagesDiffer { base: vec![("libc".into(), "0.2.170".into())], pr: vec![] };
        let md = markdown(&header(), &infos(), None, Some(&b));
        assert!(md.contains("base: libc 0.2.170; PR: none"), "{md}");
    }

    #[test]
    fn allocations_are_said_to_be_counted_on_the_benchmark_thread() {
        assert!(markdown(&header(), &infos(), None, None).contains("on the benchmark's own thread"));
    }

    #[test]
    fn indented_backticks_stay_inside_the_fence() {
        let mut md = String::new();
        fenced(&mut md, "error\n ```\n# not a heading");
        assert!(md.starts_with("  ````text\n"), "{md}");
    }

    #[test]
    fn units_are_readable() {
        assert_eq!(value(Unit::Nanos, 1_500.0), "1.50 µs");
        assert_eq!(value(Unit::Nanos, 2_345_678.0), "2.35 ms");
        assert_eq!(value(Unit::Bytes, 3.0 * 1024.0 * 1024.0), "3.00 MiB");
        assert_eq!(value(Unit::Count, 12.5), "12.5");
        assert_eq!(value(Unit::Count, 12.0), "12");
        assert_eq!(value(Unit::Percent, 99.04), "99.0%");
        assert_eq!(delta(Unit::Nanos, -1_500.0), "−1.50 µs");
        assert_eq!(delta(Unit::Percent, 0.5), "+0.5 pp");
    }

    #[test]
    fn differences_that_round_to_zero_have_no_sign() {
        assert_eq!(percent(Rel::Pct(-0.01)), "0.0%");
        assert_eq!(percent(Rel::Pct(0.04)), "0.0%");
        assert_eq!(delta(Unit::Nanos, 0.3), "0 ns");
        assert_eq!(percent(Rel::Pct(0.06)), "+0.1%");
    }
}
