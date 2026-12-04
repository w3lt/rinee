import RinWire.Proofs.Monad

/-!
# LEB128: `readNat` reads exactly `encNat`'s bytes
-/

namespace RinWire

theorem encNat_small {m : Nat} (h : m < 128) : encNat m = [m.toUInt8] := by
  rw [encNat]; simp [h]

theorem encNat_big {m : Nat} (h : 128 ≤ m) :
    encNat m = (m % 128 + 128).toUInt8 :: encNat (m / 128) := by
  rw [encNat]; simp [show ¬ m < 128 by omega]

theorem natLoop_sound (k : Nat) : ∀ (shift acc : Nat) (c : Ctx) (s s' : St) (n : Nat),
    natLoop k shift acc c s = .ok n s' →
    ∃ m, n = acc + m * 2 ^ shift ∧ s.rest = encNat m ++ s'.rest ∧ (0 < shift → 0 < m) ∧
      m < 2 ^ (7 * k + 1) ∧ s' = { s with rest := s'.rest } := by
  induction k with
  | zero =>
    intro shift acc c s s' n h
    obtain ⟨rest, nodes, alloc, bn, ba⟩ := s
    cases rest with
    | nil => rw [natLoop] at h; simp [byte] at h
    | cons b r =>
      have hb : b.toNat < 256 := UInt8.toNat_lt_size b
      rw [natLoop] at h
      simp only [bind_apply, byte] at h
      by_cases h128 : b.toNat < 128
      · simp only [h128, ↓reduceIte] at h
        by_cases hmin : 0 < shift ∧ b.toNat % 128 = 0
        · simp [hmin] at h
        · by_cases hov : 1 < b.toNat % 128
          · simp [hmin, hov] at h
          · simp only [hmin, hov, ↓reduceIte, and_false, pure_apply, Res.ok.injEq] at h
            obtain ⟨rfl, rfl⟩ := h
            refine ⟨b.toNat, ?_, ?_, ?_, ?_, rfl⟩
            · rw [Nat.mod_eq_of_lt h128]
            · simp [encNat_small h128, UInt8.ofNat_toNat]
            · omega
            · omega
      · simp [h128] at h
  | succ k ih =>
    intro shift acc c s s' n h
    obtain ⟨rest, nodes, alloc, bn, ba⟩ := s
    cases rest with
    | nil => rw [natLoop] at h; simp [byte] at h
    | cons b r =>
      have hb : b.toNat < 256 := UInt8.toNat_lt_size b
      rw [natLoop] at h
      simp only [bind_apply, byte] at h
      by_cases h128 : b.toNat < 128
      · simp only [h128, ↓reduceIte] at h
        by_cases hmin : 0 < shift ∧ b.toNat % 128 = 0
        · simp [hmin] at h
        · simp only [hmin, ↓reduceIte, Nat.add_one_ne_zero, false_and, pure_apply, Res.ok.injEq] at h
          obtain ⟨rfl, rfl⟩ := h
          refine ⟨b.toNat, ?_, ?_, ?_, ?_, rfl⟩
          · rw [Nat.mod_eq_of_lt h128]
          · simp [encNat_small h128, UInt8.ofNat_toNat]
          · omega
          · have : (2 : Nat) ^ 7 ≤ 2 ^ (7 * (k + 1) + 1) := Nat.pow_le_pow_right (by omega) (by omega)
            omega
      · simp only [h128, ↓reduceIte] at h
        obtain ⟨m, hn, hrest, hpos, hlt, hs⟩ := ih _ _ c _ s' n h
        have hm : 0 < m := hpos (by omega)
        refine ⟨b.toNat % 128 + 128 * m, ?_, ?_, ?_, ?_, ?_⟩
        · rw [hn, Nat.pow_add]; grind
        · have h1 : (b.toNat % 128 + 128 * m) / 128 = m := by omega
          have h2 : ((b.toNat % 128 + 128 * m) % 128 + 128).toUInt8 = b := by
            apply UInt8.toNat_inj.mp; rw [toNat_toUInt8]; omega
          simp only at hrest
          rw [encNat_big (by omega), h1, h2, hrest]; rfl
        · omega
        · rw [show 7 * (k + 1) + 1 = (7 * k + 1) + 7 by omega, Nat.pow_add]; omega
        · rw [hs]

theorem natLoop_enc (k : Nat) : ∀ (shift acc m : Nat) (c : Ctx) (s : St) (r : Bytes),
    (0 < shift → 0 < m) → m < 2 ^ (7 * k + 1) → s.rest = encNat m ++ r →
    natLoop k shift acc c s = .ok (acc + m * 2 ^ shift) { s with rest := r } := by
  induction k with
  | zero =>
    intro shift acc m c s r hpos hlt hs
    have hm : m < 128 := by simp at hlt; omega
    obtain ⟨rest, nodes, alloc, bn, ba⟩ := s
    simp only at hs
    rw [encNat_small hm] at hs
    subst hs
    have hb : (m.toUInt8).toNat = m := by rw [toNat_toUInt8]; omega
    rw [natLoop]
    simp only [bind_apply, byte, List.cons_append, hb, hm, ↓reduceIte, Nat.mod_eq_of_lt hm]
    simp at hlt
    repeat' split
    all_goals first | rfl | (exfalso; omega)
  | succ k ih =>
    intro shift acc m c s r hpos hlt hs
    obtain ⟨rest, nodes, alloc, bn, ba⟩ := s
    simp only at hs
    by_cases hm : m < 128
    · rw [encNat_small hm] at hs
      subst hs
      have hb : (m.toUInt8).toNat = m := by rw [toNat_toUInt8]; omega
      rw [natLoop]
      simp only [bind_apply, byte, List.cons_append, hb, hm, ↓reduceIte, Nat.mod_eq_of_lt hm]
      repeat' split
      all_goals first | rfl | (exfalso; omega)
    · rw [encNat_big (by omega)] at hs
      subst hs
      have hb : ((m % 128 + 128).toUInt8).toNat = m % 128 + 128 := by rw [toNat_toUInt8]; omega
      rw [natLoop]
      simp only [bind_apply, byte, List.cons_append, hb, show ¬ (m % 128 + 128 < 128) by omega,
        ↓reduceIte, show (m % 128 + 128) % 128 = m % 128 by omega]
      have hlt' : m / 128 < 2 ^ (7 * k + 1) := by
        rw [show 7 * (k + 1) + 1 = (7 * k + 1) + 7 by omega, Nat.pow_add] at hlt; omega
      rw [ih (shift + 7) _ (m / 128) c _ r (fun _ => by omega) hlt' rfl]
      congr 1
      rw [Nat.pow_add]
      have : m = m % 128 + 128 * (m / 128) := by omega
      conv => rhs; rw [this]
      grind

/-- `readNat` reads a `nat`'s encoding, and nothing but it. -/
theorem readNat_sound {c : Ctx} {s s' : St} {n : Nat} (h : readNat c s = .ok n s') :
    s.rest = encNat n ++ s'.rest ∧ n ≤ natLimit ∧ s' = { s with rest := s'.rest } := by
  obtain ⟨m, hn, hr, -, hlt, hs⟩ := natLoop_sound 9 0 0 c s s' n h
  simp at hn; subst hn
  exact ⟨hr, by simp [natLimit]; omega, hs⟩

/-- `readNat` reads the encoding of any `nat` below 2^64. -/
theorem readNat_enc {c : Ctx} {s : St} {n : Nat} {r : Bytes} (hn : n ≤ natLimit)
    (hs : s.rest = encNat n ++ r) : readNat c s = .ok n { s with rest := r } := by
  have h := natLoop_enc 9 0 0 n c s r (by omega) (by simp [natLimit] at hn; omega) hs
  simp at h
  exact h

end RinWire
