#!/bin/bash
# GitHub 릴리스 만들기 — 맥 네이티브 앱(mac/)만 올린다 (예전 앱(Tauri, app/)은 0.5.25 부터 올리지 않음):
#   dmg  hudson-fleet-<버전>-mac-arm64.dmg         사람이 받는 것 (끌어다 놓는 설치 창)
#   zip  hudson-fleet-native-<버전>-mac-arm64.zip  앱 안 [업데이트] 가 받는 것 (이미 깔린 앱이 이 이름을 찾으므로 이름을 바꾸지 않는다)
#   SHA256SUMS
#   scripts/release.sh 0.5.25 <노트.md>
# 먼저: Cargo.toml 버전을 올리고 커밋해 main 을 올려 둔다(git push). dmg 는 dmgbuild 가 필요하다 (pip install dmgbuild, 또는 DMGBUILD=<경로>)
set -euo pipefail
VER="${1:?버전을 적어 주세요 (예: 0.5.25)}"
NOTES="${2:?릴리스 노트 파일을 적어 주세요}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DMGBUILD="${DMGBUILD:-dmgbuild}"
cd "$ROOT"

ver=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
[ "$ver" = "$VER" ] || { echo "Cargo.toml 의 버전($ver)이 $VER 가 아니에요" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "커밋하지 않은 바뀜이 있어요" >&2; exit 1; }
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || { echo "main 을 먼저 올려 주세요 (git push)" >&2; exit 1; }
command -v "$DMGBUILD" >/dev/null || { echo "dmgbuild 가 없어요 (pip install dmgbuild 또는 DMGBUILD=<경로>)" >&2; exit 1; }

# 네이티브 앱 (서버를 함께 빌드해 안에 넣는다)
NAPP="$ROOT/mac/build/hudson-fleet.app"
mac/build.sh >/dev/null
[ "$(defaults read "$NAPP/Contents/Info.plist" CFBundleShortVersionString)" = "$VER" ] || { echo "네이티브 앱 버전이 $VER 가 아니에요" >&2; exit 1; }
codesign --verify --deep --strict "$NAPP"
# 고정 서명이어야 한다: 깔린 앱은 같은 인증서로 서명된 새 앱만 업데이트로 받는다 (임시 서명으로 올리면 업데이트가 막힘)
# (pipefail 이라 grep -q 가 일찍 끝나면 파이프가 실패로 보이므로 먼저 받아 둔다)
SIGNINFO=$(codesign -dvv "$NAPP" 2>&1)
grep -qx "Authority=hudson-fleet Code Signing" <<< "$SIGNINFO" || { echo "네이티브 앱이 \"hudson-fleet Code Signing\" 인증서로 서명되지 않았어요 (키체인에 인증서가 있는지 봐 주세요)" >&2; exit 1; }
# 안의 서버 실행 파일도 같은 인증서·고정 이름이어야 한다 (임시 서명이면 업데이트마다 폴더 권한을 다시 묻는다)
SRVINFO=$(codesign -dvv "$NAPP/Contents/Resources/bin/hudson-fleet" 2>&1)
grep -qx "Authority=hudson-fleet Code Signing" <<< "$SRVINFO" && grep -qx "Identifier=app.hudson-fleet.server" <<< "$SRVINFO" \
  || { echo "앱 안의 서버 실행 파일이 \"hudson-fleet Code Signing\" 인증서·app.hudson-fleet.server 로 서명되지 않았어요" >&2; exit 1; }

OUT="$ROOT/target/release/dist-$VER"
rm -rf "$OUT" && mkdir -p "$OUT"
NZIP="hudson-fleet-native-$VER-mac-arm64.zip"
DMG="hudson-fleet-$VER-mac-arm64.dmg"
(cd "$(dirname "$NAPP")" && ditto -c -k --sequesterRsrc --keepParent hudson-fleet.app "$OUT/$NZIP")
"$DMGBUILD" -s scripts/dmg-settings.py -D app="$NAPP" -D bg="$ROOT/scripts/dmg/background.png" "hudson-fleet" "$OUT/$DMG" 2>&1 | grep -v deprecated || true
(cd "$OUT" && shasum -a 256 "$DMG" "$NZIP" > SHA256SUMS)

# 받은 사본(격리 표시)도 서명이 온전한지 — 업데이트 zip, 그리고 dmg 안의 앱
CHECK="$OUT/check" && mkdir -p "$CHECK"
ditto -x -k "$OUT/$NZIP" "$CHECK"
xattr -w com.apple.quarantine "0081;$(printf %x "$(date +%s)");Safari;" "$CHECK/hudson-fleet.app"
codesign --verify --deep --strict "$CHECK/hudson-fleet.app"
rm -rf "$CHECK"
MP=$(hdiutil attach -nobrowse -readonly "$OUT/$DMG" 2>/dev/null | awk -F'\t' '/\/Volumes\//{print $NF}')
trap 'hdiutil detach -quiet "$MP" 2>/dev/null || true' EXIT
codesign --verify --deep --strict "$MP/hudson-fleet.app"
[ "$(defaults read "$MP/hudson-fleet.app/Contents/Info.plist" CFBundleIdentifier)" = "app.hudson-fleet.native" ] || { echo "dmg 안의 앱이 네이티브 앱이 아니에요" >&2; exit 1; }
hdiutil detach -quiet "$MP"; trap - EXIT

gh release create "v$VER" --target main --title "hudson-fleet $VER" --notes-file "$NOTES" "$OUT/$DMG" "$OUT/$NZIP" "$OUT/SHA256SUMS"
echo "릴리스: v$VER ($OUT)"
