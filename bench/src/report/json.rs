//! The report as JSON, written by hand: the schema is flat and known.

use std::fmt::Write;

use super::{Blocker, CaseInfo, Comparability, Header, METHODOLOGY, calibration_note, comparability};
use crate::runner::{ChildResult, Rev, Run};

/// Everything the report knows, observations and failures included.
pub fn json(h: &Header, infos: &[CaseInfo], run: Option<&Run>, blocker: Option<&Blocker>) -> String {
    let mut j = String::from("{\n");
    let _ = writeln!(j, "\"methodology\":{METHODOLOGY},");
    let _ = writeln!(j, "\"base_sha\":{},", string(&h.base_sha));
    let _ = writeln!(j, "\"merge_sha\":{},", string(&h.merge_sha));
    let _ = writeln!(j, "\"event_base_sha\":{},", string(&h.event_base_sha));
    let _ = writeln!(j, "\"toolchain\":{},", string(&h.toolchain));
    let _ = writeln!(j, "\"cpu_model\":{},", h.cpu_model.as_deref().map_or("null".into(), string));
    let _ = writeln!(j, "\"cores\":{},", h.cores);
    let _ = writeln!(j, "\"rounds_planned\":{},", h.rounds_planned);
    let _ = writeln!(j, "\"rounds_run\":{},", run.map_or("null".into(), |r| r.rounds_run.to_string()));
    let _ = writeln!(j, "\"stopped_for_budget\":{},", run.is_some_and(|r| r.stopped_for_budget));
    let _ = writeln!(j, "\"samples\":{},", h.samples);
    let _ = writeln!(j, "\"timeout_secs\":{},", h.timeout_secs);
    let _ = writeln!(j, "\"mem_cap_mib\":{},", h.mem_cap_mib);
    let added: Vec<String> =
        h.added_packages.iter().map(|(n, v)| format!("{{\"name\":{},\"version\":{}}}", string(n), string(v))).collect();
    let _ = writeln!(j, "\"added_packages\":[{}],", added.join(","));
    let _ = writeln!(j, "\"blocker\":{},", blocker.map_or("null".into(), blocker_json));
    let cases: Vec<String> = infos.iter().map(|i| case_json(i, run, blocker)).collect();
    let _ = write!(j, "\"cases\":[\n{}\n]\n}}\n", cases.join(",\n"));
    j
}

fn blocker_json(b: &Blocker) -> String {
    format!("{{\"reason\":{},\"details\":{}}}", string(&b.reason()), string(&b.details()))
}

fn case_json(info: &CaseInfo, run: Option<&Run>, blocker: Option<&Blocker>) -> String {
    let c = run.and_then(|r| r.cases.iter().find(|c| c.id == info.id));
    let comparable = match c.map(|c| comparability(c, blocker)) {
        Some(Comparability::Compared) => Ok(()),
        Some(Comparability::NotComparable(why)) => Err(why),
        None => Err(blocker.map_or("not run".into(), Blocker::reason)),
    };
    let types: Vec<String> = info.types.iter().map(|t| string(t)).collect();
    let observations = |rev| {
        let all: Vec<String> = c.map_or(&[][..], |c| c.results(rev)).iter().map(observation).collect();
        format!("[{}]", all.join(","))
    };
    format!(
        "{{\"id\":{},\"benchmark\":{},\"kind\":{},\"workload\":{},\"types\":[{}],\"scale\":{},\"k\":{},\"calibration\":{},\"comparable\":{},\"reason\":{},\"base\":{},\"pr\":{}}}",
        string(&info.id),
        string(info.bench),
        string(info.kind),
        string(info.workload),
        types.join(","),
        info.scale,
        c.map_or("null".into(), |c| c.calibration.k().to_string()),
        c.and_then(|c| calibration_note(&c.calibration)).map_or("null".into(), |n| string(&n)),
        comparable.is_ok(),
        comparable.err().map_or("null".into(), |why| string(&why)),
        observations(Rev::Base),
        observations(Rev::Pr),
    )
}

fn observation(r: &ChildResult) -> String {
    match r {
        ChildResult::Ok(r) => {
            let meta: Vec<String> = r.meta.iter().map(|(f, v)| format!("{}:{}", string(f), numbers(v))).collect();
            format!(
                "{{\"hash\":\"{:016x}\",\"k\":{},\"wall_ns\":{},\"cpu_ns\":{},\"peak_rss\":{},\"alloc_count\":{},\"alloc_bytes\":{},\"outcome\":\"{}\",\"meta\":{{{}}}}}",
                r.hash,
                r.k,
                numbers(&r.wall_ns),
                r.cpu_ns.as_deref().map_or("null".into(), numbers),
                r.peak_rss.map_or("null".into(), |p| p.to_string()),
                r.alloc.count,
                r.alloc.bytes,
                r.outcome.label(),
                meta.join(",")
            )
        }
        ChildResult::Failed(f) => {
            format!("{{\"failure\":{},\"stderr\":{}}}", string(&f.kind.label()), string(&f.stderr_tail))
        }
    }
}

fn numbers(v: &[u64]) -> String {
    let all: Vec<String> = v.iter().map(u64::to_string).collect();
    format!("[{}]", all.join(","))
}

/// `s` as a JSON string.
fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::*;
    use super::*;
    use crate::runner::FailureKind;

    fn header() -> Header {
        Header {
            base_sha: "aaaa".into(),
            merge_sha: "bbbb".into(),
            event_base_sha: "aaaa".into(),
            toolchain: "rustc 1.99.1".into(),
            cpu_model: Some("Some CPU".into()),
            cores: 4,
            rounds_planned: 6,
            samples: 3,
            timeout_secs: 30,
            mem_cap_mib: 4096,
            added_packages: vec![("libc".into(), "0.2.170".into())],
        }
    }

    fn infos() -> Vec<CaseInfo> {
        vec![CaseInfo {
            id: "parse/analyze/mixed@40".into(),
            bench: "parse/analyze",
            kind: "microbenchmark",
            workload: "mixed",
            types: vec!["typical"],
            scale: 40,
        }]
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(string("a\"b\\c\n\u{1}"), r#""a\"b\\c\n\u0001""#);
    }

    #[test]
    fn every_observation_and_failure_is_kept() {
        let run = Run {
            cases: vec![case(oks(&[10]), vec![failed(FailureKind::Signal(11))])],
            rounds_run: 1,
            in_progress: None,
            stopped_for_budget: false,
        };
        let j = json(&header(), &infos(), Some(&run), None);
        assert!(j.contains(r#""wall_ns":[20,20,20]"#), "{j}");
        assert!(j.contains(r#""meta":{"pages":[12]}"#), "{j}");
        assert!(j.contains(r#""failure":"killed by signal 11","stderr":"it went wrong""#), "{j}");
        assert!(j.contains(r#""comparable":false"#), "{j}");
        assert!(j.contains(r#""methodology":1"#));
        assert!(j.contains(r#""added_packages":[{"name":"libc","version":"0.2.170"}]"#));
        assert_eq!(j.matches('{').count(), j.matches('}').count());
        assert_eq!(j.matches('[').count(), j.matches(']').count());
    }

    #[test]
    fn a_blocked_run_lists_every_case() {
        let b = Blocker::PrLockChanged(vec!["a: pinned 1.0.0, used 1.1.0".into()]);
        let j = json(&header(), &infos(), None, Some(&b));
        assert!(j.contains(r#""blocker":{"reason":"the PR build used dependency versions the PR doesn't pin","details":"a: pinned 1.0.0, used 1.1.0"}"#), "{j}");
        assert!(j.contains(r#""id":"parse/analyze/mixed@40""#));
        assert!(j.contains(r#""rounds_run":null"#));
    }
}
