import RinWire.Conform

/-!
# The descriptor (design §11.3) and well-formed schemas (§11.1)

A schema's descriptor is the schema itself, encoded with this codec under
a fixed meta-schema: a payload whose root text is empty. Names are bytes,
UTF-8 in a well-formed schema; types refer to named types and symbol
tables by index, and the descriptor carries the names in order.
-/

namespace RinWire

/-- A number the descriptor writes: below 2^64. -/
abbrev metaNat : Ty := .nat natLimit

/-- The meta-schema's one named type, `ty` (index 0): a `Ty`, as a `sum`
with one alternative per constructor, in the constructor's order. -/
def tyMeta : Ty := .sum [
  metaNat,                                          -- nat: its maximum
  .prod [], .prod [], .prod [], .prod [], .prod [],  -- bool, char, bits32, str, span
  metaNat,                                          -- symbol: its table
  .ref 0, .ref 0, .ref 0,                           -- seq, opt, box: the element
  .seq (.ref 0), .seq (.ref 0),                     -- prod, sum: the parts
  metaNat]                                          -- ref: the named type

/-- A described schema: the (empty) root text, the named types, the
symbol tables, the root type and the limits. -/
def metaRoot : Ty := .prod [
  .str,
  .seq (.prod [.str, .ref 0]),
  .seq (.prod [.str, .seq .str]),
  .ref 0,
  .prod [metaNat, metaNat, metaNat, metaNat]]

/-- The meta-schema. Its limits only bound decoding a descriptor, which
the receiver never does: it compares descriptors byte for byte. -/
def metaSchema : Schema where
  types := [([0x74, 0x79], tyMeta)]  -- "ty"
  tables := []
  root := metaRoot
  limits := { nodes := 2 ^ 20, depth := 256, alloc := 2 ^ 24, frame := 2 ^ 24 }

mutual
/-- A type, as a value of `ty`. -/
def tyVal : Ty → Val
  | .nat m => .sum 0 (.nat m)
  | .bool => .sum 1 (.prod [])
  | .char => .sum 2 (.prod [])
  | .bits32 => .sum 3 (.prod [])
  | .str => .sum 4 (.prod [])
  | .span => .sum 5 (.prod [])
  | .symbol i => .sum 6 (.nat i)
  | .seq t => .sum 7 (tyVal t)
  | .opt t => .sum 8 (tyVal t)
  | .box t => .sum 9 (tyVal t)
  | .prod ts => .sum 10 (.seq (tyListVal ts))
  | .sum ts => .sum 11 (.seq (tyListVal ts))
  | .ref i => .sum 12 (.nat i)

def tyListVal : List Ty → List Val
  | [] => []
  | t :: ts => tyVal t :: tyListVal ts
end

/-- A named type, as a value. -/
def namedVal (p : Bytes × Ty) : Val := .prod [.str p.1, tyVal p.2]

/-- A symbol table, as a value. -/
def tableVal (p : Bytes × List Bytes) : Val := .prod [.str p.1, .seq (p.2.map .str)]

/-- A schema, as a root value of the meta-schema. -/
def schemaVal (S : Schema) : Val :=
  .prod [.str [], .seq (S.types.map namedVal), .seq (S.tables.map tableVal), tyVal S.root,
    .prod [.nat S.limits.nodes, .nat S.limits.depth, .nat S.limits.alloc, .nat S.limits.frame]]

/-- A schema's descriptor. -/
def desc (S : Schema) : Bytes := encodePayload (schemaVal S)

/-! ## Reading a schema back from its value -/

mutual
/-- The type a value of `ty` describes. -/
def valTy : Val → Option Ty
  | .sum 0 (.nat m) => some (.nat m)
  | .sum 1 (.prod []) => some .bool
  | .sum 2 (.prod []) => some .char
  | .sum 3 (.prod []) => some .bits32
  | .sum 4 (.prod []) => some .str
  | .sum 5 (.prod []) => some .span
  | .sum 6 (.nat i) => some (.symbol i)
  | .sum 7 v => (valTy v).map .seq
  | .sum 8 v => (valTy v).map .opt
  | .sum 9 v => (valTy v).map .box
  | .sum 10 (.seq vs) => (valTyList vs).map .prod
  | .sum 11 (.seq vs) => (valTyList vs).map .sum
  | .sum 12 (.nat i) => some (.ref i)
  | _ => none

def valTyList : List Val → Option (List Ty)
  | [] => some []
  | v :: vs => match valTy v, valTyList vs with
    | some t, some ts => some (t :: ts)
    | _, _ => none
end

def valStr : Val → Option Bytes
  | .str n => some n
  | _ => none

def valNamed : Val → Option (Bytes × Ty)
  | .prod [.str n, v] => (valTy v).map ((n, ·))
  | _ => none

def valTable : Val → Option (Bytes × List Bytes)
  | .prod [.str n, .seq vs] => (vs.mapM valStr).map ((n, ·))
  | _ => none

/-- The schema a root value of the meta-schema describes. -/
def valSchema : Val → Option Schema
  | .prod [.str _, .seq ts, .seq tbs, r, .prod [.nat a, .nat b, .nat c, .nat d]] =>
    match ts.mapM valNamed, tbs.mapM valTable, valTy r with
    | some types, some tables, some root =>
      some { types, tables, root, limits := { nodes := a, depth := b, alloc := c, frame := d } }
    | _, _, _ => none
  | _ => none

/-! ## Well-formed schemas -/

/-- A name the descriptor can carry: UTF-8, shorter than 2^64 bytes. -/
def NameOk (n : Bytes) : Prop := validUtf8 n = true ∧ n.length ≤ natLimit

/-- `t` is well formed in `S`: its references and symbols resolve, its
sums have alternatives, its maxima are below 2^64, and it has fewer than
2^64 parts. -/
inductive TyOk (S : Schema) : Ty → Prop
  | nat {m : Nat} : m ≤ natLimit → TyOk S (.nat m)
  | bool : TyOk S .bool
  | char : TyOk S .char
  | bits32 : TyOk S .bits32
  | str : TyOk S .str
  | span : TyOk S .span
  | symbol {i : Nat} : i < S.tables.length → TyOk S (.symbol i)
  | seq {t : Ty} : TyOk S t → TyOk S (.seq t)
  | opt {t : Ty} : TyOk S t → TyOk S (.opt t)
  | box {t : Ty} : TyOk S t → TyOk S (.box t)
  | prod {ts : List Ty} : (∀ t ∈ ts, TyOk S t) → ts.length ≤ natLimit → TyOk S (.prod ts)
  | sum {ts : List Ty} : (∀ t ∈ ts, TyOk S t) → ts ≠ [] → ts.length ≤ natLimit → TyOk S (.sum ts)
  | ref {i : Nat} : i < S.types.length → TyOk S (.ref i)

/-- A well-formed schema (§11.1): every type well formed, the root a
`prod` whose first part is the root text, positive limits, and every
name, list and number its descriptor carries within the codec's range. -/
structure WF (S : Schema) : Prop where
  types : ∀ p ∈ S.types, NameOk p.1 ∧ TyOk S p.2
  tables : ∀ p ∈ S.tables, NameOk p.1 ∧ p.2.length ≤ natLimit ∧ ∀ n ∈ p.2, NameOk n
  typesLen : S.types.length ≤ natLimit
  tablesLen : S.tables.length ≤ natLimit
  root : TyOk S S.root
  rootShape : (rootShape S.root).isSome
  nodes : 0 < S.limits.nodes ∧ S.limits.nodes ≤ natLimit
  depth : 0 < S.limits.depth ∧ S.limits.depth ≤ natLimit
  alloc : S.limits.alloc ≤ natLimit
  frame : 0 < S.limits.frame ∧ S.limits.frame ≤ natLimit

/-- `NameOk`, decided. -/
def nameCheck (n : Bytes) : Bool := validUtf8 n && decide (n.length ≤ natLimit)

mutual
/-- `TyOk`, decided. -/
def tyCheck (S : Schema) : Ty → Bool
  | .nat m => decide (m ≤ natLimit)
  | .symbol i => decide (i < S.tables.length)
  | .seq t | .opt t | .box t => tyCheck S t
  | .prod ts => tyListCheck S ts && decide (ts.length ≤ natLimit)
  | .sum ts => tyListCheck S ts && !ts.isEmpty && decide (ts.length ≤ natLimit)
  | .ref i => decide (i < S.types.length)
  | _ => true

def tyListCheck (S : Schema) : List Ty → Bool
  | [] => true
  | t :: ts => tyCheck S t && tyListCheck S ts
end

/-- `WF`, decided. -/
def wfCheck (S : Schema) : Bool :=
  S.types.all (fun p => nameCheck p.1 && tyCheck S p.2) &&
  S.tables.all (fun p => nameCheck p.1 && decide (p.2.length ≤ natLimit) && p.2.all nameCheck) &&
  decide (S.types.length ≤ natLimit) && decide (S.tables.length ≤ natLimit) &&
  tyCheck S S.root && (rootShape S.root).isSome &&
  decide (0 < S.limits.nodes) && decide (S.limits.nodes ≤ natLimit) &&
  decide (0 < S.limits.depth) && decide (S.limits.depth ≤ natLimit) &&
  decide (S.limits.alloc ≤ natLimit) &&
  decide (0 < S.limits.frame) && decide (S.limits.frame ≤ natLimit)

end RinWire
