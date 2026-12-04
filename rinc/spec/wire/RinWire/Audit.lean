import RinWire.Proofs.RoundTrip
import RinWire.Proofs.Sound
import RinWire.Proofs.Payload
import RinWire.Proofs.Bounds
import RinWire.Proofs.Descriptor
import RinWire.Proofs.Frame
import RinWire.Crc32c.Algorithm

/-!
# Audit: what every theorem rests on (design §12, §13)

Each theorem below may use only Lean's three standard axioms: `propext`,
`Classical.choice` and `Quot.sound`. No `sorry` (which would show as
`sorryAx`), no `native_decide` (`Lean.ofReduceBool`), no axiom of our
own. `#guard_msgs` fails the build if any of them changes.

**T6** (termination) has no theorem: `decodeValue`, `decodeRoot` and
`decodePayload` are ordinary definitions by structural recursion on the
depth argument, with no `partial` and no `decreasing_by`, so Lean's
kernel accepts them only because they are total.
-/

open RinWire RinWire.Crc32c

-- T1
/-- info: 'RinWire.decodeValue_enc' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms decodeValue_enc

-- T2
/-- info: 'RinWire.decodeValue_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms decodeValue_sound

-- T3
/-- info: 'RinWire.decodePayload_encode' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms decodePayload_encode

-- T4
/-- info: 'RinWire.decodePayload_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms decodePayload_sound

-- T4, corollary
/-- info: 'RinWire.decodePayload_trailing' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms decodePayload_trailing

-- T5
/-- info: 'RinWire.encodePayload_inj' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms encodePayload_inj

-- T7
/-- info: 'RinWire.decodeRoot_bounds' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms decodeRoot_bounds

-- T7, corollary
/-- info: 'RinWire.decodePayload_fits' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms decodePayload_fits

-- T8
/-- info: 'RinWire.desc_inj' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms desc_inj

-- T8
/-- info: 'RinWire.wfCheck_sound' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms wfCheck_sound

-- T8
/-- info: 'RinWire.metaSchema_wf' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms metaSchema_wf

-- T9
/-- info: 'RinWire.unframe_frame' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms unframe_frame

-- T9, converse
/-- info: 'RinWire.unframe_sound' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms unframe_sound

-- the CRC-32C check value
/-- info: 'RinWire.crc32c_check' depends on axioms: [propext] -/
#guard_msgs in
#print axioms crc32c_check

-- C1, table = bitwise
/-- info: 'RinWire.Crc32c.crc32c_eq_bits' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in
#print axioms crc32c_eq_bits

-- C1, bitwise = remainder
/-- info: 'RinWire.Crc32c.crc32cBits_spec' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms crc32cBits_spec

-- C2
/-- info: 'RinWire.Crc32c.undetected_iff' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms undetected_iff

-- C3
/-- info: 'RinWire.Crc32c.single_bit' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms single_bit

-- C4
/-- info: 'RinWire.Crc32c.odd_weight' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms odd_weight

-- C5
/-- info: 'RinWire.Crc32c.burst' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms burst

-- C6, G = (x+1)·P with P irreducible
/-- info: 'RinWire.Crc32c.P_irreducible' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms P_irreducible

-- C6
/-- info: 'RinWire.Crc32c.two_bit' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms two_bit

-- C3, C4, C6: weight ≤ 3
/-- info: 'RinWire.Crc32c.weight_le_three' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms weight_le_three

-- Hamming distance 4 for every accepted frame
/-- info: 'RinWire.Crc32c.detects_weight_le_three' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms detects_weight_le_three
