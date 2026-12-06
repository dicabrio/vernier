#!/bin/sh
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release --locked
APP="dist/Vernier.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/vernier "$APP/Contents/MacOS/Vernier.new"
mv -f "$APP/Contents/MacOS/Vernier.new" "$APP/Contents/MacOS/Vernier"
cp Info.plist "$APP/Contents/Info.plist"
cp plugins/file_info.py "$APP/Contents/Resources/file_info.py"
cp -R licenses "$APP/Contents/Resources/"
cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
codesign --force --sign - "$APP"
printf '\nGebouwd: %s/%s\n' "$PWD" "$APP"
