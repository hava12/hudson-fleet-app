//! 기록 보관: 설정에서 정한 기간이 지난 Job 실행의 진행 기록(`<data>/logs/<실행 번호>.jsonl`)과
//! 결과물 사본(`<data>/artifacts/<결과물 번호>/`)을 지운다. 끄면(0일) 아무것도 지우지 않는다 (처음 값).
//!
//! 지우지 않는 것: 실행 목록의 줄(언제·무엇이·결과 한 줄·비용), 작업 기록(Tasks), Claude Code·Codex 의 대화 기록,
//! 아직 끝나지 않은 일(도는 실행, 승인을 기다리는 워크플로우의 실행, 확인을 기다리는 맡긴 일의 실행).
//! 설정은 기록 폴더의 `settings.json` 에 둔다.

use crate::{db::Db, runner::Runner};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 고를 수 있는 보관 기간 (일). 0 은 지우지 않음
pub const CHOICES: &[u32] = &[0, 7, 30, 90, 180, 365];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    /// 이 날수가 지난 실행의 기록을 지운다. 0 이면 지우지 않는다
    #[serde(default)]
    pub retention_days: u32,
    /// 마지막으로 지운 때와 양 (화면에 보인다)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Pruned>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Pruned {
    pub at: i64,
    pub runs: usize,
    pub bytes: u64,
}

fn file(data: &Path) -> PathBuf {
    data.join("settings.json")
}

pub fn load(data: &Path) -> Settings {
    std::fs::read_to_string(file(data)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// 임시 파일에 쓰고 바꿔 끼운다 (반쯤 쓴 파일이 남지 않게)
pub fn save(data: &Path, s: &Settings) -> Result<(), String> {
    let path = file(data);
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("설정을 쓰지 못했어요: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("설정을 쓰지 못했어요: {e}"))
}

/// 지울 것: 실행 번호들, 그 실행들의 결과물 폴더, 지우면 비는 양
#[derive(Debug, Default)]
pub struct Plan {
    pub runs: Vec<i64>,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    pub bytes: u64,
}

/// `days` 일이 지난 실행 중 지울 것을 고른다 (지우지는 않는다). days 가 0 이면 비어 있다
pub fn plan(db: &Db, runner: &Runner, days: u32, now: i64) -> Plan {
    let mut p = Plan::default();
    if days == 0 {
        return p;
    }
    p.runs = db.prunable_runs(now - i64::from(days) * 86_400);
    for id in &p.runs {
        let log = runner.log_path(*id);
        if let Ok(m) = std::fs::metadata(&log) {
            p.bytes += m.len();
            p.files.push(log);
        }
    }
    for a in db.artifacts_for_runs(&p.runs) {
        if let Some(dir) = runner.artifact_file(&a).parent().map(Path::to_path_buf) {
            p.bytes += dir_size(&dir);
            p.dirs.push(dir);
        }
    }
    p
}

/// 고른 것을 지우고 실행 줄에 지운 때를 적는다 → (실행 수, 비운 양)
pub fn apply(db: &Db, p: &Plan, now: i64) -> (usize, u64) {
    if p.runs.is_empty() {
        return (0, 0);
    }
    for f in &p.files {
        let _ = std::fs::remove_file(f);
    }
    for d in &p.dirs {
        let _ = std::fs::remove_dir_all(d);
    }
    db.mark_pruned(&p.runs, now);
    (p.runs.len(), p.bytes)
}

/// 설정대로 한 번 정리한다 (끄여 있으면 아무것도 안 함). 지운 것이 있으면 설정의 last 에 적는다
pub fn run(db: &Db, runner: &Runner, data: &Path, now: i64) -> Option<Pruned> {
    let mut s = load(data);
    let p = plan(db, runner, s.retention_days, now);
    let (runs, bytes) = apply(db, &p, now);
    if runs == 0 {
        return None;
    }
    let done = Pruned { at: now, runs, bytes };
    s.last = Some(done.clone());
    let _ = save(data, &s);
    Some(done)
}

/// 지금 쌓인 실행 기록·결과물의 양 (바이트)
pub fn usage(data: &Path) -> u64 {
    dir_size(&data.join("logs")) + dir_size(&data.join("artifacts"))
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Finish;

    #[test]
    fn prunes_only_old_finished_runs_and_keeps_rows() {
        let dir = std::env::temp_dir().join(format!("fleet-retention-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let db = std::sync::Arc::new(Db::open(&dir.join("fleet.db")).unwrap());
        let runner = Runner::new(db.clone(), dir.clone());
        let now = crate::now();

        // 오래된 끝난 실행 (결과물 하나), 오래됐지만 아직 도는 실행, 최근에 끝난 실행
        let old = db.start("a", "A", "/tmp", None).unwrap();
        db.finish(old, &Finish::success(Some("끝".into()), Some(0.5)));
        let art = db.add_artifact(old, "a", "out/r.md", "markdown", 5).unwrap();
        let a = db.artifact(art).unwrap();
        std::fs::create_dir_all(runner.artifact_file(&a).parent().unwrap()).unwrap();
        std::fs::write(runner.artifact_file(&a), "hello").unwrap();
        std::fs::write(runner.log_path(old), "{\"type\":\"fleet\",\"text\":\"x\"}\n").unwrap();
        let running = db.start("b", "B", "/tmp", None).unwrap();
        std::fs::write(runner.log_path(running), "x\n").unwrap();
        let recent = db.start("c", "C", "/tmp", None).unwrap();
        db.finish(recent, &Finish::success(None, None));
        std::fs::write(runner.log_path(recent), "x\n").unwrap();
        // 오래된 것처럼 보이게 시각을 앞으로 당긴다
        db.backdate_run(old, now - 40 * 86_400);
        db.backdate_run(running, now - 40 * 86_400);

        assert!(plan(&db, &runner, 0, now).runs.is_empty(), "끄면 지우지 않는다");
        let p = plan(&db, &runner, 30, now);
        assert_eq!(p.runs, vec![old]);
        assert!(p.bytes >= 5);
        assert_eq!(apply(&db, &p, now), (1, p.bytes));

        assert!(!runner.log_path(old).exists() && !runner.artifact_file(&a).exists());
        assert!(runner.log_path(running).exists() && runner.log_path(recent).exists());
        let kept = db.get(old).unwrap();
        assert_eq!(kept.result.as_deref(), Some("끝"), "실행 줄은 남는다");
        assert_eq!(kept.pruned_at, Some(now));
        assert!(db.artifacts_for_run(old).is_empty());
        assert!(plan(&db, &runner, 30, now).runs.is_empty(), "한 번 지운 것은 다시 고르지 않는다");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_round_trip() {
        let dir = std::env::temp_dir().join(format!("fleet-retention-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir).retention_days, 0, "처음에는 지우지 않음");
        save(&dir, &Settings { retention_days: 30, last: None }).unwrap();
        assert_eq!(load(&dir).retention_days, 30);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
