import Lean.Data.Json
import TopsCore
import Laws

/-!
Writes the two corpora into the directory named by the one argument:
`tops_core.json` from `spec/TopsCore.lean` and `laws.json` from
`spec/Laws.lean`. Enumerators and printers only: every verdict comes from the
spec. `scripts/lean-spec-check.sh` runs it and compares the output with the
files under `conformance/`.
-/

open Lean TopsCore

namespace Gen

/-! ### JSON text -/

def str (s : String) : String := (Json.str s).compress

def arr (items : List String) : String := "[" ++ ",".intercalate items ++ "]"

/-- An object that keeps its keys in the order given. -/
def obj (fields : List (String × String)) : String :=
  "{" ++ ",".intercalate (fields.map (fun (key, value) => str key ++ ":" ++ value)) ++ "}"

/-- A header, then each section's rows one to a line. -/
def document (header : List (String × String)) (sections : List (String × List String)) : String :=
  let head := ",".intercalate (header.map (fun (key, value) => str key ++ ":" ++ str value))
  let body := sections.map (fun (name, rows) => str name ++ ":[\n" ++ ",\n".intercalate rows ++ "\n]")
  "{" ++ head ++ "," ++ ",".intercalate body ++ "}\n"

/-! ### Enumerators -/

def outcomes : List Outcome := [.Passed, .Failed, .ToolMissing, .ToolMismatch, .Vacuous]

def lawResults : List LawResult := [.Refuse, .Ack, .Allow, .NotEvaluated]

theorem outcomes_are_all (o : Outcome) : o ∈ outcomes := by cases o <;> decide

theorem lawResults_are_all (r : LawResult) : r ∈ lawResults := by cases r <;> decide

/-- Every list of length 0 to `longest` over `alphabet`. -/
def lists (alphabet : List α) : Nat → List (List α)
  | 0 => [[]]
  | longest + 1 =>
    [] :: alphabet.flatMap (fun head => (lists alphabet longest).map (head :: ·))

/-! ### Names the Rust uses -/

def outcomeName : Outcome → String
  | .Passed => "Passed"
  | .Failed => "Failed"
  | .ToolMissing => "ToolMissing"
  | .ToolMismatch => "ToolMismatch"
  | .Vacuous => "Vacuous"

def rowName : Row → String
  | .Pass => "pass"
  | .Fail => "fail"
  | .ToolMissing => "tool-missing"
  | .ToolMismatch => "tool-mismatch"
  | .Vacuous => "vacuous"
  | .NotRun => "not-run"

def lawResultName : LawResult → String
  | .Refuse => "Refuse"
  | .Ack => "Ack"
  | .Allow => "Allow"
  | .NotEvaluated => "NotEvaluated"

/-! ### The core corpus -/

structure CorpusCase where
  fn : String
  input : String
  expect : String

def CorpusCase.line (c : CorpusCase) : String :=
  obj [("fn", str c.fn), ("input", c.input), ("expect", c.expect)]

/-- By function name, then by the input's JSON text. -/
def CorpusCase.le (a b : CorpusCase) : Bool :=
  decide (a.fn < b.fn) || (a.fn == b.fn && !decide (b.input < a.input))

def sortedLines (cases : List CorpusCase) : List String :=
  (cases.mergeSort CorpusCase.le).map CorpusCase.line

def runsText (runs : List Outcome) : String := arr (runs.map (str ∘ outcomeName))

def runsCases (runs : List Outcome) : List CorpusCase :=
  { fn := "runs_verdict"
    input := obj [("runs", runsText runs)]
    expect := str (rowName (runs_verdict runs)) } ::
  [false, true].map (fun missed =>
    { fn := "layer_verdict"
      input := obj [("runs", runsText runs), ("missed", toString missed)]
      expect := str (rowName (layer_verdict runs missed)) })

def liveCase (day : Option Nat) (today : Nat) : CorpusCase :=
  let expiry := match day with
    | some d => Expiry.Valid d
    | none => Expiry.Invalid
  { fn := "live"
    input := obj [("day", day.elim "null" toString), ("today", toString today)]
    expect := toString (live expiry today) }

/-- Run lists up to length 4, and every expiry (invalid, or day 0 to 30)
against every day 0 to 30. -/
def coreCases : List CorpusCase :=
  let days := List.range 31
  (lists outcomes 4).flatMap runsCases ++
    (none :: days.map some).flatMap (fun day => days.map (liveCase day))

def layerCases : List CorpusCase :=
  (lists lawResults 4).map (fun results =>
    { fn := "laws_layer"
      input := obj [("results", arr (results.map (str ∘ lawResultName)))]
      expect := str (rowName (laws_layer results)) })

def coreDocument : String :=
  document [("spec", "spec/TopsCore.lean"), ("lean_version", Lean.versionString)]
    [("cases", sortedLines coreCases), ("laws_layer", sortedLines layerCases)]

/-! ### The law tables -/

def verdictName : Laws.Verdict → String
  | .Refuse => "Refuse"
  | .Ack => "Ack"
  | .Allow => "Allow"

def severityName : Laws.Severity → String
  | .Hard => "hard"
  | .Soft => "soft"

def argsText (c : Laws.Case) : String := arr (c.args.map str)

def caseText (c : Laws.Case) : String :=
  obj [("args", argsText c), ("verdict", str (verdictName c.verdict))]

/-- One law on one line, its cases sorted by their arguments' JSON text. -/
def lawLine (law : Laws.Law) : String :=
  let cases := law.cases.mergeSort (fun a b => !decide (argsText b < argsText a))
  obj [("law", str law.name), ("fun", str law.fn), ("severity", str (severityName law.severity)),
    ("cases", arr (cases.map caseText))]

/-- The laws stay in `laws/NAMES` order. -/
def lawsDocument : String :=
  document [("spec", "spec/Laws.lean"), ("lean_version", Lean.versionString)]
    [("laws", Laws.laws.map lawLine)]

end Gen

def main : List String → IO Unit
  | [dir] => do
    IO.FS.writeFile (System.FilePath.mk dir / "tops_core.json") Gen.coreDocument
    IO.FS.writeFile (System.FilePath.mk dir / "laws.json") Gen.lawsDocument
  | _ => throw (IO.userError "usage: Gen.lean <output directory>")
