<p align="center"><img src="app/icon-source.png" width="88" alt=""></p>

<h1 align="center">hudson-fleet</h1>

<p align="center"><b>A Mac app for running many Claude Code sessions at once.</b><br>
See every session at a glance, hand leftover tasks to an agent that works in its own copy of your project,<br>
and chain agent jobs into workflows with approval steps.</p>

<p align="center">
  <a href="https://github.com/hava12/hudson-fleet-app/releases/latest"><b>Download for Mac (Apple Silicon)</b></a> ·
  <a href="#한국어">한국어</a> ·
  <a href="docs/GUIDE.md">Full guide (Korean)</a>
</p>

![Overview: open Claude Code sessions, a task waiting for review, and remaining tasks](docs/images/01-overview.png)

> The UI is in Korean. Screenshots use sample data.

## What it does

- **Overview.** Every open Claude Code session in one place: who is working, who is waiting for your answer, and what each one is doing now. Anything that needs you (a permission prompt, an approval, a finished task to review) shows up in the sidebar. The top of the page also shows how much of your **Claude Code and Codex usage limits** is left (5-hour and weekly windows, with reset times).
- **Tasks board.** Sessions record their own tasks through a small MCP server (`task_start` / `task_update`). Tasks land in columns (todo, in progress, review, stopped, done). Finished code tasks carry a short flow diagram, so you can see what changed without reading the code.
- **Hand off a task.** Pick a leftover task and let an agent do it. When it is allowed to edit, it works in a separate **git worktree copy** of the project, so your folder and other sessions are untouched. You review the diff, then **approve** to bring the changes back, **send it back** with a comment, or **keep it as a branch**.
- **Workflows.** Save `claude -p` jobs (prompt, folder, model, allowed tools) and chain them into a DAG: parallel steps, an approval gate, success/failure branches, schedules such as "weekdays 09:00", and workflows that start after another one.
- **Project maps.** Set a project's code folder and draw two diagrams from its task records and code: a **feature map** (feature areas as colored blocks, each feature a tile whose look shows its live status, plus a **flowchart per feature**) and a **layered architecture diagram** (screens, server, core logic, storage, and how they connect). Click a box to open its flowchart, tasks, files and links in a side panel.
- **Security check.** A separate run reads the project's code and lists security problems with evidence (`file:line`), severity, why it matters and how to fix it, marks the affected components, and turns any finding into a task with one click.
- **Sessions.** Read any session's conversation, send it a message, or open it in the built-in terminal (Claude Code or Codex). Split the screen to watch several sessions side by side, and see the files each session created or changed.

| Tasks board | Workflow with an approval step |
| --- | --- |
| ![Tasks board](docs/images/02-tasks.png) | ![Workflow run waiting for approval](docs/images/03-workflow.png) |
| **Handed-off task, worked in a copy** | **Session conversation** |
| ![Handed-off task with its diff](docs/images/04-assign.png) | ![Session conversation view](docs/images/05-session.png) |
| **Project map: layered architecture** | |
| ![Layered architecture diagram with a component selected](docs/images/06-project-map.png) | |

## Install

**Requirements:** a Mac with Apple Silicon (M1 or later), macOS 13 or later, and [Claude Code](https://claude.com/claude-code) installed and signed in (the `claude` command works in Terminal). Codex is optional.

### Download

1. Download `hudson-fleet-<version>-mac-arm64.dmg` from [Releases](https://github.com/hava12/hudson-fleet-app/releases/latest), open it, and drag `hudson-fleet` onto **Applications** in the window that appears. From 0.5.24 the dmg holds the native Mac app; the older Tauri app is no longer published. (Releases before 0.5.3 have only a zip: unzip it and move `hudson-fleet.app` to Applications in Finder.)
2. The app is not signed with an Apple Developer ID yet, so macOS blocks it the first time. Open it once, then go to **System Settings → Privacy & Security** and click **Open Anyway**.
   Or run this once in Terminal:
   ```
   xattr -dr com.apple.quarantine /Applications/hudson-fleet.app
   ```
   If macOS says the app **"is damaged and can't be opened"** (releases up to 0.4.0 were not fully signed), use this Terminal command — **Open Anyway** does not appear for that message.
3. To let sessions record tasks, open **Settings (gear icon) → [MCP 연결]** in the app. It runs `claude mcp add` for you.
4. Later versions: **Settings → Update** in the app (from 0.5.1).

### Build from source

```
cargo install tauri-cli --version "^2" --locked
cd app && cargo tauri build      # → target/release/bundle/macos/hudson-fleet.app
```

The Mac app also needs Swift 6.2 or later (Xcode or the Command Line Tools: `xcode-select --install`). The native terminal view (`native/HFTerminal`, Ghostty's engine via [libghostty-spm](https://github.com/Lakr233/libghostty-spm)) is built with `swift build` during the app build; the first build downloads the package and its prebuilt library (about 80 MB).

Server only (Linux or development): `cargo run -p hudson-fleet -- serve`, then open http://127.0.0.1:8770.

Native Mac app (SwiftUI): `mac/build.sh` → `mac/build/hudson-fleet.app` (`mac/build.sh --install` puts it at /Applications/hudson-fleet.app and moves an existing Tauri app there aside to `hudson-fleet 예전.app`; from then on **Settings → Update** in the native app replaces it with the `hudson-fleet-native-<version>-mac-arm64.zip` of a newer release). It uses the server already running on 127.0.0.1:8770 (for example the one the Tauri app started) or starts the bundled one. Session tabs are native Ghostty terminals; the other screens are the web screens shown inside the window (`?embed=1`) until each is rebuilt natively.

## How it works

- One Rust binary (axum) runs the server; Tauri wraps it as a Mac app. The UI is plain HTML and JavaScript embedded in the binary, with no build step.
- Sessions come from `claude agents --json` and the transcripts in `~/.claude/projects`. Jobs run as `claude -p --output-format stream-json`.
- Everything stays on your Mac: records live in `~/.hudson-fleet-app` (readable only by you), and the API listens on 127.0.0.1 only and requires a secret that changes on every launch.

See the [full guide](docs/GUIDE.md) (Korean) for job and workflow file formats, the API, and every screen in detail.

---

## 한국어

**여러 Claude Code 세션을 한 화면에서 보고 돌리는 Mac 앱이에요.**

- **현황:** 열린 세션이 지금 일하는 중인지, 내 답을 기다리는지, 무엇을 하는지 한눈에 봐요. 허락·승인·확인처럼 나를 기다리는 일은 왼쪽에 모여요. 맨 위에는 **Claude Code·Codex 의 남은 사용량**(5시간·주간 한도와 초기화 시각)이 보여요.
- **Tasks:** 세션이 작업 기록 도구(MCP)로 남긴 일을 칸반으로 봐요. 코드를 바꾼 일에는 무엇이 어떻게 바뀌었는지 흐름도가 붙어요.
- **남은 일 맡기기:** 남은 일을 에이전트에게 맡겨요. 고치기 권한이면 프로젝트 **복사본(git worktree)** 에서 일해서 원래 폴더와 다른 세션의 작업이 섞이지 않아요. 바뀐 내용을 보고 **승인(원래 폴더에 넣기)**, **돌려보내기**, **브랜치로 남기기** 중에 골라요.
- **Workflows:** `claude -p` 로 도는 Job 을 저장하고 DAG 로 이어요. 동시에 돌리기, 내 승인 칸, 성공·실패 갈래, "평일 09:00" 같은 예약, 다른 워크플로우가 끝나면 이어서 시작하기가 돼요.
- **프로젝트 구조도:** 프로젝트의 코드 폴더를 정하고 작업 기록과 코드로 **기능 지도**(기능 묶음은 색이 다른 영역, 기능은 지금 상태가 보이는 타일, 기능마다 **플로우차트**)와 **계층 구조도**(화면·서버·핵심 로직·저장소와 연결)를 그려요. 상자를 누르면 오른쪽 패널에 플로우차트·작업·파일·연결이 보여요.
- **보안 점검:** 코드를 읽고 보안 문제를 근거(파일:줄)·위험도·왜·고치는 법과 함께 찾아, 해당 구성요소에 표시하고 한 번에 남은 일로 남겨요.
- **Sessions:** 세션의 대화를 읽고, 말을 보내고, 앱 안 터미널(Claude Code·Codex)로 열어요. 화면을 나눠 여러 세션을 같이 보고, 세션이 만들거나 고친 파일도 봐요.

**설치:** Apple Silicon Mac(M1 이상), macOS 13 이상, Claude Code 가 설치되어 로그인돼 있어야 해요.
[Releases](https://github.com/hava12/hudson-fleet-app/releases/latest) 에서 dmg 를 받아 열고, 뜨는 창에서 `hudson-fleet` 을 **응용 프로그램** 폴더로 끌어다 놓아요 (0.5.3 전 릴리스는 zip: 풀어서 Finder 로 응용 프로그램 폴더에 옮겨요). 다음 버전부터는 앱의 **설정 → 업데이트** 로 올려요 (0.5.1 부터).
아직 Apple 개발자 서명이 없어서 처음 열 때 macOS 가 막아요. 한 번 연 뒤 **시스템 설정 → 개인정보 보호 및 보안 → [그래도 열기]** 를 누르거나, 터미널에서 `xattr -dr com.apple.quarantine /Applications/hudson-fleet.app` 을 한 번 실행해요.
**"손상되었기 때문에 열 수 없습니다"** 가 뜨면(0.4.0 까지의 릴리스는 앱 전체가 서명되지 않았음) [그래도 열기] 가 나오지 않으니 위 터미널 명령으로 열어요.
앱의 **설정 → [MCP 연결]** 을 누르면 세션이 작업을 기록할 수 있어요.

자세한 동작은 [설명서](docs/GUIDE.md)에 있어요.

## License

[MIT](LICENSE)
