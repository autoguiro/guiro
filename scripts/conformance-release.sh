#!/usr/bin/env bash
# Batch 16 task 12: the conformance suite against hangui built as for a
# release, run from a folder with no hangui sources in it — the way the CI
# of an SDK repository runs it (contracts.md §11.5). Batch 15 wires it into CI.
#
#   scripts/conformance-release.sh
#
# Leaves the local build the SDK batches 17-20 use before the first release:
#   dist/hangui-<version>-<os>-<arch>[.exe]     → HANGUI_BIN
#   dist/hangui-conformance-<version>.tar.gz
# Linux (WSL included) and Windows (Git Bash); needs cargo, tar, python3.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"

case "$(uname -s)" in
  Linux*) os=linux; exe="" ;;
  Darwin*) os=macos; exe="" ;;
  MINGW*|MSYS*|CYGWIN*) os=windows; exe=".exe" ;;
  *) echo "conformance-release: unknown OS $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch=x86_64 ;;
  aarch64|arm64) arch=arm64 ;;
  *) arch="$(uname -m)" ;;
esac

echo "== cargo build --release -p hangui"
cargo build --release --locked -p hangui
mkdir -p dist
binary="dist/hangui-$version-$os-$arch$exe"
cp "${CARGO_TARGET_DIR:-target}/release/hangui$exe" "$binary"
archive="$(scripts/conformance-pack.sh "$root/dist")"
echo "   $binary  $(wc -c < "$binary" | tr -d ' ') bytes"
echo "   $archive"

# A folder outside the source tree, as an SDK's CI has it: the binary and
# the unpacked release archive, nothing else.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cp "$binary" "$work/hangui$exe"
tar -C "$work" -xzf "$archive"
suite="$work/hangui-conformance-$version"

python=python3
command -v python3 >/dev/null 2>&1 && python3 -c '' 2>/dev/null || python=python

echo "== conformance from $work (no sources)"
cd "$suite"
"$python" run.py --bin "$work/hangui$exe"
echo "== PASS: HANGUI_BIN=$root/$binary"
