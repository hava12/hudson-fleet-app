# hudson-fleet-app

에이전트에게 맡길 일을 Job 으로 저장하고, Job 들을 DAG(워크플로우)로 이어 돌리는 서버와 화면입니다. 여러 서버에서 돌리고, 나중에는 Mac 앱으로 감쌉니다.

- 서버는 Rust 실행 파일 하나입니다. tmux 같은 별도 프로그램이나 외부 서비스 없이 돕니다.
- 화면은 빌드 도구 없는 HTML·JS 이고, 실행 파일 안에 들어갑니다.
- 시안: https://claude.ai/artifact/He2CMgx5bMb8aM7QtPC3DY

지금 되는 것: Job 파일 읽기, Job 하나 실행(`claude -p`), 확인 명령으로 판정, 다시 시도, 멈추기, 실행 기록과 진행 출력 보기, `claude --resume` 으로 이어서 대화하기.
아직 없는 것: Job 을 잇는 워크플로우(DAG), 승인 칸, 알림, 여러 서버, Mac 앱.

## Mac 앱

Mac 에서는 앱으로 씁니다. 앱 안에서 서버가 돌고, 폴더 접근·알림 같은 macOS 권한을 "hudson-fleet" 이름으로 받습니다.

```
cd app && cargo tauri build      # → target/release/bundle/macos/hudson-fleet.app
```

- 창을 닫아도 메뉴 막대에 남아 Job 이 계속 돕니다. Dock 아이콘이나 메뉴 막대의 [창 열기] 로 다시 엽니다.
- 끝내기(⌘Q 또는 메뉴 막대)를 하면 도는 claude 도 끕니다.
- 터미널에서 켠 서버가 이미 8770 에 있으면 그 서버를 그대로 보여 줍니다.
- 개발 중에는 `cargo run -p hudson-fleet-app` 으로 바로 띄울 수 있습니다 (이때 권한은 터미널 것을 빌려 씁니다).
- 처음 한 번 `cargo install tauri-cli --version "^2" --locked` 가 필요합니다. 아이콘 원본은 `app/icon-source.png` 이고, 바꾸면 `cd app && cargo tauri icon icon-source.png -o icons` 로 다시 만듭니다 (Mac 에 필요한 것만 남깁니다).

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

`<jobs 폴더>/jobs/` 아래 TOML 파일 하나가 Job 하나입니다. 하위 폴더도 읽고, Job id 는 `jobs/` 아래 경로에서 `.toml` 을 뺀 것입니다 (`jobs/oksanggo/measure.toml` → `oksanggo/measure`). 실행을 누를 때마다 파일을 새로 읽습니다.

```toml
name = "README 한 줄 요약"          # 화면에 보이는 이름
folder = "~/dev/hudson-fleet-app"   # 에이전트가 일할 폴더
prompt = "README.md 를 읽고 한 문장으로 요약해 줘. 파일은 고치지 마."
check = "test -f README.md"         # 끝난 뒤 이 명령이 0 으로 끝나야 성공 (없으면 에이전트 결과만 봄)
tools = ["Read"]                    # 묻지 않고 쓸 도구. 여기에 없는 도구는 막힘
model = "haiku"                     # 없으면 claude 기본 모델
timeout = "5m"                      # 90s, 20m, 1h. 없으면 20m
retry = 0                           # 실패하면 다시 해 볼 횟수
```

모르는 이름(오타)이 있거나 형식이 틀리면 그 파일은 실행하지 않고 화면에 이유를 보입니다.

## 실행 한 번에 일어나는 일

1. 지시문을 표준 입력으로 넘겨 `claude -p --output-format stream-json --verbose` 를 Job 폴더에서 실행합니다.
2. 출력을 한 줄씩 `logs/<번호>.jsonl` 에 남기고, 첫 줄의 세션 id 와 마지막 줄의 답·비용을 DB 에 적습니다.
3. 에이전트가 오류 없이 끝나면 `check` 를 돌립니다. 통과하면 성공, 아니면 실패이고 `retry` 가 남았으면 다시 합니다.
4. 시간 제한을 넘기거나 [멈추기] 를 누르면 claude 를 끕니다. 서버가 꺼지면 도는 중이던 실행은 다음에 켤 때 멈춤으로 정리됩니다.

서버를 Claude Code 터미널에서 켜도 Job 세션은 그 세션과 별개로 돕니다 (Claude Code 가 넣는 세션 환경 변수를 빼고 실행).

## API

모두 127.0.0.1 에서만 열립니다. 다른 주소 이름(Host)으로 온 요청과, 다른 사이트에서 온 POST(Origin)는 막습니다.

| 주소 | 하는 일 |
| --- | --- |
| `GET /api/status` | 버전, 켜진 시간, Job·기록 폴더 |
| `GET /api/jobs` | Job 목록과 Job 마다 마지막 실행 `{jobs: [{job, last_run}], problems}` |
| `POST /api/run` `{job}` | Job 실행 → `{id}`. 같은 Job 이 도는 중이면 409 |
| `GET /api/runs` | 최근 실행 50개 |
| `GET /api/runs/{id}` | 실행 하나와 진행 기록 `{run, events}` (마지막 400줄) |
| `POST /api/runs/{id}/stop` | 멈추기 |

## 폴더

| 폴더 | 하는 일 |
| --- | --- |
| `core/` | 실행기·DB·Job 파일 (서버와 Mac 앱이 같이 쓰는 Rust 라이브러리) |
| `daemon/` | 서버(`lib.rs`, Mac 앱도 씀)와 실행 파일 `hudson-fleet`. 지금은 `serve`, 나중에 `mcp`·`attach` |
| `app/` | Mac 앱 (Tauri). 창·메뉴 막대·서버 |
| `ui/` | 화면 (HTML·JS·CSS). 브라우저와 앱 창이 같이 씀 |
| `examples/` | 예시 Job |

Job 하나의 claude 는 자기만의 프로세스 그룹에서 돕니다. 멈추거나 끝낼 때 그룹 전체(claude 가 띄운 명령까지)에 SIGTERM, 5초 안에 안 끝나면 SIGKILL 을 보내고, claude 가 끝난 뒤 그룹에 남은 것도 정리합니다.

## 확인

```
cargo test
```
