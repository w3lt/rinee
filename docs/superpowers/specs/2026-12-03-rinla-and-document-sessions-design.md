# rinla, document sessions, shared analysis and the verified wire format: design

Status: approved. U1–U3 are resolved (§19), with the corrections made at
approval folded into §8, §10.2, §14.2 and §15.

## 0. Decisions on record

| # | Decision |
|---|---|
| A1 | `rinc` is the authority on Rin's syntax and semantics. It produces one immutable `Analysis` per text. |
| A2 | `rinee-core` and the future `rinlsp` own documents. Each published revision is analyzed exactly once by its owner, and every consumer reuses that result. |
| A3 | Rinee: a `Session` holds the document and publishes immutable `Snapshot`s. A `State` is a snapshot together with the selection at that moment. A `Change` can only be built from a `State`, and `Session::commit` applies it atomically. |
| A4 | Numbering, label and reference resolution, footnote numbering, citation resolution and the ordering a citation style defines, anchors, and the front-matter schema and its checks all belong to `rinc` (D1, D2). Localized wording, resource resolution, typesetting and layout don't. |
| A5 | The resource context (where the document is, and so where its images and fonts are found) is separate from the document's revision. |
| A6 | `rinla::complete(&Analysis, caret)` is a pure function. Anchor completion belongs to `rinla`. |
| A7 | An analysis crosses IPC as an encoded `Analysis`, never as text to parse again. |
| A8 | The codec is a private, dependency-free `macro_rules!` codec in `rinc`, an instance of a generic codec driven by a schema. |
| A9 | Compatibility is checked by comparing canonical schema descriptors byte for byte, not by hashes of them. |
| A10 | Payloads carry CRC-32C, for detecting accidental corruption only. |
| A11 | Lean 4 (with Mathlib) is the authoritative specification of the generic codec, the descriptor, the frame and CRC-32C. Proofs come before the Rust implementation. Rust conformance is tested, not proved. |
| A12 | Foundations come first. Language assistance is integrated last. |

Core principles:

- one canonical syntax tree, and one analysis per published revision;
- explicit document ownership;
- immutable snapshots and atomic commits;
- no repeated parsing across IPC;
- zero external dependencies for `rinc` and `rinla`;
- formal specifications and machine-checked proofs before the Rust
  implementation;
- no infrastructure or production dependency without a concrete need.

Rinee is pre-release (AGENTS.md): there are no compatibility layers, no
migrations and no deprecated paths. What a change makes unused is deleted.
**Existing language semantics and correct editor behavior must not change**
unless explicitly agreed.

## 1. Intent

We want context-aware completion in Rinee, the kind a modern code editor
offers. It should be built so a future `rinlsp` can offer the same help to
other editors.

Getting there sets the document architecture underneath it: who owns a
document, who analyzes it, how every consumer stays consistent while the
user types, and how an analysis reaches the PDF backend without being
recomputed.

## 2. Goals, non-goals, anti-goals

**Goals**

- Completion for:
  - commands;
  - math commands;
  - command arguments;
  - citations;
  - cross-references;
  - anchors.
- One analysis per published revision, shared by rendering, completion,
  diagnostics and PDF export, across IPC too.
- Consistency guaranteed by construction wherever the API can enforce it.
  Where it can't, the remaining obligations on callers are stated
  explicitly (§7.6).
- A wire format whose algorithms are specified and proved in Lean,
  implemented to match in Rust, and tested for conformance.

**Non-goals (for now)**

- Hover, signature help, symbol navigation and code actions.
- Fuzzy matching; completions with several tab stops.
- Incremental reparsing.
- Persistent compilation artifacts; compatibility across format versions.
- Formalizing Rin, `rinc`, or Rust code (no Aeneas). Lean specifies the
  generic algorithms only.

**Anti-goals: these would mean failure even if completion worked**

- State, caches or lifecycle in low-level crates.
- Locks, channels, event buses or brokers without a concrete need.
- Consistency that depends on an unstated convention.
- Completion offering what Rin doesn't accept at the caret.
- Lean or Mathlib appearing in any Cargo manifest, build or runtime.
- Calling conformance tests a proof.

## 3. Components and boundaries

```
rinc        syntax, semantics, diagnostics; Analysis; wire codec, CRC-32C     no dependencies
 ├─ rinla   complete(&Analysis, caret)                                        rinc only
 │   └─ rinlsp (future)   document owner for LSP clients                      rinc, rinla, transport
 └─ rinee-core   Session/Snapshot/State/Change; edits; resource context;
     │           presentation (localized wording, citation formatting);
     │           lowering to the PDF model; Rinee's resource checks           rinc, rinpdf, …
     ├─ rinee (UI, wasm)    view, input, popup; calls rinla                   rinee-core, rinla
     └─ src-tauri (native)  export worker: decodes the Analysis, resolves
                            resources, lowers, runs rinpdf                    rinee-core
rinpdf      typesets its own model; knows nothing of Rin                      unchanged

rinc/spec/wire/   Lean 4 + Mathlib project: specification, proofs, vector
                  generator. Development tooling only; not in any Cargo build.
```

- Dependencies point down. Values (`&Analysis`, `&State`, a caret) are
  passed down as arguments. Nothing below calls up, and nothing below keeps
  state between calls.
- Only a document owner analyzes a revision, publishes a snapshot or
  commits a change.

## 4. Invariants

- **I1. One writer.** Text changes only through `Session::commit`, or the
  owner's equivalent.
- **I2. Snapshots are consistent.** A `Snapshot` holds one revision's text,
  its `Analysis` and everything derived from it. It is immutable, and only
  its session builds it.
- **I3. An Analysis is consistent.** An `Analysis` owns the text it
  analyzed. Only `rinc::analyze` and `rinc::wire::decode` build one, and
  its fields are private.
- **I4. One analysis per published revision.** Intermediate states inside
  an operation are never published or analyzed. An operation that needs an
  analysis of its own scratch text runs it explicitly, and the result is
  never published.
- **I5. No re-analysis across processes.** A worker in another process
  decodes the encoded `Analysis`. It never parses the text again.
- **I6. Commits are atomic.** A commit validates everything first, builds
  the new state off to the side, then swaps it in. It either succeeds
  completely or changes nothing.
- **I7. Changes are bound to their origin.** A `Change` records the
  version it came from and, when it depended on the selection, that
  selection. `commit` checks both in the same call that applies it, and a
  mismatch is rejected, never adjusted to fit.
- **I8. Cache keys are complete.** An async result is keyed by every input
  it depends on: revision, resource context, selection, request. A result
  that holds positions is tagged with its origin and dropped if that origin
  is stale.
- **I9. The caret isn't a revision, and neither are resources.** Moving the
  selection or changing the resource context never creates a revision or an
  analysis.
- **I10. Untrusted input is fully validated.** A decoded payload is
  validated in full before use, and the decoder's own resource budgets
  bound what it can consume. A passing CRC never stands in for validation,
  and catching a panic downstream is never validation.
- **I11. Incompatibility can't pass silently.** A mismatch in codec
  algorithm, schema or compiler build is always detected (§10.2).

## 5. rinc

### 5.1 Analysis

```rust
pub struct Analysis {
    text: Arc<str>,
    document: ast::Document,       // syntax tree, formula trees included
    semantics: Semantics,          // §5.2
    diagnostics: Vec<Diagnostic>,  // syntax and Rin semantics
}
pub fn analyze(text: impl Into<Arc<str>>) -> Analysis;
impl Analysis {
    pub fn text(&self) -> &str;
    pub fn document(&self) -> &ast::Document;
    pub fn semantics(&self) -> &Semantics;
    pub fn diagnostics(&self) -> &[Diagnostic];
}
```

- `analyze` is the only entry point. `parse` stops being public.
- Diagnostics move out of `ast::Document` into `Analysis`.
- Formula trees are part of the tree: `MathBlock` and `InlineKind::Math`
  carry their `math::Parsed`. This deletes the repeated formula parses in
  `formulas.rs` and `rinee-core/src/math.rs` (including `math.rs:344`).
- Every collection in `Analysis` has a deterministic order: sorted `Vec`s
  and no `HashMap`. Canonical encoding needs this (§11).

### 5.2 Semantics (D1, D2)

What moves into `rinc`, and in what form:

| Today | In rinc | Stays outside |
|---|---|---|
| `refs.rs` numbering (`targets`, `blocks`, `footnotes`) | The kind of each numbered thing and its number, or for an unnumbered heading, resolution by its title; footnote numbers; label → target | The localized word, e.g. "Figure" (`locale.rs` words) |
| `cite.rs` resolution and IEEE ordering | Which declared source each citation names; undeclared sources; each style's ordering rule and the resulting order | Formatting: `[1]`, `[1]–[3]`, the entries' text |
| `outline.rs` slugs and anchors | Anchor generation and resolution | |
| `front_matter.rs` keys, values, checks | Every key Rin defines, presentation keys included: typed values (rinc's own `Paper`, `CitationStyle`, …) and their checks | Whether a font is installed; mapping to `rinpdf` types |
| `diagnostics/{front_matter,sources,citations,references}.rs` | All of them | `diagnostics/images.rs` and other resource checks |

**Semantics must not change.**

- `fontsize` keeps its current syntax: `digits[.digits]pt`, between 6 and
  24. It also keeps its current value: Rust's correctly rounded `f32` of
  the written decimal.
  - The analysis stores that `f32`, and the codec carries its exact bits
    (`bits32`, §11.1).
  - The fixed-point representation proposed earlier is withdrawn: it would
    lose precision.
- Footnote numbering today counts "as the PDF counts them (0 for one
  nothing the PDF shows refers to)". That rule has to be restated in Rin's
  terms, with the same results (see U3).
- Each move is checked against **golden outputs**: what the current code
  produces on the corpus (guide, starters, templates, test documents,
  `random_input`), captured before the old code is deleted.

### 5.3 Shared definitions, not duplicated ones

- `rinc::commands::COMMANDS` lists each command's name, where it is valid,
  its argument syntax, its usage and a summary.
  - **The parser dispatches through this table**: `inline.rs` looks names
    up and dispatches on the argument syntax, and `block.rs` recognizes
    `@source` and `@references` the same way. Error and help text come from
    the table.
  - `rinla` reads the same entries.
- One table each, read by every consumer, for:
  - source fields, with their kinds and the `type` values;
  - `@person` keys;
  - citation locators;
  - front-matter keys, with value type, allowed values or range, and a
    summary.
- `ContainerKind::ALL` and `math::library` are already shared.
- The argument parser (`args.rs`) becomes public. At the end of the text,
  it keeps an unclosed list or call rather than dropping it.

## 6. Resource context

```rust
pub struct ResourceContext { pub id: u64, pub folder: Option<String> }
```

- **The session holds it next to the snapshot.** Save As or a move changes
  it, giving a new `id`. It is neither a revision nor an analysis.
- **Data derived from resources is keyed by everything it depends on:**
  - image → `(context.id, url)`;
  - typeset formula → `(formula source, display, font family from
    the analysis's front-matter settings, context.id)`;
  - resource diagnostics (missing image, font not installed, glyphs no
    font has) → `(version, context.id)`, computed asynchronously, tagged,
    dropped if stale;
  - rendered pieces → the inputs they use: a generation for derived text
    data plus `context.id`. This replaces today's rules for clearing the
    cache.
- **Effect of Save As:** data derived from resources misses its cache and
  is rebuilt. The snapshot is untouched and nothing is analyzed.
- **Fixes an existing bug:** images are keyed by URL alone today and
  nothing is checked on arrival. After Save As, an image fetched for the
  old folder can be stored (`editor.rs:1009–1015`).
- **Not tracked:** files changing on disk. A future "refresh resources"
  would just bump `id`.

## 7. rinee-core: Session, State, Change

### 7.1 Snapshot, version, state

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Version { pub session: SessionId, pub revision: u64 }

pub struct Snapshot {        // immutable; built only by Session
    version: Version,
    analysis: Arc<rinc::Analysis>,
    presentation: Presentation,   // localized wording, formatted citations, outline entries
    diagnostics: Vec<Diagnostic>, // rinc's + Rinee's text-only checks, sorted
}

#[derive(Clone)]
pub struct State { snapshot: Arc<Snapshot>, selection: Selection }
```

- `Editor::load` currently restarts the revision count at 0, so a revision
  alone isn't an identity. Opening a document creates a new `Session` with
  a new `SessionId`, taken from a counter owned by the app.
- `State` is the key of invariant I9. Editing functions and completion
  take a `&State`.

### 7.2 Change

```rust
pub struct Change { /* private */
    base: Version,
    origin: Origin,
    edits: Vec<Replace>,           // sorted, non-overlapping, against base text
}
enum Origin {
    At { selection: Selection, after: Selection },  // computed from the selection
    Keeping,                                        // ignores it; current one is mapped
    Placing { after: Selection },                   // ignores it; places a new one
}
pub struct Replace { pub range: Range<usize>, pub text: String }

impl Change {
    pub fn at(st: &State, edits: Vec<Replace>, after: Selection) -> Result<Change, Invalid>;
    pub fn keeping(st: &State, edits: Vec<Replace>) -> Result<Change, Invalid>;
    pub fn placing(st: &State, edits: Vec<Replace>, after: Selection) -> Result<Change, Invalid>;
    pub fn between(st: &State, new_text: &str, origin: …) -> Change;  // diff of a scratch result
}
```

- **Construction validates against the base text.** Every range satisfies
  `start <= end <= len`, both ends on UTF-8 character boundaries; ranges
  are sorted and don't overlap (touching is allowed).
  - Two insertions at the same point are merged.
  - A replacement that leaves its text unchanged is dropped.
- **No caller can set `base` or `origin`.** They are copied from the
  `State`.
- **Selection semantics:**
  - **`at`**: for operations that read the selection (typing, Enter, a
    completion). `commit` requires the current selection to equal the
    origin selection, then sets `after`.
  - **`keeping`**: for operations that neither read nor place the
    selection (a source added from the Sources pane). `commit` maps the
    **current** selection through the edits, so a stale caret is never
    restored. A position before a replacement stays where it is; one at or
    after a replacement's end shifts by its change in length; one inside a
    replaced range moves to the end of the replacement text. An insertion
    at the caret therefore leaves the caret after the inserted text.
  - **`placing`**: for operations that deliberately place the caret
    without reading it. The outline drag (`move_section_to`) puts it on the
    moved heading, as it does today. `commit` sets `after` whatever the
    current selection is. It is placed by intent, so it can't be stale.

### 7.3 Commit

```rust
impl Session {
    pub fn new(id: SessionId, text: String, resources: ResourceContext) -> Session;
    pub fn state(&self) -> State;
    pub fn resources(&self) -> &ResourceContext;
    pub fn set_selection(&mut self, sel: Selection);           // no revision
    pub fn set_resources(&mut self, r: ResourceContext);       // no revision, no analysis
    pub fn commit(&mut self, c: Change, kind: EditKind) -> Result<Committed, Rejected>;
    pub fn undo(&mut self) -> Option<Committed>;
    pub fn redo(&mut self) -> Option<Committed>;
}
pub struct Committed { pub old: Arc<Snapshot>, pub new: Arc<Snapshot> }
pub enum Rejected { Stale, Invalid }
```

`commit`, in one call:

1. **Stale** if `c.base` isn't the current version, or if it is `At` and
   the current selection isn't the origin selection.
2. **No-op:**
   - no edits and the same resulting selection: return `old == new`, with
     no revision, history entry or analysis;
   - no edits but a different selection: treat it as `set_selection`.
3. Recheck the ranges against the current text. This is cheap, and kept as
   a second line of defense.
4. Build the new text in a new `String`. Check that the resulting
   selection lies within it, on character boundaries (otherwise
   **Invalid**).
5. Analyze it once, then derive presentation and diagnostics.
6. Swap in the text, the history entry and the snapshot together. Nothing
   is changed before this step.

### 7.4 Undo and redo

- **One commit is one history entry.** It holds the forward replacements,
  their inverses (computed at commit, each shifted by the length changes of
  the ones before it) and the selection before and after.
- **History is linear.** Undo applies the inverses to exactly the text the
  entry produced; redo applies the forward replacements to exactly the text
  the inverses produced.
- **Merging:** consecutive single-replacement `Typing`/`Deleting` entries
  at adjacent positions merge, as `Buffer` does today. Entries with several
  replacements never merge.
- **Undo and redo are themselves published revisions:** one analysis each.

### 7.5 Editing operations

- Each operation is a pure function: `fn op(st: &State, …) -> Option<Change>`.
- Operations with several steps work on scratch state they own, and return
  `Change::between`. This is how `write_table` already works.
- No operation ever holds the buffer.

### 7.6 Enforced by the API vs left to callers

**Enforced by types and validation**

- A change's session, revision and origin selection can't be reassigned.
- Ranges and selections are valid for the base text, and later for the
  new text.
- Commits are atomic. A stale change is rejected, never applied.
- No-op changes are detected.
- Undo is the exact inverse of its commit.
- Snapshots and analyses are immutable. An analysis comes only from
  `analyze` or `decode`.
- The selection is never silently restored (§7.2).
- Positions held outside a pure function (UI panels, async results, the
  completion popup) are `Anchor { version, offset }` values, created by
  `State::anchor`. `State::resolve(anchor)` returns `None` across versions.

**Left to callers (the API can't enforce these)**

- **An operation builds its edits from the `State` it was given.** A bare
  `usize` captured from an older state and passed to `Change::at` along
  with a newer state passes validation but means something else.
  - Mitigation: bare offsets never cross a state boundary. Anything that
    holds positions over time holds `Anchor`s, and operations resolve them
    against their own `State`.
  - This is enforced by review and by the types of those holders, not by
    the compiler.
- **The edit does what the user meant.** Behavior tests and e2e tests
  cover this.
- **The `after` of `placing` is meaningful.**

## 8. rinla

```rust
pub fn complete(a: &rinc::Analysis, caret: usize) -> Result<Option<Completion>, CaretError>;

pub struct Completion {
    pub range: Range<usize>,   // the whole token around the caret; accepting replaces it
    pub typed: Range<usize>,   // token start .. caret; what items are matched against
    pub items: Vec<Item>,      // may be empty
}
pub struct Item {
    pub label: String, pub detail: String, pub kind: Kind,
    pub insert: String,        // replaces `range`
    pub caret: usize,          // where the caret goes after accepting: a byte offset
                               // from `range.start` into the resulting text
}
```

- **Three outcomes:**
  - `Err(CaretError)`: the caret is past the end or not on a character
    boundary. That's a caller bug, so it is never clamped.
  - `Ok(None)`: not a Rin completion context. Rinee may try its own
    providers: paths, emoji, code-fence languages.
  - `Ok(Some(c))` with `items` empty: a Rin context with nothing to offer.
    Rinee doesn't fall through to its other providers, and may say so
    ("no matching sources").
- **Offsets** are UTF-8 byte offsets into `a.text()`. Every returned range
  falls on a character boundary. Converting to UTF-16 or line/column
  happens in `rinlsp`.
- **`Item.caret`** is measured from `range.start` in the text *after*
  accepting, not within `insert`. It may therefore exceed `insert.len()`
  and land past a delimiter that stays in place after `range` (an existing
  `(`, `=` or closing bracket). It always falls on a character boundary of
  the resulting text, at most `insert.len()` plus the length of the text
  after `range` on that line.
- **A caret in the middle of a token:**
  - matching uses `typed`, and accepting replaces `range`, so `@ci|te`
    never becomes `@citete`;
  - if the argument list's `(` (or a key's `=`, or a closing bracket)
    already follows the token, it isn't inserted again, and the caret goes
    after the existing one;
  - otherwise the full form is inserted (`@cite()`, with the caret inside).
- **Exact matches stay** whenever accepting them changes the text or the
  caret (`@cite` → `@cite()`). An item is dropped only if accepting it
  would be a no-op.
- **Context:**
  - the tree gives the innermost block (by binary search on spans) and
    whether the caret is inside inline code or math;
  - a backward scan of the caret's line or `@source` block gives the token,
    using `rinc`'s rules (word start, `is_label_byte`) and `rinc`'s public
    argument parser run on the text from the `(` to the caret;
  - an unclosed `$` on the line counts as an open formula, matching
    `rinc`'s own diagnostic.
- **Only what's valid at the caret is offered**, read from `rinc`'s shared
  tables and semantics:
  - commands where valid;
  - math names in formulas;
  - unused source fields, `type` values, `@person` keys and locators;
  - labels (with their kind and number from `Semantics`; Rinee adds the
    localized word);
  - declared sources;
  - anchors.
- **Ranking:** prefix matches first, then substring matches, ignoring
  case, then table or document order.
- **Rinee keeps:** paths (filesystem), emoji (external crate; not Rin) and
  code-fence languages (the highlighter's list).

## 9. Rinee (UI)

- **`Editor` keeps view state only:** the DOM, keyed caches, the popup and
  composition. It holds a `Session`. `parsed_rev` and the 23
  `self.parse()` calls are deleted.
- **Input:** `op(&session.state(), …)` → `session.commit(change, kind)` →
  render from `Committed.new`, with `Committed.old` deciding which cached
  pieces to drop.
- **IME:** composition text is committed once, at `compositionend`. No
  completion is offered while composing.
- **Completion:**
  1. After each commit or selection change, compute from
     `session.state()` and keep the result with its `State`.
  2. Accepting builds `Change::at(&that_state, …)`.
  3. `Stale` → compute again, never apply.
  4. Mouse and keyboard accept take the same path.
  5. After a command whose arguments open (`@cite(`), compute again
     straight away.
- **Panels:**
  - the outline, diagnostics and headings hold `Anchor`s;
  - the outline drag builds `Change::placing` from the state its anchors
    resolve against;
  - the Sources pane keeps finding sources by id.
- **Async:**
  - every result is either keyed by all its inputs (§6) or tagged with its
    `Version` and context and checked on arrival;
  - responses that arrive out of order fill only their own keys;
  - the nearby-files listing keeps its request key, as it does today.
- `app.rs:1069` reads the snapshot instead of parsing.

## 10. The wire format: frame and compatibility

### 10.1 Frame

```
magic        "RINA"                        4 bytes
algorithm    ALGORITHM (u32 LE)            the Lean specification's codec version
compiler     COMPILER_ID (16 bytes)        rinc build identity (§10.2, U1)
descriptor   nat length + bytes            canonical schema descriptor (§11.3)
body         encoded Analysis              to the end, less 4
crc          CRC-32C (u32 LE)              over every byte before it
```

The IPC message is exactly one frame, and its length is known from the
transport. `unframe` checks, in this order, failing with a distinct error
for each:

1. the length is at most `MAX_FRAME` and at least the minimum;
2. the magic;
3. the CRC;
4. the algorithm;
5. the compiler identity;
6. the descriptor, byte for byte against the receiver's own;
7. decoding the body under budgets (§11.4), rejecting any trailing byte;
8. Rin's structural validation (§12.3).

A passing CRC grants no trust. Steps 7 and 8 always run in full.

### 10.2 Three kinds of compatibility

| Kind | What it covers | Detected by | Why a change can't slip through |
|---|---|---|---|
| **Codec algorithm** | Primitive encodings, framing, budget rules, CRC | `ALGORITHM` equality | Test vectors live under `vectors/v<ALGORITHM>/`, are generated only from the Lean spec, and CI requires regeneration to reproduce them byte for byte. A change to the Lean algorithm that alters any vector's bytes or verdict fails CI until `ALGORITHM` is bumped and the vectors regenerated; a Rust-only change that alters any vector's outcome fails the conformance tests. The vectors are evidence, not a guarantee: a change that no vector exercises passes them, so bumping `ALGORITHM` on every algorithm change stays a review obligation of the workflow (§14.3). |
| **Schema** | The types in the listing, field order, field types, tags, symbol tables, limits that affect acceptance | Byte-for-byte descriptor equality | The descriptor is generated from the same listing that generates the codec. The listing names field types, and the generated code is typed (`put::<T>`), so a listing that disagrees with a Rust definition doesn't compile. Platform-dependent quantities (sizes in memory) are kept out of the descriptor on purpose (§12.2). |
| **Compiler semantics** | What rinc *means*: how spans, numbering or resolution are computed, under an unchanged schema | `COMPILER_ID` equality | A digest of rinc's source files (path and contents, sorted), computed at build time by a zero-dependency `build.rs`. Any change to rinc's sources changes it, except for a digest collision (below). |

- The descriptor and algorithm checks are exact.
- `COMPILER_ID` is the one place a digest is unavoidable: semantics has no
  canonical description. Its limitations (U1):
  - It is a 128-bit non-cryptographic digest, written without
    dependencies. Two different source trees can collide: by accident with
    negligible probability, or on purpose, since it resists no adversary.
    It is a guard against mismatched builds, never an authenticator.
  - It covers rinc's own sources (`build.rs`, `Cargo.toml`, `src/`), not
    the toolchain, profile or target. Builds of the same sources with a
    different `rustc` share an identity; Rin's semantics doesn't depend on
    them (e.g. `f32` parsing is correctly rounded on every target).
  - A collision could only hide a stale build.
  - It can never admit a payload of a different *format*, because the
    schema and algorithm checks still hold.
- The frontend and backend ship from one build. In practice these checks
  catch development mismatches, such as a stale wasm under `trunk serve`.

## 11. The generic codec

### 11.1 Schema language

```
Ty ::= nat(max)   unsigned, max < 2^64
     | bool
     | char       Unicode scalar value
     | bits32     32 raw bits (an f32's to_bits)
     | str        UTF-8 string
     | span       (start, end) into the root text
     | symbol(t)  index into the descriptor's named table t
     | seq Ty | opt Ty
     | box Ty     a separate allocation; encoded exactly as Ty
     | prod [Ty]  in order
     | sum [Ty]   tagged
     | ref Name   named type, for recursion
Schema = (named types, symbol tables, root, limits)
```

**Well-formed (WF)** means:

- every `ref` resolves;
- each `sum` has at least one alternative;
- `nat` maxima are below 2^64;
- the root is a `prod` whose first component is `str`, the root text that
  every `span` refers to;
- the limits (node, depth, frame length) are positive.

### 11.2 Encoding

| Type | Encoding |
|---|---|
| `nat` | Unsigned LEB128, canonical: minimal length, at most 10 bytes, no overflow, value ≤ max |
| `bool` | One byte, 0 or 1 |
| `char` | `nat` ≤ 0x10FFFF, not a surrogate |
| `bits32` | 4 bytes, little-endian |
| `str` | `nat` length, then valid UTF-8 |
| `span` | Two `nat`s, with start ≤ end ≤ root text length, both on character boundaries |
| `symbol` | `nat` < table size |
| `seq` | `nat` count, then the elements |
| `opt` | Byte 0, or byte 1 and the value |
| `box T` | As `T` |
| `prod` | Concatenation |
| `sum` | `nat` tag, then the alternative |

### 11.3 Descriptor

The descriptor is the schema itself, encoded with this same codec under a
fixed meta-schema. It holds no platform-dependent value.

`&'static library::Entry` is a `symbol` into a table whose names are
listed in the descriptor. Reordering or renaming the math library
therefore changes the descriptor rather than silently changing what an
index means.

### 11.4 Decoder and budgets

The decoder carries three explicit budgets, and charges before it builds
or allocates anything:

- **Nodes:** each value node, `box` and sequence element charges one node.
  This bounds work even for `prod` and `box`, which consume no bytes of
  their own.
- **Depth:** entering any constructor increments the depth; exceeding the
  limit fails.
- **Allocation:** abstract units, charged before every allocation:
  - `seq` of *n* elements: *n × w(elem)*, together with *n* nodes;
  - `box T`: *w(T)*;
  - `str` and the root text: their byte length.

  The weight function *w* is a parameter.

A count is also rejected immediately if it exceeds the bytes left divided
by the element's minimum encoded size, whenever that minimum is positive.
That fails early; the budgets are what guarantee the bounds.

Two levels:

- `decodeValue` returns the value, the remaining bytes and the remaining
  budgets;
- `decodePayload` decodes the root and **rejects any remaining bytes**.

## 12. The codec in Rust

### 12.1 Shape

```
rinc/src/wire/mod.rs        frame, unframe, header checks; Analysis::encode/decode
rinc/src/wire/codec.rs      primitives and Reader/Budget; one function per Lean definition
rinc/src/wire/schema.rs     the wire! macro; descriptor generation
rinc/src/wire/listing.rs    the Rin listing (types named, tags explicit)
rinc/src/wire/crc32c.rs     table-driven CRC-32C; table built by const fn
rinc/src/validate.rs        Analysis::validate (§12.3)
rinc/build.rs               COMPILER_ID; no dependencies
```

- `rinc/spec/wire.md` maps every Lean definition to its Rust function.
- The macro listing names field types and gives tags explicitly. The
  generated encoder destructures without `..`, uses `match` without a
  wildcard, and calls `put::<T>`. The decoder builds every field. Adding a
  field or variant, or changing a type, doesn't compile until the listing
  matches.

### 12.2 Allocations

- **Every allocation in the decoder goes through one helper.** It charges
  `count × size_of::<T>()` (with `checked_mul`) against the allocation
  budget, then allocates exactly that capacity: `Vec::with_capacity`,
  `Box::new`, `String` from validated bytes, and the root `Arc<str>` (its
  length plus the reference-count header).
- **No temporaries:** decoding never collects into intermediate
  collections, and the input is borrowed, not copied.
- **What Lean proves vs what Rust provides:**
  - Lean proves that charged units never exceed the budget, for every
    input.
  - Rust instantiates *w* as `size_of` on the decoding platform. These
    sizes differ between wasm and native, which is why they are kept out
    of the descriptor; only the native backend decodes.
  - **Not covered:** allocator rounding and metadata, capacity guarantees
    beyond "at least", and stack use (bounded by depth × frame size).
    These are bounded by construction and measured, not proved.
- **Integers:** wire values are `u64`, converted to each field's type with
  `try_from`. Spans are compared as `u64` against the text's length before
  any conversion. All arithmetic is checked.
- **A partial tree dropped after a failure** recurses no deeper than the
  depth limit.

### 12.3 Rin's structural validation

`Analysis::validate` runs after the generic decode. It checks Rin's
invariants that the generic codec can't express:

- spans of children inside their parents, where rinc guarantees it;
- table rows as wide as the alignment row;
- list markers inside their items;
- formula spans in range of their formula's source;
- semantic tables consistent with the tree (every resolved reference names
  a label that exists; every number keys a real block; footnotes are
  numbered 1, 2, … in turn; citation order lists only declared sources);
- front-matter values in their schema (`fontsize` finite and within 6–24).

**The audit.** Every invariant that lowering and rendering rely on
(`pdf.rs`, `html.rs`, presentation) is found by auditing their indexing
and slicing. Each one either becomes a checked invariant here, or the
consumer is changed so it can't panic. `spawn_blocking`'s panic barrier
stays only as a last resort against crashes; it is never relied on.

**Tests**

- (a) Every `analyze` result over the corpus and `random_input` passes
  `validate`.
- (b) Payloads the generic codec accepts but that break Rin's invariants
  are rejected by `validate` with the expected error.
- (c) Differential testing against Lean (§14.4) compares only the generic
  level. A rejection by `validate` is expected there, not a mismatch.

A decoded `Analysis` is **structurally valid**. It is **not** guaranteed
to be what `analyze(text)` would produce. No consumer needs that, and a
compromised webview gains nothing by forging one, since it can already
export any text.

## 13. CRC-32C

**The choice: CRC-32C (Castagnoli)**

- Polynomial 0x1EDC6F41 (reflected 0x82F63B78), initial value
  0xFFFFFFFF, input and output reflected, final XOR 0xFFFFFFFF.
- Check value for `"123456789"`: 0xE3069283.

**Why**

- It is standardized and widely deployed: iSCSI (RFC 3720), SCTP, ext4,
  Btrfs.
- Its generator has an even number of terms, so it is divisible by (x+1),
  **so every error that flips an odd number of bits is detected**. The
  IEEE 802.3 CRC-32's generator has an odd number of terms, so it doesn't
  have this property.
- Published analyses (Koopman) show it keeps Hamming distance 4 at far
  greater lengths than IEEE CRC-32. That is listed as a citation; a proof
  of it is C6 below.
- It is implemented table-driven with a `const fn` table: about 40 lines,
  no dependencies.

**Specified and proved in Lean (with Mathlib's polynomials over `ZMod 2`).**
Errors are taken to have the same length as the message. Insertions and
deletions are framing's job, through the exact frame length.

| | Statement |
|---|---|
| **C1** | The table-driven algorithm equals the bitwise shift-register algorithm, which equals the mathematical definition: the remainder modulo G, with the initial value, reflection and final XOR made explicit. |
| **C2** | For equal-length *m* and a nonzero error *e*: `crc(m ⊕ e) = crc(m)` ⇔ `G ∣ E(x)`. The initial value and final XOR cancel, and gcd(G, x) = 1. |
| **C3** | Every single-bit error is detected. |
| **C4** | (x+1) ∣ G, decided by kernel computation; so every odd-weight error is detected. |
| **C5** | Every burst error of length ≤ 32 is detected (x ∤ G, deg G = 32). |
| **C6 (U2)** | If G = (x+1)·P with P irreducible of degree 31, then every two-bit error with spacing below 2^31−1 is detected. With C4, every error of weight ≤ 3 is then detected for frames up to 2^31−1−32 bits. Setting `MAX_FRAME` below that would make Hamming distance ≥ 4 a theorem for every accepted frame. |

Kernel computations use `decide`, not `native_decide`, so the axiom audit
(§14.5) stays clean.

**Not claimed:** the probability that other error patterns go undetected
(meaningful only under a random-error model), any authentication, or any
protection against crafted payloads.

## 14. Formal specification in Lean

### 14.1 Scope

Lean specifies the generic algorithms only:

- the schema language;
- the encoding;
- the two-level decoder with budgets;
- the descriptor and meta-schema;
- the frame;
- CRC-32C.

It does not model Rin's tree, `rinc`, Rin-specific validation or Rust.
Changes to Rin's tree don't touch Lean; only changes to the algorithms do.

### 14.2 Theorems, with their domains

Notation: *S* is a schema, *L* its limits, *w* any weight function, *txt*
the root text.

| | Assumptions | Statement |
|---|---|---|
| **T1** Value round trip | WF *S*; *v* conforms to type *t*; spans valid in *txt*; *v*'s usage (nodes, depth, cost under *w*) fits the remaining budgets | `decodeValue S t txt B (encode v ++ rest) = ok (v, rest, B − usage v)` |
| **T2** Value soundness | WF *S* | `decodeValue S t txt B bs = ok (v, rest, B')` ⇒ `bs = encode v ++ rest`, *v* conforms, its spans are valid, and `usage v = B − B'` |
| **T3** Payload round trip | WF *S*; root value conforms, its spans are valid, and it fits *L* | `decodePayload S L (encodePayload v) = ok v` |
| **T4** Payload soundness | WF *S* | `decodePayload S L bs = ok v` ⇒ `bs = encodePayload v`. Corollary: a frame body with trailing bytes is rejected |
| **T5** Canonical | WF *S* | `encodePayload` is injective, and every accepted input is the unique encoding of its value (from T3 and T4) |
| **T6** Termination | none | `decodeValue` and `decodePayload` are total. The measure is remaining nodes, then remaining bytes, and Lean checks it |
| **T7** Resource bounds | none; **any input, accepted or rejected** | At every point in an execution, charged nodes ≤ the node limit, charged cost ≤ the allocation limit, depth ≤ the depth limit, and bytes read ≤ input length. Every construction is preceded by its charge |
| **T8** Descriptor | WF meta-schema | `desc S = encodePayload_meta S` is injective (from T5), so equal descriptors mean equal schemas. `wfCheck S = true ⇒ WF S` |
| **T9** Frame | *Frame size:* `minFrame ≤ |frame h body| ≤ MAX_FRAME`, where `minFrame` is the fixed header (magic 4, algorithm 4, compiler 16, a 1-byte descriptor length), an empty body and the CRC (4). *Compatibility:* the receiver's expected header `r` (algorithm, compiler identity, descriptor) equals `h` | `unframe r (frame h body) = ok body`. Conversely, for any input, `unframe r bs = ok body` ⇒ `bs = frame r body` and `minFrame ≤ |bs| ≤ MAX_FRAME`: `unframe` accepts only frames of exact length, the right magic, a matching CRC and a header equal to `r` byte for byte, and each failed check yields its own error, in the order of §10.1 |
| **C1–C6** | see §13 | |

**Not proved:**

- that Rust implements these definitions (that's conformance testing,
  §14.4);
- that the Rust descriptor covers every format-relevant property (that's
  by construction, §10.2);
- semantic equivalence to `analyze`;
- Rust's allocator behavior and stack depth.

### 14.3 Workflow (Lean first)

1. Change `rinc/spec/wire.md` and the Lean definitions.
2. Prove. No `sorry`, and only the standard axioms.
3. If any byte changes, bump `ALGORITHM`, then generate
   `vectors/v<ALGORITHM>/` with the Lean executable.
4. Implement in Rust, function by function, following the mapping in
   `wire.md`.
5. Conformance runs in CI.

Only Lean writes vectors.

### 14.4 Conformance testing (evidence, not proof)

- **Fixed vectors** over a synthetic test schema that uses every
  constructor and edge case:
  - the largest and non-minimal LEB128;
  - empty sequences;
  - each budget exhausted by one unit;
  - depth limit;
  - bad tags, bad UTF-8, surrogate `char`s;
  - spans off a character boundary or past the end;
  - every truncation, trailing bytes;
  - frame faults (magic, CRC, algorithm, descriptor).

  Each vector records acceptance with a canonical value dump, or rejection
  with an error class.
- **CRC vectors:**
  - the standard check value;
  - Lean-generated messages with their CRCs;
  - error patterns covering C3–C5.
- **The synthetic schema is also declared in Rust** through the same
  macro, in test code. Its Rust descriptor must equal Lean's byte for byte.
- **Differential testing on Rin's schema:**
  - `wire_probe` (a dependency-free example binary in rinc) encodes the
    corpus;
  - Lean's generic decoder decodes each payload under Rin's descriptor and
    re-encodes it to identical bytes;
  - deterministic mutations of each payload must be accepted or rejected
    the same way by both, with matching error classes, and must re-encode
    identically when both accept;
  - Rust is compared at the generic level, before `validate`.
- **Rin-specific validation is tested separately** (§12.3).

### 14.5 Repository and CI

```
rinc/spec/wire.md                     prose spec; Lean ↔ Rust mapping
rinc/spec/wire/lean-toolchain         pinned Lean release
rinc/spec/wire/lakefile.lean          Mathlib dependency
rinc/spec/wire/lake-manifest.json     pinned Mathlib revision
rinc/spec/wire/RinWire/{Schema,Encode,Decode,Budget,Descriptor,Frame}.lean   no Mathlib import
rinc/spec/wire/RinWire/Crc32c.lean    Mathlib (Polynomial (ZMod 2))
rinc/spec/wire/RinWire/Proofs/…       T1–T9, C1–C6
rinc/spec/wire/RinWire/Audit.lean     #print axioms under #guard_msgs
rinc/spec/wire/Main.lean              exe: vectors | check-descriptor | diff
rinc/tests/wire/vectors/v<N>/…        generated by Lean, committed
rinc/tests/wire.rs                    reads vectors; std only
rinc/examples/wire_probe.rs           std-only CLI for the differential job
```

- `.lake/` is gitignored. Lean and Mathlib are pinned by `lean-toolchain`
  and `lake-manifest.json`, to the newest stable Lean with a matching
  Mathlib tag at the time of implementation.
- **A new CI job, `spec`**, runs on Ubuntu for every PR, since any change
  to the tree changes Rin's descriptor:
  1. install the pinned toolchain;
  2. fetch Mathlib's prebuilt `.olean` cache (`lake exe cache get`) and
     cache `.lake` keyed on the manifest;
  3. `lake build`, which checks every proof;
  4. the axiom audit allows only `propext`, `Classical.choice` and
     `Quot.sound`;
  5. regenerate the vectors, then `git diff --exit-code`;
  6. build `wire_probe`, run `check-descriptor` on Rin's descriptor, then
     run the differential and mutation tests.

  Third-party actions are pinned by SHA, as in `ci.yml`.
- **The existing `check` job is unchanged.** `cargo test` reads the
  committed vectors and needs no Lean.

## 15. PDF export, print and formula rendering over IPC

1. **UI:**
   - take the `State`;
   - if the snapshot has errors, show them (anchored, clickable) and stop;
   - otherwise build `export::Request`: its `Version`, the
     `ResourceContext`, the output path or print title, and
     `Analysis::encode()` as one frame.

   The envelope is `rinee-core`'s, a few length-prefixed fields. Paths
   travel inside the payload, not in headers, because header values can't
   carry non-ASCII file names.
2. **Transport:** Tauri 2's raw binary IPC (`InvokeBody::Raw`), confirmed
   by a spike first.
3. **Backend:**
   - decode the envelope, then `rinc::wire::decode` (§10.1, all checks);
   - resolve resources from the request's context, as `resources::Beside`
     does today;
   - lower the decoded analysis and its `Semantics` into the PDF model
     (with no re-analysis, and presentation computed only from the
     analysis);
   - run `rinpdf` and write the file.

   Warnings return tagged with `(Version, context.id)`.
4. **`render_math`** takes the encoded `math::Parsed` of one formula, in a
   frame whose root is that formula. Its cache key is as in §6.
   - The frame is an instance of the generic codec like any other: its
     schema's root is a `prod` whose first component is the root text,
     here the **formula's source** exactly as rinc parsed it (a display
     formula's lines joined with `\n`), followed by the mode and the
     `math::Parsed`.
   - Formula nodes' spans are offsets into their formula's source, in both
     frames, because that is what `math::Parsed` holds. In the `Analysis`
     frame a formula's source isn't the root text, so these spans are not
     the generic `span` type there: they are `prod [nat, nat]`, and Rin's
     validation (§12.3) checks them against the formula's source, on
     character boundaries. The formula frame uses the same listing types
     and the same validation, against its root text. One listing, one
     coordinate system per formula, and no span means anything else in
     either frame.
5. **Deleted:** `pdf_of`'s parse and line-ending normalization, and
   sending source text.

## 16. rinlsp under the same rules

- **Owner:** the server loop, one `{uri, version, Arc<Analysis>}` per open
  file. It needs no `rinee-core`.
- **Each `didChange`** (possibly several changes) is applied to scratch
  text, then analyzed once.
- **Identity** is `(uri, version)`. Closing a file ends it and cancels its
  pending requests.
- **Order:** a single-threaded loop handles messages in order, without
  locks. If workers are added later:
  - a request holds its own `Arc`;
  - a version that moves on first gets the answer `ContentModified`;
  - returned edits name a `VersionedTextDocumentIdentifier`.
- **Positions:** byte offsets are converted to and from LSP positions in
  `rinlsp`.
- **Numbering** comes from `Semantics`. `rinlsp` supplies its own wording.

## 17. Approaches considered

| Question | Chosen | Rejected, and why |
|---|---|---|
| `rinla` input | `&Analysis` from the owner | Parsing inside (a second parse); a hidden cache (global state); a document owned by `rinla` (inverts the layers) |
| Editing API | Pure functions `&State → Change`; `commit` | `buffer_mut()`; a closure over `&mut Buffer` with `&Snapshot` (the tree drifts from the buffer inside it) |
| Stale changes | Reject | Adjusting ranges to fit (a real algorithm, and nothing needs it) |
| Analysis across IPC | Encoded `Analysis` | Text plus re-analysis (breaks I5); encoding the PDF model (resources live in the backend); exporting in wasm (font size, blocks typing) |
| Codec | Private `macro_rules!` instance of a generic, Lean-specified codec | Hand-written (drift); serde or a procedural macro (dependencies); a Lean model of Rin's tree (couples the proofs to every change to the tree) |
| Format identity | Byte-for-byte descriptor | A hash of the descriptor (collision caveat, no benefit) |
| Corruption check | CRC-32C | IEEE CRC-32 (no (x+1) factor, shorter Hamming-distance-4 lengths); none (the decision is to keep one) |
| Font size | Exact `f32`, as today | Fixed point (loses precision) |

## 18. Migration plan

Every step builds, passes `cargo fmt`, both clippy runs, workspace tests,
e2e and (once it exists) the `spec` job. Each is reviewable on its own.
Cargo manifest and workspace changes are left for a maintainer to commit.

1. **One tree.** `rinee-core` uses `rinc::ast`; its copy and `rin.rs`'s
   conversion are deleted.
2. **Analysis.** `analyze` and `Analysis`; diagnostics moved out of the
   tree; formula trees in the tree; the repeated formula parses deleted.
3. **Semantics into rinc**, one PR each, checked against golden outputs
   captured first:
   - (a) numbering, references, footnotes (U3);
   - (b) source schema, citation resolution and order;
   - (c) anchors;
   - (d) the front-matter schema, values and checks;
   - (e) the command table driving the parser, the other shared tables,
     and the public argument parser.
4. **Session.** `Version`, `Snapshot`, `State`, `Change`, `commit`,
   history with several replacements per entry, `Anchor`; pure editing
   operations; `Editor` reduced to view state.
5. **Resource context and async keys.** Fixes the image bug after Save As;
   stale-result protection in the UI.
6. **Lean specification and proofs:**
   - (a) schema language, encoding, decoder, budgets, descriptor, frame,
     T1–T9;
   - (b) CRC-32C, C1–C5, and C6 if U2 says so;
   - (c) the vector generator.
7. **Rust implementation, following the specification:**
   - (a) CRC-32C against the vectors;
   - (b) codec, listing, descriptor and frame against the vectors;
   - (c) the `validate` audit and its tests;
   - (d) `wire_probe` and the `spec` CI job.
8. **IPC.** A spike on raw binary IPC; then export, print and
   `render_math` taking frames; the backend's parse deleted.
9. **rinla** and its Rinee integration. The old completion helpers
   (references, citations, anchors) are deleted.

Existing completion keeps working throughout, on the new APIs, until
step 9.

## 19. Decisions resolved at approval

- **U1. Compiler identity.** Resolved: the source digest computed by
  `build.rs`, with its collision limitations documented (§10.2) in the
  code and in `rinc/spec/wire.md`. As proposed: a digest of rinc's sources,
  computed by a zero-dependency `build.rs` (no manifest change; Cargo
  detects `build.rs`).
  - The alternative is a commit id injected at build time. It doesn't
    cover uncommitted trees, which is exactly the development case this
    guards against.
  - Accepting either means accepting one digest in the design (§10.2).
- **U2. Is C6 a required theorem or a stretch goal?** Resolved: C6 is
  required for the verified wire codec to be complete, and `MAX_FRAME` is
  set below 2^31−1−32 bits. It doesn't block steps 1–5. It needs a proof
  that CRC-32C's degree-31 factor is irreducible, which may need
  substantial Mathlib work (for example, a proof of Rabin's test).
  - If required, `MAX_FRAME` is set below 2^31−1−32 bits (about 256 MiB),
    and Hamming distance ≥ 4 becomes a theorem for every accepted frame.
  - If a stretch goal, that property remains a literature citation.
- **U3. Footnote numbering.** Resolved: the existing numbering semantics
  is preserved when it moves into `rinc`, checked by golden tests. Any
  semantic change it would need comes back for discussion. Only if, in step 3(a), "as the PDF counts
  them" can't be restated in Rin's terms with identical results. Any
  difference comes back for agreement.

## 20. Left to the builder

- **Names**, and the exact limit constants. `MAX_FRAME` is subject to U2.
- **The token boundaries per completion context**, within §8's rules.
- **How a `usize` is declared on the wire**: `nat(2^32−1)` or
  `nat(2^64−1)`. Either is the same on both platforms; only the native
  side decodes.
- **The generation scheme for derived text data** in the piece-cache key.

## 21. Limitations and risks

- **The two largest steps** are step 4 (`edit.rs`, about 2,300 lines;
  `editor.rs`, about 1,900; `app.rs`) and step 3, which moves a lot of
  semantics.
- **The Lean work** (T1–T9 in plain Lean, C1–C5 with Mathlib) is a real
  investment.
  - Its upkeep is low, because Rin's tree isn't in it.
  - Mathlib makes the `spec` job's first build slow until the cache warms.
- **Conformance is evidence, not proof.** A Rust bug that the vectors and
  the differential corpus don't exercise can remain.
- **Allocator overhead and stack depth** are bounded by construction and
  measured, not proved.
- **A decoded analysis is structurally valid**, not proved to equal
  `analyze(text)`.
- **Changes to files on disk** aren't tracked (§6).
