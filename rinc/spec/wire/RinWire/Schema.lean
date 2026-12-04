/-!
# The schema language (design §11.1)

A schema names types, symbol tables, a root type and limits. Values are
the trees a type describes. Nothing here is specific to Rin: Rin's
listing is one schema, and the codec is generic over all of them.
-/

namespace RinWire

/-- Bytes, as the wire carries them. -/
abbrev Bytes := List UInt8

/-- A type of the schema language. -/
inductive Ty where
  /-- An unsigned integer no larger than `max`, which is below 2^64. -/
  | nat (max : Nat)
  | bool
  /-- A Unicode scalar value. -/
  | char
  /-- 32 raw bits: an `f32`'s `to_bits`. -/
  | bits32
  /-- A UTF-8 string. -/
  | str
  /-- A `(start, end)` range of the root text. -/
  | span
  /-- An index into the schema's symbol table `table`. -/
  | symbol (table : Nat)
  | seq (elem : Ty)
  | opt (elem : Ty)
  /-- A separate allocation; encoded exactly as `elem`. -/
  | box (elem : Ty)
  /-- Its parts, in order. -/
  | prod (parts : List Ty)
  /-- One of its alternatives, tagged by its index. -/
  | sum (alts : List Ty)
  /-- The schema's named type `name`, for recursion. -/
  | ref (name : Nat)
  deriving Repr, Inhabited

/-- The limits a decoder enforces. -/
structure Limits where
  /-- Value nodes, sequence elements counted too. -/
  nodes : Nat
  /-- Nesting of type constructors. -/
  depth : Nat
  /-- Abstract allocation units, under a weight function. -/
  alloc : Nat
  /-- Bytes in a frame. -/
  frame : Nat
  deriving Repr, DecidableEq, Inhabited

/-- A schema: named types (referred to by index), symbol tables, the root
type and limits. -/
structure Schema where
  types : List (String × Ty)
  tables : List (String × List String)
  root : Ty
  limits : Limits
  deriving Repr, Inhabited

/-- The values types describe. A `box` and a `ref` have no node of their
own: their value is the value of the type they hold or name. -/
inductive Val where
  | nat (n : Nat)
  | bool (b : Bool)
  | char (c : Nat)
  | bits32 (b : Nat)
  | str (bytes : Bytes)
  | span (start stop : Nat)
  | symbol (index : Nat)
  | seq (items : List Val)
  | opt (item : Option Val)
  | prod (parts : List Val)
  | sum (tag : Nat) (item : Val)
  deriving Repr, Inhabited

/-- The largest value a `nat` may carry: 2^64 − 1. -/
def natLimit : Nat := 2 ^ 64 - 1

/-- The named type `i`. -/
def Schema.type? (S : Schema) (i : Nat) : Option Ty := (S.types[i]?).map (·.2)

/-- The size of symbol table `i`, or 0 if there is none. -/
def Schema.tableSize (S : Schema) (i : Nat) : Nat := ((S.tables[i]?).map (·.2.length)).getD 0

/-! ## UTF-8 and the root text's characters -/

/-- Whether `b` continues a UTF-8 character: `10xxxxxx`. -/
def isCont (b : UInt8) : Bool := b.toNat / 64 = 2

/-- Whether `bs` is well-formed UTF-8 (Unicode §3.9, table 3-7): no
overlong forms, no surrogates, nothing above U+10FFFF. -/
def validUtf8 : Bytes → Bool
  | [] => true
  | b :: rest =>
    let b := b.toNat
    if b < 0x80 then validUtf8 rest
    else if b < 0xC2 then false
    else if b < 0xE0 then
      match rest with
      | c :: rest => isCont c && validUtf8 rest
      | _ => false
    else if b < 0xF0 then
      match rest with
      | c1 :: c2 :: rest =>
        let lo := if b = 0xE0 then 0xA0 else 0x80
        let hi := if b = 0xED then 0x9F else 0xBF
        decide (lo ≤ c1.toNat) && decide (c1.toNat ≤ hi) && isCont c2 && validUtf8 rest
      | _ => false
    else if b < 0xF5 then
      match rest with
      | c1 :: c2 :: c3 :: rest =>
        let lo := if b = 0xF0 then 0x90 else 0x80
        let hi := if b = 0xF4 then 0x8F else 0xBF
        decide (lo ≤ c1.toNat) && decide (c1.toNat ≤ hi) && isCont c2 && isCont c3 && validUtf8 rest
      | _ => false
    else false

/-- Whether offset `i` of the UTF-8 text `txt` is on a character
boundary: its end, or a byte that doesn't continue a character. -/
def boundary (txt : Bytes) (i : Nat) : Bool :=
  i = txt.length || (match txt[i]? with | some b => !isCont b | none => false)

/-- Whether `(a, b)` is a span of `txt`: ordered, inside it, on
characters. -/
def validSpan (txt : Bytes) (a b : Nat) : Bool :=
  decide (a ≤ b) && decide (b ≤ txt.length) && boundary txt a && boundary txt b

/-- Whether `c` is a Unicode scalar value. -/
def scalar (c : Nat) : Bool := decide (c ≤ 0x10FFFF) && !(decide (0xD800 ≤ c) && decide (c ≤ 0xDFFF))

end RinWire
