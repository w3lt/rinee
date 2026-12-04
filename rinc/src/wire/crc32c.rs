//! CRC-32C (Castagnoli), table-driven (design §13). Lean: `RinWire/Crc.lean`
//! defines this algorithm (`crc32c`), and `RinWire/Crc32c/Algorithm.lean`
//! proves it computes the remainder modulo the generator (C1).

/// The reflected generator, without its x^32 term (Lean: `crcPoly`).
const POLY: u32 = 0x82F6_3B78;

/// One bit through the reflected shift register (Lean: `crcBit`).
const fn bit(c: u32) -> u32 {
    if c & 1 == 1 { (c >> 1) ^ POLY } else { c >> 1 }
}

/// Entry `i` is `i` run through eight bits of the register (Lean:
/// `crcTable`).
const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = bit(c);
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// CRC-32C of `bytes`: initial value and final XOR `0xFFFF_FFFF`, input and
/// output reflected (Lean: `crc32c`, one byte at a time as `crcByteTable`).
pub(crate) fn crc32c(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |c, &b| (c >> 8) ^ TABLE[((c ^ u32::from(b)) & 0xFF) as usize])
}
