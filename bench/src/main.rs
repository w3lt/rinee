//! rinee-bench: measures rinee's base and PR revisions with the base's
//! benchmark suite. See `bench/README.md`.

mod workload;

fn main() {
    eprintln!("usage: rinee-bench <command>");
    std::process::exit(2);
}
