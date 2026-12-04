import RinWire.Proofs.RoundTrip

/-!
# T3, T4, T5: payloads

A payload is its root value's encoding: a `prod` whose first part is the
root text, which the other parts' spans refer to, with no byte after it.
-/

namespace RinWire

/-- The root text and the other parts, if `v` is a root value. -/
def valShape : Val → Option (Bytes × List Val)
  | .prod (.str txt :: vs) => some (txt, vs)
  | _ => none

/-- Whether `v` is a root value of `c.schema`, nested at most `d` deep:
the root text first, then the other parts conforming with their spans in
that text. -/
def rootConforms (c : Ctx) : Nat → Val → Bool
  | 0, _ => false
  | d + 1, v =>
    match rootShape c.schema.root, valShape v with
    | some us, some (txt, vs) =>
      conforms c d .str (.str txt) && allTwo (conforms { c with txt := txt } d) us vs
    | _, _ => false

/-- What decoding the root value `v` charges. -/
def rootUsage (c : Ctx) : Nat → Val → Nat × Nat
  | 0, _ => (0, 0)
  | d + 1, v =>
    match rootShape c.schema.root, valShape v with
    | some us, some (txt, vs) =>
      add2 (1, 0) (add2 (usage c d .str (.str txt)) (sumUsage2 (usage { c with txt := txt } d) us vs))
    | _, _ => (0, 0)

theorem valShape_some {v : Val} {txt : Bytes} {vs : List Val} (h : valShape v = some (txt, vs)) :
    v = .prod (.str txt :: vs) := by
  unfold valShape at h
  split at h <;> simp_all

theorem rootConforms_eq (c : Ctx) (d : Nat) (v : Val) (h : rootConforms c d v = true) :
    ∃ d' us txt vs, d = d' + 1 ∧ rootShape c.schema.root = some us ∧ v = .prod (.str txt :: vs) ∧
      conforms c d' .str (.str txt) = true ∧ allTwo (conforms { c with txt := txt } d') us vs = true ∧
      rootUsage c d v = add2 (1, 0) (add2 (usage c d' .str (.str txt))
        (sumUsage2 (usage { c with txt := txt } d') us vs)) := by
  cases d with
  | zero => simp [rootConforms] at h
  | succ d =>
    cases hr : rootShape c.schema.root with
    | none => simp [rootConforms, hr] at h
    | some us =>
      cases hv : valShape v with
      | none => simp [rootConforms, hr, hv] at h
      | some p =>
        obtain ⟨txt, vs⟩ := p
        simp only [rootConforms, hr, hv, Bool.and_eq_true] at h
        exact ⟨d, us, txt, vs, rfl, rfl, valShape_some hv, h.1, h.2, by simp [rootUsage, hr, hv]⟩

theorem conforms_str {c : Ctx} {d : Nat} {v : Val} (h : conforms c d .str v = true) :
    ∃ bs, v = .str bs := by
  cases d with
  | zero => simp [conforms] at h
  | succ d => cases v <;> simp [conforms, conformsStep] at h ⊢

theorem decodeRoot_sound (d : Nat) (c : Ctx) (s s' : St) (v : Val) (h : decodeRoot d c s = .ok v s') :
    Read s s' v (rootConforms c d v) (rootUsage c d v) := by
  cases d with
  | zero => simp [decodeRoot] at h
  | succ d =>
    simp only [decodeRoot, bind_eq_ok, chargeNodes_eq_ok, ctx_apply, Res.ok.injEq] at h
    obtain ⟨_, s1, ⟨-, rfl⟩, _, _, ⟨rfl, rfl⟩, h⟩ := h
    cases hr : rootShape c.schema.root with
    | none => simp [hr] at h
    | some us =>
      simp only [hr, bind_eq_ok] at h
      obtain ⟨tv, s2, h2, h⟩ := h
      obtain ⟨r2, o2, n2, a2⟩ := decodeValue_sound d .str c _ _ _ h2
      obtain ⟨txt, rfl⟩ := conforms_str o2
      · simp only [withTxt_apply, bind_eq_ok, build_eq_ok, pure_eq_ok] at h
        obtain ⟨vs, s3, h3, _, s4, rfl, rfl, rfl⟩ := h
        obtain ⟨r3, o3, n3, a3⟩ := decodeList_sound (decodeValue d) { c with txt := txt }
          (conforms { c with txt := txt } d) (usage { c with txt := txt } d)
          (fun t s s' v h => decodeValue_sound d t _ s s' v h) us _ _ vs h3
        refine ⟨?_, ?_, ?_, ?_⟩
        · simp only [enc, encList] at r2 ⊢; rw [r2, r3]; simp
        · simp [rootConforms, hr, valShape, o2, o3]
        · simp only [rootUsage, hr, valShape, add2] at n2 n3 ⊢; omega
        · simp only [rootUsage, hr, valShape, add2] at a2 a3 ⊢; omega

theorem decodeRoot_enc (d : Nat) (c : Ctx) (v : Val) (s : St) (r : Bytes)
    (hc : rootConforms c d v = true) (hs : s.rest = enc v ++ r) (hf : Fits c s (rootUsage c d v)) :
    Lands c (decodeRoot d) s v r (rootUsage c d v) := by
  obtain ⟨d, us, txt, vs, rfl, hr, rfl, hc1, hc2, hu⟩ := rootConforms_eq c d v hc
  rw [hu]
  rw [hu] at hf
  simp only [Fits, add2] at hf
  simp only [enc, encList, List.append_assoc] at hs
  have h1 : chargeNodes 1 c s = .ok () { s with nodes := s.nodes + 1 } := by
    simp only [chargeNodes]; split <;> first | rfl | (exfalso; omega)
  obtain ⟨s2, h2, r2, n2, a2⟩ := decodeValue_enc d .str c (.str txt) { s with nodes := s.nodes + 1 }
    (encList vs ++ r) hc1 (by simpa [enc] using hs) (by simp only [Fits]; omega)
  simp only at n2 a2
  obtain ⟨s3, h3, r3, n3, a3⟩ := decodeList_enc (decodeValue d) { c with txt := txt }
    (conforms { c with txt := txt } d) (usage { c with txt := txt } d)
    (fun t v s r h1 h2 h3 => decodeValue_enc d t _ v s r h1 h2 h3) us vs s2 r hc2 r2
    (by simp only [Fits]; omega)
  refine ⟨{ s3 with builtNodes := s3.builtNodes + 1, builtAlloc := s3.builtAlloc + 0 }, ?_, r3, ?_, ?_⟩
  · simp only [decodeRoot, bind_apply, h1, ctx_apply, hr, h2, withTxt_apply, h3, build_apply, pure_apply]
  · simp only [add2]; omega
  · simp only [add2]; omega

/-- The context a payload is decoded in conforms as `rootCtx`. -/
abbrev rootDepth (S : Schema) : Nat := S.limits.depth

/-- **T3** (payload round trip). A root value of `S` whose usage fits
`S`'s limits is decoded from its encoding. -/
theorem decodePayload_encode (S : Schema) (w : Ty → Nat) (v : Val)
    (hc : rootConforms (rootCtx S w) (rootDepth S) v = true)
    (hf : (rootUsage (rootCtx S w) (rootDepth S) v).1 ≤ S.limits.nodes ∧
      (rootUsage (rootCtx S w) (rootDepth S) v).2 ≤ S.limits.alloc) :
    decodePayload S w (encodePayload v) = .ok v := by
  obtain ⟨s', h, hr, -, -⟩ := decodeRoot_enc _ (rootCtx S w) v { rest := encodePayload v } [] hc
    (by simp [encodePayload])
    ⟨by show 0 + (rootUsage (rootCtx S w) (rootDepth S) v).1 ≤ S.limits.nodes; omega,
     by show 0 + (rootUsage (rootCtx S w) (rootDepth S) v).2 ≤ S.limits.alloc; omega⟩
  simp [decodePayload, h, hr]

/-- **T4** (payload soundness). Whatever `decodePayload` accepts is the
encoding of the root value it returns, which conforms; so a payload with a
byte after its root value is rejected. (That it fits the limits is T7.) -/
theorem decodePayload_sound (S : Schema) (w : Ty → Nat) (bs : Bytes) (v : Val)
    (h : decodePayload S w bs = .ok v) :
    bs = encodePayload v ∧ rootConforms (rootCtx S w) (rootDepth S) v = true := by
  simp only [decodePayload] at h
  split at h
  · rename_i v' s' hd
    split at h
    · rename_i hrest
      simp only [Except.ok.injEq] at h
      subst h
      obtain ⟨r, o, -, -⟩ := decodeRoot_sound _ _ _ _ _ hd
      simp only [hrest, List.append_nil] at r
      exact ⟨r, o⟩
    · simp at h
  · simp at h

/-- A root value's encoding with bytes after it is rejected, as trailing. -/
theorem decodePayload_trailing (S : Schema) (w : Ty → Nat) (v : Val) (extra : Bytes) (hx : extra ≠ [])
    (hc : rootConforms (rootCtx S w) (rootDepth S) v = true)
    (hf : (rootUsage (rootCtx S w) (rootDepth S) v).1 ≤ S.limits.nodes ∧
      (rootUsage (rootCtx S w) (rootDepth S) v).2 ≤ S.limits.alloc) :
    decodePayload S w (encodePayload v ++ extra) = .error .trailing := by
  obtain ⟨s', h, hr, -, -⟩ := decodeRoot_enc _ (rootCtx S w) v { rest := encodePayload v ++ extra } extra hc
    (by simp [encodePayload])
    ⟨by show 0 + (rootUsage (rootCtx S w) (rootDepth S) v).1 ≤ S.limits.nodes; omega,
     by show 0 + (rootUsage (rootCtx S w) (rootDepth S) v).2 ≤ S.limits.alloc; omega⟩
  simp [decodePayload, h, hr, hx]

theorem conforms_limits (c : Ctx) (L : Limits) (d : Nat) :
    conforms { c with limits := L } d = conforms c d := by
  induction d with
  | zero => funext t v; rfl
  | succ d ih =>
    funext t v
    simp only [conforms, ih]
    cases t <;> cases v <;> rfl

theorem usage_limits (c : Ctx) (L : Limits) (d : Nat) :
    usage { c with limits := L } d = usage c d := by
  induction d with
  | zero => funext t v; rfl
  | succ d ih =>
    funext t v
    simp only [usage, ih]
    cases t <;> cases v <;> rfl

theorem rootConforms_limits (c : Ctx) (L : Limits) (d : Nat) (v : Val) :
    rootConforms { c with limits := L } d v = rootConforms c d v := by
  cases d with
  | zero => rfl
  | succ d =>
    have := conforms_limits c L d
    simp only [rootConforms]
    split
    · rename_i txt _ _ _
      rw [this, conforms_limits { c with txt := txt } L d]
    · rfl

theorem rootUsage_limits (c : Ctx) (L : Limits) (d : Nat) (v : Val) :
    rootUsage { c with limits := L } d v = rootUsage c d v := by
  cases d with
  | zero => rfl
  | succ d =>
    have := usage_limits c L d
    simp only [rootUsage]
    split
    · rename_i txt _ _ _
      rw [this, usage_limits { c with txt := txt } L d]
    · rfl

/-- Two root values, conforming at the same depth in the same context,
with the same encoding are equal: both decode from it under limits wide
enough for either, and the decoder is a function. -/
theorem root_inj (c : Ctx) (d : Nat) (v1 v2 : Val)
    (h1 : rootConforms c d v1 = true) (h2 : rootConforms c d v2 = true)
    (he : enc v1 = enc v2) : v1 = v2 := by
  let L : Limits := { c.limits with nodes := (rootUsage c d v1).1 + (rootUsage c d v2).1,
                                    alloc := (rootUsage c d v1).2 + (rootUsage c d v2).2 }
  have k1 : rootConforms { c with limits := L } d v1 = true := by rw [rootConforms_limits]; exact h1
  have k2 : rootConforms { c with limits := L } d v2 = true := by rw [rootConforms_limits]; exact h2
  obtain ⟨s1, e1, -⟩ := decodeRoot_enc d { c with limits := L } v1 { rest := enc v1 } [] k1
    (by simp)
    (by simp only [Fits, rootUsage_limits]; show 0 + _ ≤ _ ∧ 0 + _ ≤ _; simp [L])
  obtain ⟨s2, e2, -⟩ := decodeRoot_enc d { c with limits := L } v2 { rest := enc v1 } [] k2
    (by simpa using he)
    (by simp only [Fits, rootUsage_limits]; show 0 + _ ≤ _ ∧ 0 + _ ≤ _; simp [L])
  rw [e1] at e2
  exact (Res.ok.inj e2).1

/-- **T5** (canonical). Two root values with the same encoding are equal;
with T3 and T4, every accepted payload is the one encoding of its value. -/
theorem encodePayload_inj (S : Schema) (w : Ty → Nat) (v1 v2 : Val)
    (h1 : rootConforms (rootCtx S w) (rootDepth S) v1 = true)
    (h2 : rootConforms (rootCtx S w) (rootDepth S) v2 = true)
    (he : encodePayload v1 = encodePayload v2) : v1 = v2 :=
  root_inj _ _ v1 v2 h1 h2 he

end RinWire
