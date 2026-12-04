import RinWire.Encode
import RinWire.Crc

/-!
# The frame (design §10.1)

```
magic        "RINA"                        4 bytes
algorithm    u32 LE
compiler     16 bytes
descriptor   nat length + bytes
body         to the end, less 4
crc          CRC-32C (u32 LE) over every byte before it
```

The receiver knows the header it expects, `r`, and `unframe r` checks the
frame against it in the order of §10.1, each failure its own error. The
body is then decoded by `decodePayload`, and validated by Rin.
-/

namespace RinWire

/-- "RINA". -/
def magic : Bytes := [0x52, 0x49, 0x4E, 0x41]

/-- The longest frame: 8 × `maxFrame` ≤ 2^31 − 1, so two bit errors in a
frame are never 2^31 − 1 bits apart, and C6 detects them. -/
def maxFrame : Nat := 2 ^ 28 - 1

/-- The shortest frame: magic, algorithm, compiler, a one-byte descriptor
length, an empty descriptor and body, and the CRC. -/
def minFrame : Nat := 4 + 4 + 16 + 1 + 4

/-- What sender and receiver must agree on. -/
structure Header where
  /-- The codec's version: `ALGORITHM`, a `u32` as the frame writes it. -/
  algorithm : Nat
  algorithmLt : algorithm < 2 ^ 32
  /-- The compiler's identity: `COMPILER_ID`. -/
  compiler : Bytes
  compilerLen : compiler.length = 16
  /-- The schema's descriptor. -/
  descriptor : Bytes

/-- The descriptor as the frame carries it: its length, then its bytes. -/
def Header.desc (h : Header) : Bytes := encNat h.descriptor.length ++ h.descriptor

/-- Everything the CRC covers. -/
def framePre (h : Header) (body : Bytes) : Bytes :=
  magic ++ encU32 h.algorithm ++ h.compiler ++ h.desc ++ body

/-- A frame. -/
def frame (h : Header) (body : Bytes) : Bytes :=
  framePre h body ++ encU32 (crc32c (framePre h body))

/-- Why a frame was rejected. -/
inductive FrameErr where
  /-- Longer than `maxFrame`, or shorter than `minFrame`. -/
  | length
  | magic
  | crc
  | algorithm
  | compiler
  | descriptor
  deriving Repr, DecidableEq

/-- The body of a frame that has the header `r`, checked in the order of
§10.1: length, magic, CRC, algorithm, compiler, descriptor. -/
def unframe (r : Header) (bs : Bytes) : Except FrameErr Bytes :=
  if bs.length < minFrame ∨ maxFrame < bs.length then .error .length
  else if bs.take 4 ≠ magic then .error .magic
  else
    let pre := bs.take (bs.length - 4)
    if bs.drop (bs.length - 4) ≠ encU32 (crc32c pre) then .error .crc
    else
      let rest := pre.drop 4
      if rest.take 4 ≠ encU32 r.algorithm then .error .algorithm
      else if (rest.drop 4).take 16 ≠ r.compiler then .error .compiler
      else
        let rest := rest.drop 20
        if rest.take r.desc.length ≠ r.desc then .error .descriptor
        else .ok (rest.drop r.desc.length)

end RinWire
