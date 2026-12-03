#!/bin/bash
# Mac 앱을 새로 빌드해 /Applications 에 설치한다.
# 앱 터미널에서 돌던 세션은 앱이 다시 켜질 때 같은 세션(claude --resume)으로 다시 열린다:
#   새 앱은 스스로 기록 폴더의 terms.json 에 적어 두고, 이 스크립트도 끄기 직전에 지금 도는 앱 터미널 목록을 한 번 더 적는다
#   (그 기능이 없던 예전 앱에서 바꿀 때도 이어지게).
#
#   scripts/install-mac-app.sh             빌드하고 설치
#   scripts/install-mac-app.sh --no-build  이미 빌드한 것을 설치
#   scripts/install-mac-app.sh --after 8   8초 기다렸다가 설치 (앱 터미널 안의 세션이 스스로 설치할 때, 말을 마칠 시간)
set -euo pipefail
cd "$(dirname "$0")/.."

build=1
after=0
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) build=0 ;;
    --after) after="$2"; shift ;;
    *) echo "모르는 옵션: $1" >&2; exit 2 ;;
  esac
  shift
done

PORT="${HUDSON_FLEET_APP_PORT:-8770}"
DATA="${HUDSON_FLEET_APP_DATA:-$HOME/.hudson-fleet-app}"
APP=/Applications/hudson-fleet.app
NEW=target/release/bundle/macos/hudson-fleet.app

if [ "$build" = 1 ]; then
  (cd app && cargo tauri build)
fi
[ -d "$NEW" ] || { echo "빌드한 앱이 없어요: $NEW" >&2; exit 1; }
sleep "$after"

# 지금 앱 터미널에서 도는 세션을 terms.json 에 더한다 (이미 적힌 것은 그대로)
mkdir -p "$DATA"
if terms=$(curl -s -m 5 "http://127.0.0.1:$PORT/api/terms"); then
  python3 - "$DATA/terms.json" "$terms" <<'PY'
import json, sys
path, raw = sys.argv[1], sys.argv[2]
try:
    old = json.load(open(path))
except Exception:
    old = []
try:
    terms = json.loads(raw)
except Exception:
    terms = []
have = {k.get("sid") for k in old}
for t in terms:
    if not t.get("alive") or not t.get("sid") or t["sid"] in have:
        continue
    cmd = t.get("cmd") or []
    extra = []
    for flag in ("--model", "--effort"):
        if flag in cmd and cmd.index(flag) + 1 < len(cmd):
            extra += [flag, cmd[cmd.index(flag) + 1]]
    old.append({"sid": t["sid"], "folder": t.get("folder", ""), "extra": extra})
    have.add(t["sid"])
json.dump(old, open(path, "w"), ensure_ascii=False, indent=2)
print("다시 열 세션:", len(old))
PY
fi

# 앱을 끄고 (앱 터미널 안의 Claude Code 는 대화를 저장하고 끝난다) 바꿔 끼운 뒤 다시 켠다
osascript -e 'quit app "hudson-fleet"' >/dev/null 2>&1 || true
for _ in $(seq 1 20); do
  pgrep -f "$APP/Contents/MacOS/hudson-fleet-app\$" >/dev/null || break
  sleep 1
done
rm -rf "$APP"
cp -R "$NEW" /Applications/
open "$APP"
echo "설치했어요: $APP"
