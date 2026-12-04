module

public import RinWire.Crc32c.Poly
public import Mathlib.FieldTheory.Finite.Extension
public import Mathlib.RingTheory.AdjoinRoot
public import Mathlib.GroupTheory.OrderOfElement
public import Mathlib.Tactic.NormNum.Prime

/-!
# CRC-32C's generator and what it detects (design §13: C3–C6)

G = x^32 + x^28 + … + 1 (0x1EDC6F41 with its x^32 term) is (x + 1)·P,
with P of degree 31 irreducible (by Rabin's test: P divides x^(2^31) − x,
computed in the kernel, and is coprime to x^2 − x). Since 2^31 − 1 is
prime, x has order 2^31 − 1 modulo P, which is what makes two-bit errors
closer than that detectable.

An error is a polynomial `W` over GF(2): its coefficients are the flipped
bits (`RinWire.Crc32c.Algorithm` relates it to bytes: C2). It goes
undetected exactly when G divides it.
-/

@[expose] public section

open Polynomial

namespace RinWire.Crc32c

open Gf2

/-- G, with its x^32 term, unreflected. -/
def gNat : Nat := 0x11EDC6F41
/-- P = G / (x + 1). -/
def pNat : Nat := 0xF5B4253F

/-- G, as a polynomial. -/
scoped notation "G" => RinWire.Gf2.toPoly RinWire.Crc32c.gNat
/-- P, as a polynomial. -/
scoped notation "P" => RinWire.Gf2.toPoly RinWire.Crc32c.pNat

theorem natDegree_toPoly {n d : Nat} (h1 : n.testBit d = true) (h2 : n < 2 ^ (d + 1)) :
    (toPoly n).natDegree = d ∧ (toPoly n).leadingCoeff = 1 := by
  have hle : (toPoly n).natDegree ≤ d := by
    rw [natDegree_le_iff_coeff_eq_zero]
    intro j hj
    rw [coeff_toPoly, Nat.testBit_eq_false_of_lt (lt_of_lt_of_le h2 (Nat.pow_le_pow_right (by omega)
      (by exact_mod_cast hj)))]
    rfl
  have hc : (toPoly n).coeff d = 1 := by rw [coeff_toPoly, h1]; rfl
  have hd : (toPoly n).natDegree = d :=
    natDegree_eq_of_le_of_coeff_ne_zero hle (by rw [hc]; exact one_ne_zero)
  exact ⟨hd, by rw [leadingCoeff, hd, hc]⟩

theorem G_natDegree : natDegree G = 32 := (natDegree_toPoly (by decide +kernel) (by decide +kernel)).1
theorem G_monic : Monic G := (natDegree_toPoly (n := gNat) (d := 32) (by decide +kernel) (by decide +kernel)).2
theorem P_natDegree : natDegree P = 31 := (natDegree_toPoly (by decide +kernel) (by decide +kernel)).1
theorem G_ne_zero : G ≠ 0 := G_monic.ne_zero
theorem P_ne_zero : P ≠ 0 := by intro h; have := P_natDegree; rw [h] at this; simp at this

theorem toPoly_three : toPoly 3 = X + 1 := by
  rw [show (3 : Nat) = 2 ^^^ 1 from rfl, toPoly_xor, toPoly_two, toPoly_one]

/-- **C4**, its premise: G = (x + 1)·P, so x + 1 divides G. -/
theorem G_eq : G = (X + 1) * P := by
  have h := toPoly_clmul 2 pNat 3 (by decide)
  rw [show clmul 2 pNat 3 = gNat by decide +kernel, toPoly_three] at h
  rw [h, mul_comm]

/-- A polynomial that leaves remainder 1 modulo x is not divisible by x. -/
theorem not_X_dvd_of_reduce {n k : Nat} (h : reduce 2 1 k n = 1) : ¬ X ∣ toPoly n := by
  intro hx
  have h1 := reduce_dvd 2 1 k n
  rw [h, toPoly_two, toPoly_one] at h1
  have h2 : X ∣ (1 : (ZMod 2)[X]) := by simpa using dvd_sub hx h1
  exact not_isUnit_X (isUnit_of_dvd_one h2)

theorem G_not_X_dvd : ¬ X ∣ G := not_X_dvd_of_reduce (k := 32) (by decide +kernel)
theorem P_not_X_dvd : ¬ X ∣ P := not_X_dvd_of_reduce (k := 31) (by decide +kernel)

theorem X_add_one_eq : (X + 1 : (ZMod 2)[X]) = X - C 1 := by
  rw [sub_eq_add_neg, ← C_neg, show (-1 : ZMod 2) = 1 from rfl, C_1]

theorem eval_one_X_add_one : (X + 1 : (ZMod 2)[X]).eval 1 = 0 := by simp; rfl

/-- P(1) = 1: P leaves remainder 1 modulo x + 1. -/
theorem P_eval_one : eval 1 P = 1 := by
  have h := reduce_dvd 3 1 31 pNat
  rw [show reduce 3 1 31 pNat = 1 by decide +kernel, toPoly_three, toPoly_one] at h
  have := eval_dvd (x := (1 : ZMod 2)) h
  rw [eval_one_X_add_one, zero_dvd_iff, eval_sub, eval_one, sub_eq_zero] at this
  exact this

/-! ## P divides x^(2^31) − x, by 31 squarings modulo P -/

/-- Squaring modulo P: a square has at most 62 bits; clear bits 61 to 31. -/
def sqMod (s : Nat) : Nat := reduce pNat 31 31 (clmul 32 s s)

/-- x^(2^k) modulo P, for k = 0 … 31, each the square of the one before.
They are written out so the kernel checks each squaring once. -/
def chainVals : List Nat :=
  [2, 4, 16, 256, 65536, 517762881, 984302966, 408362264, 1503875210, 1596191010, 305764898,
   1324787473, 621200174, 1758783527, 1416537776, 1180494764, 648569364, 1677625282, 994858823,
   1728245375, 624052128, 71704835, 852854005, 1562536869, 1702795249, 861371650, 860151998,
   2102628683, 1033187991, 155633823, 1123580069, 2]

def chain (k : Nat) : Nat := chainVals.getD k 0

theorem chain_step : ∀ k < 31, chain k < 2 ^ 32 ∧ sqMod (chain k) = chain (k + 1) := by decide +kernel

theorem chain_dvd : ∀ k ≤ 31, P ∣ toPoly (chain k) - X ^ 2 ^ k := by
  intro k
  induction k with
  | zero => intro _; simp [chain, chainVals, toPoly_two]
  | succ k ih =>
    intro hk
    obtain ⟨hs, he⟩ := chain_step k (by omega)
    have h1 := reduce_dvd pNat 31 31 (clmul 32 (chain k) (chain k))
    rw [toPoly_clmul 32 _ _ hs] at h1
    have h2 : P ∣ toPoly (chain k) * toPoly (chain k) - (X ^ 2 ^ k) * (X ^ 2 ^ k) := by
      have : toPoly (chain k) * toPoly (chain k) - (X ^ 2 ^ k) * (X ^ 2 ^ k) =
        (toPoly (chain k) - X ^ 2 ^ k) * (toPoly (chain k) + X ^ 2 ^ k) := by ring
      rw [this]; exact dvd_mul_of_dvd_left (ih (by omega)) _
    have h3 : toPoly (chain (k + 1)) - X ^ 2 ^ (k + 1) =
        (toPoly (chain k) * toPoly (chain k) - X ^ 2 ^ k * X ^ 2 ^ k) -
          (toPoly (chain k) * toPoly (chain k) - toPoly (reduce pNat 31 31 (clmul 32 (chain k) (chain k)))) := by
      rw [← he, sqMod, pow_succ, pow_mul, _root_.sq]; ring
    rw [h3]
    exact dvd_sub h2 h1

theorem P_dvd_X_pow : P ∣ X ^ 2 ^ 31 - X := by
  have := chain_dvd 31 le_rfl
  rw [show chain 31 = 2 by decide, toPoly_two] at this
  rw [← dvd_neg, neg_sub]; exact this

/-! ## P is irreducible -/

theorem coprime_X {f : (ZMod 2)[X]} (h : ¬ X ∣ f) : IsCoprime f X :=
  (irreducible_X.coprime_iff_not_dvd.2 h).symm

theorem P_coprime_X_sub : IsCoprime P (X - C 1) :=
  ((irreducible_of_degree_eq_one (degree_X_sub_C 1)).coprime_iff_not_dvd.2
    (by rw [dvd_iff_isRoot, IsRoot, P_eval_one]; exact one_ne_zero)).symm

/-- P is irreducible, by Rabin's test: P divides x^(2^31) − x, and the
only proper divisor of 31 is 1, where P is coprime to x^2 − x = x(x − 1)
since neither 0 nor 1 is a root. -/
theorem P_irreducible : Irreducible P := by
  have hd : 0 < natDegree P := by rw [P_natDegree]; norm_num
  have h1 : P ∣ X ^ Nat.card (ZMod 2) ^ natDegree P - X := by
    rw [Nat.card_zmod, P_natDegree]; exact P_dvd_X_pow
  have h2 : ∀ m, m ∣ natDegree P → m ≠ natDegree P → IsCoprime P (X ^ Nat.card (ZMod 2) ^ m - X) := by
    intro m hm hne
    rw [P_natDegree] at hm hne
    have : m = 1 := by
      rcases (Nat.dvd_prime (by norm_num : Nat.Prime 31)).1 hm with h | h
      · exact h
      · exact absurd h hne
    subst this
    have : (X ^ Nat.card (ZMod 2) ^ 1 - X : (ZMod 2)[X]) = X * (X - C 1) := by
      rw [Nat.card_zmod, C_1]; ring
    rw [this]
    exact (coprime_X P_not_X_dvd).mul_right P_coprime_X_sub
  exact (irreducible_iff_dvd_X_pow_card_pow_sub_X_and_isCoprime hd).2 ⟨h1, h2⟩

/-! ## What G detects -/

theorem G_coprime_X : IsCoprime G X := coprime_X G_not_X_dvd

theorem G_not_unit : ¬ IsUnit G := fun h => by
  have := natDegree_eq_zero_of_isUnit h; rw [G_natDegree] at this; simp at this

theorem P_dvd_G : P ∣ G := Dvd.intro_left _ G_eq.symm

/-- **C3**. Every single-bit error is detected. -/
theorem single_bit (i : Nat) : ¬ G ∣ X ^ i := fun h =>
  G_not_unit ((G_coprime_X.pow_right (n := i)).isUnit_of_dvd' dvd_rfl h)

theorem eval_one_eq_card (p : (ZMod 2)[X]) : p.eval 1 = (p.support.card : ZMod 2) := by
  rw [eval_eq_sum, sum_def, Finset.card_eq_sum_ones, Nat.cast_sum]
  apply Finset.sum_congr rfl
  intro n hn
  have := mem_support_iff.1 hn
  simp only [one_pow, mul_one, Nat.cast_one]
  revert this
  generalize p.coeff n = a
  intro h
  fin_cases a
  · exact absurd rfl h
  · rfl

/-- **C4**. Every error that flips an odd number of bits is detected: x + 1
divides G but not such an error, which is 1 at x = 1. -/
theorem odd_weight (W : (ZMod 2)[X]) (h : Odd W.support.card) : ¬ G ∣ W := fun hd => by
  have h1 : (X + 1) ∣ W := dvd_trans (Dvd.intro P G_eq.symm) hd
  rw [X_add_one_eq, dvd_iff_isRoot, IsRoot, eval_one_eq_card, ZMod.natCast_eq_zero_iff_even] at h1
  exact Nat.not_even_iff_odd.2 h h1

/-- **C5**. Every burst error of length at most 32 is detected: it is x^i
times a nonzero polynomial of degree below 32, and x does not divide G. -/
theorem burst (i : Nat) (B : (ZMod 2)[X]) (hB : B ≠ 0) (hd : B.natDegree < 32) : ¬ G ∣ X ^ i * B :=
  fun h => by
    have := natDegree_le_of_dvd ((G_coprime_X.pow_right (n := i)).dvd_of_dvd_mul_left h) hB
    rw [G_natDegree] at this; omega

set_option maxRecDepth 100000 in
theorem prime_order : Nat.Prime (2 ^ 31 - 1) := by norm_num

/-- **C6**. Every two-bit error with spacing `j` below 2^31 − 1 is
detected: modulo the irreducible P, x has order 2^31 − 1 (a prime), so P
does not divide x^j + 1. -/
theorem two_bit (i j : Nat) (hj : 0 < j) (hj' : j < 2 ^ 31 - 1) : ¬ G ∣ X ^ i * (X ^ j + 1) := by
  intro h
  have hP : P ∣ X ^ j - 1 := by
    rw [CharTwo.sub_eq_add]
    exact ((coprime_X P_not_X_dvd).pow_right (n := i)).dvd_of_dvd_mul_left (dvd_trans P_dvd_G h)
  have : Fact (Irreducible P) := ⟨P_irreducible⟩
  have hdeg : ∀ q : (ZMod 2)[X], q ≠ 0 → q.natDegree ≤ 1 → ¬ P ∣ q := fun q hq hq1 hd => by
    have := natDegree_le_of_dvd hd hq; rw [P_natDegree] at this; omega
  set α := AdjoinRoot.root P
  have e1 : α ^ j = 1 := by
    have := AdjoinRoot.mk_eq_zero.2 hP
    simpa [map_sub, map_pow, AdjoinRoot.mk_X, sub_eq_zero] using this
  have hα : α ≠ 0 := fun h0 => hdeg X X_ne_zero (by simp) (AdjoinRoot.mk_eq_zero.1 (by rw [AdjoinRoot.mk_X]; exact h0))
  have e2 : α ^ (2 ^ 31 - 1) = 1 := by
    have := AdjoinRoot.mk_eq_zero.2 P_dvd_X_pow
    simp only [map_sub, map_pow, AdjoinRoot.mk_X, sub_eq_zero] at this
    rw [show 2 ^ 31 = (2 ^ 31 - 1) + 1 by norm_num, pow_succ] at this
    exact mul_left_cancel₀ hα (by rw [mul_one, mul_comm]; exact this)
  rcases (Nat.dvd_prime prime_order).1 (orderOf_dvd_of_pow_eq_one e2) with ho | ho
  · rw [orderOf_eq_one_iff] at ho
    apply hdeg (X - C 1) (X_sub_C_ne_zero 1) (by rw [natDegree_X_sub_C])
    have : AdjoinRoot.mk P X = AdjoinRoot.mk P 1 := by rw [AdjoinRoot.mk_X, map_one]; exact ho
    rw [C_1]; exact AdjoinRoot.mk_eq_mk.1 this
  · have := Nat.le_of_dvd hj (ho ▸ orderOf_dvd_of_pow_eq_one e1); omega

/-- Hamming distance 4: every nonzero error of at most three bits, all
within 2^31 − 1 bits, is detected (C3, C4 and C6). -/
theorem weight_le_three (W : (ZMod 2)[X]) (hW : W ≠ 0) (hw : W.support.card ≤ 3)
    (hd : W.natDegree < 2 ^ 31 - 1) : ¬ G ∣ W := by
  have h0 : W.support.card ≠ 0 := by rw [Ne, Finset.card_eq_zero, support_eq_empty]; exact hW
  have one : ∀ x : ZMod 2, x ≠ 0 → x = 1 := by
    intro x hx; fin_cases x
    · exact absurd rfl hx
    · rfl
  obtain h | h | h : W.support.card = 1 ∨ W.support.card = 2 ∨ W.support.card = 3 := by omega
  · obtain ⟨k, x, hx, rfl⟩ := card_support_eq_one.1 h
    rw [one x hx, C_1, one_mul]; exact single_bit k
  · obtain ⟨k, m, hkm, x, y, hx, hy, rfl⟩ := card_support_eq_two.1 h
    rw [one x hx, one y hy, C_1, one_mul, one_mul] at hd ⊢
    have hm : m ≤ (X ^ k + X ^ m : (ZMod 2)[X]).natDegree := by
      apply le_natDegree_of_ne_zero
      simp [coeff_X_pow, hkm.ne']
    have e : (X ^ k + X ^ m : (ZMod 2)[X]) = X ^ k * (X ^ (m - k) + 1) := by
      rw [mul_add, ← pow_add, Nat.add_sub_cancel' hkm.le, mul_one, add_comm]
    rw [e]; exact two_bit k (m - k) (by omega) (by omega)
  · exact odd_weight W (by rw [h]; decide)

end RinWire.Crc32c

end
