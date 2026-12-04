# The wire format

An [`Analysis`](../src/analysis.rs) crosses a process boundary as one
*frame*: Rinee's frontend analyzes a document and sends the frame, and the
backend exports or prints from it without parsing the text again. A
formula to typeset on its own, a
[`math::Standalone`](../src/math/mod.rs), is a frame of its own.

The format is specified in Lean, in [`wire/`](wire): its definitions are
the format, and its theorems are what the Rust implementation relies on.
This document says what the format is, what is proved about it, and which
Rust function implements each Lean definition.

## Layers

```
frame        magic, ALGORITHM, COMPILER_ID, descriptor, body, CRC-32C
payload      the body: the root value, encoded by the generic codec
validation   Rin's own invariants, checked on the decoded analysis
```

1. **The frame** says which codec, which build of rinc and which schema
   wrote the payload, and carries a CRC-32C of everything before it.
2. **The generic codec** encodes values of any schema of the schema
   language. It knows nothing of Rin. It decodes under budgets that bound
   its work and memory for any input, accepted or rejected.
3. **Rin's listing** is one schema: every type an analysis holds, with
   the codec of each field. Its *descriptor* is that schema, encoded.
4. **Rin's validation** (`Analysis::validate`) checks what the generic
   codec can't express, such as spans of children inside their parents.
   A decoded analysis is structurally valid; it isn't necessarily what
   `analyze` would make of its text, and nothing needs it to be.

## The frame

```
magic        "RINA"                        4 bytes
algorithm    ALGORITHM (u32 LE)            the codec's version
compiler     COMPILER_ID (16 bytes)        this build of rinc
descriptor   nat length + bytes            the schema's descriptor
body         the payload                   to the end, less 4
crc          CRC-32C (u32 LE)              over every byte before it
```

The transport gives the frame's length. `unframe` checks, in this order,
each failure its own error:

1. the length is from 29 bytes (the shortest frame) to `MAX_FRAME` =
   2^28 − 1;
2. the magic;
3. the CRC;
4. the algorithm;
5. the compiler identity;
6. the descriptor, byte for byte against the receiver's own.

Then the body is decoded under the listing's budgets, rejecting any byte
after the root value, and the analysis is validated. A matching CRC
grants no trust: every later check runs in full.

### Three kinds of compatibility

- **The codec** (primitive encodings, framing, budgets, CRC) is
  `ALGORITHM`. Any change to what the Lean specification encodes or
  accepts bumps it, and its vectors are regenerated under
  `rinc/tests/wire/vectors/v<ALGORITHM>/`.
- **The schema** (types, field order, field types, tags, symbol tables,
  limits) is the descriptor, compared byte for byte. It is generated from
  the same listing as the codec, so it can't disagree with it, and it
  holds nothing platform-dependent.
- **What rinc means** under an unchanged schema (how spans, numbers or
  references are computed) is `COMPILER_ID`.

### `COMPILER_ID` and its limits

`rinc/build.rs` computes it, with no dependency: FNV-1a over 128 bits of
rinc's own sources (`build.rs`, `Cargo.toml` and every file under
`src/`), each as its path relative to the package, with `/` separators,
and its contents, in path order. Semantics has no canonical description,
so this is the one place a digest stands in for an exact check:

- It is **not cryptographic**. Two different source trees can share an
  identity: by accident, with negligible probability, or on purpose,
  since it resists no adversary. It guards against mismatched builds and
  never authenticates one.
- It covers rinc's sources, **not the toolchain, profile or target**:
  the same sources built with another `rustc` share an identity. Rin's
  meaning doesn't depend on them.
- A collision can only **hide a stale build**. It can never admit a
  payload of another format, since the descriptor and algorithm checks
  still hold.

The frontend and backend ship from one build, so in practice these checks
catch development mismatches, such as a stale wasm under `trunk serve`.

## The schema language

```
Ty ::= nat(max)   unsigned, max < 2^64
     | bool
     | char       Unicode scalar value
     | bits32     32 raw bits (an f32's to_bits)
     | str        UTF-8 string
     | span       (start, end) into the root text
     | symbol(t)  index into the descriptor's table t
     | seq Ty | opt Ty
     | box Ty     a separate allocation; encoded exactly as Ty
     | prod [Ty]  in order
     | sum [Ty]   tagged
     | ref Name   named type, for recursion
Schema = (named types, symbol tables, root, limits)
```

A schema is **well formed** when its references and symbols resolve, each
`sum` has an alternative, maxima are below 2^64, every name is UTF-8, the
root is a `prod` whose first part is `str` (the root text, which every
`span` refers to), and the node and depth limits are positive.

| Type | Encoding |
|---|---|
| `nat` | unsigned LEB128, canonical: minimal, at most 10 bytes, below 2^64, at most `max` |
| `bool` | one byte, 0 or 1 |
| `char` | a `nat` that is a Unicode scalar value |
| `bits32` | 4 bytes, little-endian |
| `str` | a `nat` length, then UTF-8 |
| `span` | two `nat`s: start ≤ end ≤ the root text's length, both on character boundaries |
| `symbol` | a `nat` below the table's size |
| `seq` | a `nat` count, then the elements |
| `opt` | byte 0, or byte 1 and the value |
| `box T` | as `T` |
| `prod` | its parts, one after the other |
| `sum` | a `nat` tag, then the alternative |

The **descriptor** is the schema itself, encoded by this codec under a
fixed meta-schema, with an empty root text.

### Budgets

Decoding charges before it builds or allocates anything:

- **nodes:** every value one, and a sequence its count before any element
  is read;
- **depth:** every value one level; a value at no level left fails;
- **allocation:** a sequence of *n* elements *n × w(element)*, a box
  *w(type)*, a string its length, all before reading what they hold.

The weight *w* is a parameter. Rust's decoder uses `size_of` on its own
platform; the vectors and the differential job use a type's minimum
encoded size plus one. A count larger than the bytes left could hold, at
the element's minimum size, is rejected at once when that size is
positive; the budgets are what guarantee the bounds.

## Rin's listing

[`listing.rs`](../src/wire/listing.rs) names every type of an analysis
and the codec of each field. It has two roots, sharing its named types and
its table but each with a descriptor of its own, so neither frame decodes
as the other: an analysis, whose root text is the document, and a
`Standalone` formula, whose root text is the formula's source exactly as
rinc parsed it (a display formula's lines joined with `\n`), followed by
its mode and its `math::Parsed`. A `struct` is a `prod` of its fields; an
`enum` is a `sum` whose alternative *tag* is the `prod` of the variant's
fields. The generated encoder destructures without `..` and matches
without a wildcard, and the decoder builds every field, so a field or
variant the listing doesn't name, or names with a codec of another Rust
type, doesn't compile.

- Spans of the document are `span`s, which the codec checks against the
  analysis's text.
- Spans inside a formula, the formula's diagnostics' included, are
  offsets into the formula's own source. They are `prod [nat, nat]`
  (`Local`), which Rin's validation checks against that source: in an
  analysis, the source the tree records; in a formula's frame, its root
  text. No span means anything else in either frame.
- The math library's entries are the symbol table `math`: the ASCII
  operators, `,`, then the named entries. Reordering or renaming the
  library changes the descriptor rather than what an index means.
- `usize` values are `nat`s below 2^64 on every platform.

Both roots' budgets are 2^26 nodes, depth 4096 and 2^31 bytes of
allocation. The deepest documents `analyze` reads (everything nested
`MAX_NESTING` deep) need under half that depth. The deepest payloads the
limit admits (`wire::probe::deepest`) decode, validate and drop in 3 MiB
of stack in a debug build, and are lowered and exported in 5 to 8 MiB,
well within `rinee_core::export::STACK`, the stack Rinee's backend runs
each request on. These are measured, not proved.

## What is proved

In Lean 4 with Mathlib, every theorem on the standard axioms only
(`propext`, `Classical.choice`, `Quot.sound`), which
[`Audit.lean`](wire/RinWire/Audit.lean) checks in the build.

| | Statement | Lean |
|---|---|---|
| T1 | A value that conforms to its type, within the budgets left, decodes from its encoding followed by anything | `decodeValue_enc` |
| T2 | What decodes is the encoding of a conforming value, and the budgets charged are its usage | `decodeValue_sound` |
| T3 | A conforming root value within the limits decodes from its payload | `decodePayload_encode` |
| T4 | An accepted payload is its value's encoding; trailing bytes are rejected | `decodePayload_sound`, `decodePayload_trailing` |
| T5 | Encoding is injective, so an accepted payload is the one encoding of its value | `encodePayload_inj` |
| T6 | Decoding is total: the decoder recurses structurally on its depth argument, so Lean accepts it only because it terminates | (the definitions) |
| T7 | For any input, accepted or rejected, at every step the charged nodes and allocation stay within the limits, and every construction comes after its charge | `decodeRoot_bounds` for the end; at every step, the `SafeC` lemmas of each step (`safe_decodeValue`, `safe_byte`, …); `decodePayload_fits` |
| T8 | Equal descriptors mean equal schemas; a schema `wfCheck` accepts is well formed (soundness only: that it accepts every well-formed schema isn't proved) | `desc_inj`, `wfCheck_sound` |
| T9 | A frame of a header (its algorithm a `u32`, its compiler identity 16 bytes), within the frame size, unframes to its body under that header; whatever unframes is that frame | `unframe_frame`, `unframe_sound` |
| C1 | The table-driven CRC-32C equals the bitwise one, which is the remainder modulo G with the initial value, reflection and final XOR made explicit | `crc32c_eq_bits`, `crc32cBits_spec` |
| C2 | An error flipping message bits *e* and CRC bits *ec* goes undetected exactly when G divides E(x)·x^32 + EC(x) | `undetected_iff` |
| C3 | Every single-bit error is detected | `single_bit` |
| C4 | (x + 1) divides G, so every odd-weight error is detected | `odd_weight` |
| C5 | Every burst of length at most 32 is detected | `burst` |
| C6 | G = (x + 1)·P with P irreducible of degree 31, so every two-bit error less than 2^31 − 1 bits apart is detected | `P_irreducible`, `two_bit` |
| HD4 | Every error of one to three bits in a frame of at most `MAX_FRAME` bytes is detected | `detects_weight_le_three` |

**Not claimed:** the probability that other errors go undetected, any
authentication, or any protection against crafted payloads; that a
decoded analysis is what `analyze` would make of its text; allocator
rounding and metadata, `Vec`'s capacity beyond "at least", and stack use,
which are bounded by construction and measured.

## Evidence, not proof: conformance

`lake exe rin-wire vectors` is the only writer of the vectors in
`rinc/tests/wire/vectors/v<ALGORITHM>/`:

- `payload.txt`: a synthetic schema using every constructor (declared in
  Rust through the same `wire!` macro, whose descriptor must equal
  Lean's), and payloads with Lean's verdict: accepted with the nodes and
  allocation charged, or rejected with an error class. They cover the
  largest and non-minimal LEB128, every primitive's faults, spans off a
  character or past the end, each budget met exactly and one unit short,
  the depth limit, every truncation and trailing bytes. Rust must give
  each the same verdict, and an accepted payload must encode back to its
  own bytes.
- `crc.txt`: the check value, messages, and error patterns of C3–C5.
- `frame.txt`: frames and each fault, in `unframe`'s order.

CI regenerates the vectors and fails if they change, then has Lean check
that both of Rin's descriptors are well-formed schemas', and decode Rin's
own payloads, and 64 deterministic mutants of each, to the same verdicts as
Rust.

**The vectors are evidence, not a guarantee.** A change to an algorithm
that no vector exercises passes them. Bumping `ALGORITHM` on every change
to what is encoded or accepted stays a review obligation.

## Changing the format

1. Change this document and the Lean definitions.
2. Prove: no `sorry`, standard axioms only.
3. If any byte or verdict changes, bump `ALGORITHM` (in `Main.lean` and
   `rinc/src/wire/mod.rs`) and generate the vectors with
   `lake exe rin-wire vectors ../../tests/wire/vectors`.
4. Change the Rust, function by function, following the map below.
5. Let CI run conformance.

A change to Rin's listing changes only the descriptor, and needs none of
this.

## Lean ↔ Rust

| Lean (`rinc/spec/wire/`) | Rust (`rinc/src/wire/`) |
|---|---|
| `Ty`, `Limits` | `codec::Ty`, `codec::Limits` |
| `Err`, `FrameErr` | `codec::Error` |
| `natLimit` | `codec::NAT_LIMIT` |
| `encNat` | `codec::put_nat` |
| `encU32` | `codec::put_u32` |
| `enc`, `encList` | `Codec::put` of each codec |
| `encodePayload` | a root's `encode` (`wire!`) |
| `Ctx`, `St`, `M` | `codec::Reader` |
| `byte`, `take`, `left` | `Reader::byte`, `Reader::take`, `Reader::left` |
| `chargeNodes`, `chargeAlloc` | `Reader::charge_nodes`, `Reader::charge_alloc` (`charge_alloc_of` multiplies by the weight) |
| `build` | none: Rust builds after the charge, as `build` marks |
| `natLoop`, `readNat` | `Reader::read_nat` |
| `minSize`, `minSizeList` | `Codec::MIN` |
| `decodeValue` | `Reader::value`, `Reader::enter` |
| `decodeStep` | `Codec::step` of each codec: `Nat`, `Bool`, `Char`, `Bits32`, `Str`, `Span`, `Sym`, `Seq`, `Opt`, `Boxed`; `prod` is a `struct` or `Pair` or `Local`, `sum` an `enum`, `ref` a named type (`wire!`) |
| `many`, `decodeList` | the loop in `Seq::step`; the fields of a `struct` or variant, in order |
| `decodeRoot`, `rootShape`, `withTxt` | `Reader::root`; the root's `Text` part sets the text spans are checked against |
| `decodePayload` | `Reader::root`'s trailing-byte check; a root's `decode` |
| `validUtf8` | `std::str::from_utf8` |
| `boundary`, `validSpan` | `Span::step`, with `str::is_char_boundary` |
| `scalar` | `char::from_u32` in `Char::step` |
| `Schema.type?`, `Schema.tableSize` | a named type's `Codec` impl; `Table::get` |
| `tyVal`, `schemaVal`, `desc` | `codec::put_ty`, `codec::descriptor` |
| `metaSchema`, `valSchema`, `wfCheck` | none: the receiver compares descriptors, it never reads one |
| `crcPoly`, `crcBit`, `crcTable`, `crcByteTable`, `crc32c` | `crc32c::POLY`, `crc32c::bit`, `crc32c::TABLE`, `crc32c::crc32c` |
| `magic`, `maxFrame`, `minFrame` | `MAGIC`, `MAX_FRAME`, `MIN_FRAME` |
| `Header`, `Header.desc` | `Header`, `Header::descriptor_len` |
| `framePre`, `frame` | `frame` |
| `unframe` | `unframe` |
| `ALGORITHM` (`Main.lean`) | `ALGORITHM` |
