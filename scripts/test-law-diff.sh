#!/bin/sh
# Tests for law-diff: the unit tests in law-diff.rs, then law-diff.sh itself on
# copies of the committed table. Needs rustc, jq and git. Writes only under a
# temporary directory.

set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

rustc --edition 2021 -D warnings --test -o "$work/unit" "$root/scripts/law-diff.rs"
"$work/unit" --quiet

tree() {
  mkdir -p "$work/$1/conformance" "$work/$1/laws"
  cp "$root/conformance/laws.json" "$work/$1/conformance/laws.json"
  cp "$root/laws/NAMES" "$work/$1/laws/NAMES"
}

# plant NAME SED_SCRIPT: a copy of the tree with one edit that must take.
plant() {
  tree "$1"
  sed "$2" "$root/conformance/laws.json" > "$work/$1/conformance/laws.json"
  if cmp -s "$root/conformance/laws.json" "$work/$1/conformance/laws.json"; then
    printf 'test-law-diff: plant %s changed nothing\n' "$1" >&2
    exit 1
  fi
}

# expect NAME RC TEXT LABELS ARGS...: law-diff.sh's exit status, and TEXT in
# its output.
expect() {
  name=$1
  want=$2
  text=$3
  labels=$4
  shift 4
  rc=0
  LABELS=$labels "$root/scripts/law-diff.sh" "$@" > "$work/out" 2>&1 || rc=$?
  if [ "$rc" -eq "$want" ] && { [ -z "$text" ] || grep -qF -- "$text" "$work/out"; }; then
    printf 'PASS %s\n' "$name"
  else
    failed=1
    printf 'FAIL %s: rc %s, wanted %s and [%s]\n' "$name" "$rc" "$want" "$text"
    cat "$work/out"
  fi
}

# expect_head NAME RC TEXT LABELS TREE: the committed tree against TREE.
expect_head() {
  expect "$1" "$2" "$3" "$4" --base-dir "$work/base" --head-dir "$work/$5"
}

approve='["laws-change-approved"]'
tree base

# fmt_is_tier0 with its two verdicts swapped.
plant swap 's/\(\["FmtTier0"\],"verdict":\)"Allow"\(},{"args":\["FmtUngated"\],"verdict":\)"Refuse"/\1"Refuse"\2"Allow"/'
swapped='law-diff: verdict of case ["FmtUngated"] of law fmt_is_tier0 dropped from Refuse to Allow (needs laws-change-approved)'
expect_head "swapped verdicts" 1 "$swapped" '' swap
expect_head "swapped verdicts, another label" 1 "$swapped" '["laws-change-approved-later"]' swap
expect_head "swapped verdicts, labeled" 0 "$swapped" "$approve" swap

# One fuzz_verdict case deleted.
plant dropped 's/{"args":\["OtherClass","UntrustedFuzzed"\],"verdict":"Allow"},//'
removed='law-diff: removed case ["OtherClass","UntrustedFuzzed"] of law fuzz_untrusted_ingress (needs laws-change-approved)'
expect_head "deleted case" 1 "$removed" '' dropped
expect_head "deleted case, labeled" 0 "$removed" "$approve" dropped

# A layout the generator does not write is refused with or without the label,
# and so is a tree without the table: neither is read as an empty table.
plant spaced 's/"law":/"law": /'
expect_head "non-canonical, labeled" 1 \
  'law-diff: the head conformance/laws.json is not canonical:' "$approve" spaced
tree gone
rm "$work/gone/conformance/laws.json"
expect_head "missing table, labeled" 1 \
  'law-diff: cannot read the head conformance/laws.json:' "$approve" gone

expect_head "same tree" 0 '' '' base
expect "same commit" 0 '' '' HEAD HEAD
bogus=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
expect "bogus base" 1 "law-diff: base SHA does not resolve to a commit: $bogus" '' "$bogus" HEAD

[ "$failed" -eq 0 ] || exit 1
printf 'test-law-diff: ok\n'
