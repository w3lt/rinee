import RinWire.Proofs.Payload

/-!
# T7: resource bounds, for every input

Every execution, accepted or rejected, ends in a state where what was
charged is within the limits, what was built is covered by what was
charged, and the bytes left are a suffix of the input.

`SafeC dn da x` says that `x`, started with `dn` nodes and `da` units
charged but not yet built ("credits") on top of any others, ends — on
success or failure — within the limits, having built at most those
credits, reading only forward. Charging adds credits, building spends
them. A step that builds what it has not charged cannot be shown `SafeC`.

Depth needs no lemma: it is the decoder's structural argument, started at
the depth limit and lowered by every constructor entered.
-/

namespace RinWire

variable {α β : Type}

/-- The state a step ends in, accepted or rejected. -/
def stateOf : Res α → St
  | .ok _ s => s
  | .err _ s => s

/-- Within the limits, with `kn` nodes and `ka` units charged and not built. -/
def InvK (c : Ctx) (kn ka : Nat) (s : St) : Prop :=
  s.nodes ≤ c.limits.nodes ∧ s.alloc ≤ c.limits.alloc ∧ s.builtNodes + kn ≤ s.nodes ∧
    s.builtAlloc + ka ≤ s.alloc

/-- `b` is what is left of `a` after reading some of it. -/
def Suffix (a b : Bytes) : Prop := ∃ p, a = p ++ b

/-- `x` spends at most `dn` and `da` credits, stays within the limits and
reads only forward, whatever its input. -/
def SafeC (dn da : Nat) (x : M α) : Prop :=
  ∀ c kn ka s, InvK c (kn + dn) (ka + da) s →
    InvK c kn ka (stateOf (x c s)) ∧ Suffix s.rest (stateOf (x c s)).rest

/-- `x` spends no credit. -/
abbrev Safe (x : M α) : Prop := SafeC 0 0 x

theorem suffix_refl (a : Bytes) : Suffix a a := ⟨[], rfl⟩

theorem suffix_trans {a b c : Bytes} (h1 : Suffix a b) (h2 : Suffix b c) : Suffix a c := by
  obtain ⟨p, rfl⟩ := h1; obtain ⟨q, rfl⟩ := h2; exact ⟨p ++ q, by simp⟩

theorem invK_weaken {c : Ctx} {kn ka en ea : Nat} {s : St} (h : InvK c (kn + en) (ka + ea) s) :
    InvK c kn ka s := by
  obtain ⟨a, b, d, e⟩ := h; exact ⟨a, b, by omega, by omega⟩

theorem safeC_weaken {dn da en ea : Nat} {x : M α} (h : SafeC dn da x) : SafeC (dn + en) (da + ea) x := by
  intro c kn ka s hs
  obtain ⟨h1, h2⟩ := h c (kn + en) (ka + ea) s (by simpa [Nat.add_assoc, Nat.add_comm en, Nat.add_comm ea] using hs)
  exact ⟨invK_weaken h1, h2⟩

theorem safe_weaken {dn da : Nat} {x : M α} (h : Safe x) : SafeC dn da x := by
  simpa using safeC_weaken (en := dn) (ea := da) h

/-- A step that changes nothing is safe. -/
theorem safeC_still {dn da : Nat} {x : M α} (h : ∀ c s, stateOf (x c s) = s) : SafeC dn da x := by
  intro c kn ka s hs
  rw [h]; exact ⟨invK_weaken hs, suffix_refl _⟩

theorem safeC_pure {dn da : Nat} (a : α) : SafeC dn da (pure a : M α) := safeC_still (fun _ _ => rfl)
theorem safeC_fail {dn da : Nat} (e : Err) : SafeC dn da (fail e : M α) := safeC_still (fun _ _ => rfl)
theorem safeC_ctx {dn da : Nat} : SafeC dn da ctx := safeC_still (fun _ _ => rfl)
theorem safeC_left {dn da : Nat} : SafeC dn da left := safeC_still (fun _ _ => rfl)

/-- A step that only reads forward is safe. -/
theorem safe_reads {x : M α} (h : ∀ c s, ∃ p, stateOf (x c s) = { s with rest := (stateOf (x c s)).rest } ∧
    s.rest = p ++ (stateOf (x c s)).rest) : Safe x := by
  intro c kn ka s hs
  obtain ⟨p, h1, h2⟩ := h c s
  refine ⟨?_, p, h2⟩
  rw [h1]; exact hs

theorem safe_byte : Safe byte := by
  apply safe_reads
  intro c s
  obtain ⟨rest, n, a, bn, ba⟩ := s
  cases rest with
  | nil => exact ⟨[], rfl, rfl⟩
  | cons b r => exact ⟨[b], rfl, rfl⟩

theorem safe_take (n : Nat) : Safe (take n) := by
  apply safe_reads
  intro c s
  simp only [take]
  split
  · exact ⟨s.rest.take n, rfl, by simp [stateOf]⟩
  · exact ⟨[], rfl, rfl⟩

theorem safeC_bind {dn da : Nat} {x : M α} {f : α → M β} (hx : Safe x) (hf : ∀ a, SafeC dn da (f a)) :
    SafeC dn da (x >>= f) := by
  intro c kn ka s hs
  have h1 := hx c (kn + dn) (ka + da) s (by simpa using hs)
  simp only [bind_apply]
  cases hr : x c s with
  | ok a s1 =>
    rw [hr] at h1
    obtain ⟨i1, p1⟩ := h1
    obtain ⟨i2, p2⟩ := hf a c kn ka s1 i1
    exact ⟨i2, suffix_trans p1 p2⟩
  | err e s1 =>
    rw [hr] at h1
    obtain ⟨i1, p1⟩ := h1
    exact ⟨invK_weaken i1, p1⟩

/-- Charging `k` nodes gives `k` node credits to what follows. -/
theorem safeC_chargeNodes {dn da k : Nat} {y : M α} (hy : SafeC (dn + k) da y) :
    SafeC dn da (chargeNodes k >>= fun _ => y) := by
  intro c kn ka s hs
  by_cases hk : s.nodes + k ≤ c.limits.nodes
  · have h := hy c kn ka { s with nodes := s.nodes + k }
      (by obtain ⟨a, b, d, e⟩ := hs; exact ⟨hk, b, by dsimp only; omega, e⟩)
    simp only [bind_apply, chargeNodes, hk, ↓reduceIte]; exact h
  · simp only [bind_apply, chargeNodes, hk, ↓reduceIte]; exact ⟨invK_weaken hs, suffix_refl _⟩

/-- Charging `k` units gives `k` unit credits to what follows. -/
theorem safeC_chargeAlloc {dn da k : Nat} {y : M α} (hy : SafeC dn (da + k) y) :
    SafeC dn da (chargeAlloc k >>= fun _ => y) := by
  intro c kn ka s hs
  by_cases hk : s.alloc + k ≤ c.limits.alloc
  · have h := hy c kn ka { s with alloc := s.alloc + k }
      (by obtain ⟨a, b, d, e⟩ := hs; exact ⟨a, hk, d, by dsimp only; omega⟩)
    simp only [bind_apply, chargeAlloc, hk, ↓reduceIte]; exact h
  · simp only [bind_apply, chargeAlloc, hk, ↓reduceIte]; exact ⟨invK_weaken hs, suffix_refl _⟩

/-- Building spends credits: it needs at least what it builds. -/
theorem safeC_build {dn da n a : Nat} {y : M α} (hn : n ≤ dn) (ha : a ≤ da) (hy : SafeC (dn - n) (da - a) y) :
    SafeC dn da (build n a >>= fun _ => y) := by
  intro c kn ka s hs
  simp only [bind_apply, build_apply]
  exact hy c kn ka _ (by obtain ⟨a', b, d, e⟩ := hs; exact ⟨a', b, by dsimp only; omega, by dsimp only; omega⟩)

theorem safe_withTxt (txt : Bytes) {x : M α} (h : Safe x) : Safe (withTxt txt x) := by
  intro c kn ka s hs
  exact h { c with txt := txt } kn ka s hs

set_option hygiene false in
/-- Walks a decoding step: charges, builds, binds of safe steps, and
branches. -/
macro "safe" : tactic => `(tactic| repeat' first
  | exact safeC_pure _
  | exact safeC_fail _
  | exact hk _
  | (with_reducible apply safeC_chargeNodes)
  | (with_reducible apply safeC_chargeAlloc)
  | (with_reducible apply safeC_build (by omega) (by omega))
  | (with_reducible apply safeC_bind (by first
      | exact safe_byte | exact safe_readNat | exact safeC_ctx | exact safeC_left
      | exact safe_take _ | exact hk _ | exact safe_many (hk _) _ | exact safe_decodeList hk _
      | exact safe_withTxt _ (safe_decodeList hk _) | exact safe_decodeValue _ _); intro)
  | split
  | dsimp only)

theorem safe_natLoop (k : Nat) : ∀ shift acc, Safe (natLoop k shift acc) := by
  induction k with
  | zero =>
    intro shift acc; rw [natLoop]
    apply safeC_bind safe_byte; intro b
    dsimp only
    repeat' split
    all_goals first | exact safeC_pure _ | exact safeC_fail _
  | succ k ih =>
    intro shift acc; rw [natLoop]
    apply safeC_bind safe_byte; intro b
    dsimp only
    repeat' split
    all_goals first | exact safeC_pure _ | exact safeC_fail _ | exact ih _ _

theorem safe_readNat : Safe readNat := safe_natLoop 9 0 0

theorem safe_many {f : M Val} (hf : Safe f) (n : Nat) : Safe (many f n) := by
  induction n with
  | zero => exact safeC_pure _
  | succ n ih =>
    rw [many]
    exact safeC_bind hf (fun _ => safeC_bind ih (fun _ => safeC_pure _))

theorem safe_decodeList {f : Ty → M Val} (hk : ∀ t, Safe (f t)) (ts : List Ty) : Safe (decodeList f ts) := by
  induction ts with
  | nil => exact safeC_pure _
  | cons t ts ih =>
    rw [decodeList]
    exact safeC_bind (hk t) (fun _ => safeC_bind ih (fun _ => safeC_pure _))

theorem safe_decodeStep {k : Ty → M Val} (hk : ∀ u, Safe (k u)) (t : Ty) : Safe (decodeStep k t) := by
  cases t <;> simp only [decodeStep] <;> safe

theorem safe_decodeValue (d : Nat) : ∀ t, Safe (decodeValue d t) := by
  induction d with
  | zero => intro t; exact safeC_fail _
  | succ d ih =>
    intro t
    rw [decodeValue]
    apply safeC_chargeNodes
    exact safeC_bind (safe_decodeStep ih t) (fun _ => safeC_build (by omega) (by omega) (safeC_pure _))

theorem safe_decodeRoot (d : Nat) : Safe (decodeRoot d) := by
  cases d with
  | zero => exact safeC_fail _
  | succ d =>
    have hk := safe_decodeValue d
    rw [decodeRoot]
    safe

/-- Within the limits `L`, everything built charged first, and only a
prefix of the input `bs` read. -/
def Bounded (L : Limits) (bs : Bytes) (s : St) : Prop :=
  s.nodes ≤ L.nodes ∧ s.alloc ≤ L.alloc ∧ s.builtNodes ≤ s.nodes ∧ s.builtAlloc ≤ s.alloc ∧
    s.rest.length ≤ bs.length

/-- **T7** (resource bounds). Decoding any bytes, accepted or rejected,
ends with what it charged within the limits, what it built covered by
what it charged, and having read only a prefix of the input.

The bounds hold at every point, not only at the end: every state the
decoder passes through is where one of its steps ends (a value decoded,
at any depth, a byte read, a charge, a build), each step started from a
state within the invariant. Each is `SafeC` (`safe_decodeValue`,
`safe_readNat`, `safe_byte`, `safe_take`, `safeC_chargeNodes`,
`safeC_chargeAlloc`, `safeC_build`), so each ends within the limits with
what was built covered by what was charged: nothing is built before it is
charged. Nesting never passes the depth limit, the decoder's structural
argument (T6). -/
theorem decodeRoot_bounds (S : Schema) (w : Ty → Nat) (bs : Bytes) :
    Bounded S.limits bs (stateOf (decodeRoot S.limits.depth (rootCtx S w) { rest := bs })) := by
  obtain ⟨⟨a, b, c, d⟩, p, hp⟩ := safe_decodeRoot S.limits.depth (rootCtx S w) 0 0 { rest := bs }
    ⟨Nat.zero_le _, Nat.zero_le _, Nat.le_refl _, Nat.le_refl _⟩
  refine ⟨a, b, by omega, by omega, ?_⟩
  have := congrArg List.length hp
  simp at this
  omega

/-- What `decodePayload` accepts fits the limits. -/
theorem decodePayload_fits (S : Schema) (w : Ty → Nat) (bs : Bytes) (v : Val)
    (h : decodePayload S w bs = .ok v) :
    (rootUsage (rootCtx S w) (rootDepth S) v).1 ≤ S.limits.nodes ∧
      (rootUsage (rootCtx S w) (rootDepth S) v).2 ≤ S.limits.alloc := by
  simp only [decodePayload] at h
  split at h
  · rename_i v' s' hd
    split at h
    · simp only [Except.ok.injEq] at h
      subst h
      obtain ⟨-, -, n, a⟩ := decodeRoot_sound _ _ _ _ _ hd
      have := decodeRoot_bounds S w bs
      rw [hd] at this
      obtain ⟨n1, a1, -, -, -⟩ := this
      simp only [stateOf] at n1 a1
      simp only [rootDepth] at n a ⊢
      omega
    · simp at h
  · simp at h

end RinWire
