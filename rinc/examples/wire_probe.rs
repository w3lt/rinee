//! The Rust side of the differential job against the Lean specification
//! (design §14.4), with std only:
//!
//! ```text
//! wire_probe descriptor               Rin's descriptor, in hex
//! wire_probe formula-descriptor       a formula frame's descriptor, in hex
//! wire_probe payloads FILE...         each file's analysis as a payload,
//!                                     then deterministic mutations of it
//! wire_probe verdicts PAYLOADS        the codec's verdict on each payload
//! ```
//!
//! `payloads` writes `descriptor HEX` and `payload LABEL HEX` lines, which
//! `lake exe rin-wire diff` reads too; both print `LABEL VERDICT` lines,
//! which must be equal. The comparison is at the generic level: Rin's
//! validation doesn't run.

use std::process::ExitCode;

use rinc::wire::probe;

/// How many mutants each payload has.
const MUTANTS: u64 = 64;

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".into();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s == "-" {
        return Some(Vec::new());
    }
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// A deterministic generator: xorshift64*.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// The `k`th mutant of `p`: a bit flipped, a byte set, inserted or
/// deleted, or the bytes cut short.
fn mutant(p: &[u8], k: u64) -> Vec<u8> {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15 ^ (k + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ p.len() as u64);
    let mut m = p.to_vec();
    let at = r.below(m.len());
    match k % 5 {
        0 if !m.is_empty() => m[at] ^= 1 << r.below(8),
        1 if !m.is_empty() => m[at] = r.next() as u8,
        2 => m.insert(at, r.next() as u8),
        3 if !m.is_empty() => {
            m.remove(at);
        }
        _ => m.truncate(at),
    }
    m
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("descriptor") => println!("{}", hex(&probe::descriptor())),
        Some("formula-descriptor") => println!("{}", hex(&probe::formula_descriptor())),
        Some("payloads") => {
            println!("descriptor {}", hex(&probe::descriptor()));
            for path in &args[1..] {
                let text = match std::fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("{path}: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                // A label is one token of a line split on spaces.
                let stem =
                    std::path::Path::new(path).file_stem().map_or("doc".into(), std::ffi::OsStr::to_string_lossy);
                let name = stem.replace(char::is_whitespace, "_");
                let p = probe::payload(&rinc::analyze(text.replace("\r\n", "\n")));
                println!("payload {name} {}", hex(&p));
                for k in 0..MUTANTS {
                    println!("payload {name}~{k} {}", hex(&mutant(&p, k)));
                }
            }
        }
        Some("verdicts") if args.len() == 2 => {
            let text = match std::fs::read_to_string(&args[1]) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}: {e}", args[1]);
                    return ExitCode::FAILURE;
                }
            };
            for line in text.lines().filter(|l| !l.is_empty()) {
                let parts: Vec<&str> = line.split(' ').collect();
                match parts.as_slice() {
                    ["descriptor", d] if unhex(d) == Some(probe::descriptor()) => {}
                    ["descriptor", _] => {
                        eprintln!("payloads of another descriptor");
                        return ExitCode::FAILURE;
                    }
                    ["payload", label, p] => match unhex(p) {
                        Some(p) => println!("{label} {}", probe::verdict(&p)),
                        None => {
                            eprintln!("{label}: not hex");
                            return ExitCode::FAILURE;
                        }
                    },
                    _ => {
                        eprintln!("unreadable line: {line}");
                        return ExitCode::FAILURE;
                    }
                }
            }
        }
        _ => {
            eprintln!("usage: wire_probe (descriptor | formula-descriptor | payloads FILE... | verdicts PAYLOADS)");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
