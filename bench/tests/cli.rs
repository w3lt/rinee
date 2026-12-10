//! The commands the orchestrator and people run.

use std::process::{Command, Output};

fn bench(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rinee-bench")).args(args).output().unwrap()
}

#[test]
fn list_prints_every_case_id() {
    let out = bench(&["list"]);
    assert!(out.status.success());
    let ids = String::from_utf8(out.stdout).unwrap();
    assert!(ids.lines().any(|l| l == "parse/analyze/mixed@40"));
    assert!(ids.lines().any(|l| l == "export/pdf/figures@1"));
}

#[test]
fn child_measures_a_case() {
    let out = bench(&["child", "parse/analyze/mixed@40", "measure", "2", "3"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with("sample ")).count(), 3);
    assert_eq!(text.lines().last(), Some("end"));
}

#[test]
fn child_calibrates_a_case() {
    let out = bench(&["child", "parse/analyze/mixed@40", "calibrate"]);
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout).unwrap().starts_with("k "));
}

#[test]
fn unknown_case_or_command_is_a_usage_error() {
    assert_eq!(bench(&["child", "no/such@1", "calibrate"]).status.code(), Some(2));
    assert_eq!(bench(&["child", "parse/analyze/mixed@40", "measure", "x", "1"]).status.code(), Some(2));
    assert_eq!(bench(&["child", "parse/analyze/mixed@40", "measure", "0", "1"]).status.code(), Some(2));
    assert_eq!(bench(&["child", "parse/analyze/mixed@40", "measure", "1", "0"]).status.code(), Some(2));
    assert_eq!(bench(&["frobnicate"]).status.code(), Some(2));
}
