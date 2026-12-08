#!/bin/bash
# Fetches one Qt 5 version without root: .deb files from distribution archives,
# unpacked with `dpkg -x` into $HANGUI_DEPS/qt-<version>/root (default ~/hangui-deps).
#
#   fetch-qt.sh 5.9.5   Ubuntu 18.04 (bionic) archive: the Qt of kesl-gui
#   fetch-qt.sh 5.15    this Debian/Ubuntu's own Qt 5 (`apt-get download`, no root)
#
# Headers are what build.sh needs. The runtime libraries, the xcb platform plugin
# and the QtQuick QML modules are fetched too, so the test application of
# probes/qt5/testapp runs against exactly this Qt (LD_LIBRARY_PATH, see `env`).
# Libraries the unpacked Qt needs and this system lacks are listed at the end.
set -euo pipefail
VERSION="${1:?usage: fetch-qt.sh 5.9.5|5.15}"
DEPS="${HANGUI_DEPS:-$HOME/hangui-deps}/qt-$VERSION"
mkdir -p "$DEPS/debs" "$DEPS/root"
cd "$DEPS/debs"

fetch_url() {
    local f
    f="$(basename "$1")"
    [ -s "$f" ] && return 0
    curl -fsSL --retry 3 -o "$f.part" "$1"
    mv -f "$f.part" "$f"
}

case "$VERSION" in
5.9.5)
    main=http://archive.ubuntu.com/ubuntu/pool/main
    universe=http://archive.ubuntu.com/ubuntu/pool/universe
    base=5.9.5+dfsg-0ubuntu1
    decl=5.9.5-0ubuntu1.1
    for p in qtbase5-dev libqt5core5a libqt5gui5 libqt5widgets5 libqt5network5 libqt5dbus5; do
        fetch_url "$main/q/qtbase-opensource-src/${p}_${base}_amd64.deb"
    done
    for p in qtdeclarative5-dev libqt5qml5 libqt5quick5 qml-module-qtquick2 qml-module-qtquick-window2; do
        fetch_url "$universe/q/qtdeclarative-opensource-src/${p}_${decl}_amd64.deb"
    done
    # Sonames of 18.04 that a current distribution no longer ships.
    fetch_url "$main/i/icu/libicu60_60.2-3ubuntu3_amd64.deb"
    fetch_url "$main/d/double-conversion/libdouble-conversion1_2.0.1-4ubuntu1_amd64.deb"
    ;;
5.15)
    # `t64` names since Debian 13 / Ubuntu 24.04; the older name otherwise.
    pick() { apt-cache show "$1" >/dev/null 2>&1 && echo "$1" || echo "$2"; }
    apt-get download \
        qtbase5-dev qtdeclarative5-dev \
        "$(pick libqt5core5t64 libqt5core5a)" "$(pick libqt5gui5t64 libqt5gui5)" \
        "$(pick libqt5widgets5t64 libqt5widgets5)" "$(pick libqt5network5t64 libqt5network5)" \
        "$(pick libqt5dbus5t64 libqt5dbus5)" libqt5qml5 libqt5qmlmodels5 libqt5qmlworkerscript5 \
        libqt5quick5 qml-module-qtquick2 qml-module-qtquick-window2
    ;;
*)
    echo "fetch-qt.sh: no recipe for Qt $VERSION (have 5.9.5, 5.15)" >&2
    exit 2
    ;;
esac

for d in *.deb; do dpkg -x "$d" "$DEPS/root"; done

LIB="$DEPS/root/usr/lib/x86_64-linux-gnu"
missing() {
    find "$LIB" -name '*.so*' -type f -print0 \
        | LD_LIBRARY_PATH="$LIB" xargs -0 ldd 2>/dev/null | awk '/not found/ {print $1}' | sort -u
}
# Sonames this system lacks (xcb utilities, double-conversion, ...) come from
# its own archive: Debian names the package after the soname (libfoo.so.1 ->
# libfoo1, libfoo2.so.1 -> libfoo2-1). Unknown names are left for the report.
# Three rounds: a fetched library can need another one (xcb-image -> xcb-util).
for _ in 1 2 3; do
    for soname in $(missing); do
        pkg=$(echo "$soname" | sed -E 's/\.so\.([0-9]+)$/ \1/' \
            | awk '{ sep = ($1 ~ /[0-9]$/) ? "-" : ""; print $1 sep $2 }')
        ls "$pkg"_*.deb >/dev/null 2>&1 && continue
        apt-get download "$pkg" >/dev/null 2>&1 || continue
        dpkg -x "$(ls -t "$pkg"_*.deb | head -1)" "$DEPS/root"
    done
done
missing=$(missing)
cat <<EOF
Qt $VERSION in $DEPS/root
  build.sh:  QT5_INCLUDE=$DEPS/root/usr/include/x86_64-linux-gnu/qt5 TARGET_QT=$LIB
  run:       LD_LIBRARY_PATH=$LIB QT_PLUGIN_PATH=$LIB/qt5/plugins QML2_IMPORT_PATH=$LIB/qt5/qml
EOF
if [ -n "$missing" ]; then
    echo "missing on this system (install, or fetch with apt-get download + dpkg -x into $DEPS/root):"
    echo "$missing" | sed 's/^/  /'
fi
