#!/bin/bash
# Builds the Qt 5 probe against Qt 5 headers and the target app's own Qt libraries.
#   QT5_INCLUDE  directory with QtCore/, QtGui/, QtWidgets/, QtQuick/, QtNetwork/
#                of the target's minor version (probes/qt5/fetch-qt.sh fetches them)
#   TARGET_QT    directory with the target's libQt5*.so.5 (link-time check: a
#                symbol the target's Qt lacks fails here, not inside the app)
#   TARGET_RPATH where the target's Qt lives on the machine the probe runs on
#                (default: TARGET_QT)
#   OUT          output file (default: libhangui_qt5_probe.so)
#
# hangui picks a build by the target's Qt minor version (crates/hangui-probe):
# $HANGUI_PROBE_DIR/qt5/<major.minor>/libhangui_qt5_probe.so.
set -euo pipefail
: "${QT5_INCLUDE:?}" "${TARGET_QT:?}"
TARGET_RPATH="${TARGET_RPATH:-$TARGET_QT}"
OUT="${OUT:-libhangui_qt5_probe.so}"
SRC="$(dirname "$0")/hangui_qt5_probe.cpp"
LINK="$(mktemp -d)"
trap 'rm -rf "$LINK"' EXIT
for l in Core Gui Widgets Quick Qml Network; do ln -sf "$TARGET_QT/libQt5$l.so.5" "$LINK/libQt5$l.so"; done
g++ -std=c++11 -O2 -fPIC -shared -fvisibility=hidden \
    -I"$QT5_INCLUDE" -I"$QT5_INCLUDE/QtCore" \
    "$SRC" -o "$OUT" \
    -L"$LINK" -lQt5Quick -lQt5Widgets -lQt5Gui -lQt5Network -lQt5Core \
    -static-libstdc++ -static-libgcc \
    -Wl,--no-undefined -Wl,--allow-shlib-undefined \
    -Wl,-rpath,"$TARGET_RPATH"
echo "built $OUT"
