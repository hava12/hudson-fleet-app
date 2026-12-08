//! hudson-fleet: 실행 파일 하나로 서버·MCP·터미널 붙기를 한다.
//! `serve` (서버), `mcp` (Claude Code 가 세션마다 띄우는 작업 기록 도구). 서버 코드는 lib.rs (Mac 앱과 같이 씀).

use clap::{Parser, Subcommand};
use fleet_core::job::expand;
use hudson_fleet::{Config, DEFAULT_PORT, Start};
use std::process::ExitCode;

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
        #[arg(long, default_value_t = DEFAULT_PORT, env = "HUDSON_FLEET_APP_PORT")]
        port: u16,
        /// Job 파일 폴더. 이 안의 jobs/ 아래 *.toml 을 읽는다
        #[arg(long, default_value = "~/hudson-fleet-jobs", env = "HUDSON_FLEET_JOBS_DIR")]
        jobs_dir: String,
        /// 실행 기록(DB·출력)을 두는 폴더
        #[arg(long, default_value = "~/.hudson-fleet-app", env = "HUDSON_FLEET_APP_DATA")]
        data_dir: String,
    },
    /// 작업 기록 도구(MCP). Claude Code 가 세션마다 띄운다 (표준 입출력)
    Mcp,
    /// 터미널 지기: 앱 서버가 띄운다 (앱 터미널 하나를 앱과 따로 든다)
    #[command(hide = true)]
    TermHold {
        spec: String,
    },
    /// Claude Code 훅으로 불린다. prompt: 말을 보낼 때마다 그 세션에 연결된 도우미를 알린다
    Hook {
        which: String,
    },
    /// 기존 hudson-fleet 의 작업 기록·PARA 를 번호 그대로 가져온다 (기존 파일은 읽기만)
    ImportOld {
        /// 기존 DB 파일
        #[arg(long, default_value = "~/.local/share/hudson-fleet/metrics.db")]
        from: String,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let (port, jobs_dir, data_dir) = match Cli::parse().cmd {
        Cmd::Mcp => return hudson_fleet::mcp::run(&Config::from_env()),
        Cmd::TermHold { spec } => return ExitCode::from(fleet_core::term_hold::run(&spec).clamp(0, 255) as u8),
        Cmd::Hook { which } => return hudson_fleet::hook::run(&Config::from_env(), &which),
        Cmd::ImportOld { from } => {
            let cfg = Config::from_env();
            let _ = std::fs::create_dir_all(&cfg.data_dir);
            let result = fleet_core::db::Db::open(&cfg.data_dir.join("fleet.db"))
                .map_err(|e| e.to_string())
                .and_then(|db| db.import_old(&expand(&from)));
            return match result {
                Ok(r) => {
                    println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Cmd::Serve { port, jobs_dir, data_dir } => (port, jobs_dir, data_dir),
    };
    // 이 서버를 띄운 Claude Code 세션의 표시를 지운다 (앱과 같게)
    hudson_fleet::forget_session_env();
    // Finder·Dock 에서 연 네이티브 앱이 띄운 서버도 claude·npm 같은 명령을 찾도록 로그인 셸의 PATH 를 쓴다 (앱과 같게)
    hudson_fleet::adopt_login_path();
    let cfg = Config { port, jobs_dir: expand(&jobs_dir), data_dir: expand(&data_dir) };
    let url = cfg.url();
    match hudson_fleet::bind(cfg, hudson_fleet::osascript_hooks()).await {
        Ok(Start::Ready(server)) => {
            println!("hudson-fleet {} → {url}", fleet_core::VERSION);
            println!("브라우저로 열려면: {url}/?k={}", server.secret());
            println!("Job 폴더 {} · 기록 {}", server.jobs_dir().display(), server.data_dir().display());
            match server.run(hudson_fleet::shutdown_signal()).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Ok(Start::AlreadyRunning) => {
            eprintln!("hudson-fleet 이 이미 켜져 있습니다 → {url} (Mac 앱이나 다른 터미널에서 켠 것)");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
