//! Computes `COMPILER_ID`, rinc's build identity (design §10.2, U1): a
//! digest of rinc's own sources (`build.rs`, `Cargo.toml` and every file
//! under `src/`), each as its path relative to the package with `/`
//! separators and its contents, in path order.
//!
//! The digest is FNV-1a with 128 bits, written here so rinc keeps no
//! dependency. Its limits, which `rinc/spec/wire.md` repeats:
//!
//! - It is not cryptographic. Two different source trees can share an
//!   identity, by accident with negligible probability, or on purpose,
//!   since it resists no adversary. It guards against mismatched builds,
//!   and never authenticates one.
//! - It covers rinc's sources, not the toolchain, profile or target: the
//!   same sources built by another `rustc` share an identity. Rin's
//!   meaning doesn't depend on them.
//! - A collision can only hide a stale build. It can never admit a payload
//!   of another format, since the descriptor and algorithm checks still
//!   hold.

use std::fs;
use std::path::Path;

/// FNV-1a over 128 bits.
struct Fnv(u128);

impl Fnv {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u128::from(b);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }
}

/// Every file under `dir`, as (path relative to `root`, with `/`).
fn files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            files(root, &path, out);
        } else {
            let rel = path.strip_prefix(root).expect("under the package");
            let parts: Vec<_> = rel.components().map(|c| c.as_os_str().to_str().expect("a UTF-8 path")).collect();
            out.push(parts.join("/"));
        }
    }
}

fn main() {
    // Read as it runs: `env!` would keep the package of whichever checkout
    // built this script first, and cargo reuses it for others sharing the
    // target directory.
    let dir = std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let root = Path::new(&dir);
    let mut paths = vec!["build.rs".to_owned(), "Cargo.toml".to_owned()];
    files(root, &root.join("src"), &mut paths);
    paths.sort();

    let mut h = Fnv(Fnv::OFFSET);
    for p in &paths {
        let contents = fs::read(root.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        // Each file's path and length come before its contents, so no two
        // source trees write the same bytes into the digest.
        h.write(&(p.len() as u64).to_le_bytes());
        h.write(p.as_bytes());
        h.write(&(contents.len() as u64).to_le_bytes());
        h.write(&contents);
    }

    let out = Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("compiler_id.rs");
    fs::write(&out, format!("{:?}\n", h.0.to_le_bytes())).expect("writing compiler_id.rs");
    for p in ["build.rs", "Cargo.toml", "src"] {
        println!("cargo::rerun-if-changed={p}");
    }
}
