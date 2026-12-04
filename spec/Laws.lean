/-!
The 53 laws as data, in `laws/NAMES` order: each law's name, its verdict
function, every input case with its verdict, and whether it is hard or soft.
A hard law answers its forbidden case with `Refuse`; a soft law with `Ack`.

The tables are data. The theorems below are the catalog rules, decided over
the whole list. `spec/Gen.lean` writes `conformance/laws.json` from `laws`.
-/

namespace Laws

/-- A law's answer to one input. -/
inductive Verdict
  | Refuse
  | Ack
  | Allow
  deriving DecidableEq, Repr

inductive Severity
  | Hard
  | Soft
  deriving DecidableEq, Repr

/-- One input of a verdict function, one constructor name per argument. -/
structure Case where
  args : List String
  verdict : Verdict

structure Law where
  name : String
  fn : String
  severity : Severity
  cases : List Case

def laws : List Law := [
  ⟨"evidence_not_self_served", "evidence_verdict", .Hard,
    [⟨["FromContract"], .Allow⟩,
      ⟨["FromImpl"], .Refuse⟩]⟩,
  ⟨"vector_replay_required", "vector_verdict", .Hard,
    [⟨["NeverReplayed"], .Refuse⟩,
      ⟨["Replayed"], .Allow⟩]⟩,
  ⟨"primitive_port_knows_its_source", "port_verdict", .Hard,
    [⟨["NamedPort"], .Allow⟩,
      ⟨["UnnamedPort"], .Refuse⟩]⟩,
  ⟨"no_source_text_assertions", "source_assert_verdict", .Hard,
    [⟨["SourceGrep"], .Refuse⟩,
      ⟨["StructuralAssert"], .Allow⟩]⟩,
  ⟨"every_cfg_is_seen_by_ci", "cfg_verdict", .Hard,
    [⟨["CfgSeen"], .Allow⟩,
      ⟨["CfgUnseen"], .Refuse⟩]⟩,
  ⟨"ci_matrix_matches_class", "class_job_verdict", .Hard,
    [⟨["ClassJobMissing"], .Refuse⟩,
      ⟨["ClassJobPresent"], .Allow⟩]⟩,
  ⟨"no_sealed_class_data_in_side_channels", "side_channel_verdict", .Hard,
    [⟨["SecretInSideChannel"], .Refuse⟩,
      ⟨["SecretSealed"], .Allow⟩]⟩,
  ⟨"no_unowned_hardening_todo", "hardening_verdict", .Hard,
    [⟨["HardeningOwned"], .Allow⟩,
      ⟨["HardeningUnowned"], .Refuse⟩]⟩,
  ⟨"cap_is_named_or_it_is_a_bug", "cap_verdict", .Hard,
    [⟨["MagicCap"], .Refuse⟩,
      ⟨["NamedCap"], .Allow⟩]⟩,
  ⟨"class_declared_before_edit", "class_decl_verdict", .Hard,
    [⟨["ClassDeclared"], .Allow⟩,
      ⟨["ClassMissing"], .Refuse⟩]⟩,
  ⟨"contract_lives_near_its_owner", "contract_verdict", .Hard,
    [⟨["ContractFar"], .Refuse⟩,
      ⟨["ContractNear"], .Allow⟩]⟩,
  ⟨"no_write_only_state", "write_only_verdict", .Soft,
    [⟨["FieldRead"], .Allow⟩,
      ⟨["WriteOnlyField"], .Ack⟩]⟩,
  ⟨"artifact_asserted_by_structure", "artifact_assert_verdict", .Hard,
    [⟨["ArtifactStructural"], .Allow⟩,
      ⟨["ArtifactUnguarded"], .Refuse⟩]⟩,
  ⟨"fuzz_untrusted_ingress", "fuzz_verdict", .Hard,
    [⟨["OtherClass", "Trusted"], .Allow⟩,
      ⟨["OtherClass", "UntrustedFuzzed"], .Allow⟩,
      ⟨["OtherClass", "UntrustedNoFuzz"], .Allow⟩,
      ⟨["ParserCodec", "Trusted"], .Allow⟩,
      ⟨["ParserCodec", "UntrustedFuzzed"], .Allow⟩,
      ⟨["ParserCodec", "UntrustedNoFuzz"], .Refuse⟩]⟩,
  ⟨"roundtrip_property", "roundtrip_verdict", .Hard,
    [⟨["FixturesOnly"], .Refuse⟩,
      ⟨["RoundtripProperty"], .Allow⟩]⟩,
  ⟨"spec_schema_shipped", "schema_verdict", .Hard,
    [⟨["SchemaMissing"], .Refuse⟩,
      ⟨["SchemaShipped"], .Allow⟩]⟩,
  ⟨"constant_time_tag_cmp", "tag_cmp_verdict", .Hard,
    [⟨["TagConstantTime"], .Allow⟩,
      ⟨["TagEqCmp"], .Refuse⟩]⟩,
  ⟨"bounded_range_io", "range_verdict", .Soft,
    [⟨["RangeBounded"], .Allow⟩,
      ⟨["RangeUnbounded"], .Ack⟩]⟩,
  ⟨"zeroize_confidential_buffers", "zeroize_verdict", .Hard,
    [⟨["BufferPlain"], .Refuse⟩,
      ⟨["BufferZeroized"], .Allow⟩]⟩,
  ⟨"pub_contract_doc_example", "doc_verdict", .Soft,
    [⟨["DocExampleOrSkip"], .Allow⟩,
      ⟨["DocMissing"], .Ack⟩]⟩,
  ⟨"library_public_oracle", "oracle_verdict", .Hard,
    [⟨["CliOnlyOracle"], .Refuse⟩,
      ⟨["LibraryOracle"], .Allow⟩]⟩,
  ⟨"fmt_is_tier0", "fmt_verdict", .Hard,
    [⟨["FmtTier0"], .Allow⟩,
      ⟨["FmtUngated"], .Refuse⟩]⟩,
  ⟨"lock_honesty", "lock_verdict", .Hard,
    [⟨["LockDrift"], .Refuse⟩,
      ⟨["LockHonest"], .Allow⟩]⟩,
  ⟨"msrv_enforced", "msrv_job_verdict", .Hard,
    [⟨["MsrvJobMissing"], .Refuse⟩,
      ⟨["MsrvJobPresent"], .Allow⟩]⟩,
  ⟨"clippy_toolchain_pinned", "clippy_pin_verdict", .Hard,
    [⟨["ClippyPinned"], .Allow⟩,
      ⟨["ClippyUnpinned"], .Refuse⟩]⟩,
  ⟨"no_pedantic_group", "pedantic_verdict", .Hard,
    [⟨["PedanticGroup"], .Refuse⟩,
      ⟨["PerLint"], .Allow⟩]⟩,
  ⟨"fallible_integrity_root", "integrity_verdict", .Hard,
    [⟨["IntegrityResult"], .Allow⟩,
      ⟨["IntegrityUnwrap"], .Refuse⟩]⟩,
  ⟨"event_safe_emission", "event_verdict", .Hard,
    [⟨["EventLeaksSecret"], .Refuse⟩,
      ⟨["EventSafe"], .Allow⟩]⟩,
  ⟨"apply_proves_the_gates", "apply_verdict", .Hard,
    [⟨["ApplyClaimed"], .Refuse⟩,
      ⟨["ApplyProved"], .Allow⟩]⟩,
  ⟨"baseline_green_before_mutants", "baseline_verdict", .Hard,
    [⟨["BaselineGreen"], .Allow⟩,
      ⟨["BaselineSkip"], .Refuse⟩]⟩,
  ⟨"marker_sweep_is_not_a_sweep", "marker_verdict", .Hard,
    [⟨["BugClosed"], .Allow⟩,
      ⟨["MarkerCleared"], .Refuse⟩]⟩,
  ⟨"security_primitive_has_a_unit_oracle", "primitive_oracle_verdict", .Hard,
    [⟨["PrimitiveTransitive"], .Refuse⟩,
      ⟨["PrimitiveUnitOracle"], .Allow⟩]⟩,
  ⟨"cap_constants_have_boundary_tests", "cap_bound_verdict", .Hard,
    [⟨["CapBoundaryTested"], .Allow⟩,
      ⟨["CapUntested"], .Refuse⟩]⟩,
  ⟨"measurement_is_isolated", "measure_verdict", .Hard,
    [⟨["IsolatedTarget"], .Allow⟩,
      ⟨["SharedTarget"], .Refuse⟩]⟩,
  ⟨"record_only_artifacts_are_nonempty", "record_verdict", .Hard,
    [⟨["RecordEmpty"], .Refuse⟩,
      ⟨["RecordNonempty"], .Allow⟩]⟩,
  ⟨"slice_completes_with_killtest", "slice_verdict", .Hard,
    [⟨["SliceKilltest"], .Allow⟩,
      ⟨["SliceNoTest"], .Refuse⟩]⟩,
  ⟨"missing_tool_not_green", "tool_verdict", .Hard,
    [⟨["ToolMissing"], .Refuse⟩,
      ⟨["ToolPresent"], .Allow⟩]⟩,
  ⟨"mutant_kill_without_scar", "scar_verdict", .Hard,
    [⟨["MutantKilled"], .Allow⟩,
      ⟨["ScarSplit"], .Refuse⟩]⟩,
  ⟨"report_names_its_argv", "argv_verdict", .Hard,
    [⟨["ArgvNamed"], .Allow⟩,
      ⟨["ArgvUnnamed"], .Refuse⟩]⟩,
  ⟨"arg_group_becomes_a_name", "arg_group_verdict", .Hard,
    [⟨["DomainType"], .Allow⟩,
      ⟨["Part2Extract"], .Refuse⟩]⟩,
  ⟨"scaffold_runs_once", "scaffold_verdict", .Hard,
    [⟨["ScaffoldCollide"], .Refuse⟩,
      ⟨["ScaffoldOnce"], .Allow⟩]⟩,
  ⟨"canonical_form_is_a_fixed_point", "canonical_verdict", .Hard,
    [⟨["FixedPoint"], .Allow⟩,
      ⟨["NotFixedPoint"], .Refuse⟩]⟩,
  ⟨"crap_wires_coverage", "crap_wire_verdict", .Hard,
    [⟨["CrapUnwired"], .Refuse⟩,
      ⟨["CrapWired"], .Allow⟩]⟩,
  ⟨"density_extract_has_domain_name", "extract_verdict", .Hard,
    [⟨["ExtractArgs2"], .Refuse⟩,
      ⟨["ExtractDomain"], .Allow⟩]⟩,
  ⟨"coverage_features_match_workspace", "coverage_feat_verdict", .Hard,
    [⟨["CoverageMatch"], .Allow⟩,
      ⟨["CoverageNarrow"], .Refuse⟩]⟩,
  ⟨"perf_without_runner_is_not_gate", "perf_verdict", .Hard,
    [⟨["PerfMeasured"], .Allow⟩,
      ⟨["PerfNoRunner"], .Refuse⟩]⟩,
  ⟨"sysdeps_before_all_features", "sysdeps_verdict", .Hard,
    [⟨["SysdepsInstalled"], .Allow⟩,
      ⟨["SysdepsMissing"], .Refuse⟩]⟩,
  ⟨"every_cfg_target_has_a_lane", "cfg_target_verdict", .Hard,
    [⟨["EveryTargetLane"], .Allow⟩,
      ⟨["LinuxOnlyCfg"], .Refuse⟩]⟩,
  ⟨"msrv_is_lock_max_including_target_gated", "msrv_lock_verdict", .Hard,
    [⟨["MsrvLockMax"], .Allow⟩,
      ⟨["MsrvNotLockMax"], .Refuse⟩]⟩,
  ⟨"artifact_check_is_its_own_step", "artifact_step_verdict", .Hard,
    [⟨["ArtifactFolded"], .Refuse⟩,
      ⟨["ArtifactOwnStep"], .Allow⟩]⟩,
  ⟨"job_declares_merge_semantics", "merge_verdict", .Hard,
    [⟨["MergeSemanticsDeclared"], .Allow⟩,
      ⟨["MergeSemanticsMixed"], .Refuse⟩]⟩,
  ⟨"drop_in_is_a_floor_not_a_ceiling", "drop_in_verdict", .Hard,
    [⟨["DropInCeiling"], .Refuse⟩,
      ⟨["DropInFloor"], .Allow⟩]⟩,
  ⟨"single_deny_site", "deny_verdict", .Hard,
    [⟨["DenyDouble"], .Refuse⟩,
      ⟨["DenySingle"], .Allow⟩]⟩
]

/-! ### Catalog theorems -/

/-- The names are `laws/NAMES`, in order. -/
theorem names_equal_NAMES :
    String.join (laws.map (fun l => l.name ++ "\n")) = include_str ".." / "laws" / "NAMES" := by
  decide +kernel

theorem names_are_unique : (laws.map Law.name).Nodup := by decide

theorem verdict_functions_are_unique : (laws.map Law.fn).Nodup := by decide

theorem no_table_repeats_an_input :
    ∀ l ∈ laws, (l.cases.map Case.args).Nodup := by decide

theorem every_law_can_allow :
    ∀ l ∈ laws, ∃ c ∈ l.cases, c.verdict = .Allow := by decide

theorem hard_laws_refuse_and_never_ack :
    ∀ l ∈ laws, l.severity = .Hard →
      (∃ c ∈ l.cases, c.verdict = .Refuse) ∧ (∀ c ∈ l.cases, c.verdict ≠ .Ack) := by
  decide

theorem soft_laws_ack_and_never_refuse :
    ∀ l ∈ laws, l.severity = .Soft →
      (∃ c ∈ l.cases, c.verdict = .Ack) ∧ (∀ c ∈ l.cases, c.verdict ≠ .Refuse) := by
  decide

theorem fifty_hard_three_soft :
    (laws.filter (fun l => decide (l.severity = .Hard))).length = 50 ∧
    (laws.filter (fun l => decide (l.severity = .Soft))).length = 3 := by
  decide

end Laws
