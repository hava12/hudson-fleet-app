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

pub mod artifact;
pub mod assign;
pub mod codex;
pub mod db;
pub mod edit;
pub mod engine;
pub mod events;
pub mod flow;
pub mod host;
pub mod job;
pub mod live;
pub mod preset;
pub mod records;
pub mod runner;
pub mod schedule;
pub mod talk;
pub mod term;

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
