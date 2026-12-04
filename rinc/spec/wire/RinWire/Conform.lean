import RinWire.Decode

/-!
# Conformance and usage

What the theorems are stated in: whether a value is one of a type, nested
at most `d` deep, with its spans valid in the root text (`conforms`), and
what decoding it charges (`usage`). Both follow the decoder's recursion
exactly.
-/

namespace RinWire

/-- `f` holds of each type and its value, pairwise, and there are as many
of each. -/
def allTwo (f : Ty → Val → Bool) : List Ty → List Val → Bool
  | [], [] => true
  | t :: ts, v :: vs => f t v && allTwo f ts vs
  | _, _ => false

/-- One level of `conforms`, `k` checking what is nested. -/
def conformsStep (c : Ctx) (k : Ty → Val → Bool) : Ty → Val → Bool
  | .nat max, .nat n => decide (n ≤ max) && decide (n ≤ natLimit)
  | .bool, .bool _ => true
  | .char, .char x => scalar x
  | .bits32, .bits32 b => decide (b < 2 ^ 32)
  | .str, .str bs => decide (bs.length ≤ natLimit) && validUtf8 bs
  | .span, .span a b => decide (b ≤ natLimit) && validSpan c.txt a b
  | .symbol i, .symbol n => decide (n ≤ natLimit) && decide (n < c.schema.tableSize i)
  | .seq u, .seq vs => decide (vs.length ≤ natLimit) && vs.all (k u)
  | .opt _, .opt none => true
  | .opt u, .opt (some x) => k u x
  | .box u, x => k u x
  | .prod us, .prod vs => allTwo k us vs
  | .sum us, .sum n x => decide (n ≤ natLimit) && (match us[n]? with | some u => k u x | none => false)
  | .ref i, x => match c.schema.type? i with | some u => k u x | none => false
  | _, _ => false

/-- Whether `v` is a value of type `t`, nested at most `d` deep, every
number it writes below 2^64 and its spans valid in `c.txt`. -/
def conforms (c : Ctx) : Nat → Ty → Val → Bool
  | 0, _, _ => false
  | d + 1, t, v => conformsStep c (conforms c d) t v

/-- Nodes and allocation units, added. -/
def add2 (a b : Nat × Nat) : Nat × Nat := (a.1 + b.1, a.2 + b.2)

/-- `f`'s usage of each value, added. -/
def sumUsage (f : Val → Nat × Nat) : List Val → Nat × Nat
  | [] => (0, 0)
  | v :: vs => add2 (f v) (sumUsage f vs)

/-- `f`'s usage of each type and its value, pairwise, added. -/
def sumUsage2 (f : Ty → Val → Nat × Nat) : List Ty → List Val → Nat × Nat
  | t :: ts, v :: vs => add2 (f t v) (sumUsage2 f ts vs)
  | _, _ => (0, 0)

/-- One level of `usage` past the value's own node, `k` measuring what
is nested. -/
def usageStep (c : Ctx) (k : Ty → Val → Nat × Nat) : Ty → Val → Nat × Nat
  | .str, .str bs => (0, bs.length)
  | .seq u, .seq vs => add2 (vs.length, vs.length * c.w u) (sumUsage (k u) vs)
  | .opt u, .opt (some x) => k u x
  | .box u, x => add2 (0, c.w u) (k u x)
  | .prod us, .prod vs => sumUsage2 k us vs
  | .sum us, .sum n x => match us[n]? with | some u => k u x | none => (0, 0)
  | .ref i, x => match c.schema.type? i with | some u => k u x | none => (0, 0)
  | _, _ => (0, 0)

/-- The nodes and allocation units decoding `v` as a `t` charges. -/
def usage (c : Ctx) : Nat → Ty → Val → Nat × Nat
  | 0, _, _ => (0, 0)
  | d + 1, t, v => add2 (1, 0) (usageStep c (usage c d) t v)

end RinWire
