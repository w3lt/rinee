//! The conformance vectors the Lean specification generates
//! (`lake exe rin-wire vectors`), read with std only.

use super::ALGORITHM;
use super::codec::{Limits, Weight};
use super::crc32c::crc32c;

/// The lines of vector file `name`, comments left out.
fn vectors(name: &str) -> Vec<Vec<String>> {
    let path = format!("{}/tests/wire/vectors/v{ALGORITHM}/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split(' ').map(str::to_owned).collect())
        .collect()
}

/// Bytes written as lowercase hex, `-` for none.
fn unhex(s: &str) -> Vec<u8> {
    if s == "-" {
        return Vec::new();
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn crc32c_matches_the_vectors() {
    let lines = vectors("crc.txt");
    assert!(lines.len() >= 20);
    for l in lines {
        let [kind, label, message, crc] = l.as_slice() else { panic!("unreadable: {l:?}") };
        assert_eq!(kind, "crc");
        assert_eq!(crc32c(&unhex(message)).to_string(), *crc, "{label}");
    }
}

#[test]
fn crc32c_check_value() {
    assert_eq!(crc32c(b"123456789"), 0xE306_9283);
}

/// Bytes as lowercase hex, `-` for none.
fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".into();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The synthetic schema the vectors are generated for, declared through
/// the same macro as Rin's listing. It uses every constructor.
mod synthetic {
    use crate::wire::codec::{Bits32, Bool, Boxed, Char, Local, Nat, Opt, Seq, Span, Str, Sym, Table};
    use crate::wire::schema::wire;

    pub(super) mod model {
        use std::ops::Range;
        use std::sync::Arc;

        #[derive(Debug, PartialEq)]
        pub enum Item {
            Leaf(u8),
            Ch(char),
            Sp(Range<usize>),
            Word(&'static str),
            Node(Box<Item>),
            Many(Vec<Item>),
            Pair { name: String, next: Option<Box<Item>> },
            Unit,
            Float(f32),
            Flag(bool),
            Big(u64),
            Local(Range<usize>),
            Pt(Point),
            Words(Vec<String>),
        }

        #[derive(Debug, PartialEq)]
        pub struct Point {
            pub x: u16,
            pub y: u16,
        }

        #[derive(Debug, PartialEq)]
        pub struct Doc {
            pub text: Arc<str>,
            pub items: Vec<Item>,
            pub tag: Option<u16>,
        }
    }

    /// The table `words`.
    pub(super) struct Words;

    const WORDS: [&str; 3] = ["alpha", "beta", "gamma"];

    impl Table for Words {
        type T = &'static str;
        const NAME: &str = "words";
        const INDEX: u64 = 0;
        fn names() -> Vec<&'static str> {
            WORDS.to_vec()
        }
        fn get(i: u64) -> Option<&'static str> {
            usize::try_from(i).ok().and_then(|i| WORDS.get(i).copied())
        }
        fn index(v: &&'static str) -> u64 {
            WORDS.iter().position(|w| w == v).unwrap() as u64
        }
    }

    wire! {
        tables [Words];
        root DocRoot for model::Doc { text: Text, items: Seq<Item>, tag: Opt<Nat<u16>> }
        limits { nodes: 1000, depth: 32, alloc: 10000 }
        enum Item for model::Item {
            0 Leaf(n: Nat<u8>),
            1 Ch(c: Char),
            2 Sp(span: Span),
            3 Word(word: Sym<Words>),
            4 Node(item: Boxed<Item>),
            5 Many(items: Seq<Item>),
            6 Pair { name: Str, next: Opt<Boxed<Item>> },
            7 Unit,
            8 Float(f: Bits32),
            9 Flag(b: Bool),
            10 Big(n: Nat<u64>),
            11 Local(span: Local),
            12 Pt(p: Point),
            13 Words(words: Seq<Str>),
        }
        struct Point for model::Point { x: Nat<u16>, y: Nat<u16> }
    }
}

use synthetic::DocRoot;

#[test]
fn payloads_match_the_vectors() {
    let mut cases = 0;
    for l in vectors("payload.txt") {
        match l.as_slice() {
            [kind, n] if kind == "algorithm" => assert_eq!(*n, ALGORITHM.to_string()),
            [kind, d] if kind == "descriptor" => assert_eq!(hex(&DocRoot::descriptor()), *d, "the descriptor"),
            [kind, label, nodes, depth, alloc, payload, verdict @ ..] if kind == "case" => {
                let limits = Limits {
                    nodes: nodes.parse().unwrap(),
                    depth: depth.parse().unwrap(),
                    alloc: alloc.parse().unwrap(),
                };
                let bytes = unhex(payload);
                let got = match DocRoot::decode(&bytes, limits, Weight::Spec) {
                    Ok((doc, (nodes, alloc))) => {
                        assert_eq!(hex(&DocRoot::encode(&doc)), *payload, "{label}: re-encoded");
                        format!("ok {nodes} {alloc}")
                    }
                    Err(e) => format!("err {}", e.class()),
                };
                assert_eq!(got, verdict.join(" "), "{label}");
                cases += 1;
            }
            _ => panic!("unreadable: {l:?}"),
        }
    }
    assert!(cases > 150, "{cases} cases");
}

#[test]
fn frames_match_the_vectors() {
    use super::{Header, MAX_FRAME, MIN_FRAME, frame, unframe};
    let lines = vectors("frame.txt");
    let [kind, algorithm, compiler, descriptor] = lines[0].as_slice() else { panic!("no header") };
    assert_eq!(kind, "header");
    let compiler: [u8; 16] = unhex(compiler).try_into().unwrap();
    let descriptor = unhex(descriptor);
    let h = Header { algorithm: algorithm.parse().unwrap(), compiler, descriptor: &descriptor };
    assert_eq!(lines[1], ["limits".to_owned(), MIN_FRAME.to_string(), MAX_FRAME.to_string()]);
    let mut cases = 0;
    for l in &lines[2..] {
        let [kind, label, bytes, verdict @ ..] = l.as_slice() else { panic!("unreadable: {l:?}") };
        assert_eq!(kind, "frame");
        let bytes = unhex(bytes);
        let got = match unframe(&h, &bytes) {
            Ok(body) => {
                assert_eq!(frame(&h, body), bytes, "{label}: framed again");
                format!("ok {}", hex(body))
            }
            Err(e) => format!("err {}", e.class()),
        };
        assert_eq!(got, verdict.join(" "), "{label}");
        cases += 1;
    }
    assert!(cases >= 14, "{cases} cases");
}

#[test]
fn frames_past_the_limit_are_rejected_by_length() {
    use super::{Error, Header, MAX_FRAME, unframe};
    let h = Header { algorithm: ALGORITHM, compiler: [0; 16], descriptor: &[] };
    // Not rejected for their length, the longest frames go on to the magic.
    assert_eq!(unframe(&h, &vec![0; MAX_FRAME]), Err(Error::Magic));
    assert_eq!(unframe(&h, &vec![0; MAX_FRAME + 1]), Err(Error::Length));
}

#[test]
fn the_compiler_id_is_a_digest() {
    // Not all zeros or a constant pattern: the build script ran.
    let id = super::COMPILER_ID;
    assert!(id.iter().any(|&b| b != id[0]), "{id:?}");
}

/// The least depth limit `text`'s analysis decodes under.
fn depth_needed(text: &str) -> u64 {
    use super::listing::AnalysisRoot;
    let a = crate::analyze(text);
    let payload = AnalysisRoot::encode(&a);
    let fits = |depth| AnalysisRoot::decode(&payload, Limits { depth, ..AnalysisRoot::LIMITS }, Weight::SizeOf).is_ok();
    let (mut lo, mut hi) = (0, 1 << 20);
    assert!(fits(hi));
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if fits(mid) { hi = mid } else { lo = mid }
    }
    hi
}

/// The deepest documents `analyze` reads, at [`MAX_NESTING`](crate::MAX_NESTING),
/// decode with the depth limit to spare: legitimate analyses are never
/// rejected for their depth.
#[test]
fn the_deepest_documents_fit_the_depth_limit_twice() {
    let n = crate::MAX_NESTING;
    let nest = |open: &str, close: &str, inner: &str| format!("{}{inner}{}", open.repeat(n), close.repeat(n));
    let formulas = [
        nest("@sqrt(", ")", "x"),
        nest("-(", ")'_1^2/2 + 1", "x"),
        nest("@sum_(i=1)^n (", ")!", "x"),
        nest("a = -[", "]_x^y'/z + 1", "x"),
        nest("@mat(1, ", "; 2, 3)", "x"),
        format!("x{}", "'".repeat(n)),
    ];
    let list: String = (0..n).map(|i| format!("{}- a\n", "  ".repeat(i))).collect();
    let deflist: String = (0..n).map(|i| format!("{0}T\n{0}: d\n\n", "    ".repeat(i))).collect();
    let quotes = format!("{}x\n", "> ".repeat(n));
    let containers = format!("{}x\n{}", "@callout(note)\n".repeat(n), "@end(callout)\n".repeat(n));
    let styles =
        |inner: &str| format!("{}{inner}{}", "**a *b ~~c ==d [e ".repeat(n / 5), "](u) d== c~~ b* a**".repeat(n / 5));
    let mut deepest = 0;
    for blocks in [&list, &deflist, &quotes, &containers] {
        for f in &formulas {
            // The formula, in styles, in the innermost block.
            let text = format!("{}{}\n", blocks.trim_end_matches(['x', '\n']), styles(&format!("${f}$")));
            deepest = deepest.max(depth_needed(&text));
        }
    }
    let limit = super::listing::AnalysisRoot::LIMITS.depth;
    assert!(deepest > 1200 && 2 * deepest <= limit, "{deepest}");
}

/// A citation in `@format(…)` text holds no `@format(…)` of its own: ones
/// nested so are errors that add no depth, as text and arguments don't nest
/// in turn.
#[test]
fn citations_in_formatted_text_fit_the_depth_limit_twice() {
    let n = crate::MAX_NESTING;
    let formula = format!("${}x{}$", "@sqrt(".repeat(n), ")".repeat(n));
    let styles =
        |inner: &str| format!("{}{inner}{}", "**a *b ~~c ==d [e ".repeat(n / 5), "](u) d== c~~ b* a**".repeat(n / 5));
    let mut cited = formula.clone();
    for _ in 0..n {
        cited = format!("@cite(a, page=@format({}))", styles(&format!("{cited} {formula}")));
    }
    let text = format!("@source(a, type=book, title=\"A\")\n\n{}{}\n", "> ".repeat(n), styles(&cited));
    let too_deep = format!("lists and calls nest at most {n} deep");
    assert!(crate::analyze(text.as_str()).diagnostics().iter().any(|d| d.is_error() && d.message == too_deep));
    let limit = super::listing::AnalysisRoot::LIMITS.depth;
    assert!(2 * depth_needed(&text) <= limit, "{}", depth_needed(&text));
}

/// The deepest payloads the depth limit admits, far deeper than `analyze`
/// nests, decode, validate, compare and drop on a 4 MiB stack in a debug
/// build (they need 3; a release build, under 1), and one level deeper is
/// rejected for its depth.
#[test]
fn the_deepest_payloads_decode_on_a_small_stack() {
    use super::probe::{LEVELS, nested};
    std::thread::Builder::new()
        .stack_size(4 << 20)
        .spawn(move || {
            for (quotes, groups) in [(LEVELS, 0), (0, LEVELS), (LEVELS / 2, LEVELS - LEVELS / 2)] {
                // Compared, not printed: a failure would print the tree.
                let a = nested(quotes, groups);
                assert!(crate::Analysis::decode(&a.encode()).is_ok_and(|d| d == a), "{quotes} {groups}");
                let depth = Err(super::Rejected::Wire(super::Error::Depth));
                assert!(crate::Analysis::decode(&nested(quotes + 1, groups).encode()) == depth, "{quotes}+1");
                assert!(crate::Analysis::decode(&nested(quotes, groups + 1).encode()) == depth, "{groups}+1");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn math_entries_are_named_once_and_found_by_name() {
    use super::codec::Table;
    use super::listing::MathEntries;
    let names = MathEntries::names();
    let unique: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), names.len());
    for i in 0..names.len() as u64 {
        let e = MathEntries::get(i).unwrap();
        assert_eq!(MathEntries::index(&e), i);
    }
    assert_eq!(MathEntries::get(names.len() as u64), None);
}

/// A payload the codec accepts that breaks Rin's invariants is rejected
/// by the validation `decode` runs after it.
#[test]
fn decoded_analyses_are_validated() {
    use crate::ast::BlockKind;
    let mut a = crate::analyze("# Title\n");
    let BlockKind::Heading { level, .. } = &mut a.document.blocks[0].kind else { panic!() };
    *level = 7;
    let span = a.document.blocks[0].span.clone();
    assert_eq!(crate::Analysis::decode(&a.encode()), Err(super::Rejected::Invalid(crate::Invalid::HeadingLevel(span))));
}

#[test]
fn analyses_are_framed_for_this_build() {
    let bytes = crate::analyze("x").encode();
    let body = super::unframe(&super::analysis_header(), &bytes).unwrap();
    assert_eq!(bytes[4..8], super::ALGORITHM.to_le_bytes());
    assert_eq!(bytes[8..24], super::COMPILER_ID);
    let other = super::Header { compiler: [0; 16], ..super::analysis_header() };
    assert_eq!(
        crate::Analysis::decode(&super::frame(&other, body)),
        Err(super::Rejected::Wire(super::Error::Compiler))
    );
}

/// A figure crosses the wire with every argument it may have.
#[test]
fn figures_cross_the_wire() {
    let a = crate::analyze(
        "@img(\"a.png\")\n\n@img(\"b \\\"c\\\".png\", caption=\"B\", width=\"50%\", height=\"2cm\") {#fig-b}\n\n\
         > @img(\"d.png\",\n> caption=@format(A *dog* $x$)) {#fig-d}\n\n@img(\"e.png\", caption=\" \")\n",
    );
    let decoded = crate::Analysis::decode(&a.encode()).unwrap();
    assert_eq!(decoded.document(), a.document());
    assert_eq!(decoded.diagnostics(), a.diagnostics());
}

/// A chart crosses the wire with every argument and series it may have,
/// its scopes too, closed or not.
#[test]
fn charts_cross_the_wire() {
    let src = "@callout(note)\n@title(T *u*)\n@chart(\"s.csv\", x=\"m\", caption=@format(A *b*), xlabel=\"X\", ylabel=\"Y\",\n  \
               width=\"50%\", height=\"4cm\") {#fig-s}\n@bar(\"v\", label=\"V\", color=\"#ff000080\")\n\n\
               @line(\"w\")\n@end(chart)\n@end(callout)\n\n@chart(\"p.csv\", category=\"c\")\n@pie(\"n\")\n@end(chart) x\n\n\
               @chart(\"u.csv\", x=\"m\")\n@bar(\"v\",\n";
    let a = crate::analyze(src);
    let decoded = crate::Analysis::decode(&a.encode()).unwrap();
    assert_eq!(decoded.document(), a.document());
    assert_eq!(decoded.diagnostics(), a.diagnostics());
    assert_eq!(decoded.scopes(), a.scopes());
}

/// Every formula of the corpus, on its own, crosses the wire in a frame
/// whose root text is its source.
#[test]
fn formulas_cross_the_wire() {
    use crate::math::{Mode, Standalone};
    let a = crate::analyze(
        "Inline $x^2 + @alpha_i$ and $(y$.\n\n@math()\na &= b\n  &= @sqrt(c)\n@end(math)\n\n@math()\né = 1\n@end(math)\n",
    );
    let mut formulas = Vec::new();
    crate::ast::each_block(&a.document.blocks, &mut |b| {
        if let crate::ast::BlockKind::MathBlock { math, .. } = &b.kind {
            formulas.push((math.clone(), Mode::Display));
        }
    });
    crate::ast::each_inline(&a.document.blocks, &mut |i| {
        if let crate::ast::InlineKind::Math { math, .. } = &i.kind {
            formulas.push((math.clone(), Mode::Inline));
        }
    });
    assert_eq!(formulas.len(), 4);
    for (math, mode) in formulas {
        let f = Standalone::parse(math.as_str(), mode);
        assert_eq!(Standalone::decode(&f.encode()).as_ref(), Ok(&f), "{math}");
    }
}

#[test]
fn decoded_formulas_are_validated() {
    use crate::math::{Mode, Standalone};
    let mut f = Standalone::parse("x^2", Mode::Inline);
    f.parsed.formula.lines[0].expr.span = 0..4;
    assert_eq!(Standalone::decode(&f.encode()), Err(super::Rejected::Invalid(crate::Invalid::FormulaSpan(0..4))));
    // Off a character: `"é"` is `"`, then é in two bytes.
    let mut f = Standalone::parse("\"é\"", Mode::Inline);
    f.parsed.formula.lines[0].expr.span = 0..2;
    assert_eq!(Standalone::decode(&f.encode()), Err(super::Rejected::Invalid(crate::Invalid::FormulaSpan(0..2))));
}

/// A formula's frame isn't an analysis's, nor the other way round.
#[test]
fn formulas_and_analyses_have_their_own_descriptors() {
    use crate::math::{Mode, Standalone};
    let f = Standalone::parse("x", Mode::Inline).encode();
    assert_eq!(crate::Analysis::decode(&f), Err(super::Rejected::Wire(super::Error::Descriptor)));
    let a = crate::analyze("x").encode();
    assert_eq!(Standalone::decode(&a), Err(super::Rejected::Wire(super::Error::Descriptor)));
}
