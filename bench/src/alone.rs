//! Running a test by itself, in a process of its own, for checks of
//! process-wide readings (CPU time, peak memory) that tests running beside
//! it in the same process would disturb.

use std::process::Command;

/// Set in the child process, where the test body runs.
const ALONE: &str = "RINEE_BENCH_TEST_ALONE";

/// Runs `body` in a fresh process of this test binary that runs only the
/// test named `name` (its path without the crate, as `cargo test` lists it).
pub fn alone(name: &str, body: impl FnOnce()) {
    if std::env::var_os(ALONE).is_some() {
        body();
        return;
    }
    let exe = std::env::current_exe().expect("the test binary");
    let out = Command::new(exe)
        .args([name, "--exact", "--test-threads=1"])
        .env(ALONE, "1")
        .output()
        .expect("the test binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("1 passed"), "{name} didn't run: {stdout}");
}
