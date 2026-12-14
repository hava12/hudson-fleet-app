//! hudson-fleet-app 의 핵심. 서버(daemon)와 나중의 Mac 앱(app)이 같이 쓴다.
//!
//! - `job`: Job 파일(TOML) 읽기
//! - `flow`: Flow(워크플로우, DAG) 파일 읽기와 검사
//! - `db`: 실행 기록 (SQLite)
//! - `runner`: Job 을 `claude -p` 로 돌리고 확인 명령으로 판정
//! - `engine`: 워크플로우를 DAG 순서대로 돌리고 승인 칸에서 사람을 기다림
//! - `events`: 실행 출력을 화면에 보일 줄로 줄이기
//! - `artifact`: Job 이 남긴 결과물 파일 모으기
//! - `records`: 작업 기록과 PARA (기존 hudson-fleet 에서 옮김)
//! - `live`: 현황 — 지금 살아 있는 Claude Code 세션

pub mod agy;
pub mod artifact;
pub mod assign;
pub mod codex;
pub mod db;
pub mod edit;
pub mod engine;
pub mod fence;
pub mod events;
pub mod flow;
pub mod host;
pub mod job;
pub mod live;
pub mod menu;
pub mod maps;
pub mod preset;
pub mod pushes;
pub mod records;
pub mod retention;
pub mod secret;
pub mod workspace;
pub mod worktree;
pub mod runner;
pub mod schedule;
pub mod talk;
pub mod term;
pub mod term_hold;
pub mod term_modes;
pub mod usage;

use serde::Serialize;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 지금 시각 (유닉스 초)
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 명령을 돌려 출력을 받는다. `limit` 안에 끝나지 않으면 끄고 None (그 명령이 멈춰도 앱이 함께 멈추지 않게)
pub fn output_within(cmd: &mut std::process::Command, limit: std::time::Duration) -> std::io::Result<Option<std::process::Output>> {
    output_within_input(cmd, None, limit)
}

/// `output_within` 과 같되 표준 입력으로 글을 넣는다 (토큰 같은 비밀값을 명령줄(ps)에 드러내지 않으려고)
pub fn output_within_input(cmd: &mut std::process::Command, input: Option<&[u8]>, limit: std::time::Duration) -> std::io::Result<Option<std::process::Output>> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let mut child = cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    if let (Some(data), Some(mut sin)) = (input, child.stdin.take()) {
        let data = data.to_vec();
        // 다 쓰면 닫는다 (받는 쪽이 끝을 알게)
        std::thread::spawn(move || {
            let _ = sin.write_all(&data);
        });
    }
    let read = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut v);
            }
            v
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let err = read(child.stderr.take().map(|p| Box::new(p) as _));
    let t0 = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if t0.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    };
    Ok(Some(std::process::Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() }))
}

/// 화면 위쪽에 보이는 서버 상태.
#[derive(Serialize)]
pub struct Status {
    pub version: &'static str,
    pub started_at: i64,
    pub uptime_secs: u64,
}

/// 서버가 켜진 때를 기억한다.
pub struct Clock {
    started: Instant,
    started_at: i64,
}

impl Clock {
    pub fn start() -> Self {
        Self { started: Instant::now(), started_at: now() }
    }

    pub fn status(&self) -> Status {
        Status {
            version: VERSION,
            started_at: self.started_at,
            uptime_secs: self.started.elapsed().as_secs(),
        }
    }
}
