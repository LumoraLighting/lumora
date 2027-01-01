#!/bin/bash
# Package the verified app. Signing credentials stay in the macOS keychain.
set -euo pipefail
set +x
here=$(cd "$(dirname "$0")" && pwd)
out="$here/../../target/mac"
cd "$out"
codesign --verify --deep --strict Lumora.app
version=$(plutil -extract CFBundleShortVersionString raw Lumora.app/Contents/Info.plist)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
name="Lumora-$version-arm64.dmg"
work=$(mktemp -d "$PWD/.dmg.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
disk="$work/disk"
mkdir "$disk"
app="$disk/Lumora.app"
ditto Lumora.app "$app"
ln -s /Applications "$disk/Applications"
signed=false
if [[ -n ${LUMORA_SIGN_IDENTITY:-} ]]; then
    : "${LUMORA_NOTARY_PROFILE:?Choose a notarytool keychain profile}"
    sign() {
        codesign --force --timestamp --options runtime --sign "$LUMORA_SIGN_IDENTITY" "$1"
    }
    notarize() {
        xcrun notarytool submit "$1" --keychain-profile "$LUMORA_NOTARY_PROFILE" --wait
        xcrun stapler staple "$2"
        xcrun stapler validate "$2"
    }
    while IFS= read -r -d '' file; do
        if file -b "$file" | grep -q 'Mach-O'; then sign "$file"; fi
    done < <(find "$app/Contents" -type f \( -perm -111 -o -name '*.so' -o -name '*.dylib' \) -print0)
    sign "$app"
    ditto -c -k --keepParent "$app" "$work/Lumora.zip"
    notarize "$work/Lumora.zip" "$app"
    signed=true
    first="This copy has a Developer ID signature and was notarized by Apple."
else
    first="This copy has only a local signature. If macOS blocks the first launch,\nopen System Settings, then Privacy & Security. Find Lumora under Security,\nchoose Open Anyway and confirm. Do this only for a download you trust."
fi
awk -v first="$first" '$0 == "@FIRST_OPEN@" {print first; next} {print}' "$here/READ-ME-FIRST.txt" > "$disk/READ-ME-FIRST.txt"
codesign --verify --deep --strict "$app"
hdiutil create -quiet -volname Lumora -fs HFS+ -srcfolder "$disk" -format UDZO "$work/$name"
if $signed; then
    sign "$work/$name"
    notarize "$work/$name" "$work/$name"
    echo "Developer ID signed and notarized."
else
    echo "Ad hoc signed app. Disk image unsigned."
fi
hdiutil verify -quiet "$work/$name"
(cd "$work" && shasum -a 256 "$name" > "$name.sha256")
mv "$work/$name" "$work/$name.sha256" .
echo "$name and $name.sha256"
