//! hudson-fleet: 실행 파일 하나로 서버·MCP·터미널 붙기를 한다.
//! 지금은 `serve` 만 있다. `mcp`, `attach` 는 뒤에 더한다.

use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::{Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use clap::{Parser, Subcommand};
use fleet_core::{
    Clock,
    db::{Db, Run},
    events,
    job::{self, expand},
    runner::Runner,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, net::SocketAddr, path::PathBuf, process::ExitCode, sync::Arc};

// 화면 파일은 실행 파일 안에 넣는다. 다른 서버에는 이 파일 하나만 복사하면 된다.
const INDEX: &str = include_str!("../../ui/index.html");
const APP_JS: &str = include_str!("../../ui/app.js");
const STYLE: &str = include_str!("../../ui/style.css");

#[derive(Parser)]
#[command(name = "hudson-fleet", version, about = "에이전트 Job·워크플로우 서버")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 서버를 켠다. 화면은 http://127.0.0.1:<port>
    Serve {
        /// 기존 hudson-fleet 대시보드가 8765 를 쓰므로 8770 을 기본으로 한다
        #[arg(long, default_value_t = 8770, env = "HUDSON_FLEET_APP_PORT")]
        port: u16,
        /// Job 파일 폴더. 이 안의 jobs/ 아래 *.toml 을 읽는다
        #[arg(long, default_value = "~/hudson-fleet-jobs", env = "HUDSON_FLEET_JOBS_DIR")]
        jobs_dir: String,
        /// 실행 기록(DB·출력)을 두는 폴더
        #[arg(long, default_value = "~/.hudson-fleet-app", env = "HUDSON_FLEET_APP_DATA")]
        data_dir: String,
    },
}

struct AppState {
    clock: Clock,
    port: u16,
    jobs_dir: PathBuf,
    data_dir: PathBuf,
    db: Arc<Db>,
    runner: Arc<Runner>,
}

type S = State<Arc<AppState>>;

#[tokio::main]
async fn main() -> ExitCode {
    match Cli::parse().cmd {
        Cmd::Serve { port, jobs_dir, data_dir } => serve(port, expand(&jobs_dir), expand(&data_dir)).await,
    }
}

async fn serve(port: u16, jobs_dir: PathBuf, data_dir: PathBuf) -> ExitCode {
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        eprintln!("{} 를 만들지 못했습니다: {e}", data_dir.display());
        return ExitCode::FAILURE;
    }
    let db = match Db::open(&data_dir.join("fleet.db")) {
        Ok(db) => Arc::new(db),
        Err(e) => {
            eprintln!("실행 기록 DB 를 열지 못했습니다: {e}");
            return ExitCode::FAILURE;
        }
    };
    let runner = Arc::new(Runner::new(db.clone(), data_dir.join("logs")));
    let state = Arc::new(AppState { clock: Clock::start(), port, jobs_dir, data_dir, db, runner });

    let app = Router::new()
        .route("/", get(|| async { Html(INDEX) }))
        .route("/app.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], APP_JS) }))
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE) }))
        .route("/api/status", get(status))
        .route("/api/jobs", get(jobs))
        .route("/api/run", post(run))
        .route("/api/runs", get(runs))
        .route("/api/runs/{id}", get(run_detail))
        .route("/api/runs/{id}/stop", post(stop))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state.clone());

    // 이 컴퓨터 안에서만 연다. 다른 서버와는 나중에 ssh 터널로 잇는다.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{addr} 를 열지 못했습니다 ({e}). 이미 켜져 있거나 다른 프로그램이 쓰고 있습니다. --port 로 바꿀 수 있습니다.");
            return ExitCode::FAILURE;
        }
    };
    println!("hudson-fleet {} → http://{addr}", fleet_core::VERSION);
    println!("Job 폴더 {} · 기록 {}", state.jobs_dir.display(), state.data_dir.display());
    if let Err(e) = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await {
        eprintln!("서버가 멈췄습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Ctrl-C 나 SIGTERM(launchd 가 끌 때 보냄)을 받으면 서버를 닫는다.
/// main 이 끝나면 도는 Job 작업도 정리되고, 그 claude 는 kill_on_drop 으로 같이 꺼진다 (주인 없는 claude 가 남지 않도록).
async fn shutdown_signal() {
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
async fn guard(State(st): S, req: Request, next: Next) -> Response {
    let mine = |h: &str, scheme: &str| {
        h == format!("{scheme}127.0.0.1:{}", st.port) || h == format!("{scheme}localhost:{}", st.port)
    };
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !mine(host, "") {
        return err(StatusCode::FORBIDDEN, "허용하지 않은 주소입니다");
    }
    if req.method() != Method::GET {
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            if !mine(origin, "http://") {
                return err(StatusCode::FORBIDDEN, "다른 사이트에서 온 요청은 받지 않습니다");
            }
        }
    }
    next.run(req).await
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

async fn status(State(st): S) -> Json<Value> {
    let s = st.clock.status();
    Json(json!({
        "version": s.version,
        "started_at": s.started_at,
        "uptime_secs": s.uptime_secs,
        "jobs_dir": st.jobs_dir,
        "data_dir": st.data_dir,
    }))
}

/// 저장한 Job 과 Job 마다 마지막 실행. 읽지 못한 파일은 problems 로.
async fn jobs(State(st): S) -> Json<Value> {
    let (jobs, problems) = job::load_all(&st.jobs_dir);
    let last: HashMap<String, Run> = st.db.last_per_job().into_iter().map(|r| (r.job_id.clone(), r)).collect();
    let list: Vec<Value> = jobs.iter().map(|j| json!({ "job": j, "last_run": last.get(&j.id) })).collect();
    Json(json!({ "jobs": list, "problems": problems, "jobs_dir": st.jobs_dir }))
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
    let log = std::fs::read_to_string(st.runner.log_path(id)).unwrap_or_default();
    Json(json!({ "run": run, "events": events::from_log(&log, 400) })).into_response()
}

async fn stop(State(st): S, Path(id): Path<i64>) -> Response {
    if st.runner.stop(id) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err(StatusCode::NOT_FOUND, "도는 중인 실행이 아닙니다")
    }
}
