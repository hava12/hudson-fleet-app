//! hudson-fleet-app 의 핵심. 서버(daemon)와 나중의 Mac 앱(app)이 같이 쓴다.
//!
//! - `job`: Job 파일(TOML) 읽기
//! - `db`: 실행 기록 (SQLite)
//! - `runner`: Job 을 `claude -p` 로 돌리고 확인 명령으로 판정
//! - `events`: 실행 출력을 화면에 보일 줄로 줄이기

pub mod db;
pub mod events;
pub mod job;
pub mod runner;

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
