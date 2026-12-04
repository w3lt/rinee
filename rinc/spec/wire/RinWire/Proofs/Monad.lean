import RinWire.Conform

/-!
# Stepping through the decoder's monad
-/

namespace RinWire

variable {α β : Type}

@[simp] theorem bind_apply (x : M α) (f : α → M β) (c : Ctx) (s : St) :
    (x >>= f) c s = (match x c s with | .ok a s' => f a c s' | .err e s' => .err e s') := rfl

@[simp] theorem pure_apply (a : α) (c : Ctx) (s : St) : (pure a : M α) c s = .ok a s := rfl

@[simp] theorem fail_apply (e : Err) (c : Ctx) (s : St) : (fail e : M α) c s = .err e s := rfl

@[simp] theorem ctx_apply (c : Ctx) (s : St) : ctx c s = .ok c s := rfl

@[simp] theorem left_apply (c : Ctx) (s : St) : left c s = .ok s.rest.length s := rfl

@[simp] theorem withTxt_apply (t : Bytes) (x : M α) (c : Ctx) (s : St) :
    withTxt t x c s = x { c with txt := t } s := rfl

@[simp] theorem build_apply (n a : Nat) (c : Ctx) (s : St) :
    build n a c s = .ok () { s with builtNodes := s.builtNodes + n, builtAlloc := s.builtAlloc + a } := rfl

theorem byte_cons (b : UInt8) (r : Bytes) (c : Ctx) (s : St) (h : s.rest = b :: r) :
    byte c s = .ok b { s with rest := r } := by
  simp [byte, h]

theorem toNat_toUInt8 (n : Nat) : n.toUInt8.toNat = n % 256 := by
  simp [Nat.toUInt8]

end RinWire

namespace RinWire

variable {α β : Type}

theorem bind_eq_ok {x : M α} {f : α → M β} {c : Ctx} {s s'' : St} {b : β} :
    (x >>= f) c s = .ok b s'' ↔ ∃ a s', x c s = .ok a s' ∧ f a c s' = .ok b s'' := by
  simp only [bind_apply]
  cases x c s with
  | ok a s' => simp only; exact ⟨fun h => ⟨a, s', rfl, h⟩, fun ⟨_, _, h1, h2⟩ => by cases h1; exact h2⟩
  | err e s' => simp

theorem pure_eq_ok {a b : α} {c : Ctx} {s s' : St} : (pure a : M α) c s = .ok b s' ↔ a = b ∧ s = s' := by
  simp

theorem byte_eq_ok {c : Ctx} {s s' : St} {b : UInt8} :
    byte c s = .ok b s' ↔ s.rest = b :: s'.rest ∧ s' = { s with rest := s'.rest } := by
  obtain ⟨rest, n, a, bn, ba⟩ := s
  cases rest with
  | nil => simp [byte]
  | cons x r =>
    simp only [byte, Res.ok.injEq, List.cons.injEq]
    constructor
    · rintro ⟨rfl, rfl⟩; simp
    · rintro ⟨⟨rfl, h⟩, h'⟩; subst h; exact ⟨rfl, h'.symm⟩

theorem take_eq_ok {c : Ctx} {s s' : St} {n : Nat} {bs : Bytes} :
    take n c s = .ok bs s' ↔ n ≤ s.rest.length ∧ bs = s.rest.take n ∧ s' = { s with rest := s.rest.drop n } := by
  simp only [take]
  split
  · simp_all [eq_comm]
  · simp only [reduceCtorEq, false_iff]; omega

theorem chargeNodes_eq_ok {c : Ctx} {s s' : St} {k : Nat} {u : Unit} :
    chargeNodes k c s = .ok u s' ↔ s.nodes + k ≤ c.limits.nodes ∧ s' = { s with nodes := s.nodes + k } := by
  simp only [chargeNodes]
  split
  · simp_all [eq_comm]
  · simp only [reduceCtorEq, false_iff]; omega

theorem chargeAlloc_eq_ok {c : Ctx} {s s' : St} {k : Nat} {u : Unit} :
    chargeAlloc k c s = .ok u s' ↔ s.alloc + k ≤ c.limits.alloc ∧ s' = { s with alloc := s.alloc + k } := by
  simp only [chargeAlloc]
  split
  · simp_all [eq_comm]
  · simp only [reduceCtorEq, false_iff]; omega

theorem build_eq_ok {c : Ctx} {s s' : St} {n a : Nat} {u : Unit} :
    build n a c s = .ok u s' ↔ s' = { s with builtNodes := s.builtNodes + n, builtAlloc := s.builtAlloc + a } := by
  simp [eq_comm]

theorem fail_ne_ok {e : Err} {c : Ctx} {s s' : St} {a : α} : (fail e : M α) c s ≠ .ok a s' := by
  simp

theorem ite_eq_ok {p : Prop} [Decidable p] {x y : M α} {c : Ctx} {s s' : St} {a : α} :
    (if p then x else y) c s = .ok a s' ↔ (p ∧ x c s = .ok a s') ∨ (¬ p ∧ y c s = .ok a s') := by
  by_cases hp : p <;> simp [hp]

end RinWire
