//! 실행 기록 (SQLite).
//! - runs: Job 을 한 번 돌릴 때마다 한 줄. 출력 전체는 `<data>/logs/<실행 번호>.jsonl` 에 있다.
//! - flow_runs · flow_steps: 워크플로우를 한 번 돌릴 때마다 한 줄, 그 단계마다 한 줄.

use crate::{flow::Flow, now};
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
    /// 이어 간 앞 단계의 세션 id (워크플로우에서 대화를 이어 시작했을 때)
    pub resumed_from: Option<String>,
    /// 누가 시작했나: 없으면 사람(또는 워크플로우 단계), "schedule" 예약
    pub trigger: Option<String>,
    /// 보관 기간이 지나 진행 기록·결과물 사본을 지운 때 (retention.rs). 실행 줄은 남는다
    pub pruned_at: Option<i64>,
    /// 권한이 없어 막힌 도구 (JSON 배열 [{tool, target, rule}]). 막힌 것이 없으면 없음
    pub denied: Option<String>,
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

/// 워크플로우 실행 하나.
#[derive(Clone, Serialize)]
pub struct FlowRun {
    pub id: i64,
    pub flow_id: String,
    pub flow_name: String,
    /// running · success · failed · stopped
    pub status: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub error: Option<String>,
    /// 승인을 기다리는 단계 수
    pub waiting: i64,
    /// 누가 시작했나: 없으면 사람, "schedule" 예약, "after:<실행 번호>" 앞 워크플로우가 끝나서
    pub trigger: Option<String>,
}

/// 예약 하나의 상태 (key: "flow:<id>" · "job:<id>")
#[derive(Clone, Serialize, Default)]
pub struct ScheduleState {
    pub paused: bool,
    /// 여기까지 확인했다 (이 뒤의 예약 시각부터 본다)
    pub last_check: Option<i64>,
    /// 앱이 꺼져 있거나 잠자던 동안 놓친 수와 마지막 놓친 시각
    pub missed: i64,
    pub missed_at: Option<i64>,
    pub last_fired: Option<i64>,
    /// 마지막 예약 시각에 있었던 일 (건너뛴 이유 등)
    pub note: Option<String>,
}

/// 워크플로우 실행의 단계 하나.
#[derive(Clone, Serialize)]
pub struct FlowStep {
    pub step_id: String,
    pub ord: i64,
    /// job · approve
    pub kind: String,
    pub job_id: Option<String>,
    pub message: Option<String>,
    pub needs: Vec<String>,
    /// pending(앞 단계를 기다림) · running · waiting(사람을 기다림) · success · failed · stopped · skipped
    pub status: String,
    pub run_id: Option<i64>,
    /// 실패 이유나 승인·거절 메모
    pub note: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// None 이면 앞 단계 대화를 이어 감, "fresh" 면 새 대화
    pub context: Option<String>,
    /// 이 단계에서만 Job 설정 대신 쓸 부를 세션·폴더·모델·effort
    pub opts: crate::flow::StepOpts,
    /// 앞 단계 id → 언제 이 단계로 오나 (failure · always · 보기 이름. 없으면 success)
    pub when: std::collections::BTreeMap<String, String>,
    /// 승인 칸의 보기 버튼
    pub choices: Vec<String>,
    /// 승인 칸에서 사람이 고른 보기
    pub choice: Option<String>,
}

impl FlowStep {
    /// 앞 단계 `need` 에서 이 단계로 오는 조건 (적지 않았으면 success)
    pub fn cond(&self, need: &str) -> &str {
        self.when.get(need).map(String::as_str).unwrap_or("success")
    }
}

/// 사람의 승인을 기다리는 단계 (사이드바의 "나를 기다리는 일").
#[derive(Serialize)]
pub struct Waiting {
    pub flow_run_id: i64,
    pub flow_name: String,
    pub step_id: String,
    pub message: Option<String>,
    pub since: Option<i64>,
}

/// Job 실행이 남긴 결과물 파일 하나.
#[derive(Clone, Serialize)]
pub struct Artifact {
    pub id: i64,
    pub run_id: i64,
    pub job_id: String,
    /// Job 폴더 기준 경로
    pub path: String,
    /// html · markdown · image · csv · text · file
    pub kind: String,
    pub size: i64,
    pub created_at: i64,
}

/// 같은 Job·같은 경로의 다른 실행에서 나온 결과물 (버전)
#[derive(Clone, Serialize)]
pub struct Version {
    pub id: i64,
    pub run_id: i64,
    pub created_at: i64,
}

const ART_COLS: &str = "id, run_id, job_id, path, kind, size, created_at";

fn art_row(r: &rusqlite::Row) -> rusqlite::Result<Artifact> {
    Ok(Artifact {
        id: r.get(0)?,
        run_id: r.get(1)?,
        job_id: r.get(2)?,
        path: r.get(3)?,
        kind: r.get(4)?,
        size: r.get(5)?,
        created_at: r.get(6)?,
    })
}

fn e2s(e: rusqlite::Error) -> String {
    e.to_string()
}

const COLS: &str = "id, job_id, job_name, status, attempt, started_at, ended_at, session_id, folder, \
                    result, check_ok, check_output, error, cost_usd, resumed_from, trigger, pruned_at, denied";

const FLOW_COLS: &str = "id, flow_id, flow_name, status, started_at, ended_at, error, \
     (SELECT count(*) FROM flow_steps s WHERE s.flow_run_id = flow_runs.id AND s.status = 'waiting'), trigger";

fn flow_row(r: &rusqlite::Row) -> rusqlite::Result<FlowRun> {
    Ok(FlowRun {
        id: r.get(0)?,
        flow_id: r.get(1)?,
        flow_name: r.get(2)?,
        status: r.get(3)?,
        started_at: r.get(4)?,
        ended_at: r.get(5)?,
        error: r.get(6)?,
        waiting: r.get(7)?,
        trigger: r.get(8)?,
    })
}

const STEP_COLS: &str = "step_id, ord, kind, job_id, message, needs, status, run_id, note, started_at, ended_at, context, opts, cond, choices, choice";

fn step_row(r: &rusqlite::Row) -> rusqlite::Result<FlowStep> {
    let needs: String = r.get(5)?;
    Ok(FlowStep {
        step_id: r.get(0)?,
        ord: r.get(1)?,
        kind: r.get(2)?,
        job_id: r.get(3)?,
        message: r.get(4)?,
        needs: serde_json::from_str(&needs).unwrap_or_default(),
        status: r.get(6)?,
        run_id: r.get(7)?,
        note: r.get(8)?,
        started_at: r.get(9)?,
        ended_at: r.get(10)?,
        context: r.get(11)?,
        opts: r.get::<_, Option<String>>(12)?.and_then(|o| serde_json::from_str(&o).ok()).unwrap_or_default(),
        when: r.get::<_, Option<String>>(13)?.and_then(|o| serde_json::from_str(&o).ok()).unwrap_or_default(),
        choices: r.get::<_, Option<String>>(14)?.and_then(|o| serde_json::from_str(&o).ok()).unwrap_or_default(),
        choice: r.get(15)?,
    })
}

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
        resumed_from: r.get(14)?,
        trigger: r.get(15)?,
        pruned_at: r.get(16)?,
        denied: r.get(17)?,
    })
}

impl Db {
    /// DB 를 열고 표를 만든다. 여러 프로그램(앱 서버, 세션마다 뜨는 기록 도구)이 같은 파일을 같이 연다.
    /// 앱 서버만 `recover` 로 꺼질 때 도는 중이던 것을 정리한다.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let c = Connection::open(path)?;
        // 다른 프로그램이 쓰는 중이면 5초까지 기다린다
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch(crate::records::SCHEMA)?;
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
             CREATE INDEX IF NOT EXISTS runs_job ON runs (job_id, id);
             CREATE TABLE IF NOT EXISTS flow_runs (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               flow_id TEXT NOT NULL,
               flow_name TEXT NOT NULL,
               status TEXT NOT NULL,
               started_at INTEGER NOT NULL,
               ended_at INTEGER,
               error TEXT
             );
             CREATE INDEX IF NOT EXISTS flow_runs_flow ON flow_runs (flow_id, id);
             CREATE TABLE IF NOT EXISTS flow_steps (
               flow_run_id INTEGER NOT NULL,
               step_id TEXT NOT NULL,
               ord INTEGER NOT NULL,
               kind TEXT NOT NULL,
               job_id TEXT,
               message TEXT,
               needs TEXT NOT NULL,
               status TEXT NOT NULL,
               run_id INTEGER,
               note TEXT,
               started_at INTEGER,
               ended_at INTEGER,
               PRIMARY KEY (flow_run_id, step_id)
             );
             CREATE TABLE IF NOT EXISTS artifacts (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               run_id INTEGER NOT NULL,
               job_id TEXT NOT NULL,
               path TEXT NOT NULL,
               kind TEXT NOT NULL,
               size INTEGER NOT NULL,
               created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS artifacts_run ON artifacts (run_id);
             CREATE INDEX IF NOT EXISTS artifacts_versions ON artifacts (job_id, path, run_id);
             -- 남은 일 맡기기 (assign.rs): 작업 하나를 Claude 에게 넘긴 기록. state: running · review · done · cancelled
             -- 세션이 만들거나 고친 파일 중 사람이 확인한 것: 확인한 때의 그 파일 시각(at). 그 뒤에 또 고치면 at 이 바뀌어 다시 미확인
             CREATE TABLE IF NOT EXISTS file_seen (
               sid TEXT NOT NULL,
               path TEXT NOT NULL,
               at TEXT NOT NULL,
               PRIMARY KEY (sid, path)
             );
             CREATE TABLE IF NOT EXISTS assignments (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               task_id INTEGER NOT NULL,
               run_id INTEGER,
               mode TEXT NOT NULL,
               power TEXT NOT NULL,
               from_sid TEXT,
               folder TEXT NOT NULL,
               base TEXT,
               state TEXT NOT NULL,
               result TEXT,
               details TEXT,
               feedback TEXT,
               rounds INTEGER NOT NULL DEFAULT 1,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS assignments_task ON assignments (task_id);
             CREATE INDEX IF NOT EXISTS assignments_run ON assignments (run_id);
             CREATE TABLE IF NOT EXISTS requests (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               task_id INTEGER NOT NULL,
               sid TEXT,
               bg_id TEXT,
               folder TEXT NOT NULL,
               kind TEXT NOT NULL,
               message TEXT,
               created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS requests_task ON requests (task_id);
             CREATE TABLE IF NOT EXISTS schedules (
               key TEXT PRIMARY KEY,
               paused INTEGER NOT NULL DEFAULT 0,
               last_check INTEGER,
               missed INTEGER NOT NULL DEFAULT 0,
               missed_at INTEGER,
               last_fired INTEGER,
               note TEXT
             );",
        )?;
        // 예전 DB 에 나중에 생긴 칸을 더한다 (이미 있으면 오류가 나므로 무시)
        for sql in [
            "ALTER TABLE runs ADD COLUMN resumed_from TEXT",
            "ALTER TABLE flow_steps ADD COLUMN context TEXT",
            "ALTER TABLE flow_steps ADD COLUMN opts TEXT",
            "ALTER TABLE assignments ADD COLUMN questions TEXT",
            "ALTER TABLE assignments ADD COLUMN wt TEXT",
            "ALTER TABLE session_tasks ADD COLUMN brief TEXT",
            "ALTER TABLE runs ADD COLUMN trigger TEXT",
            "ALTER TABLE flow_runs ADD COLUMN trigger TEXT",
            "ALTER TABLE flow_runs ADD COLUMN upstream TEXT",
            "ALTER TABLE flow_runs ADD COLUMN ack INTEGER",
            "ALTER TABLE runs ADD COLUMN pruned_at INTEGER",
            "ALTER TABLE flow_steps ADD COLUMN cond TEXT",
            "ALTER TABLE flow_steps ADD COLUMN choices TEXT",
            "ALTER TABLE flow_steps ADD COLUMN choice TEXT",
            "ALTER TABLE runs ADD COLUMN denied TEXT",
            "ALTER TABLE pushes ADD COLUMN repo TEXT",
        ] {
            let _ = c.execute(sql, []);
        }
        Ok(Self(Mutex::new(c)))
    }

    /// 앱 서버가 켜질 때만 부른다: 서버가 꺼질 때 claude 도 같이 꺼지므로, 도는 중으로 남은 실행은 멈춤으로 정리한다.
    /// 워크플로우는 여기서 끝내지 않는다: 엔진이 이어서 몰며(`Engine::resume`) 꺼진 Job 단계는 멈춤으로, 승인 대기는 그대로 둔다.
    pub fn recover(&self) -> rusqlite::Result<()> {
        let c = self.conn();
        let t = now();
        c.execute(
            "UPDATE runs SET status = 'stopped', ended_at = ?1, error = coalesce(error, '서버가 꺼져서 멈춤')
             WHERE status = 'running'",
            params![t],
        )?;
        // Job 이 아직 시작되지 않은 채(run 없이) 도는 중으로 남은 단계는 멈춤으로 (엔진이 이어 받으면 워크플로우를 끝낸다)
        c.execute(
            "UPDATE flow_steps SET status = 'stopped', ended_at = ?1, note = coalesce(note, '서버가 꺼져서 멈춤')
             WHERE status = 'running' AND run_id IS NULL
               AND flow_run_id IN (SELECT id FROM flow_runs WHERE status = 'running')",
            params![t],
        )?;
        // 맡긴 일의 실행이 서버와 함께 꺼졌으면 사람이 보고 정하게 확인 대기로 둔다 (앱 터미널로 넘기던 중에 꺼진 것도)
        c.execute(
            "UPDATE assignments SET state = 'review', updated_at = ?1
             WHERE (state = 'running' AND (run_id IS NULL OR run_id NOT IN (SELECT id FROM runs WHERE status = 'running')))
                OR state = 'handover'",
            params![t],
        )?;
        Ok(())
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 이 세션에서 사람이 확인한 파일: 경로 → 확인한 때의 그 파일 시각
    pub fn seen_files(&self, sid: &str) -> std::collections::HashMap<String, String> {
        self.query("SELECT path, at FROM file_seen WHERE sid = ?1", params![sid], |r| Ok((r.get(0)?, r.get(1)?))).into_iter().collect()
    }

    /// 파일을 확인했다고 적는다: (경로, 그 파일 시각)
    pub fn mark_files_seen(&self, sid: &str, items: &[(String, String)]) {
        let mut c = self.conn();
        let Ok(tx) = c.transaction() else { return };
        for (path, at) in items {
            let _ = tx.execute(
                "INSERT INTO file_seen (sid, path, at) VALUES (?1, ?2, ?3) ON CONFLICT(sid, path) DO UPDATE SET at = excluded.at",
                params![sid, path, at],
            );
        }
        let _ = tx.commit();
    }

    /// 이 Job 이 지금 도는 중인가
    pub fn job_busy(&self, job_id: &str) -> bool {
        self.conn()
            .query_row("SELECT count(*) FROM runs WHERE job_id = ?1 AND status = 'running'", params![job_id], |r| r.get::<_, i64>(0))
            .is_ok_and(|n| n > 0)
    }

    /// 새 실행을 연다. 같은 Job 이 이미 도는 중이면 열지 않는다.
    pub fn start(&self, job_id: &str, job_name: &str, folder: &str, resumed_from: Option<&str>) -> Result<i64, String> {
        let c = self.conn();
        let busy: i64 = c
            .query_row("SELECT count(*) FROM runs WHERE job_id = ?1 AND status = 'running'", params![job_id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if busy > 0 {
            return Err("이 Job 은 이미 도는 중입니다".into());
        }
        c.execute(
            "INSERT INTO runs (job_id, job_name, status, started_at, folder, resumed_from) VALUES (?1, ?2, 'running', ?3, ?4, ?5)",
            params![job_id, job_name, now(), folder, resumed_from],
        )
        .map_err(|e| e.to_string())?;
        Ok(c.last_insert_rowid())
    }

    pub fn set_attempt(&self, id: i64, n: u32) {
        let _ = self.conn().execute("UPDATE runs SET attempt = ?1 WHERE id = ?2", params![n, id]);
    }

    /// 권한이 없어 막힌 도구를 남긴다 (JSON 배열)
    pub fn set_denied(&self, id: i64, denied: &str) {
        let _ = self.conn().execute("UPDATE runs SET denied = ?1 WHERE id = ?2", params![denied, id]);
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
        self.query(sql, [], row)
    }

    pub(crate) fn query<T>(
        &self,
        sql: &str,
        p: impl rusqlite::Params,
        f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let c = self.conn();
        let Ok(mut stmt) = c.prepare(sql) else { return Vec::new() };
        let rows: Vec<T> = match stmt.query_map(p, f) {
            Ok(it) => it.flatten().collect(),
            Err(_) => Vec::new(),
        };
        rows
    }

    // ── 결과물 ──

    pub fn add_artifact(&self, run_id: i64, job_id: &str, path: &str, kind: &str, size: u64) -> Result<i64, String> {
        let c = self.conn();
        c.execute(
            "INSERT INTO artifacts (run_id, job_id, path, kind, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![run_id, job_id, path, kind, size as i64, now()],
        )
        .map_err(e2s)?;
        Ok(c.last_insert_rowid())
    }

    /// 보관 기간이 지나 기록을 지울 실행들: `before` 전에 끝났고 아직 지우지 않은 것.
    /// 끝나지 않은 일에 걸린 실행(승인을 기다리는 워크플로우, 확인을 기다리는 맡긴 일)은 뺀다
    pub fn prunable_runs(&self, before: i64) -> Vec<i64> {
        self.query(
            "SELECT id FROM runs
             WHERE status != 'running' AND pruned_at IS NULL AND coalesce(ended_at, started_at) < ?1
               AND id NOT IN (SELECT run_id FROM assignments WHERE run_id IS NOT NULL AND state IN ('running', 'review', 'handover'))
               AND id NOT IN (SELECT s.run_id FROM flow_steps s JOIN flow_runs f ON f.id = s.flow_run_id
                              WHERE f.status = 'running' AND s.run_id IS NOT NULL)
             ORDER BY id",
            params![before],
            |r| r.get(0),
        )
    }

    /// 여러 실행의 결과물
    pub fn artifacts_for_runs(&self, ids: &[i64]) -> Vec<Artifact> {
        ids.chunks(500)
            .flat_map(|ch| {
                let list = ch.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
                self.query(&format!("SELECT {ART_COLS} FROM artifacts WHERE run_id IN ({list})"), [], art_row)
            })
            .collect()
    }

    /// 기록을 지운 실행: 지운 때를 적고 결과물 줄을 뺀다 (한 번에)
    pub fn mark_pruned(&self, ids: &[i64], at: i64) {
        let mut c = self.conn();
        let Ok(tx) = c.transaction() else { return };
        for ch in ids.chunks(500) {
            let list = ch.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            let _ = tx.execute(&format!("UPDATE runs SET pruned_at = ?1 WHERE id IN ({list})"), params![at]);
            let _ = tx.execute(&format!("DELETE FROM artifacts WHERE run_id IN ({list})"), []);
        }
        let _ = tx.commit();
    }

    #[cfg(test)]
    pub(crate) fn backdate_run(&self, id: i64, at: i64) {
        let _ = self.conn().execute("UPDATE runs SET started_at = ?1, ended_at = CASE WHEN ended_at IS NULL THEN NULL ELSE ?1 END WHERE id = ?2", params![at, id]);
    }

    /// 실행 하나가 남긴 결과물, 경로 이름순.
    pub fn artifacts_for_run(&self, run_id: i64) -> Vec<Artifact> {
        self.query(&format!("SELECT {ART_COLS} FROM artifacts WHERE run_id = ?1 ORDER BY path"), params![run_id], art_row)
    }

    pub fn artifact(&self, id: i64) -> Option<Artifact> {
        self.query(&format!("SELECT {ART_COLS} FROM artifacts WHERE id = ?1"), params![id], art_row).pop()
    }

    /// 같은 Job·같은 경로의 결과물들, 새것부터 (최근 30개).
    pub fn versions(&self, job_id: &str, path: &str) -> Vec<Version> {
        self.query(
            "SELECT id, run_id, created_at FROM artifacts WHERE job_id = ?1 AND path = ?2 ORDER BY run_id DESC LIMIT 30",
            params![job_id, path],
            |r| Ok(Version { id: r.get(0)?, run_id: r.get(1)?, created_at: r.get(2)? }),
        )
    }

    // ── 워크플로우 ──

    /// 워크플로우 실행을 열고 단계를 모두 '앞 단계를 기다림'으로 적는다. 같은 워크플로우가 도는 중이면 열지 않는다.
    /// trigger: None 이면 사람, "schedule" 예약, "after:<실행 번호>" 연계. upstream: 연계일 때 첫 단계 지시문 앞에 붙일 앞 워크플로우의 결과
    pub fn start_flow(&self, flow: &Flow, trigger: Option<&str>, upstream: Option<&str>) -> Result<i64, String> {
        let mut c = self.conn();
        let busy: i64 = c
            .query_row("SELECT count(*) FROM flow_runs WHERE flow_id = ?1 AND status = 'running'", params![flow.id], |r| r.get(0))
            .map_err(e2s)?;
        if busy > 0 {
            return Err("이 워크플로우는 이미 도는 중입니다".into());
        }
        let tx = c.transaction().map_err(e2s)?;
        tx.execute(
            "INSERT INTO flow_runs (flow_id, flow_name, status, started_at, trigger, upstream) VALUES (?1, ?2, 'running', ?3, ?4, ?5)",
            params![flow.id, flow.name, now(), trigger, upstream],
        )
        .map_err(e2s)?;
        let id = tx.last_insert_rowid();
        for (i, s) in flow.steps.iter().enumerate() {
            let needs = serde_json::to_string(&s.needs).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO flow_steps (flow_run_id, step_id, ord, kind, job_id, message, needs, status, context, opts, cond, choices)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8, ?9, ?10, ?11)",
                params![
                    id, s.id, i as i64, s.kind, s.job, s.message, needs, s.context,
                    (!s.opts.is_empty()).then(|| serde_json::to_string(&s.opts).unwrap_or_default()),
                    (!s.when.is_empty()).then(|| serde_json::to_string(&s.when).unwrap_or_default()),
                    (!s.choices.is_empty()).then(|| serde_json::to_string(&s.choices).unwrap_or_default()),
                ],
            )
            .map_err(e2s)?;
        }
        tx.commit().map_err(e2s)?;
        Ok(id)
    }

    /// 단계 상태를 바꾼다. 시작·끝 시각은 상태에 맞춰 저절로 적는다.
    pub fn set_step(&self, flow_run_id: i64, step_id: &str, status: &str, run_id: Option<i64>, note: Option<&str>) {
        let terminal = matches!(status, "success" | "failed" | "stopped" | "skipped");
        let _ = self.conn().execute(
            "UPDATE flow_steps SET status = ?1,
                run_id = coalesce(?2, run_id),
                note = coalesce(?3, note),
                started_at = CASE WHEN ?1 IN ('running', 'waiting') THEN coalesce(started_at, ?4) ELSE started_at END,
                ended_at = CASE WHEN ?5 THEN ?4 ELSE ended_at END
             WHERE flow_run_id = ?6 AND step_id = ?7",
            params![status, run_id, note, now(), terminal, flow_run_id, step_id],
        );
    }

    /// 승인 칸에 사람의 결정을 적는다. 승인을 기다리는 단계가 아니면 오류.
    /// 보기가 있는 승인 칸은 그중 하나(choice)를 골라야 하고, 고르면 승인(성공)으로 친다
    pub fn decide(&self, flow_run_id: i64, step_id: &str, ok: bool, note: Option<&str>, choice: Option<&str>) -> Result<(), String> {
        let step = self.flow_steps(flow_run_id).into_iter().find(|s| s.step_id == step_id);
        let (ok, choice) = match step.as_ref().map(|s| &s.choices).filter(|c| !c.is_empty()) {
            Some(choices) => match choice.map(str::trim).filter(|c| choices.iter().any(|x| x == c)) {
                Some(c) => (true, Some(c.to_string())),
                None => return Err(format!("보기 중 하나를 골라 주세요: {}", choices.join(", "))),
            },
            None => (ok, None),
        };
        let n = self
            .conn()
            .execute(
                "UPDATE flow_steps SET status = ?1, note = ?2, ended_at = ?3, choice = ?6
                 WHERE flow_run_id = ?4 AND step_id = ?5 AND status = 'waiting'",
                params![if ok { "success" } else { "failed" }, note, now(), flow_run_id, step_id, choice],
            )
            .map_err(e2s)?;
        if n == 0 {
            return Err("승인을 기다리는 단계가 아닙니다".into());
        }
        Ok(())
    }

    pub fn finish_flow(&self, id: i64, status: &str, error: Option<&str>) {
        let _ = self.conn().execute(
            "UPDATE flow_runs SET status = ?1, ended_at = ?2, error = ?3 WHERE id = ?4",
            params![status, now(), error, id],
        );
    }

    /// 도는 중인 워크플로우 실행 번호들 (앱을 다시 켰을 때 이어서 몰 것)
    pub fn running_flow_ids(&self) -> Vec<i64> {
        let c = self.conn();
        let Ok(mut q) = c.prepare("SELECT id FROM flow_runs WHERE status = 'running' ORDER BY id") else { return Vec::new() };
        q.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn flow_run(&self, id: i64) -> Option<FlowRun> {
        self.query(&format!("SELECT {FLOW_COLS} FROM flow_runs WHERE id = ?1"), params![id], flow_row).pop()
    }

    /// 한 Job 의 실행들, 새것부터
    pub fn runs_for_job(&self, job_id: &str, limit: i64) -> Vec<Run> {
        self.query(&format!("SELECT {COLS} FROM runs WHERE job_id = ?1 ORDER BY id DESC LIMIT ?2"), params![job_id, limit], row)
    }

    /// 워크플로우 실행 하나에 든 비용: 그 단계들의 Job 실행 비용 합 (아무것도 모르면 None)
    pub fn flow_run_cost(&self, id: i64) -> Option<f64> {
        self.conn()
            .query_row(
                "SELECT sum(r.cost_usd) FROM flow_steps s JOIN runs r ON r.id = s.run_id WHERE s.flow_run_id = ?1",
                params![id],
                |r| r.get::<_, Option<f64>>(0),
            )
            .ok()
            .flatten()
    }

    /// 한 워크플로우의 실행들, 새것부터
    pub fn flow_runs_for(&self, flow_id: &str, limit: i64) -> Vec<FlowRun> {
        self.query(&format!("SELECT {FLOW_COLS} FROM flow_runs WHERE flow_id = ?1 ORDER BY id DESC LIMIT ?2"), params![flow_id, limit], flow_row)
    }

    pub fn recent_flow_runs(&self, limit: i64) -> Vec<FlowRun> {
        self.query(&format!("SELECT {FLOW_COLS} FROM flow_runs ORDER BY id DESC LIMIT ?1"), params![limit], flow_row)
    }

    /// 워크플로우마다 마지막 실행 하나씩.
    pub fn last_flow_run_per_flow(&self) -> Vec<FlowRun> {
        self.query(
            &format!("SELECT {FLOW_COLS} FROM flow_runs WHERE id IN (SELECT max(id) FROM flow_runs GROUP BY flow_id)"),
            [],
            flow_row,
        )
    }

    pub fn flow_steps(&self, flow_run_id: i64) -> Vec<FlowStep> {
        self.query(
            &format!("SELECT {STEP_COLS} FROM flow_steps WHERE flow_run_id = ?1 ORDER BY ord"),
            params![flow_run_id],
            step_row,
        )
    }

    /// 도는 워크플로우에서 승인을 기다리는 단계, 오래된 것부터.
    /// 나를 기다리는 일의 수: 워크플로우 승인 칸 + 확인을 기다리는 맡긴 일 (Dock 배지·메뉴 막대)
    pub fn waiting_count(&self) -> usize {
        let reviews: i64 =
            self.conn().query_row("SELECT count(*) FROM assignments WHERE state = 'review'", [], |r| r.get(0)).unwrap_or(0);
        self.waiting().len() + reviews as usize + self.failures().len()
    }

    /// 예약·연계로 시작해 실패한 워크플로우 실행 중 아직 열어 보지 않은 것 (최근 7일). 나를 기다리는 일에 올라간다
    pub fn failures(&self) -> Vec<FlowRun> {
        self.query(
            &format!(
                "SELECT {FLOW_COLS} FROM flow_runs
                 WHERE status IN ('failed', 'stopped') AND trigger IS NOT NULL AND ack IS NULL AND ended_at > ?1
                 ORDER BY id DESC LIMIT 20"
            ),
            params![now() - 7 * 86400],
            flow_row,
        )
    }

    /// 실행 화면을 열었다 (실패 알림을 나를 기다리는 일에서 내린다)
    pub fn ack_flow(&self, id: i64) -> bool {
        self.conn().execute("UPDATE flow_runs SET ack = 1 WHERE id = ?1 AND ack IS NULL AND status IN ('failed', 'stopped')", params![id]).unwrap_or(0) > 0
    }

    /// 연계로 시작했을 때 첫 단계에 붙일 앞 워크플로우의 결과
    pub fn flow_upstream(&self, id: i64) -> Option<String> {
        self.conn().query_row("SELECT upstream FROM flow_runs WHERE id = ?1", params![id], |r| r.get(0)).optional().ok().flatten().flatten()
    }

    pub fn set_run_trigger(&self, id: i64, trigger: &str) {
        let _ = self.conn().execute("UPDATE runs SET trigger = ?1 WHERE id = ?2", params![trigger, id]);
    }

    // ── 예약 ──

    pub fn schedule_state(&self, key: &str) -> Option<ScheduleState> {
        self.conn()
            .query_row(
                "SELECT paused, last_check, missed, missed_at, last_fired, note FROM schedules WHERE key = ?1",
                params![key],
                |r| {
                    Ok(ScheduleState {
                        paused: r.get::<_, i64>(0)? != 0,
                        last_check: r.get(1)?,
                        missed: r.get(2)?,
                        missed_at: r.get(3)?,
                        last_fired: r.get(4)?,
                        note: r.get(5)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// 여기까지 확인했다고 적는다 (처음이면 만든다)
    pub fn schedule_checked(&self, key: &str, t: i64) {
        let _ = self.conn().execute(
            "INSERT INTO schedules (key, last_check) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET last_check = excluded.last_check",
            params![key, t],
        );
    }

    pub fn schedule_missed(&self, key: &str, n: i64, at: i64) {
        let _ = self.conn().execute(
            "UPDATE schedules SET missed = missed + ?1, missed_at = ?2, note = ?3 WHERE key = ?4",
            params![n, at, "앱이 꺼져 있거나 잠자던 동안 놓침", key],
        );
    }

    /// 예약 시각에 돌렸거나(note 없음) 돌리지 못했다(note 에 이유). 놓친 예약 표시는 사람이 지울 때까지 둔다
    pub fn schedule_fired(&self, key: &str, at: i64, note: Option<&str>) {
        let _ = self.conn().execute(
            "UPDATE schedules SET last_fired = CASE WHEN ?3 IS NULL THEN ?2 ELSE last_fired END,
                                  note = CASE WHEN ?3 IS NULL AND missed > 0 THEN note ELSE ?3 END WHERE key = ?1",
            params![key, at, note],
        );
    }

    /// 켜기·끄기. 다시 켜면 그동안의 예약은 놓친 것으로 세지 않는다
    pub fn set_schedule_paused(&self, key: &str, paused: bool) {
        let _ = self.conn().execute(
            "INSERT INTO schedules (key, paused, last_check) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET paused = excluded.paused, last_check = excluded.last_check",
            params![key, paused as i64, now()],
        );
    }

    /// 놓친 예약 표시를 지운다
    pub fn clear_missed(&self, key: &str) {
        let _ = self.conn().execute("UPDATE schedules SET missed = 0, missed_at = NULL, note = NULL WHERE key = ?1", params![key]);
    }

    pub fn waiting(&self) -> Vec<Waiting> {
        self.query(
            "SELECT s.flow_run_id, r.flow_name, s.step_id, s.message, s.started_at
             FROM flow_steps s JOIN flow_runs r ON r.id = s.flow_run_id
             WHERE s.status = 'waiting' AND r.status = 'running'
             ORDER BY s.started_at, s.flow_run_id",
            [],
            |r| Ok(Waiting { flow_run_id: r.get(0)?, flow_name: r.get(1)?, step_id: r.get(2)?, message: r.get(3)?, since: r.get(4)? }),
        )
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
        let id = db.start("hello", "인사", "/tmp", None).unwrap();
        assert!(db.start("hello", "인사", "/tmp", None).is_err());
        db.set_session(id, "abc");
        db.finish(id, &Finish::success(Some("끝".into()), Some(0.01)));
        let run = db.get(id).unwrap();
        assert_eq!(run.status, "success");
        assert_eq!(run.session_id.as_deref(), Some("abc"));
        assert!(db.start("hello", "인사", "/tmp", None).is_ok());
        assert_eq!(db.recent(10).len(), 2);
        assert_eq!(db.last_per_job().len(), 1);
        drop(db);
        // 다시 열기만 하면 그대로이고, 앱 서버가 recover 해야 멈춤으로 정리된다
        let db = Db::open(&path).unwrap();
        assert_eq!(db.recent(1)[0].status, "running");
        db.recover().unwrap();
        assert_eq!(db.recent(1)[0].status, "stopped");
        let _ = std::fs::remove_file(&path);
    }
}
