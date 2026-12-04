module

public import Mathlib.Algebra.Polynomial.Div
public import Mathlib.Algebra.Polynomial.Degree.Operations
public import Mathlib.Data.ZMod.Basic
public import Mathlib.Data.Nat.Bitwise

/-!
# GF(2)[X] as bitmasks

`toPoly n` is the polynomial over `ZMod 2` whose coefficient of `X^i` is
bit `i` of `n`. XOR is addition, shifting is multiplying by a power of
`X`, and `clmul` (carry-less multiplication) is multiplication. `reduce`
subtracts shifted copies of a polynomial, so it keeps a value's class
modulo that polynomial. These run in the kernel, so facts about specific
polynomials are decided by computation, then carried over to Mathlib's
polynomials by these lemmas.
-/

@[expose] public section

open Polynomial

namespace RinWire.Gf2

/-- The polynomial whose coefficients are the bits of `n`. Bit `i` of `n`
is zero for `i ≥ n`, so the sum over `range n` has every bit. It is
irreducible: unfolding it for a large `n` would sum billions of terms. -/
@[irreducible] noncomputable def toPoly (n : Nat) : (ZMod 2)[X] :=
  ∑ i ∈ Finset.range n, if n.testBit i then X ^ i else 0

/-- `1` or `0`, as a coefficient. -/
def bit (b : Bool) : ZMod 2 := if b then 1 else 0

theorem bit_xor (a b : Bool) : bit (a ^^ b) = bit a + bit b := by
  cases a <;> cases b <;> decide

theorem coeff_toPoly (n i : Nat) : (toPoly n).coeff i = bit (n.testBit i) := by
  unfold toPoly
  simp only [finsetSum_coeff]
  by_cases hi : i < n
  · rw [Finset.sum_eq_single i]
    · by_cases h : n.testBit i <;> simp [h, bit]
    · intro j _ hj; by_cases h : n.testBit j <;> simp [h, coeff_X_pow, hj.symm]
    · intro h; simp at h; omega
  · have : n.testBit i = false := Nat.testBit_eq_false_of_lt (lt_of_lt_of_le Nat.lt_two_pow_self
      (Nat.pow_le_pow_right (by omega) (by omega)))
    rw [this, Finset.sum_eq_zero]
    · rfl
    · intro j hj
      simp at hj
      by_cases h : n.testBit j
      · simp [h, coeff_X_pow]; omega
      · simp [h]

theorem toPoly_inj {a b : Nat} (h : toPoly a = toPoly b) : a = b := by
  apply Nat.eq_of_testBit_eq
  intro i
  have := congrArg (·.coeff i) h
  simp only [coeff_toPoly] at this
  cases ha : a.testBit i <;> cases hb : b.testBit i <;> simp_all [bit]

theorem toPoly_xor (a b : Nat) : toPoly (a ^^^ b) = toPoly a + toPoly b := by
  ext i; simp [coeff_toPoly, Nat.testBit_xor, bit_xor]

theorem toPoly_shiftLeft (a k : Nat) : toPoly (a <<< k) = X ^ k * toPoly a := by
  ext i
  rw [coeff_toPoly, coeff_X_pow_mul', Nat.testBit_shiftLeft]
  by_cases h : k ≤ i <;> simp [h, coeff_toPoly, bit]

theorem toPoly_zero : toPoly 0 = 0 := by ext i; simp [coeff_toPoly, bit]

theorem toPoly_one : toPoly 1 = 1 := by
  ext i; rw [coeff_toPoly, coeff_one]; cases i <;> simp [bit, Nat.testBit_succ]

theorem toPoly_two : toPoly 2 = X := by
  show toPoly (1 <<< 1) = X
  rw [toPoly_shiftLeft, toPoly_one]; simp

/-- A number is its low bit plus twice the rest. -/
theorem toPoly_halve (b : Nat) : toPoly b = toPoly (b % 2) + X * toPoly (b / 2) := by
  ext i
  rw [coeff_add, coeff_toPoly, coeff_toPoly]
  cases i with
  | zero => simp [coeff_toPoly, Nat.testBit_zero, bit]
  | succ i =>
    rw [coeff_X_mul, coeff_toPoly, Nat.testBit_succ]
    have : (b % 2).testBit (i + 1) = false := Nat.testBit_eq_false_of_lt
      (lt_of_lt_of_le (Nat.mod_lt _ (by omega)) (Nat.le_self_pow (by omega) 2 |>.trans' (by simp)))
    simp [this, bit]

/-- Carry-less multiplication of `a` by the low `k` bits of `b`. -/
def clmul : Nat → Nat → Nat → Nat
  | 0, _, _ => 0
  | k + 1, a, b => (if b % 2 = 1 then a else 0) ^^^ clmul k (a <<< 1) (b / 2)

theorem toPoly_clmul (k : Nat) : ∀ a b, b < 2 ^ k → toPoly (clmul k a b) = toPoly a * toPoly b := by
  induction k with
  | zero => intro a b h; simp at h; subst h; simp [clmul, toPoly_zero]
  | succ k ih =>
    intro a b h
    rw [clmul, toPoly_xor, ih _ _ (by rw [pow_succ] at h; omega), toPoly_shiftLeft, toPoly_halve b]
    rcases Nat.mod_two_eq_zero_or_one b with hb | hb <;> simp [hb, toPoly_zero, toPoly_one] <;> ring

/-- Adds to `a`, for each set bit from `d + i − 1` down to `d`, `p` shifted so
that its bit `d` lands there. When `d` is `p`'s highest set bit, this
clears those bits, as the CRC proofs use it; otherwise it may not
(`reduce 1 1 1 2 = 3`). `reduce_dvd` holds either way. -/
def reduce (p d : Nat) : Nat → Nat → Nat
  | 0, a => a
  | i + 1, a => reduce p d i (if a.testBit (d + i) then a ^^^ (p <<< i) else a)

theorem reduce_dvd (p d : Nat) : ∀ i a, toPoly p ∣ toPoly a - toPoly (reduce p d i a) := by
  intro i
  induction i with
  | zero => intro a; simp [reduce]
  | succ i ih =>
    intro a
    rw [reduce]
    by_cases hb : a.testBit (d + i)
    · have h := ih (a ^^^ (p <<< i))
      simp only [hb, ite_true]
      rw [toPoly_xor, toPoly_shiftLeft] at h
      have : toPoly a - toPoly (reduce p d i (a ^^^ p <<< i)) =
          (toPoly a + X ^ i * toPoly p - toPoly (reduce p d i (a ^^^ p <<< i))) - X ^ i * toPoly p := by ring
      rw [this]; exact dvd_sub h (dvd_mul_left _ _)
    · simp only [hb]; exact ih a

end RinWire.Gf2

end
