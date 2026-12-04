#!/bin/sh
# Tests for law-diff: the unit tests in law-diff.rs, then law-diff.sh itself.
# Every tree they judge is a frozen one under scripts/testdata/law-diff/, never
# this repository's tables. Needs rustc, jq and git. Writes only under a
# temporary directory.

set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
trees=$root/scripts/testdata/law-diff
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

rustc --edition 2021 -D warnings --test -o "$work/unit" "$root/scripts/law-diff.rs"
"$work/unit" --quiet

# expect NAME RC TEXT LABELS SCRIPT ARGS...: the exit status of that
# law-diff.sh, and TEXT in its output.
expect() {
  name=$1
  want=$2
  text=$3
  labels=$4
  shift 4
  rc=0
  LABELS=$labels "$@" > "$work/out" 2>&1 || rc=$?
  if [ "$rc" -eq "$want" ] && { [ -z "$text" ] || grep -qF -- "$text" "$work/out"; }; then
    printf 'PASS %s\n' "$name"
  else
    failed=1
    printf 'FAIL %s: rc %s, wanted %s and [%s]\n' "$name" "$rc" "$want" "$text"
    cat "$work/out"
  fi
}

# expect_tree NAME RC TEXT LABELS TREE: the frozen base against TREE.
expect_tree() {
  [ -d "$trees/$5" ] || {
    printf 'test-law-diff: no tree %s\n' "$5" >&2
    exit 1
  }
  expect "$1" "$2" "$3" "$4" "$root/scripts/law-diff.sh" \
    --base-dir "$trees/base" --head-dir "$trees/$5"
}

approve='["laws-change-approved"]'

# needs_label TREE TEXT: fails without the label, passes with it.
needs_label() {
  expect_tree "$1" 1 "$2" '' "$1"
  expect_tree "$1, labeled" 0 "$2" "$approve" "$1"
}

# refused TREE TEXT: fails with or without the label.
refused() {
  expect_tree "$1" 1 "$2" '' "$1"
  expect_tree "$1, labeled" 1 "$2" "$approve" "$1"
}

swapped='law-diff: verdict of case ["FmtUngated"] of law fmt_is_tier0 dropped from Refuse to Allow (needs laws-change-approved)'
needs_label swapped-fmt "$swapped"
needs_label fmt-refuse-allow "$swapped"
needs_label range-ack-allow \
  'law-diff: verdict of case ["RangeUnbounded"] of law bounded_range_io dropped from Ack to Allow (needs laws-change-approved)'
needs_label dropped-fuzz-case \
  'law-diff: removed case ["OtherClass","UntrustedFuzzed"] of law fuzz_untrusted_ingress (needs laws-change-approved)'
expect_tree "another label" 1 "$swapped" '["laws-change-approved-later"]' swapped-fmt

expect_tree "same tree" 0 '' '' base
expect_tree "appended-law" 0 '' '' appended-law
expect_tree "appended-law, labeled" 0 '' "$approve" appended-law

disagree='law-diff: the head laws/NAMES and conformance/laws.json disagree at law'
refused appended-to-table-only "$disagree 54: NAMES has nothing, the table has added_at_the_end"
refused appended-to-names-only "$disagree 54: NAMES has added_at_the_end, the table has nothing"
refused renamed-in-table-only "$disagree 22: NAMES has fmt_is_tier0, the table has fmt_is_tier_zero"
# Neither of these is read as an empty table.
refused not-canonical 'law-diff: the head conformance/laws.json is not canonical:'
refused no-table 'law-diff: cannot read the head conformance/laws.json:'

# The BASE_SHA HEAD_SHA form, in a scratch repository that holds the two
# scripts and the frozen trees.
repo=$work/repo
mkdir -p "$repo/scripts"
cp "$root/scripts/law-diff.sh" "$root/scripts/law-diff.rs" "$repo/scripts/"
git -C "$repo" init -q

# commit TREE: make that frozen tree the repository's next commit, and print it.
commit() {
  rm -rf "$repo/conformance" "$repo/laws"
  cp -R "$trees/$1/." "$repo/"
  git -C "$repo" add -A
  git -C "$repo" -c user.name=law-diff-test -c user.email=law-diff-test@example.invalid \
    -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}

first=$(commit base)
weaker=$(commit swapped-fmt)
gone=$(commit no-table)
sh_diff=$repo/scripts/law-diff.sh
expect "commits, weakened" 1 "$swapped" '' "$sh_diff" "$first" "$weaker"
expect "commits, weakened, labeled" 0 "$swapped" "$approve" "$sh_diff" "$first" "$weaker"
expect "commits, same" 0 '' '' "$sh_diff" "$first" "$first"
expect "commits, table removed, labeled" 1 \
  'law-diff: cannot read the head conformance/laws.json:' "$approve" "$sh_diff" "$first" "$gone"
bogus=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
expect "commits, bogus base" 1 "law-diff: base SHA does not resolve to a commit: $bogus" '' \
  "$sh_diff" "$bogus" "$first"

[ "$failed" -eq 0 ] || exit 1
printf 'test-law-diff: ok\n'
