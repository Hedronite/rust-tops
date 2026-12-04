#!/usr/bin/env bash
# Check the Lean spec and the corpora it writes.
#
#   1. No spec file holds a banned token (raw text, comments included).
#   2. Every spec file type-checks, with warnings as errors.
#   3. Each theorem still states what is written below, and rests on no axiom
#      outside Lean's three standard ones. A weakened theorem fails here even
#      when its own proof still checks.
#   4. spec/Gen.lean, run twice, writes the committed corpora byte for byte.
#   5. conformance/laws.json.sha256 is the digest of that laws.json: the
#      table cargo-tops embeds is named by it.
#
# Usage: scripts/lean-spec-check.sh [--write]
# --write replaces the files under conformance/ with the regenerated ones
# after checks 1 to 3. Needs the `lean` that spec/lean-toolchain names on PATH.
# It writes nothing else outside a temporary directory.

set -euo pipefail

fail() {
  printf 'lean-spec-check: %s\n' "$*" >&2
  exit 1
}

write=0
case "$#:${1:-}" in
  0:) ;;
  1:--write) write=1 ;;
  *) fail "usage: scripts/lean-spec-check.sh [--write]" ;;
esac

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root/spec" || fail "no spec directory under $root"

found=$(find . -name '*.lean' | LC_ALL=C sort | tr '\n' ' ')
[ "$found" = "./Gen.lean ./Laws.lean ./TopsCore.lean " ] ||
  fail "spec/ must hold exactly Gen.lean, Laws.lean and TopsCore.lean, found: $found"

# Placeholders, new assumptions, and every route around the kernel.
banned='sorry|admit|axiom|native_decide|implemented_by|extern|unsafe|partial'
banned="$banned|skipKernelTC|warningAsError|ofReduce|reduceBool|bv_decide|\\+native|native[[:space:]]*:="
status=0
grep -nE "$banned" Gen.lean Laws.lean TopsCore.lean >&2 || status=$?
case "$status" in
  0) fail "banned token in spec/ (lines above)" ;;
  1) ;;
  *) fail "grep failed with status $status" ;;
esac

pin=$(cat lean-toolchain)
case "$pin" in
  leanprover/lean4:v*) version=${pin#leanprover/lean4:v} ;;
  *) fail "unexpected spec/lean-toolchain: $pin" ;;
esac
got=$(lean --version) || fail "lean is not on PATH"
case "$got" in
  *"version $version,"*) ;;
  *) fail "spec/lean-toolchain names $version, but lean is: $got" ;;
esac

tmp=$(mktemp -d "${TMPDIR:-/tmp}/lean-spec.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
export LEAN_PATH="$tmp"

check() {
  lean -DwarningAsError=true "$@" || fail "lean rejected ${*: -1}"
}

# Full paths: Laws.lean reads laws/NAMES relative to its own directory.
check -o "$tmp/TopsCore.olean" "$PWD/TopsCore.lean"
check -o "$tmp/Laws.olean" "$PWD/Laws.lean"
check "$PWD/Gen.lean"

theorems=(
  TopsCore.fail_outranks_all
  TopsCore.green_needs_every_run
  TopsCore.order_does_not_matter
  TopsCore.more_runs_never_better
  TopsCore.expired_covers_nothing
  TopsCore.any_refuse_fails
  TopsCore.ack_never_fails
  TopsCore.append_order_does_not_matter
  TopsCore.no_refuse_passes
  TopsCore.not_evaluated_is_reported_never_judged
  Laws.names_equal_NAMES
  Laws.names_are_unique
  Laws.verdict_functions_are_unique
  Laws.no_table_repeats_an_input
  Laws.every_law_can_allow
  Laws.hard_laws_refuse_and_never_ack
  Laws.soft_laws_ack_and_never_refuse
  Laws.fifty_hard_three_soft
)

# What each theorem must still say. Changing a statement means changing it
# here too, where a reviewer sees it.
cat > "$tmp/Pins.lean" <<EOF
import TopsCore
import Laws

open TopsCore

example : [rank .Pass, rank .Vacuous, rank .ToolMismatch, rank .ToolMissing, rank .Fail]
    = [0, 1, 2, 3, 4] := rfl

-- C1 to C5
example : ∀ rs : List Outcome, Outcome.Failed ∈ rs → runs_verdict rs = Row.Fail :=
  fail_outranks_all
example : ∀ (rs : List Outcome) (missed : Bool), layer_verdict rs missed = Row.Pass →
    rs ≠ [] ∧ (∀ r ∈ rs, r = Outcome.Passed) ∧ missed = false :=
  green_needs_every_run
example : ∀ a b : List Outcome, runs_verdict (a ++ b) = runs_verdict (b ++ a) :=
  order_does_not_matter
example : ∀ (r : Outcome) (rs : List Outcome),
    rank (runs_verdict (r :: rs)) ≥ rank (runs_verdict rs) :=
  more_runs_never_better
example : ∀ (e : Expiry) (today : Nat), live e today = true →
    ∃ day, e = Expiry.Valid day ∧ day > today :=
  expired_covers_nothing

-- LA1 to LA5
example : ∀ rs : List LawResult, LawResult.Refuse ∈ rs → laws_layer rs = Row.Fail :=
  any_refuse_fails
example : ∀ a b : List LawResult,
    laws_layer (a ++ LawResult.Ack :: b) = laws_layer (a ++ b) :=
  ack_never_fails
example : ∀ a b : List LawResult, laws_layer (a ++ b) = laws_layer (b ++ a) :=
  append_order_does_not_matter
example : ∀ rs : List LawResult, LawResult.Refuse ∉ rs → laws_layer rs = Row.Pass :=
  no_refuse_passes
example : ∀ rs : List LawResult,
    (∀ r, r ∈ reported rs ↔ r ∈ rs ∧ r = LawResult.NotEvaluated) ∧
    (∀ r, r ∈ judged rs ↔ r ∈ rs ∧ r ≠ LawResult.NotEvaluated) ∧
    (reported rs).length + (judged rs).length = rs.length ∧
    laws_layer rs = laws_layer (judged rs) :=
  not_evaluated_is_reported_never_judged

-- Catalog
example : String.join (Laws.laws.map (fun l => l.name ++ "\n"))
    = include_str "$root/laws/NAMES" :=
  Laws.names_equal_NAMES
example : (Laws.laws.map Laws.Law.name).Nodup := Laws.names_are_unique
example : (Laws.laws.map Laws.Law.fn).Nodup := Laws.verdict_functions_are_unique
example : ∀ l ∈ Laws.laws, (l.cases.map Laws.Case.args).Nodup :=
  Laws.no_table_repeats_an_input
example : ∀ l ∈ Laws.laws, ∃ c ∈ l.cases, c.verdict = Laws.Verdict.Allow :=
  Laws.every_law_can_allow
example : ∀ l ∈ Laws.laws, l.severity = Laws.Severity.Hard →
    (∃ c ∈ l.cases, c.verdict = Laws.Verdict.Refuse) ∧
    (∀ c ∈ l.cases, c.verdict ≠ Laws.Verdict.Ack) :=
  Laws.hard_laws_refuse_and_never_ack
example : ∀ l ∈ Laws.laws, l.severity = Laws.Severity.Soft →
    (∃ c ∈ l.cases, c.verdict = Laws.Verdict.Ack) ∧
    (∀ c ∈ l.cases, c.verdict ≠ Laws.Verdict.Refuse) :=
  Laws.soft_laws_ack_and_never_refuse
example : (Laws.laws.filter (fun l => decide (l.severity = Laws.Severity.Hard))).length = 50 ∧
    (Laws.laws.filter (fun l => decide (l.severity = Laws.Severity.Soft))).length = 3 :=
  Laws.fifty_hard_three_soft

EOF
printf '#print axioms %s\n' "${theorems[@]}" >> "$tmp/Pins.lean"

if ! audit=$(lean -DwarningAsError=true "$tmp/Pins.lean"); then
  printf '%s\n' "$audit" >&2
  fail "a theorem is missing or no longer states what this script expects"
fi
reports=$(printf '%s' "$audit" | tr '\n' ' ' |
  grep -oE "'[^']+' (does not depend on any axioms|depends on axioms: \[[^]]*\])")
count=$(printf '%s\n' "$reports" | grep -c .)
[ "$count" -eq "${#theorems[@]}" ] ||
  fail "expected ${#theorems[@]} axiom reports, read $count"
extra=$(printf '%s\n' "$reports" | sed -n 's/.*depends on axioms: \[\(.*\)\]/\1/p' |
  tr ',' '\n' | tr -d ' ' | sed -e '/^$/d' -e '/^propext$/d' \
  -e '/^Classical\.choice$/d' -e '/^Quot\.sound$/d')
[ -z "$extra" ] || fail "a theorem rests on a non-standard axiom: $extra"

mkdir "$tmp/first" "$tmp/second"
lean --run "$PWD/Gen.lean" "$tmp/first" || fail "spec/Gen.lean failed"
lean --run "$PWD/Gen.lean" "$tmp/second" || fail "spec/Gen.lean failed"

corpora=(tops_core.json laws.json)
for name in "${corpora[@]}"; do
  cmp "$tmp/first/$name" "$tmp/second/$name" || fail "two runs wrote different $name"
done

if command -v sha256sum >/dev/null 2>&1; then
  sha256sum < "$tmp/first/laws.json"
else
  shasum -a 256 < "$tmp/first/laws.json"
fi | cut -d ' ' -f 1 > "$tmp/first/laws.json.sha256"
corpora+=(laws.json.sha256)

if [ "$write" -eq 1 ]; then
  for name in "${corpora[@]}"; do
    cp "$tmp/first/$name" "$root/conformance/$name"
  done
  printf 'lean-spec-check: wrote %s under conformance/\n' "${corpora[*]}"
  exit 0
fi

drift=0
for name in "${corpora[@]}"; do
  if ! cmp "$root/conformance/$name" "$tmp/first/$name" >&2; then
    printf 'lean-spec-check: conformance/%s differs from what the spec writes\n' "$name" >&2
    drift=1
  fi
done
[ "$drift" -eq 0 ] || fail "corpus drift (regenerate with --write)"

printf 'lean-spec-check: ok (%s theorems, lean %s, %s)\n' \
  "${#theorems[@]}" "$version" "${corpora[*]}"
