#!/bin/bash
# GitHub 릴리스 만들기: 앱 빌드(전체 임시 서명) → zip(앱 안 업데이트용) · dmg(사람이 받는 것, 끌어다 놓는 설치 창) · SHA256SUMS → gh release
# 맥 네이티브 앱(mac/)도 묶어 hudson-fleet-native-<버전>-mac-arm64.zip 으로 함께 올린다 (네이티브 앱의 업데이트용)
#   scripts/release.sh 0.5.3 <노트.md>
# 먼저: app/tauri.conf.json·Cargo.toml 버전을 올리고 커밋해 main 을 올려 둔다(git push). dmg 는 dmgbuild 가 필요하다 (pip install dmgbuild, 또는 DMGBUILD=<경로>)
set -euo pipefail
VER="${1:?버전을 적어 주세요 (예: 0.5.3)}"
NOTES="${2:?릴리스 노트 파일을 적어 주세요}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DMGBUILD="${DMGBUILD:-dmgbuild}"
cd "$ROOT"

conf=$(python3 -c 'import json; print(json.load(open("app/tauri.conf.json"))["version"])')
[ "$conf" = "$VER" ] || { echo "app/tauri.conf.json 의 버전($conf)이 $VER 가 아니에요" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "커밋하지 않은 바뀜이 있어요" >&2; exit 1; }
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || { echo "main 을 먼저 올려 주세요 (git push)" >&2; exit 1; }
command -v "$DMGBUILD" >/dev/null || { echo "dmgbuild 가 없어요 (pip install dmgbuild 또는 DMGBUILD=<경로>)" >&2; exit 1; }

(cd app && cargo tauri build)
APP="$ROOT/target/release/bundle/macos/hudson-fleet.app"
[ "$(defaults read "$APP/Contents/Info.plist" CFBundleShortVersionString)" = "$VER" ] || { echo "빌드한 앱 버전이 $VER 가 아니에요" >&2; exit 1; }
codesign --verify --deep --strict "$APP"

OUT="$ROOT/target/release/dist-$VER"
rm -rf "$OUT" && mkdir -p "$OUT"
ZIP="hudson-fleet-$VER-mac-arm64.zip"
NZIP="hudson-fleet-native-$VER-mac-arm64.zip"
DMG="hudson-fleet-$VER-mac-arm64.dmg"
(cd "$(dirname "$APP")" && ditto -c -k --sequesterRsrc --keepParent hudson-fleet.app "$OUT/$ZIP")
NAPP="$ROOT/mac/build/hudson-fleet.app"
mac/build.sh >/dev/null
[ "$(defaults read "$NAPP/Contents/Info.plist" CFBundleShortVersionString)" = "$VER" ] || { echo "네이티브 앱 버전이 $VER 가 아니에요" >&2; exit 1; }
(cd "$(dirname "$NAPP")" && ditto -c -k --sequesterRsrc --keepParent hudson-fleet.app "$OUT/$NZIP")
"$DMGBUILD" -s scripts/dmg-settings.py -D app="$APP" -D bg="$ROOT/scripts/dmg/background.png" "hudson-fleet" "$OUT/$DMG" 2>&1 | grep -v deprecated || true
(cd "$OUT" && shasum -a 256 "$ZIP" "$DMG" "$NZIP" > SHA256SUMS)

# 받은 사본(격리 표시)도 서명이 온전한지
CHECK="$OUT/check" && mkdir -p "$CHECK"
ditto -x -k "$OUT/$ZIP" "$CHECK"
xattr -w com.apple.quarantine "0081;$(printf %x "$(date +%s)");Safari;" "$CHECK/hudson-fleet.app"
codesign --verify --deep --strict "$CHECK/hudson-fleet.app"
mkdir -p "$CHECK/native"
ditto -x -k "$OUT/$NZIP" "$CHECK/native"
xattr -w com.apple.quarantine "0081;$(printf %x "$(date +%s)");Safari;" "$CHECK/native/hudson-fleet.app"
codesign --verify --deep --strict "$CHECK/native/hudson-fleet.app"
rm -rf "$CHECK"

gh release create "v$VER" --target main --title "hudson-fleet $VER" --notes-file "$NOTES" "$OUT/$DMG" "$OUT/$ZIP" "$OUT/$NZIP" "$OUT/SHA256SUMS"
echo "릴리스: v$VER ($OUT)"
