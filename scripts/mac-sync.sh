#!/usr/bin/env bash
# Copies this checkout (without `target/` and `.git/`) to a Mac and runs a
# command there in it: build and test macOS code from Windows or Linux.
#
#   scripts/mac-sync.sh [host] [command...]
#   scripts/mac-sync.sh beta@betals-mac cargo test -p guiro-macos
#
# Files deleted here are deleted there too (the copy is replaced, `target/`
# kept). The Mac needs Rust in ~/.cargo/bin.
set -euo pipefail
host=${1:-${GUIRO_MAC:-beta@betals-mac}}
shift || true
dir=${GUIRO_MAC_DIR:-guiro}
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
# Tool caches (listed in .git/info/exclude) and dist/ stay here: they are gigabytes.
tar czf - --exclude=./target --exclude=./.git --exclude=./dist \
    --exclude-from="$(git rev-parse --git-path info/exclude)" . |
    ssh "$host" "set -e; mkdir -p ~/$dir; cd ~/$dir; \
        find . -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +; tar xzf -"
if [ $# -gt 0 ]; then
    ssh "$host" "cd ~/$dir && export PATH=\$HOME/.cargo/bin:\$PATH && $*"
fi
