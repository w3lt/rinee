//! rinee-bench: measures rinee's base and PR revisions with the base's
//! benchmark suite. See `bench/README.md`.

mod alloc;
#[cfg(test)]
mod alone;
mod harness;
mod lockcheck;
mod orchestrate;
mod os;
mod proto;
mod report;
mod runner;
mod suite;
mod workload;

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use harness::Mode;

#[global_allocator]
static ALLOCATOR: alloc::Counting = alloc::Counting;

const USAGE: &str = "usage:
  rinee-bench list
  rinee-bench child <case> calibrate
  rinee-bench child <case> measure <k> <samples>
  ";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["list"] => list(),
        ["orchestrate", options @ ..] => {
            return match orchestrate::Options::parse(options).and_then(|o| orchestrate::run(&o)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(orchestrate::Error::Usage(problem)) => usage(&problem),
                Err(orchestrate::Error::Failed(problem)) => {
                    eprintln!("rinee-bench: {problem}");
                    ExitCode::FAILURE
                }
            };
        }
        ["child", id, mode @ ..] => match (suite::find(id), mode_of(mode)) {
            (Some(case), Some(mode)) => {
                let mut out = BufWriter::new(io::stdout().lock());
                (case.entry.child)(case.workload, case.scale, mode, &mut out).and_then(|()| out.flush())
            }
            (None, _) => return usage(&format!("no case {id:?}; `rinee-bench list` names them")),
            (_, None) => return usage(&format!("not a mode: {mode:?}")),
        },
        _ => return usage("unknown command"),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rinee-bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn list() -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    for case in suite::cases() {
        writeln!(out, "{}", case.id)?;
    }
    out.flush()
}

fn mode_of(args: &[&str]) -> Option<Mode> {
    match args {
        ["calibrate"] => Some(Mode::Calibrate),
        ["measure", k, samples] => {
            let (k, samples) = (k.parse().ok()?, samples.parse().ok()?);
            (k > 0 && samples > 0).then_some(Mode::Measure { k, samples })
        }
        _ => None,
    }
}

fn usage(problem: &str) -> ExitCode {
    eprintln!("rinee-bench: {problem}\n{USAGE}{}", orchestrate::USAGE);
    ExitCode::from(2)
}
