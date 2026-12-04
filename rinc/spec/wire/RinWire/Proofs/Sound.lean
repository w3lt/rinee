import RinWire.Proofs.Leb

/-!
# T2: value soundness

Whatever `decodeValue` accepts is the encoding of a value that conforms
to its type, followed by the bytes it leaves; and it charges exactly that
value's usage.
-/

namespace RinWire

/-- What a successful decoding step of value `v` guarantees: it read
`v`'s encoding, `v` passes `ok`, and it charged `g v`. -/
def Read (s s' : St) (v : Val) (ok : Bool) (g : Nat × Nat) : Prop :=
  s.rest = enc v ++ s'.rest ∧ ok = true ∧ s'.nodes = s.nodes + g.1 ∧ s'.alloc = s.alloc + g.2

theorem many_sound (f : M Val) (c : Ctx) (ok : Val → Bool) (g : Val → Nat × Nat)
    (hf : ∀ s s' v, f c s = .ok v s' → Read s s' v (ok v) (g v)) :
    ∀ n s s' vs, many f n c s = .ok vs s' →
      s.rest = encList vs ++ s'.rest ∧ vs.length = n ∧ vs.all ok = true ∧
        s'.nodes = s.nodes + (sumUsage g vs).1 ∧ s'.alloc = s.alloc + (sumUsage g vs).2 := by
  intro n
  induction n with
  | zero =>
    intro s s' vs h
    simp only [many, pure_eq_ok] at h
    obtain ⟨rfl, rfl⟩ := h
    simp [encList, sumUsage]
  | succ n ih =>
    intro s s' vs h
    simp only [many, bind_eq_ok, pure_eq_ok] at h
    obtain ⟨v, s1, h1, vs', s2, h2, rfl, rfl⟩ := h
    obtain ⟨r1, o1, n1, a1⟩ := hf _ _ _ h1
    obtain ⟨r2, l2, o2, n2, a2⟩ := ih _ _ _ h2
    refine ⟨by simp [encList, r1, r2], by simp [l2], by simp [o1, o2], ?_, ?_⟩ <;>
      simp [sumUsage, add2] <;> omega

theorem decodeList_sound (f : Ty → M Val) (c : Ctx) (ok : Ty → Val → Bool) (g : Ty → Val → Nat × Nat)
    (hf : ∀ t s s' v, f t c s = .ok v s' → Read s s' v (ok t v) (g t v)) :
    ∀ ts s s' vs, decodeList f ts c s = .ok vs s' →
      s.rest = encList vs ++ s'.rest ∧ allTwo ok ts vs = true ∧
        s'.nodes = s.nodes + (sumUsage2 g ts vs).1 ∧ s'.alloc = s.alloc + (sumUsage2 g ts vs).2 := by
  intro ts
  induction ts with
  | nil =>
    intro s s' vs h
    simp only [decodeList, pure_eq_ok] at h
    obtain ⟨rfl, rfl⟩ := h
    simp [encList, sumUsage2, allTwo]
  | cons t ts ih =>
    intro s s' vs h
    simp only [decodeList, bind_eq_ok, pure_eq_ok] at h
    obtain ⟨v, s1, h1, vs', s2, h2, rfl, rfl⟩ := h
    obtain ⟨r1, o1, n1, a1⟩ := hf _ _ _ _ h1
    obtain ⟨r2, o2, n2, a2⟩ := ih _ _ _ h2
    refine ⟨by simp [encList, r1, r2], by simp [allTwo, o1, o2], ?_, ?_⟩ <;>
      simp [sumUsage2, add2] <;> omega

/-- A step that reads one byte. -/
theorem read_byte {c : Ctx} {s s' : St} {b : UInt8} (h : byte c s = .ok b s') :
    s.rest = [b] ++ s'.rest ∧ s'.nodes = s.nodes ∧ s'.alloc = s.alloc := by
  rw [byte_eq_ok] at h
  obtain ⟨h1, h2⟩ := h
  rw [h2]; exact ⟨by simpa using h1, rfl, rfl⟩

/-- A step that reads one `nat`. -/
theorem read_nat {c : Ctx} {s s' : St} {n : Nat} (h : readNat c s = .ok n s') :
    s.rest = encNat n ++ s'.rest ∧ n ≤ natLimit ∧ s'.nodes = s.nodes ∧ s'.alloc = s.alloc := by
  obtain ⟨h1, h2, h3⟩ := readNat_sound h
  rw [h3]; exact ⟨h1, h2, rfl, rfl⟩

theorem decodeValue_sound (d : Nat) : ∀ (t : Ty) (c : Ctx) (s s' : St) (v : Val),
    decodeValue d t c s = .ok v s' → Read s s' v (conforms c d t v) (usage c d t v) := by
  induction d with
  | zero => intro t c s s' v h; simp [decodeValue] at h
  | succ d ih =>
    intro t c s s' v h
    simp only [decodeValue, bind_eq_ok] at h
    obtain ⟨_, s1, h1, v0, s2, h2, _, s3, h3, h4⟩ := h
    rw [chargeNodes_eq_ok] at h1
    rw [build_eq_ok] at h3
    rw [pure_eq_ok] at h4
    obtain ⟨rfl, rfl⟩ := h4
    obtain ⟨-, rfl⟩ := h1
    subst h3
    suffices hb : Read { s with nodes := s.nodes + 1 } s2 v0 (conformsStep c (conforms c d) t v0)
        (usageStep c (usage c d) t v0) by
      obtain ⟨r, o, n, a⟩ := hb
      refine ⟨r, o, ?_, ?_⟩ <;> simp only [usage, add2] at n a ⊢ <;> omega
    generalize { s with nodes := s.nodes + 1 } = s1 at h2 ⊢
    cases t with
    | nat max =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false] at h2
      obtain ⟨n, sa, hn, hle, rfl, rfl⟩ := h2
      obtain ⟨r, lim, nn, aa⟩ := read_nat hn
      exact ⟨r, by simp [conformsStep, hle, lim], by simp [usageStep, nn], by simp [usageStep, aa]⟩
    | bool =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false] at h2
      obtain ⟨b, sa, hb, h2⟩ := h2
      obtain ⟨r, nn, aa⟩ := read_byte hb
      rcases h2 with ⟨rfl, rfl, rfl⟩ | ⟨-, rfl, rfl, rfl⟩ <;>
        exact ⟨by simpa [enc] using r, by simp [conformsStep], by simp [usageStep, nn], by simp [usageStep, aa]⟩
    | char =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false] at h2
      obtain ⟨n, sa, hn, hsc, rfl, rfl⟩ := h2
      obtain ⟨r, -, nn, aa⟩ := read_nat hn
      exact ⟨r, by simp [conformsStep, hsc], by simp [usageStep, nn], by simp [usageStep, aa]⟩
    | bits32 =>
      simp only [decodeStep, bind_eq_ok, pure_eq_ok] at h2
      obtain ⟨b0, sa, h0, b1, sb, h1, b2, sc, hb2, b3, sd, hb3, rfl, rfl⟩ := h2
      obtain ⟨r0, n0, a0⟩ := read_byte h0
      obtain ⟨r1, n1, a1⟩ := read_byte h1
      obtain ⟨r2, n2, a2⟩ := read_byte hb2
      obtain ⟨r3, n3, a3⟩ := read_byte hb3
      have l0 : b0.toNat < 256 := UInt8.toNat_lt_size b0
      have l1 : b1.toNat < 256 := UInt8.toNat_lt_size b1
      have l2 : b2.toNat < 256 := UInt8.toNat_lt_size b2
      have l3 : b3.toNat < 256 := UInt8.toNat_lt_size b3
      refine ⟨?_, by simp [conformsStep]; omega, by simp [usageStep]; omega, by simp [usageStep]; omega⟩
      rw [r0, r1, r2, r3]
      simp only [enc, encU32, List.cons_append, List.nil_append, List.cons.injEq]
      refine ⟨?_, ?_, ?_, ?_, ?_⟩
      all_goals first | trivial | (apply UInt8.toNat_inj.mp; rw [toNat_toUInt8]; omega)
    | str =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false, build_eq_ok,
        chargeAlloc_eq_ok, take_eq_ok] at h2
      obtain ⟨n, sa, hn, _, sb, ⟨-, rfl⟩, bs, sc, ⟨hlen, rfl, rfl⟩, hv, _, sd, rfl, rfl, rfl⟩ := h2
      simp only at hlen
      obtain ⟨r, lim, nn, aa⟩ := read_nat hn
      refine ⟨?_, ?_, ?_, ?_⟩
      · simp only [enc]
        have : (sa.rest.take n).length = n := by simp; omega
        rw [r, this, List.append_assoc, List.take_append_drop]
      · simp [conformsStep, hv]; omega
      · simp [usageStep, nn]
      · simp [usageStep, aa]; omega
    | span =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false] at h2
      obtain ⟨a, sa, ha, b, sb, hb, c', sc, hc, hv, rfl, rfl⟩ := h2
      obtain ⟨rfl, rfl⟩ : c = c' ∧ sb = sc := by simpa [ctx] using hc
      obtain ⟨r1, -, n1, a1⟩ := read_nat ha
      obtain ⟨r2, lim, n2, a2⟩ := read_nat hb
      exact ⟨by simp [enc, r1, r2], by simp [conformsStep, hv, lim], by simp [usageStep]; omega,
        by simp [usageStep]; omega⟩
    | symbol i =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false] at h2
      obtain ⟨k, sa, hk, c', sb, hc, hv, rfl, rfl⟩ := h2
      obtain ⟨rfl, rfl⟩ : c = c' ∧ sa = sb := by simpa [ctx] using hc
      obtain ⟨r, lim, nn, aa⟩ := read_nat hk
      exact ⟨r, by simp [conformsStep, hv, lim], by simp [usageStep, nn], by simp [usageStep, aa]⟩
    | seq u =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, false_or,
        chargeNodes_eq_ok, chargeAlloc_eq_ok, build_eq_ok, left_apply, ctx_apply, Res.ok.injEq] at h2
      obtain ⟨n, sa, hn, _, _, ⟨rfl, rfl⟩, -, _, _, ⟨rfl, rfl⟩, _, sb, ⟨-, rfl⟩, _, sc, ⟨-, rfl⟩, _, sd, rfl,
        vs, se, hvs, rfl, rfl⟩ := h2
      obtain ⟨r, lim, nn, aa⟩ := read_nat hn
      obtain ⟨r2, hlen, hall, n2, a2⟩ := many_sound (decodeValue d u) c (conforms c d u) (usage c d u)
        (fun s s' v h => ih u c s s' v h) n _ _ vs hvs
      subst hlen
      simp only at r2 n2 a2
      refine ⟨by simp [enc, r, r2], by simp [conformsStep, hall, lim], ?_, ?_⟩ <;>
        simp [usageStep, add2] at n2 a2 ⊢ <;> omega
    | opt u =>
      simp only [decodeStep, bind_eq_ok, ite_eq_ok, pure_eq_ok, fail_ne_ok, and_false, or_false] at h2
      obtain ⟨b, sa, hb, h2⟩ := h2
      obtain ⟨r, nn, aa⟩ := read_byte hb
      rcases h2 with ⟨rfl, rfl, rfl⟩ | ⟨-, rfl, v, sb, hv, rfl, rfl⟩
      · exact ⟨by simpa [enc] using r, by simp [conformsStep], by simp [usageStep, nn], by simp [usageStep, aa]⟩
      · obtain ⟨r2, o2, n2, a2⟩ := ih u c _ _ _ hv
        refine ⟨by simp [enc, r, r2], by simp [conformsStep, o2], ?_, ?_⟩ <;> simp [usageStep] <;> omega
    | box u =>
      simp only [decodeStep, bind_eq_ok, pure_eq_ok, chargeAlloc_eq_ok, build_eq_ok, ctx_apply,
        Res.ok.injEq] at h2
      obtain ⟨_, _, ⟨rfl, rfl⟩, _, sa, ⟨-, rfl⟩, v, sb, hv, _, sc, rfl, rfl, rfl⟩ := h2
      obtain ⟨r2, o2, n2, a2⟩ := ih u c _ _ _ hv
      refine ⟨by simpa using r2, by simp [conformsStep, o2], ?_, ?_⟩ <;>
        simp [usageStep, add2] at n2 a2 ⊢ <;> omega
    | prod us =>
      simp only [decodeStep, bind_eq_ok, pure_eq_ok] at h2
      obtain ⟨vs, sa, hvs, rfl, rfl⟩ := h2
      obtain ⟨r, o, n2, a2⟩ := decodeList_sound (decodeValue d) c (conforms c d) (usage c d)
        (fun t s s' v h => ih t c s s' v h) us _ _ vs hvs
      exact ⟨by simpa [enc] using r, by simpa [conformsStep] using o, by simpa [usageStep] using n2,
        by simpa [usageStep] using a2⟩
    | sum us =>
      simp only [decodeStep, bind_eq_ok] at h2
      obtain ⟨tag, sa, htag, h2⟩ := h2
      obtain ⟨r, lim, nn, aa⟩ := read_nat htag
      cases hu : us[tag]? with
      | none => simp [hu] at h2
      | some u =>
        simp only [hu, bind_eq_ok, pure_eq_ok] at h2
        obtain ⟨v, sb, hv, rfl, rfl⟩ := h2
        obtain ⟨r2, o2, n2, a2⟩ := ih u c _ _ _ hv
        refine ⟨by simp [enc, r, r2], by simp [conformsStep, hu, o2, lim], ?_, ?_⟩ <;>
          simp [usageStep, hu] <;> omega
    | ref i =>
      simp only [decodeStep, bind_eq_ok, ctx_apply, Res.ok.injEq] at h2
      obtain ⟨_, _, ⟨rfl, rfl⟩, h2⟩ := h2
      cases hu : c.schema.type? i with
      | none => simp [hu] at h2
      | some u =>
        simp only [hu] at h2
        obtain ⟨r2, o2, n2, a2⟩ := ih u c _ _ _ h2
        exact ⟨r2, by simp [conformsStep, hu, o2], by simp [usageStep, hu, n2],
          by simp [usageStep, hu, a2]⟩

end RinWire
