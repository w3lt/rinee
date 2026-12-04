import RinWire.Frame

/-!
# T9: frames

`unframe r` accepts exactly the frames with header `r` within the size
limits, and returns their body. Which check fails first, and so which
error a bad frame gets, is `unframe`'s definition: §10.1's order.
-/

namespace RinWire

theorem encU32_length (n : Nat) : (encU32 n).length = 4 := rfl

theorem magic_length : magic.length = 4 := rfl

theorem framePre_length (h : Header) (body : Bytes) :
    (framePre h body).length = 24 + h.desc.length + body.length := by
  simp [framePre, magic_length, encU32_length, h.compilerLen]; omega

theorem frame_length (h : Header) (body : Bytes) :
    (frame h body).length = 28 + h.desc.length + body.length := by
  simp [frame, framePre_length, encU32_length]; omega

/-- The CRC's check value, by kernel computation. -/
theorem crc32c_check : crc32c [0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39] = 0xE3069283 := by
  decide +kernel

theorem framePre_eq (h : Header) (body : Bytes) :
    framePre h body = magic ++ (encU32 h.algorithm ++ (h.compiler ++ (h.desc ++ body))) := by
  simp [framePre]

/-- **T9** (round trip). A frame within the size limits, sent with the
header the receiver expects, yields its body. -/
theorem unframe_frame (r : Header) (body : Bytes)
    (hs : minFrame ≤ (frame r body).length ∧ (frame r body).length ≤ maxFrame) :
    unframe r (frame r body) = .ok body := by
  have hl := frame_length r body
  have hp := framePre_length r body
  have hc := r.compilerLen
  have f1 : (frame r body).take 4 = magic := by
    rw [frame, framePre_eq, List.append_assoc]; exact List.take_left' rfl
  have f2 : (frame r body).take ((frame r body).length - 4) = framePre r body := by
    rw [show (frame r body).length - 4 = (framePre r body).length by omega, frame]; exact List.take_left' rfl
  have f3 : (frame r body).drop ((frame r body).length - 4) = encU32 (crc32c (framePre r body)) := by
    rw [show (frame r body).length - 4 = (framePre r body).length by omega, frame]; exact List.drop_left' rfl
  have f4 : (framePre r body).drop 4 = encU32 r.algorithm ++ (r.compiler ++ (r.desc ++ body)) := by
    rw [framePre_eq]; exact List.drop_left' rfl
  have f5 : (encU32 r.algorithm ++ (r.compiler ++ (r.desc ++ body))).take 4 = encU32 r.algorithm :=
    List.take_left' rfl
  have f6 : ((encU32 r.algorithm ++ (r.compiler ++ (r.desc ++ body))).drop 4).take 16 = r.compiler := by
    rw [List.drop_left' (encU32_length _)]; exact List.take_left' hc
  have f7 : (encU32 r.algorithm ++ (r.compiler ++ (r.desc ++ body))).drop 20 = r.desc ++ body := by
    rw [← List.append_assoc]; exact List.drop_left' (by simp [encU32_length, hc])
  simp only [unframe, f1, f2, f3, f4, f5, f6, f7, List.take_left', List.drop_left', ne_eq, not_true_eq_false,
    ite_false]
  have : ¬ ((frame r body).length < minFrame ∨ maxFrame < (frame r body).length) := by omega
  simp [this]

/-- **T9** (soundness). Whatever `unframe r` accepts is the frame of its
body with header `r`, within the size limits. -/
theorem unframe_sound (r : Header) (bs body : Bytes) (h : unframe r bs = .ok body) :
    bs = frame r body ∧ minFrame ≤ bs.length ∧ bs.length ≤ maxFrame := by
  simp only [unframe] at h
  split at h; · simp at h
  rename_i hlen
  split at h; · simp at h
  rename_i hmagic
  split at h; · simp at h
  rename_i hcrc
  split at h; · simp at h
  rename_i halg
  split at h; · simp at h
  rename_i hcomp
  split at h; · simp at h
  rename_i hdesc
  simp only [Except.ok.injEq] at h
  simp only [not_or, Nat.not_lt, ne_eq, Decidable.not_not] at hlen hmagic hcrc halg hcomp hdesc
  refine ⟨?_, hlen.1, hlen.2⟩
  have e1 : (bs.take (bs.length - 4)).take 4 = magic := by
    rw [List.take_take, Nat.min_eq_left (by unfold minFrame at hlen; omega)]; exact hmagic
  generalize hP : bs.take (bs.length - 4) = P at *
  generalize hR : P.drop 4 = R at *
  generalize hD : R.drop 20 = D at *
  have a := (List.take_append_drop 4 R).symm
  have b := (List.take_append_drop 16 (R.drop 4)).symm
  have c := (List.take_append_drop r.desc.length D).symm
  have d : (R.drop 4).drop 16 = D := by rw [← hD, List.drop_drop]
  rw [halg] at a; rw [hcomp, d] at b; rw [hdesc, h] at c
  have eR : R = encU32 r.algorithm ++ (r.compiler ++ (r.desc ++ body)) := by rw [a, b, c]
  have eP : P = framePre r body := by
    rw [framePre_eq, ← eR, ← e1, ← hR, List.take_append_drop]
  calc bs = bs.take (bs.length - 4) ++ bs.drop (bs.length - 4) := (List.take_append_drop _ _).symm
    _ = frame r body := by rw [hP, hcrc, eP, frame]

end RinWire
