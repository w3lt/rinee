import RinWire.Schema

/-!
# The encoding (design §11.2)

Encoding needs no type: a value's bytes follow from its constructor. Only
decoding is type-directed.
-/

namespace RinWire

/-- Unsigned LEB128, minimal: 7 bits a byte, low bits first, the top bit
set on every byte but the last. -/
def encNat (n : Nat) : Bytes :=
  if n < 128 then [n.toUInt8] else (n % 128 + 128).toUInt8 :: encNat (n / 128)
termination_by n
decreasing_by omega

/-- 32 bits, little-endian. -/
def encU32 (n : Nat) : Bytes :=
  [(n % 256).toUInt8, (n / 256 % 256).toUInt8, (n / 65536 % 256).toUInt8, (n / 16777216 % 256).toUInt8]

mutual
/-- A value's bytes. -/
def enc : Val → Bytes
  | .nat n => encNat n
  | .bool b => [if b then 1 else 0]
  | .char c => encNat c
  | .bits32 b => encU32 b
  | .str bs => encNat bs.length ++ bs
  | .span a b => encNat a ++ encNat b
  | .symbol i => encNat i
  | .seq vs => encNat vs.length ++ encList vs
  | .opt none => [0]
  | .opt (some v) => 1 :: enc v
  | .prod vs => encList vs
  | .sum t v => encNat t ++ enc v

/-- Values' bytes, one after the other. -/
def encList : List Val → Bytes
  | [] => []
  | v :: vs => enc v ++ encList vs
end

/-- A payload's bytes: its root value's. -/
def encodePayload (v : Val) : Bytes := enc v

end RinWire
