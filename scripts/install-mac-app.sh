#!/bin/bash
# Mac 앱을 새로 빌드해 /Applications 에 설치한다.
# 앱 터미널에서 돌던 세션은 앱이 다시 켜질 때 같은 세션(claude --resume, codex resume <대화 id>)으로 다시 열린다:
#   새 앱은 스스로 기록 폴더의 terms.json 에 적어 두고, 이 스크립트도 끄기 직전에 지금 도는 앱 터미널 목록을 한 번 더 적는다
#   (그 기능이 없던 예전 앱에서 바꿀 때도 이어지게).
#
#   scripts/install-mac-app.sh             빌드하고 설치
#   scripts/install-mac-app.sh --no-build  이미 빌드한 것을 설치
#   scripts/install-mac-app.sh --after 8   8초 기다렸다가 설치 (앱 터미널 안의 세션이 스스로 설치할 때, 말을 마칠 시간)
#   scripts/install-mac-app.sh --wait-idle 60
#                                          앱 터미널·앱 세션이 모두 쉬는 중(일하는 중·답 기다림이 아님)이고 도는 Job 실행(워크플로우 단계·맡긴 일 포함)이
#                                          없을 때까지 길어야 60분 기다렸다가 설치. 그 안에 쉬지 않으면 설치하지 않고 끝낸다 (하던 일이 끊기지 않게).
#                                          승인을 기다리는 워크플로우는 앱이 다시 켜지면 그대로 이어서 기다리므로 막지 않는다
set -euo pipefail
cd "$(dirname "$0")/.."

build=1
after=0
idle=0
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) build=0 ;;
    --after) after="$2"; shift ;;
    --wait-idle) idle="$2"; shift ;;
    *) echo "모르는 옵션: $1" >&2; exit 2 ;;
  esac
  shift
done

PORT="${HUDSON_FLEET_APP_PORT:-8770}"
DATA="${HUDSON_FLEET_APP_DATA:-$HOME/.hudson-fleet-app}"
# 앱 비밀 값: 켜져 있는 앱의 API 는 이 값을 X-HF-Key 머리글로 보내야 받는다 (예전 앱은 없어도 됨)
key() { cat "$DATA/secret" 2>/dev/null || true; }
APP=/Applications/hudson-fleet.app
NEW=target/release/bundle/macos/hudson-fleet.app

if [ "$build" = 1 ]; then
  (cd app && cargo tauri build)
fi
[ -d "$NEW" ] || { echo "빌드한 앱이 없어요: $NEW" >&2; exit 1; }

# 설치는 하나만: 앞서 기다리던 설치가 있으면 그것을 멈추고 이것이 맡는다 (가장 새 빌드를 넣으므로 두 번 껐다 켜지 않게)
mkdir -p "$DATA"
LOCK="$DATA/install.pid"
if [ -f "$LOCK" ]; then
  old=$(cat "$LOCK" 2>/dev/null || true)
  if [ -n "$old" ] && [ "$old" != "$$" ] && ps -p "$old" -o command= 2>/dev/null | grep -q "install-mac-app.sh"; then
    kill "$old" 2>/dev/null || true
    echo "앞서 기다리던 설치(pid $old)를 멈추고 이어 맡아요"
  fi
fi
echo $$ > "$LOCK"
trap '[ "$(cat "$LOCK" 2>/dev/null)" = "$$" ] && rm -f "$LOCK"' EXIT
sleep "$after"

# 앱 터미널·앱 세션이 모두 쉬고 도는 Job 실행이 없을 때만 (10초 동안 이어서 그러면) 설치한다.
# 앱 상태를 읽지 못하면(느림·오류) 바쁜 것으로 친다. 앱이 꺼져 있으면(연결 거절) 끊길 일이 없으니 쉬는 것으로
if [ "$idle" != 0 ]; then
  deadline=$(( $(date +%s) + idle * 60 ))
  calm=0
  while :; do
    busy=$(python3 - "$PORT" "$DATA/secret" <<'PY' || echo "앱 상태를 읽지 못함"
import json, sys, urllib.request, urllib.error
# 비밀 값은 명령 인자로 받지 않고 파일에서 읽는다 (인자는 같은 Mac 의 다른 계정도 프로세스 목록에서 볼 수 있다)
port, secret_file = sys.argv[1], sys.argv[2]
try:
    key = open(secret_file).read().strip()
except OSError:
    key = ""
def get(path):
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", headers={"X-HF-Key": key} if key else {})
    with urllib.request.urlopen(req, timeout=5) as r:
        return json.load(r)
try:
    sessions, runs, status = get("/api/sessions"), get("/api/runs"), get("/api/status")
except urllib.error.URLError as e:
    print("" if isinstance(e.reason, ConnectionRefusedError) else f"앱 상태를 읽지 못함 ({e.reason})")
    sys.exit()
except Exception as e:
    print(f"앱 상태를 읽지 못함 ({type(e).__name__}: {e})")
    sys.exit()
# 앱 터미널을 터미널 지기가 드는 판이면 앱을 다시 켜도 앱 터미널 세션이 이어지므로 기다리지 않는다 (앱 세션·Job 실행만)
held = bool(status.get("term_holders"))
busy = [(x.get("title") or x["sid"][:8]) for x in sessions if ((x.get("term") and not held) or x.get("kind") == "app") and x.get("group") in ("work", "wait")]
busy += [f"Job 실행 #{r.get('id')} {r.get('job_name') or r.get('job_id') or ''}".strip() for r in runs.get("runs", []) if r.get("status") == "running"]
print(" ".join(busy))
PY
)
    if [ -z "$busy" ]; then calm=$((calm + 1)); else calm=0; fi
    [ "$calm" -ge 2 ] && break
    if [ "$(date +%s)" -ge "$deadline" ]; then
      echo "아직 일하는 중이라 설치하지 않았어요: $busy" >&2
      exit 3
    fi
    sleep 5
  done
fi

# 기다리는 동안 앱을 새로 빌드하고 있을 수 있다: 빌드한 앱이 10초 동안 바뀌지 않을 때 넣는다 (반쯤 쓴 것을 넣지 않게)
for _ in $(seq 1 120); do
  newest=$(/usr/bin/find "$NEW" -type f -mtime -10s 2>/dev/null | head -1)
  [ -z "$newest" ] && break
  sleep 5
done

# 지금 앱 터미널에서 도는 세션을 terms.json 에 더한다 (이미 적힌 것은 그대로)
mkdir -p "$DATA"
# 머리글은 표준 입력으로 넘긴다 (-H @-): curl 의 인자에 비밀 값이 남지 않게. printf 는 셸 안에서 돌아 프로세스 목록에 없다
if terms=$(printf 'X-HF-Key: %s\n' "$(key)" | curl -s -m 5 -H @- "http://127.0.0.1:$PORT/api/terms"); then
  python3 - "$DATA/terms.json" "$terms" <<'PY'
import json, subprocess, sys
path, raw = sys.argv[1], sys.argv[2]
try:
    old = json.load(open(path))
except Exception:
    old = []
try:
    terms = json.loads(raw)
except Exception:
    terms = []
if not isinstance(terms, list):  # 비밀 값이 맞지 않는 등으로 오류 답이 오면
    terms = []
def codex_thread(pid):
    """앱 터미널의 Codex 가 쓰는 대화 id: 그 프로세스가 잡은 ~/.codex/thread-writer-locks/<id>.lock (예전 앱은 적어 두지 않았다)"""
    try:
        out = subprocess.run(["/usr/sbin/lsof", "-n", "-P", "-a", "-p", str(pid), "-Fn"], capture_output=True, text=True, timeout=10).stdout
    except Exception:
        return None
    ids = {l.split("/thread-writer-locks/")[1][:-5] for l in out.splitlines() if l.startswith("n") and "/thread-writer-locks/" in l and l.endswith(".lock")}
    ids = [i for i in ids if not i.startswith(".") and "/" not in i]
    return ids[0] if len(ids) == 1 else None

have = {k.get("sid") for k in old}
for t in terms:
    if t.get("alive") and t.get("agent") == "codex" and not t.get("thread") and t.get("pid"):
        t["thread"] = codex_thread(t["pid"])
        # 앱이 이미 적어 둔 것에도 대화 id 를 채운다
        for k in old:
            if k.get("sid") == t.get("sid") and not k.get("thread") and t["thread"]:
                k["thread"] = t["thread"]
for t in terms:
    if not t.get("alive") or not t.get("sid") or t["sid"] in have:
        continue
    cmd = t.get("cmd") or []
    agent = t.get("agent") or "claude"
    # 이어 열 때 붙일 모델·effort: Claude Code 는 --model/--effort, Codex 는 -m/-c model_reasoning_effort=…
    extra = []
    for flag in (("-m", "-c") if agent == "codex" else ("--model", "--effort")):
        if flag in cmd and cmd.index(flag) + 1 < len(cmd):
            extra += [flag, cmd[cmd.index(flag) + 1]]
    keep = {"sid": t["sid"], "folder": t.get("folder", ""), "extra": extra, "agent": agent}
    # Codex 는 쓰던 대화로 (codex resume <대화 id>)
    if t.get("thread"):
        keep["thread"] = t["thread"]
    old.append(keep)
    have.add(t["sid"])
json.dump(old, open(path, "w"), ensure_ascii=False, indent=2)
print("다시 열 세션:", len(old))
PY
fi

# 앱을 끄고 (앱 터미널 안의 Claude Code 는 대화를 저장하고 끝나고, SIGHUP 을 무시하는 Codex 는 앱이 끝까지 끈다) 바꿔 끼운 뒤 다시 켠다
# 새 앱을 먼저 옆에 복사해 둔다: 복사가 실패해도(디스크 가득 등) 지금 앱은 그대로
STAGE="/Applications/.hudson-fleet.app.new"
rm -rf "$STAGE"
cp -R "$NEW" "$STAGE"
osascript -e 'quit app "hudson-fleet"' >/dev/null 2>&1 || true
still=1
for _ in $(seq 1 20); do
  # -a: 앱 터미널 안에서 돌린 경우 앱이 이 스크립트의 조상이라 -a 없이는 보이지 않는다 (macOS pgrep)
  pgrep -a -f "$APP/Contents/MacOS/hudson-fleet-app\$" >/dev/null || { still=0; break; }
  sleep 1
done
if [ "$still" = 1 ]; then
  # 꺼지지 않은 앱의 파일을 지우면 예전 앱이 계속 돌면서 "설치했어요" 라고만 나온다: 바꾸지 않고 끝낸다
  rm -rf "$STAGE"
  echo "앱이 꺼지지 않아 설치하지 않았어요. 앱을 직접 끈 뒤 다시 실행해 주세요 (자동 제어 권한이 없으면 이렇게 될 수 있어요)" >&2
  exit 4
fi
# 예전 앱은 꺼질 때 Codex 를 끄지 않는다 (Codex 는 SIGHUP 을 무시해 터미널 없이 남는다): 앱 터미널에 있던 Codex 를 끝낸다.
# 새 앱이 같은 대화로 이어 열 때 둘이 한 대화를 잡지 않게
codex_pids=$(printf '%s' "${terms:-[]}" | python3 -c 'import json,sys
try: l = json.load(sys.stdin)
except Exception: l = []
if not isinstance(l, list): l = []
print(" ".join(str(t["pid"]) for t in l if t.get("alive") and t.get("agent") == "codex" and t.get("pid") and not t.get("held")))' || true)
if [ -n "$codex_pids" ]; then
  # 그 사이 번호가 다른 프로그램에 다시 쓰였을 수 있어 아직 codex 인 것만
  alive=""
  for pid in $codex_pids; do ps -p "$pid" -o comm= 2>/dev/null | grep -q codex && alive="$alive $pid"; done
  codex_pids=$alive
  for pid in $codex_pids; do kill -TERM "$pid" 2>/dev/null || true; done
  for _ in 1 2 3 4 5 6; do
    left=""
    for pid in $codex_pids; do kill -0 "$pid" 2>/dev/null && left="$left $pid"; done
    [ -z "$left" ] && break
    sleep 0.5
  done
  for pid in $left; do kill -KILL "$pid" 2>/dev/null || true; done
fi
rm -rf "$APP"
mv "$STAGE" "$APP"
open "$APP"
echo "설치했어요: $APP"
