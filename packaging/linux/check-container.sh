#!/usr/bin/env bash
# Batch 31: installs the package of this distribution in a fresh container, as
# `sudo` would for the user `me`. The repository is mounted at /w, the
# packages are in /w/packages, VERSION is the one to expect.
set -euo pipefail

if command -v apt-get >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq curl >/dev/null
    package="$(ls /w/packages/*.deb)"
    install() { apt-get install -y --reinstall "$package"; }
    remove() { apt-get remove -y guiro; }
else
    dnf install -y -q curl util-linux shadow-utils >/dev/null
    package="$(ls /w/packages/*.rpm)"
    install() { if rpm -q guiro >/dev/null; then dnf reinstall -y "$package"; else dnf install -y "$package"; fi; }
    remove() { dnf remove -y guiro; }
fi
as_me() { runuser -l me -c "cd /w && $1"; }

useradd -m -s /bin/bash me
export SUDO_USER=me
install
as_me "bash packaging/check.sh $VERSION tests/fixtures/sample-app.json"

echo "read_only = true" >> /etc/guiro/config.toml
before="$(as_me 'guiro token')"
install
[ "$(as_me 'guiro token')" = "$before" ] || { echo "the upgrade replaced the token" >&2; exit 1; }
grep -qx "read_only = true" /etc/guiro/config.toml || { echo "the upgrade replaced the system's config" >&2; exit 1; }

remove
[ ! -e /usr/bin/guiro ]
# The user's token is the user's.
[ -f /home/me/.config/guiro/config.toml ]
echo "ok: $package"
