//! The wire format: how an [`Analysis`](crate::Analysis) crosses a process
//! boundary as bytes, as `rinc/spec/wire.md` describes and the Lean
//! specification in `rinc/spec/wire` defines and proves.

mod codec;
mod crc32c;
mod schema;

#[cfg(test)]
mod tests;

/// The codec's version: the Lean specification's `ALGORITHM`. Conformance
/// vectors for it live in `tests/wire/vectors/v<ALGORITHM>/`.
pub const ALGORITHM: u32 = 1;
