//! rinee-bench: measures rinee's base and PR revisions with the base's
//! benchmark suite. See `bench/README.md`.

mod alloc;
mod harness;
mod os;
mod proto;
mod workload;

#[global_allocator]
static ALLOCATOR: alloc::Counting = alloc::Counting;

fn main() {
    eprintln!("usage: rinee-bench <command>");
    std::process::exit(2);
}
