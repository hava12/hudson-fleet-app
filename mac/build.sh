#!/bin/bash
# 맥 네이티브 앱(베타) 묶기: SwiftPM 으로 빌드하고 .app 으로 묶는다. 서버 실행 파일(target/release/hudson-fleet)을 함께 넣는다.
#   mac/build.sh            → mac/build/hudson-fleet 베타.app
#   mac/build.sh --no-server → 서버 실행 파일 없이 (늘 켜져 있는 서버에 붙을 때)
#   mac/build.sh --install   → 묶은 뒤 /Applications/hudson-fleet 베타.app 에 깐다 (켜져 있으면 끄고 바꿔 끼운 뒤 다시 켬)
# 시험: HF_VERSION(번들 버전) · HF_BUNDLE_ID(번들 ID) 로 바꿔 묶을 수 있다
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
APP="${HF_APP_OUT:-build/hudson-fleet 베타.app}"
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
  <key>CFBundleName</key><string>hudson-fleet 베타</string>
  <key>CFBundleDisplayName</key><string>hudson-fleet 베타</string>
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
codesign --force --deep -s - "$APP" >/dev/null 2>&1 || true
codesign --verify --deep --strict "$APP"
if [ "$INSTALL" = 1 ]; then
  DEST="/Applications/hudson-fleet 베타.app"
  was=0
  if pgrep -f "$DEST/Contents/MacOS/HudsonFleet" >/dev/null; then
    was=1
    osascript -e "tell application id \"$BUNDLE_ID\" to quit" >/dev/null 2>&1 || true
    for _ in $(seq 1 40); do pgrep -f "$DEST/Contents/MacOS/HudsonFleet" >/dev/null || break; sleep 0.5; done
    pgrep -f "$DEST/Contents/MacOS/HudsonFleet" >/dev/null && { echo "켜져 있는 베타 앱이 꺼지지 않아 깔지 않았어요. 앱을 끈 뒤 다시 해 주세요" >&2; exit 4; }
  fi
  rm -rf "/Applications/.hudson-fleet 베타.app.new"
  ditto "$APP" "/Applications/.hudson-fleet 베타.app.new"
  rm -rf "$DEST" && mv "/Applications/.hudson-fleet 베타.app.new" "$DEST"
  echo "깔았어요: $DEST"
  [ "$was" = 1 ] && open "$DEST"
fi
echo "$APP"
