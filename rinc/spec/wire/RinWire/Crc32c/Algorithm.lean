module

public import RinWire.Crc
public import RinWire.Crc32c.Factor

/-!
# CRC-32C's algorithms and the remainder (design §13: C1, C2)

The register is reflected: bit `k` of a 32-bit value is the coefficient
of x^(31−k), and a byte's bit `j` is sent first when `j` is lowest, so
byte `b` is the polynomial with bit `j` at x^(7−j). A message is its
bytes' polynomials, the first byte highest.

**C1.** Both algorithms compute the remainder of
`ones·x^(8n) + M(x)·x^32` modulo G, plus `ones` (the initial value and
the final XOR, made explicit): `crc32c = crc32cBits`, and the reflected
value of `crc32cBits m` is that polynomial.

**C2.** A frame's error flips message bits `e` and CRC bits `ec`. It goes
undetected exactly when G divides `E(x)·x^32 + EC(x)`, whose coefficients
are the flipped bits.
-/

@[expose] public section

open Polynomial

namespace RinWire.Crc32c

open Gf2

/-- The `w` low bits of `c`, reflected: bit `k` at x^(w−1−k). -/
@[irreducible] noncomputable def refl (w c : Nat) : (ZMod 2)[X] :=
  ∑ k ∈ Finset.range w, if c.testBit k then X ^ (w - 1 - k) else 0

theorem coeff_refl (w c j : Nat) : (refl w c).coeff j = if j < w then bit (c.testBit (w - 1 - j)) else 0 := by
  unfold refl
  simp only [finsetSum_coeff]
  by_cases hj : j < w
  · rw [Finset.sum_eq_single (w - 1 - j)]
    · by_cases h : c.testBit (w - 1 - j) <;> simp [h, hj, bit, coeff_X_pow, show w - 1 - (w - 1 - j) = j by omega]
    · intro k hk hne
      simp only [Finset.mem_range] at hk
      by_cases h : c.testBit k <;> simp [h, coeff_X_pow] ; omega
    · intro h; simp at h; omega
  · rw [Finset.sum_eq_zero]
    · simp [hj]
    · intro k hk
      simp only [Finset.mem_range] at hk
      by_cases h : c.testBit k <;> simp [h, coeff_X_pow]; omega

theorem refl_xor (w a b : Nat) : refl w (a ^^^ b) = refl w a + refl w b := by
  ext j; simp only [coeff_add, coeff_refl, Nat.testBit_xor, bit_xor]; split <;> simp

theorem refl_inj {w a b : Nat} (ha : a < 2 ^ w) (hb : b < 2 ^ w) (h : refl w a = refl w b) : a = b := by
  apply Nat.eq_of_testBit_eq
  intro i
  by_cases hi : i < w
  · have := congrArg (·.coeff (w - 1 - i)) h
    simp only [coeff_refl, show w - 1 - i < w by omega, ite_true, show w - 1 - (w - 1 - i) = i by omega] at this
    cases ha' : a.testBit i <;> cases hb' : b.testBit i <;> simp_all [bit]
  · rw [Nat.testBit_eq_false_of_lt (lt_of_lt_of_le ha (Nat.pow_le_pow_right (by omega) (by omega))),
      Nat.testBit_eq_false_of_lt (lt_of_lt_of_le hb (Nat.pow_le_pow_right (by omega) (by omega)))]

theorem natDegree_refl_lt (w c : Nat) (hw : 0 < w) : (refl w c).natDegree < w := by
  rw [Nat.lt_iff_le_pred hw, natDegree_le_iff_coeff_eq_zero]
  intro j hj
  rw [coeff_refl]; simp [show ¬ j < w by omega]

theorem degree_refl_lt (c : Nat) : (refl 32 c).degree < (G).degree := by
  rw [degree_eq_natDegree G_monic.ne_zero, G_natDegree]
  exact lt_of_le_of_lt degree_le_natDegree (by exact_mod_cast natDegree_refl_lt 32 c (by omega))

/-! ## One bit, one byte -/

theorem G_eq_refl : G = X ^ 32 + refl 32 crcPoly := by
  have hb : ∀ j ≤ 32, gNat.testBit j = (j == 32 || (decide (j < 32) && crcPoly.testBit (31 - j))) := by
    decide +kernel
  ext j
  rw [coeff_toPoly, coeff_add, coeff_X_pow, coeff_refl]
  by_cases hj : j ≤ 32
  · rw [hb j hj]
    by_cases h32 : j = 32
    · subst h32; simp [bit]
    · have : j < 32 := by omega
      simp [h32, this, bit]
  · rw [Nat.testBit_eq_false_of_lt (lt_of_lt_of_le (show gNat < 2 ^ 33 by decide +kernel)
      (Nat.pow_le_pow_right (by omega) (by omega)))]
    simp [bit, show j ≠ 32 by omega, show ¬ j < 32 by omega]

theorem testBit_crcBit (z i : Nat) :
    (crcBit z).testBit i = (z.testBit (i + 1) ^^ (z.testBit 0 && crcPoly.testBit i)) := by
  unfold crcBit
  rw [Nat.testBit_zero]
  by_cases h : z % 2 = 1
  · simp [h, Nat.testBit_xor, Nat.testBit_div_two]
  · simp [h, Nat.testBit_div_two]

theorem crcBit_xor (x y : Nat) : crcBit (x ^^^ y) = crcBit x ^^^ crcBit y := by
  apply Nat.eq_of_testBit_eq; intro i
  simp only [testBit_crcBit, Nat.testBit_xor]
  cases x.testBit (i + 1) <;> cases y.testBit (i + 1) <;> cases x.testBit 0 <;> cases y.testBit 0 <;>
    cases crcPoly.testBit i <;> rfl

theorem crcBit_lt {z : Nat} (h : z < 2 ^ 32) : crcBit z < 2 ^ 32 := by
  unfold crcBit
  split
  · exact Nat.xor_lt_two_pow (by omega) (by unfold crcPoly; omega)
  · omega

/-- One bit through the register multiplies by x, modulo G. -/
theorem refl_crcBit {z : Nat} (hz : z < 2 ^ 32) :
    refl 32 (crcBit z) = refl 32 z * X + (if z % 2 = 1 then G else 0) := by
  have half : refl 32 z * X = (if z % 2 = 1 then X ^ 32 else 0) + refl 32 (z / 2) := by
    ext j
    rw [coeff_add, coeff_refl]
    cases j with
    | zero =>
      rw [coeff_mul_X_zero]
      have : (z / 2).testBit 31 = false := by
        rw [Nat.testBit_div_two]; exact Nat.testBit_eq_false_of_lt hz
      split <;> simp [this, bit]
    | succ n =>
      rw [coeff_mul_X, coeff_refl]
      have hif : (if z % 2 = 1 then (X : (ZMod 2)[X]) ^ 32 else 0).coeff (n + 1) =
          if n = 31 then bit (z.testBit 0) else 0 := by
        rw [Nat.testBit_zero]
        by_cases hz2 : z % 2 = 1 <;> by_cases hn : n = 31 <;> simp [hz2, hn, coeff_X_pow, bit]
      rw [hif]
      rcases lt_trichotomy n 31 with hn | hn | hn
      · rw [Nat.testBit_div_two, show 32 - 1 - (n + 1) + 1 = 32 - 1 - n by omega]
        simp [show n < 32 by omega, show n + 1 < 32 by omega, show n ≠ 31 by omega]
      · subst hn; simp
      · simp [show ¬ n < 32 by omega, show ¬ n + 1 < 32 by omega, show n ≠ 31 by omega]
  unfold crcBit
  by_cases h : z % 2 = 1
  · simp only [h, ite_true] at half ⊢
    rw [refl_xor, G_eq_refl]
    have two : (2 : (ZMod 2)[X]) = 0 := CharTwo.two_eq_zero
    linear_combination -half - (X ^ 32) * two
  · simp only [h, ite_false, zero_add, add_zero] at half ⊢
    exact half.symm

/-- `n` bits through the register multiply by x^n, modulo G. -/
theorem refl_repeat (n : Nat) : ∀ {z : Nat}, z < 2 ^ 32 →
    Nat.repeat crcBit n z < 2 ^ 32 ∧ ∃ q, refl 32 (Nat.repeat crcBit n z) = refl 32 z * X ^ n + q * G := by
  induction n with
  | zero => intro z hz; exact ⟨hz, 0, by simp [Nat.repeat]⟩
  | succ n ih =>
    intro z hz
    obtain ⟨hl, q, hq⟩ := ih hz
    refine ⟨crcBit_lt hl, q * X + (if (Nat.repeat crcBit n z) % 2 = 1 then 1 else 0), ?_⟩
    rw [Nat.repeat, refl_crcBit hl, hq]
    split <;> ring

/-- A byte, reflected: bit `j` at x^(7−j). -/
noncomputable def bytePoly (b : UInt8) : (ZMod 2)[X] := refl 8 b.toNat

theorem refl32_byte (b : UInt8) : refl 32 b.toNat = X ^ 24 * bytePoly b := by
  ext j
  rw [coeff_refl, coeff_X_pow_mul', bytePoly]
  have hb : b.toNat < 2 ^ 8 := b.toNat_lt
  by_cases hj : 24 ≤ j
  · rw [coeff_refl]; simp only [hj, ite_true]
    by_cases h : j < 32
    · simp [h, show j - 24 < 8 by omega, show 8 - 1 - (j - 24) = 32 - 1 - j by omega]
    · simp [h, show ¬ j - 24 < 8 by omega]
  · simp only [hj, ite_false]
    have : b.toNat.testBit (32 - 1 - j) = false :=
      Nat.testBit_eq_false_of_lt (lt_of_lt_of_le hb (Nat.pow_le_pow_right (by omega) (by omega)))
    simp [this, bit]

/-- One byte through the register. -/
theorem refl_crcByte {c : Nat} (hc : c < 2 ^ 32) (b : UInt8) :
    crcByte c b < 2 ^ 32 ∧ ∃ q, refl 32 (crcByte c b) = refl 32 c * X ^ 8 + bytePoly b * X ^ 32 + q * G := by
  have hx : c ^^^ b.toNat < 2 ^ 32 := Nat.xor_lt_two_pow hc (by have := b.toNat_lt; omega)
  obtain ⟨hl, q, hq⟩ := refl_repeat 8 hx
  refine ⟨hl, q, ?_⟩
  rw [crcByte, hq, refl_xor, refl32_byte]
  ring

/-! ## C1: the algorithms compute the remainder -/

/-- A message: its bytes' polynomials, the first byte highest. -/
noncomputable def msgPoly : List UInt8 → (ZMod 2)[X]
  | [] => 0
  | b :: bs => bytePoly b * X ^ (8 * bs.length) + msgPoly bs

/-- The initial value and the final XOR, as a polynomial: x^31 + … + 1. -/
noncomputable def ones : (ZMod 2)[X] := refl 32 0xFFFFFFFF

theorem fold_crcByte (bs : List UInt8) : ∀ {c : Nat}, c < 2 ^ 32 →
    bs.foldl crcByte c < 2 ^ 32 ∧
      ∃ q, refl 32 (bs.foldl crcByte c) = refl 32 c * X ^ (8 * bs.length) + msgPoly bs * X ^ 32 + q * G := by
  induction bs with
  | nil => intro c hc; exact ⟨hc, 0, by simp [msgPoly]⟩
  | cons b bs ih =>
    intro c hc
    obtain ⟨h1, q1, e1⟩ := refl_crcByte hc b
    obtain ⟨h2, q2, e2⟩ := ih h1
    refine ⟨h2, q1 * X ^ (8 * bs.length) + q2, ?_⟩
    rw [List.foldl_cons, e2, e1, msgPoly, List.length_cons]
    ring

/-- `r` is the remainder of `p` modulo G exactly when it has degree below
32 and G divides their difference. -/
theorem modByMonic_G_eq_iff {p r : (ZMod 2)[X]} (hr : r.degree < (G).degree) : p %ₘ G = r ↔ G ∣ p - r := by
  constructor
  · intro h
    refine ⟨p /ₘ G, ?_⟩
    rw [← h]
    linear_combination -(modByMonic_add_div p G)
  · rintro ⟨q, hq⟩
    exact (div_modByMonic_unique q r G_monic ⟨by rw [← hq]; ring, hr⟩).2

/-- **C1**, bitwise: the reflected CRC is the remainder of
`ones·x^(8n) + M(x)·x^32` modulo G, plus `ones`. -/
theorem crc32cBits_spec (bs : List UInt8) :
    crc32cBits bs < 2 ^ 32 ∧
      refl 32 (crc32cBits bs) = (ones * X ^ (8 * bs.length) + msgPoly bs * X ^ 32) %ₘ G + ones := by
  obtain ⟨h1, q, e⟩ := fold_crcByte bs (c := 0xFFFFFFFF) (by norm_num)
  refine ⟨Nat.xor_lt_two_pow h1 (by norm_num), ?_⟩
  rw [crc32cBits, refl_xor, ← ones]
  congr 1
  symm
  rw [modByMonic_G_eq_iff (degree_refl_lt _), e, ones]
  exact ⟨-q, by ring⟩

theorem repeat_mul (n : Nat) : ∀ y, Nat.repeat crcBit n (y * 2 ^ n) = y := by
  induction n with
  | zero => intro y; simp [Nat.repeat]
  | succ n ih =>
    intro y
    rw [Nat.repeat, pow_succ, ← Nat.mul_assoc, Nat.mul_right_comm, ih (y * 2)]
    unfold crcBit
    simp [Nat.mul_mod_left]

theorem repeat_xor (n x y : Nat) : Nat.repeat crcBit n (x ^^^ y) = Nat.repeat crcBit n x ^^^ Nat.repeat crcBit n y := by
  induction n with
  | zero => rfl
  | succ n ih => rw [Nat.repeat, Nat.repeat, Nat.repeat, ih, crcBit_xor]

theorem crcTable_getD {i : Nat} (h : i < 256) : crcTable.getD i 0 = Nat.repeat crcBit 8 i := by
  simp [crcTable, List.getD_eq_getElem?_getD, h]

theorem crcByteTable_eq (c : Nat) (b : UInt8) : crcByteTable c b = crcByte c b := by
  have hb := b.toNat_lt
  have split : c ^^^ b.toNat = (c / 2 ^ 8) * 2 ^ 8 ^^^ (c ^^^ b.toNat) % 2 ^ 8 := by
    apply Nat.eq_of_testBit_eq; intro i
    rw [Nat.testBit_xor, Nat.testBit_xor, Nat.testBit_mod_two_pow, Nat.testBit_mul_two_pow, Nat.testBit_xor]
    by_cases hi : i < 8
    · simp [hi, show ¬ 8 ≤ i by omega]
    · have : b.toNat.testBit i = false :=
        Nat.testBit_eq_false_of_lt (lt_of_lt_of_le hb (Nat.pow_le_pow_right (by omega) (by omega)))
      simp only [hi, show 8 ≤ i by omega, this, decide_true, decide_false, Bool.xor_false,
        Nat.testBit_div_two_pow, Nat.sub_add_cancel (show 8 ≤ i by omega)]
      cases c.testBit i <;> rfl
  rw [crcByteTable, crcByte]
  conv_rhs => rw [split, repeat_xor, repeat_mul]
  rw [crcTable_getD (Nat.mod_lt _ (by omega))]
  rfl

/-- **C1**, table: the table-driven algorithm computes the same CRC. -/
theorem crc32c_eq_bits (bs : List UInt8) : crc32c bs = crc32cBits bs := by
  unfold crc32c crc32cBits
  congr 1
  have : crcByteTable = crcByte := by funext c b; exact crcByteTable_eq c b
  rw [this]

/-! ## C2: which errors go undetected -/

/-- A message with error `e` applied, byte by byte. -/
def xorBytes (m e : List UInt8) : List UInt8 := List.zipWith (· ^^^ ·) m e

theorem msgPoly_xor : ∀ (m e : List UInt8), e.length = m.length →
    msgPoly (xorBytes m e) = msgPoly m + msgPoly e
  | [], [], _ => by simp [xorBytes, msgPoly]
  | a :: m, b :: e, h => by
    simp only [List.length_cons, Nat.add_right_cancel_iff] at h
    simp only [xorBytes, List.zipWith_cons_cons, msgPoly, List.length_zipWith, h, Nat.min_self]
    rw [show List.zipWith (· ^^^ ·) m e = xorBytes m e from rfl, msgPoly_xor m e h, bytePoly, bytePoly, bytePoly,
      UInt8.toNat_xor, refl_xor]
    ring

/-- **C2**. Flipping message bits `e` and CRC bits `ec` goes undetected —
the received CRC matches the received message — exactly when G divides
`E(x)·x^32 + EC(x)`. -/
theorem undetected_iff (m e : List UInt8) (ec : Nat) (hl : e.length = m.length) (hec : ec < 2 ^ 32) :
    crc32c (xorBytes m e) = crc32c m ^^^ ec ↔ G ∣ msgPoly e * X ^ 32 + refl 32 ec := by
  rw [crc32c_eq_bits, crc32c_eq_bits]
  obtain ⟨h1, s1⟩ := crc32cBits_spec (xorBytes m e)
  obtain ⟨h2, s2⟩ := crc32cBits_spec m
  have hlen : (xorBytes m e).length = m.length := by simp [xorBytes, hl]
  rw [hlen, msgPoly_xor m e hl] at s1
  have key : refl 32 (crc32cBits (xorBytes m e)) = refl 32 (crc32cBits m ^^^ ec) ↔
      G ∣ msgPoly e * X ^ 32 + refl 32 ec := by
    rw [refl_xor, s1, s2]
    have e1 : ones * X ^ (8 * m.length) + (msgPoly m + msgPoly e) * X ^ 32 =
        (ones * X ^ (8 * m.length) + msgPoly m * X ^ 32) + msgPoly e * X ^ 32 := by ring
    rw [e1, add_modByMonic]
    rw [show ∀ a b c d : (ZMod 2)[X], a + b + c = a + c + d ↔ b = d from fun a b c d => by
      constructor
      · intro h; have := congrArg (· - (a + c)) h; simpa [add_comm, add_left_comm, add_assoc] using this
      · intro h; rw [h]; ring]
    rw [modByMonic_G_eq_iff (degree_refl_lt ec), CharTwo.sub_eq_add]
  constructor
  · intro h; exact key.1 (congrArg _ h)
  · intro h; exact refl_inj h1 (Nat.xor_lt_two_pow h2 hec) (key.2 h)

/-! ## Hamming distance 4 for every accepted frame -/

/-- How many of the `w` low bits of `c` are set. -/
def bitCount (w c : Nat) : Nat := ((Finset.range w).filter (fun k => c.testBit k)).card

/-- How many bits an error flips in the message. -/
def msgWeight (e : List UInt8) : Nat := (e.map (fun b => bitCount 8 b.toNat)).sum

theorem support_add_of_disjoint {p q : (ZMod 2)[X]} (h : ∀ j, p.coeff j = 0 ∨ q.coeff j = 0) :
    (p + q).support = p.support ∪ q.support := by
  ext j
  simp only [mem_support_iff, coeff_add, Finset.mem_union]
  rcases h j with h | h <;> simp [h]

theorem card_support_add {p q : (ZMod 2)[X]} (h : ∀ j, p.coeff j = 0 ∨ q.coeff j = 0) :
    (p + q).support.card = p.support.card + q.support.card := by
  rw [support_add_of_disjoint h, Finset.card_union_of_disjoint]
  rw [Finset.disjoint_left]
  intro j hp hq
  rw [mem_support_iff] at hp hq
  rcases h j with h | h <;> contradiction

theorem card_support_mul_X_pow (p : (ZMod 2)[X]) (n : Nat) : (p * X ^ n).support.card = p.support.card := by
  have : (p * X ^ n).support = p.support.image (· + n) := by
    ext j
    simp only [mem_support_iff, coeff_mul_X_pow', Finset.mem_image]
    constructor
    · intro h
      by_cases hn : n ≤ j
      · exact ⟨j - n, by rw [ite_eq_left hn] at h; exact h, by omega⟩
      · rw [ite_eq_right hn] at h; exact absurd rfl h
    · rintro ⟨a, ha, rfl⟩
      rw [ite_eq_left (by omega), Nat.add_sub_cancel]; exact ha
  rw [this, Finset.card_image_of_injective _ (add_left_injective n)]

theorem card_support_refl (w c : Nat) : (refl w c).support.card = bitCount w c := by
  have : (refl w c).support = ((Finset.range w).filter (fun k => c.testBit k)).image (w - 1 - ·) := by
    ext j
    simp only [mem_support_iff, coeff_refl, Finset.mem_image, Finset.mem_filter, Finset.mem_range]
    constructor
    · intro h
      by_cases hj : j < w
      · rw [ite_eq_left hj] at h
        refine ⟨w - 1 - j, ⟨by omega, ?_⟩, by omega⟩
        cases hb : c.testBit (w - 1 - j)
        · rw [hb] at h; exact absurd rfl h
        · rfl
      · rw [ite_eq_right hj] at h; exact absurd rfl h
    · rintro ⟨k, ⟨hk, hb⟩, rfl⟩
      rw [ite_eq_left (by omega), show w - 1 - (w - 1 - k) = k by omega, hb]
      exact one_ne_zero
  rw [this, bitCount, Finset.card_image_of_injOn]
  intro a ha b hb hab
  simp only [Finset.coe_filter, Finset.mem_range, Set.mem_ofPred_eq] at ha hb
  simp only at hab
  omega

theorem coeff_refl_of_le {w c j : Nat} (h : w ≤ j) : (refl w c).coeff j = 0 := by
  rw [coeff_refl, ite_eq_right (by omega)]

theorem coeff_msgPoly_of_le : ∀ (bs : List UInt8) {j : Nat}, 8 * bs.length ≤ j → (msgPoly bs).coeff j = 0
  | [], _, _ => by simp [msgPoly]
  | b :: bs, j, h => by
    rw [msgPoly, coeff_add, coeff_mul_X_pow', coeff_msgPoly_of_le bs (by simp at h; omega)]
    rw [List.length_cons] at h
    rw [ite_eq_left (by omega), bytePoly, coeff_refl_of_le (by omega), add_zero]

theorem card_support_msgPoly : ∀ bs : List UInt8, (msgPoly bs).support.card = msgWeight bs
  | [] => by simp [msgPoly, msgWeight]
  | b :: bs => by
    rw [msgPoly, card_support_add, card_support_mul_X_pow, card_support_msgPoly bs, bytePoly,
      card_support_refl]
    · simp [msgWeight]
    intro j
    by_cases hj : 8 * bs.length ≤ j
    · exact Or.inr (coeff_msgPoly_of_le bs hj)
    · left; rw [coeff_mul_X_pow', ite_eq_right hj]

/-- **Hamming distance 4.** In a message of `n` bytes with `8n + 32 ≤
2^31 − 1` (every accepted frame: §10.1's limit is 2^28 − 1 bytes, CRC
included), every error that flips between one and three bits, of the
message and the CRC together, is detected. -/
theorem detects_weight_le_three (m e : List UInt8) (ec : Nat) (hl : e.length = m.length) (hec : ec < 2 ^ 32)
    (hn : 8 * m.length + 32 ≤ 2 ^ 31 - 1) (hw : 0 < msgWeight e + bitCount 32 ec)
    (hw' : msgWeight e + bitCount 32 ec ≤ 3) : crc32c (xorBytes m e) ≠ crc32c m ^^^ ec := by
  rw [Ne, undetected_iff m e ec hl hec]
  have disj : ∀ j, (msgPoly e * X ^ 32).coeff j = 0 ∨ (refl 32 ec).coeff j = 0 := by
    intro j
    by_cases hj : 32 ≤ j
    · exact Or.inr (coeff_refl_of_le hj)
    · left; rw [coeff_mul_X_pow', ite_eq_right hj]
  have card : (msgPoly e * X ^ 32 + refl 32 ec).support.card = msgWeight e + bitCount 32 ec := by
    rw [card_support_add disj, card_support_mul_X_pow, card_support_msgPoly, card_support_refl]
  apply weight_le_three
  · intro h0; rw [h0, support_zero, Finset.card_empty] at card; omega
  · omega
  · have : (msgPoly e * X ^ 32 + refl 32 ec).natDegree ≤ 8 * m.length + 31 := by
      rw [natDegree_le_iff_coeff_eq_zero]
      intro j hj
      rw [coeff_add, coeff_mul_X_pow', coeff_refl_of_le (by omega), add_zero]
      split
      · exact coeff_msgPoly_of_le e (by omega)
      · rfl
    omega

end RinWire.Crc32c

end
