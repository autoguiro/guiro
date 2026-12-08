#!/bin/bash
# Builds the probe's test application against the same Qt as the probe
# (the variables of ../build.sh: QT5_INCLUDE, TARGET_QT, TARGET_RPATH, OUT).
set -euo pipefail
: "${QT5_INCLUDE:?}" "${TARGET_QT:?}"
TARGET_RPATH="${TARGET_RPATH:-$TARGET_QT}"
OUT="${OUT:-hangui_qt5_testapp}"
SRC="$(dirname "$0")/hangui_qt5_testapp.cpp"
LINK="$(mktemp -d)"
trap 'rm -rf "$LINK"' EXIT
for l in Core Gui Widgets Quick Qml Network; do ln -sf "$TARGET_QT/libQt5$l.so.5" "$LINK/libQt5$l.so"; done
g++ -std=c++11 -O2 -fPIC \
    -I"$QT5_INCLUDE" -I"$QT5_INCLUDE/QtCore" \
    "$SRC" -o "$OUT" \
    -L"$LINK" -lQt5Quick -lQt5Qml -lQt5Widgets -lQt5Gui -lQt5Network -lQt5Core \
    -Wl,--allow-shlib-undefined \
    -Wl,-rpath,"$TARGET_RPATH"
echo "built $OUT"
