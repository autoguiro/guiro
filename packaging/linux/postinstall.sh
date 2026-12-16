#!/bin/sh
# Runs as root after the .deb or the .rpm is unpacked. The access token of
# `guiro serve` belongs to a user, not to the machine: it is created for the
# user who installs, by guiro running as that user. Nothing here fails the
# installation.

user="${SUDO_USER:-}"
if [ -z "$user" ] && [ -n "${PKEXEC_UID:-}" ]; then
    user="$(getent passwd "$PKEXEC_UID" | cut -d: -f1)"
fi

if [ -n "$user" ] && [ "$user" != root ] && command -v runuser >/dev/null 2>&1; then
    home="$(getent passwd "$user" | cut -d: -f6)"
    # A clean environment: root's, or the caller's, is not that user's.
    if [ -d "$home" ] && runuser -u "$user" -- \
        env -i HOME="$home" PATH=/usr/bin:/bin /usr/bin/guiro config init >/dev/null; then
        echo "guiro: the access token of $user is in $home/.config/guiro/config.toml (\`guiro token\` prints it)"
        exit 0
    fi
fi
echo "guiro: each user creates an access token with \`guiro config init\`"
exit 0
