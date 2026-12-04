import RinWire.Descriptor
import RinWire.Proofs.Payload

/-!
# T8: descriptors

`desc` is injective on well-formed schemas, so equal descriptors mean
equal schemas: a schema's value conforms to the meta-schema (at a depth
that depends on the schema), T5's argument makes the encoding injective
on conforming values, and `valSchema` reads every schema back from its
value. `wfCheck` is sound: a schema it accepts is `WF`. That it accepts
every `WF` schema isn't proved; a receiver never runs it, and CI runs it
on Rin's descriptors, which it accepts.
-/

namespace RinWire

/-! ## Reading back -/

mutual
theorem valTy_tyVal : (t : Ty) → valTy (tyVal t) = some t
  | .nat _ | .bool | .char | .bits32 | .str | .span | .symbol _ | .ref _ => by simp [tyVal, valTy]
  | .seq t => by simp [tyVal, valTy, valTy_tyVal t]
  | .opt t => by simp [tyVal, valTy, valTy_tyVal t]
  | .box t => by simp [tyVal, valTy, valTy_tyVal t]
  | .prod ts => by simp [tyVal, valTy, valTyList_tyListVal ts]
  | .sum ts => by simp [tyVal, valTy, valTyList_tyListVal ts]

theorem valTyList_tyListVal : (ts : List Ty) → valTyList (tyListVal ts) = some ts
  | [] => by simp [tyListVal, valTyList]
  | t :: ts => by simp [tyListVal, valTyList, valTy_tyVal t, valTyList_tyListVal ts]
end

theorem mapM_map_some {α β : Type} (f : α → β) (g : β → Option α) (hg : ∀ x, g (f x) = some x) :
    ∀ l : List α, (l.map f).mapM g = some l
  | [] => rfl
  | x :: l => by simp [hg x, mapM_map_some f g hg l]

theorem valSchema_schemaVal (S : Schema) : valSchema (schemaVal S) = some S := by
  have h1 := mapM_map_some namedVal valNamed (fun p => by simp [namedVal, valNamed, valTy_tyVal]) S.types
  have h2 := mapM_map_some tableVal valTable
    (fun p => by simp [tableVal, valTable, mapM_map_some Val.str valStr (fun _ => rfl)]) S.tables
  simp [schemaVal, valSchema, h1, h2, valTy_tyVal]

theorem schemaVal_inj {S1 S2 : Schema} (h : schemaVal S1 = schemaVal S2) : S1 = S2 := by
  have := valSchema_schemaVal S1
  rw [h, valSchema_schemaVal] at this
  exact (Option.some.inj this).symm

/-! ## `wfCheck` is sound -/

theorem nameCheck_sound {n : Bytes} (h : nameCheck n = true) : NameOk n := by
  simpa [nameCheck, NameOk] using h

mutual
theorem tyCheck_sound (S : Schema) : (t : Ty) → tyCheck S t = true → TyOk S t
  | .nat _, h => .nat (by simpa [tyCheck] using h)
  | .bool, _ => .bool
  | .char, _ => .char
  | .bits32, _ => .bits32
  | .str, _ => .str
  | .span, _ => .span
  | .symbol _, h => .symbol (by simpa [tyCheck] using h)
  | .seq t, h => .seq (tyCheck_sound S t (by simpa [tyCheck] using h))
  | .opt t, h => .opt (tyCheck_sound S t (by simpa [tyCheck] using h))
  | .box t, h => .box (tyCheck_sound S t (by simpa [tyCheck] using h))
  | .prod ts, h => by
    simp only [tyCheck, Bool.and_eq_true, decide_eq_true_eq] at h
    exact .prod (tyListCheck_sound S ts h.1) h.2
  | .sum ts, h => by
    simp only [tyCheck, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨h1, h2⟩, h3⟩ := h
    exact .sum (tyListCheck_sound S ts h1) (by intro e; subst e; simp at h2) h3
  | .ref _, h => .ref (by simpa [tyCheck] using h)

theorem tyListCheck_sound (S : Schema) : (ts : List Ty) → tyListCheck S ts = true → ∀ t ∈ ts, TyOk S t
  | [], _ => by simp
  | t :: ts, h => by
    simp only [tyListCheck, Bool.and_eq_true] at h
    have h1 := tyCheck_sound S t h.1
    have h2 := tyListCheck_sound S ts h.2
    intro u hu
    simp only [List.mem_cons] at hu
    rcases hu with rfl | hu
    · exact h1
    · exact h2 u hu
end

/-- **T8** (`wfCheck` is sound). -/
theorem wfCheck_sound {S : Schema} (h : wfCheck S = true) : WF S := by
  simp only [wfCheck, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq] at h
  obtain ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨hty, htb⟩, htyl⟩, htbl⟩, hroot⟩, hshape⟩, hn0⟩, hn1⟩, hd0⟩, hd1⟩, ha⟩ := h
  refine ⟨fun p hp => ?_, fun p hp => ?_, htyl, htbl, tyCheck_sound S _ hroot, hshape, ⟨hn0, hn1⟩,
    ⟨hd0, hd1⟩, ha⟩
  · have := hty p hp
    exact ⟨nameCheck_sound this.1, tyCheck_sound S _ this.2⟩
  · have := htb p hp
    exact ⟨nameCheck_sound this.1.1, this.1.2, fun n hn => nameCheck_sound (this.2 n hn)⟩

/-- The meta-schema is well formed. -/
theorem metaSchema_wf : WF metaSchema := wfCheck_sound (by decide)

/-! ## A well-formed schema's value conforms -/

section
variable (c : Ctx) (d : Nat)
theorem conforms_str_succ (bs : Bytes) :
    conforms c (d + 1) .str (.str bs) = (decide (bs.length ≤ natLimit) && validUtf8 bs) := rfl
theorem conforms_nat_succ (m n : Nat) :
    conforms c (d + 1) (.nat m) (.nat n) = (decide (n ≤ m) && decide (n ≤ natLimit)) := rfl
theorem conforms_seq_succ (u : Ty) (vs : List Val) :
    conforms c (d + 1) (.seq u) (.seq vs) = (decide (vs.length ≤ natLimit) && vs.all (conforms c d u)) := rfl
theorem conforms_prod_succ (us : List Ty) (vs : List Val) :
    conforms c (d + 1) (.prod us) (.prod vs) = allTwo (conforms c d) us vs := rfl
end

mutual
/-- The depth at which `tyVal t` conforms as a `ty`. -/
def tyDepth : Ty → Nat
  | .seq t | .opt t | .box t => tyDepth t + 2
  | .prod ts | .sum ts => tyListDepth ts + 3
  | .nat _ | .bool | .char | .bits32 | .str | .span | .symbol _ | .ref _ => 3

def tyListDepth : List Ty → Nat
  | [] => 0
  | t :: ts => tyDepth t + tyListDepth ts
end

theorem tyListVal_length : (ts : List Ty) → (tyListVal ts).length = ts.length
  | [] => rfl
  | _ :: ts => by simp [tyListVal, tyListVal_length ts]

mutual
theorem tyVal_conforms (c : Ctx) (hc : c.schema = metaSchema) (S : Schema)
    (hty : S.types.length ≤ natLimit) (htb : S.tables.length ≤ natLimit) :
    (t : Ty) → TyOk S t → ∀ d, tyDepth t ≤ d → conforms c d (.ref 0) (tyVal t) = true
  | .nat _, .nat h, d, hd | .symbol _, .symbol h, d, hd | .ref _, .ref h, d, hd => by
    obtain ⟨e, rfl⟩ : ∃ e, d = e + 3 := ⟨d - 3, by simp [tyDepth] at hd; omega⟩
    simp [natLimit] at hty htb
    simp [conforms, conformsStep, hc, metaSchema, Schema.type?, tyMeta, tyVal, natLimit] at h ⊢
    exact decide_eq_true (by omega)
  | .bool, _, d, hd | .char, _, d, hd | .bits32, _, d, hd | .str, _, d, hd | .span, _, d, hd => by
    obtain ⟨e, rfl⟩ : ∃ e, d = e + 3 := ⟨d - 3, by simp [tyDepth] at hd; omega⟩
    simp [conforms, conformsStep, hc, metaSchema, Schema.type?, tyMeta, tyVal, natLimit, allTwo]
  | .seq t, .seq h, d, hd | .opt t, .opt h, d, hd | .box t, .box h, d, hd => by
    obtain ⟨e, rfl⟩ : ∃ e, d = e + 2 := ⟨d - 2, by simp [tyDepth] at hd; omega⟩
    have := tyVal_conforms c hc S hty htb t h e (by simp [tyDepth] at hd; omega)
    simp [conforms, conformsStep, hc, metaSchema, Schema.type?, tyMeta, tyVal, natLimit] at this ⊢
    exact this
  | .prod ts, .prod h hl, d, hd | .sum ts, .sum h _ hl, d, hd => by
    obtain ⟨e, rfl⟩ : ∃ e, d = e + 3 := ⟨d - 3, by simp [tyDepth] at hd; omega⟩
    have := tyListVal_conforms c hc S hty htb ts h e (by simp [tyDepth] at hd; omega)
    simp only [List.all_eq_true] at this
    simp [conforms, conformsStep, hc, metaSchema, Schema.type?, tyMeta, tyVal, natLimit, tyListVal_length] at hl ⊢
    exact ⟨hl, this⟩

theorem tyListVal_conforms (c : Ctx) (hc : c.schema = metaSchema) (S : Schema)
    (hty : S.types.length ≤ natLimit) (htb : S.tables.length ≤ natLimit) : (ts : List Ty) → (∀ t ∈ ts, TyOk S t) → ∀ d, tyListDepth ts ≤ d →
    (tyListVal ts).all (conforms c d (.ref 0)) = true
  | [], _, _, _ => rfl
  | t :: ts, h, d, hd => by
    have h1 := tyVal_conforms c hc S hty htb t (h t (by simp)) d (by simp [tyListDepth] at hd; omega)
    have h2 := tyListVal_conforms c hc S hty htb ts (fun u hu => h u (by simp [hu])) d (by simp [tyListDepth] at hd; omega)
    simp [tyListVal, h1, h2]
end

theorem le_sum_of_mem {α : Type} (f : α → Nat) : ∀ {l : List α} {x : α}, x ∈ l → f x ≤ (l.map f).sum
  | _ :: l, x, h => by
    simp only [List.mem_cons] at h
    rcases h with rfl | h
    · simp
    · have := le_sum_of_mem f h; simp; omega

/-- A depth at which a schema's value conforms. -/
def schemaDepth (S : Schema) : Nat := (S.types.map (tyDepth ·.2)).sum + tyDepth S.root + 4

theorem schemaVal_conforms (c : Ctx) (hc : c.schema = metaSchema) (S : Schema) (hS : WF S)
    (d : Nat) (hd : schemaDepth S ≤ d) : rootConforms c (d + 1) (schemaVal S) = true := by
  have hc' : ({ c with txt := [] } : Ctx).schema = metaSchema := hc
  have hroot := tyVal_conforms _ hc' S hS.typesLen hS.tablesLen S.root hS.root d (by simp [schemaDepth] at hd; omega)
  obtain ⟨e, rfl⟩ : ∃ e, d = e + 4 := ⟨d - 4, by simp [schemaDepth] at hd; omega⟩
  have htypes : ∀ p ∈ S.types, conforms { c with txt := [] } (e + 2) (.ref 0) (tyVal p.2) = true :=
    fun p hp => tyVal_conforms _ hc' S hS.typesLen hS.tablesLen p.2 (hS.types p hp).2 _
      (by have := le_sum_of_mem (tyDepth ·.2) hp; simp [schemaDepth] at hd; omega)
  have hn := hS.nodes; have hdp := hS.depth; have ha := hS.alloc
  have htl := hS.typesLen; have hbl := hS.tablesLen
  simp only [rootConforms, hc, metaSchema, metaRoot, rootShape, schemaVal, valShape, allTwo,
    show e + 4 = (e + 3) + 1 from rfl, show e + 3 = (e + 2) + 1 from rfl, show e + 2 = (e + 1) + 1 from rfl,
    conforms_str_succ, conforms_seq_succ, conforms_prod_succ, conforms_nat_succ, List.all_map,
    Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq, Function.comp_def, namedVal, tableVal,
    List.length_map, and_true, List.length_nil]
  rw [hc] at hroot
  have nm : ∀ n : Bytes, NameOk n → n.length ≤ natLimit ∧ validUtf8 n = true := fun n h => ⟨h.2, h.1⟩
  refine ⟨⟨Nat.zero_le _, rfl⟩, ⟨htl, fun p hp => ⟨nm _ (hS.types p hp).1, ?_⟩⟩,
    ⟨hbl, fun p hp => ⟨nm _ (hS.tables p hp).1, (hS.tables p hp).2.1, fun n hn => nm _ ((hS.tables p hp).2.2 n hn)⟩⟩,
    hroot, ⟨hn.2, hn.2⟩, ⟨hdp.2, hdp.2⟩, ha, ha⟩
  have := htypes p hp
  rw [hc] at this
  exact this

/-- **T8** (descriptor). Well-formed schemas with equal descriptors are
equal. -/
theorem desc_inj {S1 S2 : Schema} (h1 : WF S1) (h2 : WF S2) (he : desc S1 = desc S2) : S1 = S2 := by
  let c : Ctx := rootCtx metaSchema (fun _ => 0)
  let d := schemaDepth S1 + schemaDepth S2
  exact schemaVal_inj (root_inj c (d + 1) _ _
    (schemaVal_conforms c rfl S1 h1 d (by omega)) (schemaVal_conforms c rfl S2 h2 d (by omega)) he)

end RinWire
