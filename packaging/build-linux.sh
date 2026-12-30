#!/bin/bash
# deb 패키지를 만든다. Debian이나 Ubuntu에서 실행한다.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(dpkg --print-architecture)
out=target/installer
root=target/deb
rm -rf "$root" && mkdir -p "$out"

cargo build --release --locked
install -Dm755 target/release/relay-tray "$root/usr/bin/relay-tray"
install -Dm644 assets/icon.png "$root/usr/share/icons/hicolor/256x256/apps/relay-tray.png"
install -Dm644 packaging/relay-tray.desktop "$root/usr/share/applications/relay-tray.desktop"
doc="$root/usr/share/doc/relay-tray"
install -Dm644 LICENSE "$doc/copyright"
python3 tools/third_party.py x86_64-unknown-linux-gnu "$doc/THIRD-PARTY-LICENSES.txt"
chmod 644 "$doc/THIRD-PARTY-LICENSES.txt"

glibc=$(objdump -T target/release/relay-tray | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1 | cut -d_ -f2)
mkdir -p "$root/DEBIAN"
# 창을 그리는 라이브러리는 실행 중에 불러오므로 자동으로 찾을 수 없어 직접 적는다.
cat > "$root/DEBIAN/control" <<CONTROL
Package: relay-tray
Version: $version
Architecture: $arch
Maintainer: shim9610 <shim9610@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1, libegl1, libgl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1, procps
Recommends: xdg-desktop-portal, xdg-utils, libnotify-bin, fonts-noto-cjk
Section: utils
Priority: optional
Homepage: https://github.com/shim9610/relay-tray
Description: Tray app that keeps Claude Code Remote Control running
 Starts, stops and restarts the relay from the tray, and shuts it down
 when the app goes away. Requires Claude Code, installed separately.
 .
 Unofficial. Not made, endorsed, or supported by Anthropic.
CONTROL
dpkg-deb --build --root-owner-group "$root" "$out/relay-tray_${version}_$arch.deb"
