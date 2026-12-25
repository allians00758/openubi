#!/bin/sh
# Builds dist/OpenUbi-x86_64.AppImage and a tarball from a release build.
# APPIMAGETOOL names the appimagetool to use.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked -p openubi
rm -rf dist && mkdir -p dist/AppDir/usr/bin dist/openubi
cp target/release/openubi dist/AppDir/usr/bin/
cp packaging/openubi.desktop packaging/openubi.svg dist/AppDir/
ln -s usr/bin/openubi dist/AppDir/AppRun
mkdir -p dist/AppDir/usr/share/doc/openubi
cp LICENSE NOTICE dist/AppDir/usr/share/doc/openubi/
cp target/release/openubi packaging/openubi.desktop packaging/openubi.svg packaging/install.sh LICENSE NOTICE README.md dist/openubi/
tar -C dist -czf dist/openubi-x86_64.tar.gz openubi
if [ -n "${APPIMAGETOOL:-}" ]; then
    ARCH=x86_64 "$APPIMAGETOOL" --appimage-extract-and-run --no-appstream dist/AppDir dist/OpenUbi-x86_64.AppImage
fi
(cd dist && sha256sum ./*.tar.gz ./*.AppImage 2>/dev/null > SHA256SUMS || true)
