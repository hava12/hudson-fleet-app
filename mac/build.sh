#!/bin/bash
# 맥 네이티브 앱 묶기: SwiftPM 으로 빌드하고 .app 으로 묶는다. 서버 실행 파일(target/release/hudson-fleet)을 함께 넣는다.
#   mac/build.sh            → mac/build/hudson-fleet.app
#   mac/build.sh --no-server → 서버 실행 파일 없이 (늘 켜져 있는 서버에 붙을 때)
#   mac/build.sh --install   → 묶은 뒤 /Applications/hudson-fleet.app 에 깐다. 그 자리에 예전 앱(Tauri, 번들 ID dev.hudson.fleet)이 있으면
#                              지우지 않고 'hudson-fleet 예전.app' 으로 옮겨 둔다 (켜져 있으면 깔지 않음)
# 시험: HF_VERSION(번들 버전) · HF_BUNDLE_ID(번들 ID) 로 바꿔 묶을 수 있다
# 서명: 이 Mac 키체인에 "hudson-fleet Code Signing" 인증서(자체 서명, 코드 서명 전용)가 있으면 늘 그 인증서로 서명한다 —
#   서명이 같아야 macOS 가 한 번 허용한 권한(문서·데스크탑 폴더 등)을 업데이트해도 다시 묻지 않는다. 없으면 임시 서명(-). HF_SIGN_ID 로 바꿈
set -euo pipefail
cd "$(dirname "$0")"
ROOT="$(cd .. && pwd)"
VERSION="${HF_VERSION:-$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)}"
BUNDLE_ID="${HF_BUNDLE_ID:-app.hudson-fleet.native}"
NO_SERVER=0; INSTALL=0
for a in "$@"; do case "$a" in --no-server) NO_SERVER=1 ;; --install) INSTALL=1 ;; *) echo "모르는 옵션: $a" >&2; exit 2 ;; esac; done
swift build -c release --product HudsonFleet >/dev/null
BIN="$(swift build -c release --show-bin-path)"
# HF_APP_OUT: 다른 자리에 묶기 (시험용 — 쓰고 있는 앱을 덮지 않게)
APP="${HF_APP_OUT:-build/hudson-fleet.app}"
# 예전 이름(베타)으로 묶어 둔 것은 지운다
[ -z "${HF_APP_OUT:-}" ] && rm -rf "build/hudson-fleet 베타.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin"
cp "$BIN/HudsonFleet" "$APP/Contents/MacOS/HudsonFleet"
# Ghostty 엔진의 자원(셰이더·글꼴 정보): 없으면 터미널을 만들 때 멈춘다
cp -R "$BIN/GhosttyKit_GhosttyTerminal.bundle" "$APP/Contents/Resources/"
if [ "$NO_SERVER" = 0 ]; then
  (cd "$ROOT" && cargo build --release -p hudson-fleet >/dev/null 2>&1)
  cp "$ROOT/target/release/hudson-fleet" "$APP/Contents/Resources/bin/hudson-fleet"
fi
cp "$ROOT/app/icons/icon.icns" "$APP/Contents/Resources/AppIcon.icns"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>hudson-fleet</string>
  <key>CFBundleDisplayName</key><string>hudson-fleet</string>
  <key>CFBundleIdentifier</key><string>${BUNDLE_ID}</string>
  <key>CFBundleExecutable</key><string>HudsonFleet</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict>
</plist>
PLIST
SIGN_ID="${HF_SIGN_ID:-hudson-fleet Code Signing}"
if [ "$SIGN_ID" = "-" ] || ! security find-identity -p codesigning 2>/dev/null | grep -qF "\"$SIGN_ID\""; then SIGN_ID="-"; fi
# 서버 실행 파일(Resources/bin)은 --deep 이 건드리지 않아(코드 자리가 아님) 링커의 임시 서명(cdhash, 빌드마다 바뀜) 그대로 남았다.
# 폴더를 읽고 터미널을 붙잡는(term-hold) 것이 이 파일이라, 앱과 같은 인증서·고정 이름으로 먼저 서명해야 업데이트 뒤 권한을 다시 묻지 않는다.
# (안쪽을 먼저 — 앱 서명이 Resources 를 봉인하므로)
SERVER="$APP/Contents/Resources/bin/hudson-fleet"
if [ -f "$SERVER" ]; then
  codesign --force -s "$SIGN_ID" --identifier app.hudson-fleet.server "$SERVER" >/dev/null 2>&1 \
    || { [ "$SIGN_ID" != "-" ] && echo "\"$SIGN_ID\" 인증서로 서버를 서명하지 못했어요 (키체인이 잠겼는지 봐 주세요)" >&2 && exit 1; }
fi
if [ "$SIGN_ID" != "-" ]; then
  codesign --force --deep -s "$SIGN_ID" "$APP" >/dev/null 2>&1 || { echo "\"$SIGN_ID\" 인증서로 서명하지 못했어요 (키체인이 잠겼는지 봐 주세요)" >&2; exit 1; }
else
  codesign --force --deep -s - "$APP" >/dev/null 2>&1 || true
fi
codesign --verify --deep --strict "$APP"
[ -f "$SERVER" ] && codesign --verify --strict "$SERVER"
if [ "$INSTALL" = 1 ]; then
  DEST="/Applications/hudson-fleet.app"
  running() { pgrep -f "$1/Contents/MacOS/HudsonFleet" >/dev/null; }
  # 그 자리의 예전 앱(다른 번들 ID): 켜져 있으면 멈추고, 아니면 옆으로 옮겨 보관
  if [ -d "$DEST" ] && [ "$(defaults read "$DEST/Contents/Info.plist" CFBundleIdentifier 2>/dev/null)" != "$BUNDLE_ID" ]; then
    if pgrep -f "$DEST/Contents/MacOS/hudson-fleet-app\$" >/dev/null; then echo "예전 hudson-fleet 앱이 켜져 있어 깔지 않았어요. 그 앱을 끈 뒤 다시 해 주세요" >&2; exit 4; fi
    OLD="/Applications/hudson-fleet 예전.app"
    [ -e "$OLD" ] && OLD="/Applications/hudson-fleet 예전 $(date +%Y%m%d-%H%M%S).app"
    mv "$DEST" "$OLD"
    echo "예전 앱을 옮겨 두었어요: $OLD"
  fi
  # 지금 자리의 새 앱이 켜져 있으면 깔지 않는다 (켜진 앱의 파일을 바꾸면 꼬인다)
  if running "$DEST" && [ "$(defaults read "$DEST/Contents/Info.plist" CFBundleIdentifier 2>/dev/null)" = "$BUNDLE_ID" ]; then
    echo "hudson-fleet 이 켜져 있어 깔지 않았어요. 앱을 끈 뒤 다시 해 주세요" >&2; exit 4
  fi
  rm -rf "/Applications/.hudson-fleet.app.new"
  ditto "$APP" "/Applications/.hudson-fleet.app.new"
  rm -rf "$DEST" && mv "/Applications/.hudson-fleet.app.new" "$DEST"
  # 예전 이름(베타)으로 깔았던 것은 지운다 (같은 번들 ID 이고 꺼져 있을 때만)
  B="/Applications/hudson-fleet 베타.app"
  if [ -d "$B" ] && [ "$(defaults read "$B/Contents/Info.plist" CFBundleIdentifier 2>/dev/null)" = "$BUNDLE_ID" ] && ! running "$B"; then rm -rf "$B"; fi
  echo "깔았어요: $DEST"
fi
echo "$APP"
