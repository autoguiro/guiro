#!/usr/bin/env bash
# Batch 31: a .dmg with the installer package of one architecture.
#
#   packaging/macos/build.sh <guiro binary> <version> <x86_64|arm64> <out dir>
#
# Neither the package nor the binary is signed with a Developer ID: there is
# no certificate (docs/releasing.md says what the user sees).
set -euo pipefail

binary="$1" version="$2" arch="$3" out="$4"
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

root="$work/root"
mkdir -p "$root/usr/local/bin" "$root/usr/local/share/guiro"
install -m 755 "$binary" "$root/usr/local/bin/guiro"
install -m 644 "$here/../config.toml" "$root/usr/local/share/guiro/config.toml"
for file in LICENSE THIRD-PARTY.txt README.md; do
    install -m 644 "$here/../../$file" "$root/usr/local/share/guiro/$file"
done
mkdir "$work/scripts"
install -m 755 "$here/postinstall" "$work/scripts/postinstall"

# `recommended`: root owns what is installed, whoever builds it.
pkgbuild --root "$root" --scripts "$work/scripts" --ownership recommended \
    --identifier io.github.autoguiro.guiro --version "$version" \
    --install-location / "$work/guiro.pkg"

host="$arch"
cat > "$work/distribution.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>guiro $version</title>
    <license file="LICENSE"/>
    <options customize="never" require-scripts="false" hostArchitectures="$host"/>
    <domains enable_localSystem="true" enable_anywhere="false" enable_currentUserHome="false"/>
    <choices-outline><line choice="guiro"/></choices-outline>
    <choice id="guiro" title="guiro"><pkg-ref id="io.github.autoguiro.guiro"/></choice>
    <pkg-ref id="io.github.autoguiro.guiro" version="$version">guiro.pkg</pkg-ref>
</installer-gui-script>
EOF
mkdir "$work/resources" "$work/dmg"
cp "$here/../../LICENSE" "$work/resources/LICENSE"
name="guiro-$version-macos-$arch"
productbuild --distribution "$work/distribution.xml" --resources "$work/resources" \
    --package-path "$work" "$work/dmg/guiro-$version.pkg"
mkdir -p "$out"
hdiutil create -quiet -volname "guiro $version" -srcfolder "$work/dmg" -fs HFS+ \
    -format UDZO -ov "$out/$name.dmg"
ls -l "$out/$name.dmg"
