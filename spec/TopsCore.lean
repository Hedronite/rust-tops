/-!
Spec of three cargo-tops decisions and of the laws-layer aggregator, in pure
Lean 4. The Rust is bound to it only through `conformance/tops_core.json`,
which `spec/Gen.lean` writes and the Rust tests replay.

Rust counterparts:

* `Outcome`: `steps::Outcome`.
* `Row`: the strings `runs_verdict` and `layer_verdict` return in
  `gate/judge.rs`.
* `Expiry`: `Exemption::expires` plus `steps::valid_expiry`. `Valid day` is a
  real day; `Invalid` is a string `valid_expiry` rejects.
* `live`: `Exemption::live`.
* `laws_layer`: the pass rule of the `laws` layer.

Every theorem binds its variables and is proved by induction or case split.
-/

namespace TopsCore

/-- The outcome of one run. -/
inductive Outcome
  | Passed
  | Failed
  | ToolMissing
  | ToolMismatch
  | Vacuous
  deriving DecidableEq, Repr

/-- The row a verdict names. -/
inductive Row
  | Pass
  | Fail
  | ToolMissing
  | ToolMismatch
  | Vacuous
  | NotRun
  deriving DecidableEq, Repr

/-- An exemption's expiry: a day number, or a string that is not a real day. -/
inductive Expiry
  | Valid (day : Nat)
  | Invalid
  deriving DecidableEq, Repr

/-! ### Decisions -/

def to_row : Outcome → Row
  | .Passed => .Pass
  | .Failed => .Fail
  | .ToolMissing => .ToolMissing
  | .ToolMismatch => .ToolMismatch
  | .Vacuous => .Vacuous

/-- `Fail > ToolMissing > ToolMismatch > Vacuous > Pass`. `NotRun` is never
returned by `runs_verdict`; it ranks 0 so the function is total. -/
def rank : Row → Nat
  | .Pass => 0
  | .Vacuous => 1
  | .ToolMismatch => 2
  | .ToolMissing => 3
  | .Fail => 4
  | .NotRun => 0

/-- The worse of two outcomes. -/
def worse : Outcome → Outcome → Outcome
  | .Failed, _ => .Failed
  | .Passed, b => b
  | .ToolMissing, .Failed => .Failed
  | .ToolMissing, _ => .ToolMissing
  | .ToolMismatch, .Failed => .Failed
  | .ToolMismatch, .ToolMissing => .ToolMissing
  | .ToolMismatch, _ => .ToolMismatch
  | .Vacuous, .Passed => .Vacuous
  | .Vacuous, b => b

/-- The worst outcome of a list of runs. The empty list is `Passed`. -/
def worst_of : List Outcome → Outcome
  | [] => .Passed
  | h :: t => worse h (worst_of t)

def runs_verdict (rs : List Outcome) : Row :=
  to_row (worst_of rs)

/-- A passing row still fails when a floor or the survivor maximum was missed. -/
def gate : Row → Bool → Row
  | .Pass, true => .Fail
  | v, _ => v

def layer_verdict : List Outcome → Bool → Row
  | [], _ => .NotRun
  | h :: t, missed => gate (runs_verdict (h :: t)) missed

/-- Strictly after `today`. An invalid date never counts. -/
def live : Expiry → Nat → Bool
  | .Invalid, _ => false
  | .Valid day, today => decide (day > today)

/-! ### Laws aggregator -/

/-- What one law of the pack came to. -/
inductive LawResult
  | Refuse
  | Ack
  | Allow
  | NotEvaluated
  deriving DecidableEq, Repr

/-- The results the layer judges. -/
def judged (rs : List LawResult) : List LawResult :=
  rs.filter (fun r => decide (r ≠ .NotEvaluated))

/-- The results the layer reports as not checked. -/
def reported (rs : List LawResult) : List LawResult :=
  rs.filter (fun r => decide (r = .NotEvaluated))

/-- The layer fails when an evaluated law refuses, and passes otherwise. The
empty list passes. -/
def laws_layer : List LawResult → Row
  | [] => .Pass
  | .Refuse :: _ => .Fail
  | .Ack :: t => laws_layer t
  | .Allow :: t => laws_layer t
  | .NotEvaluated :: t => laws_layer t

/-! ### Proof helpers -/

theorem worse_comm (a b : Outcome) : worse a b = worse b a := by
  cases a <;> cases b <;> rfl

theorem worse_assoc (a b c : Outcome) :
    worse (worse a b) c = worse a (worse b c) := by
  cases a <;> cases b <;> cases c <;> rfl

theorem worse_passed (a b : Outcome) (h : worse a b = .Passed) :
    a = .Passed ∧ b = .Passed := by
  cases a <;> cases b <;> first | exact ⟨rfl, rfl⟩ | cases h

theorem worst_append (a b : List Outcome) :
    worst_of (a ++ b) = worse (worst_of a) (worst_of b) := by
  induction a with
  | nil => rfl
  | cons h t ih => simp only [List.cons_append, worst_of, ih, worse_assoc]

theorem worst_failed (rs : List Outcome) (h : Outcome.Failed ∈ rs) :
    worst_of rs = .Failed := by
  induction rs with
  | nil => cases h
  | cons o t ih =>
    cases h with
    | head => rfl
    | tail _ ht =>
      simp only [worst_of, ih ht]
      cases o <;> rfl

theorem worst_passed (rs : List Outcome) (h : worst_of rs = .Passed) :
    ∀ r ∈ rs, r = .Passed := by
  induction rs with
  | nil =>
    intro r hr
    cases hr
  | cons o t ih =>
    have split := worse_passed o (worst_of t) h
    intro r hr
    cases hr with
    | head => exact split.1
    | tail _ ht => exact ih split.2 r ht

theorem refuse_iff_fail (rs : List LawResult) :
    laws_layer rs = if LawResult.Refuse ∈ rs then .Fail else .Pass := by
  induction rs with
  | nil => rfl
  | cons r t ih => cases r <;> simp [laws_layer, ih]

/-! ### C1 to C5 -/

/-- C1: a failed run fails the layer. -/
theorem fail_outranks_all (rs : List Outcome) (h : Outcome.Failed ∈ rs) :
    runs_verdict rs = .Fail := by
  simp only [runs_verdict, worst_failed rs h, to_row]

/-- C2: a missing layer is never green. Green needs a run, every run `Passed`,
and no floor or survivor maximum missed. -/
theorem green_needs_every_run (rs : List Outcome) (missed : Bool)
    (h : layer_verdict rs missed = .Pass) :
    rs ≠ [] ∧ (∀ r ∈ rs, r = .Passed) ∧ missed = false := by
  cases rs with
  | nil => cases h
  | cons o t =>
    have split : worst_of (o :: t) = .Passed ∧ missed = false := by
      simp only [layer_verdict, runs_verdict] at h
      revert h
      generalize worst_of (o :: t) = w
      intro h
      cases w <;> cases missed <;> first | exact ⟨rfl, rfl⟩ | cases h
    exact ⟨List.cons_ne_nil o t, worst_passed (o :: t) split.1, split.2⟩

/-- C3: the order of the runs does not change the verdict. -/
theorem order_does_not_matter (a b : List Outcome) :
    runs_verdict (a ++ b) = runs_verdict (b ++ a) := by
  simp only [runs_verdict, worst_append, worse_comm (worst_of a)]

/-- C4: one more run never makes the verdict better. -/
theorem more_runs_never_better (r : Outcome) (rs : List Outcome) :
    rank (runs_verdict (r :: rs)) ≥ rank (runs_verdict rs) := by
  simp only [runs_verdict, worst_of]
  generalize worst_of rs = v
  cases r <;> cases v <;> decide

/-- C5: an expired exemption covers nothing; an invalid date is expired. -/
theorem expired_covers_nothing (e : Expiry) (today : Nat) (h : live e today = true) :
    ∃ day, e = .Valid day ∧ day > today := by
  cases e with
  | Invalid => cases h
  | Valid day => exact ⟨day, rfl, of_decide_eq_true h⟩

/-! ### LA1 to LA5 -/

/-- LA1: any `Refuse` fails the layer. -/
theorem any_refuse_fails (rs : List LawResult) (h : LawResult.Refuse ∈ rs) :
    laws_layer rs = .Fail := by
  simp only [refuse_iff_fail, ite_eq_left h]

/-- LA2: `Ack` never fails: adding one anywhere changes nothing. -/
theorem ack_never_fails (a b : List LawResult) :
    laws_layer (a ++ .Ack :: b) = laws_layer (a ++ b) := by
  simp [refuse_iff_fail]

/-- LA3: append order does not matter. -/
theorem append_order_does_not_matter (a b : List LawResult) :
    laws_layer (a ++ b) = laws_layer (b ++ a) := by
  simp only [refuse_iff_fail, List.mem_append, or_comm]

/-- LA4: with no `Refuse` the layer passes. -/
theorem no_refuse_passes (rs : List LawResult) (h : LawResult.Refuse ∉ rs) :
    laws_layer rs = .Pass := by
  simp only [refuse_iff_fail, ite_eq_right h]

/-- LA5: `NotEvaluated` is reported and never judged. Every result is in
exactly one of the two lists, and the verdict reads only the judged one. -/
theorem not_evaluated_is_reported_never_judged (rs : List LawResult) :
    (∀ r, r ∈ reported rs ↔ r ∈ rs ∧ r = .NotEvaluated) ∧
    (∀ r, r ∈ judged rs ↔ r ∈ rs ∧ r ≠ .NotEvaluated) ∧
    (reported rs).length + (judged rs).length = rs.length ∧
    laws_layer rs = laws_layer (judged rs) := by
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro r
    simp [reported]
  · intro r
    simp [judged]
  · induction rs with
    | nil => rfl
    | cons r t ih =>
      cases r <;> simp [reported, judged] at ih ⊢ <;> omega
  · simp [refuse_iff_fail, judged]

end TopsCore
