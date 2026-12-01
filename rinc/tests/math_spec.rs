//! Runs every test case listed in `spec/math.md`.

use rinc::math::{Mode, parse};
use rinc::{MAX_NESTING, Severity};

const SPEC: &str = include_str!("../spec/math.md");

/// The lines of the spec's test-case block.
fn cases() -> Vec<&'static str> {
    let (_, tail) = SPEC.split_once("## Test cases").expect("a test-case section");
    let (_, block) = tail.split_once("```text\n").expect("a test-case block");
    let (block, _) = block.split_once("```").expect("the block's end");
    block.lines().filter(|l| !l.trim().is_empty()).collect()
}

fn check(case: &str) -> Result<(), String> {
    let (src, want) = case.split_once(" ⟶ ").ok_or("no ⟶")?;
    let src = src.replace('⏎', "\n");
    let parsed = parse(&src, Mode::Display);
    let first = |sev| parsed.diagnostics.iter().find(|d| d.severity == sev);
    let describe = |d: &rinc::Diagnostic| match &d.help {
        Some(h) => format!("{}; help: {h}", d.message),
        None => d.message.clone(),
    };
    if let Some(want) = want.strip_prefix("error: ") {
        return match first(Severity::Error) {
            Some(d) if describe(d) == want => Ok(()),
            Some(d) => Err(format!("error `{}`", describe(d))),
            None => Err(format!("no error; parsed {}", parsed.formula.shape())),
        };
    }
    if let Some(d) = first(Severity::Error) {
        return Err(format!("error `{}`", describe(d)));
    }
    let (shape, warning) = match want.split_once("; warning: ") {
        Some((s, w)) => (s, Some(w)),
        None => (want, None),
    };
    let got = parsed.formula.shape();
    if got != shape {
        return Err(format!("parsed {got}"));
    }
    match (warning, first(Severity::Warning)) {
        (None, None) => Ok(()),
        (Some(w), Some(d)) if describe(d) == w => Ok(()),
        (_, Some(d)) => Err(format!("warning `{}`", describe(d))),
        (Some(_), None) => Err("no warning".into()),
    }
}

#[test]
fn spec_cases() {
    let cases = cases();
    assert!(cases.len() > 100, "only {} cases", cases.len());
    let failures: Vec<String> =
        cases.iter().filter_map(|c| check(c).err().map(|e| format!("  {c}\n    got: {e}"))).collect();
    assert!(failures.is_empty(), "{} of {} cases fail:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

#[test]
fn inline_math_has_no_continued_lines() {
    let p = parse("= x", Mode::Inline);
    assert!(!p.is_ok());
    assert!(parse("x = 1", Mode::Inline).is_ok());
}

#[test]
fn spans_point_into_the_source() {
    let src = "a + e^-x^2";
    let p = parse(src, Mode::Inline);
    let d = p.errors().next().unwrap();
    assert_eq!(&src[d.span.clone()], "^");
    let p = parse("@(x) + 1", Mode::Inline);
    assert_eq!(p.diagnostics[0].span, 0..4);
}

#[test]
fn needless_groups_can_be_dropped() {
    use rinc::math::without_needless_groups as w;
    assert_eq!(w("@(a)/@(b)", Mode::Inline), "a/b");
    assert_eq!(w("@(a+b)/@(2)", Mode::Inline), "@(a+b)/2");
    assert_eq!(w("@pi@(r)", Mode::Inline), "@pi r");
    assert_eq!(w("x^@(-1)", Mode::Inline), "x^-1");
    assert_eq!(w("x^@(+)y", Mode::Inline), "x^@(+)y");
}

#[test]
fn any_cut_of_a_case_parses_without_panicking() {
    for case in cases() {
        let src = case.split_once(" ⟶ ").map_or(case, |(s, _)| s).replace('⏎', "\n");
        for (i, _) in src.char_indices() {
            for mode in [Mode::Inline, Mode::Display] {
                let _ = parse(&src[..i], mode);
                let _ = parse(&src[i..], mode);
            }
        }
    }
}

/// `x` in `n` levels of `kinds`, in turn: each an opening and what closes
/// it.
fn nested(n: usize, kinds: &[(&str, &str)]) -> String {
    let open: String = (0..n).map(|k| kinds[k % kinds.len()].0).collect();
    let close: String = (0..n).rev().map(|k| kinds[k % kinds.len()].1).collect();
    format!("{open}x{close}")
}

const LEVELS: [&[(&str, &str)]; 8] = [
    &[("@(", ")")],
    &[("(", ")")],
    &[("@sqrt(", ")")],
    &[("@sum ", "")],
    &[("@root(2, ", ")")],
    &[("", "!")],
    &[("", "'"), ("", "!")],
    &[("@(", ")"), ("(", ")"), ("", "!"), ("[", "]"), ("@sqrt(", ")"), ("@sum ", ""), ("@root(2, ", ")"), ("{", "}")],
];

#[test]
fn formulas_nest_at_most_max_nesting_deep() {
    let too_deep = format!("a formula nests at most {MAX_NESTING} deep");
    for kinds in LEVELS {
        for n in [MAX_NESTING - 1, MAX_NESTING] {
            let src = nested(n, kinds);
            let p = parse(&src, Mode::Display);
            assert_eq!(p.errors().count(), 0, "{src}: {:?}", p.diagnostics);
        }
        let src = nested(MAX_NESTING + 1, kinds);
        let p = parse(&src, Mode::Display);
        let errors: Vec<_> = p.errors().map(|d| d.message.as_str()).collect();
        assert_eq!(errors, [too_deep.as_str()], "{src}");
    }
}

#[test]
fn formulas_nested_thousands_deep_are_an_error_not_a_crash() {
    for kinds in LEVELS {
        let src = nested(10_000, kinds);
        assert_eq!(parse(&src, Mode::Display).errors().count(), 1, "{}", &src[..40]);
    }
}

/// Formulas with many groups, as converters write them, side by side, in
/// lines of operators, nested as deep as allowed, and where the check must
/// look past a group's level. The check for needless groups parses again
/// only a region around each group, so takes time in proportion to the
/// formula: parsing all of it again for each group took 1.8 s for 4,000
/// groups side by side, and four times as long for twice as many.
#[test]
fn needless_groups_are_found_in_time_in_proportion_to_the_formula() {
    use std::time::{Duration, Instant};
    let n = 20_000;
    let deep = format!("{}x{}", "@(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
    let mixed = "@(a+b)/@(c) + x^@(-1) @sum_@(i) @(@(x y) z) * @sqrt(@(a)) - @(@(b)) = @(p, q)";
    let cases = [
        ("side by side", "@(a)".repeat(n), Mode::Inline, n),
        ("a sum", vec!["@(a)"; n].join(" + "), Mode::Inline, n),
        ("a sum of products", vec!["@(a b)"; n].join(" + "), Mode::Inline, n),
        ("differentials", format!("x{}", " @(@dy) x".repeat(n)), Mode::Inline, 0),
        ("differentials ending products", vec!["x @(@dy)"; n].join(" + "), Mode::Inline, n),
        ("signed products", vec!["-@pi@(@d)"; n].join(" + "), Mode::Inline, n),
        ("continued lines", format!("x\n{}", vec!["= @(a)"; n].join("\n")), Mode::Display, n),
        ("one long line", vec!["@(a)"; n].join(" = "), Mode::Display, n),
        ("nested", vec![deep.as_str(); n / MAX_NESTING].join(" + "), Mode::Inline, n),
        ("nested side by side", deep.repeat(n / MAX_NESTING), Mode::Inline, n),
        ("mixed", vec![mixed; n / 10].join(" + "), Mode::Inline, n / 10 * 8),
    ];
    for (name, src, mode, needless) in cases {
        let start = Instant::now();
        let parsed = parse(&src, mode);
        let took = start.elapsed();
        assert!(parsed.is_ok(), "{name}");
        let warnings = parsed.diagnostics.iter().filter(|d| d.severity == Severity::Warning).count();
        assert_eq!(warnings, needless, "{name}");
        assert!(took < Duration::from_secs(5), "{name}: {} bytes took {took:?}", src.len());
    }
}
