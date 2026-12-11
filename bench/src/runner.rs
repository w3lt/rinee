//! Running cases in child processes: calibration, rounds that alternate
//! the base and the PR build, timeouts, the budget, and naming what went
//! wrong from evidence only.

use std::io::{self, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::proto::{ChildReport, parse_k};

/// Which build a child runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rev {
    Base,
    Pr,
}

impl Rev {
    pub fn label(self) -> &'static str {
        match self {
            Rev::Base => "base",
            Rev::Pr => "PR",
        }
    }
}

/// How a child process ended, and what it printed.
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    /// It was killed because it ran past its timeout.
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Why a child didn't produce a result, as far as the evidence shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// Killed by the runner at its deadline.
    Timeout,
    /// Aborted after Rust reported a stack overflow.
    StackOverflow,
    /// Aborted after Rust reported that an allocation failed.
    AllocFailure {
        bytes: u64,
    },
    Panic {
        message: String,
    },
    /// Ended by a signal with no message that explains it.
    Signal(i32),
    Exit(i32),
    /// Exited normally without a complete result.
    Incomplete(String),
    /// Couldn't be started.
    NotStarted(String),
}

impl FailureKind {
    pub fn label(&self) -> String {
        match self {
            FailureKind::Timeout => "timeout".into(),
            FailureKind::StackOverflow => "stack overflow".into(),
            FailureKind::AllocFailure { bytes } => format!("allocation failure ({bytes} bytes)"),
            FailureKind::Panic { message } => format!("panic: {message}"),
            FailureKind::Signal(n) => format!("killed by signal {n}"),
            FailureKind::Exit(n) => format!("exit code {n}"),
            FailureKind::Incomplete(why) => format!("incomplete output: {why}"),
            FailureKind::NotStarted(why) => format!("not started: {why}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    /// The last lines the child wrote to stderr.
    pub stderr_tail: String,
}

/// One child's result.
#[derive(Clone, Debug, PartialEq)]
pub enum ChildResult {
    Ok(ChildReport),
    Failed(Failure),
}

// What a failure keeps of what the child wrote: enough to see why, little
// enough that a report of many failures stays small.
const STDERR_TAIL_LINES: usize = 20;
const STDERR_LINE_CHARS: usize = 300;
const MESSAGE_CHARS: usize = 200;

/// The child's stdout if it exited normally, or why it didn't. How it
/// ended is decided before anything it printed is believed.
pub fn classify(e: &Exit) -> Result<&str, Failure> {
    let kind = if e.timed_out {
        FailureKind::Timeout
    } else if e.signal == Some(libc::SIGABRT) && e.stderr.contains("has overflowed its stack") {
        FailureKind::StackOverflow
    } else if let Some(bytes) = e.signal.filter(|&s| s == libc::SIGABRT).and_then(|_| failed_allocation(&e.stderr)) {
        FailureKind::AllocFailure { bytes }
    } else if let Some(signal) = e.signal {
        FailureKind::Signal(signal)
    } else if e.code == Some(101) {
        FailureKind::Panic { message: panic_message(&e.stderr) }
    } else if let Some(code) = e.code.filter(|&c| c != 0) {
        FailureKind::Exit(code)
    } else {
        return Ok(&e.stdout);
    };
    Err(Failure { kind, stderr_tail: tail(&e.stderr) })
}

/// N from Rust's "memory allocation of N bytes failed".
fn failed_allocation(stderr: &str) -> Option<u64> {
    stderr.lines().find_map(|l| l.strip_prefix("memory allocation of ")?.strip_suffix(" bytes failed")?.parse().ok())
}

/// The lines after Rust's "panicked at …:" line, up to its notes.
/// The first line after Rust's "panicked at …:" line, cut short: the
/// whole message is in the stderr excerpt.
fn panic_message(stderr: &str) -> String {
    let mut lines = stderr.lines().skip_while(|l| !l.contains(" panicked at "));
    let at = lines.next().unwrap_or_default();
    let first = lines.next().filter(|l| !l.starts_with("note: ")).unwrap_or(at);
    cut(first.trim(), MESSAGE_CHARS)
}

/// The last lines of stderr, each cut short.
fn tail(stderr: &str) -> String {
    let lines: Vec<String> = stderr.lines().map(|l| cut(l, STDERR_LINE_CHARS)).collect();
    lines[lines.len().saturating_sub(STDERR_TAIL_LINES)..].join("\n")
}

/// `s`, or its first `max` characters and an ellipsis.
fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.to_string(),
    }
}

/// Runs `cmd` to its end, or kills it at `timeout`.
pub fn spawn(mut cmd: Command, timeout: Duration) -> io::Result<Exit> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let stdout = read_all(child.stdout.take());
    let stderr = read_all(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill()?;
            timed_out = true;
            break child.wait()?;
        }
        thread::sleep(Duration::from_millis(10));
    };
    Ok(Exit {
        code: status.code(),
        signal: status.signal(),
        timed_out,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// Reads a pipe to its end on its own thread, so a full pipe never blocks
/// the child.
fn read_all(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            // A read error leaves what was read: the child is judged by how it ended.
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// `bin args…`, under an address-space cap where `prlimit` can set one.
pub fn command(bin: &Path, args: &[String], mem_cap_bytes: Option<u64>) -> Command {
    match mem_cap_bytes.filter(|_| cfg!(target_os = "linux")) {
        Some(cap) => {
            let mut c = Command::new("prlimit");
            c.arg(format!("--as={cap}")).arg("--").arg(bin).args(args);
            c
        }
        None => {
            let mut c = Command::new(bin);
            c.args(args);
            c
        }
    }
}

/// Where the executions-per-sample of a case came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Calibration {
    Base(u64),
    /// The base build failed to calibrate; the PR build did.
    PrFallback(u64, Failure),
    /// Neither could: one execution per sample.
    Default(Failure, Failure),
}

impl Calibration {
    pub fn k(&self) -> u64 {
        match self {
            Calibration::Base(k) | Calibration::PrFallback(k, _) => *k,
            Calibration::Default(..) => 1,
        }
    }
}

/// Runs children for the orchestrator.
pub trait Exec {
    fn calibrate(&mut self, rev: Rev, id: &str) -> Result<u64, Failure>;
    fn measure(&mut self, rev: Rev, id: &str, k: u64, samples: u32) -> ChildResult;
    /// Time since the orchestrator started.
    fn elapsed(&self) -> Duration;
}

pub fn calibrate(exec: &mut dyn Exec, id: &str) -> Calibration {
    match exec.calibrate(Rev::Base, id) {
        Ok(k) => Calibration::Base(k),
        Err(base) => match exec.calibrate(Rev::Pr, id) {
            Ok(k) => Calibration::PrFallback(k, base),
            Err(pr) => Calibration::Default(base, pr),
        },
    }
}

pub struct Plan {
    pub rounds: u32,
    pub samples: u32,
    /// No round starts that can't be expected to end before this.
    pub deadline: Duration,
}

/// Everything run for one case.
pub struct CaseRun {
    pub id: String,
    pub calibration: Calibration,
    base: Vec<ChildResult>,
    pr: Vec<ChildResult>,
}

impl CaseRun {
    pub fn new(id: String, calibration: Calibration) -> CaseRun {
        CaseRun { id, calibration, base: Vec::new(), pr: Vec::new() }
    }

    /// One result per round run, in round order; none after a timeout.
    pub fn results(&self, rev: Rev) -> &[ChildResult] {
        match rev {
            Rev::Base => &self.base,
            Rev::Pr => &self.pr,
        }
    }

    pub fn push(&mut self, rev: Rev, result: ChildResult) {
        match rev {
            Rev::Base => self.base.push(result),
            Rev::Pr => self.pr.push(result),
        }
    }

    fn timed_out(&self, rev: Rev) -> bool {
        self.results(rev).iter().any(|r| matches!(r, ChildResult::Failed(Failure { kind: FailureKind::Timeout, .. })))
    }
}

pub struct Run {
    pub cases: Vec<CaseRun>,
    /// Rounds finished.
    pub rounds_run: u32,
    /// The round being run, counted from 1, while one is.
    pub in_progress: Option<u32>,
    /// Rounds were left out to stay within the deadline.
    pub stopped_for_budget: bool,
}

/// Which revision goes first in a round: they take turns.
fn base_first(round: u32) -> bool {
    round.is_multiple_of(2)
}

/// Calibrates every case, then runs rounds over all of them until
/// `plan.rounds` or the deadline. `progress` sees the run after
/// calibration, after every case of every round, and after every round,
/// so that a run cut short, even in its first round, leaves its results.
pub fn run(ids: &[String], plan: &Plan, exec: &mut dyn Exec, progress: &mut dyn FnMut(&Run)) -> Run {
    let cases = ids.iter().map(|id| CaseRun::new(id.clone(), calibrate(exec, id))).collect();
    let mut run = Run { cases, rounds_run: 0, in_progress: None, stopped_for_budget: false };
    progress(&run);
    let mut longest = Duration::ZERO;
    for round in 0..plan.rounds {
        let started = exec.elapsed();
        if round > 0 && started + longest > plan.deadline {
            run.stopped_for_budget = true;
            break;
        }
        run.in_progress = Some(round + 1);
        let order = if base_first(round) { [Rev::Base, Rev::Pr] } else { [Rev::Pr, Rev::Base] };
        for i in 0..run.cases.len() {
            let case = &mut run.cases[i];
            for rev in order {
                if !case.timed_out(rev) {
                    let result = exec.measure(rev, &case.id, case.calibration.k(), plan.samples);
                    case.push(rev, result);
                }
            }
            progress(&run);
        }
        run.rounds_run += 1;
        run.in_progress = None;
        longest = longest.max(exec.elapsed().saturating_sub(started));
        progress(&run);
    }
    run
}

/// Children of the two builds, as real processes.
pub struct ProcessExec {
    pub base: PathBuf,
    pub pr: PathBuf,
    pub timeout: Duration,
    pub mem_cap_bytes: Option<u64>,
    pub start: Instant,
}

impl ProcessExec {
    fn child(&self, rev: Rev, args: &[String]) -> Result<Exit, Failure> {
        let bin = match rev {
            Rev::Base => &self.base,
            Rev::Pr => &self.pr,
        };
        spawn(command(bin, args, self.mem_cap_bytes), self.timeout)
            .map_err(|e| Failure { kind: FailureKind::NotStarted(e.to_string()), stderr_tail: String::new() })
    }
}

impl Exec for ProcessExec {
    fn calibrate(&mut self, rev: Rev, id: &str) -> Result<u64, Failure> {
        let exit = self.child(rev, &["child".into(), id.into(), "calibrate".into()])?;
        parse_k(classify(&exit)?).map_err(|why| incomplete(why, &exit))
    }

    fn measure(&mut self, rev: Rev, id: &str, k: u64, samples: u32) -> ChildResult {
        let args = ["child".into(), id.into(), "measure".into(), k.to_string(), samples.to_string()];
        let parsed = self.child(rev, &args).and_then(|exit| {
            classify(&exit).and_then(|out| ChildReport::parse(out).map_err(|why| incomplete(why, &exit)))
        });
        match parsed {
            Ok(report) => ChildResult::Ok(report),
            Err(failure) => ChildResult::Failed(failure),
        }
    }

    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
}

fn incomplete(why: String, exit: &Exit) -> Failure {
    Failure { kind: FailureKind::Incomplete(why), stderr_tail: tail(&exit.stderr) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::Counts;
    use crate::proto::OutcomeKind;

    fn exit(code: Option<i32>, signal: Option<i32>, stdout: &str, stderr: &str) -> Exit {
        Exit { code, signal, timed_out: false, stdout: stdout.into(), stderr: stderr.into() }
    }

    fn kind(e: &Exit) -> FailureKind {
        classify(e).unwrap_err().kind
    }

    #[test]
    fn classify_by_evidence() {
        assert_eq!(kind(&Exit { timed_out: true, ..exit(None, Some(9), "", "") }), FailureKind::Timeout);
        let overflow = "\nthread 'main' has overflowed its stack\nfatal runtime error: stack overflow\n";
        assert_eq!(kind(&exit(None, Some(6), "", overflow)), FailureKind::StackOverflow);
        let oom = "memory allocation of 1048576 bytes failed\n";
        assert_eq!(kind(&exit(None, Some(6), "", oom)), FailureKind::AllocFailure { bytes: 1_048_576 });
        let panic = "thread 'main' panicked at src/x.rs:1:1:\nboom\nnote: run with `RUST_BACKTRACE=1`\n";
        assert_eq!(kind(&exit(Some(101), None, "", panic)), FailureKind::Panic { message: "boom".into() });
        assert_eq!(kind(&exit(None, Some(9), "", "")), FailureKind::Signal(9));
        assert_eq!(kind(&exit(None, Some(6), "", "")), FailureKind::Signal(6));
        assert_eq!(kind(&exit(Some(3), None, "", "")), FailureKind::Exit(3));
        assert_eq!(classify(&exit(Some(0), None, "k 1\nend\n", "")).unwrap(), "k 1\nend\n");
    }

    #[test]
    fn a_long_panic_message_is_cut_to_its_first_line() {
        let long = "x".repeat(500);
        let stderr = format!("thread 'main' panicked at src/x.rs:1:1:\n{long}\nsecond line\n");
        let FailureKind::Panic { message } = kind(&exit(Some(101), None, "", &stderr)) else { panic!() };
        assert_eq!(message.chars().count(), 201);
        assert!(message.ends_with('…') && !message.contains('\n'));
    }

    #[test]
    fn long_stderr_lines_are_cut() {
        let f = classify(&exit(Some(1), None, "", &"y".repeat(5000))).unwrap_err();
        assert!(f.stderr_tail.chars().count() <= 301);
    }

    #[test]
    fn signal_wins_over_partial_stdout() {
        assert_eq!(kind(&exit(None, Some(11), "hash 1\nk 2\n", "")), FailureKind::Signal(11));
    }

    #[test]
    fn stderr_tail_is_kept() {
        let stderr: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let f = classify(&exit(Some(1), None, "", &stderr)).unwrap_err();
        assert_eq!(f.stderr_tail.lines().count(), 20);
        assert!(f.stderr_tail.ends_with("line 49"));
    }

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn spawn_collects_output() {
        let e = spawn(sh("echo out; echo err >&2"), Duration::from_secs(5)).unwrap();
        assert_eq!((e.code, e.signal, e.timed_out), (Some(0), None, false));
        assert_eq!((e.stdout.as_str(), e.stderr.as_str()), ("out\n", "err\n"));
    }

    #[test]
    fn spawn_times_out() {
        let e = spawn(sh("sleep 5"), Duration::from_millis(200)).unwrap();
        assert!(e.timed_out);
    }

    #[test]
    fn spawn_sees_signals() {
        assert_eq!(spawn(sh("kill -ABRT $$"), Duration::from_secs(5)).unwrap().signal, Some(6));
    }

    #[test]
    fn the_memory_cap_is_applied_on_linux() {
        let c = command(Path::new("/bin/true"), &[], Some(1 << 30));
        let expected = if cfg!(target_os = "linux") { "prlimit" } else { "/bin/true" };
        assert_eq!(c.get_program(), expected);
        assert_eq!(command(Path::new("/bin/true"), &[], None).get_program(), "/bin/true");
    }

    fn report() -> ChildReport {
        ChildReport {
            hash: 1,
            k: 1,
            wall_ns: vec![1],
            cpu_ns: None,
            peak_rss: None,
            alloc: Counts::default(),
            outcome: OutcomeKind::Ok,
            meta: vec![],
        }
    }

    fn failure(kind: FailureKind) -> Failure {
        Failure { kind, stderr_tail: String::new() }
    }

    /// Calls recorded; each measurement takes `step` of fake time.
    struct Fake {
        calls: Vec<(Rev, String)>,
        now: Duration,
        step: Duration,
        calibrate: fn(Rev) -> Result<u64, Failure>,
        measure: fn(Rev, usize) -> ChildResult,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                calls: vec![],
                now: Duration::ZERO,
                step: Duration::from_secs(1),
                calibrate: |_| Ok(4),
                measure: |_, _| ChildResult::Ok(report()),
            }
        }
    }

    impl Exec for Fake {
        fn calibrate(&mut self, rev: Rev, _: &str) -> Result<u64, Failure> {
            (self.calibrate)(rev)
        }
        fn measure(&mut self, rev: Rev, id: &str, _: u64, _: u32) -> ChildResult {
            let nth = self.calls.iter().filter(|(r, i)| *r == rev && i == id).count();
            self.calls.push((rev, id.to_string()));
            self.now += self.step;
            (self.measure)(rev, nth)
        }
        fn elapsed(&self) -> Duration {
            self.now
        }
    }

    fn plan(rounds: u32, deadline_secs: u64) -> Plan {
        Plan { rounds, samples: 3, deadline: Duration::from_secs(deadline_secs) }
    }

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("case{i}")).collect()
    }

    #[test]
    fn calibration_falls_back_to_pr_then_one() {
        let mut fake = Fake::new();
        assert_eq!(calibrate(&mut fake, "c"), Calibration::Base(4));
        fake.calibrate = |rev| if rev == Rev::Base { Err(failure(FailureKind::Signal(9))) } else { Ok(8) };
        assert_eq!(calibrate(&mut fake, "c"), Calibration::PrFallback(8, failure(FailureKind::Signal(9))));
        fake.calibrate = |_| Err(failure(FailureKind::Timeout));
        let c = calibrate(&mut fake, "c");
        assert_eq!(c.k(), 1);
        assert_eq!(c, Calibration::Default(failure(FailureKind::Timeout), failure(FailureKind::Timeout)));
    }

    #[test]
    fn rounds_alternate_which_revision_goes_first() {
        let mut fake = Fake::new();
        let run = run(&ids(1), &plan(3, 1000), &mut fake, &mut |_| {});
        let order: Vec<Rev> = fake.calls.iter().map(|(r, _)| *r).collect();
        assert_eq!(order, [Rev::Base, Rev::Pr, Rev::Pr, Rev::Base, Rev::Base, Rev::Pr]);
        assert_eq!(run.rounds_run, 3);
        assert_eq!(run.cases[0].results(Rev::Base).len(), 3);
    }

    #[test]
    fn a_timed_out_revision_is_not_run_again() {
        let mut fake = Fake::new();
        fake.measure = |rev, _| match rev {
            Rev::Base => ChildResult::Failed(failure(FailureKind::Timeout)),
            Rev::Pr => ChildResult::Ok(report()),
        };
        let run = run(&ids(1), &plan(4, 1000), &mut fake, &mut |_| {});
        assert_eq!(run.cases[0].results(Rev::Base).len(), 1);
        assert_eq!(run.cases[0].results(Rev::Pr).len(), 4);
    }

    #[test]
    fn other_failures_are_retried() {
        let mut fake = Fake::new();
        fake.measure = |_, nth| {
            if nth == 0 { ChildResult::Failed(failure(FailureKind::Signal(11))) } else { ChildResult::Ok(report()) }
        };
        let run = run(&ids(1), &plan(3, 1000), &mut fake, &mut |_| {});
        assert_eq!(run.cases[0].results(Rev::Base).len(), 3);
    }

    #[test]
    fn progress_is_reported_after_calibration_and_every_case() {
        let mut fake = Fake::new();
        let mut seen = Vec::new();
        let run = run(&ids(2), &plan(2, 1000), &mut fake, &mut |r| {
            seen.push((r.rounds_run, r.in_progress, r.cases.iter().map(|c| c.results(Rev::Pr).len()).sum::<usize>()))
        });
        assert_eq!(
            seen,
            [
                (0, None, 0),
                (0, Some(1), 1),
                (0, Some(1), 2),
                (1, None, 2),
                (1, Some(2), 3),
                (1, Some(2), 4),
                (2, None, 4)
            ]
        );
        assert_eq!(run.in_progress, None);
    }

    #[test]
    fn deadline_stops_between_rounds_and_keeps_results() {
        // Each round: 2 cases × 2 revisions × 1 s = 4 s.
        let mut fake = Fake::new();
        let mut written = Vec::new();
        let run = run(&ids(2), &plan(6, 10), &mut fake, &mut |r| written.push(r.rounds_run));
        assert_eq!(run.rounds_run, 2);
        assert!(run.stopped_for_budget);
        assert_eq!(written.last(), Some(&2));
        assert!(run.cases.iter().all(|c| c.results(Rev::Base).len() == 2 && c.results(Rev::Pr).len() == 2));
    }

    #[test]
    fn the_first_round_always_runs() {
        let mut fake = Fake::new();
        let run = run(&ids(1), &plan(3, 0), &mut fake, &mut |_| {});
        assert_eq!(run.rounds_run, 1);
        assert!(run.stopped_for_budget);
    }
}
