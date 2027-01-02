//! The comparison of the two revisions: statistics, what can be compared,
//! and the report in Markdown and JSON. It states measurements and
//! differences, and never judges them.

mod json;
mod markdown;
mod overview;

pub use json::json;
pub use markdown::markdown;
pub use overview::comment;
use overview::overview;

use crate::proto::{ChildReport, OutcomeKind};
use crate::runner::{Calibration, CaseRun, ChildResult, Failure, FailureKind, Rev};

/// The version of the measurement method, in every report: a change to
/// what is measured, or how, changes it.
pub const METHODOLOGY: u32 = 1;

/// What the report says about the run as a whole.
pub struct Header {
    pub base_sha: String,
    pub merge_sha: String,
    /// The base the pull request event names, which may lag behind.
    pub event_base_sha: String,
    pub toolchain: String,
    pub cpu_model: Option<String>,
    pub cores: usize,
    pub rounds_planned: u32,
    pub samples: u32,
    /// Each child's timeout.
    pub timeout_secs: u64,
    /// Each child's address-space cap.
    pub mem_cap_mib: u64,
    /// Packages the bench build uses that the revisions don't pin.
    pub added_packages: Vec<(String, String)>,
}

/// A case as the report names it.
pub struct CaseInfo {
    pub id: String,
    pub bench: &'static str,
    pub kind: &'static str,
    pub workload: &'static str,
    pub types: Vec<&'static str>,
    pub scale: usize,
}

/// Something that makes every case non-comparable.
#[derive(Debug, PartialEq, Eq)]
pub enum Blocker {
    /// The suite didn't build against the PR revision; the compiler's errors.
    PrBuildFailed(String),
    /// The PR build resolved dependencies other than the ones it pins.
    PrLockChanged(Vec<String>),
    /// Packages only the bench crate uses resolved differently.
    AddedPackagesDiffer { base: Vec<(String, String)>, pr: Vec<(String, String)> },
}

impl Blocker {
    pub fn reason(&self) -> String {
        match self {
            Blocker::PrBuildFailed(_) => "the suite doesn't build against the PR revision".into(),
            Blocker::PrLockChanged(_) => "the PR build used dependency versions the PR doesn't pin".into(),
            Blocker::AddedPackagesDiffer { .. } => "the bench crate's own dependencies resolved differently".into(),
        }
    }

    /// What the reason is about: compiler errors, or packages.
    pub fn details(&self) -> String {
        let packages = |p: &[(String, String)]| {
            if p.is_empty() {
                "none".to_string()
            } else {
                p.iter().map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join(", ")
            }
        };
        match self {
            Blocker::PrBuildFailed(errors) => errors.clone(),
            Blocker::PrLockChanged(changed) => changed.join("\n"),
            Blocker::AddedPackagesDiffer { base, pr } => format!("base: {}; PR: {}", packages(base), packages(pr)),
        }
    }
}

/// Median and range of one metric across a revision's observations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub median: f64,
    pub min: f64,
    pub max: f64,
    pub n: usize,
}

pub fn stat(xs: &[f64]) -> Option<Stat> {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let median = match n {
        0 => return None,
        _ if n % 2 == 1 => v[n / 2],
        _ => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    };
    Some(Stat { median, min: v[0], max: v[n - 1], n })
}

/// The PR's difference relative to the base.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rel {
    Pct(f64),
    /// The base is 0 and the PR isn't: no ratio exists.
    BaseZero,
    BothZero,
}

pub fn rel(base: f64, pr: f64) -> Rel {
    match (base == 0.0, pr == 0.0) {
        (true, true) => Rel::BothZero,
        (true, false) => Rel::BaseZero,
        _ => Rel::Pct((pr - base) / base * 100.0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Nanos,
    Percent,
    Bytes,
    Count,
}

/// One reported metric, read from a child's report.
pub struct Metric {
    pub name: &'static str,
    pub unit: Unit,
    pub of: fn(&ChildReport) -> Option<f64>,
}

pub const WALL_TIME: Metric =
    Metric { name: "wall time / execution", unit: Unit::Nanos, of: |r| per_execution(median_u64(&r.wall_ns)?, r) };
pub const PEAK_MEMORY: Metric = Metric { name: "peak memory", unit: Unit::Bytes, of: |r| r.peak_rss.map(|b| b as f64) };
pub const ALLOCATED: Metric =
    Metric { name: "allocated / execution", unit: Unit::Bytes, of: |r| per_execution(r.alloc.bytes as f64, r) };

pub static METRICS: [Metric; 6] = [
    WALL_TIME,
    Metric {
        name: "CPU time / execution",
        unit: Unit::Nanos,
        of: |r| per_execution(median_u64(r.cpu_ns.as_ref()?)?, r),
    },
    Metric { name: "CPU usage (one core = 100%)", unit: Unit::Percent, of: cpu_usage },
    PEAK_MEMORY,
    ALLOCATED,
    Metric { name: "allocations / execution", unit: Unit::Count, of: |r| per_execution(r.alloc.count as f64, r) },
];

fn per_execution(total: f64, r: &ChildReport) -> Option<f64> {
    (r.k > 0).then(|| total / r.k as f64)
}

fn median_u64(xs: &[u64]) -> Option<f64> {
    stat(&xs.iter().map(|&x| x as f64).collect::<Vec<_>>()).map(|s| s.median)
}

/// The median over samples of CPU time over wall time.
fn cpu_usage(r: &ChildReport) -> Option<f64> {
    let cpu = r.cpu_ns.as_ref()?;
    let ratios: Vec<f64> =
        r.wall_ns.iter().zip(cpu).filter(|(w, _)| **w > 0).map(|(&w, &c)| c as f64 / w as f64 * 100.0).collect();
    stat(&ratios).map(|s| s.median)
}

/// The reports of a revision's successful children.
pub fn reports(c: &CaseRun, rev: Rev) -> Vec<&ChildReport> {
    c.results(rev)
        .iter()
        .filter_map(|r| match r {
            ChildResult::Ok(report) => Some(report),
            ChildResult::Failed(_) => None,
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Comparability {
    Compared,
    NotComparable(String),
}

/// Whether the case's two revisions did equivalent work, and if not why.
pub fn comparability(c: &CaseRun, blocker: Option<&Blocker>) -> Comparability {
    let not = |why: String| Comparability::NotComparable(why);
    if let Some(b) = blocker {
        return not(b.reason());
    }
    let failures: Vec<String> = [Rev::Base, Rev::Pr].into_iter().filter_map(|rev| failures(c, rev)).collect();
    if !failures.is_empty() {
        return not(failures.join("; "));
    }
    for rev in [Rev::Base, Rev::Pr] {
        if c.results(rev).is_empty() {
            return not(format!("no result from {}", rev.label()));
        }
    }
    let (base, pr) = (reports(c, Rev::Base), reports(c, Rev::Pr));
    for (rev, side) in [(Rev::Base, &base), (Rev::Pr, &pr)] {
        if side.iter().any(|r| r.outcome == OutcomeKind::Varies) {
            return not(format!("outcome varies between executions ({})", rev.label()));
        }
        if side.iter().any(|r| r.outcome != side[0].outcome) {
            return not(format!("outcome differs between rounds ({})", rev.label()));
        }
    }
    if base[0].outcome != pr[0].outcome {
        return not(format!("outcome differs: base {}, PR {}", base[0].outcome.label(), pr[0].outcome.label()));
    }
    if base.iter().chain(&pr).any(|r| r.hash != base[0].hash) {
        return not("the workload's input differs".into());
    }
    Comparability::Compared
}

/// "PR: exit code 3 in rounds 1, 3", for each kind of failure a revision had.
fn failures(c: &CaseRun, rev: Rev) -> Option<String> {
    let listed: Vec<String> = failed_rounds(c, rev)
        .into_iter()
        .map(|(f, rounds)| {
            let again = if f.kind == FailureKind::Timeout { ", not run again after it" } else { "" };
            format!("{} in {}{again}", f.kind.label(), rounds_text(&rounds))
        })
        .collect();
    (!listed.is_empty()).then(|| format!("{}: {}", rev.label(), listed.join("; ")))
}

/// Each distinct failure of a revision, the last occurrence of it kept,
/// with the rounds (from 1) it happened in.
pub fn failed_rounds(c: &CaseRun, rev: Rev) -> Vec<(&Failure, Vec<usize>)> {
    let mut all: Vec<(&Failure, Vec<usize>)> = Vec::new();
    for (i, r) in c.results(rev).iter().enumerate() {
        if let ChildResult::Failed(f) = r {
            match all.iter_mut().find(|(g, _)| g.kind == f.kind) {
                Some((g, rounds)) => {
                    *g = f;
                    rounds.push(i + 1);
                }
                None => all.push((f, vec![i + 1])),
            }
        }
    }
    all
}

/// "round 2", or "rounds 1, 3".
pub fn rounds_text(rounds: &[usize]) -> String {
    let list: Vec<String> = rounds.iter().map(usize::to_string).collect();
    let plural = if rounds.len() == 1 { "" } else { "s" };
    format!("round{plural} {}", list.join(", "))
}

/// Where a case's `k` came from, when not from the base build.
pub fn calibration_note(c: &Calibration) -> Option<String> {
    match c {
        Calibration::Base(_) => None,
        Calibration::PrFallback(_, base) => {
            Some(format!("calibrated on the PR build: the base build's calibration failed ({})", base.kind.label()))
        }
        Calibration::Default(base, pr) => Some(format!(
            "one execution per sample: calibration failed on both builds (base: {}; PR: {})",
            base.kind.label(),
            pr.kind.label()
        )),
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use crate::alloc::Counts;

    pub fn header() -> Header {
        Header {
            base_sha: "aaaa".into(),
            merge_sha: "bbbb".into(),
            event_base_sha: "aaaa".into(),
            toolchain: "rustc 1.99.1".into(),
            cpu_model: None,
            cores: 4,
            rounds_planned: 6,
            samples: 10,
            timeout_secs: 30,
            mem_cap_mib: 4096,
            added_packages: vec![],
        }
    }

    pub fn infos() -> Vec<CaseInfo> {
        vec![CaseInfo {
            id: "parse/analyze/mixed@40".into(),
            bench: "parse/analyze",
            kind: "microbenchmark",
            workload: "mixed",
            types: vec!["typical"],
            scale: 40,
        }]
    }

    pub fn report(wall: u64) -> ChildReport {
        ChildReport {
            hash: 7,
            k: 2,
            wall_ns: vec![wall * 2; 3],
            cpu_ns: Some(vec![wall * 2; 3]),
            peak_rss: Some(1 << 20),
            alloc: Counts { count: 10, bytes: 2048 },
            outcome: OutcomeKind::Ok,
            meta: vec![("pages".into(), vec![12])],
        }
    }

    pub fn failed(kind: FailureKind) -> ChildResult {
        ChildResult::Failed(Failure { kind, stderr_tail: "it went wrong".into() })
    }

    pub fn case(base: Vec<ChildResult>, pr: Vec<ChildResult>) -> CaseRun {
        let mut c = CaseRun::new("parse/analyze/mixed@40".into(), Calibration::Base(2));
        base.into_iter().for_each(|r| c.push(Rev::Base, r));
        pr.into_iter().for_each(|r| c.push(Rev::Pr, r));
        c
    }

    pub fn oks(walls: &[u64]) -> Vec<ChildResult> {
        walls.iter().map(|&w| ChildResult::Ok(report(w))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    fn reason(c: &CaseRun) -> String {
        match comparability(c, None) {
            Comparability::NotComparable(r) => r,
            Comparability::Compared => panic!("compared"),
        }
    }

    #[test]
    fn stat_has_median_and_spread() {
        assert_eq!(stat(&[3.0, 1.0, 2.0]), Some(Stat { median: 2.0, min: 1.0, max: 3.0, n: 3 }));
        assert_eq!(stat(&[1.0, 2.0, 3.0, 4.0]).unwrap().median, 2.5);
        assert_eq!(stat(&[]), None);
    }

    #[test]
    fn zero_baselines_have_no_relative_difference() {
        assert_eq!(rel(0.0, 5.0), Rel::BaseZero);
        assert_eq!(rel(0.0, 0.0), Rel::BothZero);
        assert!(matches!(rel(10.0, 11.0), Rel::Pct(p) if (p - 10.0).abs() < 1e-9));
    }

    #[test]
    fn matching_cases_are_compared() {
        assert_eq!(comparability(&case(oks(&[10, 11]), oks(&[12, 13])), None), Comparability::Compared);
    }

    #[test]
    fn a_one_sided_failure_is_not_comparable() {
        let c = case(oks(&[10]), vec![failed(FailureKind::Timeout)]);
        assert_eq!(reason(&c), "PR: timeout in round 1, not run again after it");
    }

    #[test]
    fn an_intermittent_failure_is_not_comparable() {
        let mut base = oks(&[10, 10]);
        base.insert(1, failed(FailureKind::Signal(11)));
        assert_eq!(reason(&case(base, oks(&[10, 10, 10]))), "base: killed by signal 11 in round 2");
    }

    #[test]
    fn failures_in_several_rounds_name_them_all() {
        let base = vec![failed(FailureKind::Exit(3)), ChildResult::Ok(report(10)), failed(FailureKind::Exit(3))];
        assert_eq!(reason(&case(base, oks(&[10, 10, 10]))), "base: exit code 3 in rounds 1, 3");
    }

    #[test]
    fn a_different_outcome_is_not_comparable() {
        let mut pr = report(10);
        pr.outcome = OutcomeKind::Failed;
        assert_eq!(reason(&case(oks(&[10]), vec![ChildResult::Ok(pr)])), "outcome differs: base ok, PR failed");
    }

    #[test]
    fn an_outcome_that_changes_between_rounds_is_not_comparable() {
        let mut second = report(10);
        second.outcome = OutcomeKind::Failed;
        let base = vec![ChildResult::Ok(report(10)), ChildResult::Ok(second)];
        assert_eq!(reason(&case(base, oks(&[10, 10]))), "outcome differs between rounds (base)");
    }

    #[test]
    fn a_varying_outcome_is_not_comparable() {
        let mut pr = report(10);
        pr.outcome = OutcomeKind::Varies;
        assert_eq!(reason(&case(oks(&[10]), vec![ChildResult::Ok(pr)])), "outcome varies between executions (PR)");
    }

    #[test]
    fn a_different_input_is_not_comparable() {
        let mut pr = report(10);
        pr.hash = 8;
        assert_eq!(reason(&case(oks(&[10]), vec![ChildResult::Ok(pr)])), "the workload's input differs");
    }

    #[test]
    fn failed_outcome_on_both_sides_is_compared() {
        let mut r = report(10);
        r.outcome = OutcomeKind::Failed;
        let c = case(vec![ChildResult::Ok(r.clone())], vec![ChildResult::Ok(r)]);
        assert_eq!(comparability(&c, None), Comparability::Compared);
    }

    #[test]
    fn a_blocker_makes_every_case_not_comparable() {
        let b = Blocker::PrBuildFailed("error[E0425]".into());
        let c = case(oks(&[10]), oks(&[10]));
        assert_eq!(comparability(&c, Some(&b)), Comparability::NotComparable(b.reason()));
    }

    #[test]
    fn metrics_are_per_execution() {
        let r = report(10); // k = 2, samples of 20 ns
        let values: Vec<Option<f64>> = METRICS.iter().map(|m| (m.of)(&r)).collect();
        assert_eq!(values, [Some(10.0), Some(10.0), Some(100.0), Some(1048576.0), Some(1024.0), Some(5.0)]);
    }
}
