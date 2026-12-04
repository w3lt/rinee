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
        const NAME: &'static str = "words";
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
