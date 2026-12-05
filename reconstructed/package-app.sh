#!/bin/sh
# Opt-in distribution only: uses an existing signing identity and Keychain notary profile.
set -eu
cd "$(dirname "$0")"
: "${DEVELOPER_ID_APPLICATION:?Set an existing Developer ID Application identity}"
: "${NOTARY_PROFILE:?Set an existing notarytool Keychain profile}"
OUTPUT="$PWD/dist/Vernier-notarized.zip"
if [ -e "$OUTPUT" ] || [ -L "$OUTPUT" ]; then
    printf '%s\n' "Existing package preserved: $OUTPUT" >&2
    exit 1
fi
sh build-app.sh
STAGE=$(mktemp -d "$PWD/dist/.distribution.XXXXXXXX")
trap 'rm -rf "$STAGE"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
/usr/bin/ditto dist/Vernier.app "$STAGE/Vernier.app"
/usr/bin/codesign --force --options runtime --timestamp --sign "$DEVELOPER_ID_APPLICATION" "$STAGE/Vernier.app"
/usr/bin/codesign --verify --deep --strict "$STAGE/Vernier.app"
/usr/bin/ditto -c -k --keepParent "$STAGE/Vernier.app" "$STAGE/submit.zip"
/usr/bin/xcrun notarytool submit "$STAGE/submit.zip" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json > "$STAGE/notary.json"
STATUS=$(/usr/bin/plutil -extract status raw -o - "$STAGE/notary.json")
if [ "$STATUS" != Accepted ]; then
    ID=$(/usr/bin/plutil -extract id raw -o - "$STAGE/notary.json")
    printf 'Notarisation rejected: %s (%s)\n' "$STATUS" "$ID" >&2
    /usr/bin/xcrun notarytool log "$ID" --keychain-profile "$NOTARY_PROFILE" >&2 || true
    exit 1
fi
/usr/bin/xcrun stapler staple "$STAGE/Vernier.app"
/usr/bin/xcrun stapler validate "$STAGE/Vernier.app"
/usr/sbin/spctl --assess --type execute --verbose=2 "$STAGE/Vernier.app"
/usr/bin/ditto -c -k --keepParent "$STAGE/Vernier.app" "$STAGE/release.zip"
# Atomic no-clobber publication on the same filesystem; never publish the pre-stapled ZIP.
/bin/link "$STAGE/release.zip" "$OUTPUT"
printf 'Signed, notarized and stapled package: %s\n' "$OUTPUT"
