//! `rinee-bench orchestrate` on two revision trees laid out as the
//! workflow lays them out, each holding this test's own binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PINNED: &str = "version = 4\n\n[[package]]\nname = \"libc\"\nversion = \"0.2.1\"\n";

fn used(libc: &str) -> String {
    format!(
        "version = 4\n\n[[package]]\nname = \"libc\"\nversion = \"{libc}\"\n\n[[package]]\nname = \"rinee-bench\"\nversion = \"0.1.0\"\n"
    )
}

/// A fresh directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("orchestrate").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A revision tree: its lockfile, the bench build's, and maybe a binary.
fn revision(root: &Path, name: &str, used_lock: &str, binary: bool) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(dir.join("bench/target/release")).unwrap();
    fs::write(dir.join("Cargo.lock"), PINNED).unwrap();
    fs::write(dir.join("bench/Cargo.lock"), used_lock).unwrap();
    if binary {
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_rinee-bench"), dir.join("bench/target/release/rinee-bench"))
            .unwrap();
    }
    dir
}

fn orchestrate(root: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rinee-bench"))
        .arg("orchestrate")
        .args(["--base-dir", root.join("base").to_str().unwrap()])
        .args(["--pr-dir", root.join("pr").to_str().unwrap()])
        .args(["--out", root.join("out").to_str().unwrap()])
        .args(["--base-sha", "aaaa", "--merge-sha", "bbbb", "--event-base-sha", "aaaa", "--toolchain", "rustc test"])
        .args(extra)
        .env("RINEE_BENCH_ONLY", "parse/analyze/mixed@40")
        .output()
        .unwrap()
}

fn read(root: &Path, file: &str) -> String {
    fs::read_to_string(root.join("out").join(file)).unwrap()
}

#[test]
fn same_binary_both_sides_produces_a_report() {
    let root = scratch("same");
    revision(&root, "base", &used("0.2.1"), true);
    revision(&root, "pr", &used("0.2.1"), true);
    let out = orchestrate(&root, &["--rounds", "2", "--samples", "3"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let md = read(&root, "summary.md");
    assert!(md.contains("### parse/analyze (microbenchmark)"), "{md}");
    assert!(md.contains("| Rounds run | 2 of 2 |"), "{md}");
    assert!(!md.contains("libc"), "no bench-only packages: {md}");
    assert!(read(&root, "comment.md").contains("| `parse/analyze/mixed@40` |"));
    let json = read(&root, "results.json");
    assert!(json.contains(r#""comparable":true"#), "{json}");
}

#[test]
fn pr_build_failure_reports_every_case() {
    let root = scratch("pr-build");
    revision(&root, "base", &used("0.2.1"), true);
    revision(&root, "pr", &used("0.2.1"), false);
    let log = root.join("pr-build.log");
    fs::write(&log, "   Compiling rinc\nerror[E0599]: no method named `analyze`\n  --> src/x.rs:1:1\n").unwrap();
    let out = orchestrate(&root, &["--pr-build-log", log.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let md = read(&root, "summary.md");
    assert!(md.contains("error[E0599]: no method named `analyze`"), "{md}");
    assert!(!md.contains("Compiling rinc"), "the log starts at the first error: {md}");
    assert!(md.contains("`parse/analyze/mixed@40`: the suite doesn't build against the PR revision"), "{md}");
    assert!(read(&root, "results.json").contains(r#""comparable":false"#));
}

#[test]
fn colored_compiler_errors_are_shown() {
    let root = scratch("pr-build-colored");
    revision(&root, "base", &used("0.2.1"), true);
    revision(&root, "pr", &used("0.2.1"), false);
    let log = root.join("pr-build.log");
    let colored = "\x1b[1m\x1b[32m   Compiling\x1b[0m rinc\n\x1b[1m\x1b[91merror[E0599]\x1b[0m\x1b[1m: no method named `analyze`\x1b[0m\n";
    fs::write(&log, colored).unwrap();
    assert!(orchestrate(&root, &["--pr-build-log", log.to_str().unwrap()]).status.success());
    let md = read(&root, "summary.md");
    assert!(md.contains("error[E0599]: no method named `analyze`"), "{md}");
    assert!(!md.contains('\x1b'), "{md}");
}

#[test]
fn a_pr_lock_change_is_reported_not_measured() {
    let root = scratch("pr-lock");
    revision(&root, "base", &used("0.2.1"), true);
    revision(&root, "pr", &used("0.2.2"), true);
    let out = orchestrate(&root, &[]);
    assert!(out.status.success());
    let md = read(&root, "summary.md");
    assert!(md.contains("libc: pinned 0.2.1, used 0.2.2"), "{md}");
    assert!(!md.contains("| Rounds run |"), "nothing was measured: {md}");
}

#[test]
fn a_base_lock_change_fails() {
    let root = scratch("base-lock");
    revision(&root, "base", &used("0.2.2"), true);
    revision(&root, "pr", &used("0.2.1"), true);
    let out = orchestrate(&root, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("libc: pinned 0.2.1, used 0.2.2"));
}

#[test]
fn bad_options_are_a_usage_error() {
    let root = scratch("usage");
    for bad in [["--rounds", "many"], ["--rounds", "0"], ["--samples", "0"]] {
        assert_eq!(orchestrate(&root, &bad).status.code(), Some(2), "{bad:?}");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_rinee-bench")).args(["orchestrate", "--out", "x"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}
