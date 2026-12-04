//! The conformance vectors the Lean specification generates
//! (`lake exe rin-wire vectors`), read with std only.

use super::ALGORITHM;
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
