# hudson-fleet-app

에이전트에게 맡길 일을 Job 으로 저장하고, Job 들을 DAG(워크플로우)로 이어 돌리는 서버와 화면입니다. 여러 서버에서 돌리고, 나중에는 Mac 앱으로 감쌉니다.

- 서버는 Rust 실행 파일 하나입니다. tmux 같은 별도 프로그램이나 외부 서비스 없이 돕니다.
- 화면은 빌드 도구 없는 HTML·JS 이고, 실행 파일 안에 들어갑니다.
- 시안: https://claude.ai/artifact/He2CMgx5bMb8aM7QtPC3DY

지금 되는 것: Job 파일 읽기, Job 하나 실행(`claude -p`), 확인 명령으로 판정, 다시 시도, 멈추기, 실행 기록과 진행 출력 보기, `claude --resume` 으로 이어서 대화하기, Job 을 잇는 워크플로우(DAG)와 승인 칸·갈림길(성공/실패 갈래, 승인 칸 보기 갈래), 승인 알림(앱 이름으로, Dock 배지·메뉴 막대에 기다리는 수), Mac 앱.
아직 없는 것: 돌려보내기(거절하면 지금은 워크플로우가 실패로 끝남), 브라우저 안 터미널, 여러 서버, 로그인할 때 자동 실행.

## Mac 앱

Mac 에서는 앱으로 씁니다. 앱 안에서 서버가 돌고, 폴더 접근·알림 같은 macOS 권한을 "hudson-fleet" 이름으로 받습니다.

```
cd app && cargo tauri build      # → target/release/bundle/macos/hudson-fleet.app
scripts/install-mac-app.sh       # 빌드하고 /Applications 에 설치 (앱을 껐다 켬)
```

- **설치·재시작해도 세션이 이어집니다:** 앱 터미널에서 돌던 세션은 기록 폴더의 `terms.json` 에 적혀 있어서, 앱이 다시 켜지면 같은 세션으로 다시 열립니다 (`claude --resume <세션 id>`, 같은 모델·effort). 사람이 닫은 것([터미널 닫기]·`/exit`)은 빠집니다. 하던 일은 앱이 꺼질 때 멈추므로, 다시 열린 뒤 이어서 시키면 됩니다. `scripts/install-mac-app.sh` 는 끄기 직전에 지금 도는 앱 터미널 목록을 한 번 더 적고(이 기능이 없던 예전 앱에서 바꿀 때도 이어지게) 앱을 바꿔 끼웁니다. `--wait-idle 60` 을 주면 앱 터미널 세션이 모두 쉬는 중이 될 때까지(길어야 60분) 기다렸다가 설치해 하던 일이 끊기지 않습니다. 앱 터미널 안의 세션이 스스로 설치할 때도 이걸 쓰면, 그 세션이 말을 마친 뒤 설치되고 다시 열립니다. 설치는 하나만 돕니다: 기다리던 설치가 있으면 새로 시작한 설치가 그것을 멈추고 맡고(`<기록 폴더>/install.pid`), 넣기 직전에 빌드한 앱이 10초 동안 바뀌지 않는지 봐서 빌드 중인 것을 넣지 않습니다. 기다리는 동안 스크립트 파일을 고치면 bash 가 바뀐 파일을 이어 읽으므로, 고친 뒤에는 설치를 다시 시작합니다.

- **나를 기다리는 일 (메뉴 왼쪽 아래):** 워크플로우 승인·맡긴 일 확인·실패한 예약 실행과 함께 세션도 보입니다. 허락·답을 기다리는 세션은 "세션이 답을 기다려요"(주황 점, 늘), 일을 마친 세션은 이 앱에서 그 뒤로 아직 안 봤을 때 "세션이 일을 마쳤어요"(회색 점, 12시간 안)로 보이고, 누르면 그 세션 대화로 갑니다. 본 것은 이 브라우저에 기억합니다 (창이 앞에 있을 때 그 세션을 보고 있으면 본 것).
- **세션 새 창:** 세션 화면 위쪽의 새 창 아이콘, 칸 위 띠의 새 창 아이콘, 세션 목록 우클릭 [새 창으로 열기]로 그 세션만 보이는 창을 띄웁니다 (주소 `/?solo=1#session-<세션 id>`: 메뉴·목록·도구 줄 없음, 창 제목은 세션 이름, 큰 창의 배치 기억은 건드리지 않음). 앱은 화면의 새 창 요청을 받아 앱 창을 하나 더 띄우고, 같은 세션이면 있던 창을 앞으로 가져옵니다. 같은 터미널을 여러 창에서 보면 누른 창의 크기로 맞춥니다. 대화 속 바깥 링크(http 주소)는 기본 브라우저로 엽니다.
- 창을 닫아도 메뉴 막대에 남아 Job 이 계속 돕니다 (세션 창은 그대로 닫힘). Dock 아이콘이나 메뉴 막대의 [창 열기] 로 다시 엽니다.
- 끝내기(⌘Q 또는 메뉴 막대)를 하면 도는 claude 도 끕니다.
- 터미널에서 켠 서버가 이미 8770 에 있으면 그 서버를 그대로 보여 줍니다.
- 개발 중에는 `cargo run -p hudson-fleet-app` 으로 바로 띄울 수 있습니다 (이때 권한은 터미널 것을 빌려 씁니다).
- 처음 한 번 `cargo install tauri-cli --version "^2" --locked` 가 필요합니다. 아이콘 원본은 `app/icon-source.png` 이고, 바꾸면 `cd app && cargo tauri icon icon-source.png -o icons` 로 다시 만듭니다 (Mac 에 필요한 것만 남깁니다).

## 남은 일 맡기기

작업 기록의 남은 일(할 일·중단) 줄마다 **[맡기기]** 가 있습니다. Jira 에서 이슈를 담당자에게 배정하듯 Claude 에게 넘기는데, 배정하는 순간 바로 일을 시작합니다.

1. **어떻게:** "그 일을 남긴 세션 이어서"(그 세션의 대화를 복사해 `--resume <sid> --fork-session`, 그 세션의 폴더에서) 또는 "새로 시작"(프로젝트 코드 폴더, 없으면 세션 폴더). 대화 기록을 찾지 못하면 새로 시작합니다.
2. **권한:** 고치기(파일 수정·명령 실행) 또는 조사만(파일을 바꾸지 않음). 어느 쪽이든 커밋·push·되돌리기와 작업 기록 도구는 막습니다. 명령 앞머리로 막는 것이라 흔히 돌려 쓰는 길(`git -C … commit`, `/usr/bin/git`, `sh -c '…'`)까지는 막지만 완전한 벽은 아닙니다: 고치기로 맡길 때는 그 폴더에 커밋하지 않은 다른 작업이 없을 때가 안전합니다.
3. 뒤에서 Job 처럼 돕니다(Job id `task-<작업 번호>`, 진행 기록은 Job 화면). 끝나면 **나를 기다리는 일**에 확인 대기로 올라오고 알림이 옵니다.
4. 현황의 **맡긴 일**에서 결과 한 줄, 한 일, 바뀐 내용(맡길 때의 git 상태와 비교, 새 파일 포함)을 보고 정합니다.
   - **승인:** 작업을 완료로 닫고 결과를 비고로 남깁니다. 바뀐 내용은 직접 커밋합니다.
   - **돌려보내기:** 의견을 붙여 그 실행의 대화를 이어 다시 돌립니다.
   - **그만두기:** 작업은 남은 일로 그대로 두고, 바뀐 파일은 되돌리지 않습니다.
   - **답이 필요해요:** 맡긴 일은 사람이 정해야 할 것이 있으면 추측하지 않고 마지막 답의 `정할 것:` 아래에 묻고 멈춥니다. 그러면 확인 대기 대신 "답이 필요해요"(카드·나를 기다리는 일·맡긴 일 화면)로 보이고, 맡긴 일 화면의 답 칸에 적어 **[답하고 이어서]** 를 누르면 같은 대화로 "사람의 답" 을 받아 이어 갑니다 (`decide` 의 `answer`, 질문은 `assignments.questions`).
   - **[앱 터미널에서 이어 하기]:** 주고받기로 부족하면 그 실행의 대화를 앱 터미널에서 열어(`claude --resume <그 실행의 세션>`) 직접 묻고 답합니다. 맡긴 일은 그만두고, 그때부터는 세션에 요청한 것처럼 그 세션이 작업 기록을 닫습니다 (대화 기록을 찾지 못하면 맡긴 일은 그대로).

## Claude Code 에 MCP 연결 (작업 기록)

세션 안의 Claude 가 "이 일 시작, 끝"을 이 앱에 적으려면 작업 기록 도구를 Claude Code 에 MCP 서버로 등록해야 합니다.
앱의 **설정(사이드바 톱니바퀴) → [MCP 연결]** 을 누르면 앱이 아래 명령 하나를 실행합니다. 플러그인은 쓰지 않습니다.

```
claude mcp add --scope user hudson-fleet -- /Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app mcp
```

- Claude Code 사용자 설정(`~/.claude.json`)의 MCP 목록에 한 줄이 생깁니다. 같은 이름이 있으면 먼저 지우고 다시 등록합니다.
- 그 뒤 Claude Code 가 세션마다 이 실행 파일을 창 없이 `mcp` 로 띄우고(표준 입출력), 도구는 `mcp__hudson-fleet__task_start` 처럼 보입니다.
  도구는 앱 서버를 거치지 않고 `~/.hudson-fleet-app/fleet.db` 에 바로 적으므로 앱이 꺼져 있어도 기록됩니다.
- 상태는 `claude mcp get hudson-fleet` 로 봅니다 (Claude Code 가 한 번 띄워 본 결과까지). [연결 끊기]는 `claude mcp remove --scope user hudson-fleet` 이고, 쌓인 기록은 지우지 않습니다.
- 이미 열린 세션은 `/mcp` 에서 다시 연결하거나 새로 열어야 도구가 생깁니다.

## 서버만 실행 (Linux 서버, 개발)

```
cargo run -p hudson-fleet -- serve
```

브라우저에서 http://127.0.0.1:8770 을 엽니다.

| 옵션 | 환경 변수 | 기본값 | 뜻 |
| --- | --- | --- | --- |
| `--port` | `HUDSON_FLEET_APP_PORT` | `8770` | 화면 주소의 포트 (기존 hudson-fleet 대시보드는 8765) |
| `--jobs-dir` | `HUDSON_FLEET_JOBS_DIR` | `~/hudson-fleet-jobs` | Job 파일 폴더. 이 안의 `jobs/` 아래 `*.toml` 을 읽습니다 |
| `--data-dir` | `HUDSON_FLEET_APP_DATA` | `~/.hudson-fleet-app` | 실행 기록 DB(`fleet.db`)와 출력(`logs/<번호>.jsonl`) |
| | `CLAUDE_BIN` | `claude` | 실행할 claude. PATH 가 짧은 곳(launchd)에서는 전체 경로를 줍니다 |

예시 Job 으로 바로 해 보려면:

```
cargo run -p hudson-fleet -- serve --jobs-dir examples
```

## Job 파일

**앱에서 만들기·고치기:** 왼쪽 메뉴 **Workflows** 의 **[Job]** 칸(주소 `#jobs`)에서 **[+ 새 Job]**, 줄마다 **[고치기]·[지우기]**. 이름·일할 폴더([Finder에서 고르기])·지시문·부를 세션·세션이 없을 때 모델·effort·성공 확인 명령·허용 도구·막을 도구·시간 제한·다시 시도·결과물·예약을 적으면, 아래 규칙으로 검사한 뒤 `jobs/<이름에서 만든 id>.toml` 로 저장합니다 (저장하지 못하면 이유를 보여 주고 다시 엶). 파일 맨 위의 `#` 설명 줄은 남깁니다. 워크플로우가 쓰는 Job 은 지우지 않습니다.

`<jobs 폴더>/jobs/` 아래 TOML 파일 하나가 Job 하나입니다. 하위 폴더도 읽고, Job id 는 `jobs/` 아래 경로에서 `.toml` 을 뺀 것입니다 (`jobs/oksanggo/measure.toml` → `oksanggo/measure`). 실행을 누를 때마다 파일을 새로 읽습니다.

```toml
name = "README 한 줄 요약"          # 화면에 보이는 이름
folder = "~/dev/hudson-fleet-app"   # 에이전트가 일할 폴더 (session 이 있으면 비워도 됨: 그 세션의 폴더)
prompt = "README.md 를 읽고 한 문장으로 요약해 줘. 파일은 고치지 마."
check = "test -f README.md"         # 끝난 뒤 이 명령이 0 으로 끝나야 성공 (없으면 에이전트 결과만 봄)
tools = ["Read"]                    # 묻지 않고 쓸 도구. 여기에 없는 도구는 막힘
# session = "2f5f59f1-…"            # 부를 Claude Code 세션 id (선택). 아래 "부를 세션" 참고
model = "haiku"                     # 새로 시작할 때 모델. 없으면 claude 기본 모델
effort = "high"                     # 새로 시작할 때 생각 깊이: low·medium·high·xhigh·max (선택)
timeout = "5m"                      # 90s, 20m, 1h. 없으면 20m
retry = 0                           # 실패하면 다시 해 볼 횟수
```

모르는 이름(오타)이 있거나 형식이 틀리면 그 파일은 실행하지 않고 화면에 이유를 보입니다.

**부를 세션**: `session` 에 Claude Code 세션 id 를 적으면 (앱에서는 [부를 세션] 에서 열린 세션·최근 세션을 고름) 실행할 때 그 세션의 대화를 복사해 이어서 일합니다 (`claude -p --resume <id> --fork-session`). 그 세션이 알던 내용을 그대로 쓰고, 모델·effort 도 그 세션이 마지막에 쓰던 것으로 맞춥니다. 원래 세션은 건드리지 않아 열려 있어도 괜찮고, 끝난 세션도 대화 기록이 남아 있으면 됩니다 (폴더가 달라도 이어짐). 그 세션의 대화 기록이 없거나 `session` 을 비우면 새로 시작하며 `folder`·`model`·`effort` 를 씁니다. `session` 이 있으면 `folder` 는 비워 둬도 되고, 그러면 그 세션이 일하던 폴더(대화 기록의 `cwd`)에서 일하며 확인 명령·결과물도 그 폴더 기준입니다. `folder` 를 적으면 세션을 불러도 적은 폴더가 먼저입니다. 세션 대화 기록이 없는데 `folder` 도 비어 있으면 실행하지 않고 "일할 폴더를 정해 주세요" 로 알립니다. 어느 쪽으로 시작했는지(와 정한 폴더)는 실행 기록 맨 앞에 남습니다. 워크플로우 단계가 앞 단계 대화를 이어 가도록 정했으면 그쪽이 먼저이고, 단계마다 이 값들을 따로 정할 수도 있습니다 (아래 "단계마다 다르게"). Job 편집 창은 이름 → 지시문 → 부를 세션 → 세션이 없을 때 일할 폴더·모델·effort 순서이고, Job 목록 줄에는 부를 세션의 제목과 세션이 없을 때 쓸 모델·effort 가 보입니다.

`tools` 는 묻지 않고 허용할 도구입니다. 사람이 없으니 그 밖에 허락이 필요한 도구는 막힙니다. 다만 Claude Code 가 스스로 안전하다고 보는 읽기 작업(파일 읽기, `find`·`wc` 같은 읽기 명령)은 `tools` 에 없어도 돌 수 있습니다.

**결과물**: `artifacts = ["out/report.html", "out/*.png"]` 처럼 적으면 (Job 폴더 기준, `*` `**` 사용)

- 지시문 끝에 이 경로에 파일로 저장하라는 말을 붙이고, 그 경로에만 쓸 수 있게 허락합니다(`Edit(<경로>)`).
- 끝나면 이번 실행에서 새로 만들거나 바꾼 파일만 `~/.hudson-fleet-app/artifacts/<번호>/` 에 복사해 둡니다. 예전 파일, 20MB 넘는 파일, Job 폴더 밖을 가리키는 바로가기는 모으지 않고, 한 번에 50개까지입니다.
- 화면에서 HTML·마크다운·이미지·CSV·글자 파일을 바로 펼쳐 보고, 같은 Job·같은 경로의 이전 실행 결과물(버전)로 바꿔 볼 수 있습니다. 워크플로우의 승인 칸에서는 앞 단계 결과물을 미리 봅니다.
- HTML 은 앱과 다른 출처로 떼어 띄웁니다(`Content-Security-Policy: sandbox allow-scripts`, iframe `sandbox`). 일꾼이 만든 페이지가 이 서버의 API 를 부르거나 앱 화면을 건드리지 못합니다.
- [기본 앱으로 열기] · [Finder 에서 보기] 는 모아 둔 복사본을 엽니다.

**상세 보기** (`#wf-<id>` · `#job-<id>`): Workflows·Job 목록에서 이름이나 [자세히]를 누르면 목록 대신 한 화면에 보입니다. 워크플로우는 예약(켜기·끄기)·앞뒤로 이어지는 워크플로우·최근 30번 요약(실행·성공률·실패·평균 걸린 시간·비용 합, 비용은 단계 Job 들의 합)·단계 그래프(누르면 그 단계가 쓰는 Job, 이 단계만 바꾼 부를 세션·폴더·모델·effort, 대화를 이어 가는지, 지시문, 승인 칸이면 질문)·최근 실행. Job 은 같은 요약과 어떻게 도나(폴더·부를 세션·모델·시간 제한·다시 시도·확인 명령·결과물·묻지 않고 쓸 도구·막는 도구)·지시문 전체·쓰이는 워크플로우·마지막 성공의 결과물·최근 실행. 실행 보기에서는 [Job 자세히]·[워크플로우 자세히]로 돌아갑니다 (`GET /api/job/info?id=`, `GET /api/flow/info?id=`).

**기록 보관** (설정 → 기록 보관, `core/src/retention.rs`): 처음에는 지우지 않습니다. 7일·30일·90일·180일·1년 중 고르면 그 기간이 지난 실행의 진행 기록(`logs/<번호>.jsonl`)과 결과물 사본(`artifacts/<번호>/`)을 지웁니다. 고르는 순간 지금 지워질 실행 수와 양을 보여 주고 확인을 받은 뒤 바로 한 번 지우고, 그 뒤로는 한 시간마다 정리합니다. 실행 목록의 줄(언제·결과 한 줄·비용)은 남고, 그 실행을 열면 "보관 기간이 지나 지웠어요" 가 보입니다. 도는 실행, 승인을 기다리는 워크플로우의 실행, 확인을 기다리는 맡긴 일의 실행, 작업 기록(Tasks), Claude Code·Codex 의 대화 기록은 지우지 않습니다. 설정은 기록 폴더의 `settings.json` 에 둡니다.

## 워크플로우(Flow) 파일

**앱에서 그래프로 만들기·고치기:** 왼쪽 메뉴 **Workflows** 의 **[워크플로우]** 칸(주소 `#flows`)에서 **[+ 새 워크플로우]**, 줄마다 **[고치기]·[지우기]** (주소 `#flowedit-<id>`, 새 것은 `#flowedit`, `ui/flowedit.js`).
- 왼쪽 Job 목록에서 판으로 **끌어다 놓으면** 단계 상자가 생깁니다 (눌러서 넣으면 고른 상자 다음으로 이어서). 같은 Job 을 여러 번 써도 됩니다 (id 가 `job-2` 처럼 붙음). **[승인 칸]** 도 같은 방법으로.
- 상자 **오른쪽 점을 끌어 다음 상자에 놓으면** 순서 선이 생깁니다 (앞 단계가 성공하면 다음 단계가 돎). 서로를 기다리게 되는 선은 막습니다. 선으로 이어지지 않은 상자는 동시에 돕니다.
- 판의 빈 곳을 끌면 판이 움직이고, 우클릭하면 메뉴가 나옵니다: 상자(설정 보기·Job 고치기·복제·단계 빼기), 선(조건 바꾸기·선 지우기), 빈 곳(여기에 승인 칸 넣기·상자 자동 정렬). Workflows·Job 목록의 줄을 우클릭하면 자세히·고치기·실행·지우기. 왼쪽 목록에서 끌어 넣기는 앱 창에서도 되도록 브라우저 끌어다 놓기 대신 포인터로 끕니다.
- 상자를 끌어 옮기고, 상자·선을 눌러 오른쪽 칸에서 고칩니다: Job 단계는 "앞 단계 대화 이어받기 / 새 대화로", [Job 고치기], 승인 칸은 질문 글. 키보드로는 오른쪽 칸의 [다음 단계로 잇기], Delete 키로 지우기.
- 위쪽에서 이름·예약·이어서 시작(앞 워크플로우와 성공하면/실패하면/끝나면)을 고르고 [저장]. 아래 규칙으로 검사한 뒤 `flows/<id>.toml` 에 상자 자리(`pos = [x, y]`)까지 적습니다. [실행]은 저장한 뒤 돌립니다. [지우기](목록·편집기)는 그 워크플로우 파일만 지우고 단계로 쓰던 Job 과 지난 실행 기록은 남깁니다. 이 워크플로우가 끝나면 이어서 시작하는 워크플로우가 있으면 지우지 않고, 그 워크플로우의 [이어서 시작] 을 먼저 풀라고 알립니다.
- 선은 아직 "성공하면" 하나입니다 (실패했을 때 다른 길로 가는 분기는 다음에).

`<jobs 폴더>/flows/` 아래 TOML 파일 하나가 워크플로우 하나입니다. 단계마다 `job`(jobs/ 의 Job id) 이나 `approve`(승인 칸에 보일 질문) 중 하나를 적고, `needs` 에 먼저 끝나야 할 단계 id 를 적습니다. `id` 를 안 적으면 Job id 가 단계 id 이고, 승인 칸은 `approve` 입니다.

```toml
name = "README 요약과 파일 세기, 그리고 승인"

[[steps]]
job = "hello"

[[steps]]
job = "files"            # hello 와 동시에 돈다

[[steps]]
approve = "요약과 파일 수가 맞나요?"
needs = ["hello", "files"]
```

- `needs` 가 모두 성공한 단계부터 시작합니다. 그런 단계가 여럿이면 동시에 돕니다.
- 승인 칸에서는 멈춰서 기다립니다. 앱이 알림을 띄우고, 화면 왼쪽 "나를 기다리는 일"에 보입니다. 승인하면 다음으로, 거절하면(메모가 이유로 남음) 워크플로우가 실패로 끝납니다 (거절 갈래가 있으면 그쪽으로).
- **갈림길:** 선(needs)마다 언제 그 단계로 갈지 정합니다 (`when = { 앞단계 = "failure" }`, 안 적으면 성공하면). `"failure"` 는 앞 단계가 실패하면(승인 칸이면 거절하면), `"always"` 는 끝나면. 실패 갈래가 있는 단계의 실패는 워크플로우를 멈추지 않고 그 갈래로 갑니다. 승인 칸에 `choices = ["배포", "고쳐 줘", "그만"]` 을 적으면 승인·거절 대신 그 버튼이 보이고, 그 보기 이름을 `when` 에 적은 단계만 돕니다 (아무 선도 없는 보기를 누르면 거기서 끝). 고르지 않은 갈래의 단계는 **건너뜀**(실패 아님)이고 그 뒤로도 번지며, 여러 갈래가 다시 만나는 단계는 앞 단계가 다 끝났고(건너뜀 포함) 하나 이상이 조건에 맞으면 돕니다. 고른 보기는 "고른 것: 배포" 로 다음 단계 지시문 앞에 붙습니다. 편집기에서는 선을 눌러 조건을 고르고(선 위에 실패하면·끝나면·보기 이름이 색으로 보임), 승인 칸의 [보기 버튼] 칸에 쉼표로 적습니다. 실행 보기에서는 간 갈래의 선이 진하고 안 간 갈래는 흐립니다.
- 한 단계라도 실패하거나 멈추면 더 시작하지 않고, 도는 단계가 끝나면 실패로 끝냅니다. 남은 단계는 건너뜀입니다.
- 없는 Job, 없는 needs, 같은 id 두 번, 서로를 기다리는 단계(순환)가 있으면 그 파일은 실행하지 않고 화면에 이유를 보입니다.
- 같은 워크플로우는 한 번에 하나만 돕니다. 같은 Job 을 두 워크플로우가 동시에 쓰면 뒤의 것은 그 단계가 실패합니다.

**대화 이어 가기**: Job 단계는 앞 Job 단계의 대화(세션)를 이어서 시작합니다. 원래 세션은 그대로 두고 복사해서(`claude -p --resume <세션> --fork-session`) 이어 가므로, 갈래가 나뉘어도 서로 섞이지 않고 단계마다 따로 `claude --resume` 으로 열어 볼 수 있습니다.

- 승인 칸은 건너서 그 앞 Job 단계를 봅니다. 승인할 때 쓴 메모는 "사람 메모"로 다음 단계 지시문 앞에 붙습니다.
- 앞 단계가 여럿이면 `needs` 에 먼저 적은 단계의 대화를 잇고, 나머지 단계의 마지막 답은 지시문 앞에 붙습니다.
- 세션은 폴더별로 저장되므로, 앞 단계와 폴더가 다르면 새 대화로 시작하고 앞 단계의 답만 붙입니다.
- 새 대화로 시작하려면 그 단계에 `context = "fresh"` 를 적습니다 (앞 단계의 답은 그래도 붙습니다). 이때는 Job 설정(부를 세션이 있으면 그 세션, 없으면 새로)대로 시작합니다.

**단계마다 다르게**: 같은 Job 이라도 워크플로우마다 부를 세션·폴더·모델·effort 를 다르게 쓸 수 있습니다. Job 단계에 적으면 그 단계에서만 Job 설정 대신 씁니다 (비우면 Job 설정).

```toml
[[steps]]
job = "review"
session = "be264ba1-…"   # 이 단계에서 부를 세션. "none" 이면 Job 에 적힌 세션도 부르지 않고 새로
folder = "~/dev/other"   # 세션이 없을 때(새로 시작할 때) 일할 폴더
model = "opus"           # 세션이 없을 때 모델
effort = "max"           # 세션이 없을 때 effort
```

- 편집기에서는 상자를 누르고 오른쪽 칸의 **어떻게 시작할까요** 에서 고릅니다: 앞 단계 대화를 이어받기(기본) · Job 설정대로(`context = "fresh"`) · 다른 세션 부르기(`session = <id>`, 열린 세션·최근 세션에서 고름) · 세션 없이 새로 시작(`session = "none"`). 그 아래 **세션이 없을 때** 칸에서 폴더·모델·effort 를 고치고, 비우면 "Job 설정 (…)" 을 따릅니다. 상자에는 "· 세션 부름", "· 새로", "· Job 설정" 이 붙습니다.
- 단계에서 부를 세션을 정하면 앞 단계 대화는 잇지 않고 앞 단계의 답을 지시문 앞에 붙입니다.
- 실행 중인 워크플로우는 시작할 때의 단계 값을 기록(`flow_steps.opts`)에 남겨, 도중에 파일을 고쳐도 그 실행은 처음 값대로 갑니다.

## 예약과 연계

Jenkins 처럼 정한 시각에 저절로 돌리고(예약), 워크플로우가 끝나면 다음 워크플로우를 이어서 시작합니다(연계). 둘 다 파일 맨 위에 적습니다.

```toml
# flows/nightly.toml
name = "밤마다 점검"
schedule = "매일 02:00"

[[steps]]
job = "test-all"
```

```toml
# flows/report.toml
name = "점검 결과 정리"
after = "nightly"                                   # 앞 워크플로우(파일 id)가 성공하면 이어서
# after = { flow = "nightly", when = "failure" }    # 실패(또는 멈춤)했을 때만, "always" 는 늘

[[steps]]
job = "summarize"
```

- **예약 적는 법** (24시간제, 이 Mac 의 시간대): `매일 09:00`, `평일 09:00`, `주말 10:30`, `매주 월,수 18:00`, `매시 정각`, `매시 15분`, `30분마다`, `2시간마다`, 또는 cron 다섯 칸 `0 9 * * 1-5`. Job 파일에도 `schedule` 을 적을 수 있습니다.
- 앱(서버)이 20초마다 확인해, 지난 예약 시각이 2분 안이면 돌립니다. 같은 것이 아직 도는 중이면 그 회차는 건너뛰고 알립니다.
- 앱이 꺼져 있거나 Mac 이 잠자던 동안 지난 예약은 돌리지 않고 **놓친 예약 N번** 으로 보입니다 ([지금 실행]·[지우기]). 처음 보는 예약과 다시 켠 예약은 그때부터 셉니다.
- 화면에서 예약을 **켜기·끄기** 할 수 있습니다 (파일은 그대로, 상태는 앱 DB).
- **연계**: 앞 워크플로우가 끝나면 `after` 로 그것을 적은 워크플로우들을 시작합니다. 이어진 워크플로우의 첫 단계(needs 가 없는 단계) 지시문 앞에 `[앞 워크플로우 "…" (실행 #N, 성공) 에서 넘어온 것]` 과 끝 단계들의 마지막 답·결과물 경로가 붙습니다.
- `after` 에 없는 워크플로우를 적거나 서로를 잇는 고리가 있으면 그 파일은 실행하지 않고 이유를 보입니다.
- 실행 기록에 **누가** 시작했는지(사람 · 예약 · ← 앞 워크플로우 #번호)가 남습니다. 예약·연계로 시작한 워크플로우가 실패하거나 멈추면 알리고 "나를 기다리는 일"에 올립니다 (그 실행 화면을 열면 내려감).
- 워크플로우 화면 위쪽에 **이어지는 워크플로우** 가 나무 모양으로 보입니다.

## 실행 한 번에 일어나는 일

1. 지시문을 표준 입력으로 넘겨 `claude -p --output-format stream-json --verbose` 를 Job 폴더에서 실행합니다.
2. 출력을 한 줄씩 `logs/<번호>.jsonl` 에 남기고, 첫 줄의 세션 id 와 마지막 줄의 답·비용을 DB 에 적습니다.
3. 에이전트가 오류 없이 끝나면 `check` 를 돌립니다. 통과하면 성공, 아니면 실패이고 `retry` 가 남았으면 다시 합니다.
4. 시간 제한을 넘기거나 [멈추기] 를 누르면 claude 를 끕니다. 서버가 꺼지면 도는 중이던 실행은 다음에 켤 때 멈춤으로 정리됩니다.

서버를 Claude Code 터미널에서 켜도 Job 세션은 그 세션과 별개로 돕니다 (Claude Code 가 넣는 세션 환경 변수를 빼고 실행).

## Tasks (칸반)

메뉴의 **Tasks** 는 모든 세션의 작업을 다섯 칸으로 보여 줍니다. 남은 일과 멈춘 일은 모두, 끝난 일은 고른 기간(오늘·7일·30일)만 보입니다.

| 칸 | 들어가는 작업 | 여기로 끌어 놓으면 |
| --- | --- | --- |
| 남은 일 | 할 일 중 아무도 잡지 않은 것 | 남은 일로 되돌림. 맡긴 일이면 그만두기 |
| 하는 중 | 열린 세션의 가장 최근 할 일, 맡겨서 도는 일, 세션에 요청해 그 세션이 도는 일 | 세션에 요청할지 맡길지 고름. 확인 대기 카드면 돌려보내기 |
| 확인 대기 | 맡긴 일이 끝나 확인을 기다리는 것 | (놓을 수 없음, 저절로 옴) |
| 멈춤 | 중단 | 멈춘 이유를 적고 중단으로 |
| 끝남 | 완료·반려 | 완료나 반려를 고르고 비고를 적음. 확인 대기 카드면 승인 |

카드를 누르면 옆 칸에 자세한 내용(남은 일 형식, 결과, 흐름도)과 같은 일을 하는 버튼이 나옵니다. 주소는 `#tasks`, 카드 하나는 `#task-<작업 번호>` 입니다.

### 남은 일 형식

남은 일은 제목 2 다섯 개 아래에 적는 마크다운으로 자세히 남깁니다. 기록 도구의 `brief` 칸이고, 세션의 Claude 는 바로 하지 않고 남기는 일·멈추는 일에 이 형식을 채웁니다 (작업 기록 규칙 11). 사람은 옆 칸의 [자세히 적기]·[고치기]로 쓰고 고칩니다.

```
## 왜          필요한 이유, 누가 언제 말했나 (사용자 말은 따옴표로)
## 할 일       번호 목록으로 단계별
## 완료 조건   - [ ] 체크리스트 (확인 방법까지). 옆 칸에서 눌러 체크하면 카드에 ☑ 2/3 처럼 보임
## 지금 상태   어디까지 했나, 막힌 것, 사람이 정할 것
## 참고        파일·화면·명령·커밋·작업 #번호
```

### 세션에 요청

옆 칸의 **[세션에 요청]** 은 고른 세션이 그 일을 직접 이어서 하게 합니다. 고를 수 있는 세션은 그 일을 남긴 세션, 같은 프로젝트의 세션, 같은 폴더에서 열려 있는 세션, 새 세션입니다.

- 늘 **앱 터미널** 에서 합니다 (뒤에서 도는 복사본을 만들지 않음). 요청에는 작업 내용·남은 일 형식·덧붙인 말과 "끝나면 task_update(id=…) 로 닫으라"는 안내가 들어갑니다.
  - 앱 터미널에 열린 세션: 그 터미널에 요청을 **입력** 합니다 (일하는 중이면 Claude Code 가 다음 말로 받아 둠).
  - 끝난 세션: 앱 터미널로 이어 열고(`claude --resume <세션 id>`) 첫 마디로 요청합니다.
  - 앱 밖(Ghostty 등·뒤)에서 열린 세션: 그 창에는 입력할 수 없어 "앱 터미널로 옮겨서 요청할까요?" 를 묻고, 그러면 그 세션을 끝내고 같은 대화를 앱 터미널에서 이어 열어 요청합니다 ([앱 터미널로 옮기기] 와 같은 방법).
  - 새 세션: 그 일의 폴더에 앱 터미널 세션을 새로 띄워 요청합니다.
- 요청 창의 세션마다 어떻게 할지(앱 터미널에 입력·앱 밖에서 열림, 옮겨서·앱 터미널로 이어 열기)가 보입니다. 모델·effort 는 새로 여는 세션에만 씁니다. 권한은 Claude Code 설정 그대로입니다 (맡기기와 달리 커밋을 막지 않음).
- 새 폴더면 앱 터미널에 Claude Code 의 폴더 신뢰 물음이 먼저 뜨고, 답하면 요청을 이어서 합니다.
- 그 세션이 살아 있는 동안 카드는 하는 중에 있고, 세션이 task_update 로 닫으면 끝남으로 갑니다.

### 진행 보기

카드 옆 칸에는 대화 내용을 따로 보이지 않고 **[대화로 이동]** 만 둡니다 (요청한 세션, 없으면 그 일을 남긴 세션). 대화는 Sessions 화면에서 보고 이어서 말합니다. 맡긴 일은 [맡긴 일 보기]·[바뀐 내용 보기] 에서 봅니다.

칸반은 창 높이에 맞춰 한 화면에 보입니다. 칸에 다 들어가지 않는 카드는 숨기고 **[더보기 N]** 을 두며, 누르면 그 칸만 스크롤됩니다 (스크롤 막대는 숨김, [접기] 로 되돌림).
- 현황의 세션 옆 칸에도 같은 최근 활동(접혀 있음)과 [대화 열기]가 있습니다.

## Sessions (대화 보기·이어서 말하기)

메뉴의 **Sessions** 에서 세션을 고르면 (앱 터미널 세션은 Claude Code 화면 그대로, 나머지는) 그 세션의 대화(요청, Claude 의 말, 쓴 도구와 결과, `/` 명령과 그 결과)가 2초마다 새로 읽혀 보이고, 아래 입력창으로 이어서 말할 수 있습니다. 열린 세션이 먼저, 그 아래 대화 기록이 남은 최근 세션이 나옵니다.

### 앱 터미널

앱 안의 터미널에서 Claude Code 를 **화면 그대로** 띄우고 직접 칩니다 (Ghostty 없이). 서버가 가상 터미널(PTY)을 열어 그 안에서 `claude` 를 돌리고, 화면(xterm.js)은 웹소켓으로 붙습니다 (`core/src/term.rs`). 터미널 프로그램이면 무엇이든 같은 방식으로 띄울 수 있어 Codex 도 이 길로 붙였습니다.

- **Codex:** [+ 새 세션] 에서 Codex 프리셋을 고릅니다 (Codex 는 깔려 있을 때만, `brew install codex`, 처음 한 번은 앱 터미널에서 OpenAI 로그인). Codex 는 `codex -C <폴더> [첫 마디]` 로 띄웁니다. 프리셋 편집 창의 모델·effort 목록은 고른 에이전트를 따릅니다: Claude Code 는 Opus·Sonnet·Haiku·Fable 과 low~max, Codex 는 Codex 에 들어 있는 모델 목록(`codex debug models --bundled` 의 보이는 것, 차례대로)과 그 모델이 받는 effort(기본값은 그 모델의 기본)입니다. Codex 에는 `-m <모델> -c model_reasoning_effort="<effort>"` 로 넘깁니다. 앱이 다시 켜지면 그 터미널이 쓰던 Codex 대화를 같은 모델·effort 로 이어 엽니다 (`codex resume <대화 id> …`, 대화 id 를 모르는 예전 기록은 `--last`). 끝난 Codex 세션은 목록에 남지 않습니다.
- **Codex 대화 보기:** Codex 세션도 [터미널]·[대화] 를 고릅니다. 대화 보기는 서버가 Codex 의 공식 통로 `codex app-server`(표준 입출력 JSON-RPC)를 하나 띄워 두고 `thread/read`·`thread/turns/list` 로 읽어, Claude Code 대화와 같은 말풍선·도구 묶음으로 그립니다 (`core/src/codex.rs`). 앱 터미널의 Codex 가 지금 어느 대화를 쓰는지는 그 프로세스가 열어 둔 `~/.codex/thread-writer-locks/<대화 id>.lock` 으로 압니다 (`lsof`, 3초마다 다시 확인해 `/new` 도 따라감. 잠금 파일을 볼 수 없으면 폴더·시각으로 짐작). 세션 제목은 Codex 가 붙인 대화 이름, 모델은 Codex 모델 이름(GPT-6.2-Sol 등)으로 보입니다. 작업 중 줄("• Working … esc to interrupt")과 허락 메뉴(`› 1. Yes, proceed`, "Press enter to confirm or esc to cancel")는 Claude Code 처럼 터미널 화면에서 읽어 카드로 보이고, 카드에서 고르면 터미널에 그대로 눌러 줍니다. 이때 세션은 입력 대기로 바뀌어 나를 기다리는 일에도 뜹니다. / 자동완성은 Claude Code 명령이라 Codex 에서는 끕니다.
- **앱이 꺼질 때 Codex 도 끔:** Codex 는 SIGHUP(터미널 끊김)을 무시해 그냥 두면 터미널 없이 뒤에 남습니다. 앱이 꺼질 때 모든 앱 터미널에 SIGHUP, 3초 뒤 남은 것에 SIGTERM, 2초 뒤 SIGKILL 을 보내고 (`Terms::end_all`), 이때 끝난 것은 끝난 코드와 관계없이 다시 켤 때 이어 엽니다. 앱이 갑자기 꺼져 남은 Codex 가 있으면, 다시 켤 때 그 대화의 잠금을 잡은 터미널 없는(부모가 launchd 인) Codex 를 먼저 끝내고 이어 엽니다.
- **에이전트 표시:** 왼쪽 세션 목록·현황 카드의 테두리 선이 Claude Code 는 주황 갈색(`--ag-claude`), Codex 는 초록(`--ag-codex`)이고, 목록의 열린 세션마다 같은 색 이름표로 어떤 LLM 인지(`Claude Opus 5.5`, `Codex GPT-5.5-Codex`)가 붙습니다. 모델은 Claude Code 는 대화 기록의 마지막 답, Codex 는 그 대화의 설정에서 읽습니다 (첫 답 전에는 에이전트 이름만). 대화·터미널 칸에는 에이전트 색 테두리를 두지 않습니다 (고른 칸만 파란 테두리). 에이전트 색은 선과 이름표에만 쓰고, 진한 주황 점(나를 기다림)과 헷갈리지 않게 바탕은 칠하지 않습니다.
- **도우미 답 기다림:** 세션이 도우미(다른 세션)에게 맡긴 부탁의 답을 기다리며 일하는 중이면 보라 점과 "도우미 답 기다림 (역할)" 으로 따로 보입니다 (사람이 답할 것은 아님). 일을 마치고 쉬는 중인데 부탁이 아직 돌면 "도우미에게 맡김", 도우미 쪽은 부탁을 받은 뒤 "부탁 처리 중 (부탁한 세션)" 입니다. 목록의 상태 글, 칸 위 띠 아래 얇은 줄, 대화 위쪽에 보입니다 (`/api/sessions` 의 `waiting_on`·`serving`).
- **세션이 만들거나 고친 파일:** 칸 위 띠와 대화 위쪽의 **[파일]** 버튼(확인하지 않은 파일이 있으면 빨간 점과 그 수, 모두 확인했으면 "파일" 만)을 누르면 그 세션(과 서브에이전트)이 만들거나 고친 파일이 최근 것부터 보입니다. Claude Code 는 대화 기록의 파일 도구(Write·Edit·MultiEdit·NotebookEdit, 실패한 것은 빼고 Write 는 결과 글로 새 파일인지 덮어썼는지 가림), Codex 는 대화의 파일 바꾸기(add·update)와 그린 그림입니다 (`Live::files_of`, `codex_touches`, 기록이 늘어난 만큼만 이어 읽음). 명령(ffmpeg 등)으로 만든 파일은 그 기록에 없어서, 세션이 일한 동안(대화 기록의 첫~마지막 시각, Codex 는 터미널을 띄운 때부터) 그 세션 폴더에서 바뀐 파일도 **폴더에서 찾음** 으로 더합니다 (`folder_changes`: 숨은 폴더·node_modules·target 등은 빼고, 3만 개 항목·최근 200개까지, 홈 폴더·/ 는 훑지 않음, 20초 기억). 같은 폴더의 다른 작업이 섞일 수 있습니다. 창 위의 찾기 칸으로 이름·경로를 찾고, 영상·소리도 앱 안에서 재생합니다 (앞뒤로 옮길 수 있게 일부분 요청을 받음). **미확인 / 전체** 칸과 **모두 / 만듦 / 고침** 으로 나눠 보고, 줄마다 파일 이름·폴더 경로(길면 앞을 줄여 가까운 폴더가 보임)·시각·크기, [Finder](그 폴더를 열고 파일을 골라 둠, 파일이 없으면 남은 폴더)·[열기](기본 앱)가 있습니다. 누르면 오른쪽에서 앱 안에서 봅니다 (마크다운·HTML(떼어 띄움)·그림·CSV·글자·코드, 경로 복사). 앱 안에서 보거나 기본 앱으로 열거나 [모두 확인함]을 누르면 확인으로 적고(`file_seen` 표에 그 파일 시각), 그 뒤에 세션이 또 고치면 다시 미확인입니다. 그 세션이 만들거나 고친 파일만 열어 주고 다른 경로는 거절합니다.
- **세션 프리셋:** 세션 목록 위 **[프리셋]** 에서 에이전트·모델·effort·권한 묶음을 만들고 고치고 지웁니다 (기록 폴더의 `presets.json`, `core/src/preset.rs`). 권한은 Claude Code 면 권한 모드(`--permission-mode`: auto·acceptEdits·plan·bypassPermissions)·묻지 않고 쓸 도구(`--allowedTools`)·막을 도구(`--disallowedTools`), Codex 면 샌드박스(`-s`: read-only·workspace-write·danger-full-access)·승인(`-a`: on-request·never) 입니다. 고르는 칸은 에이전트에 맞는 것만 보입니다.
  - **[+ 새 세션] 은 프리셋을 고르는 창** 입니다: **프리셋** 드롭다운(에이전트가 여럿이면 에이전트별로 묶음, 설치 안 된 에이전트의 것은 고를 수 없음)에서 고르면 그 아래에 에이전트·모델·effort·권한 요약이 보이고, 폴더·첫 마디를 적어 [시작]. 드롭다운 옆 **[고치기]** 로 고른 프리셋을 고치고, **[+ 새 프리셋]** 으로 만들면 바로 골라집니다. 쓸 수 있는 프리셋이 하나도 없으면 프리셋 만들기 창부터 열리고([만들고 계속]), 만들면 그 프리셋으로 새 세션 창이 이어집니다 (프리셋 없이는 시작하지 않음). 마지막에 시작한 것을 기억해 다음에 열면 골라져 있습니다. 시작하면 프리셋의 모델·effort·권한 인자를 붙여 띄우고, 다시 켤 때도 같은 설정으로 이어 엽니다 (이어 열 인자에 함께 적음). 도구 목록은 여러 값을 받는 옵션이라 `--allowedTools=Read,Bash(git log:*)` 처럼 한 덩이로 넘겨 뒤의 첫 마디를 삼키지 않게 합니다.
  - Job 편집 창의 **프리셋으로 채우기** 를 고르면 세션이 없을 때 모델·effort 와 허용 도구·막을 도구를 그 값으로 채웁니다 (Claude Code 프리셋만, 이 칸은 저장하지 않음).
  - 고를 때 값을 복사해 쓰므로 프리셋을 고치거나 지워도 이미 만든 세션·Job 은 그대로입니다.
- **도우미 (세션 간 연계):** Claude 세션에 Codex 세션을 **도우미** 로 연결해 두면, Claude 가 대화 중 역할에 맞는 일(예: 그림)을 그 Codex 세션에 맡기고 답과 만든 그림 파일 경로를 받아 이어서 일합니다 (`daemon/src/helper.rs`). 슬래시 명령은 필요 없습니다: 작업 기록 도구(MCP `hudson-fleet`)에 도우미 도구가 있어 그 도구가 보이는 Claude 세션이면 씁니다.
  - **연결:** Claude 세션 위쪽 **도우미** 줄의 **[+ 도우미 연결]** 에서 역할 이름(Claude 에게 보임, 예: 그림 그리기)과 도우미 세션(열린 Codex 앱 터미널 세션), 꺼져 있을 때 띄울 Codex 프리셋을 고릅니다 (기록 폴더의 `helpers.json`). 연결은 칩으로 보이고, 칩의 [✎] 로 역할 이름·도우미 세션·프리셋을 고치고(도는 부탁은 그대로, 바꾼 설정은 다음 부탁부터, `POST /api/helper/link` 에 `id`) [×] 로 끊습니다. 세션 목록에서는 도우미 세션이 부탁하는 세션 바로 아래에 └ 로 묶이고, 이름은 "<역할> 도우미" 로 보입니다 (사람이 이름을 바꾸면 그 이름).
  - **도구:** `helper_list`(연결된 도우미와 상태) · `helper_ask(message, role?, wait_seconds?)`(맡기고 끝날 때까지, 기본 300초·많아야 600초 기다림) · `helper_wait(id)`(오래 걸려 "아직 일하는 중" 이 오면 이어서). 이 도구는 앱 서버(127.0.0.1)에 묻으므로 앱이 켜져 있어야 합니다. 작업 기록 규칙 12 가 Claude 에게 언제 쓰는지 알려 줍니다.
  - **Claude 가 도우미를 알아채게:** Claude 가 언제 부를지는 모델이 도구 설명·규칙을 보고 정하므로, 이 세션에 어떤 도우미가 있는지를 알려 줍니다. (가) **세션이 시작될 때** 작업 기록 도구가 그 세션의 도우미를 앱에 물어, 있으면 규칙 글 끝과 `helper_ask` 설명 끝에 "이 세션에 연결된 도우미가 있다: role "그림 그리기" → … 그 역할에 맞는 일은 helper_ask 로 맡긴다" 를 덧붙입니다 (늘 켜짐, 세션 시작 뒤에 연결한 것은 그 세션이 다시 열려야 보임). (나) **[도우미 알림] 훅**: 설정 화면에서 켜면 Claude Code 사용자 설정(`~/.claude/settings.json`)의 `hooks.UserPromptSubmit` 에 `(이 앱) hook prompt` 한 줄을 넣어, 사람이 말을 보낼 때마다 그 세션에 도우미가 있으면 같은 글을 덧붙입니다 (`daemon/src/hook.rs`, 도우미가 없거나 앱이 꺼져 있으면 아무것도 안 붙임, 늘 0 으로 끝나 말 보내기를 막지 않음). 다른 설정은 글자 그대로(키 순서까지) 두고 바꾸기 전 설정은 기록 폴더의 `claude-settings.before-hook.json` 에 남깁니다. 시험에서 "회사 로고를 하나 그려 줘" 라고만 했을 때, 알림이 없으면 Claude 가 SVG 를 직접 그렸고 (가)·(나) 어느 쪽이든 있으면 `helper_ask` 로 그림 도우미에게 맡겼습니다.
  - **흐름 (1초마다 한 걸음):** 차례 → (도우미가 꺼져 있으면 프리셋으로 부탁한 세션의 폴더에 띄움) → 도우미 화면이 쉬는 중(일하는 중 줄·메뉴 없이 입력창 안내가 보임)이면 `[<부탁한 세션> 세션의 부탁] …` 으로 터미널에 입력함 → 일하는 중 / 허락·폴더 믿기 메뉴가 뜨면 "도우미가 허락을 기다려요"(카드로 답함, 나를 기다리는 일에도 뜸) → 보낸 뒤 화면이 몇 초 쉬고 보낸 뒤 시작한 Codex 차례가 있으면 끝: 그 차례의 마지막 답(`final_answer`)과 그림(`imageGeneration.savedPath`)을 모아 돌려줍니다. 한 도우미에는 한 번에 부탁 하나, 30분이 넘으면 그만둡니다. 부탁은 메모리에 있어 앱을 다시 켜면 사라집니다.
  - **화면:** 부탁한 세션 위쪽에 부탁 카드(역할·부탁 글·상태와 걸린 시간·[도우미 보기]·[같이 보기](도우미를 새 창으로)·[부탁 취소], 끝나면 답과 그림 미리보기, 그림을 누르면 크게). 도우미 세션 위쪽에는 "<세션> 세션의 부탁을 처리 중" 띠와 [부탁한 세션 보기]·[부탁 취소]. 그림 미리보기는 그 부탁에 적힌 파일만 `GET /api/helper/image` 로 보입니다.
  - **Codex 도 부르고, Claude Code 도 도우미가 됨:** 앱 터미널의 Codex 세션에도 [+ 도우미 연결] 이 있고, 도우미 후보에는 앱 터미널에 열린 다른 세션(Claude Code·Codex, 다른 에이전트를 먼저)과 모든 프리셋이 보입니다. 앱이 Codex 를 띄울 때(새로 띄울 때·다시 켤 때) `-c mcp_servers.hudson-fleet.command=<앱 실행 파일>`·`args=["mcp"]`·`env={HUDSON_FLEET_MCP_SID=<그 세션>, HUDSON_FLEET_MCP_AGENT="codex", 앱 포트·기록 폴더}`·`tool_timeout_sec=660` 을 붙여 그 Codex 에만 도우미 도구를 줍니다 (`~/.codex/config.toml` 은 바꾸지 않음, `codex_mcp_args`). Codex 모드에서는 도우미 도구 셋만 보이고 규칙도 도우미 것만이며, 부른 세션은 그 환경 변수의 세션 id 로 압니다. Codex 는 도구를 부르기 전에 "Allow the hudson-fleet MCP server to run tool helper_ask?" 를 물으니 터미널이나 카드에서 허락합니다. 이 기능 전에 띄운 Codex 세션은 도구가 없어 도우미 줄에 "터미널을 닫았다 다시 열면" 안내가 보입니다 (`can_call`).
  - **Claude Code 도우미:** 입력은 같고, 받을 준비(쉬는 중 상태 + 입력창 `❯`, 메뉴 없음)·일하는 중은 Claude Code 가 알려 주는 상태와 화면으로 보고, 답은 대화 기록에서 `[<부탁한 세션> 세션의 부탁] …` 글 뒤의 Claude 답을 모읍니다 (그림 경로는 Codex 도우미만).
  - **서로 기다림 막기:** A 가 B 에게 부탁하고 기다리는 동안 B 가 A 에게(또는 A 를 기다리는 사슬로) 부탁하면 둘 다 멈추므로 받지 않고 "이 일은 직접 해 주세요" 로 돌려줍니다. 보내기 전에는 지금 연결된 도우미로 보냅니다 (그 사이 다시 연결해도 따라감).
  - 여러 칸 보기의 칸에는 부탁 카드가 아직 없습니다.
- **[+ 새 세션]** 은 늘 앱 터미널로 엽니다. 폴더는 한 칸이고 최근 폴더가 후보로 뜨며, **[Finder에서 고르기]** 로 Mac 의 폴더 고르기 창을 띄울 수도 있습니다 (`POST /api/pick-folder`). 그 폴더에서 `claude --session-id <새 번호>` (모델·effort·첫 마디를 고르면 `--model`·`--effort`·첫 마디 인자)를 띄웁니다. 처음 여는 폴더는 Claude Code 가 폴더를 믿을지 묻습니다 (터미널에서 답함).
- **[대화] 보기도 같은 세션의 다른 모습입니다:** 대화 보기에는 보이지 않는 터미널 화면(거울)이 같이 붙어, 화면 글자에서 지금 상태를 읽어 보여 줍니다. 일하는 중이면 맨 아래에 "작업 중 · Symbioting…" 한 줄과 [멈추기](Esc), 허락·보기 고르기·폴더 믿기 같은 고르기 메뉴가 뜨면 대화 안 카드(질문과 보기 버튼, [취소 (Esc)], [터미널로 보기])로 보이고, 보기를 누르면 화살표·Enter 를 대신 칩니다. 일을 마치면 대화를 바로 새로 읽습니다. 서버도 터미널마다 화면을 해석해(vt100) 둬서, 메뉴가 떠 있으면 세션 목록·대화 위쪽·나를 기다리는 일에 "입력 대기"로 보입니다. Claude Code 화면 모양이 바뀌면 메뉴를 못 읽을 수 있습니다 ([터미널로 보기]).
- 대화 위쪽의 **[터미널] · [대화]** 로 보기를 바꿉니다. [터미널]은 Claude Code 화면 그대로(허락·질문도 여기서 답함), [대화]는 말풍선이고 입력창에 적은 말은 **그 터미널에 그대로 입력합니다** (사람이 친 것과 같아서 `/` 명령도 됨, 여러 줄은 붙여넣기로).
- [이름 바꾸기]는 그 터미널에 `/rename 새 이름` 을 대신 칩니다.
- **[터미널 닫기]** 는 터미널 창을 닫을 때처럼 끝냅니다 (SIGHUP). 끝난 세션은 대화 위쪽의 **[터미널로 이어 열기]** 로 같은 번호를 다시 엽니다 (`claude --resume <세션 id>`).
- 터미널은 서버가 들고 있어서 다른 세션을 보다가 돌아오거나 창을 새로 열어도 같은 터미널에 붙습니다 (끝의 512KB 를 다시 틀고, 다시 그리게 SIGWINCH). 다시 트는 동안 화면은 그 안의 터미널 질문에 답하지 않습니다 (답하면 Claude Code 가 Esc 키 등으로 받아 버림).
- **키 입력:** Shift+Enter 는 줄바꿈(Ghostty 처럼 `CSI 13;2u`), ⌘← 줄 처음, ⌘→ 줄 끝, ⌘⌫ 줄 지우기. Mac 앱 창(WKWebView)은 한글을 조합할 때 조합 신호 대신 "바꿔 끼움"(insertReplacementText)을 보내 xterm.js 에서 글자가 빠지거나 겹치므로(xterm.js PR #5704, 아직 합쳐지지 않음), 조합 중인 글자는 커서 자리에 미리 보여 주다가 다음 글자나 다른 키를 칠 때 완성된 글자를 보냅니다. Shift·⌘·Control·Option·Caps Lock 만 누른 것은 "다른 키" 로 치지 않습니다 (쌍자음 ㄲ·ㄸ·ㅃ·ㅆ·ㅉ 이나 ㅒ·ㅖ 를 치려고 Shift 를 누를 때 보내 버리면 입력기가 그 글자를 다음 글자에서 다시 보내 "자자꾸" 처럼 두 번 들어갔음). Chrome 처럼 조합 신호가 오는 곳은 xterm.js 에 맡깁니다.
- 앱을 끄면 터미널도 닫혀 그 안의 Claude Code 도 끝납니다. 대화는 남아 있고, 앱을 다시 켜면 그때 돌던 세션이 같은 세션으로 다시 열립니다 (`terms.json`, 위 Mac 앱 참고).
- **세션 목록 우클릭:** 밖의 터미널(Ghostty 등)에서 연 세션과 뒤에서 도는 세션은 **[앱 터미널로 옮기기]** 가 뜹니다. 누르면 그 Claude Code 를 끝내고(터미널 세션은 SIGTERM, 뒤에서 도는 세션은 `claude stop`, 15초 안에 끝나지 않으면 그대로 두고 알림) 같은 세션을 앱 터미널에서 이어 엽니다 (`claude --resume <세션 id>`). 일하는 중이면 하던 일은 멈추고, 밖의 창은 셸로 돌아가니 직접 닫습니다. Claude 앱·VS Code 세션은 그 앱이 붙잡고 있어 옮기지 않습니다 (`~/.claude/sessions/<pid>.json` 의 entrypoint 가 `cli` 인 것만). 끝난 세션은 **[앱 터미널로 이어 열기]** 가 뜹니다.
- **세션 닫기:** 세션 목록과 현황 카드를 우클릭하면 **[세션 닫기]** 가 뜹니다. 밖의 터미널 세션은 세션 화면 위쪽에도 같은 버튼이 있습니다. 앱 세션과 앱 터미널은 그대로 닫고, 밖의 터미널(Ghostty 등)에서 연 세션은 SIGTERM을 보낸 뒤 10초 안에 꺼지는지 확인합니다(꺼지지 않으면 그 창에서 닫으라고 알림). 뒤에서 도는 세션은 `claude stop` 으로 멈춥니다. 대화는 남아서 다시 이어 열 수 있습니다. Claude 앱·VS Code 세션은 그 앱에서 닫습니다 (`/api/stop` 이 거절하고, 메뉴에도 뜨지 않음).
- **칸 배치와 크게 보기:** 세션 화면 위 도구 줄에서 배치를 고릅니다: 한 칸, 좌우 두 칸, 위아래 두 칸, 세 칸, 큰 칸 하나와 오른쪽 두 칸, 네 칸. 여러 칸에서는 칸마다 앱 터미널 화면이나 대화(말풍선+입력창)가 붙습니다. 앱 터미널 세션은 칸 위 띠의 [터미널|대화]로 바꾸고, 밖의 터미널·끝난 세션·앱 세션은 대화로 보입니다. 목록에서 세션을 누르면 고른 칸(파란 테두리)에 들어갑니다. 칸에 끌어다 놓거나 칸 위 띠의 이름을 눌러 바꿀 수도 있고, 이미 다른 칸에 있는 세션을 놓으면 두 칸이 맞바뀝니다. 칸 경계를 끌면 크기가 바뀌고(더블클릭하면 같은 크기, 손잡이에서 화살표 키로도), 띠의 ⤢ 나 띠 더블클릭으로 그 칸만 잠깐 크게 봅니다. **[크게 보기]** (⌘⇧F)는 앱 메뉴와 세션 목록을 숨기고 세션 칸이 창을 다 쓰게 합니다. 배치·칸의 세션·크기·크게 보기·목록 숨기기는 이 브라우저(localStorage)에 기억합니다.
- **사이드바 숨기기:** 앱 메뉴는 맨 위 hudson-fleet 옆, 세션 목록은 맨 위 [+ 새 세션] 옆의 사이드바 아이콘으로 숨깁니다. 앱 메뉴를 숨기면 왼쪽에 hudson-fleet 표시만 있는 얇은 띠가 남고 띠를 누르면 다시 보입니다. 세션 목록을 숨기면 도구 줄 맨 앞의 같은 아이콘(방향만 반대)으로 다시 엽니다. 둘 다 이 브라우저에 기억합니다.
- 웹소켓은 이 앱 화면(`http://127.0.0.1:<포트>`)에서 연 것만 받습니다 (다른 사이트가 터미널을 열지 못하게).
- 세션 목록에는 "앱 터미널"로 보입니다. 화면 파일: `ui/vendor/` (xterm.js 6.0.0, addon-fit 0.11.0, MIT).

### 앱 세션

이 앱이 Claude Code 를 "프로그램이 조종하는 모드"(`claude -p --input-format stream-json --output-format stream-json`)로 띄워 붙잡고 있는 세션입니다. Claude 데스크톱 앱·VS Code 가 Claude Code 를 돌리는 것과 같은 방식입니다 (`core/src/host.rs`).

- 화면의 [+ 새 세션] 과 끝난 세션 이어 열기는 이제 앱 터미널로 엽니다. 앱 세션은 API(`POST /api/host/start`)로 띄우며, 아래 기능은 그대로 있습니다. 새 세션 번호는 앱이 정해 `--session-id` 로 넘깁니다.
- 입력창의 말과 `/` 명령은 입력창에 친 것처럼 **사람의 말**로 갑니다 (동료 메시지가 아님). 터미널 전용 4개(`/doctor` `/color` `/focus` `/reload-plugins`)를 빼고 `/model` `/effort` `/compact` `/context` `/clear` `/usage` 와 스킬·플러그인 명령이 다 됩니다.
- **`/` 자동완성:** 입력창에 `/` 를 치면 그 세션에서 쓸 수 있는 명령이 설명과 함께 뜹니다 (위아래 화살표로 고르고 Enter·Tab, Esc 로 닫기). 목록은 세션을 띄울 때 Claude Code 에 시작 인사(`initialize`)를 보내 받습니다.
- 상태(작업 중·쉬는 중)와 모델은 출력 통로로 바로 받고, 대화는 Claude Code 가 평소처럼 대화 기록 파일에 남겨 화면이 그 파일을 읽습니다.
- **[멈추기]** 는 하던 일을 멈추고(Esc 와 같음), **[세션 닫기]** 는 세션을 끝냅니다. 대화는 남아서 다시 보내면 같은 번호로 이어서 엽니다.
- 앱을 끄면 앱 세션도 끝납니다 (입력 통로가 닫힘). 대화는 남습니다.
- **허락 묻기:** 앱 세션은 `--permission-prompt-tool stdio` 로 띄워, 허락이 필요한 일(파일 쓰기·고치기, 명령 실행 등)을 앱에 묻습니다. 세션은 답이 올 때까지 기다리고, 대화 아래(입력창 위)에 카드가 뜹니다. 세션 목록·현황에는 주황색 **입력 대기**로 보입니다.
  - **[허락]** · **[거절]** (거절할 때 할 말을 적으면 세션에 그대로 전함). 파일 쓰기·고치기 질문에는 **[이 세션 동안 파일 고치기 허락]** 도 뜹니다: 그 세션이 끝날 때까지 폴더 안 파일 만들기·고치기(파일에 쓰는 명령 포함)는 묻지 않습니다 (Claude Code 의 acceptEdits 모드, 설정 파일은 바꾸지 않음).
  - "항상 허락"은 두지 않았습니다. Claude Code 가 제안하는 규칙은 그 폴더의 `.claude/settings.local.json` 에 쓰이고, 써도 같은 명령을 또 묻는 경우가 있어서입니다.
  - **보기 질문**(Claude 가 보기를 주고 고르라고 할 때, AskUserQuestion)도 같은 카드로 뜹니다. 보기를 고르거나 직접 적어 [답 보내기], 또는 [답하지 않기].
  - 묻는 중에 [멈추기] 하면 세션이 질문을 거두고 카드도 사라집니다. 읽기만 하는 일(`ls`, 파일 읽기)은 묻지 않습니다. 앱이 다루지 못하는 다른 요청은 바로 거절해 세션이 멈춰 있지 않게 합니다.

### 다른 세션

- **열린 터미널 세션 (Ghostty·VS Code·Claude 앱·뒤에서 도는 세션):** Claude Code 의 세션 간 메시지로 보냅니다. 이 앱은 Claude 세션이 아니라 직접 보낼 수 없으므로, 전달만 하는 작은 claude(haiku, 이름 "hudson-fleet 앱")를 몇 초 띄워 `SendMessage` 로 보냅니다 (`--no-session-persistence`, 도구는 SendMessage·ListAgents 만).
  받는 세션은 "다른 세션이 보낸 메시지"로 받아 동료의 요청처럼 자기 권한 안에서 처리합니다. 일하는 중이면 지금 일을 마친 뒤 받습니다. 권한 모드가 다른 세션은 그 세션 사용자의 허락을 기다릴 수 있습니다.
- **끝난 세션:** 보내면 같은 번호를 앱 터미널로 이어서 열고 그 말을 첫 마디로 보냅니다 (`claude --resume <세션 id> "<말>"`). 첫 말이 `/` 명령이어도 됩니다.
- 앱에서 보낸 말은 대화에 "나 (앱에서)", 터미널에서 친 말은 "사용자", 다른 세션의 메시지는 노란 칸으로 보입니다.
- **모델·effort:** 대화 위쪽에 그 세션의 마지막 답을 쓴 모델·effort 가 보입니다 (현황 옆 칸, Tasks 진행 칸에도). 끝난 세션은 입력창 아래에서 모델(Opus·Sonnet·Haiku·Fable)과 effort(low~max)를 고르면 그걸로 앱 세션을 엽니다 (`--model`·`--effort`, 같은 번호로 이어짐). 앱 세션은 입력창에서 `/model`·`/effort` 로 바꿉니다. 다른 열린 세션은 밖에서 바꿀 수 없어 그 세션 창에서 바꿉니다.
- **이름 바꾸기:** 이름은 Claude Code 의 세션 이름 하나를 앱·터미널 제목·`/resume` 목록이 같이 씁니다. 앱 터미널 세션은 `/rename` 을 대신 칩니다. 끝난 세션은 대화 위쪽이나 현황 옆 칸의 [이름 바꾸기]로 바꿉니다 (대화 기록에 `/rename` 과 같은 줄을 덧붙임, 다음에 열면 그 이름). 열린 세션은 밖에서 바꿀 수 없어 그 창에서 `/rename 새 이름` 을 치면 앱에도 바로 바뀝니다.
- Tasks 의 진행 칸과 현황의 세션 옆 칸에 **[대화 열기]** 가 있습니다. 주소는 `#sessions`, `#session-<세션 id>` 입니다.

## API

모두 127.0.0.1 에서만 열립니다. 다른 주소 이름(Host)으로 온 요청과, 다른 사이트에서 온 POST(Origin)는 막습니다.

| 주소 | 하는 일 |
| --- | --- |
| `GET /api/status` | 버전, 켜진 시간, Job·기록 폴더 |
| `GET /api/jobs` | Job 목록과 Job 마다 마지막 실행 `{jobs: [{job, last_run, schedule}], problems}` |
| `POST /api/run` `{job}` | Job 실행 → `{id}`. 같은 Job 이 도는 중이면 409 |
| `GET /api/runs` | 최근 실행 50개 |
| `GET /api/runs/{id}` | 실행 하나와 진행 기록 `{run, events}` (마지막 400줄) |
| `POST /api/runs/{id}/stop` | 멈추기 |
| `GET /api/flows` | 워크플로우 목록과 마지막 실행 `{flows: [{flow, last_run, schedule, downstream}], problems}` (schedule: `{text, next, paused, missed, missed_at, last_fired, note}`) |
| `GET /api/job?id=` · `POST /api/job/save` `{id?, form}` · `POST /api/job/delete` `{id}` | Job 편집 값 읽기 `{id, form}` · 검사 뒤 저장 → `{id}` (id 없으면 새 Job) · 지우기 |
| `GET /api/flow?id=` · `POST /api/flow/save` `{id?, form}` · `POST /api/flow/delete` `{id}` | 워크플로우 편집 값 읽기 (`form.steps[].pos` 상자 자리) · 검사 뒤 저장 → `{id}` · 지우기 |
| `POST /api/flow-run` `{flow}` | 워크플로우 실행 → `{id}`. 도는 중이면 409, 파일에 문제가 있으면 422 |
| `GET /api/flow-runs` | 최근 워크플로우 실행 30개 (`waiting` 은 승인을 기다리는 단계 수) |
| `GET /api/flow-runs/{id}` | 실행 하나와 단계들 `{flow_run, steps: [{step_id, kind, needs, status, title, run, note, …}]}` |
| `POST /api/flow-runs/{id}/stop` | 워크플로우 멈추기 (도는 Job 은 끄고, 기다리던 승인은 멈춤, 남은 단계는 건너뜀) |
| `POST /api/flow-runs/{id}/decide` `{step, ok, note?}` | 승인(ok: true)·거절(ok: false) |
| `GET /api/waiting` | 나를 기다리는 일: 승인을 기다리는 워크플로우 단계(`waiting`), 확인을 기다리는 맡긴 일(`reviews`), 예약·연계로 시작해 실패한 워크플로우(`failures`) |
| `POST /api/schedule` `{key: "flow:<id>" \| "job:<id>", paused?, clear_missed?}` | 예약 켜기·끄기, 놓친 예약 표시 지우기 |
| `GET /api/runs/{id}/artifacts` | 실행 하나의 결과물과 결과물마다 버전 목록 |
| `GET /api/settings` · `POST /api/settings` `{retention_days}` | 기록 보관 기간(0·7·30·90·180·365, 0 은 지우지 않음)·쌓인 양·마지막 정리. 바꾸면 바로 한 번 정리하고 `pruned` 로 알림 |
| `GET /api/retention/preview?days=30` | 이 기간이면 지금 지워질 실행 수·양 (지우지 않음) |
| `GET /api/artifacts/{id}/raw` | 결과물 파일 그대로 (sandbox 머리글) |
| `POST /api/artifacts/{id}/open` `{how: "app" \| "finder"}` | 기본 앱으로 열기 · Finder 에서 보기 (macOS) |
| `GET /api/board?days=7` | Tasks 칸반: 남은 일·중단은 모두, 완료·반려는 최근 days 일 `{days, since, tasks: [{…, brief, col, live, asg_id, asg_state, asg_result, req_sid, req_bg, req_live}]}` (col: todo · doing · review · stopped · done) |
| `GET /api/sessions` | Sessions 탭 목록: 열린 세션 먼저, 그 아래 대화 기록이 남은 최근 세션 `[{sid, title, cwd, live, group, kind, app, last}]` |
| `POST /api/session/say` `{sid, text, model?, effort?}` | 세션에 말하기: 앱 세션은 사람의 말로(`via: app`), 앱 터미널 세션은 그 터미널에 입력함(`via: term`), 다른 열린 세션은 세션 간 메시지(`via: message`), 끝난 세션은 같은 번호를 앱 터미널로 열고 첫 마디로 보냄(`via: term, started: true, term`). model·effort 는 끝난 세션을 열 때만 |
| `POST /api/host/start` `{folder, model?, effort?, text?}` | 새 앱 세션 → `{sid}` |
| `POST /api/host/interrupt` `{sid}` · `POST /api/host/stop` `{sid}` | 앱 세션의 하던 일 멈추기 · 세션 닫기 |
| `POST /api/host/answer` `{sid, id, reply, message?, answers?}` | 앱 세션이 물은 것에 답하기. `reply`: `allow` · `allow_edits`(이 세션 동안 파일 고치기 허락) · `deny`(`message` 를 전함) · `answers`(보기 질문, `answers: {질문: 고른 보기}`). 묻는 것은 `GET /api/session/activity` 의 `host.asks` `[{id, tool, input, description, blocked_path, session_edits, question, at}]` |
| `GET /api/host/commands?sid=` | 그 세션에서 쓸 수 있는 `/` 명령 `{commands: [{name, description, argumentHint, aliases}], terminal_only}`. 앱 세션이 아니면 그 세션 폴더에서 Claude Code 를 잠깐 띄워 시작 인사로만 받음 (모델을 부르지 않고 대화도 남기지 않음, 폴더마다 한 번) |
| `POST /api/pick-folder` `{start?}` | Mac 의 폴더 고르기 창을 띄워 고른 폴더 → `{path}` (취소하면 `null`) |
| `GET /api/folders` | 새 세션 창의 폴더 후보 (앱 세션·열린 세션·최근 세션의 폴더) |
| `POST /api/term/start` `{folder?, resume?, model?, effort?, text?, cols?, rows?}` | 앱 터미널에서 Claude Code 띄우기 (새 세션은 `folder`, 끝난 세션 이어 열기는 `resume: 세션 id`) → `{id, sid}` |
| `GET /api/terms` · `POST /api/term/close` `{id}` | 앱 터미널 목록(`agent`: claude·codex) · 닫기 |
| `GET /api/helpers?sid=` · `POST /api/helper/link` `{owner, role, sid?, preset?}` · `POST /api/helper/unlink` `{id}` | 그 세션의 도우미 `{links: [{id, role, sid, preset, preset_name, alive, title, group, agent}], asks: [이 세션이 한 부탁], incoming: [이 세션이 받은 부탁]}` (`GET /api/session/activity` 의 `helpers` 에도) · 연결(같은 세션·같은 역할이면 고침) · 끊기 |
| `POST /api/helper/ask` `{owner, message, role?}` · `GET /api/helper/request?id=&wait=` · `POST /api/helper/cancel` `{id}` · `GET /api/helper/image?id=&i=` | 부탁 받기 → `{id}` · 부탁 상태 `{status: queued·starting·sent·working·waiting·done·failed·cancelled, answer, images, error, …}` (`wait` 초만큼 끝나기를 기다렸다가 답함, 많아야 600) · 취소(보낸 뒤면 도우미에 Esc) · 그 부탁의 그림 |
| `GET /api/presets` · `POST /api/preset/save` `{preset: {id?, name, agent, model?, effort?, mode?, tools?, deny?, sandbox?, approval?}}` · `POST /api/preset/delete` `{id}` | 세션 프리셋 목록 · 검사 뒤 저장 → `{id}` (id 가 없으면 새로) · 지우기. `POST /api/term/start` 는 `mode`·`tools`·`deny`(Claude Code), `sandbox`·`approval`(Codex) 도 받음 |
| `GET /api/agents` | 새 세션 창에서 고를 에이전트 `[{id, name, ok, path, install?, models: [{id, name, desc?, efforts?, default_effort?}], efforts}]` (Codex 는 PATH 에 있을 때 ok). `POST /api/term/start` 에 `agent: "codex"` 를 주면 Codex 를 띄움 |
| `POST /api/session/move` `{sid}` | 밖의 터미널·뒤에서 도는 세션을 끝내고 같은 세션을 앱 터미널에서 이어 열기 → `{id, sid, from}`. 세션 목록의 `movable` 이 옮길 수 있는지 |
| `GET /api/term/ws?id=` (웹소켓) | 터미널 화면 붙이기. 서버→화면: 바이너리 = 출력, 글 `{"t":"replay"}`…`{"t":"live"}`(지난 출력 다시 틀기)·`{"t":"exit","code"}`·`{"t":"gone"}`. 화면→서버: `{"t":"i","d":키}`·`{"t":"r","c":열,"r":줄}`. 같은 출처(Origin)만 받음 |
| `POST /api/title` `{sid, title}` | 끝난 세션의 Claude Code 이름을 바꿈 (대화 기록에 custom-title 줄). 열린 세션이면 오류 (`/rename` 안내) |
| `GET /api/session/files?sid=` | 세션이 만들거나 고친 파일 `{total, unseen, files: [{path, name, dir, kind: new·edit, at, exists, size, type, seen}]}` |
| `GET /api/session/file?sid=&path=` · `POST /api/session/file/open` `{sid, path, how: app·finder}` · `POST /api/session/files/seen` `{sid, paths?}` | 그 파일 그대로(목록에 있는 것만, sandbox 머리글, 30MB 까지) · 기본 앱으로 열기·Finder 에서 보기 · 확인으로 적기(paths 없으면 전부) |
| `GET /api/session/activity?sid=&max=` | 세션의 최근 활동과 상태 `{title, live, group, app, bg_id, kind, cwd, folder, model, effort, agent, term?, events: [{kind: user·app·peer·text·tool·tool_result…, text, at}]}` (max 기본 40, 많아야 300). Codex 터미널 세션은 Codex 대화 기록으로 채우고 `thread`(Codex 대화 id), `model_name`, `codex_error?` 가 더 붙음 |
| `GET /api/request/preview?task_id=` · `POST /api/request` `{task_id, sid?, message, model?, effort?, outside?}` · `POST /api/assignments/{id}/takeover` | 세션에 요청 창: 고를 수 있는 세션(`why`: left·project·live, `place`: term·outside·closed, `app`)과 새 세션 폴더 · 요청 → `{id, sid, kind: term·continue·move·new, term}` (앱 밖 세션이면 `{need: outside, app, movable}`, `outside: "move"` 로 다시) · 맡긴 일을 앱 터미널에서 이어 하기 |
| `POST /api/request` `{task_id, sid?, message?, model?, effort?}` | 세션에 요청 (`claude --bg [--resume sid] [--model] [--effort]`) → `{bg_id, sid, kind: continue·copy·new, attach}` |
| `GET /api/assign/preview?task_id=` | 맡기기 창: 이어서·새로 각각 어느 폴더에서 어떻게 도는지 |
| `POST /api/assign` `{task_id, mode: "continue" \| "fresh", power: "edit" \| "read"}` | 남은 일 맡기기 |
| `GET /api/assignments` | 도는 중·확인 대기인 맡긴 일 |
| `GET /api/assignments/{id}` | 맡긴 일 하나: 결과, 한 일, 실행들, 바뀐 내용 |
| `POST /api/assignments/{id}/decide` `{action: "approve" \| "return" \| "cancel", feedback?}` | 승인·돌려보내기(의견 필수)·그만두기 |
| `GET /api/mcp` | Claude Code MCP 연결 상태: `connected` · `elsewhere`(다른 실행 파일을 가리킴) · `none` · `no_claude` |
| `POST /api/mcp` `{action: "connect" \| "disconnect"}` | MCP 등록·해제 (`claude mcp add` / `remove`) |
| `GET /api/hook` · `POST /api/hook` `{action: "on" \| "off"}` | [도우미 알림] 훅 상태 `{state: on · elsewhere · off, command, current?, file}` · Claude Code 사용자 설정의 `hooks.UserPromptSubmit` 에 `(이 앱) hook prompt` 를 넣거나 뺌 |

## 폴더

| 폴더 | 하는 일 |
| --- | --- |
| `core/` | 실행기·DB·Job 파일 (서버와 Mac 앱이 같이 쓰는 Rust 라이브러리) |
| `daemon/` | 서버(`lib.rs`, Mac 앱도 씀)와 실행 파일 `hudson-fleet`: `serve`, `mcp`(작업 기록 도구), `import-old`(기존 hudson-fleet 데이터 가져오기) |
| `app/` | Mac 앱 (Tauri). 창·메뉴 막대·서버 |
| `ui/` | 화면 (HTML·JS·CSS). 브라우저와 앱 창이 같이 씀. `ui/vendor/` 는 터미널 화면(xterm.js). 화면 디자인 규칙(색·단추 네 가지·입력 칸·전환)은 `ui/style.css` 맨 위 머리말과 `:root` 값 |
| `examples/` | 예시 Job |
| `scripts/` | `install-mac-app.sh`: 앱 빌드·설치 (앱 터미널 세션은 다시 켤 때 이어 열림) |
| `extras/` | 기존 hudson-fleet 의 기획 스킬·에이전트 (2단계에서 쓸 예정, 아직 설치하지 않음) |

Job 하나의 claude 는 자기만의 프로세스 그룹에서 돕니다. 멈추거나 끝낼 때 그룹 전체(claude 가 띄운 명령까지)에 SIGTERM, 5초 안에 안 끝나면 SIGKILL 을 보내고, claude 가 끝난 뒤 그룹에 남은 것도 정리합니다.

## 확인

```
cargo test
```
