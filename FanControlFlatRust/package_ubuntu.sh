#!/usr/bin/env bash
# 飞火流星 · Ubuntu 打包脚本：编译 release 并生成 .deb 安装包
# 用法：./package_ubuntu.sh
set -euo pipefail
cd "$(dirname "$0")"

VERSION="$(cat VERSION | tr -d '[:space:]')"
if ! command -v cargo >/dev/null 2>&1; then
    [ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
fi

echo "[1/4] cargo build --release"
cargo build --release

BIN=target/release/FeiHuoLiuXing
OUT=dist/ubuntu
PKG="$OUT/feihuoliuxing_${VERSION}_amd64"

echo "[2/4] 组装 deb 目录"
rm -rf "$PKG"
mkdir -p "$PKG/DEBIAN" \
         "$PKG/usr/bin" \
         "$PKG/usr/share/applications" \
         "$PKG/usr/share/icons/hicolor/256x256/apps" \
         "$PKG/usr/share/doc/feihuoliuxing"

install -m 755 "$BIN" "$PKG/usr/bin/feihuoliuxing"
install -m 644 linux/feihuoliuxing.desktop "$PKG/usr/share/applications/feihuoliuxing.desktop"
install -m 644 resources/icon.png "$PKG/usr/share/icons/hicolor/256x256/apps/feihuoliuxing.png"
install -m 644 linux/README.md "$PKG/usr/share/doc/feihuoliuxing/README.md" 2>/dev/null || true

SIZE_KB=$(du -sk "$PKG/usr" | cut -f1)
cat > "$PKG/DEBIAN/control" <<CTRL
Package: feihuoliuxing
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: ${SIZE_KB}
Maintainer: FeiHuoLiuXing <feihuoliuxing@local>
Depends: libc6 (>= 2.35), libx11-6, libxcb1, libxkbcommon0, libgl1
Recommends: lm-sensors, smartmontools, curl, zenity
Description: 飞火流星 - 硬件监控与系统工具箱（Ubuntu 版）
 纯 Rust 编写的硬件监控与系统工具箱：温度/风扇/负载监控、CPU/主板/内存/显卡/硬盘信息、
 性能跑分、Ubuntu 软件商店（apt / snap / flatpak 自动适配）、软件卸载、开机启动管理、垃圾清理。
CTRL

cat > "$PKG/DEBIAN/postinst" <<'POST'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q /usr/share/icons/hicolor || true
fi
POST
cat > "$PKG/DEBIAN/postrm" <<'POST'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
POST
chmod 755 "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/postrm"

echo "[3/4] dpkg-deb 打包"
dpkg-deb --build --root-owner-group "$PKG" "$OUT/FeiHuoLiuXing_${VERSION}_amd64.deb"
cp "$BIN" "$OUT/FeiHuoLiuXing"
echo "[4/4] 完成："
ls -lh "$OUT/FeiHuoLiuXing_${VERSION}_amd64.deb" "$OUT/FeiHuoLiuXing"
