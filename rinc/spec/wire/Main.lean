import RinWire.Descriptor
import RinWire.Frame

/-!
# The vector generator and the differential checker (design §14.3–14.5)

```
rin-wire vectors DIR            write the conformance vectors into DIR
rin-wire check-descriptor FILE  check a descriptor (hex) is a WF schema's
rin-wire diff FILE              decode each payload of FILE, print verdicts
```

Only this executable writes vectors. Vectors are evidence, not proof: a
change no vector exercises passes them, so bumping `ALGORITHM` on every
algorithm change stays a review obligation (§10.2).

Every decode here uses the weight `specWeight`: a type's minimum size
plus one. Rust's decoder takes the weight as a parameter; it uses
`size_of` in production and this one against the vectors and in the
differential job.
-/

open RinWire

/-- The codec's version, written into every frame (§10.1). Vectors live
under `v<ALGORITHM>/`. -/
def ALGORITHM : Nat := 1

/-! ## Text -/

def hexDigit (n : Nat) : Char := "0123456789abcdef".toList.getD n '0'

/-- Bytes as lowercase hex; `-` when there are none. -/
def hex (bs : Bytes) : String :=
  if bs.isEmpty then "-" else String.ofList (bs.flatMap fun b => [hexDigit (b.toNat / 16), hexDigit (b.toNat % 16)])

def unhexDigit (c : Char) : Option Nat :=
  if '0' ≤ c ∧ c ≤ '9' then some (c.toNat - '0'.toNat)
  else if 'a' ≤ c ∧ c ≤ 'f' then some (c.toNat - 'a'.toNat + 10)
  else none

def unhex (s : String) : Option Bytes :=
  if s = "-" then some [] else
  -- Tail-recursive, the bytes so far in reverse: a payload's length
  -- doesn't bound the stack.
  let rec go (acc : Bytes) : List Char → Option Bytes
    | [] => some acc.reverse
    | a :: b :: rest => do
      let x ← unhexDigit a
      let y ← unhexDigit b
      go ((x * 16 + y).toUInt8 :: acc) rest
    | _ => none
  go [] s.toList

def utf8 (s : String) : Bytes := s.toUTF8.toList

def errName : Err → String
  | .eof => "eof"
  | .natTooLong => "nat_too_long"
  | .natOverflow => "nat_overflow"
  | .natNonMinimal => "nat_non_minimal"
  | .natAboveMax => "nat_above_max"
  | .badBool => "bad_bool"
  | .badChar => "bad_char"
  | .badUtf8 => "bad_utf8"
  | .badSpan => "bad_span"
  | .badSymbol => "bad_symbol"
  | .badOpt => "bad_opt"
  | .badTag => "bad_tag"
  | .badRef => "bad_ref"
  | .badRoot => "bad_root"
  | .countTooLarge => "count_too_large"
  | .nodes => "nodes"
  | .alloc => "alloc"
  | .depth => "depth"
  | .trailing => "trailing"

def frameErrName : FrameErr → String
  | .length => "length"
  | .magic => "magic"
  | .crc => "crc"
  | .algorithm => "algorithm"
  | .compiler => "compiler"
  | .descriptor => "descriptor"

/-! ## Decoding with a verdict -/

/-- The weight the vectors use: a type's minimum size plus one. -/
def specWeight (t : Ty) : Nat := minSize t + 1

/-- The verdict on a payload under limits `L`: accepted, with the nodes and
allocation units it charged, or the error it was rejected with. -/
def verdict (S : Schema) (L : Limits) (bs : Bytes) : String :=
  match decodeRoot L.depth { schema := S, limits := L, w := specWeight, txt := [] } { rest := bs } with
  | .ok _ s => if s.rest = [] then s!"ok {s.nodes} {s.alloc}" else "err trailing"
  | .err e _ => s!"err {errName e}"

/-- What a payload charged, if it is accepted. -/
def usageOf (S : Schema) (L : Limits) (bs : Bytes) : Option (Nat × Nat) :=
  match decodeRoot L.depth { schema := S, limits := L, w := specWeight, txt := [] } { rest := bs } with
  | .ok _ s => if s.rest = [] then some (s.nodes, s.alloc) else none
  | .err _ _ => none

/-! ## The synthetic test schema

It uses every constructor. The Rust test code declares it through the
same `wire!` macro as Rin's listing, and its Rust descriptor must equal
this one byte for byte. Its named types are `Item` (0) and `Point` (1);
its one symbol table is `words`. -/

def natU8 : Ty := .nat 255
def natU16 : Ty := .nat 65535
def natU64 : Ty := .nat natLimit

/-- `Item`: one alternative per variant, each the product of its fields. -/
def itemTy : Ty := .sum [
  .prod [natU8],                                 -- 0 Leaf(u8)
  .prod [.char],                                 -- 1 Ch(char)
  .prod [.span],                                 -- 2 Sp(Range<usize>), a root span
  .prod [.symbol 0],                             -- 3 Word(&'static str)
  .prod [.box (.ref 0)],                         -- 4 Node(Box<Item>)
  .prod [.seq (.ref 0)],                         -- 5 Many(Vec<Item>)
  .prod [.str, .opt (.box (.ref 0))],            -- 6 Pair { name: String, next: Option<Box<Item>> }
  .prod [],                                      -- 7 Unit
  .prod [.bits32],                               -- 8 Float(f32)
  .prod [.bool],                                 -- 9 Flag(bool)
  .prod [natU64],                                -- 10 Big(u64)
  .prod [.prod [natU64, natU64]],                -- 11 Local(Range<usize>), a local span
  .prod [.ref 1],                                -- 12 Pt(Point)
  .prod [.seq .str]]                             -- 13 Words(Vec<String>)

/-- `Point { x: u16, y: u16 }`. -/
def pointTy : Ty := .prod [natU16, natU16]

/-- `Doc { text: Arc<str>, items: Vec<Item>, tag: Option<u16> }`, the root. -/
def docTy : Ty := .prod [.str, .seq (.ref 0), .opt natU16]

def testLimits : Limits := { nodes := 1000, depth := 32, alloc := 10000 }

def testSchema : Schema where
  types := [(utf8 "Item", itemTy), (utf8 "Point", pointTy)]
  tables := [(utf8 "words", [utf8 "alpha", utf8 "beta", utf8 "gamma"])]
  root := docTy
  limits := testLimits

/-! ### Values -/

def item (tag : Nat) (fields : List Val) : Val := .sum tag (.prod fields)
def leaf (n : Nat) : Val := item 0 [.nat n]
def unit : Val := item 7 []
def doc (txt : Bytes) (items : List Val) (tag : Option Nat) : Val :=
  .prod [.str txt, .seq items, .opt (tag.map .nat)]

/-- "aé€😀b": characters of one to four bytes, boundaries at 0, 1, 3, 6,
10 and 11. -/
def text : Bytes := utf8 "aé€😀b"

def fullItems : List Val := [
  leaf 0, leaf 255,
  item 1 [.char 0x61], item 1 [.char 0x10FFFF], item 1 [.char 0],
  item 2 [.span 1 3], item 2 [.span 0 11], item 2 [.span 3 3], item 2 [.span 11 11],
  item 3 [.symbol 0], item 3 [.symbol 2],
  item 4 [item 4 [leaf 1]],
  item 5 [.seq []], item 5 [.seq [leaf 1, unit]],
  item 6 [.str (utf8 "x"), .opt none], item 6 [.str [], .opt (some unit)],
  unit,
  item 8 [.bits32 0x3F800000], item 8 [.bits32 0xFFFFFFFF],
  item 9 [.bool true], item 9 [.bool false],
  item 10 [.nat natLimit], item 10 [.nat 0], item 10 [.nat 127], item 10 [.nat 128], item 10 [.nat 16384],
  item 11 [.prod [.nat 5, .nat 2]],
  item 12 [.prod [.nat 65535, .nat 0]],
  item 13 [.seq [.str (utf8 "w"), .str []]]]

def full : Bytes := encodePayload (doc text fullItems (some 65535))

/-- A payload whose items are `items`, given as their bytes. -/
def withItems (txt : Bytes) (items : List Bytes) : Bytes :=
  encodePayload (.str txt) ++ encNat items.length ++ items.flatten ++ [0]

/-- `Node` nested `n` deep around a leaf. -/
def nested : Nat → Val
  | 0 => leaf 7
  | n + 1 => item 4 [nested n]

/-! ### Cases -/

structure Case where
  label : String
  limits : Limits := testLimits
  bytes : Bytes

/-- Every case, each run under its limits. -/
def payloadCases : List Case :=
  let ok := fun (label : String) (v : Val) => ({ label, bytes := encodePayload v } : Case)
  let raw := fun (label : String) (items : List Bytes) => ({ label, bytes := withItems text items } : Case)
  -- accepted
  [ok "empty" (doc [] [] none),
   ok "full" (doc text fullItems (some 65535)),
   ok "tag_zero" (doc [] [] (some 0)),
   ok "nested_5" (doc [] [nested 5] none),
   { label := "nat_largest", bytes := withItems text [[10] ++ [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01]] },
   -- LEB128
   raw "nat_non_minimal" [[0, 0x80, 0x00]],
   raw "nat_non_minimal_long" [[10, 0xFF, 0x80, 0x00]],
   raw "nat_overflow" [[10, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02]],
   raw "nat_too_long" [[10, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x81, 0x00]],
   raw "nat_above_max" [[0, 0x80, 0x02]],
   { label := "tag_above_max", bytes := (withItems [] []).dropLast ++ [1, 0x80, 0x80, 0x04] },
   -- primitives
   raw "bad_bool" [[9, 2]],
   raw "char_surrogate" [[1] ++ encNat 0xD800],
   raw "char_surrogate_last" [[1] ++ encNat 0xDFFF],
   raw "char_above_max" [[1] ++ encNat 0x110000],
   raw "char_before_surrogates" [[1] ++ encNat 0xD7FF],
   raw "char_after_surrogates" [[1] ++ encNat 0xE000],
   raw "str_overlong" [[6, 2, 0xC0, 0x80, 0]],
   raw "str_surrogate" [[6, 3, 0xED, 0xA0, 0x80, 0]],
   raw "str_truncated_char" [[6, 1, 0xC3, 0]],
   raw "str_above_max" [[6, 4, 0xF4, 0x90, 0x80, 0x80, 0]],
   raw "str_ok_four_byte" [[6, 4, 0xF0, 0x9F, 0x98, 0x80, 0]],
   { label := "root_text_bad_utf8", bytes := [1, 0xFF, 0, 0] },
   -- spans
   raw "span_inside_char" [[2, 2, 3]],
   raw "span_end_inside_char" [[2, 0, 2]],
   raw "span_reversed" [[2, 3, 1]],
   raw "span_past_end" [[2, 0, 12]],
   raw "span_empty_at_end" [[2, 11, 11]],
   { label := "span_into_empty_text", bytes := withItems [] [[2, 0, 1]] },
   -- symbols, options, sums
   raw "symbol_last" [[3, 2]],
   raw "symbol_past_table" [[3, 3]],
   raw "opt_bad_byte" [[6, 0, 2]],
   raw "sum_bad_tag" [[14]],
   raw "sum_tag_far" [[0x80, 0x01]],
   -- sequences
   raw "seq_empty" [[5, 0]],
   raw "count_too_large" [[13, 100]],
   raw "count_at_bytes_left" [[13, 3, 0, 0, 0]],
   raw "count_one_too_many" [[13, 5, 0, 0, 0]],
   { label := "items_count_huge", bytes := encodePayload (.str []) ++ [0xFF, 0xFF, 0x03, 0] },
   -- trailing bytes
   { label := "trailing_byte", bytes := full ++ [0] },
   { label := "trailing_after_empty", bytes := encodePayload (doc [] [] none) ++ [7, 7] }]

/-- The smallest limit at which `bs` is accepted, from `lo`, if one below
`hi` is. -/
def smallest (ok : Nat → Bool) (lo hi : Nat) : Option Nat :=
  ((List.range (hi - lo)).map (· + lo)).find? ok

/-- Each budget, exactly enough and one unit short. -/
def budgetCases : List Case :=
  let go := fun (name : String) (bs : Bytes) =>
    match usageOf testSchema testLimits bs with
    | none => []
    | some (n, a) =>
      let d := (smallest (fun d => (usageOf testSchema { testLimits with depth := d } bs).isSome) 0 64).getD 0
      [{ label := s!"{name}_nodes_exact", limits := { testLimits with nodes := n }, bytes := bs },
       { label := s!"{name}_nodes_short", limits := { testLimits with nodes := n - 1 }, bytes := bs },
       { label := s!"{name}_alloc_exact", limits := { testLimits with alloc := a }, bytes := bs },
       { label := s!"{name}_alloc_short", limits := { testLimits with alloc := a - 1 }, bytes := bs },
       { label := s!"{name}_depth_exact", limits := { testLimits with depth := d }, bytes := bs },
       { label := s!"{name}_depth_short", limits := { testLimits with depth := d - 1 }, bytes := bs }]
  go "full" full ++ go "nested_5" (encodePayload (doc [] [nested 5] none)) ++
    go "words" (encodePayload (doc [] [item 13 [.seq [.str (utf8 "abc"), .str (utf8 "de")]]] none)) ++
    [{ label := "nested_too_deep", bytes := encodePayload (doc [] [nested 40] none) }]

/-- Every proper prefix of `full`. -/
def truncationCases : List Case :=
  (List.range full.length).map fun n => { label := s!"truncated_{n}", bytes := full.take n }

def caseLine (c : Case) : String :=
  s!"case {c.label} {c.limits.nodes} {c.limits.depth} {c.limits.alloc} {hex c.bytes} {verdict testSchema c.limits c.bytes}"

def payloadFile : String :=
  let header := [
    "# Generated by `lake exe rin-wire vectors`; do not edit.",
    "# The synthetic test schema's descriptor, then each case:",
    "# case LABEL NODES DEPTH ALLOC PAYLOAD (ok NODES_USED ALLOC_USED | err CLASS)",
    "# Weight: a type's minimum size plus one.",
    s!"algorithm {ALGORITHM}",
    s!"descriptor {hex (desc testSchema)}"]
  "\n".intercalate (header ++ (payloadCases ++ budgetCases ++ truncationCases).map caseLine) ++ "\n"

/-! ## CRC-32C -/

def flipBit (bs : Bytes) (i : Nat) : Bytes :=
  bs.mapIdx fun j b => if j = i / 8 then b ^^^ (1 <<< (i % 8)).toUInt8 else b

def crcLine (label : String) (bs : Bytes) : String := s!"crc {label} {hex bs} {crc32c bs}"

def crcFile : String :=
  let msg := (List.range 64).map fun i => ((i * 37 + 11) % 256).toUInt8
  let lines := [
    crcLine "check" (utf8 "123456789"),
    crcLine "empty" [],
    crcLine "zero" [0],
    crcLine "ff" [0xFF],
    crcLine "zeros_32" (List.replicate 32 0),
    crcLine "ones_32" (List.replicate 32 0xFF),
    crcLine "ascending_256" ((List.range 256).map Nat.toUInt8),
    crcLine "message" msg] ++
    -- C3: single bits
    ([0, 1, 7, 8, 255, 511].map fun i => crcLine s!"message_bit_{i}" (flipBit msg i)) ++
    -- C4: odd weights
    [crcLine "message_bits_3" (flipBit (flipBit (flipBit msg 3) 100) 400),
     crcLine "message_bits_5" (flipBit (flipBit (flipBit (flipBit (flipBit msg 0) 9) 77) 300) 511)] ++
    -- C5: bursts of up to 32 bits
    ([1, 8, 17, 32].map fun n =>
      crcLine s!"message_burst_{n}" ((List.range n).foldl (fun m i => flipBit m (64 + i)) msg))
  "\n".intercalate (["# Generated by `lake exe rin-wire vectors`; do not edit.",
    "# crc LABEL MESSAGE CRC32C (decimal)"] ++ lines) ++ "\n"

/-! ## Frames -/

def testCompiler : Bytes := (List.range 16).map Nat.toUInt8

def testHeader : Header :=
  { algorithm := ALGORITHM, algorithmLt := by decide, compiler := testCompiler, compilerLen := rfl, descriptor := desc testSchema }

def otherDescriptor : Bytes := desc { testSchema with limits := { testLimits with nodes := 999 } }

def frameLine (label : String) (bs : Bytes) : String :=
  let v := match unframe testHeader bs with
    | .ok body => s!"ok {hex body}"
    | .error e => s!"err {frameErrName e}"
  s!"frame {label} {hex bs} {v}"

def setByte (bs : Bytes) (i : Nat) (b : UInt8) : Bytes := bs.set i b

def frameFile : String :=
  let good := frame testHeader full
  let n := good.length
  let lines := [
    frameLine "good" good,
    frameLine "empty_body" (frame testHeader []),
    frameLine "too_short" (good.take (minFrame - 1)),
    frameLine "shortest" (frame { testHeader with descriptor := [] } []),
    frameLine "magic" (setByte good 0 0x72),
    frameLine "magic_last" (setByte good 3 0x42),
    frameLine "crc" (setByte good (n - 1) ((good.getD (n - 1) 0) ^^^ 1)),
    frameLine "body_bit" (flipBit good (8 * (n - 10))),
    frameLine "algorithm" (frame { testHeader with algorithm := ALGORITHM + 1, algorithmLt := by decide } full),
    frameLine "compiler" (frame { testHeader with compiler := (List.range 16).map (fun i => (i + 1).toUInt8), compilerLen := by simp } full),
    frameLine "descriptor" (frame { testHeader with descriptor := otherDescriptor } full),
    frameLine "descriptor_prefix" (frame { testHeader with descriptor := (desc testSchema).dropLast } full),
    frameLine "truncated" (good.dropLast),
    frameLine "extended" (good ++ [0])]
  "\n".intercalate (["# Generated by `lake exe rin-wire vectors`; do not edit.",
    "# The header every frame is checked against, then each case:",
    "# frame LABEL BYTES (ok BODY | err CLASS)",
    s!"header {ALGORITHM} {hex testCompiler} {hex (desc testSchema)}",
    s!"limits {minFrame} {maxFrame}"] ++ lines) ++ "\n"

/-! ## Commands -/

def writeVectors (dir : System.FilePath) : IO Unit := do
  let d := dir / s!"v{ALGORITHM}"
  IO.FS.createDirAll d
  IO.FS.writeFile (d / "payload.txt") payloadFile
  IO.FS.writeFile (d / "crc.txt") crcFile
  IO.FS.writeFile (d / "frame.txt") frameFile

/-- The schema a descriptor describes, if it is a WF schema's descriptor. -/
def readDescriptor (bs : Bytes) : Except String Schema :=
  match decodePayload metaSchema specWeight bs with
  | .error e => .error s!"the descriptor does not decode: {errName e}"
  | .ok v => match valSchema v with
    | none => .error "the descriptor is not a schema"
    | some S =>
      if !wfCheck S then .error "the schema is not well formed"
      else if desc S != bs then .error "the descriptor is not canonical"
      else .ok S

def readHexFile (p : System.FilePath) : IO Bytes := do
  match unhex (← IO.FS.readFile p).trimAscii.toString with
  | some bs => pure bs
  | none => throw (IO.userError s!"{p}: not hex")

/-- `descriptor HEX`, then `payload LABEL HEX` lines; prints `LABEL VERDICT`
for each, under the schema's own limits. -/
def runDiff (p : System.FilePath) : IO UInt32 := do
  let lines := (← IO.FS.readFile p).splitOn "\n" |>.filter (· ≠ "")
  let mut schema : Option Schema := none
  for line in lines do
    match line.splitOn " " with
    | ["descriptor", h] =>
      match (unhex h).map readDescriptor with
      | some (.ok S) => schema := some S
      | some (.error e) => IO.eprintln e; return 1
      | none => IO.eprintln "descriptor: not hex"; return 1
    | ["payload", label, h] =>
      let some S := schema | IO.eprintln "a payload before the descriptor"; return 1
      let some bs := unhex h | IO.eprintln s!"{label}: not hex"; return 1
      IO.println s!"{label} {verdict S S.limits bs}"
    | _ => IO.eprintln s!"unreadable line: {line}"; return 1
  return 0

def main (args : List String) : IO UInt32 := do
  match args with
  | ["vectors", dir] => writeVectors dir; return 0
  | ["check-descriptor", file] =>
    match readDescriptor (← readHexFile file) with
    | .ok S => IO.println s!"ok: {S.types.length} types, {S.tables.length} tables"; return 0
    | .error e => IO.eprintln e; return 1
  | ["diff", file] => runDiff file
  | _ =>
    IO.eprintln "usage: rin-wire (vectors DIR | check-descriptor FILE | diff FILE)"
    return 2
