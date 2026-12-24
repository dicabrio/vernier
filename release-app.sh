#!/bin/sh
# Builds dist/Vernier.app, zips it and publishes it as GitHub Release v<Cargo version> with Vernier.zip.
# The website's download button picks up the .zip from the latest release.
set -eu
cd "$(dirname "$0")"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
TAG="v$VERSION"
if gh release view "$TAG" >/dev/null 2>&1; then
    printf 'Release %s bestaat al; verhoog eerst de versie in Cargo.toml.\n' "$TAG" >&2
    exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
    printf 'Er zijn niet-gecommitte wijzigingen; commit die eerst.\n' >&2
    exit 1
fi
sh build-app.sh
ZIP="dist/Vernier.zip"
rm -f "$ZIP"
/usr/bin/ditto -c -k --keepParent dist/Vernier.app "$ZIP"
git push -q origin HEAD
gh release create "$TAG" "$ZIP" --target "$(git rev-parse HEAD)" --title "Vernier $VERSION" --notes "Vernier $VERSION voor macOS (Apple Silicon, macOS 12 of nieuwer).

Installeren: pak Vernier.zip uit, sleep Vernier naar Programma's en open hem de eerste keer met rechtermuisknop → Open. De app is nog niet door Apple genotariseerd."
printf 'Gepubliceerd: %s\n' "$TAG"
