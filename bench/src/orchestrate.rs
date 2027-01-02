//! `rinee-bench orchestrate`: checks both builds, measures every case
//! with both, and writes the report. Run as the base build.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::lockcheck::{self, LockCheck};
use crate::os;
use crate::report::{self, Blocker, CaseInfo, Header};
use crate::runner::{self, Plan, ProcessExec, Run};
use crate::suite;

pub const USAGE: &str = "rinee-bench orchestrate --base-dir <dir> --pr-dir <dir> --out <dir>
      --base-sha <sha> --merge-sha <sha> --event-base-sha <sha> --toolchain <text>
      [--pr-build-log <file>] [--rounds 6] [--samples 10] [--deadline-secs 360]
      [--timeout-secs 30] [--mem-cap-mib 4096]
    Set RINEE_BENCH_ONLY to a comma-separated list of cases to run only those.";

/// Why orchestrating stopped: how it was called, or what broke.
pub enum Error {
    Usage(String),
    Failed(String),
}

pub struct Options {
    base_dir: PathBuf,
    pr_dir: PathBuf,
    out: PathBuf,
    base_sha: String,
    merge_sha: String,
    event_base_sha: String,
    toolchain: String,
    pr_build_log: Option<PathBuf>,
    rounds: u32,
    samples: u32,
    deadline: Duration,
    timeout: Duration,
    mem_cap_mib: u64,
}

impl Options {
    pub fn parse(args: &[&str]) -> Result<Options, Error> {
        let mut pairs = Vec::new();
        let mut rest = args;
        while let [key, value, tail @ ..] = rest {
            let key = key.strip_prefix("--").ok_or_else(|| Error::Usage(format!("not an option: {key}")))?;
            pairs.push((key, *value));
            rest = tail;
        }
        if let [odd] = rest {
            return Err(Error::Usage(format!("{odd} needs a value")));
        }
        let get = |key: &str| pairs.iter().rev().find(|(k, _)| *k == key).map(|(_, v)| *v);
        let required =
            |key: &str| get(key).map(String::from).ok_or_else(|| Error::Usage(format!("--{key} is required")));
        let number = |key: &str, default: u64| {
            get(key).map_or(Ok(default), |v| v.parse().map_err(|_| Error::Usage(format!("--{key} takes a number"))))
        };
        let known = [
            "base-dir",
            "pr-dir",
            "out",
            "base-sha",
            "merge-sha",
            "event-base-sha",
            "toolchain",
            "pr-build-log",
            "rounds",
            "samples",
            "deadline-secs",
            "timeout-secs",
            "mem-cap-mib",
        ];
        if let Some((key, _)) = pairs.iter().find(|(k, _)| !known.contains(k)) {
            return Err(Error::Usage(format!("unknown option --{key}")));
        }
        let small = |key: &str, default: u64| {
            u32::try_from(number(key, default)?).map_err(|_| Error::Usage(format!("--{key} is too large")))
        };
        let at_least_one = |key: &str, default: u64| match small(key, default)? {
            0 => Err(Error::Usage(format!("--{key} must be at least 1"))),
            n => Ok(n),
        };
        Ok(Options {
            base_dir: required("base-dir")?.into(),
            pr_dir: required("pr-dir")?.into(),
            out: required("out")?.into(),
            base_sha: required("base-sha")?,
            merge_sha: required("merge-sha")?,
            event_base_sha: required("event-base-sha")?,
            toolchain: required("toolchain")?,
            pr_build_log: get("pr-build-log").map(PathBuf::from),
            rounds: at_least_one("rounds", 6)?,
            samples: at_least_one("samples", 10)?,
            deadline: Duration::from_secs(number("deadline-secs", 360)?),
            timeout: Duration::from_secs(number("timeout-secs", 30)?),
            mem_cap_mib: number("mem-cap-mib", 4096)?,
        })
    }
}

/// Where a revision tree's bench build put its binary.
fn binary(dir: &Path) -> PathBuf {
    dir.join("bench/target/release/rinee-bench")
}

/// The bench build's lockfile against the revision's own.
fn lock_check(dir: &Path) -> Result<LockCheck, String> {
    let read = |p: PathBuf| fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()));
    Ok(lockcheck::check(&read(dir.join("bench/Cargo.lock"))?, &read(dir.join("Cargo.lock"))?))
}

pub fn run(o: &Options) -> Result<(), Error> {
    let start = Instant::now();
    if !binary(&o.base_dir).exists() {
        return Err(Error::Failed(format!("no base build at {}", binary(&o.base_dir).display())));
    }
    let base = lock_check(&o.base_dir).map_err(Error::Failed)?;
    if !base.changed.is_empty() {
        return Err(Error::Failed(format!(
            "the base build used dependency versions the base doesn't pin:\n{}",
            base.changed.join("\n")
        )));
    }
    let blocker = pr_blocker(o, &base);
    let cases = selected_cases()?;
    let infos: Vec<CaseInfo> = cases.iter().map(info).collect();
    let header = Header {
        base_sha: o.base_sha.clone(),
        merge_sha: o.merge_sha.clone(),
        event_base_sha: o.event_base_sha.clone(),
        toolchain: o.toolchain.clone(),
        cpu_model: os::cpu_model(),
        cores: std::thread::available_parallelism().map_or(0, usize::from),
        rounds_planned: o.rounds,
        samples: o.samples,
        timeout_secs: o.timeout.as_secs(),
        mem_cap_mib: o.mem_cap_mib,
        added_packages: base.added,
    };
    fs::create_dir_all(&o.out).map_err(|e| Error::Failed(format!("{}: {e}", o.out.display())))?;
    let write = |run: Option<&Run>| -> Result<(), Error> {
        let files = [
            ("summary.md", report::markdown(&header, &infos, run, blocker.as_ref())),
            ("comment.md", report::comment(&header, &infos, run, blocker.as_ref())),
            ("results.json", report::json(&header, &infos, run, blocker.as_ref())),
        ];
        for (name, text) in files {
            // Written whole, then moved in place: a job stopped while
            // writing leaves the previous file, not half of the new one.
            let (path, partial) = (o.out.join(name), o.out.join(format!("{name}.partial")));
            fs::write(&partial, text)
                .and_then(|()| fs::rename(&partial, &path))
                .map_err(|e| Error::Failed(format!("{}: {e}", path.display())))?;
        }
        Ok(())
    };
    if blocker.is_some() {
        return write(None);
    }
    let mut exec = ProcessExec {
        base: binary(&o.base_dir),
        pr: binary(&o.pr_dir),
        timeout: o.timeout,
        mem_cap_bytes: Some(o.mem_cap_mib << 20),
        start,
    };
    let plan = Plan { rounds: o.rounds, samples: o.samples, deadline: o.deadline };
    let ids: Vec<String> = cases.into_iter().map(|c| c.id).collect();
    let mut written = Ok(());
    let run = runner::run(&ids, &plan, &mut exec, &mut |run| {
        if written.is_ok() {
            written = write(Some(run));
        }
    });
    written?;
    write(Some(&run))
}

/// What keeps the PR revision from being measured, if anything.
fn pr_blocker(o: &Options, base: &LockCheck) -> Option<Blocker> {
    if !binary(&o.pr_dir).exists() {
        return Some(Blocker::PrBuildFailed(build_errors(o.pr_build_log.as_deref())));
    }
    match lock_check(&o.pr_dir) {
        Err(e) => Some(Blocker::PrLockChanged(vec![e])),
        Ok(pr) if !pr.changed.is_empty() => Some(Blocker::PrLockChanged(pr.changed)),
        Ok(pr) if pr.added != base.added => {
            Some(Blocker::AddedPackagesDiffer { base: base.added.clone(), pr: pr.added })
        }
        Ok(_) => None,
    }
}

/// The build log from its first error, at most 40 lines.
fn build_errors(log: Option<&Path>) -> String {
    let Some(text) = log.and_then(|p| fs::read_to_string(p).ok()) else {
        return "the PR build failed, and its log couldn't be read".into();
    };
    let text = without_escapes(&text);
    let lines: Vec<&str> = text.lines().skip_while(|l| !l.starts_with("error")).take(40).collect();
    if lines.is_empty() { "the PR build failed without reporting an error".into() } else { lines.join("\n") }
}

/// `text` without terminal escape sequences (`ESC [ … letter`), such as
/// the colors cargo writes when told to.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Every case, or those `RINEE_BENCH_ONLY` names.
fn selected_cases() -> Result<Vec<suite::Case>, Error> {
    let all = suite::cases();
    let Ok(only) = std::env::var("RINEE_BENCH_ONLY") else { return Ok(all) };
    let wanted: Vec<&str> = only.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if let Some(unknown) = wanted.iter().find(|id| !all.iter().any(|c| c.id == **id)) {
        return Err(Error::Usage(format!("RINEE_BENCH_ONLY names no case {unknown:?}")));
    }
    Ok(all.into_iter().filter(|c| wanted.contains(&c.id.as_str())).collect())
}

fn info(c: &suite::Case) -> CaseInfo {
    CaseInfo {
        id: c.id.clone(),
        bench: c.entry.name,
        kind: c.entry.kind.label(),
        workload: c.workload.name,
        types: c.workload.types.iter().map(|t| t.label()).collect(),
        scale: c.scale,
    }
}
