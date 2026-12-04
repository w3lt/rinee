//! The generic codec (design §11, §12): the schema language's types, their
//! encoding, and the decoder with its budgets. Each function names the Lean
//! definition it implements; `rinc/spec/wire.md` maps them all.
//!
//! A type of the schema language is a *codec*: a marker type implementing
//! [`Codec`] for the Rust type it encodes. The listing (`wire!`) names a
//! codec for every field, so one Rust type can have two encodings, a root
//! span ([`Span`]) and a formula-local one ([`Local`]), and a field whose
//! Rust type disagrees with its codec doesn't compile.

use std::marker::PhantomData;
use std::ops::Range;
use std::sync::Arc;

/// Why bytes were rejected (Lean: `Err` and `FrameErr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The bytes end too early.
    Eof,
    /// A `nat` longer than ten bytes.
    NatTooLong,
    /// A `nat` of 2^64 or more.
    NatOverflow,
    /// A `nat` with a needless zero byte at its end.
    NatNonMinimal,
    /// A `nat` above its type's maximum.
    NatAboveMax,
    BadBool,
    /// A `char` that isn't a Unicode scalar value.
    BadChar,
    BadUtf8,
    /// A span that isn't a range of the root text on character boundaries.
    BadSpan,
    /// A symbol past its table.
    BadSymbol,
    /// An option's byte other than 0 or 1.
    BadOpt,
    /// A sum's tag with no alternative.
    BadTag,
    /// A sequence longer than the bytes left could hold.
    CountTooLarge,
    /// The node budget is spent.
    Nodes,
    /// The allocation budget is spent.
    Alloc,
    /// Nested deeper than the depth limit.
    Depth,
    /// Bytes after the root value.
    Trailing,
    /// A frame longer than `MAX_FRAME`, or shorter than the shortest.
    Length,
    /// A frame that doesn't start with `RINA`.
    Magic,
    /// A frame whose CRC doesn't match its bytes.
    Crc,
    /// A frame of another codec version.
    Algorithm,
    /// A frame from another build of rinc.
    Compiler,
    /// A frame of another schema.
    Descriptor,
}

impl Error {
    /// Its class, as the Lean specification's vectors name it.
    pub fn class(self) -> &'static str {
        match self {
            Self::Eof => "eof",
            Self::NatTooLong => "nat_too_long",
            Self::NatOverflow => "nat_overflow",
            Self::NatNonMinimal => "nat_non_minimal",
            Self::NatAboveMax => "nat_above_max",
            Self::BadBool => "bad_bool",
            Self::BadChar => "bad_char",
            Self::BadUtf8 => "bad_utf8",
            Self::BadSpan => "bad_span",
            Self::BadSymbol => "bad_symbol",
            Self::BadOpt => "bad_opt",
            Self::BadTag => "bad_tag",
            Self::CountTooLarge => "count_too_large",
            Self::Nodes => "nodes",
            Self::Alloc => "alloc",
            Self::Depth => "depth",
            Self::Trailing => "trailing",
            Self::Length => "length",
            Self::Magic => "magic",
            Self::Crc => "crc",
            Self::Algorithm => "algorithm",
            Self::Compiler => "compiler",
            Self::Descriptor => "descriptor",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.class())
    }
}

/// A type of the schema language (Lean: `Ty`), as the descriptor writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ty {
    Nat(u64),
    Bool,
    Char,
    Bits32,
    Str,
    Span,
    Symbol(u64),
    Seq(Box<Ty>),
    Opt(Box<Ty>),
    Box(Box<Ty>),
    Prod(Vec<Ty>),
    Sum(Vec<Ty>),
    Ref(u64),
}

/// The limits a decoder enforces (Lean: `Limits`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Value nodes, sequence elements counted too.
    pub nodes: u64,
    /// Nesting of type constructors.
    pub depth: u64,
    /// Allocation units, under the weight.
    pub alloc: u64,
}

/// The weight of a type: what allocating one of it charges (Lean: the
/// decoder's parameter `w`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Weight {
    /// Its size in memory on this platform: what decoding allocates.
    SizeOf,
    /// Its minimum encoded size plus one: the weight of the Lean
    /// specification's vectors and of the differential job.
    #[cfg_attr(not(test), expect(dead_code, reason = "wire_probe, which weighs this way too, is added later"))]
    Spec,
}

/// What a decoding charged: nodes, allocation units.
pub(crate) type Usage = (u64, u64);

/// The largest value a `nat` may carry (Lean: `natLimit`).
const NAT_LIMIT: u64 = u64::MAX;

/// A `nat` in canonical LEB128: 7 bits a byte, low bits first, the top bit
/// set on every byte but the last (Lean: `encNat`).
pub(crate) fn put_nat(mut n: u64, out: &mut Vec<u8>) {
    while n >= 0x80 {
        out.push((n & 0x7F) as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// 32 bits, little-endian (Lean: `encU32`).
pub(crate) fn put_u32(n: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(&n.to_le_bytes());
}

/// A string: its length, then its bytes (Lean: `enc` of `str`).
pub(crate) fn put_str(s: &str, out: &mut Vec<u8>) {
    put_nat(s.len() as u64, out);
    out.extend_from_slice(s.as_bytes());
}

/// The decoder's state: the bytes not yet read, the root text spans are
/// checked against, and the budgets charged so far (Lean: `Ctx` and `St`).
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
    txt: &'a str,
    limits: Limits,
    weight: Weight,
    nodes: u64,
    alloc: u64,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8], limits: Limits, weight: Weight) -> Self {
        Self { rest: bytes, txt: "", limits, weight, nodes: 0, alloc: 0 }
    }

    /// The next byte (Lean: `byte`).
    fn byte(&mut self) -> Result<u8, Error> {
        let (&b, rest) = self.rest.split_first().ok_or(Error::Eof)?;
        self.rest = rest;
        Ok(b)
    }

    /// The next `n` bytes (Lean: `take`).
    fn take(&mut self, n: u64) -> Result<&'a [u8], Error> {
        let n = usize::try_from(n).ok().filter(|&n| n <= self.rest.len()).ok_or(Error::Eof)?;
        let (taken, rest) = self.rest.split_at(n);
        self.rest = rest;
        Ok(taken)
    }

    /// How many bytes are left (Lean: `left`).
    fn left(&self) -> u64 {
        self.rest.len() as u64
    }

    /// Charges `k` nodes, if the limit allows (Lean: `chargeNodes`).
    fn charge_nodes(&mut self, k: u64) -> Result<(), Error> {
        self.nodes = self.nodes.checked_add(k).filter(|&n| n <= self.limits.nodes).ok_or(Error::Nodes)?;
        Ok(())
    }

    /// Charges `k` allocation units, if the limit allows (Lean:
    /// `chargeAlloc`).
    fn charge_alloc(&mut self, k: u64) -> Result<(), Error> {
        self.alloc = self.alloc.checked_add(k).filter(|&a| a <= self.limits.alloc).ok_or(Error::Alloc)?;
        Ok(())
    }

    /// Charges `n` of `C`'s allocations: `n × w(C)`.
    fn charge_alloc_of<C: Codec>(&mut self, n: u64) -> Result<(), Error> {
        let w = match self.weight {
            Weight::SizeOf => size_of::<C::T>() as u64,
            Weight::Spec => C::MIN + 1,
        };
        self.charge_alloc(n.checked_mul(w).ok_or(Error::Alloc)?)
    }

    /// A canonical LEB128 `nat`: at most ten bytes, minimal, below 2^64
    /// (Lean: `readNat`, `natLoop`).
    pub(crate) fn read_nat(&mut self) -> Result<u64, Error> {
        let mut acc = 0u64;
        let mut shift = 0;
        // `k` more bytes may follow the next; the tenth (at `k = 0`) may
        // only be 0 or 1, else the value would reach 2^64.
        let mut k = 9;
        loop {
            let b = self.byte()?;
            let low = u64::from(b & 0x7F);
            if b < 0x80 {
                if shift > 0 && low == 0 {
                    return Err(Error::NatNonMinimal);
                }
                if k == 0 && low > 1 {
                    return Err(Error::NatOverflow);
                }
                return Ok(acc + (low << shift));
            }
            if k == 0 {
                return Err(Error::NatTooLong);
            }
            acc += low << shift;
            shift += 7;
            k -= 1;
        }
    }

    /// A value of a type nested at most `d` deep: one node and one level
    /// charged, then `step` (Lean: `decodeValue`).
    pub(crate) fn enter<T>(
        &mut self,
        d: u64,
        step: impl FnOnce(&mut Self, u64) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let d = d.checked_sub(1).ok_or(Error::Depth)?;
        self.charge_nodes(1)?;
        step(self, d)
    }

    /// A value of `C`, nested at most `d` deep (Lean: `decodeValue`).
    pub(crate) fn value<C: Codec>(&mut self, d: u64) -> Result<C::T, Error> {
        self.enter(d, C::step)
    }

    /// The root value, its parts read by `parts`, with no byte after it
    /// (Lean: `decodeRoot`, then `decodePayload`'s check).
    pub(crate) fn root<T>(
        mut self,
        parts: impl FnOnce(&mut Self, u64) -> Result<T, Error>,
    ) -> Result<(T, Usage), Error> {
        let v = self.enter(self.limits.depth, parts)?;
        if !self.rest.is_empty() {
            return Err(Error::Trailing);
        }
        Ok((v, (self.nodes, self.alloc)))
    }
}

/// A type of the schema language: how a value of `T` is written and read.
pub(crate) trait Codec {
    /// The Rust type it encodes.
    type T;
    /// The fewest bytes a value takes (Lean: `minSize`).
    const MIN: u64;
    /// The type, as the descriptor writes it.
    fn ty() -> Ty;
    /// A value's bytes (Lean: `enc`).
    fn put(v: &Self::T, out: &mut Vec<u8>);
    /// A value past its own node, what is nested read at most `d` deep
    /// (Lean: `decodeStep`).
    fn step(r: &mut Reader<'_>, d: u64) -> Result<Self::T, Error>;
}

/// An unsigned integer, at most its Rust type's maximum: `nat(max)`.
pub(crate) struct Nat<T>(PhantomData<T>);

macro_rules! nat {
    ($($t:ty => $max:expr),* $(,)?) => {$(
        impl Codec for Nat<$t> {
            type T = $t;
            const MIN: u64 = 1;
            fn ty() -> Ty {
                Ty::Nat($max)
            }
            fn put(v: &$t, out: &mut Vec<u8>) {
                put_nat(*v as u64, out);
            }
            fn step(r: &mut Reader<'_>, _: u64) -> Result<$t, Error> {
                let n = r.read_nat()?;
                if n > $max {
                    return Err(Error::NatAboveMax);
                }
                <$t>::try_from(n).map_err(|_| Error::NatAboveMax)
            }
        }
    )*};
}

// `usize` is a `u64` on the wire, whatever the platform: the descriptor
// holds no platform-dependent value.
nat!(u8 => u8::MAX.into(), u16 => u16::MAX.into(), u32 => u32::MAX.into(), u64 => NAT_LIMIT, usize => NAT_LIMIT);

/// `bool`: one byte, 0 or 1.
pub(crate) struct Bool;

impl Codec for Bool {
    type T = bool;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Bool
    }
    fn put(v: &bool, out: &mut Vec<u8>) {
        out.push(u8::from(*v));
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<bool, Error> {
        match r.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::BadBool),
        }
    }
}

/// `char`: a Unicode scalar value, as a `nat`.
pub(crate) struct Char;

impl Codec for Char {
    type T = char;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Char
    }
    fn put(v: &char, out: &mut Vec<u8>) {
        put_nat(u64::from(*v), out);
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<char, Error> {
        // Lean: `scalar`.
        let c = r.read_nat()?;
        u32::try_from(c).ok().and_then(char::from_u32).ok_or(Error::BadChar)
    }
}

/// `bits32`: an `f32`'s 32 bits, little-endian.
pub(crate) struct Bits32;

impl Codec for Bits32 {
    type T = f32;
    const MIN: u64 = 4;
    fn ty() -> Ty {
        Ty::Bits32
    }
    fn put(v: &f32, out: &mut Vec<u8>) {
        put_u32(v.to_bits(), out);
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<f32, Error> {
        let b = [r.byte()?, r.byte()?, r.byte()?, r.byte()?];
        Ok(f32::from_bits(u32::from_le_bytes(b)))
    }
}

/// A string's bytes, charged before they are taken, then checked to be
/// UTF-8 (Lean: `decodeStep` of `str`, `validUtf8`).
fn read_str<'a>(r: &mut Reader<'a>) -> Result<&'a str, Error> {
    let n = r.read_nat()?;
    r.charge_alloc(n)?;
    let bytes = r.take(n)?;
    std::str::from_utf8(bytes).map_err(|_| Error::BadUtf8)
}

/// `str`: its length, then UTF-8.
pub(crate) struct Str;

impl Codec for Str {
    type T = String;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Str
    }
    fn put(v: &String, out: &mut Vec<u8>) {
        put_str(v, out);
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<String, Error> {
        read_str(r).map(String::from)
    }
}

/// The root text: a `str` that the spans of the root's other parts refer
/// to. Only a root's first part is one.
pub(crate) struct Text;

impl Codec for Text {
    type T = Arc<str>;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Str
    }
    fn put(v: &Arc<str>, out: &mut Vec<u8>) {
        put_str(v, out);
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<Arc<str>, Error> {
        let txt = read_str(r)?;
        // Lean: `withTxt`, around the root's other parts.
        r.txt = txt;
        Ok(Arc::from(txt))
    }
}

/// `span`: a range of the root text, on character boundaries (Lean:
/// `validSpan`).
pub(crate) struct Span;

impl Codec for Span {
    type T = Range<usize>;
    const MIN: u64 = 2;
    fn ty() -> Ty {
        Ty::Span
    }
    fn put(v: &Range<usize>, out: &mut Vec<u8>) {
        put_nat(v.start as u64, out);
        put_nat(v.end as u64, out);
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<Range<usize>, Error> {
        let a = r.read_nat()?;
        let b = r.read_nat()?;
        // Compared as `u64` against the text's length, then converted.
        if a > b || b > r.txt.len() as u64 {
            return Err(Error::BadSpan);
        }
        let (a, b) = (a as usize, b as usize);
        if !r.txt.is_char_boundary(a) || !r.txt.is_char_boundary(b) {
            return Err(Error::BadSpan);
        }
        Ok(a..b)
    }
}

/// A range of some other text than the root's, such as a formula's
/// source: `prod [nat, nat]`, which Rin's validation checks.
pub(crate) struct Local;

impl Codec for Local {
    type T = Range<usize>;
    const MIN: u64 = 2;
    fn ty() -> Ty {
        Ty::Prod(vec![Nat::<usize>::ty(), Nat::<usize>::ty()])
    }
    fn put(v: &Range<usize>, out: &mut Vec<u8>) {
        put_nat(v.start as u64, out);
        put_nat(v.end as u64, out);
    }
    fn step(r: &mut Reader<'_>, d: u64) -> Result<Range<usize>, Error> {
        Ok(r.value::<Nat<usize>>(d)?..r.value::<Nat<usize>>(d)?)
    }
}

/// A symbol table of the descriptor: its names, in order, and the values
/// they stand for.
pub(crate) trait Table {
    type T;
    /// Its name in the descriptor.
    const NAME: &'static str;
    /// Its place among the listing's tables.
    const INDEX: u64;
    /// Every name, in order.
    fn names() -> Vec<&'static str>;
    /// The value of index `i`, if there is one.
    fn get(i: u64) -> Option<Self::T>;
    /// The index of `v`.
    fn index(v: &Self::T) -> u64;
}

/// `symbol(t)`: an index into table `t`.
pub(crate) struct Sym<T>(PhantomData<T>);

impl<T: Table> Codec for Sym<T> {
    type T = T::T;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Symbol(T::INDEX)
    }
    fn put(v: &T::T, out: &mut Vec<u8>) {
        put_nat(T::index(v), out);
    }
    fn step(r: &mut Reader<'_>, _: u64) -> Result<T::T, Error> {
        let i = r.read_nat()?;
        T::get(i).ok_or(Error::BadSymbol)
    }
}

/// `seq`: a count, then the elements. The count is rejected early if the
/// bytes left can't hold it; the budgets are charged for every element
/// before any is read.
pub(crate) struct Seq<C>(PhantomData<C>);

impl<C: Codec> Codec for Seq<C> {
    type T = Vec<C::T>;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Seq(Box::new(C::ty()))
    }
    fn put(v: &Vec<C::T>, out: &mut Vec<u8>) {
        put_nat(v.len() as u64, out);
        v.iter().for_each(|x| C::put(x, out));
    }
    fn step(r: &mut Reader<'_>, d: u64) -> Result<Vec<C::T>, Error> {
        let n = r.read_nat()?;
        if C::MIN > 0 && r.left() / C::MIN < n {
            return Err(Error::CountTooLarge);
        }
        r.charge_nodes(n)?;
        r.charge_alloc_of::<C>(n)?;
        // Charged: `n` is within the node limit.
        let mut items = Vec::with_capacity(usize::try_from(n).map_err(|_| Error::Nodes)?);
        for _ in 0..n {
            items.push(r.value::<C>(d)?);
        }
        Ok(items)
    }
}

/// `opt`: byte 0, or byte 1 and the value.
pub(crate) struct Opt<C>(PhantomData<C>);

impl<C: Codec> Codec for Opt<C> {
    type T = Option<C::T>;
    const MIN: u64 = 1;
    fn ty() -> Ty {
        Ty::Opt(Box::new(C::ty()))
    }
    fn put(v: &Option<C::T>, out: &mut Vec<u8>) {
        match v {
            None => out.push(0),
            Some(x) => {
                out.push(1);
                C::put(x, out);
            }
        }
    }
    fn step(r: &mut Reader<'_>, d: u64) -> Result<Option<C::T>, Error> {
        match r.byte()? {
            0 => Ok(None),
            1 => r.value::<C>(d).map(Some),
            _ => Err(Error::BadOpt),
        }
    }
}

/// `box`: a separate allocation, charged before what it holds is read;
/// encoded exactly as what it holds.
pub(crate) struct Boxed<C>(PhantomData<C>);

impl<C: Codec> Codec for Boxed<C> {
    type T = Box<C::T>;
    const MIN: u64 = C::MIN;
    fn ty() -> Ty {
        Ty::Box(Box::new(C::ty()))
    }
    fn put(v: &Box<C::T>, out: &mut Vec<u8>) {
        C::put(v, out);
    }
    fn step(r: &mut Reader<'_>, d: u64) -> Result<Box<C::T>, Error> {
        r.charge_alloc_of::<C>(1)?;
        r.value::<C>(d).map(Box::new)
    }
}

/// A pair: `prod [A, B]`.
pub(crate) struct Pair<A, B>(PhantomData<(A, B)>);

impl<A: Codec, B: Codec> Codec for Pair<A, B> {
    type T = (A::T, B::T);
    const MIN: u64 = A::MIN + B::MIN;
    fn ty() -> Ty {
        Ty::Prod(vec![A::ty(), B::ty()])
    }
    fn put((a, b): &(A::T, B::T), out: &mut Vec<u8>) {
        A::put(a, out);
        B::put(b, out);
    }
    fn step(r: &mut Reader<'_>, d: u64) -> Result<(A::T, B::T), Error> {
        Ok((r.value::<A>(d)?, r.value::<B>(d)?))
    }
}

/// The place of `name` in `names` (a named type's `ref`).
pub(crate) const fn index(names: &[&str], name: &str) -> u64 {
    let mut i = 0;
    while i < names.len() {
        let (a, b) = (names[i].as_bytes(), name.as_bytes());
        if a.len() == b.len() {
            let mut j = 0;
            while j < a.len() && a[j] == b[j] {
                j += 1;
            }
            if j == a.len() {
                return i as u64;
            }
        }
        i += 1;
    }
    panic!("no such named type")
}

/// A type, as a value of the meta-schema's `ty` (Lean: `tyVal`).
fn put_ty(t: &Ty, out: &mut Vec<u8>) {
    let list = |tag, ts: &[Ty], out: &mut Vec<u8>| {
        put_nat(tag, out);
        put_nat(ts.len() as u64, out);
        ts.iter().for_each(|t| put_ty(t, out));
    };
    match t {
        Ty::Nat(m) => {
            put_nat(0, out);
            put_nat(*m, out);
        }
        Ty::Bool => put_nat(1, out),
        Ty::Char => put_nat(2, out),
        Ty::Bits32 => put_nat(3, out),
        Ty::Str => put_nat(4, out),
        Ty::Span => put_nat(5, out),
        Ty::Symbol(i) => {
            put_nat(6, out);
            put_nat(*i, out);
        }
        Ty::Seq(t) => {
            put_nat(7, out);
            put_ty(t, out);
        }
        Ty::Opt(t) => {
            put_nat(8, out);
            put_ty(t, out);
        }
        Ty::Box(t) => {
            put_nat(9, out);
            put_ty(t, out);
        }
        Ty::Prod(ts) => list(10, ts, out),
        Ty::Sum(ts) => list(11, ts, out),
        Ty::Ref(i) => {
            put_nat(12, out);
            put_nat(*i, out);
        }
    }
}

/// A schema's descriptor: the schema, as a payload of the meta-schema
/// whose root text is empty (Lean: `desc`, `schemaVal`).
pub(crate) fn descriptor(types: &[(&str, Ty)], tables: &[(&str, Vec<&str>)], root: &Ty, limits: Limits) -> Vec<u8> {
    let mut out = Vec::new();
    put_str("", &mut out);
    put_nat(types.len() as u64, &mut out);
    for (name, t) in types {
        put_str(name, &mut out);
        put_ty(t, &mut out);
    }
    put_nat(tables.len() as u64, &mut out);
    for (name, names) in tables {
        put_str(name, &mut out);
        put_nat(names.len() as u64, &mut out);
        names.iter().for_each(|n| put_str(n, &mut out));
    }
    put_ty(root, &mut out);
    for n in [limits.nodes, limits.depth, limits.alloc] {
        put_nat(n, &mut out);
    }
    out
}
