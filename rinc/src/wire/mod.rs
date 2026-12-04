//! The wire format: how an [`Analysis`](crate::Analysis) crosses a process
//! boundary as bytes, as `rinc/spec/wire.md` describes and the Lean
//! specification in `rinc/spec/wire` defines and proves.

mod codec;
mod crc32c;
mod listing;
mod schema;

#[cfg(test)]
mod tests;

use std::sync::OnceLock;

pub use codec::Error;
use codec::{Weight, put_nat, put_u32};
use crc32c::crc32c;
use listing::{AnalysisRoot, FormulaRoot};

use crate::math::Standalone;
use crate::{Analysis, Invalid};

/// Why bytes were not taken for an analysis, or a formula.
#[derive(Clone, Debug, PartialEq)]
pub enum Rejected {
    /// They aren't a frame of this build's format for what was asked, or
    /// its payload doesn't decode within the budgets.
    Wire(Error),
    /// They decode to a value that breaks Rin's invariants.
    Invalid(Invalid),
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Wire(e) => write!(f, "not a frame from this build: {e}"),
            Self::Invalid(e) => write!(f, "invalid: {e:?}"),
        }
    }
}

/// The generic level, for `examples/wire_probe.rs` and the differential
/// job against the Lean specification (design §14.4): payloads before
/// framing, and the codec's verdict on one before Rin's validation, under
/// the weight the specification's checker uses.
#[doc(hidden)]
pub mod probe {
    use super::codec::Weight;
    use super::listing::{AnalysisRoot, FormulaRoot};
    use crate::Analysis;

    /// Rin's descriptor.
    pub fn descriptor() -> Vec<u8> {
        AnalysisRoot::descriptor()
    }

    /// The descriptor of a formula on its own.
    pub fn formula_descriptor() -> Vec<u8> {
        FormulaRoot::descriptor()
    }

    /// The payload of `a`: what a frame carries as its body.
    pub fn payload(a: &Analysis) -> Vec<u8> {
        AnalysisRoot::encode(a)
    }

    /// How many quotes and formula groups, together, the deepest analysis
    /// the depth limit admits nests: each takes 6 levels of it.
    pub const LEVELS: usize = 677;

    /// The deepest analyses the depth limit admits, as frames: `$x$`
    /// quoted [`LEVELS`] deep, grouped `LEVELS` deep, and half of each.
    /// `analyze` never nests a tenth as deep; a forged frame can, and a
    /// receiver must decode, use and drop each on the stack it runs on.
    pub fn deepest() -> Vec<Vec<u8>> {
        [(LEVELS, 0), (0, LEVELS), (LEVELS / 2, LEVELS - LEVELS / 2)]
            .into_iter()
            .map(|(quotes, groups)| nested(quotes, groups).encode())
            .collect()
    }

    /// An analysis of `$x$` whose one paragraph is quoted `quotes` deep and
    /// its formula grouped `groups` deep.
    pub(crate) fn nested(quotes: usize, groups: usize) -> Analysis {
        use crate::ast::{Block, BlockKind, Inline, InlineKind};
        use crate::math::ast::{Expr, ExprKind, Formula, Line};
        let mut expr = Expr { kind: ExprKind::Letter('x'), span: 0..1 };
        for _ in 0..groups {
            expr = Expr { kind: ExprKind::Group(Box::new(expr)), span: 0..1 };
        }
        let parsed = crate::math::Parsed {
            formula: Formula { lines: vec![Line { expr, continues: false }] },
            diagnostics: vec![],
        };
        let math = Inline {
            kind: InlineKind::Math { math: "x".into(), content: 1..2, formula: Box::new(parsed) },
            span: 0..3,
        };
        let mut block = Block { kind: BlockKind::Paragraph(vec![math]), span: 0..3 };
        for _ in 0..quotes {
            block = Block { kind: BlockKind::Quote(vec![block]), span: 0..3 };
        }
        let mut a = crate::analyze("$x$");
        a.document.blocks = vec![block];
        a
    }

    /// The codec's verdict on a payload, as the Lean checker prints it:
    /// `ok NODES ALLOC`, or `err CLASS`. An accepted payload must encode
    /// back to its own bytes; `reencoded_differently` says it didn't.
    pub fn verdict(payload: &[u8]) -> String {
        match AnalysisRoot::decode(payload, AnalysisRoot::LIMITS, Weight::Spec) {
            Ok((a, _)) if AnalysisRoot::encode(&a) != payload => "reencoded_differently".into(),
            Ok((_, (nodes, alloc))) => format!("ok {nodes} {alloc}"),
            Err(e) => format!("err {}", e.class()),
        }
    }
}

/// The header of an analysis's frame: this codec, this build and Rin's
/// listing.
fn analysis_header() -> Header<'static> {
    static DESCRIPTOR: OnceLock<Vec<u8>> = OnceLock::new();
    Header { algorithm: ALGORITHM, compiler: COMPILER_ID, descriptor: DESCRIPTOR.get_or_init(AnalysisRoot::descriptor) }
}

/// The header of a formula's frame.
fn formula_header() -> Header<'static> {
    static DESCRIPTOR: OnceLock<Vec<u8>> = OnceLock::new();
    Header { algorithm: ALGORITHM, compiler: COMPILER_ID, descriptor: DESCRIPTOR.get_or_init(FormulaRoot::descriptor) }
}

impl Standalone {
    /// This formula as bytes: one frame, whose root text is its source.
    pub fn encode(&self) -> Vec<u8> {
        frame(&formula_header(), &FormulaRoot::encode(self))
    }

    /// The formula `bytes` encode, checked as
    /// [`Analysis::decode`] checks an analysis.
    pub fn decode(bytes: &[u8]) -> Result<Standalone, Rejected> {
        let body = unframe(&formula_header(), bytes).map_err(Rejected::Wire)?;
        let (formula, _) = FormulaRoot::decode(body, FormulaRoot::LIMITS, Weight::SizeOf).map_err(Rejected::Wire)?;
        formula.validate().map_err(Rejected::Invalid)?;
        Ok(formula)
    }
}

impl Analysis {
    /// This analysis as bytes: one frame (design §10.1).
    pub fn encode(&self) -> Vec<u8> {
        frame(&analysis_header(), &AnalysisRoot::encode(self))
    }

    /// The analysis `bytes` encode, if they are a frame from this build of
    /// rinc whose payload decodes within the budgets and holds Rin's
    /// invariants. Every check runs in full; a matching CRC grants no
    /// trust. A decoded analysis is structurally valid, not necessarily
    /// what [`analyze`](crate::analyze) makes of its text.
    pub fn decode(bytes: &[u8]) -> Result<Analysis, Rejected> {
        let body = unframe(&analysis_header(), bytes).map_err(Rejected::Wire)?;
        let (analysis, _) = AnalysisRoot::decode(body, AnalysisRoot::LIMITS, Weight::SizeOf).map_err(Rejected::Wire)?;
        analysis.validate().map_err(Rejected::Invalid)?;
        Ok(analysis)
    }
}

/// The codec's version: the Lean specification's `ALGORITHM`. Conformance
/// vectors for it live in `tests/wire/vectors/v<ALGORITHM>/`.
pub const ALGORITHM: u32 = 1;

/// This build of rinc's identity: a 128-bit digest of its sources, which
/// `build.rs` computes. Not cryptographic, it guards against mismatched
/// builds and authenticates nothing (design §10.2, U1).
pub(crate) const COMPILER_ID: [u8; 16] = include!(concat!(env!("OUT_DIR"), "/compiler_id.rs"));

/// The longest frame, in bytes: eight times it is at most 2^31 − 1 bits,
/// so CRC-32C detects every error of up to three bits in any frame (Lean:
/// `maxFrame`, `detects_weight_le_three`).
pub(crate) const MAX_FRAME: usize = (1 << 28) - 1;

/// The shortest frame: magic, algorithm, compiler, a one-byte descriptor
/// length, an empty descriptor and body, and the CRC (Lean: `minFrame`).
pub(crate) const MIN_FRAME: usize = 4 + 4 + 16 + 1 + 4;

/// "RINA" (Lean: `magic`).
const MAGIC: &[u8; 4] = b"RINA";

/// What sender and receiver must agree on (Lean: `Header`).
pub(crate) struct Header<'a> {
    /// The codec's version: [`ALGORITHM`].
    pub algorithm: u32,
    /// The compiler's identity.
    pub compiler: [u8; 16],
    /// The schema's descriptor.
    pub descriptor: &'a [u8],
}

impl Header<'_> {
    /// The descriptor's length, as the frame writes it before the
    /// descriptor (Lean: `Header.desc`).
    fn descriptor_len(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put_nat(self.descriptor.len() as u64, &mut out);
        out
    }
}

/// A frame: the header, the body, and the CRC-32C of everything before it
/// (Lean: `frame`).
pub(crate) fn frame(h: &Header<'_>, body: &[u8]) -> Vec<u8> {
    let len = h.descriptor_len();
    let mut out = Vec::with_capacity(4 + 4 + 16 + len.len() + h.descriptor.len() + body.len() + 4);
    out.extend_from_slice(MAGIC);
    put_u32(h.algorithm, &mut out);
    out.extend_from_slice(&h.compiler);
    out.extend_from_slice(&len);
    out.extend_from_slice(h.descriptor);
    out.extend_from_slice(body);
    put_u32(crc32c(&out), &mut out);
    out
}

/// The body of `bytes`, if they are a frame with the header `h`, checked
/// in the order of design §10.1, each failure its own error: the length,
/// the magic, the CRC, the algorithm, the compiler and the descriptor
/// (Lean: `unframe`).
pub(crate) fn unframe<'a>(h: &Header<'_>, bytes: &'a [u8]) -> Result<&'a [u8], Error> {
    if bytes.len() < MIN_FRAME || bytes.len() > MAX_FRAME {
        return Err(Error::Length);
    }
    if !bytes.starts_with(MAGIC) {
        return Err(Error::Magic);
    }
    let (pre, crc) = bytes.split_at(bytes.len() - 4);
    if crc != crc32c(pre).to_le_bytes() {
        return Err(Error::Crc);
    }
    // At least MIN_FRAME − 4 bytes: magic, algorithm and compiler are there.
    let rest = &pre[4..];
    if !rest.starts_with(&h.algorithm.to_le_bytes()) {
        return Err(Error::Algorithm);
    }
    if !rest[4..].starts_with(&h.compiler) {
        return Err(Error::Compiler);
    }
    let rest = &rest[20..];
    let len = h.descriptor_len();
    rest.strip_prefix(len.as_slice()).and_then(|rest| rest.strip_prefix(h.descriptor)).ok_or(Error::Descriptor)
}
