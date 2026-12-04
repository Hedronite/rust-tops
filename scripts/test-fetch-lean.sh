#!/bin/sh
# A Lean archive with the wrong bytes, cached or freshly downloaded, is refused
# before anything is installed. uname and curl are stubbed, so this runs on any
# host and never downloads. Writes only under a temporary directory.

set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/cache" "$work/bin" "$work/home"

archive=$(sed -n 's/^archive = "\(.*\)"$/\1/p' "$root/spec/lean.lock")
test -n "$archive"
printf 'not-a-lean-archive\n' > "$work/cache/$archive"

# The stub downloads the wrong bytes when SERVE is set, and fails otherwise.
cat > "$work/bin/curl" <<'STUB'
#!/bin/sh
[ -n "${SERVE:-}" ] || {
  printf 'test-fetch-lean: curl refused\n' >&2
  exit 1
}
while [ "$1" != "-o" ]; do shift; done
printf 'not-a-lean-archive\n' > "$2"
STUB
cat > "$work/bin/uname" <<'STUB'
#!/bin/sh
case "$1" in
  -s) printf 'Linux\n' ;;
  -m) printf 'x86_64\n' ;;
  *) exit 1 ;;
esac
STUB
chmod +x "$work/bin/curl" "$work/bin/uname"

# refused SERVE LINE: fetch-lean fails, says LINE and installs nothing.
refused() {
  rc=0
  env -u RUST_TOPS_ROOT -u GITHUB_PATH PATH="$work/bin:$PATH" HOME="$work/home" \
    LEAN_ARCHIVE_DIR="$work/cache" SERVE="$1" \
    "$root/scripts/fetch-lean.sh" > "$work/out" 2>&1 || rc=$?
  if [ "$rc" -eq 0 ] || ! grep -qxF "$2" "$work/out" || [ -e "$work/home/.elan" ]; then
    printf 'test-fetch-lean: rc %s, wanted [%s]\n' "$rc" "$2" >&2
    cat "$work/out" >&2
    exit 1
  fi
}

# The cached copy is dropped, then the download fails; the second run downloads.
refused '' 'fetch-lean: cached archive failed sha256; re-downloading'
refused yes 'fetch-lean: sha256 mismatch for linux-x64'
printf 'test-fetch-lean: ok\n'
