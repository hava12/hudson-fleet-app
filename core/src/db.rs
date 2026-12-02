//! 실행 기록 (SQLite). Job 을 한 번 돌릴 때마다 runs 에 한 줄.
//! 출력 전체는 DB 가 아니라 `<data>/logs/<실행 번호>.jsonl` 에 있다.

use crate::now;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};

pub struct Db(Mutex<Connection>);

#[derive(Clone, Serialize)]
pub struct Run {
    pub id: i64,
    pub job_id: String,
    pub job_name: String,
    /// running · success · failed · stopped
    pub status: String,
    pub attempt: i64,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// claude 세션 id. `claude --resume` 으로 이어 갈 때 쓴다
    pub session_id: Option<String>,
    pub folder: String,
    /// 에이전트의 마지막 답
    pub result: Option<String>,
    pub check_ok: Option<bool>,
    pub check_output: Option<String>,
    pub error: Option<String>,
    pub cost_usd: Option<f64>,
}

/// 실행을 끝낼 때 남길 것.
pub struct Finish {
    pub status: &'static str,
    pub result: Option<String>,
    pub check_ok: Option<bool>,
    pub check_output: Option<String>,
    pub error: Option<String>,
    pub cost_usd: Option<f64>,
}

impl Finish {
    pub fn success(result: Option<String>, cost_usd: Option<f64>) -> Self {
        Self { status: "success", result, check_ok: None, check_output: None, error: None, cost_usd }
    }

    pub fn failed(error: impl Into<String>) -> Self {
        Self { status: "failed", result: None, check_ok: None, check_output: None, error: Some(error.into()), cost_usd: None }
    }

    pub fn stopped() -> Self {
        Self { status: "stopped", ..Self::failed("사람이 멈춤") }
    }
}

const COLS: &str = "id, job_id, job_name, status, attempt, started_at, ended_at, session_id, folder, \
                    result, check_ok, check_output, error, cost_usd";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        job_id: r.get(1)?,
        job_name: r.get(2)?,
        status: r.get(3)?,
        attempt: r.get(4)?,
        started_at: r.get(5)?,
        ended_at: r.get(6)?,
        session_id: r.get(7)?,
        folder: r.get(8)?,
        result: r.get(9)?,
        check_ok: r.get(10)?,
        check_output: r.get(11)?,
        error: r.get(12)?,
        cost_usd: r.get(13)?,
    })
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let c = Connection::open(path)?;
        c.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS runs (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               job_id TEXT NOT NULL,
               job_name TEXT NOT NULL,
               status TEXT NOT NULL,
               attempt INTEGER NOT NULL DEFAULT 1,
               started_at INTEGER NOT NULL,
               ended_at INTEGER,
               session_id TEXT,
               folder TEXT NOT NULL,
               result TEXT,
               check_ok INTEGER,
               check_output TEXT,
               error TEXT,
               cost_usd REAL
             );
             CREATE INDEX IF NOT EXISTS runs_job ON runs (job_id, id);",
        )?;
        // 서버가 꺼질 때 claude 도 같이 꺼지므로, 도는 중으로 남은 실행은 멈춤으로 정리한다
        c.execute(
            "UPDATE runs SET status = 'stopped', ended_at = ?1, error = coalesce(error, '서버가 꺼져서 멈춤')
             WHERE status = 'running'",
            params![now()],
        )?;
        Ok(Self(Mutex::new(c)))
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 새 실행을 연다. 같은 Job 이 이미 도는 중이면 열지 않는다.
    pub fn start(&self, job_id: &str, job_name: &str, folder: &str) -> Result<i64, String> {
        let c = self.conn();
        let busy: i64 = c
            .query_row("SELECT count(*) FROM runs WHERE job_id = ?1 AND status = 'running'", params![job_id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if busy > 0 {
            return Err("이 Job 은 이미 도는 중입니다".into());
        }
        c.execute(
            "INSERT INTO runs (job_id, job_name, status, started_at, folder) VALUES (?1, ?2, 'running', ?3, ?4)",
            params![job_id, job_name, now(), folder],
        )
        .map_err(|e| e.to_string())?;
        Ok(c.last_insert_rowid())
    }

    pub fn set_attempt(&self, id: i64, n: u32) {
        let _ = self.conn().execute("UPDATE runs SET attempt = ?1 WHERE id = ?2", params![n, id]);
    }

    pub fn set_session(&self, id: i64, session_id: &str) {
        let _ = self.conn().execute("UPDATE runs SET session_id = ?1 WHERE id = ?2", params![session_id, id]);
    }

    pub fn finish(&self, id: i64, f: &Finish) {
        let _ = self.conn().execute(
            "UPDATE runs SET status = ?1, ended_at = ?2, result = ?3, check_ok = ?4, check_output = ?5,
                             error = ?6, cost_usd = ?7
             WHERE id = ?8",
            params![f.status, now(), f.result, f.check_ok, f.check_output, f.error, f.cost_usd, id],
        );
    }

    pub fn get(&self, id: i64) -> Option<Run> {
        self.conn()
            .query_row(&format!("SELECT {COLS} FROM runs WHERE id = ?1"), params![id], row)
            .optional()
            .ok()
            .flatten()
    }

    pub fn recent(&self, limit: i64) -> Vec<Run> {
        self.select(&format!("SELECT {COLS} FROM runs ORDER BY id DESC LIMIT {limit}"))
    }

    /// Job 마다 마지막 실행 하나씩.
    pub fn last_per_job(&self) -> Vec<Run> {
        self.select(&format!(
            "SELECT {COLS} FROM runs WHERE id IN (SELECT max(id) FROM runs GROUP BY job_id)"
        ))
    }

    fn select(&self, sql: &str) -> Vec<Run> {
        let c = self.conn();
        let Ok(mut stmt) = c.prepare(sql) else { return Vec::new() };
        let rows: Vec<Run> = match stmt.query_map([], row) {
            Ok(it) => it.flatten().collect(),
            Err(_) => Vec::new(),
        };
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_running_per_job_and_finish() {
        let path = std::env::temp_dir().join(format!("fleet-db-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let db = Db::open(&path).unwrap();
        let id = db.start("hello", "인사", "/tmp").unwrap();
        assert!(db.start("hello", "인사", "/tmp").is_err());
        db.set_session(id, "abc");
        db.finish(id, &Finish::success(Some("끝".into()), Some(0.01)));
        let run = db.get(id).unwrap();
        assert_eq!(run.status, "success");
        assert_eq!(run.session_id.as_deref(), Some("abc"));
        assert!(db.start("hello", "인사", "/tmp").is_ok());
        assert_eq!(db.recent(10).len(), 2);
        assert_eq!(db.last_per_job().len(), 1);
        drop(db);
        // 다시 열면 도는 중이던 실행은 멈춤으로 정리된다
        let db = Db::open(&path).unwrap();
        assert_eq!(db.recent(1)[0].status, "stopped");
        let _ = std::fs::remove_file(&path);
    }
}
