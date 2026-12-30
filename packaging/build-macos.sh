#!/bin/bash
# Intel과 Apple 칩에서 모두 도는 앱을 dmg로 만든다. macOS에서 실행한다.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/installer
stage=target/dmg
app="$stage/Relay Tray.app"
rm -rf "$stage" && mkdir -p "$out" "$app/Contents/MacOS" "$app/Contents/Resources"

export MACOSX_DEPLOYMENT_TARGET=11.0
bins=()
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  rustup target add "$target"
  cargo build --release --locked --target "$target"
  bins+=("target/$target/release/relay-tray")
done
lipo -create "${bins[@]}" -output "$app/Contents/MacOS/relay-tray"

cp assets/icon.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
python3 tools/third_party.py aarch64-apple-darwin "$app/Contents/Resources/THIRD-PARTY-LICENSES.txt"
cp packaging/Info.plist "$app/Contents/"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$app/Contents/Info.plist"
# Apple 칩은 서명 없는 앱을 실행하지 않으므로 임시 서명을 한다. 공증은 아니다.
codesign --force --sign - "$app"

ln -s /Applications "$stage/Applications"
hdiutil create -volname "Relay Tray" -srcfolder "$stage" -format UDZO -ov "$out/relay-tray-$version-macos-universal.dmg"
