#!/usr/bin/env bash
# Copies this checkout (without `target/` and `.git/`) to a Mac and runs a
# command there in it: build and test macOS code from Windows or Linux.
#
#   scripts/mac-sync.sh [host] [command...]
#   scripts/mac-sync.sh beta@betals-mac cargo test -p hangui-macos
#
# Files deleted here are deleted there too (the copy is replaced, `target/`
# kept). The Mac needs Rust in ~/.cargo/bin.
set -euo pipefail
host=${1:-${HANGUI_MAC:-beta@betals-mac}}
shift || true
dir=${HANGUI_MAC_DIR:-hangui}
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
tar czf - --exclude=./target --exclude=./.git . |
    ssh "$host" "set -e; mkdir -p ~/$dir; cd ~/$dir; \
        find . -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +; tar xzf -"
if [ $# -gt 0 ]; then
    ssh "$host" "cd ~/$dir && export PATH=\$HOME/.cargo/bin:\$PATH && $*"
fi
