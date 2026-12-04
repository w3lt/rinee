import RinWire.Proofs.Sound

/-!
# T1: value round trip

A value that conforms to its type, and whose usage fits the budgets left,
is decoded from its encoding, whatever follows it, charging exactly its
usage.
-/

namespace RinWire

variable {α : Type}

theorem encNat_length_pos (n : Nat) : 1 ≤ (encNat n).length := by
  rw [encNat]; split <;> simp

theorem minSize_le (c : Ctx) (d : Nat) : ∀ (t : Ty) (v : Val),
    conforms c d t v = true → minSize t ≤ (enc v).length := by
  induction d with
  | zero => intro t v h; simp [conforms] at h
  | succ d ih =>
    intro t v h
    have list : ∀ (us : List Ty) (vs : List Val), allTwo (conforms c d) us vs = true →
        minSizeList us ≤ (encList vs).length := by
      intro us
      induction us with
      | nil => intro vs _; simp [minSizeList]
      | cons u us ihl =>
        intro vs h
        cases vs with
        | nil => simp [allTwo] at h
        | cons v vs =>
          simp only [allTwo, Bool.and_eq_true] at h
          have := ih u v h.1
          have := ihl vs h.2
          simp [minSizeList, encList]; omega
    have p := encNat_length_pos
    cases t with
    | box u => exact ih u v (by simpa [conforms, conformsStep] using h)
    | ref i =>
      simp only [conforms, conformsStep] at h
      simp only [minSize]; omega
    | prod us =>
      cases v <;> simp only [conforms, conformsStep, Bool.false_eq_true] at h
      exact list us _ h
    | bits32 => cases v <;> simp [conforms, conformsStep] at h; simp [minSize, enc, encU32]
    | span =>
      cases v <;> simp [conforms, conformsStep] at h
      rename_i a b; have := p a; have := p b; simp [minSize, enc]; omega
    | bool => cases v <;> simp [conforms, conformsStep] at h; simp [minSize, enc]
    | opt u =>
      cases v <;> simp [conforms, conformsStep] at h
      rename_i x; cases x <;> simp [minSize, enc]
    | seq u =>
      cases v <;> simp [conforms, conformsStep] at h
      rename_i vs; have := p vs.length; simp [minSize, enc]; omega
    | str =>
      cases v <;> simp [conforms, conformsStep] at h
      rename_i bs; have := p bs.length; simp [minSize, enc]; omega
    | sum us =>
      cases v <;> simp [conforms, conformsStep] at h
      rename_i k x; have := p k; simp [minSize, enc]; omega
    | nat m => cases v <;> simp [conforms, conformsStep] at h; rename_i n; simpa [minSize, enc] using p n
    | char => cases v <;> simp [conforms, conformsStep] at h; rename_i n; simpa [minSize, enc] using p n
    | symbol i => cases v <;> simp [conforms, conformsStep] at h; rename_i n; simpa [minSize, enc] using p n

theorem all_minSize (c : Ctx) (d : Nat) (u : Ty) : ∀ (vs : List Val),
    vs.all (conforms c d u) = true → vs.length * minSize u ≤ (encList vs).length := by
  intro vs
  induction vs with
  | nil => simp
  | cons v vs ih =>
    intro h
    simp only [List.all_cons, Bool.and_eq_true] at h
    have := minSize_le c d u v h.1
    have := ih h.2
    simp only [List.length_cons, encList, List.length_append]
    rw [Nat.add_mul]; omega

theorem ok_bind {β : Type} {x : M α} {f : α → M β} {c : Ctx} {s s' : St} {a : α} (h : x c s = .ok a s') :
    (x >>= f) c s = f a c s' := by
  simp [bind_apply, h]

/-- Budgets left in `s` cover `g`. -/
def Fits (c : Ctx) (s : St) (g : Nat × Nat) : Prop :=
  s.nodes + g.1 ≤ c.limits.nodes ∧ s.alloc + g.2 ≤ c.limits.alloc

/-- `x` succeeds from `s` with `a`, leaving `r` and charging `g`. -/
def Lands (c : Ctx) (x : M α) (s : St) (a : α) (r : Bytes) (g : Nat × Nat) : Prop :=
  ∃ s', x c s = .ok a s' ∧ s'.rest = r ∧ s'.nodes = s.nodes + g.1 ∧ s'.alloc = s.alloc + g.2

theorem many_enc (f : M Val) (c : Ctx) (ok : Val → Bool) (g : Val → Nat × Nat)
    (hf : ∀ v s r, ok v = true → s.rest = enc v ++ r → Fits c s (g v) → Lands c f s v r (g v)) :
    ∀ vs s r, vs.all ok = true → s.rest = encList vs ++ r → Fits c s (sumUsage g vs) →
      Lands c (many f vs.length) s vs r (sumUsage g vs) := by
  intro vs
  induction vs with
  | nil =>
    intro s r _ hs _
    exact ⟨s, rfl, by simpa [encList] using hs, by simp [sumUsage], by simp [sumUsage]⟩
  | cons v vs ih =>
    intro s r hok hs hfit
    simp only [List.all_cons, Bool.and_eq_true] at hok
    simp only [Fits, sumUsage, add2] at hfit
    obtain ⟨s1, h1, r1, n1, a1⟩ := hf v s (encList vs ++ r) hok.1 (by simp [hs, encList])
      (by simp only [Fits]; omega)
    obtain ⟨s2, h2, r2, n2, a2⟩ := ih s1 r hok.2 r1 (by simp only [Fits]; omega)
    refine ⟨s2, ?_, r2, ?_, ?_⟩
    · simp only [List.length_cons, many, ok_bind h1, ok_bind h2, pure_apply]
    · simp only [sumUsage, add2]; omega
    · simp only [sumUsage, add2]; omega

theorem decodeList_enc (f : Ty → M Val) (c : Ctx) (ok : Ty → Val → Bool) (g : Ty → Val → Nat × Nat)
    (hf : ∀ t v s r, ok t v = true → s.rest = enc v ++ r → Fits c s (g t v) → Lands c (f t) s v r (g t v)) :
    ∀ ts vs s r, allTwo ok ts vs = true → s.rest = encList vs ++ r → Fits c s (sumUsage2 g ts vs) →
      Lands c (decodeList f ts) s vs r (sumUsage2 g ts vs) := by
  intro ts
  induction ts with
  | nil =>
    intro vs s r hok hs _
    cases vs with
    | nil => exact ⟨s, rfl, by simpa [encList] using hs, by simp [sumUsage2], by simp [sumUsage2]⟩
    | cons _ _ => simp [allTwo] at hok
  | cons t ts ih =>
    intro vs s r hok hs hfit
    cases vs with
    | nil => simp [allTwo] at hok
    | cons v vs =>
      simp only [allTwo, Bool.and_eq_true] at hok
      simp only [Fits, sumUsage2, add2] at hfit
      obtain ⟨s1, h1, r1, n1, a1⟩ := hf t v s (encList vs ++ r) hok.1 (by simp [hs, encList])
        (by simp only [Fits]; omega)
      obtain ⟨s2, h2, r2, n2, a2⟩ := ih vs s1 r hok.2 r1 (by simp only [Fits]; omega)
      refine ⟨s2, ?_, r2, ?_, ?_⟩
      · simp only [decodeList, ok_bind h1, ok_bind h2, pure_apply]
      · simp only [sumUsage2, add2]; omega
      · simp only [sumUsage2, add2]; omega

theorem byte_of {c : Ctx} {s : St} {b : UInt8} {r : Bytes} (h : s.rest = b :: r) :
    byte c s = .ok b { s with rest := r } := byte_cons b r c s h

theorem decodeValue_enc (d : Nat) : ∀ (t : Ty) (c : Ctx) (v : Val) (s : St) (r : Bytes),
    conforms c d t v = true → s.rest = enc v ++ r → Fits c s (usage c d t v) →
    Lands c (decodeValue d t) s v r (usage c d t v) := by
  induction d with
  | zero => intro _ _ _ _ _ h; simp [conforms] at h
  | succ d ih =>
    intro t c v s r hc hs hfit
    simp only [Fits, usage, add2] at hfit
    suffices hb : Lands c (decodeStep (decodeValue d) t) { s with nodes := s.nodes + 1 } v r
        (usageStep c (usage c d) t v) by
      obtain ⟨s2, h2, r2, n2, a2⟩ := hb
      have h1 : chargeNodes 1 c s = .ok () { s with nodes := s.nodes + 1 } := by
        simp only [chargeNodes]; split <;> first | rfl | (exfalso; omega)
      refine ⟨{ s2 with builtNodes := s2.builtNodes + 1, builtAlloc := s2.builtAlloc + 0 }, ?_, r2, ?_, ?_⟩
      · show (chargeNodes 1 >>= fun _ => decodeStep (decodeValue d) t >>= fun v => build 1 0 >>= fun _ => pure v) c s = _
        rw [ok_bind h1, ok_bind h2]; rfl
      · simp only [usage, add2] at n2 ⊢; omega
      · simp only [usage, add2] at a2 ⊢; omega
    have fit : Fits c { s with nodes := s.nodes + 1 } (usageStep c (usage c d) t v) := by
      simp only [Fits]; omega
    have rest : ({ s with nodes := s.nodes + 1 } : St).rest = enc v ++ r := hs
    generalize { s with nodes := s.nodes + 1 } = s1 at fit rest ⊢
    clear hs hfit
    simp only [conforms] at hc
    cases t
    case box u =>
      simp only [conformsStep] at hc
      simp only [Fits, usageStep, add2] at fit
      have hA : chargeAlloc (c.w u) c s1 = .ok () { s1 with alloc := s1.alloc + c.w u } := by
        simp only [chargeAlloc]; split <;> first | rfl | (exfalso; omega)
      obtain ⟨s2, h2, r2, n2, a2⟩ := ih u c v { s1 with alloc := s1.alloc + c.w u } r hc rest
        (by simp only [Fits]; omega)
      refine ⟨{ s2 with builtNodes := s2.builtNodes + 0, builtAlloc := s2.builtAlloc + c.w u }, ?_, r2, ?_, ?_⟩
      · simp only [decodeStep, bind_apply, ctx_apply, hA, h2, build_apply, pure_apply]
      · simp only [usageStep, add2] at n2 ⊢; omega
      · simp only [usageStep, add2] at a2 ⊢; omega
    case ref i =>
      simp only [conformsStep] at hc
      cases hu : c.schema.type? i with
      | none => simp [hu] at hc
      | some u =>
        simp only [hu] at hc
        simp only [Fits, usageStep, hu] at fit
        obtain ⟨s2, h2, r2, n2, a2⟩ := ih u c v s1 r hc rest fit
        exact ⟨s2, by simp only [decodeStep, bind_apply, ctx_apply, hu, h2], r2, by simp [usageStep, hu, n2],
          by simp [usageStep, hu, a2]⟩
    all_goals cases v <;> simp only [conformsStep, Bool.false_eq_true] at hc
    case nat.nat max n =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      simp only [enc] at rest
      refine ⟨{ s1 with rest := r }, ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      simp only [decodeStep, ok_bind (readNat_enc hc.2 rest), hc.1, ↓reduceIte, pure_apply]
    case bool.bool b =>
      simp only [enc] at rest
      refine ⟨{ s1 with rest := r }, ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      cases b <;> simp at rest <;> simp [decodeStep, bind_apply, byte, rest]
    case char.char x =>
      simp only [enc] at rest
      have : x ≤ natLimit := by simp [scalar] at hc; simp [natLimit]; omega
      refine ⟨{ s1 with rest := r }, ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      simp only [decodeStep, ok_bind (readNat_enc this rest), hc, ↓reduceIte, pure_apply]
    case bits32.bits32 b =>
      simp only [decide_eq_true_eq] at hc
      simp only [enc, encU32, List.cons_append, List.nil_append] at rest
      refine ⟨{ s1 with rest := r }, ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      simp only [decodeStep, bind_apply, byte, rest, pure_apply, toNat_toUInt8]
      congr 2
      omega
    case str.str bs =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      simp only [enc, List.append_assoc] at rest
      simp only [Fits, usageStep] at fit
      have hc1 : chargeAlloc bs.length c { s1 with rest := bs ++ r } =
          .ok () { s1 with rest := bs ++ r, alloc := s1.alloc + bs.length } := by
        simp only [chargeAlloc]; split <;> first | rfl | (exfalso; omega)
      have ht : take bs.length c { s1 with rest := bs ++ r, alloc := s1.alloc + bs.length } =
          .ok bs { s1 with rest := r, alloc := s1.alloc + bs.length } := by
        simp [take]
      refine ⟨{ s1 with rest := r, alloc := s1.alloc + bs.length, builtAlloc := s1.builtAlloc + bs.length },
        ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      simp only [decodeStep, ok_bind (readNat_enc hc.1 rest), ok_bind hc1, ok_bind ht, hc.2, ↓reduceIte,
        bind_apply, build_apply, pure_apply]
      simp
    case span.span a b =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      have hab : a ≤ b := by simp [validSpan] at hc; omega
      simp only [enc, List.append_assoc] at rest
      refine ⟨{ s1 with rest := r }, ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      have h2 : readNat c { s1 with rest := encNat b ++ r } = .ok b { s1 with rest := r } :=
        readNat_enc hc.1 rfl
      simp only [decodeStep, bind_apply, readNat_enc (by omega) rest, h2, ctx_apply, hc.2, ↓reduceIte,
        pure_apply]
    case symbol.symbol i k =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      simp only [enc] at rest
      refine ⟨{ s1 with rest := r }, ?_, rfl, by simp [usageStep], by simp [usageStep]⟩
      simp only [decodeStep, ok_bind (readNat_enc hc.1 rest), ok_bind (ctx_apply _ _), hc.2,
        ↓reduceIte, pure_apply]
    case seq.seq u vs =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      simp only [enc, List.append_assoc] at rest
      simp only [Fits, usageStep, add2] at fit
      have hmin := all_minSize c d u vs hc.2
      have hcnt : ¬ (0 < minSize u ∧ (encList vs ++ r).length / minSize u < vs.length) := by
        rintro ⟨hm, hlt⟩
        have : vs.length ≤ (encList vs ++ r).length / minSize u := by
          rw [Nat.le_div_iff_mul_le hm]; simp; omega
        omega
      obtain ⟨s2, h2, r2, n2, a2⟩ := many_enc (decodeValue d u) c (conforms c d u) (usage c d u)
        (fun v s r h1 h2 h3 => ih u c v s r h1 h2 h3) vs
        ⟨encList vs ++ r, s1.nodes + vs.length, s1.alloc + vs.length * c.w u, s1.builtNodes,
          s1.builtAlloc + vs.length * c.w u⟩ r hc.2 rfl (by simp only [Fits]; omega)
      refine ⟨s2, ?_, r2, ?_, ?_⟩
      · simp only [decodeStep, bind_apply, readNat_enc hc.1 rest, left_apply, hcnt, ↓reduceIte, ctx_apply,
          chargeNodes, chargeAlloc, build_apply, show s1.nodes + vs.length ≤ c.limits.nodes by omega,
          show s1.alloc + vs.length * c.w u ≤ c.limits.alloc by omega, Nat.add_zero, h2, pure_apply]
      · simp only [usageStep, add2] at n2 ⊢; omega
      · simp only [usageStep, add2] at a2 ⊢; omega
    case opt.opt u x =>
      cases x with
      | none =>
        simp only [enc] at rest
        exact ⟨{ s1 with rest := r }, by simp [decodeStep, bind_apply, byte, rest], rfl, by simp [usageStep],
          by simp [usageStep]⟩
      | some x =>
        simp only [enc, List.cons_append] at rest
        simp only [Fits, usageStep] at fit
        obtain ⟨s2, h2, r2, n2, a2⟩ := ih u c x { s1 with rest := enc x ++ r } r hc rfl fit
        exact ⟨s2, by simp [decodeStep, bind_apply, byte, rest, h2], r2, by simp [usageStep, n2],
          by simp [usageStep, a2]⟩
    case prod.prod us vs =>
      simp only [enc] at rest
      simp only [Fits, usageStep] at fit
      obtain ⟨s2, h2, r2, n2, a2⟩ := decodeList_enc (decodeValue d) c (conforms c d) (usage c d)
        (fun t v s r h1 h2 h3 => ih t c v s r h1 h2 h3) us vs s1 r hc rest fit
      exact ⟨s2, by simp [decodeStep, bind_apply, h2], r2, by simp [usageStep, n2], by simp [usageStep, a2]⟩
    case sum.sum us k x =>
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      cases hu : us[k]? with
      | none => simp [hu] at hc
      | some u =>
        simp only [hu] at hc
        simp only [enc, List.append_assoc] at rest
        simp only [Fits, usageStep, hu] at fit
        obtain ⟨s2, h2, r2, n2, a2⟩ := ih u c x { s1 with rest := enc x ++ r } r hc.2 rfl fit
        exact ⟨s2, by simp [decodeStep, bind_apply, readNat_enc hc.1 rest, hu, h2], r2,
          by simp [usageStep, hu, n2], by simp [usageStep, hu, a2]⟩

end RinWire
