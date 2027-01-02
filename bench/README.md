# rinee-bench

Benchmarks for pull requests. On every pull request, the
[Benchmarks workflow](../.github/workflows/bench.yml) measures two
revisions with the same suite and reports both in the job summary and in
a comment on the PR:

- **base**: the commit GitHub built the PR's merge commit on (its first
  parent);
- **PR**: that merge commit, so the difference is what merging would change.

The report is information for reviewers. It gives measurements and
differences, never a score or a verdict, and the job doesn't fail because
of what it measured. The comment has the overview: for each case, a bar of
the wall time's difference, with its spread and the differences in memory,
then the cases whose output differs or that couldn't be compared.
Every run updates it, and it links to the whole report in the job summary.
A PR from a fork gets no comment, as its workflow can't write to the PR:
open the report from its Checks tab, **Benchmarks → Base vs PR →
Summary**. The raw results and both build logs are attached to the run as
`bench-results`.

## One suite, from the base

The suite (this crate: benchmarks, workloads, measurement and report) is
always the **base's**. The workflow copies `base/bench` into the PR's tree
and builds it there, so both revisions run the same benchmarks on the same
inputs, measured the same way. A PR's own changes to `bench/` don't apply
to its own report; they apply from the next PR on, once merged. Change the
benchmarks in a pull request of their own, separate from the code they are
meant to evaluate.

When the base's suite doesn't build against the PR revision, for example
because the PR changed a function a benchmark calls, every case is
reported as not comparable, with the compiler's errors.

## What is measured

A **case** is a benchmark on one workload at one scale, such as
`parse/analyze/mixed@40`. Each case runs in its own process, so process
startup is never measured and a crash takes down only that case.

One **execution** is one call of the benchmark's `run`, plus dropping
what it returns. Generating the workload, `prepare`, `setup` and dropping
the state are never measured. Benchmarks with state, such as `keystroke`,
get a fresh state for every execution, built before the clock starts.

A measuring process, given `k` executions per sample:

1. generates the workload and reports a hash of it (text and images);
2. prepares it;
3. **peak memory**: runs one execution, after resetting the kernel's
   peak-RSS mark, and reads the peak before anything else runs;
4. warms up for 100 ms;
5. **time**: takes S samples of `k` executions, reading wall time and the
   process's CPU time (user + system) around each;
6. **allocations**: runs `k` more executions with the allocation counter
   on only while each runs and drops its output.

`k` is chosen once per case, on the base build, so that a sample takes at
least 10 ms; benchmarks with state are capped at 32. Both revisions use
that same `k` in every round. If the base build can't calibrate, the PR
build does; if neither can, `k` is 1.

Metrics, per execution unless said otherwise:

| Metric | Meaning |
|---|---|
| wall time | elapsed time |
| CPU time | CPU time of the process, user and system |
| CPU usage | CPU time over wall time; 100% is one logical core |
| peak memory | the process's peak resident memory during one execution, including what was resident before it (binary, workload, prepared input) |
| allocated | bytes asked of `alloc` and `alloc_zeroed`, plus what each `realloc` grows by; freed bytes still count |
| allocations | calls to `alloc`, `alloc_zeroed` and `realloc`; a `realloc` is one, whether it grows, shrinks or moves |

Frees and failed allocations aren't counted, and neither is memory
mapped outside Rust's allocator. Allocations are counted on the thread
that runs the benchmark.

### Rounds and comparison

The orchestrator runs **rounds** over all cases. In each round, each case
runs once on each build, base and PR taking turns to go first. A value in
the report is the median over rounds of each round's median sample; the
spread is the range across rounds. Rounds stop early if the next one
wouldn't fit the time budget; the report says how many ran. The report is
rewritten after every case, so a job stopped in the middle of a round
still leaves one, which says which round was running.

A case is **compared** only if every round succeeded on both revisions,
with the same outcome and the same input hash. Otherwise it is **not
comparable**, with the reason, and its numbers are still shown. Each
execution's outcome (success or failure) and a few numbers about its
output (pages, bytes, blocks…) come from the peak-memory and allocation
executions. A difference in those numbers is noted next to the case, for
reviewers to interpret: benchmarks aren't correctness tests.

### Failures

A process that didn't finish is reported per revision, with the rounds it
failed in, as whatever the evidence shows: `timeout` (the runner killed it), `stack
overflow` or `allocation failure` (Rust said so before aborting), `panic`,
`killed by signal N`, `exit code N`, or `incomplete output`. No cause is
guessed: an unexplained `SIGKILL` stays a signal. Each process has a 30 s
timeout and a 4 GiB address-space cap, applied with `prlimit`. A
revision that timed out on a case isn't run again on it.

### Dependencies

Each tree's bench build uses that revision's own `Cargo.lock`: cargo adds
the bench crate to it, then builds with `--locked`. The versions and
sources cargo used are then checked against that revision's lockfile. If the PR build
used versions the PR doesn't pin, nothing is compared. If the base build
did, the benchmark system is broken and the job fails.

### Limitations

- The runners are shared virtual machines. Differences within the spread
  are noise; about 5% is typical, and not guaranteed.
- Linux only. On other systems, peak memory is "unavailable".
- CPU time isn't split into user and system time.
- The timing samples' outputs aren't inspected, to keep that out of the
  clock; outcomes come from the other executions, which run the same
  operation on the same input.
- Peak memory includes the process's baseline, so for small operations it
  shows mostly the baseline.

## Running it locally

```sh
cp Cargo.lock bench/Cargo.lock
cargo build --release --manifest-path bench/Cargo.toml
B=bench/target/release/rinee-bench

$B list                                          # every case
$B child parse/analyze/mixed@40 calibrate        # choose k
$B child parse/analyze/mixed@40 measure 8 10     # measure with k = 8, 10 samples
```

To compare two trees, build the suite in each (copy this `bench/` into
both, with each tree's `Cargo.lock`), then run the first tree's binary:

```sh
RINEE_BENCH_ONLY=parse/analyze/mixed@40,open/large@800 \
  $B orchestrate --base-dir ../base --pr-dir . --out /path/to/out \
    --base-sha base --merge-sha pr --event-base-sha base --toolchain "$(rustc --version)"
```

`RINEE_BENCH_ONLY` limits the run to the listed cases. `--rounds`,
`--samples`, `--deadline-secs`, `--timeout-secs` and `--mem-cap-mib`
change the defaults (6, 10, 360, 30 and 4096).

## Adding a benchmark

1. In `src/suite/`, implement `Bench`:
   - `prepare` builds what every execution shares from the workload's text;
   - `setup` builds a fresh state for one execution (`()` when there is
     none; set `STATEFUL` if there is);
   - `run` is the operation measured. It must not set anything up, and it
     must return its whole result, not a part of it, so the compiler can't
     drop the work;
   - `describe` says whether an output is a success, plus a few cheap
     numbers about it.
2. Call only rinee's public functions, the ones the app calls, so that the
   benchmark survives changes inside them.
3. Add an `entry::<YourBench>(name, kind, workloads)` line to `ENTRIES` in
   `src/suite/mod.rs`. `kind` is `Micro` for one function, `Operation` for
   a meaningful operation.

## Adding a workload

In `src/workload.rs`, add a `Workload`:

- `generate` must return the same text every time for a scale;
- `types` says what it represents (typical, large, complex, pathological,
  scaling; several are allowed);
- `scales` lists its sizes, ascending; one size unless it is a scaling
  workload;
- images go in `workloads/images/` and are listed in `images` by the URL
  the text uses.

Then add the workload to the entries that should run on it. Keep the
whole suite within the job's budget: about 10 minutes, builds included.
