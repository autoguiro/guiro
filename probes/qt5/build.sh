#!/bin/bash
# Builds the Qt 5 probe against Qt 5 headers and the target app's own Qt libraries.
#
# Linux (g++):
#   QT5_INCLUDE  directory with QtCore/, QtGui/, QtWidgets/, QtQuick/, QtNetwork/
#                of the target's minor version (probes/qt5/fetch-qt.sh fetches them)
#   TARGET_QT    directory with the target's libQt5*.so.5 (link-time check: a
#                symbol the target's Qt lacks fails here, not inside the app)
#   TARGET_RPATH where the target's Qt lives on the machine the probe runs on
#                (default: TARGET_QT)
#   OUT          output file (default: libguiro_qt5_probe.so)
#
# macOS (clang++ from the Command Line Tools):
#   TARGET_QT    directory with the target's Qt*.framework of the same minor
#                version (an SDK such as ~/Qt/5.15.2/clang_64/lib); the
#                frameworks carry their headers, so QT5_INCLUDE is not used
#   TARGET_RPATH extra run path (default: TARGET_QT); the app's own
#                Contents/Frameworks is always searched first
#   OUT          output file (default: libguiro_qt5_probe.dylib)
#   ARCH         -arch for clang (x86_64 for Qt 5 frameworks on an arm64 Mac)
# The probe loads with DYLD_INSERT_LIBRARIES, which macOS ignores for programs
# with the hardened runtime: `guiro doctor <app>` says which case applies.
#
# guiro picks a build by the target's Qt minor version (crates/guiro-probe):
# $GUIRO_PROBE_DIR/qt5/<major.minor>/libguiro_qt5_probe.{so,dylib}.
set -euo pipefail
SRC="$(dirname "$0")/guiro_qt5_probe.cpp"

if [ "$(uname)" = Darwin ]; then
    : "${TARGET_QT:?}"
    TARGET_RPATH="${TARGET_RPATH:-$TARGET_QT}"
    OUT="${OUT:-libguiro_qt5_probe.dylib}"
    clang++ -std=c++11 -O2 -fPIC -dynamiclib -fvisibility=hidden ${ARCH:+-arch "$ARCH"} \
        -F"$TARGET_QT" "$SRC" -o "$OUT" \
        -framework QtQuick -framework QtWidgets -framework QtGui \
        -framework QtNetwork -framework QtCore \
        -Wl,-rpath,@executable_path/../Frameworks \
        -Wl,-rpath,"$TARGET_RPATH"
    echo "built $OUT"
    exit 0
fi

: "${QT5_INCLUDE:?}" "${TARGET_QT:?}"
TARGET_RPATH="${TARGET_RPATH:-$TARGET_QT}"
OUT="${OUT:-libguiro_qt5_probe.so}"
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
