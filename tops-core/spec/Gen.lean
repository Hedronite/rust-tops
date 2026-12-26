import Lean.Data.Json
import TopsCore

/-!
Deterministic canonical JSON generator emitting `core-algebra.json`
with sorted keys, UTF-8, LF line endings, and zero floats.
-/

open Lean TopsCore

namespace Gen

def str (s : String) : String := (Json.str s).compress
def b (v : Bool) : String := if v then "true" else "false"
def nat (n : Nat) : String := toString n
def arr (items : List String) : String := "[" ++ ",".intercalate items ++ "]"

def obj (fields : List (String × String)) : String :=
  "{" ++ ",".intercalate (fields.map (fun (k, v) => str k ++ ":" ++ v)) ++ "}"

def outcomes : List Outcome :=
  [.Passed, .Failed, .Vacuous, .ToolMissing, .ToolMismatch, .NotEvaluated]

def exitCodes : List ExitCode :=
  [.Ok, .GateFail, .ConfigErr, .EnvErr, .CiRefusal]

def enforces : List Enforce :=
  [.Hard, .Ratchet, .Advisory]

def lawResults : List LawResult :=
  [.Allow, .Ack, .AckMissing, .Refuse, .NotEvaluated, .RatchetHeld]

def outcomeName : Outcome → String
  | .Passed => "pass"
  | .Failed => "fail"
  | .Vacuous => "vacuous"
  | .ToolMissing => "tool-missing"
  | .ToolMismatch => "tool-mismatch"
  | .NotEvaluated => "not-evaluated"

def rowName : Row → String
  | .Pass => "pass"
  | .Fail => "fail"
  | .Skip => "skip"
  | .NotRun => "not-run"
  | .NotReached => "not-reached"
  | .Vacuous => "vacuous"
  | .ToolMissing => "tool-missing"
  | .ToolMismatch => "tool-mismatch"
  | .NotEvaluated => "not-evaluated"

def lawName : LawResult → String
  | .Allow => "allow"
  | .Ack => "ack"
  | .AckMissing => "ack-missing"
  | .Refuse => "refuse"
  | .NotEvaluated => "not-evaluated"
  | .RatchetHeld => "ratchet-held"

def enforceName : Enforce → String
  | .Hard => "hard"
  | .Ratchet => "ratchet"
  | .Advisory => "advisory"

def ciCases : List (Option String) :=
  [none, some "", some "0", some "false", some "FALSE", some "true", some "1", some "yes", some "github"]

def dateCases : List (Expiry × Nat × Nat × Nat) :=
  [ (.Invalid, 2026, 12, 26)
  , (.Valid 2024 2 29, 2024, 2, 28)
  , (.Valid 2024 2 29, 2024, 2, 29)
  , (.Valid 2025 2 29, 2025, 2, 28)
  , (.Valid 2026 2 29, 2026, 2, 28)
  , (.Valid 2026 12 26, 2026, 12, 26)
  , (.Valid 2026 12 27, 2026, 12, 26)
  , (.Valid 2027 1 1, 2026, 12, 31)
  , (.Valid 2026 13 1, 2026, 12, 26)
  , (.Valid 2026 4 31, 2026, 4, 30)
  ]

def pad2 (n : Nat) : String :=
  if n < 10 then "0" ++ toString n else toString n

def pad4 (n : Nat) : String :=
  if n < 10 then "000" ++ toString n
  else if n < 100 then "00" ++ toString n
  else if n < 1000 then "0" ++ toString n
  else toString n

def fmtDate (y m d : Nat) : String :=
  pad4 y ++ "-" ++ pad2 m ++ "-" ++ pad2 d

def expiryStr : Expiry → String
  | .Invalid => "invalid"
  | .Valid y m d => fmtDate y m d

def coreAlgebraJson : String :=
  let worseRows := outcomes.flatMap (fun a =>
    outcomes.map (fun c =>
      obj [("a", str (outcomeName a)), ("b", str (outcomeName c)), ("expect", str (outcomeName (worse a c)))]))
  let layerRows :=
    [obj [("expect", str (rowName (layerVerdict [] false))), ("floor_missed", "false"), ("runs", "[]")]] ++
    [obj [("expect", str (rowName (layerVerdict [] true))), ("floor_missed", "true"), ("runs", "[]")]] ++
    outcomes.flatMap (fun a =>
      [false, true].map (fun m =>
        obj [("expect", str (rowName (layerVerdict [a] m))), ("floor_missed", b m), ("runs", arr [str (outcomeName a)])]))
  let liveRows := dateCases.map (fun (e, ty, tm, td) =>
    obj [ ("expect", b (live e ty tm td))
        , ("expires", str (expiryStr e))
        , ("today", str (fmtDate ty tm td)) ])
  let lawRows := lawResults.flatMap (fun r =>
    [false, true].map (fun req =>
      obj [ ("expect", str (rowName (lawsLayerX3 [⟨r, req⟩])))
          , ("required", b req)
          , ("result", str (lawName r)) ]))
  let ciRows := ciCases.map (fun v =>
    let valJson := match v with | none => "null" | some s => str s
    obj [("expect", b (ciTruthy v)), ("input", valJson)])
  let joinRows := exitCodes.flatMap (fun a =>
    exitCodes.map (fun c =>
      obj [("a", nat (exitNum a)), ("b", nat (exitNum c)), ("expect", nat (exitNum (joinExit a c)))]))
  let resolveRows :=
    [false, true].flatMap (fun cfg =>
    [false, true].flatMap (fun ci =>
    [false, true].flatMap (fun dry =>
    [false, true].flatMap (fun sc =>
    [false, true].flatMap (fun env =>
    [false, true].flatMap (fun gf =>
    enforces.flatMap (fun enf =>
    [false, true].map (fun adv =>
      let ec := resolveExitCode cfg ci dry sc false env gf enf adv
      obj [ ("advisory_live", b adv)
          , ("ci_mode", b ci)
          , ("config_err", b cfg)
          , ("dry_run", b dry)
          , ("enforce", str (enforceName enf))
          , ("env_err", b env)
          , ("expect", nat (exitNum ec))
          , ("gate_fail", b gf)
          , ("scope_complete", b sc) ]))))))))
  obj [ ("ci_truthy", arr ciRows)
      , ("core_version", str "1.0.0")
      , ("join_exit", arr joinRows)
      , ("laws_layer_x3", arr lawRows)
      , ("layer_verdict", arr layerRows)
      , ("lean_version", str "4.34.0")
      , ("live", arr liveRows)
      , ("resolve_exit_code", arr resolveRows)
      , ("worse", arr worseRows) ] ++ "\n"

end Gen

def main (args : List String) : IO Unit := do
  match args with
  | [dir] =>
    let outDir := System.FilePath.mk dir
    IO.FS.createDirAll outDir
    IO.FS.writeFile (outDir / "core-algebra.json") Gen.coreAlgebraJson
  | _ =>
    throw (IO.userError "usage: lean --run spec/Gen.lean <out-dir>")
