//! What a child prints for one case, as `key value…` lines, and how the
//! orchestrator reads it back. No JSON: the format is flat and fixed.
//!
//! ```text
//! hash <hex>              fingerprint of the workload's input
//! k <n>                   executions per sample
//! sample <wall> <cpu|->   one line per sample: totals over k executions, ns
//! peak <bytes|->          peak resident memory during one execution
//! alloc <count> <bytes>   totals over k executions
//! outcome ok|failed|varies
//! meta <field> <v>…       distinct values seen, one line per field
//! end
//! ```

use std::io::{self, Write};

use crate::alloc::Counts;

/// Whether the described executions succeeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    /// All of them.
    Ok,
    /// None of them.
    Failed,
    /// Some did, some didn't.
    Varies,
}

impl OutcomeKind {
    pub fn label(self) -> &'static str {
        match self {
            OutcomeKind::Ok => "ok",
            OutcomeKind::Failed => "failed",
            OutcomeKind::Varies => "varies",
        }
    }
}

/// One child's measurements of one case.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildReport {
    pub hash: u64,
    pub k: u64,
    /// Per sample, over `k` executions.
    pub wall_ns: Vec<u64>,
    /// Per sample, over `k` executions; `None` if the clock couldn't be read.
    pub cpu_ns: Option<Vec<u64>>,
    pub peak_rss: Option<u64>,
    /// Over `k` executions.
    pub alloc: Counts,
    pub outcome: OutcomeKind,
    /// Each field's distinct values, in the order first seen.
    pub meta: Vec<(String, Vec<u64>)>,
}

impl ChildReport {
    pub fn write(&self, w: &mut dyn Write) -> io::Result<()> {
        writeln!(w, "hash {:016x}", self.hash)?;
        writeln!(w, "k {}", self.k)?;
        for (i, wall) in self.wall_ns.iter().enumerate() {
            match self.cpu_ns.as_ref().map(|c| c[i]) {
                Some(cpu) => writeln!(w, "sample {wall} {cpu}")?,
                None => writeln!(w, "sample {wall} -")?,
            }
        }
        match self.peak_rss {
            Some(p) => writeln!(w, "peak {p}")?,
            None => writeln!(w, "peak -")?,
        }
        writeln!(w, "alloc {} {}", self.alloc.count, self.alloc.bytes)?;
        writeln!(w, "outcome {}", self.outcome.label())?;
        for (field, values) in &self.meta {
            let values: Vec<String> = values.iter().map(u64::to_string).collect();
            writeln!(w, "meta {field} {}", values.join(" "))?;
        }
        writeln!(w, "end")
    }

    /// Reads a report back. Anything missing, malformed or unknown is an
    /// error: a child that printed it didn't finish as it should.
    pub fn parse(text: &str) -> Result<ChildReport, String> {
        let (mut hash, mut k, mut peak, mut alloc, mut outcome) = (None, None, None, None, None);
        let (mut wall_ns, mut cpu_ns, mut meta) = (Vec::new(), Some(Vec::new()), Vec::new());
        let mut ended = false;
        for line in text.lines() {
            if ended {
                return Err(format!("text after end: {line:?}"));
            }
            let mut words = line.split(' ');
            let key = words.next().unwrap_or_default();
            let rest: Vec<&str> = words.collect();
            match (key, rest.as_slice()) {
                ("hash", [h]) => hash = Some(u64::from_str_radix(h, 16).map_err(|_| bad(line))?),
                ("k", [n]) => k = Some(number(n, line)?),
                ("sample", [wall, cpu]) => {
                    wall_ns.push(number(wall, line)?);
                    cpu_ns = match (cpu_ns, *cpu) {
                        (Some(mut c), cpu) if cpu != "-" => {
                            c.push(number(cpu, line)?);
                            Some(c)
                        }
                        _ => None,
                    };
                }
                ("peak", ["-"]) => peak = Some(None),
                ("peak", [p]) => peak = Some(Some(number(p, line)?)),
                ("alloc", [count, bytes]) => {
                    alloc = Some(Counts { count: number(count, line)?, bytes: number(bytes, line)? })
                }
                ("outcome", ["ok"]) => outcome = Some(OutcomeKind::Ok),
                ("outcome", ["failed"]) => outcome = Some(OutcomeKind::Failed),
                ("outcome", ["varies"]) => outcome = Some(OutcomeKind::Varies),
                ("meta", [field, values @ ..]) if !values.is_empty() => {
                    let values = values.iter().map(|v| number(v, line)).collect::<Result<_, _>>()?;
                    meta.push((field.to_string(), values));
                }
                ("end", []) => ended = true,
                _ => return Err(bad(line)),
            }
        }
        if !ended {
            return Err("missing end".into());
        }
        if wall_ns.is_empty() {
            return Err("missing sample".into());
        }
        Ok(ChildReport {
            hash: hash.ok_or("missing hash")?,
            k: k.ok_or("missing k")?,
            wall_ns,
            cpu_ns,
            peak_rss: peak.ok_or("missing peak")?,
            alloc: alloc.ok_or("missing alloc")?,
            outcome: outcome.ok_or("missing outcome")?,
            meta,
        })
    }
}

/// What a calibrating child prints: the `k` it chose.
pub fn write_k(k: u64, w: &mut dyn Write) -> io::Result<()> {
    writeln!(w, "k {k}")?;
    writeln!(w, "end")
}

pub fn parse_k(text: &str) -> Result<u64, String> {
    match text.lines().collect::<Vec<_>>().as_slice() {
        [k, "end"] => number(k.strip_prefix("k ").ok_or_else(|| bad(k))?, k),
        _ => Err(format!("not a calibration: {text:?}")),
    }
}

fn number(s: &str, line: &str) -> Result<u64, String> {
    s.parse().map_err(|_| bad(line))
}

fn bad(line: &str) -> String {
    format!("unexpected line: {line:?}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::Counts;

    fn report() -> ChildReport {
        ChildReport {
            hash: 0xdead_beef,
            k: 4,
            wall_ns: vec![100, 120],
            cpu_ns: Some(vec![90, 110]),
            peak_rss: Some(4096),
            alloc: Counts { count: 8, bytes: 640 },
            outcome: OutcomeKind::Ok,
            meta: vec![("pages".into(), vec![12]), ("bytes".into(), vec![10, 11])],
        }
    }

    fn text(r: &ChildReport) -> String {
        let mut out = Vec::new();
        r.write(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn round_trips() {
        assert_eq!(ChildReport::parse(&text(&report())).unwrap(), report());
    }

    #[test]
    fn unavailable_readings_round_trip() {
        let r = ChildReport { cpu_ns: None, peak_rss: None, outcome: OutcomeKind::Varies, ..report() };
        assert_eq!(ChildReport::parse(&text(&r)).unwrap(), r);
    }

    #[test]
    fn incomplete_output_is_an_error() {
        let full = text(&report());
        let cut = &full[..full.find("end").unwrap()];
        assert_eq!(ChildReport::parse(cut).unwrap_err(), "missing end");
        assert_eq!(ChildReport::parse("hash 1\nk 1\nend\n").unwrap_err(), "missing sample");
    }

    #[test]
    fn unknown_lines_are_an_error() {
        assert!(ChildReport::parse(&text(&report()).replace("end", "junk 1\nend")).is_err());
    }

    #[test]
    fn calibration_round_trips() {
        let mut out = Vec::new();
        write_k(37, &mut out).unwrap();
        assert_eq!(parse_k(std::str::from_utf8(&out).unwrap()), Ok(37));
        assert!(parse_k("k 3\n").is_err());
    }
}
