/-!
Mechanized specification of the TOPS Core algebra (`v1.0.0`) in pure Lean 4.
Zero `sorry`; standard axioms only (`propext`, `Classical.choice`, `Quot.sound`).
-/

namespace TopsCore

/-! ### Core vocabularies -/

/-- Raw execution outcome of a single layer run (`skip` is excluded from runs). -/
inductive Outcome
  | Passed
  | Failed
  | Vacuous
  | ToolMissing
  | ToolMismatch
  | NotEvaluated
  deriving DecidableEq, Repr

/-- Layer verdict emitted after aggregating runs and floor checks. -/
inductive Row
  | Pass
  | Fail
  | Skip
  | NotRun
  | NotReached
  | Vacuous
  | ToolMissing
  | ToolMismatch
  | NotEvaluated
  deriving DecidableEq, Repr

/-- Canonical law verdict (`ack` and `ratchet-held` are non-failing). -/
inductive LawResult
  | Allow
  | Ack
  | AckMissing
  | Refuse
  | NotEvaluated
  | RatchetHeld
  deriving DecidableEq, Repr

/-- Enforcement mode. -/
inductive Enforce
  | Hard
  | Ratchet
  | Advisory
  deriving DecidableEq, Repr

/-- Canonical exit codes under precedence `2 > 4 > 3 > 1 > 0`. -/
inductive ExitCode
  | Ok
  | GateFail
  | ConfigErr
  | EnvErr
  | CiRefusal
  deriving DecidableEq, Repr

def exitNum : ExitCode → Nat
  | .Ok => 0
  | .GateFail => 1
  | .ConfigErr => 2
  | .EnvErr => 3
  | .CiRefusal => 4

/-- Numeric precedence rank: `2 > 4 > 3 > 1 > 0`. -/
def exitRank : ExitCode → Nat
  | .Ok => 0
  | .GateFail => 1
  | .EnvErr => 2
  | .CiRefusal => 3
  | .ConfigErr => 4

/-! ### Layer outcome lattice -/

def toRow : Outcome → Row
  | .Passed => .Pass
  | .Failed => .Fail
  | .Vacuous => .Vacuous
  | .ToolMissing => .ToolMissing
  | .ToolMismatch => .ToolMismatch
  | .NotEvaluated => .NotEvaluated

/-- Worse of two outcomes: `Failed > ToolMismatch > ToolMissing > NotEvaluated > Vacuous > Passed`. -/
def outcomeRank : Outcome → Nat
  | .Passed => 0
  | .Vacuous => 1
  | .NotEvaluated => 2
  | .ToolMissing => 3
  | .ToolMismatch => 4
  | .Failed => 5

def worse (a b : Outcome) : Outcome :=
  if outcomeRank a ≥ outcomeRank b then a else b

def worstOf : List Outcome → Outcome
  | [] => .Passed
  | h :: t => worse h (worstOf t)

def runsVerdict (rs : List Outcome) : Row :=
  toRow (worstOf rs)

/-- Layer verdict over optional entries (`none` represents a skipped entry). -/
def activeRuns (entries : List (Option Outcome)) : List Outcome :=
  entries.filterMap id

def gateFloor : Row → Bool → Row
  | .Pass, true => .Fail
  | v, _ => v

def layerVerdict (rs : List Outcome) (floorMissed : Bool) : Row :=
  match rs with
  | [] => .NotRun
  | _ :: _ => gateFloor (runsVerdict rs) floorMissed

/-! ### Calendar dates and strict expiry -/

def isLeapYear (y : Nat) : Bool :=
  (y % 400 == 0) || ((y % 4 == 0) && (y % 100 != 0))

def daysInMonth (y m : Nat) : Nat :=
  match m with
  | 1 => 31
  | 2 => if isLeapYear y then 29 else 28
  | 3 => 31
  | 4 => 30
  | 5 => 31
  | 6 => 30
  | 7 => 31
  | 8 => 31
  | 9 => 30
  | 10 => 31
  | 11 => 30
  | 12 => 31
  | _ => 0

def validDate (y m d : Nat) : Bool :=
  (y ≥ 1) && (m ≥ 1) && (m ≤ 12) && (d ≥ 1) && (d ≤ daysInMonth y m)

def dateKey (y m d : Nat) : Nat :=
  y * 10000 + m * 100 + d

inductive Expiry
  | Valid (y m d : Nat)
  | Invalid
  deriving DecidableEq, Repr

/-- Strictly greater (`expires > today_utc`); invalid dates are never live. -/
def live : Expiry → Nat → Nat → Nat → Bool
  | .Invalid, _, _, _ => false
  | .Valid ey em ed, ty, tm, td =>
    if validDate ey em ed && validDate ty tm td then
      decide (dateKey ey em ed > dateKey ty tm td)
    else
      false

/-! ### Laws layer with X3 required semantics -/

structure LawEntry where
  result : LawResult
  required : Bool
  deriving DecidableEq, Repr

def lawEntryFails (e : LawEntry) : Bool :=
  match e.result with
  | .Refuse => true
  | .AckMissing => true
  | .NotEvaluated => e.required
  | .Allow => false
  | .Ack => false
  | .RatchetHeld => false

def lawsLayerX3 (entries : List LawEntry) : Row :=
  if entries.any lawEntryFails then .Fail else .Pass

/-! ### CI truthiness, 5-phase exit resolution, and join lattice -/

def asciiLowerChar (c : Char) : Char :=
  if 65 ≤ c.toNat && c.toNat ≤ 90 then Char.ofNat (c.toNat + 32) else c

def isFalseChars : List Char → Bool
  | [a, b, c, d, e] =>
    asciiLowerChar a == 'f' && asciiLowerChar b == 'a' &&
    asciiLowerChar c == 'l' && asciiLowerChar d == 's' && asciiLowerChar e == 'e'
  | _ => false

def ciTruthyChars : Option (List Char) → Bool
  | none => false
  | some [] => false
  | some ['0'] => false
  | some cs => !isFalseChars cs

def ciTruthy (s : Option String) : Bool :=
  ciTruthyChars (s.map String.toList)

/-- Precedence lattice join: `2 > 4 > 3 > 1 > 0`. -/
def joinExit (a b : ExitCode) : ExitCode :=
  if exitRank a ≥ exitRank b then a else b

/-- Normative 5-phase exit resolution. -/
def resolveExitCode
    (configOrLockErr : Bool)
    (ciMode : Bool)
    (dryRun : Bool)
    (scopeComplete : Bool)
    (baselineWrite : Bool)
    (envOrToolMissing : Bool)
    (gateOrLawFailed : Bool)
    (enforce : Enforce)
    (advisoryLive : Bool) : ExitCode :=
  if configOrLockErr then
    .ConfigErr
  else if ciMode && (dryRun || !scopeComplete || baselineWrite) then
    .CiRefusal
  else if envOrToolMissing then
    .EnvErr
  else
    match enforce with
    | .Advisory =>
      if !advisoryLive then
        .GateFail
      else
        .Ok
    | .Hard => if gateOrLawFailed then .GateFail else .Ok
    | .Ratchet => if gateOrLawFailed then .GateFail else .Ok

/-! ### Theorems -/

theorem worse_comm (a b : Outcome) : worse a b = worse b a := by
  cases a <;> cases b <;> rfl

theorem worse_assoc (a b c : Outcome) :
    worse (worse a b) c = worse a (worse b c) := by
  cases a <;> cases b <;> cases c <;> rfl

theorem worse_idem (a : Outcome) : worse a a = a := by
  cases a <;> rfl

theorem worst_append (a b : List Outcome) :
    worstOf (a ++ b) = worse (worstOf a) (worstOf b) := by
  induction a with
  | nil =>
    simp only [List.nil_append, worstOf]
    cases worstOf b <;> rfl
  | cons h t ih =>
    simp only [List.cons_append, worstOf, ih, worse_assoc]

theorem worst_skip_ignored (a b : List (Option Outcome)) :
    activeRuns (a ++ none :: b) = activeRuns (a ++ b) := by
  simp [activeRuns, List.filterMap_append]

theorem empty_layer_not_run (missed : Bool) :
    layerVerdict [] missed = .NotRun := by
  rfl

theorem is_leap_year_cases :
    isLeapYear 2024 = true ∧ isLeapYear 2025 = false ∧ isLeapYear 2026 = false ∧
    isLeapYear 1900 = false ∧ isLeapYear 2000 = true ∧
    validDate 2024 2 29 = true ∧ validDate 2025 2 29 = false ∧ validDate 2026 2 29 = false := by
  decide

theorem live_strict_gt (y m d : Nat) :
    live (.Valid y m d) y m d = false := by
  simp [live]

theorem live_invalid_false (ty tm td : Nat) :
    live .Invalid ty tm td = false := by
  rfl

theorem laws_layer_x3_refuse_fails (a b : List LawEntry) (req : Bool) :
    lawsLayerX3 (a ++ ⟨.Refuse, req⟩ :: b) = .Fail := by
  simp [lawsLayerX3, lawEntryFails]

theorem laws_layer_x3_ack_missing_fails (a b : List LawEntry) (req : Bool) :
    lawsLayerX3 (a ++ ⟨.AckMissing, req⟩ :: b) = .Fail := by
  simp [lawsLayerX3, lawEntryFails]

theorem laws_layer_x3_required_not_eval_fails (a b : List LawEntry) :
    lawsLayerX3 (a ++ ⟨.NotEvaluated, true⟩ :: b) = .Fail := by
  simp [lawsLayerX3, lawEntryFails]

theorem laws_layer_x3_optional_not_eval_ignored (a b : List LawEntry) :
    lawsLayerX3 (a ++ ⟨.NotEvaluated, false⟩ :: b) = lawsLayerX3 (a ++ b) := by
  simp [lawsLayerX3, lawEntryFails]

theorem laws_layer_x3_ack_non_failing (a b : List LawEntry) (req : Bool) :
    lawsLayerX3 (a ++ ⟨.Ack, req⟩ :: b) = lawsLayerX3 (a ++ b) := by
  simp [lawsLayerX3, lawEntryFails]

theorem laws_layer_x3_ratchet_held_non_failing (a b : List LawEntry) (req : Bool) :
    lawsLayerX3 (a ++ ⟨.RatchetHeld, req⟩ :: b) = lawsLayerX3 (a ++ b) := by
  simp [lawsLayerX3, lawEntryFails]

theorem laws_layer_x3_order_independent (a b : List LawEntry) :
    lawsLayerX3 (a ++ b) = lawsLayerX3 (b ++ a) := by
  simp [lawsLayerX3, Bool.or_comm]

theorem resolve_exit_precedence_2_over_4
    (dryRun scopeComplete baselineWrite envErr gateFail : Bool) (enf : Enforce) (advLive : Bool) :
    resolveExitCode true true dryRun scopeComplete baselineWrite envErr gateFail enf advLive = .ConfigErr := by
  rfl

theorem resolve_exit_precedence_4_over_3
    (envErr gateFail : Bool) (enf : Enforce) (advLive : Bool) :
    resolveExitCode false true true true false envErr gateFail enf advLive = .CiRefusal := by
  rfl

theorem resolve_exit_tool_missing_is_3
    (gateFail : Bool) (enf : Enforce) (advLive : Bool) :
    resolveExitCode false false false true false true gateFail enf advLive = .EnvErr := by
  rfl

theorem resolve_exit_lock_mismatch_is_2
    (ciMode dryRun scopeComplete baselineWrite envErr gateFail : Bool) (enf : Enforce) (advLive : Bool) :
    resolveExitCode true ciMode dryRun scopeComplete baselineWrite envErr gateFail enf advLive = .ConfigErr := by
  rfl

theorem resolve_exit_expired_advisory_is_1 (gateFail : Bool) :
    resolveExitCode false false false true false false gateFail .Advisory false = .GateFail := by
  rfl

theorem resolve_exit_advisory_only_masks_1
    (gateFail : Bool) :
    resolveExitCode false false false true false false gateFail .Advisory true = .Ok ∧
    resolveExitCode false true true true false false gateFail .Advisory true = .CiRefusal ∧
    resolveExitCode false false false true false true gateFail .Advisory true = .EnvErr ∧
    resolveExitCode true false false true false false gateFail .Advisory true = .ConfigErr := by
  cases gateFail <;> decide

theorem join_comm (a b : ExitCode) : joinExit a b = joinExit b a := by
  cases a <;> cases b <;> rfl

theorem join_assoc (a b c : ExitCode) :
    joinExit (joinExit a b) c = joinExit a (joinExit b c) := by
  cases a <;> cases b <;> cases c <;> rfl

theorem join_idem (a : ExitCode) : joinExit a a = a := by
  cases a <;> rfl

theorem join_2_beats_4 : joinExit .ConfigErr .CiRefusal = .ConfigErr := by
  rfl

theorem ci_truthy_spec :
    ciTruthyChars none = false ∧
    ciTruthyChars (some []) = false ∧
    ciTruthyChars (some ['0']) = false ∧
    ciTruthyChars (some ['f', 'a', 'l', 's', 'e']) = false ∧
    ciTruthyChars (some ['F', 'A', 'L', 'S', 'E']) = false ∧
    ciTruthyChars (some ['t', 'r', 'u', 'e']) = true ∧
    ciTruthyChars (some ['1']) = true ∧
    ciTruthyChars (some ['y', 'e', 's']) = true ∧
    ciTruthyChars (some ['g', 'i', 't', 'h', 'u', 'b']) = true := by
  decide

end TopsCore
