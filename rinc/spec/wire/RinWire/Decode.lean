import RinWire.Encode

/-!
# The decoder and its budgets (design §11.4)

The decoder runs in a state monad that keeps its state on failure as well
as on success, so what it has charged and built is known at the end of
every execution, accepted or rejected (T7).

Budgets count up: `nodes` and `alloc` are what has been charged, and a
charge fails, changing nothing, if it would pass the limit. `builtNodes`
and `builtAlloc` count what has been built (a value node) or allocated
(a sequence's or a box's storage, a string): every construction comes
after the charge that covers it.

Depth is the decoder's structural argument: each type constructor
entered takes one, and at none left decoding fails. So the decoder is
total by structural recursion, which Lean checks (T6).
-/

namespace RinWire

variable {α β : Type}

/-- Why bytes were rejected. -/
inductive Err where
  /-- The bytes end too early. -/
  | eof
  /-- A `nat` longer than ten bytes. -/
  | natTooLong
  /-- A `nat` of 2^64 or more. -/
  | natOverflow
  /-- A `nat` with a needless zero byte at its end. -/
  | natNonMinimal
  /-- A `nat` above its type's maximum. -/
  | natAboveMax
  | badBool
  /-- A `char` that isn't a Unicode scalar value. -/
  | badChar
  | badUtf8
  | badSpan
  | badSymbol
  /-- An `opt` byte other than 0 or 1. -/
  | badOpt
  /-- A `sum` tag with no alternative. -/
  | badTag
  /-- A `ref` to no named type (never, in a well-formed schema). -/
  | badRef
  /-- A root that isn't a `prod` starting with `str` (never, in a
  well-formed schema). -/
  | badRoot
  /-- A sequence longer than the bytes left could hold. -/
  | countTooLarge
  /-- The node budget is spent. -/
  | nodes
  /-- The allocation budget is spent. -/
  | alloc
  /-- Nested deeper than the depth limit. -/
  | depth
  /-- Bytes after the root value. -/
  | trailing
  deriving Repr, DecidableEq, Inhabited

/-- What decoding reads but never changes. -/
structure Ctx where
  schema : Schema
  limits : Limits
  /-- The weight of a type: its allocation units, per element of a
  sequence or per box. -/
  w : Ty → Nat
  /-- The root text, that spans are checked against. -/
  txt : Bytes

/-- What decoding changes. -/
structure St where
  /-- The bytes not yet read. -/
  rest : Bytes
  /-- Nodes charged. -/
  nodes : Nat := 0
  /-- Allocation units charged. -/
  alloc : Nat := 0
  /-- Value nodes built. -/
  builtNodes : Nat := 0
  /-- Allocation units allocated. -/
  builtAlloc : Nat := 0

/-- How a step ends: with its result, or failing; in either case with the
state it ends in. -/
inductive Res (α : Type) where
  | ok (a : α) (s : St)
  | err (e : Err) (s : St)

/-- A decoding step. -/
def M (α : Type) : Type := Ctx → St → Res α

def M.pure (a : α) : M α := fun _ s => .ok a s

def M.bind (x : M α) (f : α → M β) : M β := fun c s =>
  match x c s with
  | .ok a s' => f a c s'
  | .err e s' => .err e s'

instance : Monad M where
  pure := M.pure
  bind := M.bind

/-- Fails with `e`. -/
def fail (e : Err) : M α := fun _ s => .err e s

/-- The context. -/
def ctx : M Ctx := fun c s => .ok c s

/-- How many bytes are left. -/
def left : M Nat := fun _ s => .ok s.rest.length s

/-- The next byte. -/
def byte : M UInt8 := fun _ s =>
  match s.rest with
  | [] => .err .eof s
  | b :: r => .ok b { s with rest := r }

/-- The next `n` bytes. -/
def take (n : Nat) : M Bytes := fun _ s =>
  if n ≤ s.rest.length then .ok (s.rest.take n) { s with rest := s.rest.drop n } else .err .eof s

/-- Charges `k` nodes, if the limit allows. -/
def chargeNodes (k : Nat) : M Unit := fun c s =>
  if s.nodes + k ≤ c.limits.nodes then .ok () { s with nodes := s.nodes + k } else .err .nodes s

/-- Charges `k` allocation units, if the limit allows. -/
def chargeAlloc (k : Nat) : M Unit := fun c s =>
  if s.alloc + k ≤ c.limits.alloc then .ok () { s with alloc := s.alloc + k } else .err .alloc s

/-- Builds `n` value nodes and allocates `a` units. -/
def build (n a : Nat) : M Unit := fun _ s =>
  .ok () { s with builtNodes := s.builtNodes + n, builtAlloc := s.builtAlloc + a }

/-- Runs `x` with root text `txt`. -/
def withTxt (txt : Bytes) (x : M α) : M α := fun c s => x { c with txt := txt } s

/-- The rest of a LEB128 `nat`, its value so far `acc` and the shift of
the next byte `shift`; `k` more bytes may follow the next. The tenth byte
(at `k = 0`) may only be 0 or 1, else the value would reach 2^64. -/
def natLoop : Nat → Nat → Nat → M Nat
  | k, shift, acc => do
    let b ← byte
    let low := b.toNat % 128
    if b.toNat < 128 then
      if 0 < shift ∧ low = 0 then fail .natNonMinimal
      else if k = 0 ∧ 1 < low then fail .natOverflow
      else pure (acc + low * 2 ^ shift)
    else
      match k with
      | 0 => fail .natTooLong
      | k + 1 => natLoop k (shift + 7) (acc + low * 2 ^ shift)

/-- A canonical LEB128 `nat`: at most ten bytes, minimal, below 2^64. -/
def readNat : M Nat := natLoop 9 0 0

mutual
/-- The fewest bytes a value of the type can take (a lower bound: a
`ref` counts none). -/
def minSize : Ty → Nat
  | .bits32 => 4
  | .span => 2
  | .box t => minSize t
  | .prod ts => minSizeList ts
  | .ref _ => 0
  | _ => 1

def minSizeList : List Ty → Nat
  | [] => 0
  | t :: ts => minSize t + minSizeList ts
end

/-- `n` values, each read with `f`. -/
def many (f : M Val) : Nat → M (List Val)
  | 0 => pure []
  | n + 1 => do
    let v ← f
    let vs ← many f n
    pure (v :: vs)

/-- A value of each type, in order, each read with `f`. -/
def decodeList (f : Ty → M Val) : List Ty → M (List Val)
  | [] => pure []
  | t :: ts => do
    let v ← f t
    let vs ← decodeList f ts
    pure (v :: vs)

/-- A value of type `t`, nested at most `d` deep. Each value charges a
node before anything else, and is built last. -/
def decodeValue : Nat → Ty → M Val
  | 0, _ => fail .depth
  | d + 1, t => do
    chargeNodes 1
    let v ← match t with
      | .nat max => do
        let n ← readNat
        if n ≤ max then pure (.nat n) else fail .natAboveMax
      | .bool => do
        let b ← byte
        if b = 0 then pure (.bool false) else if b = 1 then pure (.bool true) else fail .badBool
      | .char => do
        let c ← readNat
        if scalar c then pure (.char c) else fail .badChar
      | .bits32 => do
        let b0 ← byte
        let b1 ← byte
        let b2 ← byte
        let b3 ← byte
        pure (.bits32 (b0.toNat + 256 * b1.toNat + 65536 * b2.toNat + 16777216 * b3.toNat))
      | .str => do
        let n ← readNat
        chargeAlloc n
        let bs ← take n
        if validUtf8 bs then do
          build 0 n
          pure (.str bs)
        else fail .badUtf8
      | .span => do
        let a ← readNat
        let b ← readNat
        let c ← ctx
        if validSpan c.txt a b then pure (.span a b) else fail .badSpan
      | .symbol i => do
        let k ← readNat
        let c ← ctx
        if k < c.schema.tableSize i then pure (.symbol k) else fail .badSymbol
      | .seq u => do
        let n ← readNat
        let r ← left
        if 0 < minSize u ∧ r / minSize u < n then fail .countTooLarge
        else do
          let c ← ctx
          chargeNodes n
          chargeAlloc (n * c.w u)
          build 0 (n * c.w u)
          let vs ← many (decodeValue d u) n
          pure (.seq vs)
      | .opt u => do
        let b ← byte
        if b = 0 then pure (.opt none)
        else if b = 1 then do
          let v ← decodeValue d u
          pure (.opt (some v))
        else fail .badOpt
      | .box u => do
        let c ← ctx
        chargeAlloc (c.w u)
        let v ← decodeValue d u
        build 0 (c.w u)
        pure v
      | .prod us => do
        let vs ← decodeList (decodeValue d) us
        pure (.prod vs)
      | .sum us => do
        let k ← readNat
        match us[k]? with
        | some u => do
          let v ← decodeValue d u
          pure (.sum k v)
        | none => fail .badTag
      | .ref i => do
        let c ← ctx
        match c.schema.type? i with
        | some u => decodeValue d u
        | none => fail .badRef
    build 1 0
    pure v

/-- The root value, nested at most `d` deep: a `prod` whose first part is
the root text, which the spans of the other parts refer to. -/
def decodeRoot : Nat → M Val
  | 0 => fail .depth
  | d + 1 => do
    chargeNodes 1
    let c ← ctx
    match c.schema.root with
    | .prod (.str :: us) => do
      let t ← decodeValue d .str
      match t with
      | .str txt => do
        let vs ← withTxt txt (decodeList (decodeValue d) us)
        build 1 0
        pure (.prod (t :: vs))
      | _ => fail .badRoot
    | _ => fail .badRoot

/-- The context a payload is decoded in: the schema's own limits, the
weight `w`, no root text yet. -/
def rootCtx (S : Schema) (w : Ty → Nat) : Ctx := { schema := S, limits := S.limits, w := w, txt := [] }

/-- A payload: the root value, with no byte after it. -/
def decodePayload (S : Schema) (w : Ty → Nat) (bs : Bytes) : Except Err Val :=
  match decodeRoot S.limits.depth (rootCtx S w) { rest := bs } with
  | .ok v s => if s.rest = [] then .ok v else .error .trailing
  | .err e _ => .error e

end RinWire
