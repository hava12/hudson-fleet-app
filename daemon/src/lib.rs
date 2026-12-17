//! hudson-fleet 서버. 명령 줄(`hudson-fleet serve`)과 Mac 앱이 같이 쓴다.
//!
//! ```ignore
//! match hudson_fleet::bind(Config::from_env(), Hooks::default()).await? {
//!     Start::Ready(server) => server.run(hudson_fleet::shutdown_signal()).await?,
//!     Start::AlreadyRunning => { /* 다른 hudson-fleet 이 이미 이 포트에서 돈다 */ }
//! }
//! ```

use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::{Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use fleet_core::{
    Clock,
    assign::Assigner,
    maps::Maps,
    db::{Db, FlowRun, Run},
    engine::Engine,
    events, flow,
    job::{self, expand},
    host::{Host, Reply as HostReply, Start as HostStart},
    term::{Keep as TermKeep, Out as TermOut, TermInfo, TermStart},
    live::{Live, Watcher},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, future::Future, net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

mod ext;
mod github;
mod notes;
mod acp_host;
mod codex_host;
mod helper;
pub mod hook;
mod lend;
mod remote;
mod stream;
mod update;
pub mod mcp;
pub mod mcp_link;

pub use fleet_core::engine::{ApprovalHook, CountHook, Hooks};
pub use fleet_core::runner::Runner;
pub use fleet_core::term::{Out, Terms};

// 화면 파일은 실행 파일 안에 넣는다. 다른 서버에는 이 파일 하나만 복사하면 된다.
const INDEX: &str = include_str!("../../ui/index.html");
const APP_JS: &str = include_str!("../../ui/app.js");
const STYLE: &str = include_str!("../../ui/style.css");
const FLEET_JS: &str = include_str!("../../ui/fleet.js");
const FLOWEDIT_JS: &str = include_str!("../../ui/flowedit.js");
const WORKBENCH_JS: &str = include_str!("../../ui/workbench.js");
// 앱 안 터미널 화면 (xterm.js, MIT, ui/vendor/XTERM-LICENSE.txt)
const XTERM_JS: &str = include_str!("../../ui/vendor/xterm.js");
const XTERM_CSS: &str = include_str!("../../ui/vendor/xterm.css");
const XTERM_FIT_JS: &str = include_str!("../../ui/vendor/addon-fit.js");
const XTERM_WEBGL_JS: &str = include_str!("../../ui/vendor/addon-webgl.js");

/// 기존 hudson-fleet 대시보드가 8765 를 쓰므로 8770 을 기본으로 한다
pub const DEFAULT_PORT: u16 = 8770;

/// 실행 기록·작업 기록 DB 를 두는 기본 폴더
pub const DEFAULT_DATA_DIR: &str = "~/.hudson-fleet-app";

#[derive(Clone)]
pub struct Config {
    pub port: u16,
    /// Job 파일 폴더. 이 안의 jobs/ 아래 *.toml 을 읽는다
    pub jobs_dir: PathBuf,
    /// 실행 기록(DB·출력)을 두는 폴더
    pub data_dir: PathBuf,
}

impl Config {
    /// 환경 변수가 있으면 그 값, 없으면 기본값 (Mac 앱이 쓴다. 명령 줄은 옵션으로 덮어쓴다).
    pub fn from_env() -> Self {
        let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
        Self {
            port: std::env::var("HUDSON_FLEET_APP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT),
            jobs_dir: expand(&var("HUDSON_FLEET_JOBS_DIR", "~/hudson-fleet-jobs")),
            data_dir: expand(&var("HUDSON_FLEET_APP_DATA", DEFAULT_DATA_DIR)),
        }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

struct AppState {
    clock: Clock,
    port: u16,
    /// 앱 비밀 값 (켤 때마다 새로, 기록 폴더의 secret 파일에도). /api 는 이 값이 있어야 받는다
    secret: String,
    jobs_dir: PathBuf,
    data_dir: PathBuf,
    db: Arc<Db>,
    runner: Arc<Runner>,
    engine: Arc<Engine>,
    /// 남은 일 맡기기
    assigner: Arc<Assigner>,
    /// 프로젝트 구조도 (기능 지도·계층 구조도)
    maps: Arc<Maps>,
    /// 남은 사용량 (Claude Code·Codex): 마지막으로 읽은 때와 값. 읽는 동안은 refresh 를 잡는다
    usage: std::sync::Mutex<Option<(std::time::Instant, Value)>>,
    usage_refresh: std::sync::Mutex<()>,
    /// 현황: 살아 있는 Claude Code 세션
    live: Arc<Live>,
    /// 앱 세션: 이 앱이 띄워 붙잡고 있는 Claude Code
    host: Arc<Host>,
    /// 앱 안 터미널: 화면 그대로 띄운 Claude Code 등
    terms: Arc<Terms>,
    /// Codex 대화 기록 읽기 (codex app-server 통로)
    codex: fleet_core::codex::Codex,
    /// Codex 앱 세션: 앱이 띄우는 Codex 도우미를 정식 통로(codex app-server)로 돌린다 (codex_host.rs)
    codex_host: codex_host::CodexHost,
    /// Antigravity 앱 세션: 앱이 띄우는 Antigravity 도우미를 정식 통로(agy acp)로 돌린다 (acp_host.rs)
    acp_host: acp_host::AcpHost,
    /// 도우미 기계 깨우기: 정식 통로가 끝남·허락을 알리거나 새 부탁이 오면 1초를 기다리지 않고 바로 한 걸음
    helper_wake: Arc<tokio::sync::Notify>,
    /// 부탁이 끝나면 알림: 답을 기다리는 부르기(/api/helper/request?wait)가 1초를 기다리지 않고 바로 돌려준다
    ask_done: Arc<tokio::sync::Notify>,
    /// 세션 작업 공간 (새 세션을 저장소 복사본에서)
    workspaces: fleet_core::workspace::Workspaces,
    /// 세션 프리셋 (에이전트·모델·effort·권한, presets.json)
    presets: fleet_core::preset::Presets,
    /// 도우미: 세션에 연결한 다른 에이전트 세션과 그 부탁 (helpers.json + 메모리)
    helpers: helper::Helpers,
    /// 다른 컴퓨터 잇기 (SSH 허락·붙기·터널)
    remote: remote::Remote,
    /// 앱 업데이트 (설정 → 업데이트)
    update: Arc<update::Updater>,
    watcher: std::sync::Mutex<Watcher>,
    /// 세션이 입력을 기다리거나 끝났을 때 알림 (앱이 가져가지 않을 때 쓰는 osascript)
    on_session: Option<ApprovalHook>,
    /// 알림 우체통: 네이티브 앱이 가져가 앱 이름으로 띄운다 (누르면 그 화면으로)
    notes: Arc<notes::Notes>,
    /// [MCP 연결]: 작업 기록 도구를 Claude Code 에 등록
    mcp_link: mcp_link::McpLink,
    /// [도우미 알림]: Claude Code 훅으로 말할 때마다 연결된 도우미를 알림
    hook_link: hook::HookLink,
    /// 알림 통로: 화면이 구독한 길을 지켜보다가 바뀌면 보낸다 (/api/stream)
    stream: Arc<stream::Hub>,
}

type S = State<Arc<AppState>>;

impl AppState {
    /// 알림 하나: 네이티브 앱이 가져가면 앱이 띄우고(누르면 target 으로), 아니면 osascript 로
    fn notify(&self, title: &str, body: &str, target: Option<&str>) {
        if !self.notes.push(title, body, target)
            && let Some(h) = &self.on_session
        {
            h(title, body);
        }
    }
}

/// 네이티브 앱이 알림을 가져간다 `?after=<번호>` → `{last, notes: [{id, title, body, target, at}]}`
async fn notes_take(State(st): S, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Json<Value> {
    Json(st.notes.take(q.get("after").and_then(|a| a.parse().ok())))
}

/// 이 앱을 띄운 Claude Code 세션의 표시(SESSION_VARS)를 이 프로세스에서 지운다.
/// Claude Code 세션이 설치 스크립트로 앱을 다시 켜면 앱이 그 세션의 환경을 물려받는데, 그대로 두면 앱이 띄우는 프로그램
/// (open 으로 연 터미널의 Claude Code 등)이 그 세션의 자식 세션으로 여겨져 열린 세션 목록에 오르지 않는다.
/// 앱·서버로 켤 때만, 다른 스레드가 생기기 전에 한 번 부른다 (mcp·hook 은 그 세션을 찾는 데 이 값을 쓰므로 부르지 않는다)
/// 터미널 지기 (`<앱> term-hold <spec>`): Mac 앱 실행 파일이 부른다
pub fn term_hold_main(spec: &str) -> i32 {
    fleet_core::term_hold::run(spec)
}

pub fn forget_session_env() {
    for v in fleet_core::runner::SESSION_VARS {
        // SAFETY: 앱이 막 켜져 이 환경을 읽는 다른 스레드가 아직 없을 때 부른다
        unsafe { std::env::remove_var(v) };
    }
}

/// Finder·Dock 에서 연 앱은 PATH 가 짧아 claude·npm 같은 명령을 못 찾는다 (Homebrew 폴더가 빠짐).
/// 로그인 셸이 쓰는 PATH 와 자주 쓰는 폴더를 앞에 붙인다. 앱이 켜질 때 다른 스레드가 생기기 전에 한 번 부른다.
pub fn adopt_login_path() {
    // 시험: 준 PATH 그대로 (가짜 codex 등을 먼저 찾게)
    if std::env::var_os("HUDSON_FLEET_KEEP_PATH").is_some() {
        return;
    }
    let shell = std::env::var("SHELL").ok().filter(|s| s.starts_with('/')).unwrap_or_else(|| "/bin/zsh".into());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = std::process::Command::new(shell)
            .args(["-l", "-c", "printf '%s' \"$PATH\""])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        let _ = tx.send(out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()));
    });
    // 셸 설정이 멈춰 있어도 앱이 뜨도록 5초까지만 기다린다
    let login = rx.recv_timeout(std::time::Duration::from_secs(5)).ok().flatten().unwrap_or_default();
    let home = fleet_core::job::home();
    let extra = ["/opt/homebrew/bin", "/usr/local/bin"].map(String::from).into_iter().chain(
        [".local/bin", ".claude/local", ".cargo/bin"].map(|p| home.join(p).to_string_lossy().into_owned()),
    );
    let current = std::env::var("PATH").unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let merged: Vec<String> = login
        .split(':')
        .map(String::from)
        .chain(extra)
        .chain(current.split(':').map(String::from))
        .filter(|p| !p.is_empty() && seen.insert(p.clone()))
        .collect();
    // 다른 스레드가 환경 변수를 읽기 전, 앱 시작 맨 처음에만 부른다
    unsafe { std::env::set_var("PATH", merged.join(":")) };
}

/// 명령 줄로 켠 서버의 알림: macOS 의 osascript 로 띄운다 (Mac 앱은 앱 이름으로 띄운다).
pub fn osascript_hooks() -> Hooks {
    #[cfg(target_os = "macos")]
    {
        let notify: ApprovalHook = Arc::new(|title: &str, body: &str| {
            let child = std::process::Command::new("osascript")
                .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"])
                .args([&format!("hudson-fleet: {title}"), body])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(mut c) = child {
                std::thread::spawn(move || {
                    let _ = c.wait();
                });
            }
        });
        Hooks { on_approval: Some(notify.clone()), on_waiting_count: None, on_session: Some(notify) }
    }
    #[cfg(not(target_os = "macos"))]
    Hooks::default()
}

/// 포트를 연 서버. `run` 으로 돌린다.
pub struct Server {
    listener: TcpListener,
    state: Arc<AppState>,
}

pub enum Start {
    Ready(Server),
    /// 다른 hudson-fleet 서버가 이미 이 포트에서 돈다 (터미널에서 켠 것 등)
    AlreadyRunning,
}

/// DB 를 열고 포트를 잡는다. 포트를 hudson-fleet 이 이미 쓰고 있으면 AlreadyRunning.
/// hooks 는 승인을 기다리기 시작할 때·기다리는 수가 바뀔 때 불린다.
pub async fn bind(cfg: Config, hooks: Hooks) -> Result<Start, String> {
    std::fs::create_dir_all(&cfg.data_dir).map_err(|e| format!("{} 를 만들지 못했습니다: {e}", cfg.data_dir.display()))?;
    // 이 컴퓨터 안에서만 연다. 다른 서버와는 나중에 ssh 터널로 잇는다.
    let addr = SocketAddr::from(([127, 0, 0, 1], cfg.port));
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && is_fleet(cfg.port).await => return Ok(Start::AlreadyRunning),
        Err(e) => return Err(format!("{addr} 를 열지 못했습니다 ({e}). 다른 프로그램이 쓰고 있으면 포트를 바꿔 주세요.")),
    };
    // 기록 폴더는 나만 들어가게, 앱 비밀 값은 켤 때마다 새로
    fleet_core::secret::lock_down(&cfg.data_dir);
    let secret = fleet_core::secret::renew(&cfg.data_dir).map_err(|e| format!("앱 비밀 값을 만들지 못했습니다: {e}"))?;
    let db = Arc::new(Db::open(&cfg.data_dir.join("fleet.db")).map_err(|e| format!("실행 기록 DB 를 열지 못했습니다: {e}"))?);
    db.recover().map_err(|e| format!("실행 기록 DB 를 정리하지 못했습니다: {e}"))?;
    let runner = Arc::new(Runner::new(db.clone(), cfg.data_dir.clone()));
    let on_session = hooks.on_session.clone();
    // 승인 필요 알림도 우체통으로: 앱이 가져가면 앱이 띄우고(누르면 현황), 아니면 원래 알림으로
    let notes = Arc::new(notes::Notes::default());
    let mut hooks = hooks;
    if let Some(orig) = hooks.on_approval.take() {
        let n = notes.clone();
        hooks.on_approval = Some(Arc::new(move |t: &str, b: &str| {
            if !n.push(t, b, Some("#live")) {
                orig(t, b);
            }
        }));
    }
    // 꺼질 때 확인 대기로 남은 맡긴 일이 있으면 처음부터 배지에 보인다
    if let Some(h) = &hooks.on_waiting_count {
        h(db.waiting_count());
    }
    let assigner = Arc::new(Assigner::new(db.clone(), runner.clone(), hooks.clone()));
    let maps = Arc::new(Maps::new(db.clone(), runner.clone()));
    let engine = Arc::new(Engine::new(db.clone(), runner.clone(), cfg.jobs_dir.clone(), hooks));
    // 꺼지기 전에 돌던 워크플로우를 이어서 몬다: 승인을 기다리던 것은 그대로 기다리고, 서버와 함께 꺼진 Job 단계가 있던 것은 그 이유로 끝난다
    engine.resume();
    let watcher = std::sync::Mutex::new(Watcher::new(&db));
    let mcp_link = mcp_link::McpLink::for_this_app(&cfg.data_dir);
    let workspaces = fleet_core::workspace::Workspaces::open(&cfg.data_dir);
    let hook_link = hook::HookLink::for_this_app(&cfg.data_dir, cfg.port);
    let codex_host = codex_host::CodexHost::new(&cfg.data_dir);
    let acp_host = acp_host::AcpHost::new(&cfg.data_dir);
    let helper_wake = Arc::new(tokio::sync::Notify::new());
    let live = Arc::new(Live::new());
    let host = Arc::new(Host::new(runner.claude_bin(), live.clone()));
    {
        let w = helper_wake.clone();
        let cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || w.notify_one());
        host.set_on_change(cb.clone());
        codex_host.set_on_change(cb.clone());
        acp_host.set_on_change(cb);
    }
    // 앱 터미널: 터미널마다 따로 도는 터미널 지기가 든다 (앱을 다시 켜거나 새로 깔아도 이어 돈다).
    // 다시 켤 때 이어 열 세션은 기록 폴더의 terms.json, 살아 있는 지기 목록은 live-terms.json
    let terms = Arc::new(match std::env::current_exe() {
        Ok(exe) => Terms::with_holders(cfg.data_dir.join("terms.json"), fleet_core::term::Holders { exe, sock_dir: holder_dir(&cfg.data_dir), live_file: cfg.data_dir.join("live-terms.json") }),
        Err(_) => Terms::with_keep_file(cfg.data_dir.join("terms.json")),
    });
    let presets = fleet_core::preset::Presets::new(&cfg.data_dir);
    let helpers = helper::Helpers::new(&cfg.data_dir);
    let remote = remote::Remote::new(&cfg.data_dir, cfg.port);
    let update = update::Updater::new(&cfg.data_dir);
    let state = Arc::new(AppState {
        clock: Clock::start(),
        port: cfg.port,
        secret,
        jobs_dir: cfg.jobs_dir,
        data_dir: cfg.data_dir,
        db,
        runner,
        engine,
        assigner,
        maps,
        usage: std::sync::Mutex::new(None),
        usage_refresh: std::sync::Mutex::new(()),
        live,
        host,
        terms,
        codex: Default::default(),
        codex_host,
        acp_host,
        helper_wake,
        ask_done: Arc::new(tokio::sync::Notify::new()),
        workspaces,
        presets,
        helpers,
        remote,
        update,
        watcher,
        on_session,
        notes,
        mcp_link,
        hook_link,
        stream: Arc::default(),
    });
    Ok(Start::Ready(Server { listener, state }))
}

/// 이미 켜져 있는 앱 서버의 비밀 값 (기록 폴더의 secret 파일)
pub fn read_secret(data_dir: &std::path::Path) -> Option<String> {
    fleet_core::secret::read(data_dir)
}

/// 그 포트에서 도는 것이 hudson-fleet 인지 상태 주소를 물어 본다.
async fn is_fleet(port: u16) -> bool {
    let probe = async {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        let req = format!("GET /api/status HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        s.write_all(req.as_bytes()).await.ok()?;
        let mut buf = Vec::new();
        s.take(16 * 1024).read_to_end(&mut buf).await.ok()?;
        Some(String::from_utf8_lossy(&buf).contains("\"jobs_dir\""))
    };
    matches!(tokio::time::timeout(std::time::Duration::from_secs(2), probe).await, Ok(Some(true)))
}

impl Server {
    /// 앱 비밀 값: 화면을 열 때 주소에 ?k= 로 붙인다
    pub fn secret(&self) -> String {
        self.state.secret.clone()
    }

    pub fn runner(&self) -> Arc<Runner> {
        self.state.runner.clone()
    }

    pub fn jobs_dir(&self) -> &std::path::Path {
        &self.state.jobs_dir
    }

    pub fn data_dir(&self) -> &std::path::Path {
        &self.state.data_dir
    }

    /// 앱 터미널들 (앱이 꺼질 때 `Terms::end_all`: 지기가 든 것은 연결만 놓고, 직접 든 것은 끝낸다)
    pub fn terms(&self) -> Arc<Terms> {
        self.state.terms.clone()
    }

    /// 앱이 꺼질 때 부를 정리: 다른 컴퓨터 터널·중계 연결(ssh)을 닫는다 (안 닫으면 앱이 꺼져도 ssh 가 남아 중계 포트를 잡고 있음).
    /// 켜 둔 중계는 다시 켜지면 이어 붙는다
    pub fn on_exit(&self) -> Arc<dyn Fn() + Send + Sync> {
        let st = self.state.clone();
        Arc::new(move || st.remote.close_all())
    }

    /// 업데이트가 앱을 끌 때 부를 정상 종료 (Mac 앱이 넣어 준다)
    pub fn set_quit(&self, f: Arc<dyn Fn() + Send + Sync>) {
        self.state.update.set_quit(f);
    }

    /// `shutdown` 이 끝날 때까지 요청을 받는다. 끝나면 도는 claude 도 끈다.
    pub async fn run(self, shutdown: impl Future<Output = ()> + Send + 'static) -> Result<(), String> {
        let state = self.state;
        let runner = state.runner.clone();
        let terms = state.terms.clone();
        let remote_end = state.clone();
        // 맡긴 일의 실행이 끝나면 확인 대기로 옮긴다
        tokio::spawn(state.assigner.clone().listen());
        // 구조도 실행이 끝나면 답을 읽어 그림으로 남긴다
        tokio::spawn(state.maps.clone().listen());
        // 20초마다 예약 확인: 예약 시각이 지난 Job·워크플로우를 돌린다
        let sched_state = state.clone();
        tokio::spawn(async move {
            loop {
                let st = sched_state.clone();
                let _ = tokio::task::spawn_blocking(move || schedule_tick(&st)).await;
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            }
        });
        // 켤 때 한 번: Claude Code·Antigravity 에 이 앱의 작업 기록 도구(MCP)를 저절로 등록 (깐 앱만)
        let reg_state = state.clone();
        tokio::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || auto_register(&reg_state)).await;
        });
        // 켤 때와 1분마다: 앱이 꺼져 있던 동안 MCP 가 들고 있던 작업 기록(끝난 세션의 보낼 함)을 넣는다
        let box_state = state.clone();
        tokio::spawn(async move {
            loop {
                let st = box_state.clone();
                let _ = tokio::task::spawn_blocking(move || import_outbox(&st)).await;
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
        // 1분마다: 세션 대화 기록에서 git push 를 찾아 남긴다 (프로젝트 화면의 커밋 기록). 처음에는 지난 90일 치를 한 번 훑는다
        let push_state = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            let scanner = Arc::new(std::sync::Mutex::new(fleet_core::pushes::Scanner::new(fleet_core::job::home().join(".claude/projects"))));
            loop {
                let (st, sc) = (push_state.clone(), scanner.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    let n = sc.lock().unwrap_or_else(|e| e.into_inner()).tick(&st.db);
                    if n > 0 {
                        eprintln!("push 기록: {n}개 더함");
                    }
                })
                .await;
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
        // 한 시간마다 기록 보관 정리: 설정에서 정한 기간이 지난 실행의 진행 기록·결과물 사본을 지운다 (꺼져 있으면 아무것도 안 함)
        let keep_state = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            loop {
                let st = keep_state.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(p) = fleet_core::retention::run(&st.db, &st.runner, &st.data_dir, fleet_core::now()) {
                        eprintln!("기록 보관: 실행 {}개의 기록 {}바이트를 지움", p.runs, p.bytes);
                    }
                })
                .await;
                tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            }
        });
        // 5초마다 세션 확인: 알림, 상태 기록, 끝난 세션 닫기, /clear·/resume 이어짐
        let watch_state = state.clone();
        // 지난번 앱 터미널에서 돌던 세션을 같은 세션으로 다시 연다 (설치·재시작 뒤에도 이어지게)
        let restored = {
            let st = watch_state.clone();
            tokio::task::spawn_blocking(move || restore_terms(&st))
        };
        tokio::spawn(async move {
            loop {
                let st = watch_state.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let notify = |title: &str, body: &str, sid: &str| st.notify(title, body, Some(&format!("#session-{sid}")));
                    st.watcher.lock().unwrap_or_else(|e| e.into_inner()).tick(&st.live, &st.db, &notify);
                    // 앱 터미널 Codex 가 쓰는 대화와 그 이름을 읽어 둔다 (목록 제목·다시 켤 때 이어 열 대화)
                    refresh_codex(&st);
                })
                .await;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
        // 도우미 부탁을 한 걸음씩: 터미널·다른 Mac·뒤에서 도는 도우미가 있으면 1초마다(화면·기록을 봐야 함),
        // 정식 통로 도우미만 있으면 그 통로가 끝남·허락을 알릴 때 바로(그 밖에는 5초마다 한 번 살핌), 새 부탁이 오면 바로
        let help_state = state.clone();
        tokio::spawn(async move {
            // 터미널 지기에 다시 붙기·다시 열기(restore_terms)를 마친 뒤에 시작한다 (길어야 60초). 아직 다시 붙지 않은 도우미 터미널을
            // 꺼진 것으로 보면 보낸 부탁을 "도우미 세션이 끝났어요" 로 끝내거나, 도우미를 하나 더 띄우거나, [터미널로 열기] 를 풀어 버린다
            let _ = tokio::time::timeout(std::time::Duration::from_secs(60), restored).await;
            loop {
                let st = help_state.clone();
                let wake = st.helper_wake.clone();
                let pace = tokio::task::spawn_blocking(move || helper::tick(&st)).await.unwrap_or(1000);
                if pace > 0 {
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_millis(pace)) => {}
                        _ = wake.notified() => {}
                    }
                }
            }
        });
        // 5초마다 하위 프리셋 계층 정리 (부탁한 세션이 끝난 하위·오래 쉰 하위를 닫는다)
        let tree_state = state.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                let st = tree_state.clone();
                let _ = tokio::task::spawn_blocking(move || helper::tree_tick(&st)).await;
            }
        });
        let (hub, hub_key) = (state.stream.clone(), state.secret.clone());
        let app = Router::new()
            .route("/", get(|| async { Html(INDEX) }))
            .route("/app.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], APP_JS) }))
            .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE) }))
            .route("/fleet.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], FLEET_JS) }))
            .route("/flowedit.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], FLOWEDIT_JS) }))
            .route("/workbench.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], WORKBENCH_JS) }))
            .route("/vendor/xterm.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], XTERM_JS) }))
            .route("/vendor/xterm.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], XTERM_CSS) }))
            .route("/vendor/addon-fit.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], XTERM_FIT_JS) }))
            .route("/vendor/addon-webgl.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], XTERM_WEBGL_JS) }))
            .route("/api/status", get(status))
            .route("/api/jobs", get(jobs))
            .route("/api/run", post(run))
            .route("/api/runs", get(runs))
            .route("/api/runs/{id}", get(run_detail))
            .route("/api/runs/{id}/stop", post(stop))
            .route("/api/runs/{id}/artifacts", get(run_artifacts))
            .route("/api/artifacts/{id}/raw", get(artifact_raw))
            .route("/api/artifacts/{id}/open", post(artifact_open))
            .route("/api/flows", get(flows))
            .route("/api/job", get(job_read))
            .route("/api/job/info", get(job_info))
            .route("/api/flow/info", get(flow_info))
            .route("/api/job/save", post(job_save))
            .route("/api/job/delete", post(job_delete))
            .route("/api/flow", get(flow_read))
            .route("/api/flow/save", post(flow_save))
            .route("/api/flow/delete", post(flow_delete))
            .route("/api/flow-run", post(flow_run))
            .route("/api/flow-runs", get(flow_runs))
            .route("/api/flow-runs/{id}", get(flow_run_detail))
            .route("/api/flow-runs/{id}/stop", post(flow_stop))
            .route("/api/flow-runs/{id}/decide", post(flow_decide))
            .route("/api/waiting", get(waiting))
            .route("/api/schedule", post(schedule_change))
            .route("/api/live", get(live_graph))
            .route("/api/session", get(session_detail))
            .route("/api/session/activity", get(session_activity))
            .route("/api/session/diff", get(session_diff))
            .route("/api/session/workspace", post(session_workspace))
            .route("/api/session/files", get(session_files))
            .route("/api/session/file", get(session_file_raw))
            .route("/api/session/file/open", post(session_file_open))
            .route("/api/session/files/seen", post(session_files_seen))
            .route("/api/session/say", post(session_say))
            .route("/api/host/start", post(host_start))
            .route("/api/host/interrupt", post(host_interrupt))
            .route("/api/host/stop", post(host_stop))
            .route("/api/host/terminal", post(host_terminal))
            .route("/api/host/answer", post(host_answer))
            .route("/api/terms", get(terms_list))
            .route("/api/agents", get(agents_list))
            .route("/api/presets", get(presets_list))
            .route("/api/extensions", get(extensions_list))
            .route("/api/extensions/skill", get(extensions_skill))
            .route("/api/extensions/action", post(extensions_action))
            .route("/api/github", get(github_view))
            .route("/api/notes", get(notes_take))
            .route("/api/github/issue-task", post(github_issue_task))
            .route("/api/github/login", get(github_login_status).post(github_login_start))
            .route("/api/github/login/cancel", post(github_login_cancel))
            .route("/api/github/logout", post(github_logout))
            .route("/api/helpers", get(helpers_view))
            .route("/api/helper/link", post(helper_link))
            .route("/api/helper/unlink", post(helper_unlink))
            .route("/api/helper/ask", post(helper_ask))
            .route("/api/helper/request", get(helper_request))
            .route("/api/helper/cancel", post(helper_cancel))
            .route("/api/helper/image", get(helper_image))
            .route("/api/helper/file", get(helper_file))
            .route("/api/helper/lend/file", post(lend_file).layer(axum::extract::DefaultBodyLimit::max(60 << 20)))
            .route("/api/helper/lend", get(lend_offer))
            .route("/api/helper/lend/ask", get(lend_status).post(lend_ask))
            .route("/api/helper/lend/cancel", post(lend_cancel))
            .route("/api/helper/lend/settings", get(lend_settings).post(lend_settings_set))
            .route("/api/preset/save", post(preset_save))
            .route("/api/preset/delete", post(preset_delete))
            .route("/api/preset/from-session", post(preset_from_session))
            .route("/api/term/start", post(term_start))
            .route("/api/term/close", post(term_close))
            .route("/api/term/ws", get(term_ws))
            .route("/api/pick-folder", post(pick_folder))
            .route("/api/session/move", post(session_move))
            .route("/api/session/answer", post(session_answer))
            .route("/api/remote", get(remote_view))
            .route("/api/remote/op", post(remote_op))
            // 입구로 붙은 기기가 붙을 때마다 지금 길 목록(집 안·바깥 주소·입구 지문)을 받아 간다
            .route("/api/remote/routes", get(remote_routes))
            .route("/api/peer/{id}/term/ws", get(peer_term_ws))
            .route("/api/peer/{id}/stream", get(peer_stream_ws))
            .route("/api/stream", get(stream_ws))
            .route("/api/peer/{id}/{*rest}", get(peer_get).post(peer_post))
            .route("/api/update", get(update_view).post(update_op))
            .route("/api/session/to-terminal", post(session_to_terminal))
            .route("/api/terminal-apps", get(terminal_apps))
            .route("/api/host/commands", get(host_commands))
            .route("/api/folders", get(folders))
            .route("/api/git-info", get(git_info))
            .route("/api/sessions", get(sessions_list))
            .route("/api/title", post(set_title))
            .route("/api/stop", post(stop_session))
            .route("/api/todo", get(todo))
            .route("/api/board", get(board))
            .route("/api/projects", get(projects))
            .route("/api/para", get(para))
            .route("/api/project", post(save_project))
            .route("/api/area", post(save_area))
            .route("/api/resource", post(delete_resource))
            .route("/api/task", post(edit_task))
            .route("/api/project-flow", get(project_flow))
            .route("/api/project-commits", get(project_commits))
            .route("/api/project-map", get(project_map).post(project_map_draw))
            .route("/api/project-map/task", post(project_map_task))
            .route("/api/project-map/export", post(project_map_export))
            .route("/api/usage", get(usage))
            .route("/api/fonts", get(fonts))
            .route("/api/search", get(search))
            .route("/api/mcp", get(mcp_status).post(mcp_change))
            .route("/api/hook", get(hook_status).post(hook_change))
            .route("/api/assign", post(assign))
            .route("/api/assign/preview", get(assign_preview))
            .route("/api/request", post(request_session))
            .route("/api/request/preview", get(request_preview))
            .route("/api/agent-task", post(agent_task))
            .route("/api/settings", get(settings_get).post(settings_set))
            .route("/api/retention/preview", get(retention_preview))
            .route("/api/assignments", get(assignments))
            .route("/api/assignments/{id}", get(assignment_detail))
            .route("/api/assignments/{id}/decide", post(assignment_decide))
            .route("/api/assignments/{id}/takeover", post(assignment_takeover))
            .route("/api/assignments/{id}/open", post(assignment_open))
            .layer(middleware::from_fn_with_state(state.clone(), guard))
            .with_state(state);
        // 알림 통로가 구독한 길을 이 Router 로 서버 안에서 부른다
        hub.set_router(app.clone());
        tokio::spawn(hub.run(hub_key));
        // 끄라는 신호가 오면 하던 요청을 길어야 5초 기다린다 (도우미 답을 기다리는 긴 요청 때문에 몇 분씩 꺼지지 않는 일이 없게)
        let (quit_tx, mut quit_rx) = tokio::sync::watch::channel(false);
        let signal = async move {
            shutdown.await;
            let _ = quit_tx.send(true);
        };
        let serve = std::future::IntoFuture::into_future(axum::serve(self.listener, app).with_graceful_shutdown(signal));
        let result = tokio::select! {
            r = serve => r,
            _ = async move {
                let _ = quit_rx.wait_for(|q| *q).await;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            } => Ok(()),
        };
        // 앱 터미널: 지기가 든 것은 연결만 놓는다 (다시 켜면 다시 붙음). 직접 든 것은 끝낸다 (Codex 처럼 SIGHUP 을 무시하는 것까지)
        let _ = tokio::task::spawn_blocking(move || terms.end_all()).await;
        runner.kill_all();
        // 다른 컴퓨터 터널과 중계 연결을 닫는다 (켜 둔 중계는 다시 켜지면 이어 붙음)
        let _ = tokio::task::spawn_blocking(move || remote_end.remote.close_all()).await;
        result.map_err(|e| format!("서버가 멈췄습니다: {e}"))
    }
}

/// Ctrl-C 나 SIGTERM(launchd 가 끌 때 보냄)을 기다린다.
pub async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        return;
    }
    tokio::signal::ctrl_c().await.ok();
}

/// 다른 웹사이트가 이 서버로 실행 요청을 보내는 것(CSRF)과, 다른 주소 이름으로 들어오는 것(DNS rebinding)을 막는다.
/// Host 머리글이 이 컴퓨터 주소(127.0.0.1·localhost, 포트는 아무거나)인지
fn local_host(h: &str) -> bool {
    let name = match h.rsplit_once(':') {
        Some((n, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => n,
        _ => h,
    };
    name == "127.0.0.1" || name == "localhost"
}

/// 이 서버의 쿠키 이름: hf_key_<비밀 값의 짧은 해시>. 쿠키는 포트를 가리지 않아,
/// 같은 127.0.0.1 에서 다른 컴퓨터의 화면(터널)을 함께 열면 이름이 같을 때 서로 덮어쓴다
fn cookie_name(secret: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in secret.as_bytes() {
        h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    format!("{}_{:08x}", fleet_core::secret::COOKIE, h & 0xffff_ffff)
}

async fn guard(State(st): S, req: Request, next: Next) -> Response {
    // 주소(Host)는 127.0.0.1·localhost 만 받는다 (다른 이름으로 들어오는 DNS 리바인딩 막기). 포트는 가리지 않는다:
    // 다른 컴퓨터가 SSH 터널로 들어오면 Host 가 그 컴퓨터 쪽 터널 포트다 (설정 → 다른 컴퓨터).
    // 하나 더: 중계 서버의 Caddy 가 넘겨 준 요청은 Host 가 설정한 중계 도메인이다 (남이 가진 이름이 아니라 리바인딩이 아님)
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let via_relay = !local_host(&host);
    if via_relay && !st.remote.relay_domain().is_some_and(|d| d.eq_ignore_ascii_case(&host)) {
        return err(StatusCode::FORBIDDEN, "허용하지 않은 주소입니다");
    }
    // 다른 사이트에서 온 요청 막기: 요청한 페이지(Origin)가 브라우저가 연 이 주소(Host)와 같아야 한다.
    // 같은 127.0.0.1 의 다른 포트 페이지도 다른 곳이다 (쿠키는 포트를 가리지 않으므로 이 검사가 막는다)
    let same = |origin: &str| origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")) == Some(host.as_str());
    // 웹소켓(앱 안 터미널)은 다른 사이트도 열 수 있어 GET 이라도 이 앱 화면에서 온 것만 받는다
    if req.headers().contains_key(header::UPGRADE) {
        let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("");
        if !same(origin) {
            return err(StatusCode::FORBIDDEN, "이 앱 화면에서 연 터미널만 받습니다");
        }
    }
    if req.method() != Method::GET {
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            if !same(origin) {
                return err(StatusCode::FORBIDDEN, "다른 사이트에서 온 요청은 받지 않습니다");
            }
        }
    }
    // 앱 비밀 값: 화면은 처음 주소의 ?k= 로 받아 쿠키로 갖고, MCP·훅·설치 스크립트는 secret 파일을 읽어 머리글로 보낸다
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    // 받는 값: 앱 비밀 값(켤 때마다 바뀜) 또는 원격용 값(중계로 들어오는 기기, 앱을 다시 켜도 같음)
    let good = |k: &str| fleet_core::secret::same(k, &st.secret) || st.remote.visit_ok(k);
    if req.method() == Method::GET && !path.starts_with("/api/") {
        let (k, rest): (Vec<&str>, Vec<&str>) = query.split('&').filter(|p| !p.is_empty()).partition(|p| p.starts_with("k="));
        if let Some(k) = k.first().map(|p| &p[2..]) {
            if !good(k) {
                return err(StatusCode::FORBIDDEN, "앱 비밀 값이 맞지 않아요. 앱에서 창을 다시 열어 주세요");
            }
            // 화면은 그대로 주면서 쿠키도 준다 (화면이 주소에서 k 를 빼고 그 창에 기억해 요청마다 붙인다)
            let _ = rest;
            let cookie = if fleet_core::secret::same(k, &st.secret) {
                format!("{}={}; Path=/; HttpOnly; SameSite=Strict", cookie_name(&st.secret), st.secret)
            } else {
                // 원격용 값은 앱을 다시 켜도 같으므로 30일 기억한다 (중계 도메인으로 오면 https 에서만 보냄)
                format!("{}={k}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000{}", cookie_name(k), if via_relay { "; Secure" } else { "" })
            };
            let mut res = next.run(req).await;
            if let Ok(v) = header::HeaderValue::from_str(&cookie) {
                res.headers_mut().insert(header::SET_COOKIE, v);
            }
            res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
            return res;
        }
    }
    // 중계 도메인으로 온 요청은 화면 파일·상태까지 모두 값이 있어야 받는다 (인터넷에 드러난 주소라서)
    if via_relay || (path.starts_with("/api/") && path != "/api/status") {
        // 머리글(MCP·화면) · 쿠키(화면) · 주소의 k(화면의 웹소켓: 머리글을 못 붙인다)
        let by_query = query.split('&').find_map(|p| p.strip_prefix("k=")).map(String::from);
        let by_header = req.headers().get(fleet_core::secret::HEADER).and_then(|v| v.to_str().ok()).map(String::from).or(by_query);
        let by_cookie = req.headers().get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| {
            let (k, v) = c.trim().split_once('=')?;
            // 이름이 hf_key 로 시작하는 것 중 이 서버의 값 (다른 서버의 쿠키도 같이 올 수 있다)
            (k.starts_with(fleet_core::secret::COOKIE) && good(v)).then(|| v.to_string())
        });
        let key = by_header.or(by_cookie);
        if !key.as_deref().is_some_and(good) {
            return err(StatusCode::UNAUTHORIZED, "앱 비밀 값이 없거나 맞지 않아요. 앱에서 창을 다시 열거나, 기록 폴더의 secret 을 X-HF-Key 머리글로 보내 주세요");
        }
        // 원격용 값으로 들어온 것(중계·입구로 붙은 다른 기기, 휴대폰 주소)은
        // 세션·터미널을 끝내지 못하고, 이 Mac 의 다른 컴퓨터 연결·업데이트·설정을 바꾸거나 이 Mac 을 거쳐 다른 Mac 으로 가지 못한다 (이 Mac 에서만)
        let visitor = key.as_deref().is_some_and(|k| !fleet_core::secret::same(k, &st.secret));
        let post = req.method() == Method::POST;
        if visitor && post && remote::peer_closes(&path) {
            return err(StatusCode::FORBIDDEN, remote::PEER_NO_CLOSE);
        }
        if visitor && remote::host_only(post, &path) {
            return err(StatusCode::FORBIDDEN, remote::HOST_ONLY);
        }
    }
    let write = req.method() != Method::GET;
    let res = next.run(req).await;
    // 쓰기가 끝나면 알림 통로가 쉬던 길도 곧바로 다시 본다 (바뀐 것이 0.5초 안에 화면으로)
    if write {
        st.stream.kick();
    }
    res
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

async fn status(State(st): S) -> Json<Value> {
    let s = st.clock.status();
    Json(json!({
        "version": s.version,
        // 앱 터미널을 터미널 지기가 드는지 (설치할 때 앱 터미널 세션이 끊기지 않으니 기다리지 않아도 됨)
        "term_holders": st.terms.held(),
        "started_at": s.started_at,
        "uptime_secs": s.uptime_secs,
        "jobs_dir": st.jobs_dir,
        "data_dir": st.data_dir,
        // 이 Mac 사용자의 홈 폴더 (화면에서 경로를 ~ 로 줄여 보이려고)
        "home": job::home(),
    }))
}

/// 저장한 Job 과 Job 마다 마지막 실행. 읽지 못한 파일은 problems 로.
async fn jobs(State(st): S) -> Json<Value> {
    let (jobs, problems) = job::load_all(&st.jobs_dir);
    let last: HashMap<String, Run> = st.db.last_per_job().into_iter().map(|r| (r.job_id.clone(), r)).collect();
    let list: Vec<Value> = jobs
        .iter()
        .map(|j| {
            // 부를 세션: 제목과 대화 기록이 남았는지 (없으면 실행할 때 새로 시작)
            let session = j.session.as_deref().map(|sid| {
                let title = st.db.my_title(sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(sid));
                json!({ "sid": sid, "title": title, "exists": st.live.transcript(sid).is_some() })
            });
            json!({ "job": j, "last_run": last.get(&j.id), "session": session, "schedule": schedule_info(&st, &format!("job:{}", j.id), j.schedule.as_deref()) })
        })
        .collect();
    Json(json!({ "jobs": list, "problems": problems, "jobs_dir": st.jobs_dir }))
}

// ── Job·워크플로우 상세 보기 ──

/// 실행들의 요약: 횟수·성공·실패·평균 걸린 시간·비용 합 (끝난 것만)
fn run_stats<'a>(runs: impl Iterator<Item = (&'a str, i64, Option<i64>, Option<f64>)>) -> Value {
    let (mut n, mut ok, mut bad, mut secs, mut timed, mut cost) = (0, 0, 0, 0i64, 0i64, 0f64);
    for (status, start, end, c) in runs {
        n += 1;
        match status {
            "success" => ok += 1,
            "failed" | "stopped" => bad += 1,
            _ => {}
        }
        if let Some(e) = end {
            secs += (e - start).max(0);
            timed += 1;
        }
        cost += c.unwrap_or(0.0);
    }
    json!({ "runs": n, "success": ok, "failed": bad, "avg_secs": if timed > 0 { secs / timed } else { 0 }, "cost": cost })
}

/// Job 하나의 상세: 설정, 부를 세션, 예약, 이 Job 을 쓰는 워크플로우(단계), 최근 실행 30개와 요약, 마지막 성공의 결과물
async fn job_info(State(st): S, axum::extract::Query(q): axum::extract::Query<FileId>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            let (jobs, _) = job::load_all(&st.jobs_dir);
            let j = jobs.iter().find(|j| j.id == q.id).ok_or("그런 Job 이 없어요 (지웠거나 파일에 문제가 있어요)")?;
            let session = j.session.as_deref().map(|sid| {
                let title = st.db.my_title(sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(sid));
                json!({ "sid": sid, "title": title, "exists": st.live.transcript(sid).is_some() })
            });
            let (flows, _) = flow::load_all(&st.jobs_dir, &jobs);
            let used: Vec<Value> = flows
                .iter()
                .filter_map(|f| {
                    let steps: Vec<&str> = f.steps.iter().filter(|s| s.job.as_deref() == Some(j.id.as_str())).map(|s| s.id.as_str()).collect();
                    (!steps.is_empty()).then(|| json!({ "id": f.id, "name": f.name, "steps": steps }))
                })
                .collect();
            let runs = st.db.runs_for_job(&j.id, 30);
            let stats = run_stats(runs.iter().filter(|r| r.status != "running").map(|r| (r.status.as_str(), r.started_at, r.ended_at, r.cost_usd)));
            let artifacts = runs.iter().find(|r| r.status == "success").map(|r| json!({ "run": r.id, "list": st.db.artifacts_for_run(r.id) }));
            Ok(json!({
                "job": j, "session": session, "used_in": used, "runs": runs, "stats": stats, "artifacts": artifacts,
                "schedule": schedule_info(&st, &format!("job:{}", j.id), j.schedule.as_deref()),
            }))
        })
        .await,
    )
}

/// 워크플로우 하나의 상세: 단계(쓰는 Job 의 이름·폴더·모델 포함), 예약, 앞·뒤로 이어지는 것, 최근 실행 30개와 요약
async fn flow_info(State(st): S, axum::extract::Query(q): axum::extract::Query<FileId>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            let (jobs, _) = job::load_all(&st.jobs_dir);
            let (flows, _) = flow::load_all(&st.jobs_dir, &jobs);
            let f = flows.iter().find(|f| f.id == q.id).ok_or("그런 워크플로우가 없어요 (지웠거나 파일에 문제가 있어요)")?;
            let job_of: serde_json::Map<String, Value> = f
                .steps
                .iter()
                .filter_map(|s| s.job.as_deref())
                .filter_map(|id| jobs.iter().find(|j| j.id == id))
                .map(|j| (j.id.clone(), json!({ "name": j.name, "folder": j.folder, "model": j.model, "effort": j.effort, "session": j.session, "prompt": fleet_core::records::cut(&j.prompt, 400) })))
                .collect();
            let downstream: Vec<Value> = flows
                .iter()
                .filter_map(|g| g.after.as_ref().filter(|a| a.flow == f.id).map(|a| json!({ "id": g.id, "name": g.name, "when": a.when })))
                .collect();
            let upstream = f.after.as_ref().map(|a| json!({ "id": a.flow, "name": flows.iter().find(|g| g.id == a.flow).map(|g| g.name.clone()).unwrap_or_else(|| a.flow.clone()), "when": a.when }));
            let runs = st.db.flow_runs_for(&f.id, 30);
            let costs: Vec<Option<f64>> = runs.iter().map(|r| st.db.flow_run_cost(r.id)).collect();
            let stats = run_stats(runs.iter().zip(&costs).filter(|(r, _)| r.status != "running").map(|(r, c)| (r.status.as_str(), r.started_at, r.ended_at, *c)));
            let runs: Vec<Value> = runs
                .into_iter()
                .zip(costs)
                .map(|(r, c)| {
                    let mut v = with_trigger(&st, r);
                    v["cost_usd"] = json!(c);
                    v
                })
                .collect();
            Ok(json!({
                "flow": f, "jobs": job_of, "upstream": upstream, "downstream": downstream, "runs": runs, "stats": stats,
                "schedule": schedule_info(&st, &format!("flow:{}", f.id), f.schedule.as_deref()),
            }))
        })
        .await,
    )
}

// ── Job·워크플로우 만들기·고치기 (화면의 편집 칸, 그래프) ──

#[derive(Deserialize)]
struct FileId {
    id: String,
}

/// 편집할 Job: 파일에 적힌 그대로 {id, form}
async fn job_read(State(st): S, axum::extract::Query(q): axum::extract::Query<FileId>) -> Response {
    reply(blocking(move || fleet_core::edit::read_job(&st.jobs_dir, &q.id).map(|f| json!({ "id": q.id, "form": f }))).await)
}

#[derive(Deserialize)]
struct JobSaveBody {
    /// 고칠 Job id. 없으면 새 Job
    #[serde(default)]
    id: Option<String>,
    form: fleet_core::edit::JobForm,
}

/// Job 저장 (검사 뒤 jobs/<id>.toml) → {id}
async fn job_save(State(st): S, Json(b): Json<JobSaveBody>) -> Response {
    reply(blocking(move || fleet_core::edit::save_job(&st.jobs_dir, b.id.as_deref(), b.form).map(|id| json!({ "id": id }))).await)
}

/// Job 지우기 (이 Job 을 쓰는 워크플로우가 있으면 막음)
async fn job_delete(State(st): S, Json(b): Json<FileId>) -> Response {
    reply(
        blocking(move || {
            let (jobs, _) = job::load_all(&st.jobs_dir);
            let (flows, _) = flow::load_all(&st.jobs_dir, &jobs);
            fleet_core::edit::delete_job(&st.jobs_dir, &b.id, &flows).map(|_| json!({ "ok": true }))
        })
        .await,
    )
}

/// 편집할 워크플로우: 파일에 적힌 그대로 {id, form} (단계 자리 pos 포함)
async fn flow_read(State(st): S, axum::extract::Query(q): axum::extract::Query<FileId>) -> Response {
    reply(blocking(move || fleet_core::edit::read_flow(&st.jobs_dir, &q.id).map(|f| json!({ "id": q.id, "form": f }))).await)
}

#[derive(Deserialize)]
struct FlowSaveBody {
    #[serde(default)]
    id: Option<String>,
    form: fleet_core::edit::FlowForm,
}

/// 워크플로우 저장 (검사 뒤 flows/<id>.toml) → {id}
async fn flow_save(State(st): S, Json(b): Json<FlowSaveBody>) -> Response {
    reply(
        blocking(move || {
            let (jobs, _) = job::load_all(&st.jobs_dir);
            let ids: Vec<String> = job::toml_ids(&st.jobs_dir.join("flows"));
            fleet_core::edit::save_flow(&st.jobs_dir, b.id.as_deref(), b.form, &jobs, &ids).map(|id| json!({ "id": id }))
        })
        .await,
    )
}

/// 워크플로우 지우기 (뒤에 이어지는 워크플로우가 있으면 막음)
async fn flow_delete(State(st): S, Json(b): Json<FileId>) -> Response {
    reply(
        blocking(move || {
            let (jobs, _) = job::load_all(&st.jobs_dir);
            let (flows, _) = flow::load_all(&st.jobs_dir, &jobs);
            fleet_core::edit::delete_flow(&st.jobs_dir, &b.id, &flows).map(|_| json!({ "ok": true }))
        })
        .await,
    )
}

#[derive(Deserialize)]
struct RunRequest {
    job: String,
}

/// Job 하나를 돌린다. 파일은 누를 때마다 새로 읽는다 (고친 내용이 바로 반영되도록).
async fn run(State(st): S, Json(req): Json<RunRequest>) -> Response {
    let (jobs, _) = job::load_all(&st.jobs_dir);
    let Some(job) = jobs.into_iter().find(|j| j.id == req.job) else {
        return err(StatusCode::NOT_FOUND, "그런 Job 이 없습니다");
    };
    match st.runner.start(job) {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(e) => err(StatusCode::CONFLICT, &e),
    }
}

async fn runs(State(st): S) -> Json<Value> {
    Json(json!({ "runs": st.db.recent(50) }))
}

/// 실행 하나와 그 진행 기록 (마지막 400줄).
async fn run_detail(State(st): S, Path(id): Path<i64>) -> Response {
    let Some(run) = st.db.get(id) else {
        return err(StatusCode::NOT_FOUND, "그런 실행이 없습니다");
    };
    // 2초마다 불리고 기록은 몇 MB 가 될 수 있다: 끝의 2MB 만, 서버 일꾼을 막지 않게 따로 읽는다
    let path = st.runner.log_path(id);
    let log = blocking(move || tail_file(&path, 2_000_000)).await;
    Json(json!({ "run": run, "events": events::from_log(&log, 400) })).into_response()
}

/// 파일 끝 `max` 바이트를 글로 (잘린 첫 줄은 뺀다)
fn tail_file(path: &std::path::Path, max: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(max);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    if from > 0 {
        text.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default()
    } else {
        text
    }
}

async fn stop(State(st): S, Path(id): Path<i64>) -> Response {
    if st.runner.stop(id) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err(StatusCode::NOT_FOUND, "도는 중인 실행이 아닙니다")
    }
}

// ── 워크플로우 ──

/// 저장한 워크플로우와 워크플로우마다 마지막 실행. 읽지 못한 파일은 problems 로.
async fn flows(State(st): S) -> Json<Value> {
    let (jobs, _) = job::load_all(&st.jobs_dir);
    let (flows, problems) = flow::load_all(&st.jobs_dir, &jobs);
    let last: HashMap<String, FlowRun> =
        st.db.last_flow_run_per_flow().into_iter().map(|r| (r.flow_id.clone(), r)).collect();
    let list: Vec<Value> = flows
        .iter()
        .map(|f| {
            // 이 워크플로우가 끝나면 이어서 도는 것들
            let downstream: Vec<Value> = flows
                .iter()
                .filter_map(|g| g.after.as_ref().filter(|a| a.flow == f.id).map(|a| json!({ "id": g.id, "name": g.name, "when": a.when })))
                .collect();
            json!({
                "flow": f, "last_run": last.get(&f.id), "downstream": downstream,
                "schedule": schedule_info(&st, &format!("flow:{}", f.id), f.schedule.as_deref()),
            })
        })
        .collect();
    Json(json!({ "flows": list, "problems": problems, "jobs_dir": st.jobs_dir }))
}

#[derive(Deserialize)]
struct FlowRunRequest {
    flow: String,
}

/// 워크플로우 하나를 돌린다. 파일은 누를 때마다 새로 읽는다.
async fn flow_run(State(st): S, Json(req): Json<FlowRunRequest>) -> Response {
    let (jobs, _) = job::load_all(&st.jobs_dir);
    let (flows, problems) = flow::load_all(&st.jobs_dir, &jobs);
    let Some(f) = flows.into_iter().find(|f| f.id == req.flow) else {
        let file = format!("flows/{}.toml", req.flow);
        return match problems.iter().find(|p| p.file == file) {
            Some(p) => err(StatusCode::UNPROCESSABLE_ENTITY, &format!("워크플로우 파일에 문제가 있습니다: {}", p.message)),
            None => err(StatusCode::NOT_FOUND, "그런 워크플로우가 없습니다"),
        };
    };
    match st.engine.start(f) {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(e) => err(StatusCode::CONFLICT, &e),
    }
}

async fn flow_runs(State(st): S) -> Json<Value> {
    let runs: Vec<Value> = st.db.recent_flow_runs(30).into_iter().map(|r| with_trigger(&st, r)).collect();
    Json(json!({ "runs": runs }))
}

/// 실행에 "누가 시작했나"를 화면에 보일 말로 붙인다: 예약 · ← 앞 워크플로우 #번호
fn with_trigger(st: &AppState, r: FlowRun) -> Value {
    let label = match r.trigger.as_deref() {
        Some("schedule") => Some("예약".to_string()),
        Some(t) => t
            .strip_prefix("after:")
            .and_then(|n| n.parse::<i64>().ok())
            .map(|n| match st.db.flow_run(n) {
                Some(up) => format!("← {} #{n}", up.flow_name),
                None => format!("← 실행 #{n}"),
            }),
        None => None,
    };
    let mut v = json!(r);
    v["trigger_label"] = json!(label);
    v
}

/// 예약 하나의 화면용 정보 {text, next, paused, missed, missed_at, last_fired, note}. 예약이 없으면 null
fn schedule_info(st: &AppState, key: &str, text: Option<&str>) -> Value {
    let Some(text) = text else { return Value::Null };
    let state = st.db.schedule_state(key).unwrap_or_default();
    let next = fleet_core::schedule::parse(text).ok().and_then(|s| s.next_after(fleet_core::now()));
    json!({
        "key": key, "text": text, "next": if state.paused { None } else { next }, "paused": state.paused,
        "missed": state.missed, "missed_at": state.missed_at, "last_fired": state.last_fired, "note": state.note,
    })
}

/// 예약 확인 한 번 (20초마다): 지난 예약 시각이 2분 안이면 돌리고, 그보다 오래된 것은 놓친 것으로 적는다.
/// 같은 Job·워크플로우가 아직 도는 중이면 이번 회차는 건너뛰고 알린다. 처음 보는 예약은 지금부터 센다.
fn schedule_tick(st: &AppState) {
    let now = fleet_core::now();
    let (jobs, _) = job::load_all(&st.jobs_dir);
    let (flows, _) = flow::load_all(&st.jobs_dir, &jobs);
    let notify = |title: &str, body: &str| st.notify(title, body, Some("#flows"));
    let mut items: Vec<(String, String, String)> = Vec::new();
    for j in &jobs {
        if let Some(s) = &j.schedule {
            items.push((format!("job:{}", j.id), s.clone(), j.name.clone()));
        }
    }
    for f in &flows {
        if let Some(s) = &f.schedule {
            items.push((format!("flow:{}", f.id), s.clone(), f.name.clone()));
        }
    }
    for (key, text, name) in items {
        let Ok(sched) = fleet_core::schedule::parse(&text) else { continue };
        let Some(state) = st.db.schedule_state(&key) else {
            st.db.schedule_checked(&key, now);
            continue;
        };
        if state.paused {
            st.db.schedule_checked(&key, now);
            continue;
        }
        let d = fleet_core::schedule::due(&sched, state.last_check.unwrap_or(now), now, 120);
        if d.missed > 0 {
            st.db.schedule_missed(&key, d.missed as i64, d.last_missed.unwrap_or(now));
        }
        if let Some(at) = d.fire {
            let started: Result<(), String> = if let Some(id) = key.strip_prefix("job:") {
                match jobs.iter().find(|j| j.id == id) {
                    Some(j) => st.runner.start(j.clone()).map(|rid| st.db.set_run_trigger(rid, "schedule")),
                    None => Err("Job 파일이 없음".into()),
                }
            } else {
                let id = key.trim_start_matches("flow:");
                match flows.iter().find(|f| f.id == id) {
                    Some(f) => st.engine.start_as(f.clone(), Some("schedule"), None).map(|_| ()),
                    None => Err("워크플로우 파일이 없음".into()),
                }
            };
            match started {
                Ok(()) => st.db.schedule_fired(&key, at, None),
                Err(e) => {
                    st.db.schedule_fired(&key, at, Some(&format!("건너뜀: {e}")));
                    notify("예약 실행을 건너뛰었어요", &format!("{name}: {e}"));
                }
            }
        }
        st.db.schedule_checked(&key, now);
    }
}

#[derive(Deserialize)]
struct ScheduleChange {
    /// "flow:<id>" · "job:<id>"
    key: String,
    paused: Option<bool>,
    #[serde(default)]
    clear_missed: bool,
}

/// 예약 켜기·끄기, 놓친 예약 표시 지우기
async fn schedule_change(State(st): S, Json(b): Json<ScheduleChange>) -> Response {
    if !(b.key.starts_with("flow:") || b.key.starts_with("job:")) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "key 는 flow:<id> 나 job:<id> 입니다");
    }
    if let Some(p) = b.paused {
        st.db.set_schedule_paused(&b.key, p);
    }
    if b.clear_missed {
        st.db.clear_missed(&b.key);
    }
    Json(json!({ "ok": true })).into_response()
}

/// 워크플로우 실행 하나와 그 단계들. 단계마다 화면에 보일 이름(title)과 Job 실행(run)을 붙인다.
async fn flow_run_detail(State(st): S, Path(id): Path<i64>) -> Response {
    let Some(fr) = st.db.flow_run(id) else {
        return err(StatusCode::NOT_FOUND, "그런 실행이 없습니다");
    };
    let (jobs, _) = job::load_all(&st.jobs_dir);
    let names: HashMap<&str, &str> = jobs.iter().map(|j| (j.id.as_str(), j.name.as_str())).collect();
    let steps: Vec<Value> = st
        .db
        .flow_steps(id)
        .into_iter()
        .map(|s| {
            let title = match (s.kind.as_str(), &s.job_id) {
                ("approve", _) => "내 승인".to_string(),
                (_, Some(j)) => names.get(j.as_str()).map_or_else(|| j.clone(), |n| n.to_string()),
                _ => s.step_id.clone(),
            };
            let run = s.run_id.and_then(|r| st.db.get(r));
            let artifacts = s.run_id.map(|r| artifacts_with_versions(&st, r)).unwrap_or_default();
            let mut v = serde_json::to_value(&s).unwrap_or(Value::Null);
            if let Value::Object(m) = &mut v {
                m.insert("title".into(), json!(title));
                m.insert("run".into(), json!(run));
                m.insert("artifacts".into(), json!(artifacts));
            }
            v
        })
        .collect();
    // 예약·연계로 시작해 실패한 실행은 열어 보면 나를 기다리는 일에서 내린다
    if fr.status != "running" {
        st.db.ack_flow(id);
    }
    let upstream = st.db.flow_upstream(id);
    Json(json!({ "flow_run": with_trigger(&st, fr), "steps": steps, "upstream": upstream })).into_response()
}

async fn flow_stop(State(st): S, Path(id): Path<i64>) -> Response {
    if st.engine.stop(id) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err(StatusCode::NOT_FOUND, "도는 중인 워크플로우가 아닙니다")
    }
}

#[derive(Deserialize)]
struct Decision {
    step: String,
    #[serde(default)]
    ok: bool,
    note: Option<String>,
    /// 보기가 있는 승인 칸에서 고른 보기
    #[serde(default)]
    choice: Option<String>,
}

/// 승인 칸에 승인(ok: true)이나 거절(ok: false)을 적는다.
async fn flow_decide(State(st): S, Path(id): Path<i64>, Json(d): Json<Decision>) -> Response {
    let note = d.note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    match st.engine.decide(id, &d.step, d.ok, note, d.choice) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err(StatusCode::CONFLICT, &e),
    }
}

async fn waiting(State(st): S) -> Json<Value> {
    let reviews: Vec<Value> = st.assigner.active().into_iter().filter(|a| a["state"] == "review").collect();
    let failures: Vec<Value> = st.db.failures().into_iter().map(|r| with_trigger(&st, r)).collect();
    // 나를 기다리는 세션: 허락·답을 기다리는 것(wait), 일을 마치고 쉬는 것(idle, 언제부터인지와 함께 — 아직 안 본 것만 화면이 고른다)
    let sessions = {
        let st = st.clone();
        blocking(move || {
            let live_sids: std::collections::HashSet<String> = live_agents(&st.live).iter().filter_map(|a| a["sessionId"].as_str().map(String::from)).collect();
            // 도우미·하위 세션: 답은 부탁한 세션이 받으니 "일을 마쳤어요" 에는 넣지 않게 화면에 알린다 (답·허락을 기다리면 그대로 보인다)
            let helpers: std::collections::HashSet<String> = st.helpers.links().into_iter().filter_map(|l| l.sid).collect();
            live_agents(&st.live)
                .into_iter()
                .filter(|a| a["kind"] != "auto")
                .filter_map(|a| {
                    let sid = a["sessionId"].as_str()?.to_string();
                    // 앱 세션의 허락·질문은 아래에서 고르기와 함께 (두 번 보이지 않게)
                    if st.host.state(&sid).is_some_and(|h| h.alive && !h.asks.is_empty()) {
                        return None;
                    }
                    let status = a["status"].as_str().filter(|x| !x.is_empty()).or_else(|| a["state"].as_str()).unwrap_or("").to_string();
                    let pid = a["pid"].as_i64();
                    let term = term_for(&st.terms, &sid, Some(&a));
                    // 화면에 고르기 메뉴가 떠 있으면 답을 기다리는 것 (보기 질문 동안 Claude Code 는 일하는 중이라고 알린다)
                    let menu = term.as_ref().and_then(|t| fleet_core::menu::parse(&st.terms.screen_text(&t.id)));
                    let group = if menu.is_some() { "wait" } else { fleet_core::live::group(&status) };
                    if group == "work" {
                        return None;
                    }
                    // 앱 터미널 세션: Claude Code 가 보기 질문·허락 메뉴를 띄워도 상태는 쉬는 중으로 남으므로, 터미널 화면 끝에 메뉴 안내가 있으면 답을 기다리는 것으로 본다
                    let group = match &term {
                        Some(t) if menu.is_none() => screen_group(&st, t, group),
                        _ => group,
                    };
                    let mut title = st.db.my_title(&sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(&sid));
                    if title.is_empty() {
                        title = a["name"].as_str().unwrap_or("").to_string();
                    }
                    let mut v = json!({ "sid": sid, "title": title, "group": group, "since": pid.and_then(|p| st.live.status_since(p)), "helper": helpers.contains(&sid) });
                    // 일을 마친 세션: 그 차례를 사람이 시켰나 (백그라운드 작업 알림 등으로 스스로 한 차례는 화면이 따로 적는다)
                    if group == "idle" {
                        v["by"] = json!(st.live.turn_origin(&sid));
                    }
                    if group == "wait" {
                        match &term {
                            // 바로 답하기: 앱 터미널 화면에 뜬 메뉴
                            Some(_) => {
                                if let Some(m) = &menu {
                                    v["menu"] = json!(m);
                                }
                            }
                            // 앱 밖 터미널(Ghostty 등)은 그 창에서 답한다
                            None => {
                                v["app"] = json!(pid.and_then(|p| st.live.host_app(p)));
                            }
                        }
                    }
                    Some(v)
                })
                // 앱 터미널의 Claude Code 가 세션을 알리기 전에 묻는 것 (새 폴더 믿기 등): 화면에 메뉴가 떠 있을 때만.
                // 하위 프리셋·도우미로 띄운 세션은 새 폴더(작업 공간)에서 뜨는 일이 많아 여기서 답하게 한다
                .chain(st.terms.list().into_iter().filter(|t| t.alive && t.agent == "claude" && t.sid.as_ref().is_some_and(|s| !live_sids.contains(s))).filter_map(|t| {
                    let sid = t.sid.clone()?;
                    let m = fleet_core::menu::parse(&st.terms.screen_text(&t.id))?;
                    let title = st.db.my_title(&sid).filter(|x| !x.is_empty()).unwrap_or_else(|| format!("Claude Code · {}", t.folder.rsplit('/').next().unwrap_or("")));
                    Some(json!({ "sid": sid, "title": title, "group": "wait", "since": t.started_at, "agent": "claude", "menu": m, "helper": helpers.contains(&sid) }))
                }))
                // 앱 터미널의 Codex: 화면으로 칸을 정하고, 마지막으로 대화가 바뀐 때부터 기다린 것으로
                .chain(st.terms.list().into_iter().filter(|t| t.alive && t.agent == "codex").filter_map(|t| {
                    let sid = t.sid.clone()?;
                    let group = screen_group(&st, &t, "idle");
                    if group == "work" {
                        return None;
                    }
                    let since = t.thread.as_deref().and_then(|th| st.codex.cached(th)).and_then(|i| i["updatedAt"].as_i64()).unwrap_or(t.started_at);
                    // 터미널로 연결한 도우미도 도우미 (답은 부탁한 세션이 받으니 "일을 마쳤어요" 에서 빠진다)
                    let mut v = json!({ "sid": sid, "title": codex_title(&st, &sid, &t), "group": group, "since": since, "agent": "codex", "helper": helpers.contains(&sid) });
                    if group == "wait"
                        && let Some(m) = fleet_core::menu::parse(&st.terms.screen_text(&t.id))
                    {
                        v["menu"] = json!(m);
                    }
                    Some(v)
                }))
                // 앱 세션(정식 통로)이 허락·질문을 기다림: 화면 메뉴와 같은 모양으로 (버튼으로 답함)
                .chain(
                    [(helper::Chan::Codex, st.codex_host.list()), (helper::Chan::Agy, st.acp_host.list()), (helper::Chan::Claude, st.host.list())]
                        .into_iter()
                        .flat_map(|(ch, l)| l.into_iter().map(move |h| (ch, h)))
                        .filter(|(_, h)| !h.asks.is_empty())
                        .map(|(ch, h)| {
                            let title = if ch == helper::Chan::Claude { claude_host_title(&st, &h.sid, &h) } else { host_title(&st, &h.sid, &h, ch.name()) };
                            let menu = host_menu(&st, ch, &h.sid, &h.asks[0]);
                            json!({ "sid": h.sid, "title": title, "group": "wait", "since": h.asks[0].at, "agent": ch.agent(), "menu": menu, "helper": helpers.contains(&h.sid) })
                        }),
                )
                .chain(st.terms.list().into_iter().filter(|t| t.alive && t.agent == "agy").filter_map(|t| {
                    let sid = t.sid.clone()?;
                    let group = screen_group(&st, &t, "idle");
                    if group == "work" {
                        return None;
                    }
                    let since = t.thread.as_deref().and_then(fleet_core::agy::updated_at).unwrap_or(t.started_at);
                    let mut v = json!({ "sid": sid, "title": agy_title(&st, &sid, &t), "group": group, "since": since, "agent": "agy", "helper": helpers.contains(&sid) });
                    if group == "wait"
                        && let Some(m) = fleet_core::menu::parse(&st.terms.screen_text(&t.id))
                    {
                        v["menu"] = json!(m);
                    }
                    Some(v)
                }))
                .collect::<Vec<Value>>()
        })
        .await
    };
    // 도우미에게 넘어가지 않고 멈춘 부탁 (3분 넘게): [화면 보기]·[취소]
    let stuck: Vec<Value> = st
        .helpers
        .stuck()
        .into_iter()
        .map(|a| json!({ "id": a.id, "role": a.role, "owner": a.owner, "owner_title": a.owner_title, "helper": a.helper, "note": a.note, "since": a.created }))
        .collect();
    Json(json!({ "waiting": st.db.waiting(), "reviews": reviews, "failures": failures, "sessions": sessions, "helper_stuck": stuck }))
}

// ── 남은 일 맡기기 ──

fn reply(r: Result<Value, String>) -> Response {
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

#[derive(Deserialize)]
struct TaskQuery {
    task_id: i64,
}

/// 맡기기 창: 이어서·새로 각각 어느 폴더에서 어떻게 도는지
async fn assign_preview(State(st): S, axum::extract::Query(q): axum::extract::Query<TaskQuery>) -> Response {
    reply(blocking(move || st.assigner.preview(q.task_id)).await)
}

#[derive(Deserialize)]
struct AssignRequest {
    task_id: i64,
    /// continue(그 일을 남긴 세션 이어서) · fresh
    mode: String,
    /// edit(고치기) · read(조사만)
    power: String,
}

async fn assign(State(st): S, Json(b): Json<AssignRequest>) -> Response {
    reply(blocking(move || st.assigner.assign(b.task_id, &b.mode, &b.power)).await)
}

/// 지금 열려 있는 세션들 (claude agents 목록에서 끝난 것을 뺀다)
fn live_agents(live: &Live) -> Vec<Value> {
    const DEAD: [&str; 4] = ["stopped", "completed", "done", "failed"];
    live.agents()
        .into_iter()
        .filter(|s| {
            let status = s["status"].as_str().filter(|x| !x.is_empty()).or_else(|| s["state"].as_str()).unwrap_or("");
            !DEAD.contains(&status)
        })
        .collect()
}

/// 이 세션을 돌리는 앱 안 터미널 (살아 있는 것). 세션 목록의 pid 로 찾고, 아직 목록에 없으면 띄울 때 정한 세션 id 로.
/// 앱의 셸 터미널 안에서 사람이 실행한 Claude 는 그 셸 터미널 (부모를 따라 올라가 찾는다)
fn term_for(terms: &Terms, sid: &str, agent: Option<&Value>) -> Option<TermInfo> {
    match agent.and_then(|a| a["pid"].as_i64()) {
        Some(pid) => terms.by_pid(pid).or_else(|| shell_term_of(terms, pid)),
        None => terms.by_sid(sid).filter(|t| t.alive),
    }
}

/// 프로세스 부모 지도 (pid → 부모 pid). ps 를 한 번 돌려 2초 동안 다시 쓴다 (세션 목록·현황이 자주 부른다)
type ParentMap = Arc<HashMap<i64, i64>>;

fn parent_map() -> ParentMap {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, ParentMap)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, m)) = c.as_ref()
        && at.elapsed() < std::time::Duration::from_secs(2)
    {
        return m.clone();
    }
    let out = std::process::Command::new("/bin/ps").args(["-axo", "pid=,ppid="]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let m: HashMap<i64, i64> = out
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        })
        .collect();
    let m = Arc::new(m);
    *c = Some((std::time::Instant::now(), m.clone()));
    m
}

/// 이 프로세스가 앱의 셸 터미널 안에서 돌면 그 터미널 (부모를 몇 단계 따라 올라간다)
fn shell_term_of(terms: &Terms, pid: i64) -> Option<TermInfo> {
    let map = parent_map();
    let mut p = pid;
    for _ in 0..8 {
        let pp = *map.get(&p)?;
        if pp <= 1 {
            return None;
        }
        if let Some(t) = terms.by_pid(pp).filter(|t| t.agent == "shell") {
            return Some(t);
        }
        p = pp;
    }
    None
}

/// 지금 터미널 화면 아래쪽에 고르기 메뉴 안내 줄(보기 질문·허락·폴더 믿기)이 떠 있는지
fn menu_on_screen(screen: &str) -> bool {
    // 안내 줄이 없는 메뉴(질문 여럿의 답 확인 화면)도
    if fleet_core::menu::parse(screen).is_some() {
        return true;
    }
    // 대화 글에 같은 말이 있을 수 있어 화면 아래쪽 몇 줄만 본다
    let bottom: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).rev().take(6).collect();
    // Claude Code: "Enter to select · Esc to cancel", Codex: "Press enter to confirm or esc to cancel", Codex 폴더 믿기: "enter continue · esc back"
    bottom.iter().any(|l| {
        let l = l.to_lowercase();
        // Antigravity(agy) 의 맨 아래 상태 줄 "esc to cancel      auto · Gemini …" 은 일하는 중에도 떠서 메뉴가 아니다
        if l.trim_start().starts_with("esc to cancel") && l.contains("   ") {
            return false;
        }
        ["enter to select", "enter to confirm", "esc to cancel", "to navigate", "↑/↓ navigate", "enter continue"].iter().any(|k| l.contains(k))
    })
}

/// 앱 터미널에 사람이 친 것처럼 글을 넣는다. 고르기 메뉴(허락·보기 질문)가 떠 있으면 넣지 않는다:
/// 끝의 Enter 나 글 속 숫자·y 가 사람이 보지 못한 보기를 골라 버리므로
fn type_into(st: &AppState, t: &TermInfo, text: &str) -> Result<(), String> {
    if menu_on_screen(&st.terms.screen_text(&t.id)) {
        return Err("그 세션이 지금 터미널에서 묻고 있어요 (허락·보기 고르기). 터미널에서 먼저 답한 뒤 다시 보내 주세요".into());
    }
    st.terms.type_text(&t.id, text)
}

/// 터미널 화면 아래쪽에 "esc to interrupt"(일하는 중 줄)가 있는지. Codex 는 Claude Code 처럼 상태를 알려 주지 않아 화면으로 본다
fn busy_on_screen(screen: &str) -> bool {
    screen.lines().filter(|l| !l.trim().is_empty()).rev().take(10).any(|l| l.to_lowercase().contains("esc to interrupt"))
}

/// 앱 터미널 세션의 칸: 에이전트가 알려 준 칸(base)에 화면을 더한다. 메뉴가 떠 있으면 입력 대기, Codex 는 일하는 중 줄이 있으면 일하는 중
fn screen_group(st: &AppState, t: &TermInfo, base: &'static str) -> &'static str {
    if base != "idle" {
        return base;
    }
    let screen = st.terms.screen_text(&t.id);
    if menu_on_screen(&screen) {
        "wait"
    } else if (t.agent == "codex" && busy_on_screen(&screen)) || (t.agent == "agy" && fleet_core::agy::busy_on_screen(&screen)) {
        "work"
    } else {
        "idle"
    }
}

/// 앱 터미널 Codex 의 화면 설정 (이 실행에만 넘긴다). ~/.codex/config.toml 에 같은 설정을 적어 두었으면 그 값을 따른다.
/// - 켤 때 새 버전 안내 끄기: 안내 창이 떠 있는 동안 친 글자가 들어가면 brew 로 Codex 가 올라간다.
///   새 버전은 앱이 따로 알린다 (Codex 목록의 update)
/// - 휠 한 칸에 3줄: Codex 기본은 1줄이라 긴 답을 거슬러 올라가기 힘들다
fn codex_tui_args() -> Vec<String> {
    let cfg = fleet_core::codex::codex_home().and_then(|h| std::fs::read_to_string(h.join("config.toml")).ok()).unwrap_or_default();
    codex_tui_args_for(&cfg)
}

fn codex_tui_args_for(cfg: &str) -> Vec<String> {
    // `이름 = 값` 또는 `tui.이름 = 값` 줄이 있으면 사용자가 정한 것
    let set = |name: &str| {
        cfg.lines().any(|l| {
            l.split('#').next().and_then(|l| l.split_once('=')).is_some_and(|(k, _)| k.trim().trim_matches('"').rsplit('.').next() == Some(name))
        })
    };
    [("check_for_update_on_startup", "check_for_update_on_startup=false"), ("mouse_scroll_speed", "tui.mouse_scroll_speed=3")]
        .into_iter()
        .filter(|(name, _)| !set(name))
        .flat_map(|(_, v)| ["-c".to_string(), v.to_string()])
        .collect()
}

#[cfg(test)]
mod codex_tui_tests {
    #[test]
    fn adds_both_when_unset() {
        assert_eq!(super::codex_tui_args_for("model = \"x\"\n[tui]\nscreen_reader_detection_done = true\n"), ["-c", "check_for_update_on_startup=false", "-c", "tui.mouse_scroll_speed=3"]);
    }

    #[test]
    fn keeps_user_values() {
        assert_eq!(super::codex_tui_args_for("[tui]\nmouse_scroll_speed = 5\n"), ["-c", "check_for_update_on_startup=false"]);
        assert_eq!(super::codex_tui_args_for("check_for_update_on_startup = true\ntui.mouse_scroll_speed = 2\n"), Vec::<String>::new());
        // 주석은 사용자가 정한 것이 아님
        assert_eq!(super::codex_tui_args_for("# mouse_scroll_speed = 9\n").len(), 4);
    }
}

/// 앱 터미널의 Codex 에 도우미 도구(작업 기록 도구의 helper_*)를 붙이는 Codex 실행 인자.
/// 설정 파일을 바꾸지 않고 `-c mcp_servers.hudson-fleet.*` 로 이 실행에만 넘기고, 이 세션 id·앱 포트·기록 폴더를 환경 변수로 준다
/// (Codex 는 MCP 서버에 환경 변수를 다 넘기지 않으므로 env 로 정해 준다). 도구가 오래 기다리므로 시간 제한을 늘린다
fn codex_mcp_args(st: &AppState, sid: &str) -> Vec<String> {
    let Ok(exe) = std::env::current_exe().map(|p| p.canonicalize().unwrap_or(p)) else { return Vec::new() };
    let q = |v: &str| serde_json::to_string(v).unwrap_or_default(); // TOML 기본 글자(따옴표, \ 이스케이프)
    let env = format!(
        "{{HUDSON_FLEET_MCP_SID={},HUDSON_FLEET_MCP_AGENT=\"codex\",HUDSON_FLEET_APP_PORT={},HUDSON_FLEET_APP_DATA={},HUDSON_FLEET_JOBS_DIR={}}}",
        q(sid),
        q(&st.port.to_string()),
        q(&st.data_dir.to_string_lossy()),
        q(&st.jobs_dir.to_string_lossy())
    );
    [
        format!("mcp_servers.hudson-fleet.command={}", q(&exe.to_string_lossy())),
        "mcp_servers.hudson-fleet.args=[\"mcp\"]".to_string(),
        format!("mcp_servers.hudson-fleet.env={env}"),
        "mcp_servers.hudson-fleet.tool_timeout_sec=660".to_string(),
        // 작업 기록·도우미 도구는 부를 때마다 묻지 않는다 (Codex 는 MCP 도구를 늘 승인받는다. 승인 안 함이면 막힘)
        "mcp_servers.hudson-fleet.default_tools_approval_mode=\"approve\"".to_string(),
    ]
    .into_iter()
    .flat_map(|v| ["-c".to_string(), v])
    .collect()
}

/// Codex 앱 세션(정식 통로)에 넘기는 작업 기록 도구 MCP 설정 (thread/start 의 config): 터미널의 `-c mcp_servers.hudson-fleet.*` 와 같은 것
pub(crate) fn codex_mcp_config(st: &AppState, sid: &str) -> Value {
    let exe = std::env::current_exe().map(|p| p.canonicalize().unwrap_or(p)).map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    json!({
        "mcp_servers": {
            "hudson-fleet": {
                "command": exe,
                "args": ["mcp"],
                "env": {
                    "HUDSON_FLEET_MCP_SID": sid,
                    "HUDSON_FLEET_MCP_AGENT": "codex",
                    "HUDSON_FLEET_APP_PORT": st.port.to_string(),
                    "HUDSON_FLEET_APP_DATA": st.data_dir.to_string_lossy(),
                    "HUDSON_FLEET_JOBS_DIR": st.jobs_dir.to_string_lossy(),
                },
                "tool_timeout_sec": 660,
                "default_tools_approval_mode": "approve",
            }
        }
    })
}

/// 앱 터미널 세션의 칸 (화면 포함): Claude Code 는 Claude Code 가 알려 준 상태, Codex 는 화면으로
fn term_group(st: &AppState, t: &TermInfo) -> &'static str {
    let base = if t.agent == "codex" || t.agent == "agy" {
        "idle"
    } else {
        let a = live_agents(&st.live).into_iter().find(|a| a["pid"].as_i64() == Some(i64::from(t.pid)));
        let status = a.as_ref().and_then(|a| a["status"].as_str().filter(|x| !x.is_empty()).or_else(|| a["state"].as_str())).unwrap_or("").to_string();
        fleet_core::live::group(&status)
    };
    screen_group(st, t, base)
}

/// 세션 제목 (사람이 붙인 이름 → Codex 는 codex_title, Claude 는 대화 기록 제목)
fn session_title(st: &AppState, sid: &str) -> String {
    if let Some(t) = st.terms.by_sid(sid).filter(|t| t.alive && t.agent == "codex") {
        return codex_title(st, sid, &t);
    }
    if let Some(t) = st.terms.by_sid(sid).filter(|t| t.alive && t.agent == "agy") {
        return agy_title(st, sid, &t);
    }
    st.db.my_title(sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(sid))
}

/// 앱 터미널의 Codex 가 지금 쓰는 대화. 정해지거나 바뀌면(/new 등) 터미널 기록에도 적는다.
/// 아직 잠금을 잡지 않았으면(첫 마디 전, 이어 연 직후) 적어 둔 대화
fn codex_thread(st: &AppState, t: &TermInfo) -> Option<String> {
    let program = which("codex")?;
    let others: Vec<String> = st
        .terms
        .list()
        .into_iter()
        .filter(|o| o.alive && o.agent == "codex" && o.id != t.id && o.folder == t.folder)
        .filter_map(|o| o.thread)
        .collect();
    match st.codex.thread_of(&program, t.pid, &t.folder, t.started_at, &others) {
        Some(th) => {
            if t.thread.as_deref() != Some(th.as_str()) {
                st.terms.set_thread(&t.id, &th);
            }
            Some(th)
        }
        None => t.thread.clone(),
    }
}

/// 5초마다: 살아 있는 Codex 터미널의 대화와 그 정보(이름·모델)를 읽어 둔다
fn refresh_codex(st: &AppState) {
    // Codex 읽기 통로는 2분 동안 물을 일이 없으면 닫는다 (시험: HUDSON_FLEET_CODEX_IDLE=초)
    let idle = std::env::var("HUDSON_FLEET_CODEX_IDLE").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
    st.codex.reap(std::time::Duration::from_secs(idle));
    for t in st.terms.list().into_iter().filter(|t| t.alive && t.agent == "agy") {
        agy_thread(st, &t);
        if let Some(sid) = t.sid.clone() {
            let t2 = st.terms.by_sid(&sid).unwrap_or(t.clone());
            st.db.note_term_session(&sid, &agy_title(st, &sid, &t2), &t.folder, TERM_APP);
        }
    }
    for t in st.terms.list().into_iter().filter(|t| t.alive && t.agent == "codex") {
        if let Some(sid) = t.sid.clone() {
            st.db.note_term_session(&sid, &codex_title(st, &sid, &t), &t.folder, TERM_APP);
        }
    }
    let terms: Vec<TermInfo> = st.terms.list().into_iter().filter(|t| t.alive && t.agent == "codex").collect();
    if terms.is_empty() {
        return;
    }
    let Some(program) = which("codex") else { return };
    for t in terms {
        if let Some(th) = codex_thread(st, &t) {
            st.codex.info(&program, &th);
        }
    }
}

/// 앱 터미널의 Antigravity(agy) 가 지금 쓰는 대화 (presence/<id>.lock 을 잡은 것). 바뀌면 터미널 기록에도 적는다
pub(crate) fn agy_thread(st: &AppState, t: &TermInfo) -> Option<String> {
    match fleet_core::agy::conversation_of(t.pid) {
        Some(th) => {
            if t.thread.as_deref() != Some(th.as_str()) {
                st.terms.set_thread(&t.id, &th);
            }
            Some(th)
        }
        None => t.thread.clone(),
    }
}

/// Antigravity 터미널의 제목: 사람이 붙인 이름 → agy 가 붙인 대화 이름 → "Antigravity · 폴더"
pub(crate) fn agy_title(st: &AppState, sid: &str, t: &TermInfo) -> String {
    st.db
        .my_title(sid)
        .filter(|x| !x.is_empty())
        .or_else(|| t.thread.as_deref().and_then(fleet_core::agy::title).map(|n| fleet_core::records::cut(&n, 80)))
        .filter(|x| !x.trim().is_empty())
        .unwrap_or_else(|| format!("Antigravity · {}", std::path::Path::new(&t.folder).file_name().and_then(|n| n.to_str()).unwrap_or("")))
}

/// agy 전역 MCP 설정(~/.gemini/config/mcp_config.json)에 hudson-fleet 작업 기록 도구를 등록한다 (`agy mcp add`).
/// 없거나 가리키는 실행 파일이 없으면 이 실행 파일로, /Applications 에 깐 앱이면 그 앱으로 바꾼다 (시험 빌드가 깐 앱 것을 덮지 않게).
/// 앱 밖에서 켠 agy 도 이 MCP 를 띄우지만 세션 번호가 없어 도구를 보이지 않는다 (mcp.rs)
fn ensure_agy_mcp(agy: &str) {
    static DONE: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    if *done {
        return;
    }
    let Ok(exe) = std::env::current_exe().map(|p| p.canonicalize().unwrap_or(p)) else { return };
    let exe = exe.to_string_lossy().into_owned();
    let cfg = fleet_core::job::home().join(".gemini").join("config").join("mcp_config.json");
    let text = std::fs::read_to_string(&cfg).unwrap_or_default();
    let cur: Option<String> = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["mcpServers"]["hudson-fleet"]["command"].as_str().map(String::from));
    let installed = exe.starts_with("/Applications/");
    let need = match &cur {
        // 주석이 있는 등 읽지 못하는 설정이면 이름이 없을 때만 더한다
        None => !text.contains("\"hudson-fleet\""),
        Some(c) => !std::path::Path::new(c).exists() || (installed && *c != exe),
    };
    if need {
        match std::process::Command::new(agy).args(["mcp", "add", "hudson-fleet", &exe, "mcp"]).stdin(std::process::Stdio::null()).output() {
            Ok(o) if o.status.success() => eprintln!("Antigravity 에 작업 기록 도구(MCP)를 등록함: {exe}"),
            Ok(o) => eprintln!("Antigravity 에 MCP 를 등록하지 못함: {}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => eprintln!("Antigravity 에 MCP 를 등록하지 못함: {e}"),
        }
    }
    *done = true;
}

/// 앱을 깔거나 올린 뒤 켤 때: Claude Code·Antigravity 에 이 앱의 작업 기록 도구(MCP)를 저절로 등록한다.
/// - /Applications 에 깐 앱일 때만 (시험·개발 빌드가 사람의 설정을 바꾸지 않게. 시험은 HUDSON_FLEET_AUTO_REGISTER=1)
/// - Claude Code: 등록이 없거나, 같은 이름이 지워진 실행 파일을 가리키면 이 앱으로 (`claude mcp add --scope user`).
///   사람이 설정에서 [연결 끊기] 를 눌렀으면(기록 폴더 mcp-off) 다시 등록하지 않는다. 다른 실행 파일을 가리키면 그대로 둔다
/// - Antigravity: agy 가 있으면 전역 MCP 설정에 등록 (ensure_agy_mcp)
/// - Codex: 앱이 Codex 를 띄울 때마다 이 실행에만 붙이므로 등록할 것이 없다
fn auto_register(st: &AppState) {
    let exe = std::env::current_exe().map(|p| p.canonicalize().unwrap_or(p)).unwrap_or_default().to_string_lossy().into_owned();
    if !exe.starts_with("/Applications/") && std::env::var("HUDSON_FLEET_AUTO_REGISTER").as_deref() != Ok("1") {
        return;
    }
    if !st.data_dir.join("mcp-off").exists() {
        let s = st.mcp_link.status();
        let current_gone = s["current"].as_str().and_then(|c| c.split_whitespace().next()).is_some_and(|c| !std::path::Path::new(c).exists());
        let need = match s["state"].as_str() {
            Some("none") => true,
            Some("elsewhere") => current_gone,
            _ => false,
        };
        if need {
            match st.mcp_link.connect() {
                Ok(v) => eprintln!("Claude Code 에 작업 기록 도구(MCP)를 등록함: {}", v["command"].as_str().unwrap_or("")),
                Err(e) => eprintln!("Claude Code 에 MCP 를 등록하지 못함: {e}"),
            }
        }
    }
    if let Some(agy) = which("agy") {
        ensure_agy_mcp(&agy);
    }
}

/// 앱 터미널에서 agy 를 띄울 프로그램·인자: `/usr/bin/env` 로 이 세션 번호·앱 포트·기록 폴더를 주고(agy 가 MCP 서버에 넘김, env 는 exec 라 pid 그대로),
/// 이 실행에서만 hudson-fleet MCP 도구를 묻지 않고 쓰게 허락한다 (`--settings`, 저장 안 됨)
fn agy_launch(st: &AppState, sid: &str, agy: &str, args: &[String]) -> (String, Vec<String>) {
    ensure_agy_mcp(agy);
    let mut out = vec![
        format!("HUDSON_FLEET_MCP_SID={sid}"),
        "HUDSON_FLEET_MCP_AGENT=agy".to_string(),
        format!("HUDSON_FLEET_APP_PORT={}", st.port),
        format!("HUDSON_FLEET_APP_DATA={}", st.data_dir.to_string_lossy()),
        format!("HUDSON_FLEET_JOBS_DIR={}", st.jobs_dir.to_string_lossy()),
        agy.to_string(),
        "--settings".to_string(),
        json!({ "permissions": { "allow": ["mcp(hudson-fleet/*)"] } }).to_string(),
    ];
    out.extend(args.iter().cloned());
    ("/usr/bin/env".to_string(), out)
}

/// Antigravity 모델 이름 (`agy models` 의 이름, 모르면 id)
fn agy_model_name(model: &str) -> Value {
    which("agy").map(|p| fleet_core::agy::models(&p)).unwrap_or_default().into_iter().find(|x| x["id"] == model).map(|x| x["name"].clone()).unwrap_or_else(|| json!(model))
}

/// 터미널을 띄울 때 넘긴 --model 값 (이어 열 인자에 적어 둔 것)
fn agy_model_of(st: &AppState, t: &TermInfo) -> Option<String> {
    let k = st.terms.keep_of(&t.id)?;
    k.extra.iter().position(|a| a == "--model").and_then(|i| k.extra.get(i + 1).cloned())
}

/// Antigravity 터미널 세션 보기: 대화 기록은 아직 읽지 않고 터미널만 (칸·제목·모델)
fn agy_activity(st: &AppState, t: &TermInfo, sid: &str) -> Value {
    let thread = agy_thread(st, t);
    let group = screen_group(st, t, "idle");
    let model = agy_model_of(st, t);
    json!({
        "sid": sid, "live": true,
        "status": match group { "wait" => "waiting", "work" => "busy", _ => "idle" },
        "group": group, "term": t.id, "agent": "agy",
        "bg_id": null, "app": TERM_APP, "kind": "interactive",
        "cwd": t.folder, "folder": t.folder,
        "title": agy_title(st, sid, t),
        "model": model, "model_name": model.as_deref().map(agy_model_name), "effort": null,
        "thread": thread,
        "events": [],
    })
}

/// Codex 터미널의 제목: 사람이 붙인 이름 → 도우미면 "<역할> 도우미" → Codex 가 붙인 대화 이름 → "Codex · 폴더"
/// (도우미는 첫 부탁 글로 대화 이름이 붙어 "[… 세션의 부탁] …" 처럼 보이므로 역할 이름으로)
fn codex_title(st: &AppState, sid: &str, t: &TermInfo) -> String {
    st.db
        .my_title(sid)
        .filter(|x| !x.is_empty())
        .or_else(|| st.helpers.links().into_iter().find(|l| l.sid.as_deref() == Some(sid)).map(|l| helper::role_title(&l.role)))
        .or_else(|| t.thread.as_deref().and_then(|th| st.codex.cached(th)).and_then(|i| i["name"].as_str().or(i["preview"].as_str()).map(|n| fleet_core::records::cut(n, 80))))
        .filter(|x| !x.trim().is_empty())
        .unwrap_or_else(|| format!("Codex · {}", std::path::Path::new(&t.folder).file_name().and_then(|n| n.to_str()).unwrap_or("")))
}

/// Codex 터미널 세션의 대화 보기: Codex 대화 기록(app-server)을 Claude Code 대화 기록과 같은 줄 모양으로
fn codex_activity(st: &AppState, t: &TermInfo, sid: &str, max: usize) -> Value {
    let program = which("codex");
    let thread = codex_thread(st, t);
    let (info, mut events, busy, error) = match (&program, &thread) {
        (Some(p), Some(th)) => {
            let info = st.codex.info(p, th);
            match st.codex.events(p, th, max) {
                Ok((e, b)) => (info, e, b, None),
                Err(e) => (info, Vec::new(), false, Some(e)),
            }
        }
        _ => (None, Vec::new(), false, None),
    };
    let screen = st.terms.screen_text(&t.id);
    let group = if menu_on_screen(&screen) {
        "wait"
    } else if busy || busy_on_screen(&screen) {
        "work"
    } else {
        "idle"
    };
    // 다른 프로세스(이 앱의 통로)가 읽으면 아직 도는 차례도 "멈춤"으로 보인다: 화면이 일하는 중·묻는 중이면 그 줄은 뺀다
    if group != "idle" && events.last().is_some_and(|e| e.kind == "fleet" && e.text == "멈춤") {
        events.pop();
    }
    let info = info.unwrap_or(Value::Null);
    // 고르기 칸에 보이는 Codex 모델 이름 (GPT-6.2-Sol 같은)
    let model_name = info["model"].as_str().and_then(|m| codex_models().into_iter().find(|x| x["id"] == m)).map(|x| x["name"].clone());
    json!({
        "sid": sid, "live": true,
        "status": match group { "wait" => "waiting", "work" => "busy", _ => "idle" },
        "group": group, "term": t.id, "agent": "codex",
        "bg_id": null, "app": TERM_APP, "kind": "interactive",
        "cwd": t.folder, "folder": t.folder,
        "title": codex_title(st, sid, t),
        "model": info["model"], "model_name": model_name, "effort": info["reasoningEffort"],
        // Codex 의 대화 id (아직 한 마디도 안 했으면 없음)
        "thread": thread,
        "codex_error": error,
        "events": events,
    })
}

/// 앱이 켜질 때: terms.json 에 남은 세션(앱이 꺼져서 끝난 앱 터미널 세션)을 `claude --resume` 으로 다시 연다.
/// 대화 기록이 없거나 이미 다른 곳에서 열린 세션은 건너뛴다
/// 터미널 지기의 소켓 폴더: 기록 폴더의 terms/ (소켓 경로가 너무 길면(맥은 104바이트까지) 나만 쓰는 임시 폴더에 기록 폴더마다 하나)
fn holder_dir(data: &std::path::Path) -> PathBuf {
    let d = data.join("terms");
    if d.join("t0000000000000000.sock").as_os_str().len() < 100 {
        return d;
    }
    let mut h: u64 = 0xcbf29ce484222325;
    for b in data.as_os_str().as_encoded_bytes() {
        h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    std::env::temp_dir().join(format!("hf-{:x}", h & 0xffff_ffff))
}

fn restore_terms(st: &AppState) {
    // 다 다룰 때까지 붙들어 둔다: 지기에 다시 붙거나 첫 터미널을 여는 사이에 파일을 새로 써도(사람이 터미널을 열거나 닫음 등) 나머지가 지워지지 않게.
    // 폴더가 아직 안 보이거나(외장·iCloud 가 늦게 붙음) codex 를 못 찾은 기록은 다음에 다시 열도록 남긴다
    let kept = st.terms.kept();
    st.terms.hold(kept.clone());
    // 먼저 지난번 서버가 든 터미널 지기들에 다시 붙는다 (그 세션들은 아래에서 다시 열지 않는다)
    let (adopted, done) = st.terms.adopt_all();
    if !adopted.is_empty() {
        eprintln!("터미널 지기에 다시 붙음: {}개", adopted.len());
    }
    // 앱이 꺼진 사이 스스로 끝낸 것(/exit 등)은 다시 열지 않는다
    for sid in &done {
        st.terms.release(sid);
    }
    let agents = live_agents(&st.live);
    for k in kept.into_iter().filter(|k| !done.contains(&k.sid)) {
        if !std::path::Path::new(&k.folder).is_dir() {
            continue;
        }
        if k.agent == "shell" {
            // 셸 터미널: 같은 폴더에서 새 셸로
            if st.terms.by_sid(&k.sid).is_some_and(|t| t.alive) {
                st.terms.release(&k.sid);
                continue;
            }
            let r = st.terms.start(TermStart { folder: &k.folder, program: &login_shell(), args: &["-l".to_string()], title: "터미널", sid: Some(&k.sid), cols: 100, rows: 30, keep: Some(k.clone()), agent: "shell" });
            match r {
                Ok(id) => {
                    st.terms.release(&k.sid);
                    eprintln!("앱 터미널 다시 엶 (셸): {} → {id}", k.folder)
                }
                Err(e) => eprintln!("셸을 다시 열지 못함 {}: {e}", k.folder),
            }
            continue;
        }
        if k.agent == "codex" {
            // Codex: 적어 둔 Codex 대화로 (Codex 대화 기록은 Codex 가 들고 있다)
            let Some(codex) = which("codex") else { continue };
            if st.terms.by_sid(&k.sid).is_some_and(|t| t.alive) {
                st.terms.release(&k.sid);
                continue;
            }
            // 앱이 갑자기 꺼져 터미널 없이 남은 Codex 가 그 대화를 잡고 있으면 먼저 끝낸다 (둘이 한 대화에 쓰지 않게)
            if let Some(th) = &k.thread {
                for pid in fleet_core::codex::end_orphans(th) {
                    eprintln!("터미널 없이 남은 Codex 를 끝냄: pid {pid}");
                }
            }
            // 적어 둔 대화가 있으면 그 대화로. 없으면 (아직 한 마디도 안 한 터미널) 새 대화로:
            // 그 폴더의 마지막 대화(--last)는 같은 폴더의 다른 Codex 터미널 것일 수 있어 둘이 한 대화를 잡게 된다
            let mut args = match &k.thread {
                Some(th) => vec!["resume".to_string(), th.clone()],
                None => Vec::new(),
            };
            args.extend(k.extra.iter().cloned());
            args.extend(codex_mcp_args(st, &k.sid));
            args.extend(codex_tui_args());
            let r = st.terms.start(TermStart { folder: &k.folder, program: &codex, args: &args, title: "Codex", sid: Some(&k.sid), cols: 100, rows: 30, keep: Some(k.clone()), agent: "codex" });
            match r {
                Ok(id) => {
                    st.terms.release(&k.sid);
                    eprintln!("앱 터미널 다시 엶 (Codex): {} → {id}", k.folder)
                }
                Err(e) => eprintln!("Codex 를 다시 열지 못함 {}: {e}", k.folder),
            }
            continue;
        }
        if k.agent == "agy" {
            // Antigravity: 적어 둔 대화로 (`agy --conversation <id>`), 아직 한 마디도 안 했으면 새로
            let Some(agy) = which("agy") else { continue };
            if st.terms.by_sid(&k.sid).is_some_and(|t| t.alive) {
                st.terms.release(&k.sid);
                continue;
            }
            let mut args = match &k.thread {
                Some(th) => vec!["--conversation".to_string(), th.clone()],
                None => Vec::new(),
            };
            args.extend(k.extra.iter().cloned());
            let (program, args) = agy_launch(st, &k.sid, &agy, &args);
            let r = st.terms.start(TermStart { folder: &k.folder, program: &program, args: &args, title: "Antigravity", sid: Some(&k.sid), cols: 100, rows: 30, keep: Some(k.clone()), agent: "agy" });
            match r {
                Ok(id) => {
                    st.terms.release(&k.sid);
                    eprintln!("앱 터미널 다시 엶 (Antigravity): {} → {id}", k.folder)
                }
                Err(e) => eprintln!("Antigravity 를 다시 열지 못함 {}: {e}", k.folder),
            }
            continue;
        }
        if st.live.transcript(&k.sid).is_none()
            || st.host.is_hosted(&k.sid)
            || agents.iter().any(|a| a["sessionId"] == k.sid.as_str())
            || st.terms.by_sid(&k.sid).is_some_and(|t| t.alive)
        {
            // 대화 기록이 없거나 이미 다른 곳에서 열린 세션: 다시 열지 않고 기록에서도 뺀다
            st.terms.release(&k.sid);
            continue;
        }
        let mut args = vec!["--resume".to_string(), k.sid.clone()];
        args.extend(k.extra.iter().cloned());
        let r = st.terms.start(TermStart {
            folder: &k.folder,
            program: st.runner.claude_bin(),
            args: &args,
            title: "Claude Code",
            sid: Some(&k.sid),
            cols: 100,
            rows: 30,
            keep: Some(k.clone()),
            agent: "claude",
        });
        match r {
            Ok(id) => {
                st.terms.release(&k.sid);
                eprintln!("앱 터미널 다시 엶: {} → {id}", k.sid)
            }
            Err(e) => eprintln!("앱 터미널을 다시 열지 못함 {}: {e}", k.sid),
        }
    }
    // 일부러 뺀 것을 지우고, 남긴 것(다음에 다시 열 것)을 적는다
    st.terms.save();
}

/// 앱 터미널로 옮길 수 있는 세션인지: 터미널에서 연 것(entrypoint cli)과 뒤에서 도는 것. Claude 앱·VS Code 세션은 그 앱이 붙잡고 있어 뺀다
fn movable(live: &Live, a: &Value) -> bool {
    a["kind"] == "background" || (a["kind"] == "interactive" && a["pid"].as_i64().and_then(|p| live.entrypoint_of(p)).as_deref() == Some("cli"))
}

/// 이 앱에서 닫을 수 있는 세션인지 ([세션 닫기] → /api/stop): 앱 세션, 앱 터미널, 밖의 터미널(cli)·뒤에서 도는 세션.
/// Claude 앱·VS Code 세션은 그 앱이 붙잡고 있어 그 앱에서 닫는다
fn closable(st: &AppState, sid: &str, a: Option<&Value>) -> bool {
    st.host.is_hosted(sid) || term_for(&st.terms, sid, a).is_some() || a.is_some_and(|a| movable(&st.live, a))
}

/// PATH 에서 프로그램 찾기 (앱은 켜질 때 로그인 셸의 PATH 를 받아 둔다)
fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

/// Codex 모델 목록: 고르기 칸에 보이는 것만, 차례대로. [{id, name, desc, efforts, default_effort}].
/// Codex 가 서버에서 받아 둔 목록(`~/.codex/models_cache.json`)이 이 codex 와 같은 버전이 쓴 것이면 그것을(새 모델이 바로 보임),
/// 아니면 codex 에 들어 있는 목록(`codex debug models --bundled`)을 쓴다
fn codex_models() -> Vec<Value> {
    codex_catalog().models
}

/// Codex 의 버전·최신 버전·오래됐나·올리는 명령 (새 세션·프리셋의 모델 칸 안내)
fn codex_version_info() -> Value {
    let c = codex_catalog();
    json!({ "version": c.version, "latest": c.latest, "outdated": c.outdated(), "update": c.update })
}

#[derive(Clone, Default)]
struct CodexCatalog {
    models: Vec<Value>,
    version: Option<String>,
    /// 이 Mac 에서 본 가장 새 Codex 버전: Codex 가 알아 둔 최신(version.json) · Codex 가 스스로 올리는 app-server 데몬 · 모델 캐시를 쓴 Codex
    latest: Option<String>,
    /// 올리는 명령 (Homebrew·npm 으로 깐 것만)
    update: Option<String>,
}

impl CodexCatalog {
    fn outdated(&self) -> bool {
        match (self.version.as_deref(), self.latest.as_deref()) {
            (Some(v), Some(l)) => ver_key(l) > ver_key(v),
            _ => false,
        }
    }
}

/// "0.177.3" → [0, 177, 3] (비교용, 숫자가 아닌 꼬리는 뗌)
fn ver_key(v: &str) -> Vec<u64> {
    v.trim().split('.').map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect()
}

/// codex 실행 파일(링크를 따라간 실제 파일)·Codex 의 모델 캐시·버전 기록·데몬 폴더가 바뀌었는지 볼 열쇠
fn codex_stamp(home: Option<&std::path::Path>) -> Option<Vec<(String, Option<std::time::SystemTime>)>> {
    let bin = std::fs::canonicalize(which("codex")?).ok()?;
    let mtime = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut k = vec![(bin.to_string_lossy().into_owned(), mtime(&bin))];
    if let Some(h) = home {
        for f in ["models_cache.json", "version.json", "packages/app-server-daemon/releases"] {
            let p = h.join(f);
            k.push((f.to_string(), mtime(&p)));
        }
    }
    Some(k)
}

/// 모델 목록·버전을 읽어 두고, 10초에 한 번만 바뀌었는지 본다 (바뀌었으면 다시 읽음: Codex 를 올리면 앱을 다시 켜지 않아도 보임)
fn codex_catalog() -> CodexCatalog {
    type Cache = (std::time::Instant, Option<Vec<(String, Option<std::time::SystemTime>)>>, CodexCatalog);
    static CACHE: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, _, c)) = g.as_ref()
        && at.elapsed() < std::time::Duration::from_secs(10)
    {
        return c.clone();
    }
    let home = fleet_core::codex::codex_home();
    let stamp = codex_stamp(home.as_deref());
    if let Some((at, old, c)) = g.as_mut()
        && *old == stamp
    {
        *at = std::time::Instant::now();
        return c.clone();
    }
    let c = read_codex_catalog(stamp.as_ref().map(|k| k[0].0.as_str()), home.as_deref());
    *g = Some((std::time::Instant::now(), stamp, c.clone()));
    c
}

fn read_codex_catalog(bin: Option<&str>, home: Option<&std::path::Path>) -> CodexCatalog {
    let Some(bin) = bin else { return CodexCatalog::default() };
    let run = |args: &[&str]| std::process::Command::new(bin).args(args).output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
    // "codex-cli 0.177.3"
    let version = run(&["--version"]).and_then(|o| String::from_utf8_lossy(&o).split_whitespace().last().map(String::from)).filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()));
    let read = |f: &str| home.and_then(|h| std::fs::read(h.join(f)).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let cache = read("models_cache.json");
    let cache_ver = cache.as_ref().and_then(|c| c["client_version"].as_str().map(String::from));
    // 같은 버전이 받아 둔 목록이 있으면 그것, 아니면 codex 에 들어 있는 목록
    let raw = match (&cache, &version) {
        (Some(c), Some(v)) if cache_ver.as_deref() == Some(v.as_str()) && c["models"].as_array().is_some_and(|a| !a.is_empty()) => Some(c.clone()),
        _ => run(&["debug", "models", "--bundled"]).and_then(|o| serde_json::from_slice::<Value>(&o).ok()),
    };
    let mut list: Vec<&Value> = raw.as_ref().and_then(|v| v["models"].as_array()).map(|a| a.iter().filter(|m| m["visibility"] == "list").collect()).unwrap_or_default();
    list.sort_by_key(|m| m["priority"].as_i64().unwrap_or(999));
    let models = list
        .into_iter()
        .filter_map(|m| {
            let efforts: Vec<&str> = m["supported_reasoning_levels"].as_array()?.iter().filter_map(|e| e["effort"].as_str()).collect();
            Some(json!({
                "id": m["slug"].as_str()?, "name": m["display_name"].as_str().unwrap_or(m["slug"].as_str()?),
                "desc": m["description"], "efforts": efforts, "default_effort": m["default_reasoning_level"],
            }))
        })
        .collect();
    // 이 Mac 에서 본 가장 새 버전
    let mut seen: Vec<String> = Vec::new();
    seen.extend(read("version.json").and_then(|v| v["latest_version"].as_str().map(String::from)));
    seen.extend(cache_ver);
    if let Some(h) = home
        && let Ok(rd) = std::fs::read_dir(h.join("packages/app-server-daemon/releases"))
    {
        // "0.177.3-aarch64-apple-darwin"
        seen.extend(rd.flatten().filter_map(|e| e.file_name().to_str().and_then(|n| n.split('-').next()).map(String::from)));
    }
    let latest = seen.into_iter().filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit())).max_by_key(|v| ver_key(v));
    let update = if bin.contains("/Caskroom/") || bin.contains("/Cellar/") {
        Some("brew upgrade codex".to_string())
    } else if bin.contains("/node_modules/") {
        Some("npm install -g @openai/codex@latest".to_string())
    } else {
        None
    };
    CodexCatalog { models, version, latest, update }
}

// ── 도우미: 세션에 연결한 다른 에이전트 세션에 부탁하기 (helper.rs) ──

/// 이 세션의 도우미 연결·한 부탁·받은 부탁
async fn helpers_view(State(st): S, axum::extract::Query(q): axum::extract::Query<SidQuery>) -> Json<Value> {
    Json(blocking(move || helper::view(&st, &q.sid)).await)
}

#[derive(Deserialize)]
struct HelperLinkBody {
    /// 있으면 그 연결을 고친다
    #[serde(default)]
    id: Option<String>,
    owner: String,
    role: String,
    #[serde(default)]
    sid: Option<String>,
    #[serde(default)]
    preset: Option<String>,
    /// 꺼져 있을 때 띄울 일하는 방식·관계(run·workspace·once)·그 아래 도우미. 없고 preset 만 주면 그 프리셋의 사본을 담는다
    #[serde(default)]
    spec: Option<fleet_core::preset::Preset>,
    /// 부탁 하나를 길어야 이만큼(분) 기다린다. 없으면 30분
    #[serde(default)]
    wait_min: Option<u32>,
    /// 다른 Mac 의 도우미: 그 Mac 의 기기 id (sid·preset 은 그 Mac 의 것, spec 은 보이기용)
    #[serde(default)]
    peer: Option<String>,
    /// 다른 Mac 의 도우미 이름 ("Mac 이름 · 세션·프리셋 이름")
    #[serde(default)]
    peer_label: Option<String>,
}

async fn helper_link(State(st): S, Json(b): Json<HelperLinkBody>) -> Response {
    reply(
        blocking(move || {
            if let Some(peer) = b.peer.as_deref().filter(|p| !p.trim().is_empty()) {
                let spec = b.spec.map(fleet_core::preset::checked_node).transpose()?;
                return st.helpers.link_peer(&b.owner, &b.role, peer, b.peer_label, b.sid, b.preset, spec, b.wait_min).map(|id| json!({ "id": id }));
            }
            let preset = b.preset.filter(|p| !p.trim().is_empty());
            let spec = match b.spec {
                Some(s) => Some(fleet_core::preset::checked_node(s)?),
                None => preset.as_deref().and_then(|id| st.presets.list().into_iter().find(|p| p.id == id)),
            };
            match b.id.as_deref().filter(|i| !i.is_empty()) {
                Some(id) => st.helpers.edit(id, &b.owner, &b.role, b.sid, preset, spec, b.wait_min),
                None => st.helpers.link(&b.owner, &b.role, b.sid, preset, spec, b.wait_min),
            }
            .map(|id| json!({ "id": id }))
        })
        .await,
    )
}

async fn helper_unlink(State(st): S, Json(b): Json<FileId>) -> Response {
    reply(blocking(move || st.helpers.unlink(&b.id).map(|_| json!({ "ok": true }))).await)
}

#[derive(Deserialize)]
struct HelperAskBody {
    /// 부탁하는 세션
    owner: String,
    #[serde(default)]
    role: Option<String>,
    message: String,
    /// 새로 시작: 앱이 띄운 도우미면 이어 온 대화를 닫고 새로 띄워서 보낸다
    #[serde(default)]
    fresh: bool,
    /// 붙일 파일 (이 Mac 의 경로)
    #[serde(default)]
    files: Vec<String>,
}

/// 부탁 받기 → {id}. 도우미에게 보내고 답을 모으는 일은 1초마다 도는 helper::tick 이 한다
async fn helper_ask(State(st): S, Json(b): Json<HelperAskBody>) -> Response {
    reply(
        blocking(move || {
            let title = session_title(&st, &b.owner);
            let title = if title.is_empty() { b.owner.chars().take(8).collect() } else { fleet_core::records::cut(&title, 40) };
            let r = st.helpers.ask(&b.owner, &title, b.role.as_deref(), &b.message, b.fresh, &b.files, None).map(|id| json!({ "id": id }));
            st.helper_wake.notify_one();
            r
        })
        .await,
    )
}

#[derive(Deserialize)]
struct HelperReqQuery {
    id: u64,
    /// 부탁한 세션 (주면 그 세션의 부탁만 돌려준다)
    #[serde(default)]
    sid: Option<String>,
    /// 끝날 때까지 길어야 이만큼 기다렸다가 답한다 (초, 많아야 600)
    #[serde(default)]
    wait: Option<u64>,
}

/// 부탁 하나의 상태. wait 를 주면 끝나거나 그 시간이 될 때까지 기다렸다가 답한다
async fn helper_request(State(st): S, axum::extract::Query(q): axum::extract::Query<HelperReqQuery>) -> Response {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(q.wait.unwrap_or(0).min(600));
    loop {
        match st.helpers.get(q.id).filter(|a| q.sid.as_deref().is_none_or(|s| s.is_empty() || a.owner == s)) {
            None => return err(StatusCode::NOT_FOUND, "그런 부탁이 없어요 (끝난 지 하루 지난 부탁은 지워져요)"),
            Some(a) if !a.active() || std::time::Instant::now() >= end => return Json(json!(a)).into_response(),
            _ => {
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
                    _ = st.ask_done.notified() => {}
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct HelperAskId {
    id: u64,
}

async fn helper_cancel(State(st): S, Json(b): Json<HelperAskId>) -> Response {
    reply(blocking(move || st.helpers.cancel(&st, b.id).map(|_| json!({ "ok": true }))).await)
}

#[derive(Deserialize)]
struct HelperImgQuery {
    id: u64,
    i: usize,
}

// ── 다른 Mac 에 도우미 빌려주기 (lend.rs) ──

/// 빌려줄 수 있는 프리셋·열린 세션 (꺼져 있으면 {on: false})
async fn lend_offer(State(st): S) -> Json<Value> {
    Json(blocking(move || lend::offer(&st)).await)
}

/// 다른 Mac 의 부탁 받기 → {id}
async fn lend_ask(State(st): S, Json(b): Json<lend::LendAsk>) -> Response {
    reply(blocking(move || lend::ask(&st, b)).await)
}

/// 다른 Mac 이 보낸 부탁 하나의 진행·답
async fn lend_status(State(st): S, axum::extract::Query(q): axum::extract::Query<HelperAskId>) -> Response {
    match blocking(move || lend::status(&st, q.id)).await {
        Some(v) => Json(v).into_response(),
        None => err(StatusCode::NOT_FOUND, "그런 부탁이 없어요 (끝난 지 하루 지난 부탁은 지워져요)"),
    }
}

/// 다른 Mac 이 보낸 부탁 멈추기 (그 Mac 에서 취소했을 때)
async fn lend_cancel(State(st): S, Json(b): Json<HelperAskId>) -> Response {
    reply(
        blocking(move || {
            if !st.helpers.lent_asks().iter().any(|(a, _)| a.id == b.id) {
                return Err("그런 부탁이 없어요".to_string());
            }
            st.helpers.cancel(&st, b.id).map(|_| json!({ "ok": true }))
        })
        .await,
    )
}

/// 빌려주기 설정과 받은 부탁 기록
async fn lend_settings(State(st): S) -> Json<Value> {
    Json(blocking(move || lend::settings(&st)).await)
}

/// 빌려주기 켜기·끄기·폴더 (이 Mac 에서만: 원격용 값으로는 host_only 가 막는다)
async fn lend_settings_set(State(st): S, Json(b): Json<lend::LendCfg>) -> Response {
    reply(
        blocking(move || {
            let mut cfg = b;
            cfg.folder = cfg.folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
            lend::save(&st.data_dir, &cfg)?;
            Ok(lend::settings(&st))
        })
        .await,
    )
}

#[derive(Deserialize)]
struct LendFileQuery {
    token: String,
    name: String,
}

/// 다른 Mac 이 부탁에 붙여 보낸 파일 하나 받기 → {path}
async fn lend_file(State(st): S, axum::extract::Query(q): axum::extract::Query<LendFileQuery>, body: axum::body::Bytes) -> Response {
    reply(blocking(move || lend::save_inbox(&st, &q.token, &q.name, &body)).await)
}

/// 이 Mac 이 빌려준 부탁에서 도우미가 내보내기 폴더에 둔 파일 (그 목록의 i 번째만)
async fn helper_file(State(st): S, axum::extract::Query(q): axum::extract::Query<HelperImgQuery>) -> Response {
    let Some(path) = st.helpers.get(q.id).and_then(|a| lend::outbox_files(&a).get(q.i).cloned()) else {
        return err(StatusCode::NOT_FOUND, "찾는 파일이 없어요");
    };
    match blocking(move || std::fs::read(&path)).await {
        Ok(b) => ([(header::CONTENT_TYPE, "application/octet-stream")], b).into_response(),
        Err(_) => err(StatusCode::NOT_FOUND, "파일을 읽지 못했어요"),
    }
}

/// 도우미가 만든 그림 (그 부탁에 적힌 파일만)
async fn helper_image(State(st): S, axum::extract::Query(q): axum::extract::Query<HelperImgQuery>) -> Response {
    let Some(path) = st.helpers.get(q.id).and_then(|a| a.images.get(q.i).cloned()) else {
        return err(StatusCode::NOT_FOUND, "그림이 없어요");
    };
    let ext = std::path::Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let ct = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return err(StatusCode::UNSUPPORTED_MEDIA_TYPE, "그림 파일이 아니에요"),
    };
    match blocking(move || std::fs::read(&path)).await {
        Ok(b) if b.len() <= 30 * 1024 * 1024 => ([(header::CONTENT_TYPE, ct)], b).into_response(),
        Ok(_) => err(StatusCode::PAYLOAD_TOO_LARGE, "그림이 너무 커요"),
        Err(_) => err(StatusCode::NOT_FOUND, "그림 파일을 읽지 못했어요"),
    }
}

/// 세션 프리셋 목록
async fn presets_list(State(st): S) -> Json<Value> {
    Json(json!(st.presets.list()))
}

#[derive(Deserialize)]
struct PresetBody {
    preset: fleet_core::preset::Preset,
}

/// 프리셋 저장 (id 가 없으면 새로) → {id}
async fn preset_save(State(st): S, Json(b): Json<PresetBody>) -> Response {
    reply(blocking(move || st.presets.save(b.preset).map(|id| json!({ "id": id }))).await)
}

#[derive(Deserialize)]
struct FromSessionBody {
    sid: String,
    name: String,
}

/// 구성 저장: 세션과 그 도우미들(그 아래 도우미까지)을 프리셋(저장해 둔 구성)으로 → {id}
async fn preset_from_session(State(st): S, Json(b): Json<FromSessionBody>) -> Response {
    reply(
        blocking(move || {
            if !fleet_core::records::valid_sid(&b.sid) {
                return Err("세션 id 가 올바르지 않아요".to_string());
            }
            let p = helper::structure_of(&st, &b.sid, b.name.trim(), 1, &mut vec![b.sid.clone()]);
            st.presets.save(p).map(|id| json!({ "id": id }))
        })
        .await,
    )
}

#[derive(Deserialize)]
struct PresetDeleteBody {
    id: String,
    /// 다른 구성의 줄이 이 프리셋을 따르면, 그 줄을 지금 값의 사본으로 바꾸고 지운다 (없으면 어느 구성인지 알리고 지우지 않음)
    #[serde(default)]
    detach: bool,
}

async fn preset_delete(State(st): S, Json(b): Json<PresetDeleteBody>) -> Response {
    reply(blocking(move || st.presets.delete(&b.id, b.detach).map(|_| json!({ "ok": true }))).await)
}

/// 새 세션 창에서 고를 에이전트와 그 에이전트의 모델·effort: Claude Code 는 늘, Codex 는 깔려 있을 때
async fn agents_list(State(st): S) -> Json<Value> {
    let claude = st.runner.claude_bin().to_string();
    let codex_ok = which("codex").is_some();
    let (codex_models, codex_info) = if codex_ok { blocking(|| (codex_models(), codex_version_info())).await } else { (Vec::new(), json!({})) };
    let agy = which("agy");
    let agy_models = match agy.clone() {
        Some(p) => blocking(move || fleet_core::agy::models(&p)).await,
        None => Vec::new(),
    };
    Json(json!([
        {
            "id": "claude", "name": "Claude Code", "ok": true, "path": claude,
            "models": [
                { "id": "opus", "name": "Opus" }, { "id": "sonnet", "name": "Sonnet" },
                { "id": "haiku", "name": "Haiku" }, { "id": "fable", "name": "Fable" },
            ],
            "efforts": fleet_core::talk::EFFORTS,
        },
        {
            "id": "codex", "name": "Codex", "ok": codex_ok, "path": which("codex"), "install": "brew install codex",
            "models": codex_models, "version": codex_info["version"], "latest": codex_info["latest"], "outdated": codex_info["outdated"], "update": codex_info["update"],
            "efforts": ["low", "medium", "high", "xhigh", "max"],
        },
        {
            "id": "agy", "name": "Antigravity", "ok": agy.is_some(), "path": agy,
            "install": "curl -fsSL https://antigravity.google/cli/install.sh | bash",
            // 모델 이름에 생각 깊이가 들어 있어(High·Low …) effort 는 따로 고르지 않는다
            "models": agy_models,
            "efforts": [],
            "modes": fleet_core::preset::AGY_MODES,
        },
    ]))
}

/// Codex 모델·effort → codex 인자 (`-m 모델`, `-c model_reasoning_effort="…"`). 모델이 목록에 있으면 그 모델이 받는 effort 만
fn codex_args(model: Option<&str>, effort: Option<&str>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let effort = effort.map(str::trim).filter(|e| !e.is_empty());
    if let Some(m) = model {
        if m.len() > 80 || !m.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c)) {
            return Err(format!("모델 이름 \"{m}\" 은 쓸 수 없어요"));
        }
        out.extend(["-m".to_string(), m.to_string()]);
    }
    if let Some(e) = effort {
        let known = codex_models();
        let allowed: Vec<String> = match model.and_then(|m| known.iter().find(|x| x["id"] == m)) {
            Some(x) => x["efforts"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default(),
            None => ["minimal", "low", "medium", "high", "xhigh", "max", "ultra"].iter().map(|s| s.to_string()).collect(),
        };
        if !allowed.iter().any(|a| a == e) {
            return Err(format!("effort \"{e}\" 은 이 모델에 없어요 ({})", allowed.join(", ")));
        }
        out.extend(["-c".to_string(), format!("model_reasoning_effort=\"{e}\"")]);
    }
    Ok(out)
}

/// 앱 안 터미널에서 도는 세션의 표시 이름 (Ghostty, iTerm2 자리에)
const TERM_APP: &str = "앱 터미널";

#[cfg(test)]
mod term_owner_tests {
    #[test]
    fn tells_auto_replies_from_keys() {
        for d in ["\x1b[12;40R", "\x1b[?62;22c", "\x1b[>1;10;0c", "\x1b[0n", "\x1b[?2026;2$y", "\x1b[8;45;153t", "\x1b[?0u", "\x1b[I", "\x1b[O",
                  "\x1b[<35;10;5M", "\x1b[<0;10;5m", "\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\", "\x1b]10;rgb:ffff/ffff/ffff\x07", "\x1bP>|ghostty 1.3\x1b\\",
                  "\x1b[I\x1b[12;40R"] {
            assert!(super::auto_reply(d.as_bytes()), "{d:?}");
        }
        assert!(super::auto_reply(b"\x1b[M #!"));
        for d in ["a", "한", "\r", "\x1b", "\x1b[A", "\x1b[15~", "\x1b[13u", "\x1b[97;5u", "\x1b[Z", "\x1b[I a", "\x1b[200~hi\x1b[201~", "", "\x1b]11;rgb", "\x1b[<0;1"] {
            assert!(!super::auto_reply(d.as_bytes()), "{d:?}");
        }
    }
}

#[cfg(test)]
mod codex_tests {
    #[test]
    fn compares_codex_versions() {
        assert!(super::ver_key("0.177.3") > super::ver_key("0.175.0"));
        assert!(super::ver_key("0.177.10") > super::ver_key("0.177.9"));
        assert!(super::ver_key("1.0.0-beta") > super::ver_key("0.999.0"));
        let c = super::CodexCatalog { version: Some("0.175.0".into()), latest: Some("0.177.3".into()), ..Default::default() };
        assert!(c.outdated());
        let c = super::CodexCatalog { version: Some("0.177.3".into()), latest: Some("0.177.3".into()), ..Default::default() };
        assert!(!c.outdated());
        assert!(!super::CodexCatalog::default().outdated());
    }

    #[test]
    fn makes_codex_model_and_effort_args() {
        assert!(super::codex_args(None, None).unwrap().is_empty());
        assert_eq!(super::codex_args(Some("some-model"), None).unwrap(), ["-m", "some-model"]);
        assert_eq!(super::codex_args(Some("not-in-catalog"), Some("high")).unwrap(), ["-m", "not-in-catalog", "-c", "model_reasoning_effort=\"high\""]);
        assert!(super::codex_args(Some("bad model"), None).is_err());
        assert!(super::codex_args(None, Some("turbo")).unwrap_err().contains("없어요"));
    }
}

#[cfg(test)]
mod outterm_tests {
    #[test]
    fn quotes_shell_words_and_writes_command_file() {
        assert_eq!(super::sh_word("a b"), "'a b'");
        assert_eq!(super::sh_word("it's"), "'it'\\''s'");
        // 시험용 open 으로: 창을 띄우지 않고 .command 파일만 만든다
        let dir = std::env::temp_dir().join(format!("hf-outterm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: 이 시험만 쓰는 환경 변수 (다른 시험은 HUDSON_FLEET_OPEN 을 읽지 않는다)
        unsafe { std::env::set_var("HUDSON_FLEET_OPEN", "/usr/bin/true") };
        let cmd = vec!["/bin/claude".to_string(), "--resume".to_string(), "s-1".to_string()];
        let name = super::open_in_terminal("default", "/tmp/my 'dir'", &cmd, &dir, "s-1").unwrap();
        assert_eq!(name, "기본 터미널");
        let body = std::fs::read_to_string(dir.join("open/s-1.command")).unwrap();
        assert!(body.starts_with("#!/bin/zsh -l\n"));
        assert!(body.contains("cd -- '/tmp/my '\\''dir'\\''' || exit 1"), "{body}");
        assert!(body.contains("exec '/bin/claude' '--resume' 's-1'"), "{body}");
        assert!(body.contains("\nunset CLAUDECODE CLAUDE_PID ") && body.contains(" CLAUDE_CODE_CHILD_SESSION "), "{body}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod menu_tests {
    #[test]
    fn sees_a_menu_at_the_bottom_of_the_screen() {
        assert!(super::menu_on_screen("Which fruit?\n❯ 1. Apple\n  2. Pear\n\nEnter to select · ↑/↓ to navigate · Esc to cancel\n"));
        assert!(!super::menu_on_screen("⏺ (press Esc to cancel in menus)\n\n\n1\n2\n3\n4\n5\n6\n❯ Try \"fix lint\"\n⏵⏵ auto mode on (shift+tab to cycle)"));
        assert!(!super::menu_on_screen("❯ \n⏵⏵ auto mode on (shift+tab to cycle)"));
        // Codex 허락 메뉴와 폴더 믿기
        assert!(super::menu_on_screen("  $ mkdir /x\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n"));
        assert!(super::menu_on_screen("› 1. Trust and continue\n  2. Back\n\n  enter continue · esc back\n"));
        assert!(!super::menu_on_screen("› Ask Codex to do anything\n  GPT-6-Luna low · ~/w\n  ← for agents · ? for shortcuts\n"));
    }

    #[test]
    fn sees_codex_working_line() {
        assert!(super::busy_on_screen("› hi\n\n• Working (3s • esc to interrupt)\n\n› Ask Codex to do anything\n  ? for shortcuts\n"));
        assert!(!super::busy_on_screen("• pong\n  Worked for 1s\n› Ask Codex to do anything\n"));
    }
}

#[derive(Deserialize)]
struct ActivityQuery {
    sid: String,
    /// 줄 수 (기본 40, 많아야 300)
    max: Option<usize>,
}

/// 세션 하나의 최근 활동과 지금 상태 {sid, title, live, status, group, app, bg_id, kind, cwd, events}
/// 세션의 바뀐 내용: 작업 공간이면 복사본에서 바꾼 것(만들 때 모습과 비교), 아니면 그 폴더의 마지막 커밋과 지금의 차이
async fn session_diff(State(st): S, axum::extract::Query(q): axum::extract::Query<ActivityQuery>) -> Json<Value> {
    Json(
        blocking(move || {
            if let Some(w) = st.workspaces.get(&q.sid) {
                let mut v = fleet_core::worktree::changes(&w.copy, 600_000);
                v["workspace"] = json!({ "origin": w.origin, "dir": w.copy.dir });
                return v;
            }
            let folder = st
                .terms
                .by_sid(&q.sid)
                .map(|t| t.folder)
                .or_else(|| st.live.cwd_of(&q.sid))
                .filter(|f| !f.is_empty());
            match folder {
                Some(f) => fleet_core::worktree::folder_changes(std::path::Path::new(&f), 600_000),
                None => json!({ "git": false, "error": "이 세션의 폴더를 모르겠어요" }),
            }
        })
        .await,
    )
}

#[derive(Deserialize)]
struct WorkspaceOp {
    sid: String,
    /// merge(원래 폴더에 넣기) · keep(브랜치로 남기기) · discard(터미널을 닫고 복사본 지우기)
    action: String,
}

/// 작업 공간 끝내기: 원래 폴더에 넣기 · 브랜치로 남기기 · 버리기
async fn session_workspace(State(st): S, Json(b): Json<WorkspaceOp>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            match b.action.as_str() {
                "merge" => st.workspaces.merge(&b.sid).map(|files| json!({ "files": files })),
                "keep" => {
                    let title = session_title(&st, &b.sid);
                    st.workspaces.keep(&b.sid, &format!("hudson-fleet 세션: {}", if title.is_empty() { b.sid.clone() } else { title })).map(|branch| json!({ "branch": branch }))
                }
                "discard" => {
                    if let Some(t) = st.terms.by_sid(&b.sid).filter(|t| t.alive) {
                        let _ = st.terms.close(&t.id);
                    }
                    // 정식 통로로 도는 앱 세션(작업 공간 도우미)도 닫는다
                    if let Some(ch) = helper::chan_of(&st, &b.sid) {
                        ch.stop(&st, &b.sid);
                    }
                    st.workspaces.discard(&b.sid);
                    Ok(json!({ "ok": true }))
                }
                _ => Err("merge · keep · discard 중 하나예요".into()),
            }
        })
        .await,
    )
}

async fn session_activity(State(st): S, axum::extract::Query(q): axum::extract::Query<ActivityQuery>) -> Json<Value> {
    // 도우미: 이 세션의 연결·한 부탁·받은 부탁
    let (hst, hsid) = (st.clone(), q.sid.clone());
    let helpers = blocking(move || helper::view(&hst, &hsid)).await;
    let ws = st.workspaces.get(&q.sid);
    let mut v = session_activity_inner(st, q).await;
    v["helpers"] = helpers;
    if let Some(w) = ws {
        v["workspace"] = json!({ "origin": w.origin, "dir": w.copy.dir, "created": w.created });
        // 닫혀 기록이 없는 worktree 세션(정식 통로로 돌다 닫힌 Codex·Antigravity 도우미 등): 폴더·에이전트·이름은 복사본 기록으로
        if v["live"] != true && v["kind"].is_null() {
            if v["cwd"].is_null() {
                v["cwd"] = json!(w.copy.dir);
            }
            if let Some(ag) = &w.agent {
                v["agent"] = json!(ag);
            }
            if v["title"].as_str().is_none_or(str::is_empty)
                && let Some(t) = &w.title
            {
                v["title"] = json!(t);
            }
        }
    }
    Json(v)
}

async fn session_activity_inner(st: Arc<AppState>, q: ActivityQuery) -> Value {
    {
        blocking(move || {
            let agent = live_agents(&st.live).into_iter().find(|s| s["sessionId"] == q.sid.as_str());
            let m = st.live.model_of(&q.sid).unwrap_or_default();
            // Antigravity 앱 세션: 통로가 알려 준 상태 + 통로로 받은 대화
            if let Some(h) = st.acp_host.state(&q.sid) {
                let (status, group) = if !h.asks.is_empty() { ("waiting", "wait") } else if h.busy { ("busy", "work") } else { ("idle", "idle") };
                return json!({
                    "sid": q.sid, "live": true, "status": status, "group": group, "agent": "agy",
                    "bg_id": null, "app": null, "kind": "app", "cwd": h.folder, "folder": h.folder,
                    "title": host_title(&st, &q.sid, &h, "Antigravity"),
                    "model": h.model, "model_name": h.model.as_deref().map(agy_model_name), "effort": null,
                    "thread": st.acp_host.thread(&q.sid), "host": h, "events": st.acp_host.events(&q.sid, q.max.unwrap_or(40).clamp(1, 300)),
                });
            }
            // Codex 앱 세션: 통로가 알려 준 상태 + Codex 대화
            if let Some(h) = st.codex_host.state(&q.sid) {
                let (status, group) = if !h.asks.is_empty() { ("waiting", "wait") } else if h.busy { ("busy", "work") } else { ("idle", "idle") };
                let thread = st.codex_host.thread(&q.sid);
                let (info, mut events) = match (which("codex"), &thread) {
                    (Some(p), Some(th)) => (st.codex.info(&p, th), st.codex.events(&p, th, q.max.unwrap_or(40).clamp(1, 300)).map(|(e, _)| e).unwrap_or_default()),
                    _ => (None, Vec::new()),
                };
                // 기록을 다른 통로로 읽으면 아직 도는 차례도 "멈춤"으로 보인다: 일하는 중·묻는 중이면 그 줄은 뺀다
                if group != "idle" && events.last().is_some_and(|e| e.kind == "fleet" && e.text == "멈춤") {
                    events.pop();
                }
                let info = info.unwrap_or(Value::Null);
                let model_name = info["model"].as_str().and_then(|m| codex_models().into_iter().find(|x| x["id"] == m)).map(|x| x["name"].clone());
                return json!({
                    "sid": q.sid, "live": true, "status": status, "group": group, "agent": "codex",
                    "bg_id": null, "app": null, "kind": "app", "cwd": h.folder, "folder": h.folder,
                    "title": host_title(&st, &q.sid, &h, "Codex"),
                    "model": h.model.clone().map(Value::from).unwrap_or(info["model"].clone()), "model_name": model_name, "effort": info["reasoningEffort"],
                    "thread": thread, "host": h, "events": events,
                });
            }
            // 앱 세션: 이 앱이 붙잡고 있는 상태가 가장 정확하다 (목록에 아직 안 나타났어도)
            if let Some(h) = st.host.state(&q.sid).filter(|h| h.alive) {
                let (status, group) = if !h.asks.is_empty() { ("waiting", "wait") } else if h.busy { ("busy", "work") } else { ("idle", "idle") };
                return json!({
                    "sid": q.sid, "live": true, "status": status,
                    "group": group, "bg_id": null, "app": null, "kind": "app",
                    "cwd": h.folder, "folder": h.folder,
                    "title": claude_host_title(&st, &q.sid, &h),
                    "model": h.model.clone().map(Value::from).unwrap_or(m["model"].clone()),
                    "effort": m["effort"],
                    "host": h,
                    "events": st.live.activity(&q.sid, q.max.unwrap_or(40).clamp(1, 300)),
                });
            }
            let ended = st.host.state(&q.sid).and_then(|h| h.error);
            let term = term_for(&st.terms, &q.sid, agent.as_ref());
            if let Some(t) = term.as_ref().filter(|t| t.agent == "codex") {
                return codex_activity(&st, t, &q.sid, q.max.unwrap_or(40).clamp(1, 300));
            }
            if let Some(t) = term.as_ref().filter(|t| t.agent == "agy") {
                return agy_activity(&st, t, &q.sid);
            }
            // 셸 터미널: 대화 기록 없이 터미널만 (셸 안에서 실행한 Claude 는 아래에서 Claude 대화와 그 터미널로)
            if let Some(t) = term.as_ref().filter(|t| t.agent == "shell" && t.sid.as_deref() == Some(q.sid.as_str())) {
                return json!({
                    "sid": q.sid, "live": true, "status": "idle", "group": "idle", "term": t.id, "agent": "shell",
                    "bg_id": null, "app": TERM_APP, "kind": "interactive", "cwd": t.folder, "folder": t.folder,
                    "title": shell_title(&st, &q.sid, t), "model": null, "effort": null, "events": [],
                });
            }
            let status = agent
                .as_ref()
                .and_then(|s| s["status"].as_str().filter(|x| !x.is_empty()).or_else(|| s["state"].as_str()))
                .unwrap_or("")
                .to_string();
            let live = agent.is_some() || term.is_some();
            let mut group = if live { fleet_core::live::group(&status) } else { "closed" };
            // 앱 터미널에 고르기 메뉴(허락·보기 질문)가 떠 있으면 입력 대기
            if group == "idle" && term.as_ref().is_some_and(|t| menu_on_screen(&st.terms.screen_text(&t.id))) {
                group = "wait";
            }
            json!({
                "sid": q.sid,
                "live": live,
                "status": status,
                "group": group,
                // 앱 안 터미널에서 도는 세션이면 그 터미널 id (화면이 터미널을 붙인다)
                "term": term.as_ref().map(|t| t.id.clone()),
                // claude · codex (테두리 색). 셸 터미널 안의 Claude 는 claude
                "agent": term.as_ref().map(|t| if t.agent == "shell" { "claude".to_string() } else { t.agent.clone() }).unwrap_or_else(|| "claude".into()),
                "bg_id": agent.as_ref().filter(|s| s["kind"] == "background").and_then(|s| s["id"].as_str()),
                // 이 세션이 돌고 있는 앱 (Ghostty, iTerm2 등). "Ghostty에 열린 세션" 처럼 보여 준다
                "app": if term.is_some() { Some(TERM_APP.to_string()) } else { agent.as_ref().and_then(|s| s["pid"].as_i64()).and_then(|pid| st.live.host_app(pid)) },
                "kind": agent.as_ref().and_then(|s| s["kind"].as_str()).or(term.as_ref().map(|_| "interactive")),
                "cwd": agent.as_ref().and_then(|s| s["cwd"].as_str()).or(term.as_ref().map(|t| t.folder.as_str())),
                "title": st.db.my_title(&q.sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(&q.sid)),
                "folder": st.live.cwd_of(&q.sid),
                // 마지막 답의 모델·effort (claude-opus-5-5, xhigh 같은)
                "model": m["model"],
                "effort": m["effort"],
                // 앱 세션이 오류로 끝났으면 그 까닭
                "host_error": ended,
                "events": st.live.activity(&q.sid, q.max.unwrap_or(40).clamp(1, 300)),
            })
        })
        .await
    }
}

/// Sessions 탭의 세션 목록: 열린 세션 먼저, 그 아래 대화 기록이 남은 최근 세션 [{sid, title, name, cwd, live, group, kind, app, last}]
async fn sessions_list(State(st): S) -> Json<Value> {
    Json(
        blocking(move || {
            let mut out = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for (agent, name, list) in [("codex", "Codex", st.codex_host.list()), ("agy", "Antigravity", st.acp_host.list())] {
                for h in list {
                    seen.insert(h.sid.clone());
                    out.push(json!({
                        "sid": h.sid, "title": host_title(&st, &h.sid, &h, name), "name": null, "cwd": h.folder,
                        "live": true, "group": if !h.asks.is_empty() { "wait" } else if h.busy { "work" } else { "idle" },
                        "kind": "app", "agent": agent, "app": null, "last": null, "closable": true, "model": h.model, "effort": null,
                    }));
                }
            }
            for h in st.host.list() {
                seen.insert(h.sid.clone());
                let title = claude_host_title(&st, &h.sid, &h);
                let m = st.live.model_of(&h.sid).unwrap_or(Value::Null);
                out.push(json!({
                    "sid": h.sid, "title": title, "name": null, "cwd": h.folder,
                    "live": true, "group": if !h.asks.is_empty() { "wait" } else if h.busy { "work" } else { "idle" },
                    "kind": "app", "agent": "claude", "app": null, "last": null, "closable": true,
                    "model": h.model.clone().map(Value::from).unwrap_or(m["model"].clone()), "effort": m["effort"],
                }));
            }
            let agents = live_agents(&st.live);
            // 앱 안 터미널에서 도는 세션 (Claude Code 가 아직 세션 목록에 올리기 전이어도)
            for t in st.terms.list().into_iter().filter(|t| t.alive) {
                let direct = agents.iter().find(|a| a["pid"].as_i64() == Some(i64::from(t.pid)));
                // 셸 터미널 안에서 사람이 실행한 Claude: 셸 줄 대신 그 Claude 를 이 터미널 세션으로 (둘로 보이지 않게)
                let nested = if t.agent == "shell" && direct.is_none() {
                    agents.iter().find(|a| a["pid"].as_i64().and_then(|p| shell_term_of(&st.terms, p)).is_some_and(|x| x.id == t.id))
                } else {
                    None
                };
                let a = direct.or(nested);
                let Some(sid) = a.and_then(|a| a["sessionId"].as_str()).map(String::from).or(t.sid.clone()) else { continue };
                // /clear 등으로 터미널 안의 세션이 바뀌었으면 따라간다 (다시 켤 때도 바뀐 세션을 연다). 셸 안의 Claude 는 셸의 세션을 그대로 둔다
                if nested.is_none() && t.sid.as_deref() != Some(sid.as_str()) {
                    st.terms.set_sid(&t.id, &sid);
                }
                if nested.is_some()
                    && let Some(own) = &t.sid
                {
                    seen.insert(own.clone());
                }
                let shell_row = t.agent == "shell" && nested.is_none();
                if !seen.insert(sid.clone()) {
                    continue;
                }
                let status = a.and_then(|a| a["status"].as_str().filter(|x| !x.is_empty()).or_else(|| a["state"].as_str())).unwrap_or("").to_string();
                let title = if shell_row {
                    shell_title(&st, &sid, &t)
                } else if t.agent == "codex" {
                    codex_title(&st, &sid, &t)
                } else if t.agent == "agy" {
                    agy_title(&st, &sid, &t)
                } else {
                    let title = st.db.my_title(&sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(&sid));
                    if title.is_empty() { a.and_then(|a| a["name"].as_str()).filter(|n| !n.is_empty()).unwrap_or("새 터미널 세션").to_string() } else { title }
                };
                // 셸은 일하는 중·묻는 중을 알 수 없어 늘 쉬는 중으로
                let group = if shell_row { "idle" } else { screen_group(&st, &t, fleet_core::live::group(&status)) };
                // 어떤 모델인지 (칸 위 띠에 보인다): Claude Code 는 대화 기록의 마지막 답, Codex 는 그 대화의 설정
                let (model, model_name, effort) = if shell_row {
                    (Value::Null, Value::Null, Value::Null)
                } else if t.agent == "codex" {
                    let info = t.thread.as_deref().and_then(|th| st.codex.cached(th)).unwrap_or(Value::Null);
                    let name = info["model"].as_str().and_then(|m| codex_models().into_iter().find(|x| x["id"] == m)).map(|x| x["name"].clone());
                    (info["model"].clone(), name.unwrap_or(Value::Null), info["reasoningEffort"].clone())
                } else if t.agent == "agy" {
                    let m = agy_model_of(&st, &t);
                    (json!(m), m.as_deref().map(agy_model_name).unwrap_or(Value::Null), Value::Null)
                } else {
                    let m = st.live.model_of(&sid).unwrap_or(Value::Null);
                    (m["model"].clone(), Value::Null, m["effort"].clone())
                };
                out.push(json!({
                    "sid": sid, "title": title, "name": a.map(|a| a["name"].clone()), "cwd": t.folder, "live": true,
                    "group": group, "kind": "interactive", "app": TERM_APP, "term": t.id, "last": null, "closable": true, "agent": if nested.is_some() { "claude".to_string() } else { t.agent.clone() },
                    "model": model, "model_name": model_name, "effort": effort,
                }));
            }
            for a in agents.into_iter().filter(|s| s["kind"] != "auto") {
                let sid = a["sessionId"].as_str().unwrap_or("").to_string();
                if sid.is_empty() || !seen.insert(sid.clone()) {
                    continue;
                }
                let status = a["status"].as_str().filter(|x| !x.is_empty()).or_else(|| a["state"].as_str()).unwrap_or("").to_string();
                let mut title = st.db.my_title(&sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(&sid));
                if title.is_empty() {
                    title = a["name"].as_str().unwrap_or("").to_string();
                }
                let m = st.live.model_of(&sid).unwrap_or(Value::Null);
                out.push(json!({
                    "sid": sid, "title": title, "name": a["name"], "cwd": a["cwd"], "live": true,
                    "model": m["model"], "effort": m["effort"],
                    "group": fleet_core::live::group(&status), "kind": a["kind"],
                    "app": a["pid"].as_i64().and_then(|p| st.live.host_app(p)), "last": null,
                    // 앱 터미널로 옮길 수 있는지 (터미널에서 연 세션, 뒤에서 도는 세션)
                    "movable": movable(&st.live, &a),
                    // 이 앱에서 닫을 수 있는지 (옮길 수 있는 세션과 같다: Claude 앱·VS Code 세션은 그 앱에서 닫는다)
                    "closable": movable(&st.live, &a),
                }));
            }
            for r in st.db.recent_sessions(80) {
                let sid = r["sid"].as_str().unwrap_or("").to_string();
                if seen.contains(&sid) || st.live.transcript(&sid).is_none() {
                    continue;
                }
                out.push(json!({
                    "sid": sid, "title": r["title"], "name": r["name"], "cwd": r["cwd"], "live": false,
                    "group": "closed", "kind": r["kind"], "app": null, "last": r["last"],
                }));
                if out.len() >= 80 {
                    break;
                }
            }
            // 닫힌 worktree 도우미 (정식 통로로 돌다 닫힌 Codex·Antigravity 도우미 등): 복사본이 남아 있으면 넣기·남기기·버리기 하도록 목록에 둔다.
            // 이름을 적어 둔 것(도우미로 띄운 것)만: 예전 기록까지 갑자기 목록에 쏟아지지 않게
            for w in st.workspaces.all() {
                if w.title.is_none() || out.iter().any(|x| x["sid"] == w.sid.as_str()) {
                    continue;
                }
                out.push(json!({
                    "sid": w.sid, "title": w.title, "cwd": w.copy.dir, "live": false,
                    "group": "closed", "kind": "app", "app": null, "last": null, "agent": w.agent,
                }));
            }
            // 도우미: 도우미 세션에는 부탁하는 세션과 역할, 부탁하는 세션에는 도우미 수 (목록에서 묶어 보인다)
            let links = st.helpers.links();
            for x in out.iter_mut() {
                let sid = x["sid"].as_str().unwrap_or("").to_string();
                if let Some(w) = st.workspaces.get(&sid) {
                    x["workspace"] = json!({ "origin": w.origin });
                    // 닫힌 도우미는 연결에서 빠져 이름을 모른다: 복사본 기록의 이름으로
                    if x["live"] != true
                        && let Some(t) = &w.title
                    {
                        x["title"] = json!(t);
                    }
                    if x["agent"].is_null()
                        && let Some(ag) = &w.agent
                    {
                        x["agent"] = json!(ag);
                    }
                }
                // 지금 도는 서브에이전트 (열린 Claude Code 세션만)
                if x["live"] == true && x["agent"] != "codex" && x["agent"] != "agy" && x["agent"] != "shell" {
                    let subs = st.live.running_subagents(&sid);
                    if !subs.is_empty() {
                        x["subagents"] = json!(subs);
                    }
                }
                if let Some(l) = links.iter().find(|l| l.sid.as_deref() == Some(sid.as_str())) {
                    x["helper_of"] = json!({ "sid": l.owner, "role": l.role, "auto": l.auto, "level": l.level + 1 });
                }
                let n = links.iter().filter(|l| l.owner == sid).count();
                if n > 0 {
                    x["helpers"] = json!(n);
                    x["helpers_auto"] = json!(links.iter().filter(|l| l.owner == sid).all(|l| l.auto));
                }
                // 다른 세션(도우미)의 답을 기다리는 중 / 다른 세션의 부탁을 처리하는 중
                if x["live"] == true {
                    let (mine, got) = st.helpers.asks_of(&sid);
                    if let Some(a) = mine.iter().find(|a| a.active()) {
                        x["waiting_on"] = json!({ "id": a.id, "role": a.role, "status": a.status });
                    }
                    if let Some(a) = got.iter().find(|a| a.active() && a.sent.is_some()) {
                        x["serving"] = json!({ "id": a.id, "role": a.role, "owner": a.owner_title });
                    }
                }
            }
            json!(out)
        })
        .await,
    )
}

#[derive(Deserialize)]
struct SayRequest {
    sid: String,
    text: String,
    /// 끝난 세션을 다시 띄울 때 쓸 모델·effort (비우면 그대로)
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
}

/// Sessions 탭의 [보내기]: 앱 세션에는 사람의 말로, 다른 열린 세션에는 세션 간 메시지로, 끝난 세션은 같은 번호를 앱 세션으로 이어서 → {via: app·message}
async fn session_say(State(st): S, Json(b): Json<SayRequest>) -> Response {
    let r = blocking(move || -> Result<Value, String> {
        let text = b.text.trim();
        if text.is_empty() {
            return Err("보낼 말을 적어 주세요".into());
        }
        let text = fleet_core::records::cut(text, 8000);
        let claude = st.runner.claude_bin().to_string();
        let extra = fleet_core::talk::model_args(b.model.as_deref(), b.effort.as_deref())?;
        // Antigravity 앱 세션: 쉬는 중이면 바로, 일하는 중이면 차례가 끝난 뒤
        if st.acp_host.is_hosted(&b.sid) {
            if !extra.is_empty() {
                return Err("Antigravity 앱 세션은 여기서 모델을 바꿀 수 없어요".into());
            }
            st.acp_host.reopen(&b.sid, agy_env(&st, &b.sid))?;
            let how = st.acp_host.say(&b.sid, &text)?;
            return Ok(json!({ "via": "app", "how": how }));
        }
        // Codex 앱 세션: 정식 통로로 보낸다
        if st.codex_host.is_hosted(&b.sid) {
            if !extra.is_empty() {
                return Err("Codex 앱 세션은 여기서 모델·effort 를 바꿀 수 없어요".into());
            }
            let how = st.codex_host.say(&b.sid, &text)?;
            return Ok(json!({ "via": "app", "how": how }));
        }
        // 앱 세션: 사람의 말(/ 명령 포함)로 그대로 보낸다
        if st.host.is_hosted(&b.sid) {
            if !extra.is_empty() {
                return Err("앱 세션은 입력창에서 /model, /effort 로 바꿔요".into());
            }
            st.host.send(&b.sid, &text)?;
            return Ok(json!({ "via": "app" }));
        }
        let agent = live_agents(&st.live).into_iter().find(|s| s["sessionId"] == b.sid.as_str());
        // 앱 안 터미널: 그 터미널에 사람이 친 것처럼 써 넣는다 (/ 명령도 그대로)
        if let Some(t) = term_for(&st.terms, &b.sid, agent.as_ref()) {
            if !extra.is_empty() {
                return Err("터미널 세션은 /model, /effort 로 바꿔요".into());
            }
            type_into(&st, &t, &text)?;
            return Ok(json!({ "via": "term" }));
        }
        if let Some(a) = agent {
            if !extra.is_empty() {
                return Err("열린 세션의 모델·effort 는 밖에서 바꿀 수 없어요. 그 세션 창에서 /model, /effort 로 바꿔요".into());
            }
            if a["kind"] == "auto" {
                return Err("이 세션은 다른 프로그램이 띄운 자동 호출이라 말을 걸 수 없어요".into());
            }
            fleet_core::talk::relay(&claude, a["name"].as_str().unwrap_or(""), a["kind"].as_str().unwrap_or(""), &text)?;
            return Ok(json!({ "via": "message" }));
        }
        // 끝난 세션: 같은 번호를 앱 터미널로 이어서 열고 그 말을 첫 마디로 보낸다
        let r = open_term(
            &st,
            &TermStartBody { folder: None, resume: Some(b.sid.clone()), model: b.model.clone(), effort: b.effort.clone(), cols: None, rows: None, text: Some(text.clone()), ..Default::default() },
        )?;
        Ok(json!({ "via": "term", "sid": r["sid"], "term": r["id"], "started": true }))
    })
    .await;
    reply(r)
}

#[derive(Deserialize)]
struct HostStartBody {
    folder: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    /// 첫 마디 (선택)
    #[serde(default)]
    text: Option<String>,
}

/// [새 세션]: 그 폴더에서 앱 세션을 띄운다 → {sid}
async fn host_start(State(st): S, Json(b): Json<HostStartBody>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            let extra = fleet_core::talk::model_args(b.model.as_deref(), b.effort.as_deref())?;
            let folder = expand(b.folder.trim()).to_string_lossy().into_owned();
            let sid = st.host.start(HostStart { folder: &folder, resume: None, extra: &extra, text: b.text.as_deref() })?;
            Ok(json!({ "sid": sid }))
        })
        .await,
    )
}

/// [멈추기]: 앱 세션이 하던 일을 멈춘다
async fn host_interrupt(State(st): S, Json(b): Json<SidQuery>) -> Response {
    reply(
        blocking(move || {
            if st.codex_host.is_hosted(&b.sid) {
                return st.codex_host.interrupt(&b.sid).map(|_| json!({ "ok": true }));
            }
            if st.acp_host.is_hosted(&b.sid) {
                return st.acp_host.interrupt(&b.sid).map(|_| json!({ "ok": true }));
            }
            st.host.interrupt(&b.sid).map(|_| json!({ "ok": true }))
        })
        .await,
    )
}

/// [세션 닫기]: 앱 세션을 끝낸다 (대화는 남아 이어 갈 수 있다)
async fn host_stop(State(st): S, Json(b): Json<SidQuery>) -> Response {
    reply(
        blocking(move || {
            if st.codex_host.is_hosted(&b.sid) {
                st.codex_host.stop(&b.sid);
                return Ok(json!({ "ok": true }));
            }
            if st.acp_host.is_hosted(&b.sid) {
                st.acp_host.stop(&b.sid);
                return Ok(json!({ "ok": true }));
            }
            st.host.stop(&b.sid).map(|_| json!({ "ok": true }))
        })
        .await,
    )
}

#[derive(Deserialize)]
struct HostTermBody {
    sid: String,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
}

/// [터미널로 열기]: Codex 앱 세션(정식 통로)의 대화를 같은 세션 번호의 앱 터미널(`codex resume <대화>`)로 연다.
/// 도우미면 그동안은 터미널(키 입력 방식)로 다루고, 터미널을 닫으면 다시 정식 통로로 같은 대화를 이어 간다
async fn host_terminal(State(st): S, Json(b): Json<HostTermBody>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            let ch = helper::chan_of(&st, &b.sid).ok_or("앱 세션이 아니에요")?;
            if ch.running(&st, &b.sid) {
                return Err("일하는 중이에요. 끝나면 터미널로 열 수 있어요 (지금 열려면 먼저 [멈추기])".into());
            }
            let r = match ch {
                helper::Chan::Codex => codex_host_terminal(&st, &b)?,
                helper::Chan::Claude => claude_host_terminal(&st, &b)?,
                helper::Chan::Agy => agy_host_terminal(&st, &b)?,
            };
            if let Some(l) = st.helpers.links().into_iter().find(|l| l.sid.as_deref() == Some(b.sid.as_str())) {
                st.helpers.set_terminal(&l.id, Some(&b.sid));
            }
            Ok(r)
        })
        .await,
    )
}

/// Claude Code 앱 세션 → 같은 세션 번호를 앱 터미널(`claude --resume`, 같은 모델·권한)로
fn claude_host_terminal(st: &AppState, b: &HostTermBody) -> Result<Value, String> {
    let link = st.helpers.links().into_iter().find(|l| l.sid.as_deref() == Some(b.sid.as_str()));
    let p = link.and_then(|l| helper::spec_of(&st.presets.list(), &l)).unwrap_or_default();
    st.host.stop(&b.sid)?;
    if !st.host.wait_exit(&b.sid, 12) {
        return Err("앱 세션이 끝나지 않아 터미널로 열지 못했어요".into());
    }
    open_term(
        st,
        &TermStartBody {
            resume: Some(b.sid.clone()),
            model: p.model.clone(),
            effort: p.effort.clone(),
            mode: p.mode.clone(),
            tools: p.tools.clone(),
            deny: p.deny.clone(),
            cols: b.cols,
            rows: b.rows,
            ..Default::default()
        },
    )
}

/// Antigravity 앱 세션 → 같은 세션 번호의 앱 터미널(`agy --conversation <대화>`, 같은 모델·권한 모드)로
fn agy_host_terminal(st: &AppState, b: &HostTermBody) -> Result<Value, String> {
    let o = st.acp_host.opened(&b.sid).ok_or("Antigravity 앱 세션이 아니에요")?;
    let agy = which("agy").ok_or("Antigravity(agy) 가 없어요")?;
    let mut extra = Vec::new();
    if let Some(m) = o.model.as_deref().filter(|m| !m.is_empty()) {
        extra.extend(["--model".to_string(), m.to_string()]);
    }
    extra.extend(fleet_core::preset::perm_args("agy", o.mode.as_deref(), &[], &[], None, None)?);
    st.acp_host.stop(&b.sid);
    let mut args = vec!["--conversation".to_string(), o.conv.clone()];
    args.extend(extra.iter().cloned());
    let (program, args) = agy_launch(st, &b.sid, &agy, &args);
    let id = st.terms.start(TermStart {
        folder: &o.folder,
        program: &program,
        args: &args,
        title: "Antigravity",
        sid: Some(&b.sid),
        cols: b.cols.unwrap_or(100),
        rows: b.rows.unwrap_or(30),
        keep: Some(TermKeep { sid: b.sid.clone(), folder: o.folder.clone(), extra, agent: "agy".into(), thread: Some(o.conv.clone()) }),
        agent: "agy",
    })?;
    Ok(json!({ "id": id, "sid": b.sid }))
}

/// Codex 앱 세션 → 같은 세션 번호의 앱 터미널(`codex resume <대화>`, 같은 모델·권한·도구)로
fn codex_host_terminal(st: &AppState, b: &HostTermBody) -> Result<Value, String> {
    {
        {
            let o = st.codex_host.opened(&b.sid).ok_or("Codex 앱 세션이 아니에요")?;
            let codex = which("codex").ok_or("Codex 가 없어요")?;
            let mut extra = codex_args(o.model.as_deref(), o.effort.as_deref())?;
            extra.extend(fleet_core::preset::perm_args("codex", None, &[], &[], o.sandbox.as_deref(), o.approval.as_deref())?);
            st.codex_host.stop(&b.sid);
            let mut args = vec!["resume".to_string(), o.thread.clone()];
            args.extend(extra.iter().cloned());
            args.extend(codex_mcp_args(st, &b.sid));
            args.extend(codex_tui_args());
            let id = st.terms.start(TermStart {
                folder: &o.folder,
                program: &codex,
                args: &args,
                title: "Codex",
                sid: Some(&b.sid),
                cols: b.cols.unwrap_or(100),
                rows: b.rows.unwrap_or(30),
                keep: Some(TermKeep { sid: b.sid.clone(), folder: o.folder.clone(), extra, agent: "codex".into(), thread: Some(o.thread.clone()) }),
                agent: "codex",
            })?;
            Ok(json!({ "id": id, "sid": b.sid }))
        }
    }
}

#[derive(Deserialize)]
struct HostAnswerBody {
    sid: String,
    /// 질문 번호 (host 상태의 asks[].id)
    id: String,
    /// allow · allow_edits (이 세션 동안 파일 고치기 허락) · deny · answers (보기 질문)
    reply: String,
    /// 거절하며 남길 말 (선택)
    #[serde(default)]
    message: Option<String>,
    /// 보기 질문의 답 {질문: 고른 보기}
    #[serde(default)]
    answers: Option<Value>,
}

/// 앱 세션이 물은 것(허락, 보기 질문)에 답한다
async fn host_answer(State(st): S, Json(b): Json<HostAnswerBody>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            if st.acp_host.is_hosted(&b.sid) {
                let d = match b.reply.as_str() {
                    "allow" => acp_host::Decision::Accept,
                    "allow_edits" => acp_host::Decision::AcceptAlways,
                    "deny" => acp_host::Decision::Decline,
                    _ => return Err("Antigravity 앱 세션은 허락·거절로만 답해요".into()),
                };
                st.acp_host.answer(&b.sid, &b.id, d)?;
                return Ok(json!({ "ok": true }));
            }
            if st.codex_host.is_hosted(&b.sid) {
                let d = match b.reply.as_str() {
                    "allow" => codex_host::Decision::Accept,
                    "allow_edits" => codex_host::Decision::AcceptForSession,
                    "deny" => codex_host::Decision::Decline,
                    _ => return Err("Codex 앱 세션은 허락·거절로만 답해요".into()),
                };
                st.codex_host.answer(&b.sid, &b.id, d)?;
                return Ok(json!({ "ok": true }));
            }
            let r = match b.reply.as_str() {
                "allow" => HostReply::Allow,
                "allow_edits" => HostReply::AllowEdits,
                "deny" => HostReply::Deny(b.message.as_deref().unwrap_or("")),
                "answers" => HostReply::Answers(b.answers.clone().ok_or("답이 비었어요")?),
                _ => return Err("reply 는 allow, allow_edits, deny, answers 중 하나예요".into()),
            };
            st.host.answer(&b.sid, &b.id, r)?;
            Ok(json!({ "ok": true }))
        })
        .await,
    )
}

/// 앱 세션(정식 통로)의 이름: 사람이 붙인 이름 → 도우미면 "<역할> 도우미"(터미널과 같음) → "<에이전트> · 처음 보낸 말"
fn host_title(st: &AppState, sid: &str, h: &fleet_core::host::HostState, name: &str) -> String {
    if let Some(t) = st.db.my_title(sid).filter(|t| !t.trim().is_empty()) {
        return t;
    }
    if let Some(l) = st.helpers.links().into_iter().find(|l| l.sid.as_deref() == Some(sid)) {
        return helper::role_title(&l.role);
    }
    h.first.clone().map(|f| format!("{name} · {f}")).unwrap_or_else(|| format!("{name} 앱 세션"))
}

/// Claude Code 앱 세션의 이름: 사람이 붙인 이름 → 도우미면 "<역할> 도우미"(터미널과 같음) → Claude Code 가 붙인 제목 → 처음 보낸 말
fn claude_host_title(st: &AppState, sid: &str, h: &fleet_core::host::HostState) -> String {
    if let Some(t) = st.db.my_title(sid).filter(|t| !t.trim().is_empty()) {
        return t;
    }
    if let Some(l) = st.helpers.links().into_iter().find(|l| l.sid.as_deref() == Some(sid)) {
        return helper::role_title(&l.role);
    }
    Some(st.live.title_of(sid)).filter(|t| !t.is_empty()).or(h.first.clone()).unwrap_or_else(|| "새 앱 세션".into())
}

/// 앱 세션의 허락·질문 → 나를 기다리는 일의 고르기 (화면 메뉴와 같은 모양 {kind, sig, question, options}, 늘 허락 보기 이름은 always).
/// 보기 질문이 하나이고 하나만 고르면 보기 단추, 여럿이거나 여럿 고르기면 질문 묶음 (kind "questions", questions: [{question, header, multi, options: [{label, desc}]}] — 한 번에 답한다)
fn host_menu(st: &AppState, ch: helper::Chan, sid: &str, a: &fleet_core::host::Ask) -> Option<Value> {
    let opt = |n: usize, label: &str| json!({ "n": n, "label": label, "desc": "", "kind": "pick" });
    if a.question {
        let qs = a.input["questions"].as_array().filter(|q| !q.is_empty())?;
        if qs.len() != 1 || qs[0]["multiSelect"].as_bool() == Some(true) {
            let list: Vec<Value> = qs
                .iter()
                .map(|q| {
                    let options: Vec<Value> = q["options"].as_array().into_iter().flatten().filter_map(|o| Some(json!({ "label": o["label"].as_str()?, "desc": o["description"].as_str().unwrap_or("") }))).collect();
                    json!({ "question": q["question"].as_str().unwrap_or(""), "header": q["header"], "multi": q["multiSelect"].as_bool().unwrap_or(false), "options": options })
                })
                .collect();
            let title = if qs.len() == 1 { "질문에 답해 주세요 (여러 개 골라도 돼요)".to_string() } else { format!("질문 {}개에 답해 주세요", qs.len()) };
            return Some(json!({ "kind": "questions", "sig": a.id, "question": title, "head": "질문", "detail": [], "code": [], "tabs": [], "selected": 0, "options": [], "questions": list, "always": null }));
        }
        let q = &qs[0];
        let options: Vec<Value> = q["options"].as_array()?.iter().enumerate().filter_map(|(i, o)| Some(opt(i + 1, o["label"].as_str()?))).collect();
        return Some(json!({ "kind": "question", "sig": a.id, "question": q["question"], "head": q["header"], "detail": [], "code": [], "tabs": [], "selected": 0, "options": options, "always": null }));
    }
    let always = match ch {
        helper::Chan::Codex => Some("이 세션 동안 허락"),
        helper::Chan::Claude => a.session_edits.then_some("이 세션 동안 파일 고치기 허락"),
        helper::Chan::Agy => st.acp_host.can_always(sid).then_some("늘 허락"),
    };
    let what = a.description.clone().or_else(|| a.input["command"].as_str().map(String::from)).or_else(|| a.input["file_path"].as_str().map(String::from)).unwrap_or_default();
    let question = match a.tool.as_str() {
        "Bash" => format!("이 명령을 실행해도 될까요?\n{what}"),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => format!("파일을 고쳐도 될까요?\n{what}"),
        t => format!("{t} 도구를 써도 될까요?\n{what}"),
    };
    let mut labels = vec!["허락"];
    labels.extend(always);
    labels.push("거절");
    let options: Vec<Value> = labels.iter().enumerate().map(|(i, l)| opt(i + 1, l)).collect();
    Some(json!({ "kind": "permission", "sig": a.id, "question": question, "head": a.tool, "detail": [], "code": [], "tabs": [], "selected": 0, "options": options, "always": always }))
}

/// Antigravity 앱 세션(agy acp)에 줄 환경: 이 세션 번호·앱 포트·기록 폴더 (agy 가 작업 기록 도구 MCP 서버에 넘김)
pub(crate) fn agy_env(st: &AppState, sid: &str) -> Vec<(String, String)> {
    if let Some(agy) = which("agy") {
        ensure_agy_mcp(&agy);
    }
    vec![
        ("HUDSON_FLEET_MCP_SID".into(), sid.to_string()),
        ("HUDSON_FLEET_MCP_AGENT".into(), "agy".into()),
        ("HUDSON_FLEET_APP_PORT".into(), st.port.to_string()),
        ("HUDSON_FLEET_APP_DATA".into(), st.data_dir.to_string_lossy().into_owned()),
        ("HUDSON_FLEET_JOBS_DIR".into(), st.jobs_dir.to_string_lossy().into_owned()),
    ]
}

/// 앱 안 터미널들 [{id, title, folder, cmd, pid, alive, code, started_at, sid, cols, rows}]
async fn terms_list(State(st): S) -> Json<Value> {
    Json(json!(st.terms.list()))
}

#[derive(Deserialize, Default, Clone)]
struct TermStartBody {
    /// 새 세션을 열 폴더
    #[serde(default)]
    folder: Option<String>,
    /// 끝난 세션을 이어 열 때 그 세션 id
    #[serde(default)]
    resume: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
    /// 띄우자마자 보낼 첫 마디 (선택)
    #[serde(default)]
    text: Option<String>,
    /// claude(기본) · codex
    #[serde(default)]
    agent: Option<String>,
    /// 권한 (프리셋에서): Claude Code 권한 모드·묻지 않고 쓸 도구·막을 도구, Codex 샌드박스·승인
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    deny: Vec<String>,
    #[serde(default)]
    sandbox: Option<String>,
    #[serde(default)]
    approval: Option<String>,
    /// 새 작업 공간(저장소 복사본)에서 띄우기
    #[serde(default)]
    workspace: bool,
    /// 고른 프리셋 id: 그 구성에 도우미 트리가 있으면 띄운 세션에 도우미로 붙인다 (1단계)
    #[serde(default)]
    preset: Option<String>,
    /// 새 세션 창에서 짠 도우미 트리 (주면 프리셋의 트리 대신 이것을 붙인다)
    #[serde(default)]
    helpers: Vec<fleet_core::preset::Preset>,
}

impl TermStartBody {
    /// 권한 값 → 그 에이전트의 인자 (다시 켤 때도 같은 권한으로 열도록 이어 열 인자에 함께 적는다)
    fn perm_args(&self, agent: &str) -> Result<Vec<String>, String> {
        fleet_core::preset::perm_args(agent, self.mode.as_deref(), &self.tools, &self.deny, self.sandbox.as_deref(), self.approval.as_deref())
    }
}

/// 앱 안 터미널에서 Claude Code 를 화면 그대로 띄운다 (새 세션 또는 끝난 세션 이어 열기) → {id, sid}
async fn term_start(State(st): S, Json(b): Json<TermStartBody>) -> Response {
    reply(
        blocking(move || {
            // 새 세션 창에서 짠 도우미 트리는 띄우기 전에 검사한다
            let nodes = b.helpers.iter().cloned().map(fleet_core::preset::checked_node).collect::<Result<Vec<_>, _>>()?;
            let mut v = open_term(&st, &b)?;
            // 도우미 트리를 붙인다 (이 세션이 1단계): 창에서 짠 것, 없으면 고른 프리셋(저장해 둔 구성)의 것. 셸 터미널은 도우미를 부를 수 없어 붙이지 않는다
            let shell = b.agent.as_deref() == Some("shell");
            if let Some(sid) = v["sid"].as_str().map(String::from).filter(|_| !shell) {
                if !nodes.is_empty() {
                    v["subs"] = json!(helper::attach_helpers(&st, &sid, &nodes, 1));
                } else if let Some(p) = b.preset.as_deref().filter(|p| !p.is_empty()) {
                    v["subs"] = json!(helper::attach_subs(&st, &sid, p, 1));
                }
            }
            Ok(v)
        })
        .await,
    )
}

/// 앱 터미널에서 Codex 띄우기: `codex -C <폴더> [-m 모델] [-c model_reasoning_effort=…] [첫 마디]`. 세션 번호는 이 앱이 붙이는 것(Codex 의 세션 id 와 다름).
/// 앱이 다시 켜지면 그 터미널이 쓰던 Codex 대화로 이어 연다 (`codex resume <대화 id>`). 끝난 Codex 세션 이어 열기는 아직 없다
fn open_codex(st: &AppState, b: &TermStartBody) -> Result<Value, String> {
    let codex = which("codex").ok_or("Codex 가 없어요. 터미널에서 brew install codex 로 설치해요")?;
    if b.resume.as_deref().is_some_and(|r| !r.trim().is_empty()) {
        return Err("끝난 Codex 세션을 이어 열기는 아직 못 해요".into());
    }
    let f = b.folder.as_deref().map(str::trim).unwrap_or("");
    if f.is_empty() {
        return Err("폴더를 골라 주세요".into());
    }
    let folder = expand(f).to_string_lossy().into_owned();
    let mut extra = codex_args(b.model.as_deref(), b.effort.as_deref())?;
    extra.extend(b.perm_args("codex")?);
    let sid = fleet_core::host::new_sid();
    let mut args = vec!["-C".to_string(), folder.clone()];
    args.extend(extra.iter().cloned());
    // 도우미 도구(helper_*): 이 Codex 만 쓰도록 실행할 때 넘긴다 (~/.codex/config.toml 은 건드리지 않음)
    args.extend(codex_mcp_args(st, &sid));
    args.extend(codex_tui_args());
    if let Some(t) = b.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        args.push(if t.starts_with('-') { format!(" {t}") } else { t.to_string() });
    }
    let id = st.terms.start(TermStart {
        folder: &folder,
        program: &codex,
        args: &args,
        title: "Codex",
        sid: Some(&sid),
        cols: b.cols.unwrap_or(100),
        rows: b.rows.unwrap_or(30),
        // 다시 켤 때 같은 모델·effort·권한으로 (`codex resume <대화 id> -m … -c … -s … -a …`)
        keep: Some(TermKeep { sid: sid.clone(), folder: folder.clone(), extra, agent: "codex".into(), thread: None }),
        agent: "codex",
    })?;
    Ok(json!({ "id": id, "sid": sid }))
}

/// 앱 터미널에서 claude 띄우기: 새 세션은 --session-id <새 번호>, 이어 열기는 --resume <세션 id>, 첫 마디는 인자로
/// 로그인 셸 ($SHELL, 없으면 zsh)
fn login_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| std::path::Path::new(s).is_file()).unwrap_or_else(|| "/bin/zsh".into())
}

/// 셸 터미널의 제목: 사람이 붙인 이름, 없으면 "터미널 · 폴더"
fn shell_title(st: &AppState, sid: &str, t: &TermInfo) -> String {
    st.db.my_title(sid).filter(|x| !x.trim().is_empty()).unwrap_or_else(|| {
        format!("터미널 · {}", std::path::Path::new(&t.folder).file_name().and_then(|n| n.to_str()).unwrap_or(""))
    })
}

/// 앱 터미널에서 셸만 연다 (Claude Code·Codex 없이). 세션 번호는 이 앱이 붙인다 (목록·화면에서 찾으려고).
/// 앱을 다시 켜면 같은 폴더에서 새 셸로 다시 연다 (그 안에서 돌던 것은 이어지지 않음)
fn open_shell(st: &AppState, b: &TermStartBody) -> Result<Value, String> {
    let f = b.folder.as_deref().map(str::trim).unwrap_or("");
    if f.is_empty() {
        return Err("폴더를 골라 주세요".into());
    }
    let p = expand(f);
    if !p.is_dir() {
        return Err(format!("폴더가 없어요: {f}"));
    }
    let folder = p.to_string_lossy().into_owned();
    let sid = fleet_core::host::new_sid();
    let id = st.terms.start(TermStart {
        folder: &folder,
        program: &login_shell(),
        args: &["-l".to_string()],
        title: "터미널",
        sid: Some(&sid),
        cols: b.cols.unwrap_or(100),
        rows: b.rows.unwrap_or(30),
        keep: Some(TermKeep { sid: sid.clone(), folder: folder.clone(), extra: Vec::new(), agent: "shell".into(), thread: None }),
        agent: "shell",
    })?;
    Ok(json!({ "id": id, "sid": sid }))
}

/// 앱 터미널에서 Antigravity 띄우기: 폴더에서 `agy [--model 모델] [--mode 권한] [-i 첫 마디]`.
/// 앱이 다시 켜지면 그 터미널이 쓰던 대화로 이어 연다 (`agy --conversation <대화 id>`)
fn open_agy(st: &AppState, b: &TermStartBody) -> Result<Value, String> {
    let agy = which("agy").ok_or("Antigravity(agy) 가 없어요. 터미널에서 curl -fsSL https://antigravity.google/cli/install.sh | bash 로 설치해요")?;
    if b.resume.as_deref().is_some_and(|r| !r.trim().is_empty()) {
        return Err("끝난 Antigravity 세션을 이어 열기는 아직 못 해요".into());
    }
    let f = b.folder.as_deref().map(str::trim).unwrap_or("");
    if f.is_empty() {
        return Err("폴더를 골라 주세요".into());
    }
    let p = expand(f);
    if !p.is_dir() {
        return Err(format!("폴더가 없어요: {f}"));
    }
    let folder = p.to_string_lossy().into_owned();
    let mut extra = Vec::new();
    if let Some(m) = b.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        if m.starts_with('-') || m.contains(char::is_whitespace) {
            return Err(format!("모델 이름 \"{m}\" 은 쓸 수 없어요"));
        }
        extra.extend(["--model".to_string(), m.to_string()]);
    }
    extra.extend(b.perm_args("agy")?);
    let sid = fleet_core::host::new_sid();
    let mut args = extra.clone();
    if let Some(t) = b.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        args.extend(["-i".to_string(), t.to_string()]);
    }
    let (program, args) = agy_launch(st, &sid, &agy, &args);
    let id = st.terms.start(TermStart {
        folder: &folder,
        program: &program,
        args: &args,
        title: "Antigravity",
        sid: Some(&sid),
        cols: b.cols.unwrap_or(100),
        rows: b.rows.unwrap_or(30),
        keep: Some(TermKeep { sid: sid.clone(), folder: folder.clone(), extra, agent: "agy".into(), thread: None }),
        agent: "agy",
    })?;
    Ok(json!({ "id": id, "sid": sid }))
}

fn open_term(st: &AppState, b: &TermStartBody) -> Result<Value, String> {
    // 새 작업 공간: 저장소 복사본을 만들어 그 안에서 띄우고, 세션 번호에 원래 폴더·복사본을 적는다
    if b.workspace && b.resume.as_deref().is_none_or(|r| r.trim().is_empty()) {
        let f = b.folder.as_deref().map(str::trim).unwrap_or("");
        if f.is_empty() {
            return Err("폴더를 골라 주세요".into());
        }
        let origin = expand(f).to_string_lossy().into_owned();
        let copy = st.workspaces.create(&origin)?;
        let mut b2 = b.clone();
        b2.folder = Some(copy.dir.clone());
        b2.workspace = false;
        return match open_term(st, &b2) {
            Ok(mut v) => {
                if let Some(sid) = v["sid"].as_str() {
                    st.workspaces.attach(sid, &origin, copy.clone());
                }
                v["workspace"] = json!({ "origin": origin, "dir": copy.dir });
                Ok(v)
            }
            Err(e) => {
                st.workspaces.drop_copy(&copy);
                Err(e)
            }
        };
    }
    if b.agent.as_deref() == Some("codex") {
        return open_codex(st, b);
    }
    if b.agent.as_deref() == Some("agy") {
        return open_agy(st, b);
    }
    if b.agent.as_deref() == Some("shell") {
        return open_shell(st, b);
    }
    {
        {
            let mut args: Vec<String> = Vec::new();
            let (folder, sid) = match b.resume.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(sid) => {
                    if !fleet_core::records::valid_sid(sid) {
                        return Err("세션 번호가 올바르지 않아요".into());
                    }
                    if let Some(t) = st.terms.by_sid(sid).filter(|t| t.alive) {
                        return Ok(json!({ "id": t.id, "sid": sid }));
                    }
                    if st.host.is_hosted(sid) || live_agents(&st.live).iter().any(|a| a["sessionId"] == sid) {
                        return Err("이미 열린 세션이에요. 열린 곳에서 이어 가요".into());
                    }
                    // 폴더를 주면 그 폴더에서 이어 연다 (맡긴 일의 복사본에서 하던 대화를 원래 폴더로 옮겨 이어 할 때)
                    let folder = match b.folder.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
                        Some(f) => {
                            let p = expand(f);
                            if !p.is_dir() {
                                return Err(format!("폴더가 없어요: {f}"));
                            }
                            p.to_string_lossy().into_owned()
                        }
                        None => st.live.cwd_of(sid).ok_or("그 세션의 대화 기록이나 폴더를 찾지 못했어요")?,
                    };
                    args.extend(["--resume".to_string(), sid.to_string()]);
                    (folder, sid.to_string())
                }
                None => {
                    let f = b.folder.as_deref().map(str::trim).unwrap_or("");
                    if f.is_empty() {
                        return Err("폴더를 골라 주세요".into());
                    }
                    let sid = fleet_core::host::new_sid();
                    args.extend(["--session-id".to_string(), sid.clone()]);
                    (expand(f).to_string_lossy().into_owned(), sid)
                }
            };
            let mut extra = fleet_core::talk::model_args(b.model.as_deref(), b.effort.as_deref())?;
            extra.extend(b.perm_args("claude")?);
            args.extend(extra.iter().cloned());
            // 첫 마디는 claude 의 인자로 (- 로 시작하면 옵션으로 읽히지 않게 앞에 빈칸)
            if let Some(t) = b.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                args.push(if t.starts_with('-') { format!(" {t}") } else { t.to_string() });
            }
            let id = st.terms.start(TermStart {
                folder: &folder,
                program: st.runner.claude_bin(),
                args: &args,
                title: "Claude Code",
                sid: Some(&sid),
                cols: b.cols.unwrap_or(100),
                rows: b.rows.unwrap_or(30),
                // 앱이 다시 켜지면 같은 세션(같은 모델·effort)으로 이어 연다
                keep: Some(TermKeep { sid: sid.clone(), folder: folder.clone(), extra, agent: "claude".into(), thread: None }),
                agent: "claude",
            })?;
            Ok(json!({ "id": id, "sid": sid }))
        }
    }
}

/// 세션 목록 우클릭 [앱 터미널로 옮기기]: 밖의 터미널(또는 뒤에서) 도는 Claude Code 를 끝내고, 같은 세션을 앱 터미널에서 이어 연다 → {id, sid}
/// 기기 고르기: 그 기기에 세션 말 보내기·바로 답하기만 넘긴다 (POST)
async fn peer_post(State(st): S, axum::extract::Path((id, rest)): axum::extract::Path<(String, String)>, body: axum::body::Bytes) -> Response {
    let path = format!("/api/{rest}");
    match blocking(move || st.remote.peer_post(&id, &path, &body)).await {
        Ok((401, _, _)) => (StatusCode::UNAUTHORIZED, Json(json!({ "error": PEER_REFUSED }))).into_response(),
        Ok((status, ctype, body)) => {
            let mut res = (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), body).into_response();
            if let Ok(v) = header::HeaderValue::from_str(&ctype) {
                res.headers_mut().insert(header::CONTENT_TYPE, v);
            }
            res
        }
        Err(e) => err(StatusCode::FORBIDDEN, &e),
    }
}

/// 기기 고르기: 그 기기의 터미널 (웹소켓). 터널로 그 기기의 /api/term/ws 에 붙어 출력·지난 출력·크기·끝남을 화면으로 넘기고,
/// 화면의 키 입력과 크기(이쪽에서 눌러 입력할 때 이쪽 칸에 맞춘 것)를 그 기기로 보낸다. 입력하는 쪽이 크기를 갖는다
async fn peer_term_ws(
    State(st): S,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::Query(q): axum::extract::Query<TermIdBody>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    let link = {
        let (st, id) = (st.clone(), id.clone());
        blocking(move || st.remote.peer_link(&id)).await
    };
    let (local, key) = match link {
        Ok(x) => x,
        Err(e) => return err(StatusCode::BAD_GATEWAY, &e),
    };
    let peer = id;
    ws.on_upgrade(move |socket| async move {
        // 그 기기와의 연결이 끊겨 끝났으면 터널이 죽었는지 보고, 죽었으면 닫는다 (화면이 다시 이을 때 새 터널로)
        let term: String = q.id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        if peer_socket(socket, local, key, format!("/api/term/ws?id={term}"), term_msg_ok).await {
            let _ = blocking(move || st.remote.tunnel_broken(&peer)).await;
        }
    })
}

/// 알림 통로 (stream.rs): 화면이 구독한 길을 서버가 지켜보다가 바뀌면 보낸다
async fn stream_ws(State(st): S, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let hub = st.stream.clone();
    ws.on_upgrade(move |s| stream::socket(hub, s))
}

/// 기기 고르기: 그 기기의 알림 통로 (구독과 답을 그대로 넘긴다. 바뀐 것만 중계를 건넌다)
async fn peer_stream_ws(State(st): S, axum::extract::Path(id): axum::extract::Path<String>, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let link = {
        let (st, id) = (st.clone(), id.clone());
        blocking(move || st.remote.peer_link(&id)).await
    };
    let (local, key) = match link {
        Ok(x) => x,
        Err(e) => return err(StatusCode::BAD_GATEWAY, &e),
    };
    let peer = id;
    ws.on_upgrade(move |socket| async move {
        if peer_socket(socket, local, key, "/api/stream".into(), stream_msg_ok).await {
            let _ = blocking(move || st.remote.tunnel_broken(&peer)).await;
        }
    })
}

/// 터미널 화면이 그 기기로 보내도 되는 것: 키 입력 · 크기
fn term_msg_ok(v: &Value) -> bool {
    (v["t"] == "i" && v["d"].is_string()) || (v["t"] == "r" && v["c"].is_u64() && v["r"].is_u64())
}

/// 알림 통로 화면이 그 기기로 보내도 되는 것: 구독(구독할 수 있는 길만) · 풀기
fn stream_msg_ok(v: &Value) -> bool {
    v["sub"].as_str().is_some_and(stream::allowed) || v["unsub"].is_string()
}

/// 이 앱 화면의 웹소켓을 그 기기 서버의 웹소켓(upstream: 길과 물음표 뒤, 비밀 값은 붙여 준다)에 잇는다.
/// ok: 화면이 보낸 글 중 그 기기로 넘길 것. → 그 기기 쪽 연결이 실패하거나 끊겨 끝났는지 (화면이 닫아 끝난 것은 false)
async fn peer_socket(socket: axum::extract::ws::WebSocket, local: u16, key: String, upstream: String, ok: fn(&Value) -> bool) -> bool {
    use axum::extract::ws::Message as M;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message as T, client::IntoClientRequest};
    let gone = || M::Text(json!({ "t": "gone" }).to_string().into());
    let (mut screen, mut keys_in) = socket.split();
    let up = async {
        let sep = if upstream.contains('?') { '&' } else { '?' };
        let mut req = format!("ws://127.0.0.1:{local}{upstream}{sep}k={key}").into_client_request().ok()?;
        // 그 기기 서버는 웹소켓을 같은 출처에서 온 것만 받는다 (Origin = 그 기기 쪽에서 본 주소)
        req.headers_mut().insert(header::ORIGIN, header::HeaderValue::from_str(&format!("http://127.0.0.1:{local}")).ok()?);
        // 죽은 터널은 이어지지도 끊기지도 않고 멈춘다: 15초 안에 안 붙으면 실패로
        tokio::time::timeout(std::time::Duration::from_secs(15), tokio_tungstenite::connect_async(req)).await.ok()?.ok().map(|(s, _)| s)
    };
    let Some(up) = up.await else {
        let _ = screen.send(gone()).await;
        return true;
    };
    let (mut up_tx, mut up_rx) = up.split();
    // 그 기기로 보내는 것(키 입력·핑)은 한 줄로 모아 따로 보낸다: 출력을 화면으로 넘기는 동안에도 친 글자가 바로 간다
    let (to_up, mut queue) = tokio::sync::mpsc::unbounded_channel::<T>();
    let mut writer = tokio::spawn(async move {
        while let Some(m) = queue.recv().await {
            if up_tx.send(m).await.is_err() {
                return;
            }
        }
        let _ = up_tx.close().await;
    });
    // 화면의 키 입력·크기를 그 기기로
    let keys = to_up.clone();
    let mut input = tokio::spawn(async move {
        while let Some(Ok(m)) = keys_in.next().await {
            match m {
                M::Text(t) => {
                    let pass = serde_json::from_str::<Value>(t.as_str()).is_ok_and(|v| ok(&v));
                    if pass && keys.send(T::Text(t.as_str().to_owned().into())).is_err() {
                        break;
                    }
                }
                M::Close(_) => break,
                _ => {}
            }
        }
    });
    let mut broke = false;
    let mut writer_done = false;
    // 그 기기로 가는 길이 소리 없이 끊기면(네트워크가 바뀜) 읽기가 한참 멈춘다: 10초마다 핑을 보내고
    // 25초 넘게 아무것도(퐁 포함) 오지 않으면 끊긴 것으로 보고 화면에 알린다 (화면이 다시 잇는다)
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
    tick.tick().await;
    let mut seen = std::time::Instant::now();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if seen.elapsed() > std::time::Duration::from_secs(25) || to_up.send(T::Ping(Default::default())).is_err() {
                    broke = true;
                    let _ = screen.send(gone()).await;
                    break;
                }
            }
            m = up_rx.next() => match m {
                Some(Ok(T::Binary(b))) => {
                    seen = std::time::Instant::now();
                    if screen.send(M::Binary(b.to_vec().into())).await.is_err() {
                        break;
                    }
                }
                Some(Ok(T::Text(t))) => {
                    seen = std::time::Instant::now();
                    if screen.send(M::Text(t.as_str().to_owned().into())).await.is_err() {
                        break;
                    }
                }
                Some(Ok(T::Close(_))) | Some(Err(_)) | None => {
                    broke = true;
                    let _ = screen.send(gone()).await;
                    break;
                }
                // 퐁·핑도 살아 있다는 표시
                Some(Ok(_)) => seen = std::time::Instant::now(),
            },
            // 화면이 닫힘
            _ = &mut input => break,
            // 그 기기로 보내지 못함 (길이 끊김)
            _ = &mut writer => {
                writer_done = true;
                broke = true;
                let _ = screen.send(gone()).await;
                break;
            }
        }
    }
    input.abort();
    drop(to_up);
    // 남은 키 입력을 마저 보내고 그 기기 쪽 연결을 닫는다 (오래 걸리면 그만)
    if !writer_done && tokio::time::timeout(std::time::Duration::from_secs(2), &mut writer).await.is_err() {
        writer.abort();
    }
    broke
}

/// 앱 업데이트: 지금·최신 버전, 변경 내용, 진행
async fn update_view(State(st): S) -> Json<Value> {
    Json(blocking(move || st.update.view()).await)
}

/// 앱 업데이트 {op: check(다시 확인) · install(받고 확인하고 바꿔 끼우기)}
async fn update_op(State(st): S, Json(b): Json<Value>) -> Response {
    reply(
        blocking(move || {
            match b["op"].as_str().unwrap_or("") {
                "check" => st.update.check(),
                "install" => st.update.start(),
                o => Err(format!("모르는 명령: {o}")),
            }
            .map(|_| st.update.view())
        })
        .await,
    )
}

/// 다른 기기 워크스페이스: 그 기기의 API 를 터널로 읽어 넘긴다 (GET 만, 화면이 기기를 고르면 /api/… 대신 부름)
/// 그 기기가 이 기기의 값을 받지 않을 때 (연결을 거뒀거나, 그 Mac 에서 코드를 새로 만듦)
const PEER_REFUSED: &str = "그 Mac 이 이 기기의 연결을 받지 않아요. 연결을 거뒀거나 코드가 바뀌었을 수 있어요. 그 Mac 에서 연결 코드를 새로 만들어 붙여 넣어 주세요";

async fn peer_get(State(st): S, axum::extract::Path((id, rest)): axum::extract::Path<(String, String)>, uri: axum::http::Uri) -> Response {
    let path = format!("/api/{rest}{}", uri.query().map(|q| format!("?{q}")).unwrap_or_default());
    match blocking(move || st.remote.peer_get(&id, &path)).await {
        Ok((401, _, _)) => (StatusCode::UNAUTHORIZED, Json(json!({ "error": PEER_REFUSED, "offline": true }))).into_response(),
        Ok((status, ctype, body)) => {
            let mut res = (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), body).into_response();
            if let Ok(v) = header::HeaderValue::from_str(&ctype) {
                res.headers_mut().insert(header::CONTENT_TYPE, v);
            }
            res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
            res
        }
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e, "offline": true }))).into_response(),
    }
}

/// 다른 컴퓨터: 이 컴퓨터의 허락 상태와 다른 컴퓨터 목록·연결 상태
async fn remote_view(State(st): S) -> Json<Value> {
    Json(blocking(move || st.remote.view()).await)
}

/// 다른 컴퓨터 명령 {op: pair_direct·allow·disallow · add·update·remove·connect·disconnect · relay_save·relay_on·relay_off·relay_clear·pair_relay·visit_revoke·visits_clear·open_sharing, …}
async fn remote_routes(State(st): S) -> Response {
    reply(blocking(move || Ok::<_, String>(st.remote.gate.routes())).await)
}

async fn remote_op(State(st): S, Json(b): Json<Value>) -> Response {
    reply(
        blocking(move || {
            let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
            let r = match b["op"].as_str().unwrap_or("") {
                "key" => st.remote.my_key().map(|k| json!({ "key": k })),
                "allow" => st.remote.allow(&s("key"), &s("name")).map(|_| json!({ "ok": true })),
                "disallow" => st.remote.disallow(&s("key")).map(|_| json!({ "ok": true })),
                "add" => st.remote.add_peer(&s("name"), &s("target"), b["app_port"].as_u64().map(|p| p as u16)).map(|p| json!(p)),
                "remove" => st.remote.remove_peer(&s("id")).map(|_| json!({ "ok": true })),
                "connect" => st.remote.connect(&s("id")),
                "disconnect" => {
                    st.remote.disconnect(&s("id"));
                    Ok(json!({ "ok": true }))
                }
                "relay_save" => st.remote.relay_save(&s("target"), b["relay_port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(0), &s("domain")).map(|c| json!(c)),
                "relay_on" => st.remote.relay_set(true).map(|_| json!({ "ok": true })),
                "relay_off" => st.remote.relay_set(false).map(|_| json!({ "ok": true })),
                "relay_clear" => st.remote.relay_clear().map(|_| json!({ "ok": true })),
                "pair_direct" => st.remote.pair_direct(&s("name"), &s("addr")),
                "pair_relay" => st.remote.pair_relay(&s("name")),
                "pair_gate" => st.remote.pair_gate(&s("name")),
                "gate_on" => st.remote.gate.set_on(true).map(|_| json!({ "ok": true })),
                "gate_off" => st.remote.gate.set_on(false).map(|_| json!({ "ok": true })),
                "gate_save" => st.remote.gate.save_wan(b["upnp"].as_bool().unwrap_or(false), &s("wan_host"), b["wan_port"].as_u64().and_then(|p| u16::try_from(p).ok())).map(|_| json!({ "ok": true })),
                "nat_check" => {
                    st.remote.gate.nat_kick();
                    Ok(json!({ "ok": true }))
                }
                "visit_revoke" => st.remote.visit_revoke(&s("id")).map(|_| json!({ "ok": true })),
                "visits_clear" => st.remote.visits_clear().map(|_| json!({ "ok": true })),
                "update" => st.remote.peer_update(&s("id"), &s("target")).map(|p| json!(p)),
                "open_sharing" => remote::Remote::open_sharing().map(|_| json!({ "ok": true })),
                "awake_on" => st.remote.awake_set(true).map(|_| json!({ "ok": true })),
                "awake_off" => st.remote.awake_set(false).map(|_| json!({ "ok": true })),
                // 잠들었다 깼을 때처럼 다른 Mac 으로 가는 터널·중계 연결을 새로 잇게
                "relink" => {
                    st.remote.relink();
                    Ok(json!({ "ok": true }))
                }
                o => Err(format!("모르는 명령: {o}")),
            };
            // 중계·입구를 켜고 끌 때마다 잠자기 막기를 맞춘다
            st.remote.awake_sync();
            r
        })
        .await,
    )
}

#[derive(Deserialize)]
struct AnswerBody {
    sid: String,
    /// 화면에서 본 메뉴 (`menu.sig`): 그새 메뉴가 바뀌었으면 고르지 않는다
    sig: String,
    /// 고른 보기 번호 (1부터)
    pick: usize,
    /// 직접 적기(Type something) 글, 또는 거절(No) 뒤에 다르게 시킬 말
    #[serde(default)]
    text: Option<String>,
    /// 질문 묶음의 답 {질문: 고른 보기(여럿이면 ", " 로 이음) 또는 직접 적은 글} — 앱 세션의 보기 질문을 한 번에 답할 때
    #[serde(default)]
    answers: Option<Value>,
}

/// 바로 답하기: 앱 터미널에 뜬 메뉴에서 보기를 고른다 → {ok, next: 이어서 뜬 메뉴(질문이 여럿이면)}
async fn session_answer(State(st): S, Json(b): Json<AnswerBody>) -> Response {
    reply(blocking(move || answer_menu(&st, &b)).await)
}

/// 화면의 메뉴가 보여 준 것과 같은지 보고, 화살표로 그 보기까지 옮긴 뒤(옮겨졌는지 확인) Enter.
/// 숫자 키나 y 로 바로 고르지 않는다: 메뉴마다 뜻이 달라 엉뚱한 보기를 고를 수 있다 (폴더 믿기는 기본이 "No, exit")
fn answer_menu(st: &AppState, b: &AnswerBody) -> Result<Value, String> {
    use fleet_core::menu;
    // 정식 통로(앱 세션)의 허락·질문: 나를 기다리는 일에 보인 고르기의 그 보기로 답한다 (sig 는 그 허락의 번호)
    if let Some(ch) = helper::chan_of(st, &b.sid).or_else(|| st.host.is_hosted(&b.sid).then_some(helper::Chan::Claude)) {
        let h = ch.state(st, &b.sid).ok_or("앱 세션이 아니에요")?;
        let ask = h.asks.iter().find(|a| a.id == b.sig).ok_or("이미 답했거나 거둔 질문이에요")?;
        // 질문 묶음: 질문마다 답이 있어야 보낸다
        if let Some(ans) = b.answers.as_ref() {
            if ch != helper::Chan::Claude || !ask.question {
                return Err("보기 질문이 아니에요".into());
            }
            let obj = ans.as_object().ok_or("답이 비었어요")?;
            let mut out = serde_json::Map::new();
            for q in ask.input["questions"].as_array().into_iter().flatten() {
                let name = q["question"].as_str().unwrap_or("");
                let v = obj.get(name).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| format!("답하지 않은 질문이 있어요: {}", fleet_core::records::cut(name, 60)))?;
                out.insert(name.to_string(), json!(fleet_core::records::cut(v, 2000)));
            }
            st.host.answer(&b.sid, &b.sig, HostReply::Answers(Value::Object(out)))?;
            return Ok(json!({ "ok": true }));
        }
        let menu = host_menu(st, ch, &b.sid, ask).ok_or("여기서 답할 수 없는 질문이에요. 세션에서 직접 답해 주세요")?;
        let label = menu["options"].as_array().and_then(|o| o.get(b.pick.saturating_sub(1) as usize)).and_then(|o| o["label"].as_str()).ok_or("없는 보기예요")?.to_string();
        let always = menu["always"].as_str().unwrap_or("");
        match ch {
            helper::Chan::Codex => {
                let d = if label == "허락" { codex_host::Decision::Accept } else if label == always { codex_host::Decision::AcceptForSession } else { codex_host::Decision::Decline };
                st.codex_host.answer(&b.sid, &b.sig, d)?;
            }
            helper::Chan::Agy => {
                let d = if label == "허락" { acp_host::Decision::Accept } else if label == always { acp_host::Decision::AcceptAlways } else { acp_host::Decision::Decline };
                st.acp_host.answer(&b.sid, &b.sig, d)?;
            }
            helper::Chan::Claude => {
                let r = if ask.question {
                    let q = ask.input["questions"][0]["question"].as_str().unwrap_or("").to_string();
                    let mut m = serde_json::Map::new();
                    m.insert(q, json!(label));
                    HostReply::Answers(Value::Object(m))
                } else if label == "허락" {
                    HostReply::Allow
                } else if label == always {
                    HostReply::AllowEdits
                } else {
                    HostReply::Deny("")
                };
                st.host.answer(&b.sid, &b.sig, r)?;
            }
        }
        return Ok(json!({ "ok": true }));
    }
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let agents = live_agents(&st.live);
    let a = agents.iter().find(|a| a["sessionId"] == b.sid.as_str());
    let t = term_for(&st.terms, &b.sid, a).or_else(|| st.terms.by_sid(&b.sid).filter(|t| t.alive)).ok_or("앱 터미널에서 도는 세션이 아니에요. 그 세션의 터미널 창에서 답해 주세요")?;
    let screen = |st: &AppState| menu::parse(&st.terms.screen_text(&t.id));
    let m = screen(st).ok_or("지금은 묻고 있지 않아요 (이미 답했을 수 있어요)")?;
    if m.sig != b.sig {
        return Err("그새 질문이 바뀌었어요. 새 질문을 보고 다시 골라 주세요".into());
    }
    let idx = b.pick.checked_sub(1).filter(|i| *i < m.options.len()).ok_or("없는 보기예요")?;
    let opt = m.options[idx].clone();
    let text = b.text.as_deref().map(fleet_core::term::clean_text).map(|x| x.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|x| !x.is_empty());
    if opt.kind == "type" && text.is_none() {
        return Err("적을 말을 넣어 주세요".into());
    }
    let pause = |ms: u64| std::thread::sleep(std::time::Duration::from_millis(ms));
    let (up, down) = if st.terms.app_cursor(&t.id) { ("\x1bOA", "\x1bOB") } else { ("\x1b[A", "\x1b[B") };
    let key = if idx > m.selected { down } else { up };
    for _ in 0..idx.abs_diff(m.selected) {
        st.terms.write(&t.id, key.as_bytes())?;
        pause(30);
    }
    // 그 보기로 옮겨졌는지 (길어야 1.5초)
    let t0 = std::time::Instant::now();
    loop {
        match screen(st) {
            Some(now) if now.sig == m.sig && now.selected == idx => break,
            Some(now) if now.sig != m.sig => return Err("보기를 옮기는 사이 질문이 바뀌었어요. 터미널에서 확인해 주세요".into()),
            None => return Err("보기를 옮기는 사이 질문이 닫혔어요. 터미널에서 확인해 주세요".into()),
            _ => {}
        }
        if t0.elapsed() > std::time::Duration::from_millis(1500) {
            return Err("보기를 옮기지 못했어요. 터미널에서 답해 주세요".into());
        }
        pause(60);
    }
    if opt.kind == "type"
        && let Some(x) = &text
    {
        st.terms.write(&t.id, x.as_bytes())?;
        pause(120);
    }
    st.terms.write(&t.id, b"\r")?;
    // 메뉴가 닫히거나 다음 질문으로 바뀔 때까지 (길어야 4초)
    let t0 = std::time::Instant::now();
    let next = loop {
        pause(100);
        match screen(st) {
            None => break None,
            Some(now) if now.sig != m.sig => break Some(now),
            _ => {}
        }
        if t0.elapsed() > std::time::Duration::from_secs(4) {
            return Err("보냈지만 질문이 그대로예요. 터미널에서 확인해 주세요".into());
        }
    };
    // 거절하고 다르게 시킬 말: 입력창으로 돌아온 뒤 넣는다
    if opt.kind == "no"
        && next.is_none()
        && let Some(x) = &text
    {
        pause(400);
        type_into(st, &t, x)?;
    }
    Ok(json!({ "ok": true, "picked": opt.label, "next": next }))
}

async fn session_move(State(st): S, Json(b): Json<SidQuery>) -> Response {
    reply(blocking(move || move_to_term(&st, &b.sid, None)).await)
}

/// 앱 밖(Ghostty 등의 터미널·뒤)에서 열린 세션을 끝내고 같은 세션을 앱 터미널에서 이어 연다. text 를 주면 첫 마디로 보낸다
fn move_to_term(st: &AppState, sid: &str, text: Option<String>) -> Result<Value, String> {
    if st.host.is_hosted(sid) {
        return Err("이 앱이 띄운 앱 세션이에요".into());
    }
    st.live.refresh();
    let a = live_agents(&st.live)
        .into_iter()
        .find(|s| s["sessionId"] == sid)
        .ok_or("열린 세션이 아니에요. 끝난 세션은 [터미널로 이어 열기]로 열어요")?;
    if term_for(&st.terms, sid, Some(&a)).is_some() {
        return Err("이미 앱 터미널에서 도는 세션이에요".into());
    }
    if !movable(&st.live, &a) {
        return Err("터미널에서 연 세션과 뒤에서 도는 세션만 옮길 수 있어요 (Claude 앱·VS Code 세션은 그 앱에서 닫은 뒤 이어 열어요)".into());
    }
    let from = a["pid"].as_i64().and_then(|p| st.live.host_app(p)).unwrap_or_else(|| "뒤".into());
    if a["kind"] == "background" {
        let id = a["id"].as_str().unwrap_or("").to_string();
        let out = std::process::Command::new(st.runner.claude_bin()).args(["stop", &id]).output().map_err(|e| format!("세션을 멈추지 못했어요: {e}"))?;
        if !out.status.success() {
            return Err(format!("세션을 멈추지 못했어요: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    } else {
        let pid = a["pid"].as_i64().ok_or("그 세션의 프로세스를 찾지 못했어요")? as i32;
        if !fleet_core::term::end_process(pid, std::time::Duration::from_secs(15)) {
            return Err("그 세션이 끝나지 않았어요. 그 창에서 직접 닫은 뒤 [터미널로 이어 열기]를 눌러요".into());
        }
    }
    // 세션 목록에서 빠질 때까지 (길어야 10초) 기다린 뒤 같은 번호로 연다
    for _ in 0..20 {
        st.live.refresh();
        if !live_agents(&st.live).iter().any(|s| s["sessionId"] == sid) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let r = open_term(st, &TermStartBody { resume: Some(sid.to_string()), text, ..Default::default() })?;
    st.live.refresh();
    Ok(json!({ "id": r["id"], "sid": r["sid"], "from": from }))
}

/// 밖의 터미널 앱: 기본 터미널(.command 파일을 여는 앱, 보통 macOS 의 Terminal)과 깔려 있으면 Ghostty
fn ghostty_app() -> Option<PathBuf> {
    [PathBuf::from("/Applications/Ghostty.app"), expand("~/Applications/Ghostty.app")].into_iter().find(|p| p.join("Contents/MacOS/ghostty").is_file())
}

/// [터미널로 옮기기] 에서 고를 수 있는 터미널 앱 → {apps: [{id, name}]}
async fn terminal_apps() -> Json<Value> {
    let mut apps = vec![json!({ "id": "default", "name": "기본 터미널 (보통 Terminal)" })];
    if ghostty_app().is_some() {
        apps.push(json!({ "id": "ghostty", "name": "Ghostty" }));
    }
    Json(json!({ "apps": apps }))
}

#[derive(Deserialize)]
struct ToTerminalBody {
    /// 옮길 앱 터미널 id
    id: String,
    /// default(기본 터미널) · ghostty
    #[serde(default)]
    app: Option<String>,
}

/// [터미널로 옮기기]: 앱 터미널에서 도는 세션을 닫고, 같은 세션을 밖의 터미널 앱에서 이어 연다 → {app, sid}
async fn session_to_terminal(State(st): S, Json(b): Json<ToTerminalBody>) -> Response {
    reply(blocking(move || to_terminal(&st, &b.id, b.app.as_deref().unwrap_or("default"))).await)
}

/// 셸 한 낱말로 (작은따옴표로 감싸고 안의 작은따옴표는 '\'' 로)
fn sh_word(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn to_terminal(st: &AppState, id: &str, app: &str) -> Result<Value, String> {
    if app == "ghostty" && ghostty_app().is_none() {
        return Err("Ghostty 가 깔려 있지 않아요".into());
    }
    let info = st.terms.info(id).filter(|t| t.alive).ok_or("앱 터미널에서 도는 세션이 아니에요")?;
    let keep = st.terms.keep_of(id);
    let extra = keep.as_ref().map(|k| k.extra.clone()).unwrap_or_default();
    let folder = info.folder.clone();
    // 밖의 터미널에서 이어 열 명령 (PATH 가 달라도 되게 실행 파일은 절대 경로로)
    let (cmd, sid) = if info.agent == "shell" {
        // 셸 터미널: 같은 폴더에서 셸만
        (vec![login_shell(), "-l".to_string()], info.sid.clone().unwrap_or_default())
    } else if info.agent == "codex" {
        let codex = which("codex").ok_or("Codex 를 찾지 못했어요")?;
        let mut cmd = vec![codex];
        // Codex 대화 id 가 있으면 그 대화로, 아직 한 마디도 안 했으면 새 대화로
        if let Some(th) = info.thread.clone().or_else(|| keep.as_ref().and_then(|k| k.thread.clone())) {
            cmd.extend(["resume".to_string(), th]);
        }
        cmd.extend(extra);
        (cmd, info.sid.clone().unwrap_or_default())
    } else if info.agent == "agy" {
        let agy = which("agy").ok_or("Antigravity(agy) 를 찾지 못했어요")?;
        let mut cmd = vec![agy];
        if let Some(th) = info.thread.clone().or_else(|| keep.as_ref().and_then(|k| k.thread.clone())) {
            cmd.extend(["--conversation".to_string(), th]);
        }
        cmd.extend(extra);
        (cmd, info.sid.clone().unwrap_or_default())
    } else {
        // /clear 뒤에는 세션 번호가 바뀌므로 그 프로세스의 지금 세션으로
        st.live.refresh();
        let sid = live_agents(&st.live)
            .into_iter()
            .find(|a| a["pid"].as_i64() == Some(i64::from(info.pid)))
            .and_then(|a| a["sessionId"].as_str().map(String::from))
            .or_else(|| info.sid.clone())
            .filter(|s| fleet_core::records::valid_sid(s))
            .ok_or("이 터미널의 세션 번호를 찾지 못했어요")?;
        let bin = st.runner.claude_bin();
        let bin = if std::path::Path::new(bin).is_absolute() { bin.to_string() } else { which(bin).unwrap_or_else(|| bin.to_string()) };
        let mut cmd = vec![bin, "--resume".to_string(), sid.clone()];
        cmd.extend(extra);
        (cmd, sid)
    };
    // 앱 터미널을 닫고(다시 켤 때 이어 열지 않게) 끝날 때까지 기다린다: 같은 세션을 두 곳에서 열지 않게
    st.terms.close(id)?;
    for _ in 0..80 {
        if !st.terms.info(id).is_some_and(|t| t.alive) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if st.terms.info(id).is_some_and(|t| t.alive) {
        return Err("앱 터미널이 닫히지 않았어요. 잠시 뒤 다시 해 주세요".into());
    }
    if info.agent == "claude" {
        // Claude Code 세션 목록에서 빠질 때까지 (길어야 5초)
        for _ in 0..10 {
            st.live.refresh();
            if !live_agents(&st.live).iter().any(|a| a["sessionId"] == sid.as_str()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    let name = open_in_terminal(app, &folder, &cmd, &st.data_dir, &sid)?;
    st.live.refresh();
    Ok(json!({ "app": name, "sid": sid }))
}

/// 밖의 터미널을 띄울 명령: 이 앱을 띄운 Claude Code 세션의 표시를 빼고 (open 은 자기 환경을 띄운 앱에 넘긴다)
fn clean_cmd(program: &str) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    for v in fleet_core::runner::SESSION_VARS {
        c.env_remove(v);
    }
    c
}

/// 밖의 터미널 앱에서 folder 로 가서 cmd 를 돌린다 → 연 앱 이름.
/// 여는 프로그램은 macOS 의 open (시험에서는 HUDSON_FLEET_OPEN 으로 바꿔 창을 띄우지 않고 받은 인자만 본다)
fn open_in_terminal(app: &str, folder: &str, cmd: &[String], data_dir: &std::path::Path, tag: &str) -> Result<String, String> {
    let open = std::env::var("HUDSON_FLEET_OPEN").unwrap_or_else(|_| "/usr/bin/open".into());
    if app == "ghostty" {
        let g = ghostty_app().ok_or("Ghostty 가 깔려 있지 않아요")?;
        // macOS 의 Ghostty 는 명령으로 새 창을 열 수 없어 새 Ghostty 를 하나 띄운다 (open -na … --args)
        let st = clean_cmd(&open)
            .arg("-na")
            .arg(&g)
            .arg("--args")
            .arg(format!("--working-directory={folder}"))
            .arg("-e")
            .args(cmd)
            .status()
            .map_err(|e| format!("Ghostty 를 띄우지 못했어요: {e}"))?;
        return if st.success() { Ok("Ghostty".into()) } else { Err("Ghostty 를 띄우지 못했어요".into()) };
    }
    // 기본 터미널: .command 파일을 만들어 연다 (그 파일을 여는 앱 = 보통 Terminal, Finder 에서 바꿀 수 있음)
    let dir = data_dir.join("open");
    std::fs::create_dir_all(&dir).map_err(|e| format!("파일을 만들지 못했어요: {e}"))?;
    // 지난 것은 지운다 (하루 넘은 것)
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86400) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let name: String = tag.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    let file = dir.join(format!("{}.command", if name.is_empty() { "session".to_string() } else { name }));
    let line = cmd.iter().map(|w| sh_word(w)).collect::<Vec<_>>().join(" ");
    // 터미널 앱이 Claude Code 세션의 환경을 가진 채 켜져 있었으면 새 창도 그 환경을 물려받으므로 파일에서 한 번 더 지운다
    // (남으면 이어 연 Claude Code 가 자식 세션으로 여겨져 열린 세션 목록에 오르지 않음)
    let unset = fleet_core::runner::SESSION_VARS.join(" ");
    let body = format!("#!/bin/zsh -l\n# hudson-fleet [터미널로 옮기기]\nunset {unset}\ncd -- {} || exit 1\nclear\nexec {line}\n", sh_word(folder));
    std::fs::write(&file, body).map_err(|e| format!("파일을 만들지 못했어요: {e}"))?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700));
    }
    let st = clean_cmd(&open).arg(&file).status().map_err(|e| format!("터미널을 띄우지 못했어요: {e}"))?;
    if st.success() { Ok("기본 터미널".into()) } else { Err("터미널을 띄우지 못했어요".into()) }
}

#[derive(Deserialize)]
struct PickFolderBody {
    /// 처음 보여 줄 폴더 (없으면 홈)
    #[serde(default)]
    start: Option<String>,
}

/// [Finder에서 고르기]: Mac 의 폴더 고르기 창을 띄워 고른 폴더를 돌려준다 → {path} (취소하면 path 가 null)
async fn pick_folder(Json(b): Json<PickFolderBody>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            let start = b.start.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(expand).filter(|p| p.is_dir()).unwrap_or_else(|| expand("~"));
            // 폴더 이름은 인자로 넘겨 스크립트에 섞이지 않게. 취소(-128)면 빈 글
            let script = [
                "on run argv",
                "activate",
                "try",
                "set p to choose folder with prompt \"세션을 열 폴더를 고르세요\" default location (POSIX file (item 1 of argv))",
                "on error number -128",
                "return \"\"",
                "end try",
                "return POSIX path of p",
                "end run",
            ];
            let mut cmd = std::process::Command::new("osascript");
            for line in script {
                cmd.args(["-e", line]);
            }
            let out = cmd.arg(start.as_os_str()).output().map_err(|e| format!("폴더 고르기 창을 띄우지 못했어요: {e}"))?;
            // 고른 뒤 이 앱 창을 다시 앞으로 (Mac 앱으로 돌 때)
            if let Ok(exe) = std::env::current_exe()
                && let Some(bundle) = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app"))
            {
                let _ = std::process::Command::new("open").arg("-a").arg(bundle).status();
            }
            if !out.status.success() {
                return Err(format!("폴더 고르기 창 오류: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok(json!({ "path": if path.is_empty() { Value::Null } else { Value::from(path) } }))
        })
        .await,
    )
}

#[derive(Deserialize)]
struct TermIdBody {
    id: String,
}

/// 터미널 닫기 (그 안의 프로그램에 SIGHUP)
async fn term_close(State(st): S, Json(b): Json<TermIdBody>) -> Response {
    reply(st.terms.close(&b.id).map(|_| json!({ "ok": true })))
}

/// 터미널 화면을 붙인다 (웹소켓). 서버 → 화면: 바이너리 = 터미널 출력, 글 = {"t":"exit","code"} · {"t":"gone"} · {"t":"size","c","r"} (지금 크기, 바뀔 때마다) ·
/// {"t":"replay"} … {"t":"live"} (그 사이의 바이너리는 지난 출력을 다시 트는 것: 화면은 그 안의 터미널 질문에 답하지 않는다.
/// 답하면 프로그램이 기다리지 않던 답을 Esc 키 등으로 받아 버린다).
/// 화면 → 서버: {"t":"i","d":"키 입력"} · {"t":"r","c":열,"r":줄}
async fn term_ws(State(st): S, axum::extract::Query(q): axum::extract::Query<TermIdBody>, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| term_socket(st, q.id, socket))
}

/// 한 번에 묶어 보내는 출력의 크기 (이미 쌓인 것만 묶는다. 기다려서 모으지는 않는다)
const TERM_BATCH: usize = 128 * 1024;

/// 같은 터미널을 여러 화면(이 Mac 의 탭·다른 Mac)에서 볼 때 크기를 가진 연결: 마지막으로 진짜 키를 친 연결과 그때.
/// 그 연결이 이만큼 안에 친 적이 있으면 다른 연결의 크기 바꾸기는 받지 않는다 (다른 화면이 크기를 되찾아 가면
/// 프로그램이 키마다 두 크기로 번갈아 다시 그려 깜빡이고 출렁인다). 다른 연결이 진짜 키를 치면 그쪽이 갖고 그 크기로 바꾼다
const TERM_OWNER_HOLD: std::time::Duration = std::time::Duration::from_secs(30);
type TermOwners = std::sync::Mutex<HashMap<String, (u64, std::time::Instant)>>;
static TERM_OWNERS: std::sync::LazyLock<TermOwners> = std::sync::LazyLock::new(Default::default);
static TERM_CONN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 화면의 터미널이 스스로 보낸 것뿐인가 (사람이 친 키가 아님): 프로그램의 질문에 대한 답(커서 자리 CSI…R, 장치 속성 CSI?…c·CSI>…c,
/// 상태 CSI…n, 모드 CSI?…$y, 창 CSI…t, 키보드 방식 CSI?…u, 색·글꼴 OSC, DCS·APC 답), 창 초점(CSI I·CSI O), 마우스 보고(CSI<…M/m, CSI M + 3바이트).
/// 이런 것으로는 크기를 가져가지 않는다 (지켜보기만 하는 화면이 프로그램의 질문에 답하다 크기를 되찾지 않게)
fn auto_reply(d: &[u8]) -> bool {
    let mut i = 0;
    while i < d.len() {
        if d[i] != 0x1b || i + 1 >= d.len() {
            return false;
        }
        match d[i + 1] {
            b'[' => {
                let mut j = i + 2;
                // X10 마우스: CSI M 다음 세 바이트
                if d.get(j) == Some(&b'M') {
                    if j + 3 >= d.len() {
                        return false;
                    }
                    i = j + 4;
                    continue;
                }
                let start = j;
                while j < d.len() && (0x30..=0x3f).contains(&d[j]) {
                    j += 1;
                }
                let params = &d[start..j];
                while j < d.len() && (0x20..=0x2f).contains(&d[j]) {
                    j += 1;
                }
                let Some(&fin) = d.get(j) else { return false };
                let lead = params.first().copied();
                let ok = match fin {
                    b'R' | b't' | b'n' => true,
                    b'c' => matches!(lead, Some(b'?' | b'>' | b'=')),
                    b'u' | b'y' => lead == Some(b'?'),
                    b'I' | b'O' => params.is_empty(),
                    b'M' | b'm' => lead == Some(b'<'),
                    _ => false,
                };
                if !ok {
                    return false;
                }
                i = j + 1;
            }
            // OSC · DCS · APC: BEL 이나 ESC \ 까지
            b']' | b'P' | b'_' => {
                let mut j = i + 2;
                loop {
                    match d.get(j) {
                        None => return false,
                        Some(0x07) => break,
                        Some(0x1b) if d.get(j + 1) == Some(&b'\\') => {
                            j += 1;
                            break;
                        }
                        _ => j += 1,
                    }
                }
                i = j + 1;
            }
            _ => return false,
        }
    }
    !d.is_empty()
}

async fn term_socket(st: Arc<AppState>, id: String, socket: axum::extract::ws::WebSocket) {
    use axum::extract::ws::Message;
    use futures_util::{SinkExt, StreamExt};
    use tokio::sync::broadcast::error::{RecvError, TryRecvError};
    let exit_msg = |code: Option<i32>| Message::Text(json!({ "t": "exit", "code": code }).to_string().into());
    let size_msg = |c: u16, r: u16| Message::Text(json!({ "t": "size", "c": c, "r": r }).to_string().into());
    let (mut out, mut inp) = socket.split();
    let Some((buf, mut rx, info)) = st.terms.attach(&id) else {
        let _ = out.send(Message::Text(json!({ "t": "gone" }).to_string().into())).await;
        return;
    };
    // 지금 크기 먼저 (대화 보기의 거울이 같은 크기로 그려야 화면 글자를 바르게 읽는다)
    if out.send(size_msg(info.cols, info.rows)).await.is_err() {
        return;
    }
    let replay = |buf: Vec<u8>| [Message::Text(json!({ "t": "replay" }).to_string().into()), Message::Binary(buf.into()), Message::Text(json!({ "t": "live" }).to_string().into())];
    if !buf.is_empty() {
        for m in replay(buf) {
            if out.send(m).await.is_err() {
                return;
            }
        }
    }
    if !info.alive {
        let _ = out.send(exit_msg(info.code)).await;
    }
    // 키 입력·크기는 따로 읽는다: 출력을 보내느라(느린 중계 너머 화면) 기다리는 동안에도 친 글자가 바로 PTY 로 간다
    let (ist, iid) = (st.clone(), id.clone());
    let me = TERM_CONN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut input = tokio::spawn(async move {
        let mut sized = false;
        // 이 화면이 바라는 크기 (다른 화면이 크기를 갖고 있어 미뤄 둔 것 포함)
        let mut wanted: Option<(u16, u16)> = None;
        while let Some(Ok(msg)) = inp.next().await {
            let t = match msg {
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
            match v["t"].as_str() {
                Some("i") => {
                    if let Some(d) = v["d"].as_str() {
                        // 진짜 키면 이 화면이 크기를 갖는다 (다른 화면이 갖고 있었으면 이 화면 크기로 바꾼 뒤 보낸다)
                        if !auto_reply(d.as_bytes()) {
                            let took = {
                                let mut g = TERM_OWNERS.lock().unwrap_or_else(|e| e.into_inner());
                                g.insert(iid.clone(), (me, std::time::Instant::now())).map(|p| p.0) != Some(me)
                            };
                            if took && let Some((c, r)) = wanted {
                                let _ = ist.terms.resize(&iid, c, r);
                            }
                        }
                        let _ = ist.terms.write(&iid, d.as_bytes());
                    }
                }
                Some("r") => {
                    let (c, r) = (v["c"].as_u64().unwrap_or(0) as u16, v["r"].as_u64().unwrap_or(0) as u16);
                    if c > 0 && r > 0 {
                        wanted = Some((c, r));
                        // 다른 화면이 방금까지 치고 있었으면 그 크기를 그대로 둔다 (이 화면이 키를 치면 그때 바꾼다)
                        let held = TERM_OWNERS
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&iid)
                            .is_some_and(|(o, at)| *o != me && at.elapsed() < TERM_OWNER_HOLD);
                        if !held {
                            let _ = ist.terms.resize(&iid, c, r);
                            // 처음 붙은 화면은 크기를 맞춘 뒤 다시 그리게 한다 (지난 출력이 어긋나 보이지 않게)
                            if !sized {
                                sized = true;
                                ist.terms.redraw(&iid);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // 크기를 가진 화면이 닫히면 놓는다
        let mut g = TERM_OWNERS.lock().unwrap_or_else(|e| e.into_inner());
        if g.get(&iid).is_some_and(|(o, _)| *o == me) {
            g.remove(&iid);
        }
    });
    'conn: loop {
        let first = tokio::select! {
            m = rx.recv() => m,
            // 화면이 닫힘
            _ = &mut input => break,
        };
        // 이미 쌓인 출력도 기다리지 않고 함께: 잘게 오는 출력을 한 덩어리로 보내 중계 너머 화면이 따라오기 쉽게
        // (화면이 못 따라와 밀리면 화면을 지우고 처음부터 다시 그려야 한다)
        let mut items = vec![first];
        let mut bytes = 0usize;
        while bytes < TERM_BATCH && matches!(items.last(), Some(Ok(_))) {
            match rx.try_recv() {
                Ok(x) => {
                    if let TermOut::Data(d) = &x {
                        bytes += d.len();
                    }
                    items.push(Ok(x));
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Lagged(n)) => items.push(Err(RecvError::Lagged(n))),
                Err(TryRecvError::Closed) => items.push(Err(RecvError::Closed)),
            }
        }
        let mut data: Vec<u8> = Vec::new();
        for it in items {
            if let Ok(TermOut::Data(d)) = &it {
                data.extend_from_slice(d);
                continue;
            }
            if !data.is_empty() && out.send(Message::Binary(std::mem::take(&mut data).into())).await.is_err() {
                break 'conn;
            }
            match it {
                Ok(TermOut::Exit(code)) => {
                    let _ = out.send(exit_msg(code)).await;
                }
                Ok(TermOut::Size(c, r)) => {
                    if out.send(size_msg(c, r)).await.is_err() {
                        break 'conn;
                    }
                }
                // 화면이 너무 늦게 받아 출력이 밀렸다: 화면을 지우고 지난 출력부터 다시
                Err(RecvError::Lagged(_)) => {
                    let Some((buf, rx2, info)) = st.terms.attach(&id) else { break 'conn };
                    rx = rx2;
                    // 밀린 사이에 빠진 크기·끝남 알림도 처음 붙을 때처럼: 지금 크기 먼저, 프로그램이 끝났으면 끝남도
                    if out.send(size_msg(info.cols, info.rows)).await.is_err() {
                        break 'conn;
                    }
                    let mut all = b"\x1bc".to_vec();
                    all.extend_from_slice(&buf);
                    for m in replay(all) {
                        if out.send(m).await.is_err() {
                            break 'conn;
                        }
                    }
                    if !info.alive {
                        let _ = out.send(exit_msg(info.code)).await;
                    }
                }
                Err(RecvError::Closed) => break 'conn,
                Ok(TermOut::Data(_)) => {}
            }
        }
        if !data.is_empty() && out.send(Message::Binary(data.into())).await.is_err() {
            break;
        }
    }
    input.abort();
}

#[derive(Deserialize)]
struct MaybeSid {
    sid: Option<String>,
}

/// 입력창 / 자동완성: 그 세션에서 쓸 수 있는 명령 {commands: [{name, description, argumentHint, aliases}], terminal_only}
async fn host_commands(State(st): S, axum::extract::Query(q): axum::extract::Query<MaybeSid>) -> Json<Value> {
    Json(
        blocking(move || {
            let sid = q.sid.as_deref();
            if let Some(s) = sid.filter(|s| st.host.is_hosted(s)) {
                return json!(st.host.commands(Some(s)));
            }
            // 앱 터미널·끝난 세션: 그 폴더에서 받은 목록 (프로젝트 스킬 포함)
            let folder = sid
                .and_then(|s| st.live.cwd_of(s).or_else(|| st.terms.by_sid(s).map(|t| t.folder)))
                .unwrap_or_else(|| expand("~").to_string_lossy().into_owned());
            let c = st.host.commands_in(&folder);
            if c.commands.is_empty() { json!(st.host.commands(None)) } else { json!(c) }
        })
        .await,
    )
}

/// [새 세션] 창의 폴더 고르기: 앱 세션·열린 세션·최근 세션의 폴더 (있는 것만, 겹치면 하나)
#[derive(Deserialize)]
struct PathQuery {
    path: String,
}

/// 폴더의 git 정보 (새 세션 창이 폴더를 고를 때): 저장소인지·브랜치·바뀐 파일 수
async fn git_info(axum::extract::Query(q): axum::extract::Query<PathQuery>) -> Json<Value> {
    Json(blocking(move || {
        let p = q.path.trim();
        if p.is_empty() {
            return json!({ "git": false, "exists": false });
        }
        fleet_core::worktree::info(&expand(p))
    })
    .await)
}

/// 최근 폴더 (새 세션 창에서 다른 Mac 의 폴더를 고를 때 · Job 폴더): 열린 세션 → 앱 터미널 → 지난 세션 순.
/// worktree 로 연 세션의 임시 폴더(기록 폴더의 workspaces)는 빼고 원래 폴더만
async fn folders(State(st): S) -> Json<Value> {
    Json(
        blocking(move || {
            let ws = st.data_dir.join("workspaces");
            let mut out: Vec<String> = Vec::new();
            let mut add = |f: Option<&str>| {
                if let Some(f) = f.filter(|f| !f.is_empty() && std::path::Path::new(f).is_dir() && !std::path::Path::new(f).starts_with(&ws))
                    && !out.iter().any(|x| x == f)
                {
                    out.push(f.to_string());
                }
            };
            for h in st.host.list() {
                add(Some(&h.folder));
            }
            for t in st.terms.list() {
                add(Some(&t.folder));
            }
            for a in live_agents(&st.live) {
                add(a["cwd"].as_str());
            }
            for r in st.db.recent_sessions(80) {
                add(r["cwd"].as_str());
            }
            out.truncate(30);
            json!(out)
        })
        .await,
    )
}

/// 세션에 요청 창: 고를 수 있는 세션들과 새 세션
async fn request_preview(State(st): S, axum::extract::Query(q): axum::extract::Query<TaskQuery>) -> Response {
    reply(
        blocking(move || {
            let agents = live_agents(&st.live);
            let mut v = st.assigner.request_preview(q.task_id, &agents)?;
            // 세션마다 어디에 있나: term(앱 터미널, 그 터미널에 입력) · outside(앱 밖, 옮긴 뒤 입력) · closed(앱 터미널로 이어 엶)
            if let Some(list) = v["sessions"].as_array_mut() {
                for x in list.iter_mut() {
                    let sid = x["sid"].as_str().unwrap_or("").to_string();
                    let a = agents.iter().find(|a| a["sessionId"] == sid.as_str());
                    let (place, app) = match (term_for(&st.terms, &sid, a), a) {
                        (Some(_), _) => ("term", None),
                        (None, Some(a)) => ("outside", a["pid"].as_i64().and_then(|p| st.live.host_app(p)).or_else(|| (a["kind"] == "background").then(|| "뒤".to_string()))),
                        (None, None) => ("closed", None),
                    };
                    x["place"] = json!(place);
                    x["app"] = json!(app);
                }
            }
            Ok(v)
        })
        .await,
    )
}

#[derive(Deserialize)]
struct SessionRequest {
    task_id: i64,
    /// 요청할 세션. 없으면 새 세션
    sid: Option<String>,
    #[serde(default)]
    message: String,
    /// 띄울 세션의 모델·effort (비우면 그대로)
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    /// 앱 밖에서 열린 세션이면: "move" 를 주면 앱 터미널로 옮긴 뒤 요청한다 (안 주면 물어보라고 need: outside 로 답함)
    #[serde(default)]
    outside: Option<String>,
}

/// 세션에 요청 — 늘 앱 터미널에서: 앱 터미널에 열린 세션은 그 터미널에 입력, 끝난 세션은 앱 터미널로 이어 열고 첫 마디로,
/// 앱 밖에서 열린 세션은 (사람이 고르면) 앱 터미널로 옮긴 뒤, 새 세션은 그 일의 폴더에 앱 터미널을 새로 띄워서
async fn request_session(State(st): S, Json(b): Json<SessionRequest>) -> Response {
    reply(
        blocking(move || {
            let sid = b.sid.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let (folder, prompt) = st.assigner.request_plan(b.task_id, sid, &b.message)?;
            let agents = live_agents(&st.live);
            let (kind, target, term) = match sid {
                Some(sid) => {
                    let a = agents.iter().find(|a| a["sessionId"] == sid);
                    match (term_for(&st.terms, sid, a), a) {
                        (Some(t), _) => {
                            type_into(&st, &t, &prompt)?;
                            ("term", sid.to_string(), t.id)
                        }
                        (None, Some(a)) => {
                            if b.outside.as_deref() != Some("move") {
                                let app = a["pid"].as_i64().and_then(|p| st.live.host_app(p)).or_else(|| (a["kind"] == "background").then(|| "뒤".to_string()));
                                return Ok(json!({ "need": "outside", "app": app, "movable": movable(&st.live, a) }));
                            }
                            let r = move_to_term(&st, sid, Some(prompt))?;
                            ("move", sid.to_string(), r["id"].as_str().unwrap_or("").to_string())
                        }
                        (None, None) => {
                            let r = open_term(&st, &TermStartBody { resume: Some(sid.to_string()), text: Some(prompt), model: b.model.clone(), effort: b.effort.clone(), ..Default::default() })?;
                            ("continue", sid.to_string(), r["id"].as_str().unwrap_or("").to_string())
                        }
                    }
                }
                None => {
                    let r = open_term(&st, &TermStartBody { folder: Some(folder.clone()), text: Some(prompt), model: b.model.clone(), effort: b.effort.clone(), ..Default::default() })?;
                    ("new", r["sid"].as_str().unwrap_or("").to_string(), r["id"].as_str().unwrap_or("").to_string())
                }
            };
            let id = st.assigner.record_request(b.task_id, Some(&target), &folder, kind, &b.message)?;
            Ok(json!({ "id": id, "sid": target, "kind": kind, "folder": folder, "term": term }))
        })
        .await,
    )
}

/// 맡긴 일을 앱 터미널에서 이어 하기: 그 실행의 대화를 앱 터미널로 열고(claude --resume), 맡긴 일은 그만둔다.
/// 복사본에서 하던 일이면 바뀐 내용을 원래 폴더에 넣고 원래 폴더에서 이어 연다 (넣지 못하면 확인 대기로 되돌리고 알린다).
/// 그때부터는 세션에 요청한 것처럼 그 세션이 작업 기록을 닫는다
async fn assignment_takeover(State(st): S, Path(id): Path<i64>) -> Response {
    reply(
        blocking(move || {
            let a = st.assigner.detail(id)?;
            let a = if a["assignment"].is_object() { a["assignment"].clone() } else { a };
            let task_id = a["task_id"].as_i64().ok_or("맡긴 일의 작업을 찾지 못했어요")?;
            let run = a["run_id"].as_i64().and_then(|r| st.db.get(r)).ok_or("맡긴 일의 실행을 찾지 못했어요")?;
            let sid = run.session_id.clone().ok_or("그 실행의 대화가 아직 없어요 (막 시작했으면 잠시 뒤에 다시)")?;
            // 열 수 있는지 먼저 본다: 못 열면 맡긴 일은 그대로 둔다
            if st.live.cwd_of(&sid).is_none() {
                return Err("그 실행의 대화 기록을 찾지 못했어요. 진행 기록에서 확인해 주세요".into());
            }
            st.assigner.begin_handover(id)?;
            // 실행(claude -p)이 끝나고 열린 세션 목록에서 빠질 때까지 기다린다: 아직 보이면 "이미 열린 세션" 으로 못 연다
            for _ in 0..24 {
                st.live.refresh();
                let ended = st.db.get(run.id).is_none_or(|r| r.status != "running");
                if ended && !live_agents(&st.live).iter().any(|s| s["sessionId"] == sid.as_str()) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            let (origin, brought) = st.assigner.finish_handover(id)?;
            let moved = match &brought {
                Some(files) => format!(
                    "\n앞 대화는 프로젝트 복사본 폴더에서 했어요. {}이제부터 이 폴더({origin})에서 이어 하세요. 앞 대화에 나온 복사본 경로는 이 폴더의 같은 경로로 바꿔 읽으세요.",
                    if files.is_empty() { String::new() } else { format!("그때 바꾼 파일 {}개는 이제 이 폴더에 들어 있어요. ", files.len()) }
                ),
                None => String::new(),
            };
            let text = format!(
                "[hudson-fleet] 사람이 이 일(작업 #{task_id})을 앱 터미널에서 이어서 해요. 앞에서 하던 대로 이어 가되, 사람이 묻거나 답하면 따라 주세요.{moved}\n                 이제는 작업 기록 도구(mcp__hudson-fleet__*)를 써도 돼요: 끝나면 task_update(id={task_id}, status=\"done\") 로 닫고, 끝내지 못하면 stopped 로 이유를 적어 주세요."
            );
            let folder = brought.is_some().then(|| origin.clone());
            let r = open_term(&st, &TermStartBody { resume: Some(sid.clone()), folder, text: Some(text), ..Default::default() })?;
            st.assigner.record_request(task_id, Some(&sid), &origin, "takeover", "")?;
            Ok(json!({ "sid": sid, "term": r["id"] }))
        })
        .await,
    )
}

/// 맡긴 일의 복사본 폴더를 Finder 로 연다 (DB 에 적힌 그 맡긴 일의 복사본만)
async fn assignment_open(State(st): S, Path(id): Path<i64>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            let dir = st.assigner.copy_dir(id)?;
            match std::process::Command::new("open").arg(&dir).status() {
                Ok(s) if s.success() => Ok(json!({ "ok": true, "dir": dir })),
                Ok(s) => Err(format!("열지 못했어요 ({s})")),
                Err(e) => Err(format!("열지 못했어요: {e}")),
            }
        })
        .await,
    )
}

/// 작업 기록 도구(MCP)가 부르는 길: {op, sid, …} → records::agent_task. MCP 는 DB 를 직접 열지 않고 여기로 보낸다
async fn agent_task(State(st): S, Json(b): Json<Value>) -> Response {
    match blocking(move || {
        let mut v = st.db.agent_task(&b)?;
        // 일을 시작할 때마다 그 세션에 연결된 도우미를 답에 붙인다: 세션이 시작된 뒤에 붙인 도우미도 훅 없이 알게
        // (MCP 는 task_start 답을 그대로 Claude 에게 보여 주므로, 이미 열린 세션의 예전 MCP 로도 통한다)
        if b["op"] == "start" {
            if let (Some(sid), Some(o)) = (b["sid"].as_str(), v.as_object_mut()) {
                if let Some(n) = mcp::helpers_note_text(&helper::view(&st, sid)) {
                    o.insert("helpers".into(), json!(n));
                }
            }
        }
        Ok::<Value, String>(v)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

/// 앱이 꺼져 있던 동안 MCP 가 들고 있다가 끝내 보내지 못한 기록(기록 폴더 outbox/mcp-<pid>.jsonl)을 넣는다.
/// 그 MCP 가 아직 살아 있으면 스스로 보내므로 건드리지 않는다. 줄마다 {payload, temp}: temp 는 그때 준 임시 번호(음수)
fn import_outbox(st: &AppState) {
    let dir = st.data_dir.join("outbox");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let Some(pid) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("mcp-")).and_then(|p| p.parse::<i64>().ok()) else { continue };
        if fleet_core::live::alive(pid) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut map: HashMap<i64, i64> = HashMap::new();
        let mut done = 0;
        for line in text.lines() {
            let Ok(item) = serde_json::from_str::<Value>(line) else { continue };
            let mut payload = item["payload"].clone();
            if let Some(id) = payload["id"].as_i64().filter(|i| *i < 0) {
                match map.get(&id) {
                    Some(real) => payload["id"] = json!(real),
                    None => continue, // 임시 번호의 작업을 못 넣었으면 그 뒤 고치기도 건너뛴다
                }
            }
            // 붙는 프로젝트도 임시 번호(꺼진 동안 project_save 로 만든 것)면 진짜 번호로. 그 프로젝트를 못 넣었으면 프로젝트 없이 넣는다
            if let Some(p) = payload["project"].as_i64().filter(|p| *p < 0) {
                payload["project"] = map.get(&p).map_or(Value::Null, |real| json!(real));
            }
            match st.db.agent_task(&payload) {
                Ok(r) => {
                    done += 1;
                    if let (Some(t), Some(real)) = (item["temp"].as_i64(), r["id"].as_i64()) {
                        map.insert(t, real);
                    }
                }
                Err(e) => eprintln!("보낼 함의 기록 하나를 넣지 못함: {e}"),
            }
        }
        let _ = std::fs::remove_file(&path);
        if done > 0 {
            eprintln!("앱이 꺼져 있던 동안의 작업 기록 {done}개를 넣음 ({})", path.display());
        }
    }
}

/// 앱 설정: 기록 보관 기간, 지금 쌓인 양, 마지막 정리
async fn settings_get(State(st): S) -> Json<Value> {
    Json(blocking(move || settings_json(&st)).await)
}

fn settings_json(st: &AppState) -> Value {
    let s = fleet_core::retention::load(&st.data_dir);
    json!({
        "retention_days": s.retention_days,
        "choices": fleet_core::retention::CHOICES,
        "usage_bytes": fleet_core::retention::usage(&st.data_dir),
        "last": s.last,
    })
}

#[derive(Deserialize)]
struct SettingsBody {
    retention_days: u32,
}

/// 기록 보관 기간을 바꾸고 바로 한 번 정리한다
async fn settings_set(State(st): S, Json(b): Json<SettingsBody>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            if !fleet_core::retention::CHOICES.contains(&b.retention_days) {
                return Err("고를 수 있는 기간이 아니에요".into());
            }
            let mut s = fleet_core::retention::load(&st.data_dir);
            s.retention_days = b.retention_days;
            fleet_core::retention::save(&st.data_dir, &s)?;
            let pruned = fleet_core::retention::run(&st.db, &st.runner, &st.data_dir, fleet_core::now());
            let mut out = settings_json(&st);
            out["pruned"] = json!(pruned);
            Ok(out)
        })
        .await,
    )
}

#[derive(Deserialize)]
struct PreviewQuery {
    days: u32,
}

/// 이 기간으로 바꾸면 지금 지워질 것 (실행 수, 양). 지우지는 않는다
async fn retention_preview(State(st): S, axum::extract::Query(q): axum::extract::Query<PreviewQuery>) -> Json<Value> {
    Json(blocking(move || {
        let p = fleet_core::retention::plan(&st.db, &st.runner, q.days, fleet_core::now());
        json!({ "runs": p.runs.len(), "bytes": p.bytes })
    })
    .await)
}

async fn assignments(State(st): S) -> Json<Value> {
    Json(json!(blocking(move || st.assigner.active()).await))
}

async fn assignment_detail(State(st): S, Path(id): Path<i64>) -> Response {
    reply(blocking(move || st.assigner.detail(id)).await)
}

#[derive(Deserialize)]
struct DecideRequest {
    /// approve · return · cancel
    action: String,
    feedback: Option<String>,
}

async fn assignment_decide(State(st): S, Path(id): Path<i64>, Json(b): Json<DecideRequest>) -> Response {
    reply(blocking(move || st.assigner.decide(id, &b.action, b.feedback.as_deref())).await)
}

// ── 결과물 ──

/// 실행 하나의 결과물들. 결과물마다 같은 Job·같은 경로의 다른 버전 목록을 붙인다.
fn artifacts_with_versions(st: &AppState, run_id: i64) -> Vec<Value> {
    st.db
        .artifacts_for_run(run_id)
        .into_iter()
        .map(|a| {
            let versions = st.db.versions(&a.job_id, &a.path);
            let mut v = serde_json::to_value(&a).unwrap_or(Value::Null);
            if let Value::Object(m) = &mut v {
                m.insert("versions".into(), json!(versions));
            }
            v
        })
        .collect()
}

async fn run_artifacts(State(st): S, Path(id): Path<i64>) -> Json<Value> {
    Json(json!({ "artifacts": artifacts_with_versions(&st, id) }))
}

/// 결과물 파일 그대로. HTML 은 앱과 다른 출처(opaque origin)로 떼어 띄우도록 sandbox 를 건다:
/// 일꾼이 만든 페이지가 이 서버의 API 를 부르거나 앱 화면을 건드리지 못한다.
async fn artifact_raw(State(st): S, Path(id): Path<i64>) -> Response {
    let Some(a) = st.db.artifact(id) else {
        return err(StatusCode::NOT_FOUND, "그런 결과물이 없습니다");
    };
    let file = st.runner.artifact_file(&a);
    match blocking(move || std::fs::read(file)).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, fleet_core::artifact::content_type(&a.path)),
                (header::CONTENT_SECURITY_POLICY, "sandbox allow-scripts"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => err(StatusCode::NOT_FOUND, &format!("결과물 파일을 읽지 못했습니다: {e}")),
    }
}

#[derive(Deserialize)]
struct OpenRequest {
    /// app: 기본 앱으로 열기 · finder: Finder 에서 보기
    how: String,
}

/// 결과물을 이 Mac 의 기본 앱으로 열거나 Finder 에서 보여 준다 (모아 둔 복사본).
async fn artifact_open(State(st): S, Path(id): Path<i64>, Json(req): Json<OpenRequest>) -> Response {
    let Some(a) = st.db.artifact(id) else {
        return err(StatusCode::NOT_FOUND, "그런 결과물이 없습니다");
    };
    let file = st.runner.artifact_file(&a);
    if !file.is_file() {
        return err(StatusCode::NOT_FOUND, "결과물 파일이 없습니다");
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if req.how == "finder" {
            cmd.arg("-R");
        }
        match cmd.arg(&file).status() {
            Ok(s) if s.success() => Json(json!({ "ok": true })).into_response(),
            Ok(s) => err(StatusCode::INTERNAL_SERVER_ERROR, &format!("열지 못했습니다 ({s})")),
            Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &format!("열지 못했습니다: {e}")),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = req;
        err(StatusCode::NOT_IMPLEMENTED, &format!("이 컴퓨터에서는 직접 열어 주세요: {}", file.display()))
    }
}

// ── 현황·작업 기록·PARA (기존 hudson-fleet 에서 옮김) ──

/// 오래 걸릴 수 있는 일(claude agents, 대화 기록 읽기)은 따로 돌린다
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.expect("작업이 멈췄습니다")
}

// ── 확장 관리: 에이전트마다 들인 플러그인·스킬·MCP (ext.rs) ──

async fn extensions_list(axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Json<Value> {
    let fresh = q.get("fresh").is_some_and(|v| v == "1");
    Json(blocking(move || ext::list(fresh)).await)
}

async fn extensions_skill(axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    match blocking(move || ext::skill_text(&path)).await {
        Ok(t) => Json(json!({ "text": t })).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

async fn extensions_action(Json(b): Json<Value>) -> Response {
    match blocking(move || ext::act(&b)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

// ── GitHub: 프로젝트·세션 폴더의 저장소마다 열린 PR·이슈 (github.rs) ──

/// 저장소를 찾을 폴더들: 프로젝트의 코드 폴더 → 열린 세션 폴더 → 앱 터미널 폴더
fn github_sources(st: &AppState) -> Vec<github::Source> {
    let mut out: Vec<github::Source> = st.db.project_folders().into_iter().map(|(id, name, folder)| github::Source { folder, project: Some((id, name)) }).collect();
    for a in live_agents(&st.live) {
        if let Some(cwd) = a["cwd"].as_str() {
            out.push(github::Source { folder: cwd.to_string(), project: None });
        }
    }
    for t in st.terms.list() {
        out.push(github::Source { folder: t.folder.clone(), project: None });
    }
    out
}

async fn github_view(State(st): S, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Json<Value> {
    let fresh = q.get("fresh").is_some_and(|v| v == "1");
    Json(
        blocking(move || {
            let mut v = github::overview(fresh, github_sources(&st));
            v["flow"] = github::login_status();
            v
        })
        .await,
    )
}

/// 앱으로 GitHub 로그인 시작 → `{phase:"wait", code, uri, left}`. github.com 에서 코드를 넣고 [Authorize] 하면 서버가 뒤에서 마친다
async fn github_login_start() -> Response {
    match blocking(github::login_start).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}
async fn github_login_status() -> Json<Value> {
    Json(github::login_status())
}
async fn github_login_cancel() -> Json<Value> {
    github::login_cancel();
    Json(github::login_status())
}
/// 앱 로그인 지우기 (키체인의 토큰)
async fn github_logout() -> Response {
    done(blocking(github::logout).await)
}

/// 이슈를 작업으로 가져오기 `{repo, number, title, labels?, url?, project?}` → `{id, existed}` (같은 이슈는 한 번만)
async fn github_issue_task(State(st): S, Json(b): Json<Value>) -> Response {
    let r = blocking(move || {
        let repo = b["repo"].as_str().filter(|r| github::parse_remote(&format!("https://github.com/{r}")).as_deref() == Some(*r)).ok_or("저장소 확인")?.to_string();
        let number = b["number"].as_i64().filter(|n| *n > 0).ok_or("이슈 번호 확인")?;
        let title = b["title"].as_str().filter(|t| !t.trim().is_empty()).ok_or("이슈 제목 확인")?;
        let text = github::issue_text(&repo, number, title);
        let prefix = format!("[{repo}#{number}]");
        if let Some(id) = st.db.task_with_prefix(&prefix) {
            return Ok(json!({ "id": id, "existed": true }));
        }
        let labels: Vec<String> = b["labels"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let tag = json!(github::issue_tag(&labels));
        let url = b["url"].as_str().filter(|u| u.starts_with("https://github.com/")).map(String::from).unwrap_or_else(|| format!("https://github.com/{repo}/issues/{number}"));
        let details = json!([format!("GitHub 이슈 {url}")]);
        let project = b["project"].as_i64().filter(|p| *p > 0);
        if st.db.my_title(github::ISSUE_SID).is_none() {
            let _ = st.db.set_title(github::ISSUE_SID, "GitHub 에서 가져온 일");
        }
        let id = st.db.add_task(github::ISSUE_SID, &fleet_core::records::cut(&text, 160), "human", Some(&tag), Some(&details), project)?;
        Ok::<Value, String>(json!({ "id": id, "existed": false }))
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

fn done(r: Result<(), String>) -> Response {
    match r {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

/// 현황 그림: 프로젝트(폴더) → 세션 → 서브에이전트
async fn live_graph(State(st): S) -> Json<Value> {
    Json(
        blocking(move || {
            let mut g = st.live.graph(&st.db);
            let agents = live_agents(&st.live);
            // Codex 앱 터미널은 Claude Code 세션 목록에 없으므로 따로 더한다 (폴더 칸과 함께)
            if let Some(nodes) = g["nodes"].as_array_mut() {
                for t in st.terms.list().into_iter().filter(|t| t.alive && (t.agent == "codex" || t.agent == "agy")) {
                    let pkey = format!("p:{}", t.folder);
                    if !nodes.iter().any(|n| n["id"] == pkey.as_str()) {
                        let label = std::path::Path::new(&t.folder).file_name().and_then(|n| n.to_str()).unwrap_or(&t.folder).to_string();
                        nodes.push(json!({ "type": "project", "label": label, "bgId": null, "id": pkey }));
                    }
                    let sid = t.sid.clone().unwrap_or_default();
                    let title = if t.agent == "agy" { agy_title(&st, &sid, &t) } else { codex_title(&st, &sid, &t) };
                    let status = match screen_group(&st, &t, "idle") { "wait" => "waiting", "work" => "busy", _ => "idle" };
                    nodes.push(json!({
                        "type": "session", "id": format!("s:{sid}"), "sessionId": t.sid, "kind": "interactive",
                        "status": status, "cwd": t.folder, "app": TERM_APP, "title": title, "label": title, "agent": t.agent,
                    }));
                }
            }
            if let Some(nodes) = g["nodes"].as_array_mut() {
                for n in nodes.iter_mut().filter(|n| n["type"] == "session") {
                    let sid = n["sessionId"].as_str().unwrap_or("").to_string();
                    let a = agents.iter().find(|a| a["sessionId"] == sid.as_str());
                    // 현황 카드 우클릭 [세션 닫기]를 띄울지
                    n["closable"] = json!(closable(&st, &sid, a));
                    if n["agent"].is_null() {
                        n["agent"] = json!("claude");
                    }
                    // 앱 터미널에서 도는 세션은 "앱 터미널"로, 메뉴가 떠 있으면 입력 대기로
                    if let Some(t) = term_for(&st.terms, &sid, a) {
                        n["app"] = json!(TERM_APP);
                        let screen = st.terms.screen_text(&t.id);
                        if n["status"] == "idle" && menu_on_screen(&screen) {
                            n["status"] = json!("waiting");
                        }
                        // 바로 답하기: 화면에 뜬 메뉴 (현황 카드에서 고른다). 메뉴가 떠 있으면 일하는 중이라고 알려도 입력 대기
                        if let Some(m) = fleet_core::menu::parse(&screen) {
                            n["menu"] = json!(m);
                            n["status"] = json!("waiting");
                        }
                    }
                }
            }
            g
        })
        .await,
    )
}

#[derive(Deserialize)]
struct SidQuery {
    sid: String,
}

// ── 세션이 만들거나 고친 파일 ──

/// 세션이 만들거나 고친 파일, 최근 것부터. Claude Code 는 대화 기록의 파일 도구(Write·Edit…), Codex 는 대화의 파일 바꾸기·그림.
/// 그리고 명령으로 만든 파일(영상 등)을 위해, 세션이 일한 동안 그 세션 폴더에서 바뀐 파일을 더한다 (src "folder", 20초 동안 기억)
fn session_touches(st: &AppState, sid: &str) -> Vec<fleet_core::live::Touch> {
    use fleet_core::live::Touch;
    static FOLDER: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, Vec<Touch>)>>> = std::sync::OnceLock::new();
    let codex = st.terms.by_sid(sid).filter(|t| t.agent == "codex");
    let mut list = match &codex {
        Some(t) => codex_touches(st, t),
        None => st.live.files_of(sid),
    };
    let now = fleet_core::now();
    let cache = FOLDER.get_or_init(Default::default);
    let cached = cache.lock().unwrap_or_else(|e| e.into_inner()).get(sid).filter(|(at, _)| at.elapsed().as_secs() < 20).map(|(_, v)| v.clone());
    let found = cached.unwrap_or_else(|| {
        // 세션이 일한 때: Codex 는 터미널을 띄운 때부터 지금까지, Claude Code 는 대화 기록의 첫~마지막 시각(끝나고 2분까지)
        let span = match &codex {
            Some(t) => Some((t.folder.clone(), t.started_at, now)),
            None => st.live.cwd_of(sid).zip(st.live.window_of(sid)).map(|(f, (a, b))| (f, a, (b + 120).min(now))),
        };
        let v = span.map(|(f, a, b)| fleet_core::live::folder_changes(std::path::Path::new(&f), a, b, 200)).unwrap_or_default();
        cache.lock().unwrap_or_else(|e| e.into_inner()).insert(sid.to_string(), (std::time::Instant::now(), v.clone()));
        v
    });
    for t in found {
        if !list.iter().any(|x| x.path == t.path) {
            list.push(t);
        }
    }
    let key = |t: &Touch| t.at.get(..19).unwrap_or(&t.at).to_string();
    list.sort_by_key(|t| std::cmp::Reverse(key(t)));
    list
}

fn codex_touches(st: &AppState, t: &TermInfo) -> Vec<fleet_core::live::Touch> {
    use fleet_core::live::Touch;
    let Some(program) = which("codex") else { return Vec::new() };
    let Some(thread) = codex_thread(st, t) else { return Vec::new() };
    let Ok(turns) = st.codex.turns(&program, &thread, 50) else { return Vec::new() };
    let mut out: Vec<Touch> = Vec::new();
    // 차례는 오래된 것부터 온다: 나중 것이 시각을 덮는다
    for turn in &turns {
        let at = fleet_core::records::iso_utc(turn["startedAt"].as_i64().unwrap_or(0));
        for item in turn["items"].as_array().into_iter().flatten() {
            let found: Vec<(String, &'static str)> = match item["type"].as_str() {
                Some("fileChange") if !matches!(item["status"].as_str(), Some("failed" | "declined")) => item["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        let kind = match c["kind"]["type"].as_str() {
                            Some("add") => "new",
                            Some("delete") => return None,
                            _ => "edit",
                        };
                        Some((c["path"].as_str()?.to_string(), kind))
                    })
                    .collect(),
                Some("imageGeneration") => item["savedPath"].as_str().filter(|p| !p.is_empty()).map(|p| vec![(p.to_string(), "new")]).unwrap_or_default(),
                _ => Vec::new(),
            };
            for (p, kind) in found {
                let p = if std::path::Path::new(&p).is_absolute() { p } else { std::path::Path::new(&t.folder).join(&p).to_string_lossy().into_owned() };
                match out.iter_mut().find(|o| o.path == p) {
                    Some(o) => {
                        o.at = at.clone();
                        if o.kind != "new" {
                            o.kind = kind;
                        }
                    }
                    None => out.push(Touch { path: p, kind, at: at.clone(), src: "tool" }),
                }
            }
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

/// 그 세션이 만들거나 고친 파일 목록 (확인했는지, 지금 있는지·크기·보기 종류)
async fn session_files(State(st): S, axum::extract::Query(q): axum::extract::Query<SidQuery>) -> Response {
    if !fleet_core::records::valid_sid(&q.sid) {
        return err(StatusCode::BAD_REQUEST, "세션 번호가 올바르지 않아요");
    }
    Json(blocking(move || {
        let seen = st.db.seen_files(&q.sid);
        let files: Vec<Value> = session_touches(&st, &q.sid)
            .into_iter()
            .map(|t| {
                let p = std::path::Path::new(&t.path);
                let meta = std::fs::metadata(p).ok().filter(|m| m.is_file());
                json!({
                    "path": t.path, "kind": t.kind, "at": t.at, "src": t.src,
                    "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    "dir": p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
                    "exists": meta.is_some(), "size": meta.map(|m| m.len()),
                    "type": fleet_core::artifact::kind_of(&t.path),
                    "seen": seen.get(&t.path) == Some(&t.at),
                })
            })
            .collect();
        let unseen = files.iter().filter(|f| f["exists"] == true && f["seen"] == false).count();
        json!({ "total": files.len(), "unseen": unseen, "files": files })
    })
    .await)
    .into_response()
}

/// 그 세션이 만들거나 고친 파일인지 (목록에 있는 경로만 열어 준다)
fn touched(st: &AppState, sid: &str, path: &str) -> Option<fleet_core::live::Touch> {
    if !fleet_core::records::valid_sid(sid) {
        return None;
    }
    session_touches(st, sid).into_iter().find(|t| t.path == path)
}

#[derive(Deserialize)]
struct SessFileQuery {
    sid: String,
    path: String,
}

/// 파일 그대로 (그 세션이 만들거나 고친 파일만, HTML 은 떼어 띄우는 머리글).
/// 통째로는 30MB 까지, 일부분(Range: 영상·소리를 앞뒤로 옮길 때 브라우저가 보냄)은 크기와 관계없이 한 번에 8MB 까지
async fn session_file_raw(State(st): S, headers: axum::http::HeaderMap, axum::extract::Query(q): axum::extract::Query<SessFileQuery>) -> Response {
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(String::from);
    let r = blocking(move || -> Result<(Vec<u8>, &'static str, Option<(u64, u64, u64)>), (StatusCode, String)> {
        use std::io::{Read, Seek, SeekFrom};
        touched(&st, &q.sid, &q.path).ok_or((StatusCode::NOT_FOUND, "이 세션이 만들거나 고친 파일이 아니에요".into()))?;
        let meta = std::fs::metadata(&q.path).ok().filter(|m| m.is_file()).ok_or((StatusCode::NOT_FOUND, "파일이 없어요 (지워졌거나 옮겨졌어요)".into()))?;
        let len = meta.len();
        let ct = fleet_core::artifact::content_type(&q.path);
        // bytes=start-end · bytes=start- · bytes=-n (끝에서 n)
        if let Some(spec) = range.as_deref().and_then(|r| r.strip_prefix("bytes=")).and_then(|r| r.split(',').next()) {
            let (a, b) = spec.split_once('-').unwrap_or((spec, ""));
            let (start, end) = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
                (Some(s), Some(e)) => (s, e.min(len.saturating_sub(1))),
                (Some(s), None) => (s, len.saturating_sub(1)),
                (None, Some(n)) => (len.saturating_sub(n), len.saturating_sub(1)),
                _ => (0, len.saturating_sub(1)),
            };
            if len == 0 || start > end || start >= len {
                return Err((StatusCode::RANGE_NOT_SATISFIABLE, "범위가 파일 밖이에요".into()));
            }
            let end = end.min(start + 8 * 1024 * 1024 - 1);
            let mut f = std::fs::File::open(&q.path).map_err(|e| (StatusCode::NOT_FOUND, format!("읽지 못했어요: {e}")))?;
            f.seek(SeekFrom::Start(start)).map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))?;
            let mut buf = vec![0u8; (end - start + 1) as usize];
            f.read_exact(&mut buf).map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))?;
            return Ok((buf, ct, Some((start, end, len))));
        }
        if len > 30 * 1024 * 1024 {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "30MB 넘는 파일은 기본 앱으로 열어 주세요".into()));
        }
        let bytes = std::fs::read(&q.path).map_err(|e| (StatusCode::NOT_FOUND, format!("읽지 못했어요: {e}")))?;
        Ok((bytes, ct, None))
    })
    .await;
    match r {
        Ok((bytes, ct, part)) => {
            let mut res = (
                [
                    (header::CONTENT_TYPE, ct),
                    (header::CONTENT_SECURITY_POLICY, "sandbox allow-scripts"),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                    (header::CACHE_CONTROL, "no-store"),
                    (header::ACCEPT_RANGES, "bytes"),
                ],
                bytes,
            )
                .into_response();
            if let Some((s, e, len)) = part {
                *res.status_mut() = StatusCode::PARTIAL_CONTENT;
                if let Ok(v) = header::HeaderValue::from_str(&format!("bytes {s}-{e}/{len}")) {
                    res.headers_mut().insert(header::CONTENT_RANGE, v);
                }
            }
            res
        }
        Err((code, msg)) => err(code, &msg),
    }
}

#[derive(Deserialize)]
struct SessFileOpen {
    sid: String,
    path: String,
    /// app: 기본 앱으로 열기 · finder: Finder 에서 그 파일이 있는 폴더를 열고 파일을 고른다
    how: String,
}

async fn session_file_open(State(st): S, Json(b): Json<SessFileOpen>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            touched(&st, &b.sid, &b.path).ok_or("이 세션이 만들거나 고친 파일이 아니에요")?;
            let p = std::path::Path::new(&b.path);
            let mut cmd = std::process::Command::new("open");
            match (b.how.as_str(), p.is_file()) {
                ("app", true) => {
                    cmd.arg(p);
                }
                ("finder", true) => {
                    cmd.arg("-R").arg(p);
                }
                // 파일이 없으면 남아 있는 폴더라도 연다
                ("finder", false) => match p.parent().filter(|d| d.is_dir()) {
                    Some(d) => {
                        cmd.arg(d);
                    }
                    None => return Err("파일도 폴더도 없어요 (지워졌거나 옮겨졌어요)".into()),
                },
                _ => return Err("파일이 없어요 (지워졌거나 옮겨졌어요)".into()),
            }
            match cmd.status() {
                Ok(s) if s.success() => Ok(json!({ "ok": true })),
                Ok(s) => Err(format!("열지 못했어요 ({s})")),
                Err(e) => Err(format!("열지 못했어요: {e}")),
            }
        })
        .await,
    )
}

#[derive(Deserialize)]
struct SessFilesSeen {
    sid: String,
    /// 확인한 파일들 (없으면 지금 목록 전부)
    #[serde(default)]
    paths: Option<Vec<String>>,
}

/// 파일을 확인했다고 적는다 (그 파일의 지금 시각으로: 그 뒤에 또 고치면 다시 미확인)
async fn session_files_seen(State(st): S, Json(b): Json<SessFilesSeen>) -> Response {
    reply(
        blocking(move || -> Result<Value, String> {
            if !fleet_core::records::valid_sid(&b.sid) {
                return Err("세션 번호가 올바르지 않아요".into());
            }
            let items: Vec<(String, String)> = session_touches(&st, &b.sid)
                .into_iter()
                .filter(|t| b.paths.as_ref().is_none_or(|ps| ps.contains(&t.path)))
                .map(|t| (t.path, t.at))
                .collect();
            st.db.mark_files_seen(&b.sid, &items);
            Ok(json!({ "seen": items.len() }))
        })
        .await,
    )
}

/// 세션 옆 칸: 프로세스 줄기, 대화 요약, 작업 목록
async fn session_detail(State(st): S, axum::extract::Query(q): axum::extract::Query<SidQuery>) -> Json<Value> {
    Json(blocking(move || st.live.session_detail(&st.db, &q.sid)).await)
}

#[derive(Deserialize)]
struct TitleRequest {
    sid: String,
    title: String,
}

/// 이름 바꾸기: Claude Code 의 세션 이름을 바꾼다 (끝난 세션만). 이 앱도 그 이름을 그대로 보여 준다
async fn set_title(State(st): S, Json(b): Json<TitleRequest>) -> Response {
    let r = blocking(move || -> Result<Value, String> {
        let agent = live_agents(&st.live).into_iter().find(|s| s["sessionId"] == b.sid.as_str());
        // 앱 안 터미널: /rename 을 대신 친다
        if let Some(t) = term_for(&st.terms, &b.sid, agent.as_ref()) {
            let title = b.title.split_whitespace().collect::<Vec<_>>().join(" ");
            if title.is_empty() {
                return Err("새 이름을 적어 주세요".into());
            }
            // 셸 터미널: 셸에 글을 치면 명령이 되므로 이 앱의 이름으로만
            if t.agent == "shell" {
                st.db.set_title(&b.sid, &title)?;
                return Ok(json!({ "title": title, "via": "app" }));
            }
            type_into(&st, &t, &format!("/rename {title}"))?;
            return Ok(json!({ "title": title, "via": "term" }));
        }
        if agent.is_some() {
            return Err("열린 세션은 밖에서 이름을 바꿀 수 없어요. 그 세션 창에서 /rename 새 이름 을 치면 이 앱에도 바로 바뀌어요".into());
        }
        let t = st.live.rename(&b.sid, &b.title)?;
        // 예전에 이 앱에만 붙인 제목은 지운다 (이름은 Claude Code 것 하나)
        st.db.set_title(&b.sid, "")?;
        Ok(json!({ "title": t }))
    })
    .await;
    reply(r)
}

/// 세션 끝내기: 백그라운드는 claude stop, 나머지는 SIGTERM
async fn stop_session(State(st): S, Json(b): Json<SidQuery>) -> Response {
    if let Some(ch) = helper::chan_of(&st, &b.sid).filter(|c| *c != helper::Chan::Claude) {
        let (st2, sid) = (st.clone(), b.sid.clone());
        return reply(
            blocking(move || {
                ch.stop(&st2, &sid);
                Ok(json!({ "text": format!("{} 앱 세션을 닫았어요 (대화는 {} 기록에 남아요)", ch.name(), ch.name()) }))
            })
            .await,
        );
    }
    if st.host.is_hosted(&b.sid) {
        return reply(st.host.stop(&b.sid).map(|_| json!({ "text": "앱 세션을 닫았어요" })));
    }
    let term = {
        let st = st.clone();
        let sid = b.sid.clone();
        blocking(move || {
            let a = live_agents(&st.live).into_iter().find(|s| s["sessionId"] == sid.as_str());
            term_for(&st.terms, &sid, a.as_ref())
        })
        .await
    };
    if let Some(t) = term {
        return reply(st.terms.close(&t.id).map(|_| json!({ "text": "터미널을 닫았어요" })));
    }
    // 밖의 터미널(Ghostty 등)·뒤에서 도는 세션: 실제로 끝날 때까지 보고 답한다
    reply(
        blocking(move || -> Result<Value, String> {
            let sid = b.sid.as_str();
            st.live.refresh();
            let a = live_agents(&st.live).into_iter().find(|s| s["sessionId"] == sid).ok_or("열린 세션이 아니에요")?;
            if !movable(&st.live, &a) {
                return Err("Claude 앱·VS Code 세션은 그 앱에서 닫아 주세요".into());
            }
            if a["kind"] == "background" {
                let id = a["id"].as_str().unwrap_or("").to_string();
                let out = std::process::Command::new(st.runner.claude_bin()).args(["stop", &id]).output().map_err(|e| format!("세션을 멈추지 못했어요: {e}"))?;
                if !out.status.success() {
                    return Err(format!("세션을 멈추지 못했어요: {}", String::from_utf8_lossy(&out.stderr).trim()));
                }
                st.live.refresh();
                return Ok(json!({ "text": "뒤에서 도는 세션을 멈췄어요" }));
            }
            let pid = a["pid"].as_i64().ok_or("그 세션의 프로세스를 찾지 못했어요")? as i32;
            let from = st.live.host_app(i64::from(pid)).unwrap_or_else(|| "터미널".into());
            if !fleet_core::term::end_process(pid, std::time::Duration::from_secs(10)) {
                return Err(format!("세션이 끝나지 않았어요. {from} 창에서 직접 닫아 주세요"));
            }
            st.live.refresh();
            Ok(json!({ "text": format!("{from}에서 도는 세션을 닫았어요. 창은 셸로 돌아갔어요") }))
        })
        .await,
    )
}

/// [도우미 알림] 상태: Claude Code 사용자 설정의 UserPromptSubmit 훅에 이 앱이 있나
async fn hook_status(State(st): S) -> Json<Value> {
    Json(blocking(move || st.hook_link.status()).await)
}

/// [도우미 알림] 켜기·끄기 {action: on · off}
async fn hook_change(State(st): S, Json(b): Json<McpRequest>) -> Response {
    reply(
        blocking(move || match b.action.as_str() {
            "on" => st.hook_link.set(true),
            "off" => st.hook_link.set(false),
            _ => Err("on 이나 off 만 됩니다".into()),
        })
        .await,
    )
}

/// [MCP 연결] 상태: Claude Code 에 이 앱의 작업 기록 도구가 등록돼 있나
async fn mcp_status(State(st): S) -> Json<Value> {
    Json(blocking(move || st.mcp_link.status()).await)
}

#[derive(Deserialize)]
struct McpRequest {
    /// connect · disconnect
    action: String,
}

async fn mcp_change(State(st): S, Json(b): Json<McpRequest>) -> Response {
    let r = blocking(move || match b.action.as_str() {
        // 사람이 끊으면 켤 때 저절로 다시 등록하지 않게 표시해 두고, 다시 연결하면 지운다
        "connect" => {
            let _ = std::fs::remove_file(st.data_dir.join("mcp-off"));
            st.mcp_link.connect()
        }
        "disconnect" => {
            let _ = std::fs::write(st.data_dir.join("mcp-off"), "사람이 설정에서 MCP 연결을 끊음\n");
            st.mcp_link.disconnect()
        }
        _ => Err("connect 나 disconnect 만 됩니다".into()),
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

async fn todo(State(st): S) -> Json<Value> {
    Json(st.db.todo())
}

#[derive(Deserialize)]
struct BoardQuery {
    days: Option<i64>,
}

/// Tasks 칸반 {days, since, tasks: [{…, col, live, asg_id, asg_state}]}
async fn board(State(st): S, axum::extract::Query(q): axum::extract::Query<BoardQuery>) -> Json<Value> {
    blocking(move || {
        let mut live: std::collections::HashSet<String> =
            live_agents(&st.live).iter().filter_map(|s| s["sessionId"].as_str().map(String::from)).collect();
        // 앱 터미널의 Codex·Antigravity 세션은 Claude Code 세션 목록에 없다
        live.extend(st.terms.list().into_iter().filter(|t| t.alive && (t.agent == "codex" || t.agent == "agy")).filter_map(|t| t.sid));
        Json(st.db.board(q.days.unwrap_or(7), &|sid| live.contains(sid)))
    })
    .await
}

async fn projects(State(st): S) -> Json<Value> {
    Json(st.db.project_picker())
}

async fn para(State(st): S) -> Json<Value> {
    Json(st.db.para())
}

async fn save_project(State(st): S, Json(b): Json<Value>) -> Response {
    done(st.db.save_project(&b))
}

async fn save_area(State(st): S, Json(b): Json<Value>) -> Response {
    done(st.db.save_area(&b))
}

async fn delete_resource(State(st): S, Json(b): Json<Value>) -> Response {
    let id = b["id"].as_i64().unwrap_or(-1);
    if st.db.delete_resource(id) { Json(json!({ "ok": true })).into_response() } else { err(StatusCode::NOT_FOUND, "정리를 찾지 못했습니다") }
}

/// 작업 고치기 {id, status?, tag?, sort?, project?, note?, brief?, delete?} · 옮기기 {id, to}
async fn edit_task(State(st): S, Json(b): Json<Value>) -> Response {
    blocking(move || {
        let live = st.live.clone();
        done(st.db.web_task(&b, &|sid| live.is_live(sid)))
    })
    .await
}

#[derive(Deserialize)]
struct IdQuery {
    id: i64,
}

/// 프로젝트 흐름: 이 프로젝트 일을 한 세션들과 그 사이의 이어짐
async fn project_flow(State(st): S, axum::extract::Query(q): axum::extract::Query<IdQuery>) -> Json<Value> {
    Json(st.db.project_flow(q.id))
}

/// 프로젝트 커밋 기록 → {folder, repo, rel, shared: [같은 저장소를 쓰는 다른 프로젝트], pushes: [세션이 올린 push (최근 것부터, mine·owner)], graph}.
/// graph 는 코드 폴더 저장소의 모든 브랜치 최근 커밋 나무 그림(하위 폴더면 그 폴더를 바꾼 커밋만), 세션이 올린 커밋에는 push: {sid, title, ts, owner, mine}
async fn project_commits(State(st): S, axum::extract::Query(q): axum::extract::Query<IdQuery>) -> Json<Value> {
    Json(
        blocking(move || {
            let folder = st.db.project_code_folder(q.id);
            // 같은 저장소를 여러 프로젝트가 쓰면: 하위 폴더·push 때 하던 작업으로 이 프로젝트 것(mine)을 가른다
            let sc = fleet_core::pushes::scope(&st.db, q.id, folder.as_deref());
            let pushes = fleet_core::pushes::for_scope(&st.db, q.id, &sc, folder.as_deref(), 80);
            let mut pushed: HashMap<String, Value> = HashMap::new();
            for p in &pushes {
                for c in p["commits"].as_array().into_iter().flatten() {
                    if let Some(sha) = c["sha"].as_str() {
                        // who: this(이 프로젝트 세션) · other(같은 저장소를 쓰는 다른 프로젝트) · session(프로젝트를 모르는 세션)
                        let who = match p["owner"]["id"].as_i64() {
                            Some(o) if o == q.id => "this",
                            Some(_) => "other",
                            None => "session",
                        };
                        pushed
                            .entry(sha.to_string())
                            .or_insert_with(|| json!({ "sid": p["sid"], "title": p["title"], "ts": p["ts"], "owner": p["owner"], "mine": p["mine"], "who": who }));
                    }
                }
            }
            let graph = sc.repo.as_deref().or(folder.as_deref()).map(|f| fleet_core::pushes::graph(std::path::Path::new(f), &pushed, 150, &sc.rel));
            json!({ "folder": folder, "repo": sc.repo, "rel": sc.rel, "shared": sc.shared_json(), "pushes": pushes, "graph": graph })
        })
        .await,
    )
}

#[derive(Deserialize)]
struct UsageQuery {
    fresh: Option<u8>,
}

/// 남은 사용량: Claude Code(`/usage`, 모델을 부르지 않음)와 Codex(app-server). 3분 동안 기억하고, fresh=1 이면 다시 읽는다
/// ⌘K 대화 내용 찾기 → {results: [{sid, title, cwd, live, at, role, snippet}], complete}
async fn search(State(st): S, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Json<Value> {
    let text = q.get("q").cloned().unwrap_or_default();
    let v = blocking(move || {
        let (mut hits, complete) = st.live.search_text(&text, 30, std::time::Duration::from_millis(2500));
        let live: std::collections::HashSet<String> = live_agents(&st.live).iter().filter_map(|a| a["sessionId"].as_str().map(String::from)).collect();
        let mut info: HashMap<String, (String, Option<String>)> = HashMap::new();
        for h in hits.iter_mut() {
            let sid = h["sid"].as_str().unwrap_or("").to_string();
            let (title, cwd) = info
                .entry(sid.clone())
                .or_insert_with(|| (st.db.my_title(&sid).filter(|t| !t.is_empty()).unwrap_or_else(|| st.live.title_of(&sid)), st.live.cwd_of(&sid)))
                .clone();
            h["title"] = json!(title);
            h["cwd"] = json!(cwd);
            h["live"] = json!(live.contains(&sid) || st.terms.by_sid(&sid).is_some_and(|t| t.alive));
        }
        json!({ "results": hits, "complete": complete })
    })
    .await;
    Json(v)
}

/// 글꼴 목록을 읽는 JXA (macOS 의 NSFontManager). 글꼴마다 이름·보통/굵은 글꼴의 PostScript 이름·고정폭인지·한글이 있는지
const FONTS_JXA: &str = r#"
ObjC.import('AppKit')
const fm = $.NSFontManager.sharedFontManager
const out = []
for (const famObj of ObjC.unwrap(fm.availableFontFamilies)) {
  const fam = ObjC.unwrap(famObj)
  if (!fam || fam.startsWith('.')) continue
  const faces = ObjC.unwrap(fm.availableMembersOfFontFamily(fam)).map((m) => { const a = ObjC.unwrap(m); return { ps: ObjC.unwrap(a[0]), weight: ObjC.unwrap(a[2]), traits: ObjC.unwrap(a[3]) } })
  if (!faces.length) continue
  const up = faces.filter((f) => !(f.traits & 1))
  const pool = up.length ? up : faces
  const reg = pool.reduce((b, f) => Math.abs(f.weight - 5) < Math.abs(b.weight - 5) ? f : b)
  const bold = pool.filter((f) => f.weight >= 8).sort((a, b) => Math.abs(a.weight - 9) - Math.abs(b.weight - 9))[0]
  const font = $.NSFont.fontWithNameSize(reg.ps, 12)
  if (!font || font.isNil()) continue
  out.push({ family: fam, ps: reg.ps, bold: bold ? bold.ps : null, mono: !!font.isFixedPitch, ko: !!font.coveredCharacterSet.characterIsMember(0xAC00) })
}
JSON.stringify(out)
"#;

/// 이 Mac 에 깔린 글꼴 (설정 → 터미널 글자에서 고름). 한 번 읽으면 앱이 켜져 있는 동안 기억한다 (새로 깐 글꼴은 ?fresh=1)
async fn fonts(axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Json<Value> {
    static CACHE: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);
    if q.get("fresh").map(String::as_str) != Some("1") {
        if let Some(v) = CACHE.lock().unwrap().clone() {
            return Json(v);
        }
    }
    let v = blocking(read_fonts).await;
    if v["fonts"].as_array().is_some_and(|a| !a.is_empty()) {
        *CACHE.lock().unwrap() = Some(v.clone());
    }
    Json(v)
}

fn read_fonts() -> Value {
    if !cfg!(target_os = "macos") {
        return json!({ "fonts": [], "note": "글꼴 목록은 Mac 에서만 읽어요. 글꼴 이름을 직접 적어 주세요" });
    }
    let mut cmd = std::process::Command::new("/usr/bin/osascript");
    cmd.args(["-l", "JavaScript", "-e", FONTS_JXA]);
    match fleet_core::output_within(&mut cmd, std::time::Duration::from_secs(20)) {
        Ok(Some(o)) if o.status.success() => match serde_json::from_slice::<Value>(&o.stdout) {
            Ok(list) if list.is_array() => json!({ "fonts": list }),
            _ => json!({ "fonts": [], "note": "글꼴 목록을 읽지 못했어요" }),
        },
        Ok(Some(o)) => json!({ "fonts": [], "note": format!("글꼴 목록을 읽지 못했어요: {}", fleet_core::records::cut(String::from_utf8_lossy(&o.stderr).trim(), 160)) }),
        Ok(None) => json!({ "fonts": [], "note": "글꼴 목록을 읽는 데 너무 오래 걸렸어요" }),
        Err(e) => json!({ "fonts": [], "note": format!("글꼴 목록을 읽지 못했어요: {e}") }),
    }
}

async fn usage(State(st): S, axum::extract::Query(q): axum::extract::Query<UsageQuery>) -> Json<Value> {
    const KEEP: std::time::Duration = std::time::Duration::from_secs(180);
    blocking(move || {
        let cached = |fresh: bool| -> Option<Value> {
            let g = st.usage.lock().unwrap_or_else(|e| e.into_inner());
            g.as_ref().filter(|(t, _)| !fresh && t.elapsed() < KEEP).map(|(_, v)| v.clone())
        };
        if let Some(v) = cached(q.fresh == Some(1)) {
            return Json(v);
        }
        // 한 번에 하나만 읽는다 (기다린 쪽은 방금 읽은 값을 받는다)
        let _g = st.usage_refresh.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = st.usage.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(t, _)| t.elapsed() < std::time::Duration::from_secs(5)).map(|(_, v)| v.clone()) {
            return Json(v);
        }
        let bin = st.runner.claude_bin().to_string();
        let claude = std::thread::spawn(move || fleet_core::usage::claude(&bin, &fleet_core::job::home()));
        let codex = match which("codex") {
            Some(p) => match st.codex.call(&p, "account/rateLimits/read", json!({})) {
                Ok(r) => fleet_core::usage::codex_from(&r),
                Err(e) => json!({ "ok": false, "note": fleet_core::records::cut(&format!("Codex 사용량을 읽지 못했어요: {e}"), 160) }),
            },
            None => Value::Null,
        };
        let antigravity = match which("agy") {
            Some(p) => fleet_core::agy::usage(&p),
            None => Value::Null,
        };
        let claude = claude.join().unwrap_or_else(|_| json!({ "ok": false, "note": "Claude Code 사용량을 읽지 못했어요" }));
        let v = json!({ "claude": claude, "codex": codex, "antigravity": antigravity, "at": fleet_core::now() });
        *st.usage.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), v.clone()));
        Json(v)
    })
    .await
}

#[derive(Deserialize)]
struct MapTask {
    id: i64,
    check: i64,
    finding: String,
}

/// 보안 점검에서 찾은 문제를 그 프로젝트의 남은 일로 → {task}
async fn project_map_task(State(st): S, Json(b): Json<MapTask>) -> Response {
    blocking(move || match st.maps.finding_task(b.id, b.check, &b.finding) {
        Ok(t) => Json(json!({ "task": t })).into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e }))).into_response(),
    })
    .await
}

#[derive(Deserialize)]
struct MapExport {
    id: i64,
    /// 화면이 만든 문서 (없으면 쓰지 않고 open 만)
    html: Option<String>,
    #[serde(default)]
    force: bool,
    /// 쓴(또는 이미 있는) 문서를 이 Mac 의 기본 브라우저로 연다
    #[serde(default)]
    open: bool,
}

/// 구조도 문서를 코드 폴더의 docs/architecture.html 로 → {path}. 직접 만든 같은 이름 파일이 있으면 409 {error, exists}
async fn project_map_export(State(st): S, Json(b): Json<MapExport>) -> Response {
    blocking(move || {
        let path = match &b.html {
            Some(html) => match st.maps.export_html(b.id, html, b.force) {
                Ok(p) => p,
                Err(e) if e.starts_with("EXISTS:") => {
                    let p = e.trim_start_matches("EXISTS:").to_string();
                    return (StatusCode::CONFLICT, Json(json!({ "error": "같은 이름의 파일이 이미 있어요 (이 앱이 만든 문서가 아니에요)", "exists": p }))).into_response();
                }
                Err(e) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e }))).into_response(),
            },
            None => match st.maps.export_path(b.id) {
                Ok(p) if p.is_file() => p.display().to_string(),
                Ok(_) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "아직 HTML 로 저장하지 않았어요" }))).into_response(),
                Err(e) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e }))).into_response(),
            },
        };
        if b.open {
            let _ = std::process::Command::new("open").arg(&path).status();
        }
        Json(json!({ "path": path })).into_response()
    })
    .await
}

/// 프로젝트 구조도: 마지막 그림과 상자마다 지금 상태 (작업의 Tasks 칸으로)
async fn project_map(State(st): S, axum::extract::Query(q): axum::extract::Query<IdQuery>) -> Response {
    blocking(move || {
        let live: std::collections::HashSet<String> =
            live_agents(&st.live).iter().filter_map(|s| s["sessionId"].as_str().map(String::from)).collect();
        let board = st.db.board(365, &|sid| live.contains(sid));
        let cols: std::collections::HashMap<i64, String> = board["tasks"]
            .as_array()
            .map(|a| a.iter().filter_map(|t| Some((t["id"].as_i64()?, t["col"].as_str()?.to_string()))).collect())
            .unwrap_or_default();
        match st.maps.view(q.id, &cols) {
            Ok(v) => Json(v).into_response(),
            Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response(),
        }
    })
    .await
}

#[derive(Deserialize)]
struct MapDraw {
    id: i64,
    model: Option<String>,
    /// "security" 면 보안 점검, "erd" 면 데이터 구조
    kind: Option<String>,
}

/// 구조도 그리기(또는 보안 점검) 시작 → {id, run_id}
async fn project_map_draw(State(st): S, Json(b): Json<MapDraw>) -> Response {
    blocking(move || match match b.kind.as_deref() {
        Some("security") => st.maps.check(b.id, b.model.as_deref()),
        Some("erd") => st.maps.erd(b.id, b.model.as_deref()),
        _ => st.maps.draw(b.id, b.model.as_deref()),
    } {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e }))).into_response(),
    })
    .await
}
