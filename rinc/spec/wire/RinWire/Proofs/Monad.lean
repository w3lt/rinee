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
