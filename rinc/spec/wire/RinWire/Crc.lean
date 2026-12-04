module

/-!
# CRC-32C, as computed (design §13)

Castagnoli's polynomial 0x1EDC6F41, reflected (0x82F63B78), initial value
and final XOR 0xFFFFFFFF, input and output reflected. Two algorithms: the
bitwise shift register, and the table-driven one Rust implements. C1
(`RinWire.Crc32c`, with Mathlib) proves them equal to each other and to
the remainder modulo the generator.
-/

@[expose] public section

namespace RinWire

/-- The reflected generator, without its x^32 term. -/
def crcPoly : Nat := 0x82F63B78

/-- One bit through the reflected shift register. -/
def crcBit (c : Nat) : Nat := if c % 2 = 1 then c / 2 ^^^ crcPoly else c / 2

/-- Eight bits: the register after taking in byte `b`. -/
def crcByte (c : Nat) (b : UInt8) : Nat :=
  (Nat.repeat crcBit 8) (c ^^^ b.toNat)

/-- CRC-32C, bit by bit. -/
def crc32cBits (bs : List UInt8) : Nat := bs.foldl crcByte 0xFFFFFFFF ^^^ 0xFFFFFFFF

/-- The table: entry `i` is `i` run through eight bits of the register. -/
def crcTable : List Nat := (List.range 256).map (Nat.repeat crcBit 8)

/-- One byte through the table. -/
def crcByteTable (c : Nat) (b : UInt8) : Nat :=
  c / 256 ^^^ crcTable.getD ((c ^^^ b.toNat) % 256) 0

/-- CRC-32C, table-driven: the algorithm Rust implements. -/
def crc32c (bs : List UInt8) : Nat := bs.foldl crcByteTable 0xFFFFFFFF ^^^ 0xFFFFFFFF

end RinWire

end
