//! Measuring one case in this process, in the order and within the
//! boundaries `bench/README.md` sets out.
//!
//! One execution is one call of [`Bench::run`] plus dropping its output.
//! Generating the workload, [`Bench::prepare`], [`Bench::setup`] and
//! dropping the state are never measured.

use std::hint::black_box;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use crate::alloc::{self, Counts};
use crate::os;
use crate::proto::{ChildReport, OutcomeKind, write_k};
use crate::workload::{self, Workload};

/// The shortest a timing sample may be: `k` is chosen to reach it.
pub const SAMPLE_TARGET: Duration = Duration::from_millis(10);
/// How long executions run before anything is timed.
pub const WARMUP: Duration = Duration::from_millis(100);
/// The most executions per sample of a stateful benchmark, so that a
/// sample's states, all built before it starts, stay few.
pub const STATEFUL_K_MAX: u64 = 32;
/// The most executions per sample of any benchmark.
const K_MAX: u64 = 1 << 20;

/// A benchmark: what it measures, on what it was prepared from.
pub trait Bench {
    /// Built once per process from the workload; shared by all executions.
    type Prepared;
    /// Built fresh for each execution; `()` when the benchmark has no state.
    type State;
    type Output;
    /// Whether [`Bench::State`] holds anything worth limiting.
    const STATEFUL: bool = false;

    fn prepare(w: &Workload, text: &str) -> Self::Prepared;
    fn setup(p: &Self::Prepared) -> Self::State;
    /// The measured operation. It returns its whole result, so that the
    /// compiler can't drop the work that produced it.
    fn run(p: &Self::Prepared, s: &mut Self::State) -> Self::Output;
    /// Whether the execution succeeded, and a few cheap numbers about its
    /// output. Never measured.
    fn describe(out: &Self::Output) -> Outcome;
}

/// What [`Bench::describe`] says about one output.
pub struct Outcome {
    pub ok: bool,
    /// Numbers that show what work was done, such as pages or bytes.
    pub meta: Vec<(&'static str, u64)>,
}

/// What a child is asked to do.
#[derive(Clone, Copy, Debug)]
pub enum Mode {
    /// Choose `k`, the executions per sample.
    Calibrate,
    /// Measure with a given `k`.
    Measure { k: u64, samples: u32 },
}

/// Runs one case of `B` on `w` at `scale` and prints the result.
pub fn child<B: Bench>(w: &Workload, scale: usize, mode: Mode, out: &mut dyn Write) -> io::Result<()> {
    let text = (w.generate)(scale);
    let hash = workload::hash(w, &text);
    let p = B::prepare(w, &text);
    drop(text);
    match mode {
        Mode::Calibrate => write_k(calibrate::<B>(&p), out),
        Mode::Measure { k, samples } => measure::<B>(&p, hash, k, samples).write(out),
    }
}

/// The smallest power of two `k` whose sample reaches [`SAMPLE_TARGET`],
/// within the caps.
fn calibrate<B: Bench>(p: &B::Prepared) -> u64 {
    warm_up::<B>(p);
    let cap = if B::STATEFUL { STATEFUL_K_MAX } else { K_MAX };
    let mut k = 1;
    while k < cap && sample::<B>(p, k).0 < SAMPLE_TARGET {
        k *= 2;
    }
    k
}

fn measure<B: Bench>(p: &B::Prepared, hash: u64, k: u64, samples: u32) -> ChildReport {
    let mut seen = Seen::default();

    // Peak memory: one execution in a fresh process, read before
    // `describe` can allocate.
    let mut state = B::setup(p);
    let reset = os::reset_peak_rss();
    let output = B::run(black_box(p), black_box(&mut state));
    let peak_rss = if reset { os::peak_rss_bytes() } else { None };
    seen.add(B::describe(&output));
    drop(black_box(output));
    drop(state);

    warm_up::<B>(p);

    let mut wall_ns = Vec::new();
    let mut cpu_ns = Some(Vec::new());
    for _ in 0..samples {
        let (wall, cpu) = sample::<B>(p, k);
        wall_ns.push(u64::try_from(wall.as_nanos()).unwrap_or(u64::MAX));
        cpu_ns = cpu_ns.zip(cpu).map(|(mut all, c)| {
            all.push(c);
            all
        });
    }

    // Allocations: the same `k` executions, counting only while each runs
    // and drops its output.
    let mut alloc = Counts::default();
    for mut state in states::<B>(p, k) {
        alloc::start();
        let output = B::run(black_box(p), black_box(&mut state));
        alloc += alloc::stop();
        seen.add(B::describe(&output));
        alloc::start();
        drop(black_box(output));
        alloc += alloc::stop();
    }

    ChildReport { hash, k, wall_ns, cpu_ns, peak_rss, alloc, outcome: seen.outcome(), meta: seen.meta }
}

/// Executions until [`WARMUP`] has passed, at least one.
fn warm_up<B: Bench>(p: &B::Prepared) {
    let start = Instant::now();
    loop {
        execute::<B>(p, &mut B::setup(p));
        if start.elapsed() >= WARMUP {
            break;
        }
    }
}

/// `k` executions, each on a state built before the clocks start and
/// dropped after they stop: wall time, and CPU time if readable.
fn sample<B: Bench>(p: &B::Prepared, k: u64) -> (Duration, Option<u64>) {
    let mut states = states::<B>(p, k);
    let cpu_start = os::cpu_time_ns();
    let start = Instant::now();
    for state in &mut states {
        execute::<B>(p, state);
    }
    let wall = start.elapsed();
    let cpu = os::cpu_time_ns().zip(cpu_start).map(|(end, start)| end.saturating_sub(start));
    drop(states);
    (wall, cpu)
}

fn states<B: Bench>(p: &B::Prepared, k: u64) -> Vec<B::State> {
    (0..k).map(|_| B::setup(p)).collect()
}

fn execute<B: Bench>(p: &B::Prepared, state: &mut B::State) {
    drop(black_box(B::run(black_box(p), black_box(state))));
}

/// The outcomes and metadata of the described executions.
#[derive(Default)]
struct Seen {
    ok: bool,
    failed: bool,
    meta: Vec<(String, Vec<u64>)>,
}

impl Seen {
    fn add(&mut self, o: Outcome) {
        if o.ok {
            self.ok = true;
        } else {
            self.failed = true;
        }
        for (field, value) in o.meta {
            match self.meta.iter_mut().find(|(f, _)| f == field) {
                Some((_, values)) if values.contains(&value) => {}
                Some((_, values)) => values.push(value),
                None => self.meta.push((field.to_string(), vec![value])),
            }
        }
    }

    fn outcome(&self) -> OutcomeKind {
        match (self.ok, self.failed) {
            (true, true) => OutcomeKind::Varies,
            (false, true) => OutcomeKind::Failed,
            _ => OutcomeKind::Ok,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::Counts;
    use crate::proto::{ChildReport, OutcomeKind, parse_k};
    use crate::workload::{Workload, WorkloadType};
    use std::cell::Cell;
    use std::time::Duration;

    fn toy_text(_: usize) -> String {
        "toy".repeat(100)
    }

    const TOY: Workload =
        Workload { name: "toy", types: &[WorkloadType::Typical], scales: &[1], generate: toy_text, images: &[] };

    fn measure<B: Bench>(k: u64, samples: u32) -> ChildReport {
        let mut out = Vec::new();
        child::<B>(&TOY, 1, Mode::Measure { k, samples }, &mut out).unwrap();
        ChildReport::parse(std::str::from_utf8(&out).unwrap()).unwrap()
    }

    fn calibrate<B: Bench>() -> u64 {
        let mut out = Vec::new();
        child::<B>(&TOY, 1, Mode::Calibrate, &mut out).unwrap();
        parse_k(std::str::from_utf8(&out).unwrap()).unwrap()
    }

    /// Sums the text's bytes.
    struct Sum;
    impl Bench for Sum {
        type Prepared = Vec<u64>;
        type State = ();
        type Output = u64;
        fn prepare(_: &Workload, text: &str) -> Vec<u64> {
            text.bytes().map(u64::from).collect()
        }
        fn setup(_: &Vec<u64>) {}
        fn run(p: &Vec<u64>, _: &mut ()) -> u64 {
            p.iter().sum()
        }
        fn describe(out: &u64) -> Outcome {
            Outcome { ok: true, meta: vec![("sum", *out)] }
        }
    }

    /// Pushes onto a vector its setup gave room for: allocates only in setup.
    struct Grow;
    impl Bench for Grow {
        type Prepared = ();
        type State = Vec<u8>;
        type Output = usize;
        const STATEFUL: bool = true;
        fn prepare(_: &Workload, _: &str) {}
        fn setup(_: &()) -> Vec<u8> {
            Vec::with_capacity(1 << 20)
        }
        fn run(_: &(), s: &mut Vec<u8>) -> usize {
            s.push(1);
            s.len()
        }
        fn describe(out: &usize) -> Outcome {
            Outcome { ok: true, meta: vec![("len", *out as u64)] }
        }
    }

    /// Succeeds every other execution.
    struct Flaky;
    impl Bench for Flaky {
        type Prepared = Cell<u32>;
        type State = ();
        type Output = bool;
        fn prepare(_: &Workload, _: &str) -> Cell<u32> {
            Cell::new(0)
        }
        fn setup(_: &Cell<u32>) {}
        fn run(p: &Cell<u32>, _: &mut ()) -> bool {
            p.set(p.get() + 1);
            p.get().is_multiple_of(2)
        }
        fn describe(out: &bool) -> Outcome {
            Outcome { ok: *out, meta: vec![] }
        }
    }

    /// Never succeeds.
    struct Refused;
    impl Bench for Refused {
        type Prepared = ();
        type State = ();
        type Output = ();
        fn prepare(_: &Workload, _: &str) {}
        fn setup(_: &()) {}
        fn run(_: &(), _: &mut ()) {}
        fn describe(_: &()) -> Outcome {
            Outcome { ok: false, meta: vec![] }
        }
    }

    /// Cheap to run, expensive to describe.
    #[cfg(target_os = "linux")]
    struct BigDescribe;
    #[cfg(target_os = "linux")]
    impl Bench for BigDescribe {
        type Prepared = ();
        type State = ();
        type Output = ();
        fn prepare(_: &Workload, _: &str) {}
        fn setup(_: &()) {}
        fn run(_: &(), _: &mut ()) {}
        fn describe(_: &()) -> Outcome {
            let v = vec![1u8; 256 << 20];
            Outcome { ok: true, meta: vec![("touched", u64::from(std::hint::black_box(&v)[v.len() - 1]))] }
        }
    }

    /// Allocates 100 bytes per execution.
    struct Hundred;
    impl Bench for Hundred {
        type Prepared = ();
        type State = ();
        type Output = Vec<u8>;
        fn prepare(_: &Workload, _: &str) {}
        fn setup(_: &()) {}
        fn run(_: &(), _: &mut ()) -> Vec<u8> {
            vec![0; 100]
        }
        fn describe(out: &Vec<u8>) -> Outcome {
            Outcome { ok: true, meta: vec![("len", out.len() as u64)] }
        }
    }

    /// Takes at least `MS` milliseconds; how much longer depends on the
    /// scheduler.
    struct Sleep<const MS: u64>;
    impl<const MS: u64> Bench for Sleep<MS> {
        type Prepared = ();
        type State = ();
        type Output = ();
        fn prepare(_: &Workload, _: &str) {}
        fn setup(_: &()) {}
        fn run(_: &(), _: &mut ()) {
            std::thread::sleep(Duration::from_millis(MS));
        }
        fn describe(_: &()) -> Outcome {
            Outcome { ok: true, meta: vec![] }
        }
    }

    #[test]
    fn k_and_samples_are_obeyed() {
        let r = measure::<Sum>(7, 5);
        assert_eq!(r.k, 7);
        assert_eq!(r.wall_ns.len(), 5);
        assert_eq!(r.cpu_ns.as_ref().map(Vec::len), Some(5));
    }

    #[test]
    fn the_workload_hash_is_reported() {
        assert_eq!(measure::<Sum>(1, 1).hash, crate::workload::hash(&TOY, &toy_text(1)));
    }

    #[test]
    fn outcome_and_meta_come_from_the_measured_executions() {
        let r = measure::<Sum>(4, 2);
        assert_eq!(r.outcome, OutcomeKind::Ok);
        assert_eq!(r.meta, vec![("sum".to_string(), vec![toy_text(1).bytes().map(u64::from).sum::<u64>()])]);
    }

    #[test]
    fn state_setup_is_not_counted() {
        assert_eq!(measure::<Grow>(4, 3).alloc.count, 0);
    }

    #[test]
    fn stateful_executions_start_fresh() {
        assert_eq!(measure::<Grow>(4, 3).meta, vec![("len".to_string(), vec![1])]);
    }

    #[test]
    fn allocations_are_totals_over_k() {
        assert_eq!(measure::<Hundred>(3, 1).alloc, Counts { count: 3, bytes: 300 });
    }

    #[test]
    fn executions_that_allocate_nothing_count_nothing() {
        assert_eq!(measure::<Sum>(3, 1).alloc, Counts::default());
    }

    #[test]
    fn differing_outcomes_report_varies() {
        assert_eq!(measure::<Flaky>(4, 2).outcome, OutcomeKind::Varies);
    }

    #[test]
    fn refusals_report_failed() {
        assert_eq!(measure::<Refused>(2, 1).outcome, OutcomeKind::Failed);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn peak_is_read_before_describe() {
        crate::alone::alone("harness::tests::peak_is_read_before_describe", || {
            assert!(measure::<BigDescribe>(1, 1).peak_rss.unwrap() < 200 << 20);
        });
    }

    #[test]
    fn calibration_caps_stateful_k() {
        assert!(calibrate::<Grow>() <= STATEFUL_K_MAX);
    }

    // Only what sleeping guarantees is checked: a sleep can take longer
    // than asked, never shorter.

    #[test]
    fn calibration_doubles_k_until_a_sample_reaches_the_target() {
        // Sixteen 1 ms executions take at least 16 ms.
        let k = calibrate::<Sleep<1>>();
        assert!(k.is_power_of_two() && k <= 16, "{k}");
    }

    #[test]
    fn an_execution_past_the_target_is_timed_alone() {
        assert_eq!(calibrate::<Sleep<{ SAMPLE_TARGET.as_millis() as u64 }>>(), 1);
    }
}
