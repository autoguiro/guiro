#!/usr/bin/env bash
# Packs conformance/ into dist/hangui-conformance-<version>.tar.gz (batch 16
# task 12, contracts.md §11.5). The release of batch 15 publishes the file.
#
#   scripts/conformance-pack.sh [OUT_DIR]      # default: dist/
#
# The archive holds one folder, hangui-conformance-<version>/, with README.md,
# cases.json, run.py and fixtures/. Bytes do not depend on the machine:
# sorted names, mtime 0, owner 0.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${1:-$root/dist}"
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")"
[ -n "$version" ] || { echo "conformance-pack: no workspace version in Cargo.toml" >&2; exit 1; }

name="hangui-conformance-$version"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name/fixtures" "$out"
cp "$root/conformance/README.md" "$root/conformance/cases.json" "$root/conformance/run.py" \
   "$stage/$name/"
cp "$root/conformance/fixtures/sample-app.json" "$stage/$name/fixtures/"

# The suite's fixture is the batch-01 fixture, byte for byte.
cmp -s "$root/conformance/fixtures/sample-app.json" "$root/tests/fixtures/sample-app.json" || {
  echo "conformance-pack: conformance/fixtures/sample-app.json drifted from tests/fixtures/" >&2
  exit 1
}

archive="$out/$name.tar.gz"
tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner \
    -C "$stage" -cf - "$name" | gzip -n -9 > "$archive"
echo "$archive"
