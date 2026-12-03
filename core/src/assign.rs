//! 남은 일 맡기기: 작업 기록의 남은 일 하나를 Claude 에게 넘겨 뒤에서 돌리고, 끝나면 사람이 확인해 정한다.
//!
//! - 맡기기: 그 일을 남긴 세션의 대화를 복사해 이어서(`--resume <sid> --fork-session`) 그 세션의 폴더에서 돌린다.
//!   대화를 찾지 못하거나 "새로 시작"을 고르면 프로젝트 폴더(없으면 세션 폴더)에서 새 대화로 돌린다.
//! - 실행은 Job 실행기로 돌린다 (Job id `task-<작업 번호>`). 진행 기록·멈추기는 Job 화면과 같다.
//! - 끝나면 '확인 대기'로 두고 알린다. 사람이 [승인]하면 작업을 완료로 닫고(결과 한 줄과 한 일을 적음),
//!   [돌려보내기]하면 의견을 붙여 그 실행의 대화를 이어 다시 돌리고, [그만두기]하면 작업은 그대로 둔다.
//! - 맡긴 claude 는 커밋·push 를 못 하게 막는다. 바뀐 내용은 맡길 때의 git 상태(`git stash create`, 없으면 HEAD)와 비교해 보여 준다.
//! - 작업 기록은 이 앱이 한다. 맡긴 claude 에게는 기록 도구를 쓰지 말고, 마지막 답을 `결과:`·`한 일:` 형식으로 끝내라고 한다.
//!
//! 세션에 요청: 맡기기와 달리 고른 세션이 직접 이어서 한다 (`claude --bg --resume <sid> "요청"`).
//! 그 세션이 끝나 있으면 같은 세션 번호로 뒤에서 이어지고, 열려 있으면 Claude Code 가 복사본을 띄운다.
//! 뒤에서 도는 진짜 세션이라 `claude attach <번호>` 로 열어 대화할 수 있고, 끝나면 세션이 스스로 작업 기록(task_update)을 한다.

use crate::{
    db::Db,
    engine::Hooks,
    job::{Job, home},
    now,
    records::{cut, rows_json},
    runner::{Launch, Runner, SESSION_VARS},
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast::error::RecvError;

/// 조사만: 파일을 바꾸지 않는다
const READ_TOOLS: &[&str] = &[
    "Read",
    "Grep",
    "Glob",
    "WebSearch",
    "WebFetch",
    "TodoWrite",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
];
/// 고치기: 파일 수정과 명령 실행까지
const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit", "Bash"];
/// 늘 막는 것: 커밋·push·되돌리기(사람이 확인한 뒤 커밋한다), 작업 기록 도구(앱이 기록한다)
const DENY: &[&str] = &[
    "Bash(git commit:*)",
    "Bash(git push:*)",
    "Bash(git reset:*)",
    "Bash(git checkout:*)",
    "Bash(git switch:*)",
    "Bash(git restore:*)",
    "Bash(git clean:*)",
    "Bash(git stash:*)",
    "Bash(git rebase:*)",
    "mcp__hudson-fleet",
];
/// 바뀐 내용(diff)을 이만큼만 보여 준다
const DIFF_MAX: usize = 150_000;

pub struct Assigner {
    db: Arc<Db>,
    runner: Arc<Runner>,
    hooks: Hooks,
    /// Claude Code 대화 기록 폴더 (~/.claude/projects). 시험에서는 바꾼다
    pub projects_dir: PathBuf,
    /// 맡기기·결정·실행 끝남 처리를 한 번에 하나씩
    gate: Mutex<()>,
}

/// 맡길 작업과 그 주변 (작업, 프로젝트, 그 일을 남긴 세션)
struct Task {
    id: i64,
    sid: String,
    text: String,
    details: Vec<String>,
    note: Option<String>,
    status: String,
    project: Option<String>,
    done_when: Option<String>,
    project_folder: Option<String>,
    session_cwd: Option<String>,
    session_title: Option<String>,
    project_id: Option<i64>,
    /// 남은 일 형식 (## 왜 · ## 할 일 · ## 완료 조건 · ## 지금 상태 · ## 참고)
    brief: Option<String>,
}

/// 어디서 어떻게 돌릴지
struct Plan {
    folder: String,
    resume: Option<String>,
    /// 실제로 쓰는 방식: continue · fresh
    mode: &'static str,
    note: Option<String>,
}

impl Assigner {
    pub fn new(db: Arc<Db>, runner: Arc<Runner>, hooks: Hooks) -> Self {
        Self { db, runner, hooks, projects_dir: home().join(".claude/projects"), gate: Mutex::new(()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn task(&self, id: i64) -> Result<Task, String> {
        let c = self.db.conn();
        c.query_row(
            "SELECT t.id, t.sid, t.text, t.details, t.note, t.status, p.name, p.done_when, p.folder, s.cwd,
                    coalesce(nullif(s.my_title, ''), s.title), t.project_id, t.brief
             FROM session_tasks t
             LEFT JOIN projects p ON p.id = t.project_id
             LEFT JOIN sessions s ON s.sid = t.sid
             WHERE t.id = ?1",
            params![id],
            |r| {
                let details: Option<String> = r.get(3)?;
                Ok(Task {
                    id: r.get(0)?,
                    sid: r.get(1)?,
                    text: r.get(2)?,
                    details: details
                        .and_then(|d| serde_json::from_str::<Vec<String>>(&d).ok())
                        .unwrap_or_default(),
                    note: r.get(4)?,
                    status: r.get(5)?,
                    project: r.get(6)?,
                    done_when: r.get(7)?,
                    project_folder: r.get(8)?,
                    session_cwd: r.get(9)?,
                    session_title: r.get(10)?,
                    project_id: r.get(11)?,
                    brief: r.get(12)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("작업 #{id} 이 없습니다"))
    }

    /// 그 세션의 대화 기록 파일
    fn transcript(&self, sid: &str) -> Option<PathBuf> {
        if !crate::records::valid_sid(sid) {
            return None;
        }
        let name = format!("{sid}.jsonl");
        std::fs::read_dir(&self.projects_dir).ok()?.flatten().map(|d| d.path().join(&name)).find(|p| p.is_file())
    }

    /// 대화 기록에 적힌 그 세션의 폴더 (`claude --resume` 은 이 폴더에서 해야 대화를 찾는다)
    fn cwd_of(transcript: &Path) -> Option<String> {
        let f = std::fs::File::open(transcript).ok()?;
        BufReader::new(f)
            .lines()
            .take(200)
            .map_while(Result::ok)
            .find_map(|l| serde_json::from_str::<Value>(&l).ok()?.get("cwd")?.as_str().map(String::from))
    }

    fn plan(&self, t: &Task, mode: &str) -> Result<Plan, String> {
        let is_dir = |p: &String| Path::new(p).is_dir();
        let transcript = self.transcript(&t.sid);
        let session_cwd = transcript.as_deref().and_then(Self::cwd_of).or_else(|| t.session_cwd.clone()).filter(is_dir);
        let mut note = None;
        if mode == "continue" {
            if let (Some(_), Some(cwd)) = (&transcript, &session_cwd) {
                return Ok(Plan { folder: cwd.clone(), resume: Some(t.sid.clone()), mode: "continue", note: None });
            }
            note = Some("그 일을 남긴 세션의 대화를 찾지 못해 새 대화로 시작해요".to_string());
        }
        let folder = t.project_folder.clone().filter(is_dir).or(session_cwd).ok_or(
            "어느 폴더에서 할지 알 수 없어요. 프로젝트에 코드 폴더를 적거나, 그 일을 남긴 세션의 폴더가 있어야 해요",
        )?;
        Ok(Plan { folder, resume: None, mode: "fresh", note })
    }

    /// 맡기기 창에 보일 것: 두 방식 각각 어디서 어떻게 돌지
    pub fn preview(&self, task_id: i64) -> Result<Value, String> {
        let t = self.task(task_id)?;
        let show = |p: Result<Plan, String>| match p {
            Ok(p) => json!({ "ok": true, "folder": p.folder, "mode": p.mode, "note": p.note }),
            Err(e) => json!({ "ok": false, "error": e }),
        };
        Ok(json!({
            "task": { "id": t.id, "text": t.text, "status": t.status, "project": t.project },
            "session": t.session_title,
            "continue": show(self.plan(&t, "continue")),
            "fresh": show(self.plan(&t, "fresh")),
            "active": self.active_for(task_id),
        }))
    }

    fn active_for(&self, task_id: i64) -> Option<i64> {
        self.db
            .conn()
            .query_row(
                "SELECT id FROM assignments WHERE task_id = ?1 AND state IN ('running', 'review') ORDER BY id DESC LIMIT 1",
                params![task_id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    fn job(t: &Task, folder: &str, power: &str, prompt: String) -> Job {
        let mut tools: Vec<String> = READ_TOOLS.iter().map(|s| s.to_string()).collect();
        if power == "edit" {
            tools.extend(EDIT_TOOLS.iter().map(|s| s.to_string()));
        }
        Job {
            id: format!("task-{}", t.id),
            file: String::new(),
            name: cut(&format!("맡긴 일 #{}: {}", t.id, t.text), 80),
            folder: folder.to_string(),
            prompt,
            check: None,
            tools,
            deny: DENY.iter().map(|s| s.to_string()).collect(),
            model: None,
            effort: None,
            session: None,
            timeout_secs: 30 * 60,
            retry: 0,
            artifacts: Vec::new(),
            schedule: None,
        }
    }

    /// 작업 내용: 남은 일 형식이 있으면 그것, 없으면 설명 줄들. 멈춘 이유, 프로젝트와 완료 조건
    fn describe(t: &Task) -> String {
        let mut p = String::new();
        match t.brief.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            Some(b) => {
                p.push_str(b);
                p.push('\n');
            }
            None => {
                for d in &t.details {
                    p.push_str(&format!("- {d}\n"));
                }
            }
        }
        if t.status == "stopped" {
            if let Some(n) = t.note.as_deref().filter(|n| !n.trim().is_empty()) {
                p.push_str(&format!("지난번에 멈춘 이유: {n}\n"));
            }
        }
        if let Some(name) = &t.project {
            p.push_str(&format!("프로젝트: {name}"));
            if let Some(w) = t.done_when.as_deref().filter(|w| !w.is_empty()) {
                p.push_str(&format!(" (완료 조건: {w})"));
            }
            p.push('\n');
        }
        p
    }

    fn prompt(t: &Task, power: &str) -> String {
        let mut p = format!("[맡긴 일] 작업 #{}: {}\n", t.id, t.text);
        p.push_str(&Self::describe(t));
        p.push_str("\n지킬 것:\n- 이 일만 하고 끝나면 멈추세요. 사람이 결과를 확인한 뒤 승인합니다.\n");
        p.push_str("- 커밋·push·되돌리기는 하지 마세요. 바꾼 내용은 사람이 확인하고 커밋합니다.\n");
        p.push_str("- 작업 기록 도구(mcp__hudson-fleet__*)는 쓰지 마세요. 이 앱이 대신 기록합니다.\n");
        if power != "edit" {
            p.push_str("- 파일을 바꾸지 말고 조사·정리만 하세요.\n");
        }
        p.push_str("- 사람이 정해야 할 것이 있으면 추측해서 진행하지 말고, 무엇을 정해야 하는지 적고 멈추세요.\n");
        p.push_str(FORMAT);
        p
    }

    // ── 세션에 요청 ──

    /// 세션에 보낼 요청 글
    fn request_prompt(t: &Task, message: &str) -> String {
        let mut p = format!("[hudson-fleet 요청] 작업 기록에 남은 일 #{} 를 해 주세요.\n\n# {}\n", t.id, t.text);
        p.push_str(&Self::describe(t));
        if !message.trim().is_empty() {
            p.push_str(&format!("\n요청한 사람이 덧붙인 말:\n{}\n", message.trim()));
        }
        p.push_str(&format!(
            "\n기록 (작업 기록 도구 mcp__hudson-fleet__*):\n\
             - 이 일은 이미 작업 #{id} 로 있으니 task_start 로 새로 만들지 마세요.\n\
             - 끝나면 task_update(id={id}, status=\"done\") 로 닫으세요. note 에 결과를, 코드를 바꿨으면 flow 도 남깁니다.\n\
             - 끝내지 못하면 task_update(id={id}, status=\"stopped\") 에 멈춘 이유를 적고, brief 의 완료 조건 체크와 ## 지금 상태를 고쳐 주세요.\n\
             - 사람이 정해야 할 것이 있으면 추측하지 말고 물어보세요.\n",
            id = t.id
        ));
        p
    }

    /// 세션에 요청 창: 고를 수 있는 세션(그 일을 남긴 세션, 같은 프로젝트의 세션, 같은 폴더의 열린 세션)과 새 세션.
    /// live: 지금 열려 있는 세션들 (claude agents 목록)
    pub fn request_preview(&self, task_id: i64, live: &[Value]) -> Result<Value, String> {
        let t = self.task(task_id)?;
        let is_dir = |p: &String| Path::new(p).is_dir();
        let live_ids: HashSet<&str> = live.iter().filter_map(|s| s["sessionId"].as_str()).collect();
        let mut cands: Vec<(String, &str)> = vec![(t.sid.clone(), "left")];
        if let Some(pid) = t.project_id {
            let rows = rows_json(
                &self.db.conn(),
                "SELECT t.sid, max(t.updated_at) AS m FROM session_tasks t LEFT JOIN sessions s ON s.sid = t.sid
                 WHERE t.project_id = ?1 AND s.deleted_at IS NULL GROUP BY t.sid ORDER BY m DESC LIMIT 8",
                params![pid],
            );
            cands.extend(rows.iter().map(|r| (r["sid"].as_str().unwrap_or("").to_string(), "project")));
        }
        let home_folder = t.project_folder.clone().filter(is_dir).or(t.session_cwd.clone());
        for s in live {
            if s["kind"] != "auto" && s["cwd"].as_str().is_some_and(|c| Some(c) == home_folder.as_deref()) {
                cands.push((s["sessionId"].as_str().unwrap_or("").to_string(), "live"));
            }
        }
        let mut seen = HashSet::new();
        let mut sessions = Vec::new();
        for (sid, why) in cands {
            if sid.is_empty() || !seen.insert(sid.clone()) {
                continue;
            }
            // 화면에 보일 이름: 내가 붙인 제목 → 세션 제목 → 세션 이름 (열린 세션은 목록의 이름)
            let title: Option<String> = self
                .db
                .conn()
                .query_row(
                    "SELECT coalesce(nullif(my_title, ''), nullif(title, ''), nullif(name, '')) FROM sessions WHERE sid = ?1",
                    params![sid],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten()
                .flatten()
                .or_else(|| live.iter().find(|s| s["sessionId"] == sid.as_str()).and_then(|s| s["name"].as_str().map(String::from)));
            let Some(folder) = self.transcript(&sid).as_deref().and_then(Self::cwd_of).filter(is_dir) else { continue };
            let live = live_ids.contains(sid.as_str());
            sessions.push(json!({
                "sid": sid, "title": title, "why": why, "folder": folder, "live": live,
                "how": if live { "copy" } else { "continue" },
            }));
        }
        let fresh = match self.plan(&t, "fresh") {
            Ok(p) => json!({ "ok": true, "folder": p.folder }),
            Err(e) => json!({ "ok": false, "error": e }),
        };
        let last = rows_json(&self.db.conn(), "SELECT * FROM requests WHERE task_id = ?1 ORDER BY id DESC LIMIT 1", params![task_id]).pop();
        Ok(json!({
            "task": { "id": t.id, "text": t.text, "status": t.status, "project": t.project },
            "sessions": sessions,
            "fresh": fresh,
            "last": last,
            "active": self.active_for(task_id),
        }))
    }

    /// 고른 세션(sid, 없으면 새 세션)에 작업 하나를 요청한다. `claude --bg [--resume <sid>] "요청"` 을 그 세션의 폴더에서 돌린다.
    /// extra: 고른 모델·effort (talk::model_args)
    pub fn request(&self, task_id: i64, sid: Option<&str>, message: &str, extra: &[String], is_live: &dyn Fn(&str) -> bool) -> Result<Value, String> {
        let _g = self.lock();
        let t = self.task(task_id)?;
        if !["todo", "stopped"].contains(&t.status.as_str()) {
            return Err("남은 일(할 일·중단)만 요청할 수 있어요".into());
        }
        if self.active_for(task_id).is_some() {
            return Err("맡겨서 도는 중이에요. 맡긴 일을 그만둔 뒤 요청하세요".into());
        }
        let (folder, resume, mut kind) = match sid.filter(|s| !s.is_empty()) {
            Some(sid) => {
                let tr = self.transcript(sid).ok_or("그 세션의 대화 기록을 찾지 못했어요")?;
                let folder = Self::cwd_of(&tr).filter(|p| Path::new(p).is_dir()).ok_or("그 세션의 폴더를 찾지 못했어요")?;
                (folder, Some(sid.to_string()), if is_live(sid) { "copy" } else { "continue" })
            }
            None => (self.plan(&t, "fresh")?.folder, None, "new"),
        };
        let mut cmd = Command::new(self.runner.claude_bin());
        cmd.arg("--bg");
        if let Some(r) = &resume {
            cmd.args(["--resume", r]);
        }
        cmd.args(extra).arg(Self::request_prompt(&t, message)).current_dir(&folder).stdin(Stdio::null());
        // 이 앱이 Claude Code 세션 안에서 떴어도 바깥 세션으로 띄운다
        for v in SESSION_VARS {
            cmd.env_remove(v);
        }
        let out = cmd.output().map_err(|e| format!("claude 를 실행하지 못했어요: {e}"))?;
        let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if text.contains("not trusted") {
            return Err(format!(
                "이 폴더는 아직 Claude Code 가 신뢰하지 않아요: {folder}\n터미널에서 그 폴더로 가 claude 를 한 번 열고 신뢰를 허락한 뒤 다시 요청하세요"
            ));
        }
        let bg = parse_bg_id(&text).ok_or_else(|| format!("세션을 띄우지 못했어요: {}", cut(text.trim(), 300)))?;
        if kind == "continue" && text.to_lowercase().contains("copy") {
            kind = "copy";
        }
        let target = if kind == "continue" { resume.clone() } else { self.find_session(&bg) };
        let c = self.db.conn();
        c.execute(
            "INSERT INTO requests (task_id, sid, bg_id, folder, kind, message, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![task_id, target, bg, folder, kind, (!message.trim().is_empty()).then(|| cut(message.trim(), 2000)), now()],
        )
        .map_err(|e| e.to_string())?;
        let id = c.last_insert_rowid();
        drop(c);
        if t.status == "stopped" {
            self.db.set_task(task_id, "human", Some("todo"), None, None, None, None, None, None, None, false);
        }
        Ok(json!({ "id": id, "bg_id": bg, "sid": target, "kind": kind, "folder": folder, "attach": format!("claude attach {bg}") }))
    }

    /// 방금 띄운 뒤의 세션(짧은 번호)의 세션 id. claude agents 목록에 나타날 때까지 잠깐 기다린다
    fn find_session(&self, bg: &str) -> Option<String> {
        for _ in 0..8 {
            let mut cmd = Command::new(self.runner.claude_bin());
            cmd.args(["agents", "--json", "--all"]).current_dir(home()).stdin(Stdio::null());
            for v in SESSION_VARS {
                cmd.env_remove(v);
            }
            if let Ok(o) = cmd.output()
                && let Ok(Value::Array(a)) = serde_json::from_slice::<Value>(&o.stdout)
                && let Some(s) = a.iter().find(|s| s["id"] == bg).and_then(|s| s["sessionId"].as_str())
            {
                return Some(s.to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        None
    }

    /// 작업 하나를 맡긴다. mode: continue(그 일을 남긴 세션 이어서) · fresh, power: edit(고치기) · read(조사만)
    pub fn assign(&self, task_id: i64, mode: &str, power: &str) -> Result<Value, String> {
        if !["continue", "fresh"].contains(&mode) || !["edit", "read"].contains(&power) {
            return Err("mode 는 continue·fresh, power 는 edit·read 만 됩니다".into());
        }
        let _g = self.lock();
        let t = self.task(task_id)?;
        if !["todo", "stopped"].contains(&t.status.as_str()) {
            return Err("남은 일(할 일·중단)만 맡길 수 있어요".into());
        }
        if self.active_for(task_id).is_some() {
            return Err("이미 맡긴 일이에요. 맡긴 일에서 확인하거나 그만두세요".into());
        }
        let plan = self.plan(&t, mode)?;
        let base = git_base(&plan.folder);
        let job = Self::job(&t, &plan.folder, power, Self::prompt(&t, power));
        let run_id = self.runner.start_with(job, Launch { resume: plan.resume.clone(), ..Launch::default() })?;
        let t0 = now();
        let id = {
            let c = self.db.conn();
            c.execute(
                "INSERT INTO assignments (task_id, run_id, mode, power, from_sid, folder, base, state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'running', ?8, ?8)",
                params![task_id, run_id, plan.mode, power, plan.resume, plan.folder, base, t0],
            )
            .map_err(|e| e.to_string())?;
            c.last_insert_rowid()
        };
        // 아주 빨리 끝났으면 끝남 알림을 놓쳤을 수 있다
        self.settle(run_id);
        Ok(json!({ "id": id, "run_id": run_id, "mode": plan.mode, "folder": plan.folder, "note": plan.note }))
    }

    /// 실행이 끝났으면 그 맡긴 일을 확인 대기로 옮긴다. 이미 옮겼으면 아무것도 안 한다.
    fn settle(&self, run_id: i64) {
        let Some(run) = self.db.get(run_id) else { return };
        if run.status == "running" {
            return;
        }
        let (summary, details) = parse_result(run.result.as_deref().unwrap_or(""));
        let summary = summary.or_else(|| match run.status.as_str() {
            "stopped" => Some("멈춤".to_string()),
            "failed" => Some(format!("실패: {}", run.error.clone().unwrap_or_default())),
            _ => None,
        });
        let changed = self
            .db
            .conn()
            .execute(
                "UPDATE assignments SET state = 'review', result = ?1, details = ?2, updated_at = ?3
                 WHERE run_id = ?4 AND state = 'running'",
                params![summary, serde_json::to_string(&details).ok(), now(), run_id],
            )
            .unwrap_or(0);
        if changed == 0 {
            return;
        }
        if let Some(hook) = &self.hooks.on_approval {
            hook("맡긴 일을 확인해 주세요", &cut(&run.job_name, 80));
        }
        self.count_changed();
    }

    fn count_changed(&self) {
        if let Some(hook) = &self.hooks.on_waiting_count {
            hook(self.db.waiting_count());
        }
    }

    /// 실행이 끝날 때마다 맡긴 일인지 보고 확인 대기로 옮긴다 (앱 서버가 켜질 때 한 번 띄운다).
    pub async fn listen(self: Arc<Self>) {
        let mut done = self.runner.subscribe();
        loop {
            match done.recv().await {
                Ok(run_id) => {
                    let me = self.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _g = me.lock();
                        me.settle(run_id)
                    })
                    .await;
                }
                Err(RecvError::Lagged(_)) => {
                    // 놓친 것이 있으면 도는 중인 맡긴 일을 모두 다시 본다
                    let me = self.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _g = me.lock();
                        let runs: Vec<i64> = rows_json(
                            &me.db.conn(),
                            "SELECT run_id FROM assignments WHERE state = 'running' AND run_id IS NOT NULL",
                            [],
                        )
                        .into_iter()
                        .filter_map(|r| r["run_id"].as_i64())
                        .collect();
                        for r in runs {
                            me.settle(r);
                        }
                    })
                    .await;
                }
                Err(RecvError::Closed) => break,
            }
        }
    }

    fn row(&self, id: i64) -> Result<Value, String> {
        rows_json(&self.db.conn(), "SELECT * FROM assignments WHERE id = ?1", params![id])
            .into_iter()
            .next()
            .ok_or_else(|| format!("맡긴 일 #{id} 이 없습니다"))
    }

    /// 사람의 결정. approve: 작업을 완료로 닫음 · return: 의견을 붙여 다시 맡김 · cancel: 그만둠 (작업은 그대로)
    pub fn decide(&self, id: i64, action: &str, feedback: Option<&str>) -> Result<Value, String> {
        let _g = self.lock();
        let a = self.row(id)?;
        let state = a["state"].as_str().unwrap_or("");
        let task_id = a["task_id"].as_i64().unwrap_or(0);
        let run_id = a["run_id"].as_i64();
        let t0 = now();
        match action {
            "approve" => {
                if state != "review" {
                    return Err("확인 대기인 맡긴 일만 승인할 수 있어요".into());
                }
                let details: Vec<String> = a["details"].as_str().and_then(|d| serde_json::from_str(d).ok()).unwrap_or_default();
                let note = a["result"].as_str().filter(|r| !r.is_empty()).map(String::from).unwrap_or_else(|| "맡긴 일을 확인하고 승인함".into());
                let note = format!("{note} (맡긴 일 #{id} 승인)");
                let details = (!details.is_empty()).then(|| json!(details));
                if !self.db.set_task(task_id, "human", Some("done"), None, None, details.as_ref(), Some(&note), None, None, None, false) {
                    return Err(format!("작업 #{task_id} 을 닫지 못했어요 (지운 작업일 수 있어요)"));
                }
                self.set_state(id, "done", t0)?;
            }
            "return" => {
                if state != "review" {
                    return Err("확인 대기인 맡긴 일만 돌려보낼 수 있어요".into());
                }
                let feedback = feedback.map(str::trim).filter(|f| !f.is_empty()).ok_or("돌려보낼 때는 의견을 적어 주세요")?;
                let t = self.task(task_id)?;
                let power = a["power"].as_str().unwrap_or("edit").to_string();
                let folder = a["folder"].as_str().unwrap_or("").to_string();
                let last = run_id.and_then(|r| self.db.get(r));
                let resume = last.as_ref().and_then(|r| r.session_id.clone());
                let prompt = match &resume {
                    // 앞 실행의 대화를 이어서: 의견만 준다
                    Some(_) => format!(
                        "[돌려보냄] 작업 #{} 의 결과를 사람이 확인하고 돌려보냈습니다.\n사람의 의견: {feedback}\n\n의견대로 고치세요. 지킬 것은 앞과 같습니다.\n{FORMAT}",
                        t.id
                    ),
                    // 대화를 이을 수 없으면 처음 지시에 의견을 붙인다
                    None => format!("{}\n[돌려보냄] 앞서 한 결과에 대한 사람의 의견: {feedback}\n", Self::prompt(&t, &power)),
                };
                let job = Self::job(&t, &folder, &power, prompt);
                let new_run = self.runner.start_with(job, Launch { resume, ..Launch::default() })?;
                let all = match a["feedback"].as_str().filter(|f| !f.is_empty()) {
                    Some(old) => format!("{old}\n{feedback}"),
                    None => feedback.to_string(),
                };
                self.db
                    .conn()
                    .execute(
                        "UPDATE assignments SET state = 'running', run_id = ?1, feedback = ?2, rounds = rounds + 1,
                           result = NULL, details = NULL, updated_at = ?3 WHERE id = ?4",
                        params![new_run, all, t0, id],
                    )
                    .map_err(|e| e.to_string())?;
                self.settle(new_run);
            }
            "cancel" => {
                if !["running", "review"].contains(&state) {
                    return Err("이미 끝난 맡긴 일이에요".into());
                }
                if let Some(r) = run_id {
                    self.runner.stop(r);
                }
                self.set_state(id, "cancelled", t0)?;
            }
            _ => return Err("approve·return·cancel 만 됩니다".into()),
        }
        self.count_changed();
        self.row(id)
    }

    fn set_state(&self, id: i64, state: &str, t: i64) -> Result<(), String> {
        self.db
            .conn()
            .execute("UPDATE assignments SET state = ?1, updated_at = ?2 WHERE id = ?3", params![state, t, id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    const LIST: &'static str = "SELECT a.id, a.task_id, a.run_id, a.mode, a.power, a.folder, a.state, a.result, a.details, a.feedback,
              a.rounds, a.created_at, a.updated_at, coalesce(t.text, '(지운 작업)') AS text, t.project_id, p.name AS project,
              r.status AS run_status, r.started_at AS run_started, r.ended_at AS run_ended
         FROM assignments a
         LEFT JOIN session_tasks t ON t.id = a.task_id
         LEFT JOIN projects p ON p.id = t.project_id
         LEFT JOIN runs r ON r.id = a.run_id";

    /// 도는 중이거나 확인을 기다리는 맡긴 일 (확인 대기가 먼저)
    pub fn active(&self) -> Vec<Value> {
        let mut rows = rows_json(
            &self.db.conn(),
            &format!("{} WHERE a.state IN ('running', 'review') ORDER BY a.state = 'review' DESC, a.id DESC", Self::LIST),
            [],
        );
        for r in &mut rows {
            decode_details(r);
        }
        rows
    }

    /// 맡긴 일 하나: 지난 실행들, 바뀐 내용
    pub fn detail(&self, id: i64) -> Result<Value, String> {
        let mut a = rows_json(&self.db.conn(), &format!("{} WHERE a.id = ?1", Self::LIST), params![id])
            .into_iter()
            .next()
            .ok_or_else(|| format!("맡긴 일 #{id} 이 없습니다"))?;
        decode_details(&mut a);
        let task_id = a["task_id"].as_i64().unwrap_or(0);
        let since = a["created_at"].as_i64().unwrap_or(0);
        let runs = rows_json(
            &self.db.conn(),
            "SELECT id, status, started_at, ended_at, result, cost_usd FROM runs WHERE job_id = ?1 AND started_at >= ?2 ORDER BY id",
            params![format!("task-{task_id}"), since],
        );
        let base: Option<String> = self.db.conn().query_row("SELECT base FROM assignments WHERE id = ?1", params![id], |r| r.get(0)).ok().flatten();
        let folder = a["folder"].as_str().unwrap_or("").to_string();
        a["runs"] = json!(runs);
        a["changes"] = changes(&folder, base.as_deref(), since);
        Ok(a)
    }
}

/// 맡긴 claude 의 마지막 답 형식
const FORMAT: &str = "\n마지막 답은 이렇게 끝내세요:\n결과: (한 줄. 무엇을 했는지, 못 했으면 왜인지)\n한 일:\n- (한 일 1~3줄)\n";

/// `claude --bg` 출력에서 뒤의 세션 짧은 번호 ("backgrounded · a3ecd4b0", 없으면 "claude attach a3ecd4b0")
pub(crate) fn parse_bg_id(text: &str) -> Option<String> {
    let token = |rest: &str| rest.split_whitespace().next().map(|t| t.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-').to_string());
    text.lines()
        .find_map(|l| l.split_once("backgrounded · ").and_then(|(_, r)| token(r)))
        .or_else(|| text.lines().find_map(|l| l.split_once("claude attach ").and_then(|(_, r)| token(r))))
        .filter(|t| !t.is_empty())
}

fn decode_details(r: &mut Value) {
    let d = r["details"].as_str().and_then(|d| serde_json::from_str::<Value>(d).ok()).unwrap_or(json!([]));
    r["details"] = d;
}

/// 마지막 답에서 `결과:` 한 줄과 `한 일:` 아래 줄들(최대 3)을 꺼낸다.
pub fn parse_result(text: &str) -> (Option<String>, Vec<String>) {
    let clean = |l: &str| l.trim().trim_matches('*').trim().to_string();
    let mut summary = None;
    let mut details = Vec::new();
    let mut in_list = false;
    for line in text.lines() {
        let l = clean(line);
        if let Some(rest) = l.strip_prefix("결과:").or_else(|| l.strip_prefix("결과 :")) {
            let rest = rest.trim().trim_matches('*').trim();
            if !rest.is_empty() {
                summary = Some(cut(rest, 200));
            }
            in_list = false;
        } else if l.starts_with("한 일") {
            in_list = true;
        } else if in_list {
            match l.strip_prefix("- ").or_else(|| l.strip_prefix("• ")).or_else(|| l.strip_prefix("* ")) {
                Some(item) if details.len() < 3 => details.push(cut(item.trim(), 120)),
                Some(_) => {}
                None if l.is_empty() => {}
                None => in_list = false,
            }
        }
    }
    (summary, details)
}

fn git(folder: &str, args: &[&str]) -> Option<String> {
    let o = Command::new("git").arg("-C").arg(folder).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// 맡길 때의 git 상태: 커밋 안 된 변경까지 담은 커밋(`git stash create`, 저장소는 바꾸지 않음), 없으면 HEAD
fn git_base(folder: &str) -> Option<String> {
    if git(folder, &["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return None;
    }
    let stash = git(folder, &["stash", "create"]).unwrap_or_default();
    let stash = stash.trim();
    if !stash.is_empty() {
        return Some(stash.to_string());
    }
    git(folder, &["rev-parse", "HEAD"]).map(|h| h.trim().to_string()).filter(|h| !h.is_empty())
}

/// 맡긴 뒤 바뀐 내용: 맡길 때 상태와 지금 작업 폴더의 차이, 그리고 그 뒤 생긴 새 파일
fn changes(folder: &str, base: Option<&str>, since: i64) -> Value {
    let Some(base) = base else {
        return json!({ "git": false });
    };
    let stat = git(folder, &["diff", "--stat", base]).unwrap_or_default();
    let mut diff = git(folder, &["diff", base]).unwrap_or_default();
    let truncated = diff.len() > DIFF_MAX;
    if truncated {
        let mut end = DIFF_MAX;
        while !diff.is_char_boundary(end) {
            end -= 1;
        }
        diff.truncate(end);
    }
    let new_files: Vec<String> = git(folder, &["ls-files", "--others", "--exclude-standard"])
        .unwrap_or_default()
        .lines()
        .filter(|f| {
            std::fs::metadata(Path::new(folder).join(f))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|t| t.as_secs() as i64 >= since - 2)
        })
        .take(50)
        .map(String::from)
        .collect();
    json!({ "git": true, "stat": stat.trim_end(), "diff": diff, "truncated": truncated, "new_files": new_files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    /// 가짜 claude: 받은 옵션과 지시문을 calls/<pid>.log 에 적고, 지시문에 따라 파일을 고치고, 형식에 맞춘 마지막 답을 낸다.
    const FAKE: &str = r#"#!/bin/sh
d="$(dirname "$0")"
case "$1" in
  --bg)
    printf 'ARGS %s\nCWD %s\n' "$*" "$(pwd)" > "$d/bg.log"
    [ -f "$d/untrusted" ] && { echo "Workspace not trusted. Run \`claude\` in $(pwd) once and accept the trust prompt, then retry."; exit 0; }
    printf 'Starting background service…\nbackgrounded · fakebg01\n  claude attach fakebg01    open in this terminal\n'
    exit 0 ;;
  agents)
    echo '[{"id":"fakebg01","sessionId":"99999999-2222-3333-4444-555555555555","kind":"background","status":"idle"}]'
    exit 0 ;;
esac
p=$(cat)
mkdir -p "$d/calls"
printf 'ARGS %s\nCWD %s\n%s\n' "$*" "$(pwd)" "$p" > "$d/calls/$$.log"
echo '{"type":"system","subtype":"init","session_id":"run'$$'","model":"fake"}'
case "$p" in
  *돌려보냄*) echo "고침" >> notes.txt; r='결과: 의견대로 고쳤어요\n한 일:\n- notes.txt 를 고쳤다' ;;
  *) echo "처음" > notes.txt; r='했어요.\n\n**결과:** notes.txt 를 만들었어요\n한 일:\n- notes.txt 를 만들었다\n- 내용을 적었다' ;;
esac
printf '{"type":"result","subtype":"success","is_error":false,"result":"%s","total_cost_usd":0}\n' "$r"
"#;

    const SID: &str = "11111111-2222-3333-4444-555555555555";

    struct Bench {
        dir: PathBuf,
        db: Arc<Db>,
        asg: Arc<Assigner>,
        alerts: Arc<AtomicUsize>,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn bench(name: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("fleet-assign-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        // 작업 폴더는 git 저장소 (커밋 하나)
        for args in [vec!["init", "-q"], vec!["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "처음"]] {
            assert!(Command::new("git").arg("-C").arg(&work).args(&args).status().unwrap().success());
        }
        // 그 일을 남긴 세션의 대화 기록 (폴더가 적혀 있음)
        let projects = dir.join("projects");
        std::fs::create_dir_all(projects.join("-work")).unwrap();
        std::fs::write(
            projects.join("-work").join(format!("{SID}.jsonl")),
            format!("{}\n", json!({ "type": "user", "cwd": work.to_string_lossy() })),
        )
        .unwrap();
        let fake = dir.join("fake-claude");
        std::fs::write(&fake, FAKE).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let db = Arc::new(Db::open(&dir.join("fleet.db")).unwrap());
        let runner = Arc::new(Runner::with_claude(db.clone(), dir.clone(), fake.to_string_lossy().into_owned()));
        let alerts = Arc::new(AtomicUsize::new(0));
        let seen = alerts.clone();
        let hooks = Hooks {
            on_approval: Some(Arc::new(move |_, _| {
                seen.fetch_add(1, Ordering::SeqCst);
            })),
            on_waiting_count: None,
            on_session: None,
        };
        let mut asg = Assigner::new(db.clone(), runner, hooks);
        asg.projects_dir = projects;
        let asg = Arc::new(asg);
        tokio::spawn(asg.clone().listen());
        Bench { dir, db, asg, alerts }
    }

    #[tokio::test]
    async fn request_to_a_session() {
        let b = bench("request");
        let task = b.db.add_task(SID, "보고서를 고친다", "agent", None, None, None);
        b.db.web_task(
            &json!({ "id": task, "status": "stopped", "note": "결정 필요", "brief": "## 왜\n틀린 숫자\n## 할 일\n1. 고친다\n## 완료 조건\n- [ ] 숫자가 맞다" }),
            &|_| false,
        )
        .unwrap();
        let work = b.dir.join("work").to_string_lossy().into_owned();
        let pv = b.asg.request_preview(task, &[]).unwrap();
        assert_eq!((pv["sessions"][0]["sid"].as_str(), pv["sessions"][0]["how"].as_str()), (Some(SID), Some("continue")));
        assert_eq!(pv["sessions"][0]["folder"], work);
        assert_eq!(pv["fresh"]["ok"], true);
        // 끝난 세션: 같은 세션 번호로 이어서
        let r = b.asg.request(task, Some(SID), "표 2 도 봐 줘", &[], &|_| false).unwrap();
        assert_eq!((r["kind"].as_str(), r["bg_id"].as_str(), r["sid"].as_str()), (Some("continue"), Some("fakebg01"), Some(SID)));
        assert_eq!(r["attach"], "claude attach fakebg01");
        let log = std::fs::read_to_string(b.dir.join("bg.log")).unwrap();
        assert!(log.starts_with(&format!("ARGS --bg --resume {SID} [hudson-fleet 요청] 작업 기록에 남은 일 #{task} ")), "{log}");
        for want in ["# 보고서를 고친다", "## 완료 조건\n- [ ] 숫자가 맞다", "지난번에 멈춘 이유: 결정 필요", "표 2 도 봐 줘", "task_start 로 새로 만들지 마세요"] {
            assert!(log.contains(want), "{want} 없음: {log}");
        }
        assert!(log.contains(&format!("task_update(id={task}, status=\"done\")")));
        assert!(log.contains(&format!("CWD {work}")) || log.contains(&format!("CWD /private{work}")), "{log}");
        // 멈춘 일은 요청하면 남은 일로 돌아온다
        assert_eq!(b.db.saved_tasks(SID)[0]["status"], "todo");
        // 열려 있는 세션: 복사본, 세션 id 는 claude agents 목록에서 찾는다
        let r = b.asg.request(task, Some(SID), "", &[], &|_| true).unwrap();
        assert_eq!((r["kind"].as_str(), r["sid"].as_str()), (Some("copy"), Some("99999999-2222-3333-4444-555555555555")));
        // 새 세션, 모델·effort 를 골라서
        let extra = crate::talk::model_args(Some("sonnet"), Some("high")).unwrap();
        let r = b.asg.request(task, None, "", &extra, &|_| false).unwrap();
        assert_eq!(r["kind"], "new");
        assert!(std::fs::read_to_string(b.dir.join("bg.log")).unwrap().starts_with("ARGS --bg --model sonnet --effort high [hudson-fleet 요청]"));
        assert_eq!(rows_json(&b.db.conn(), "SELECT kind FROM requests ORDER BY id", []).len(), 3);
        // 신뢰하지 않은 폴더
        std::fs::write(b.dir.join("untrusted"), "").unwrap();
        assert!(b.asg.request(task, Some(SID), "", &[], &|_| false).unwrap_err().contains("신뢰하지 않아요"));
        // 대화 기록이 없는 세션, 끝난 일
        assert!(b.asg.request(task, Some("99999999-2222-3333-4444-000000000000"), "", &[], &|_| false).is_err());
        b.db.web_task(&json!({ "id": task, "status": "done" }), &|_| false).unwrap();
        assert!(b.asg.request(task, None, "", &[], &|_| false).unwrap_err().contains("남은 일"));
        assert_eq!(parse_bg_id("x\nbackgrounded · a3ecd4b0\n"), Some("a3ecd4b0".into()));
        assert_eq!(parse_bg_id("  claude attach 1f2e3d4c    open"), Some("1f2e3d4c".into()));
        assert_eq!(parse_bg_id("nothing"), None);
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("기다려도 안 됨: {what}");
    }

    fn state(b: &Bench, id: i64) -> String {
        b.asg.row(id).unwrap()["state"].as_str().unwrap().to_string()
    }

    fn calls(b: &Bench) -> Vec<String> {
        let mut v: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(b.dir.join("calls"))
            .map(|d| {
                d.flatten()
                    .map(|e| (e.metadata().unwrap().modified().unwrap(), std::fs::read_to_string(e.path()).unwrap()))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.into_iter().map(|(_, s)| s).collect()
    }

    #[test]
    fn reads_result_and_done_lines() {
        let (s, d) = parse_result("설명\n\n**결과:** 로그인 버튼을 고쳤어요\n한 일:\n- 버튼 색을 바꿨다\n- 시험을 더했다\n\n- 셋째\n- 넷째는 버림\n끝");
        assert_eq!(s.as_deref(), Some("로그인 버튼을 고쳤어요"));
        assert_eq!(d, vec!["버튼 색을 바꿨다", "시험을 더했다", "셋째"]);
        assert_eq!(parse_result("형식 없는 답"), (None, vec![]));
    }

    #[tokio::test]
    async fn assign_review_return_and_approve() {
        let b = bench("cycle");
        let pid = b.db.agent_project(&json!({ "name": "시험", "done_when": "끝" })).unwrap();
        let task = b.db.add_task(SID, "notes 파일 만들기", "agent", None, Some(&json!(["메모를 남긴다"])), Some(pid));

        // 미리 보기: 그 세션의 폴더에서 이어서
        let pv = b.asg.preview(task).unwrap();
        assert_eq!(pv["continue"]["mode"], "continue");
        assert!(pv["continue"]["folder"].as_str().unwrap().ends_with("/work"));

        let r = b.asg.assign(task, "continue", "edit").unwrap();
        let id = r["id"].as_i64().unwrap();
        assert!(b.asg.assign(task, "continue", "edit").is_err(), "같은 일을 두 번 맡기지 않는다");
        until("확인 대기", || state(&b, id) == "review").await;
        assert_eq!(b.alerts.load(Ordering::SeqCst), 1);
        assert_eq!(b.db.waiting_count(), 1);

        let first = &calls(&b)[0];
        assert!(first.contains(&format!("--resume {SID} --fork-session")), "{first}");
        assert!(first.contains("--disallowedTools Bash(git commit:*)"), "{first}");
        assert!(first.contains("Bash(git push:*)") && first.contains("mcp__hudson-fleet"), "{first}");
        assert!(first.contains("--allowedTools Read") && first.contains(" Edit "), "{first}");
        assert!(first.contains("[맡긴 일] 작업 #") && first.contains("- 메모를 남긴다") && first.contains("완료 조건: 끝"), "{first}");

        // 확인: 결과 한 줄, 한 일, 바뀐 내용(새 파일)
        let d = b.asg.detail(id).unwrap();
        assert_eq!(d["result"], "notes.txt 를 만들었어요");
        assert_eq!(d["details"], json!(["notes.txt 를 만들었다", "내용을 적었다"]));
        assert_eq!(d["changes"]["git"], true);
        assert_eq!(d["changes"]["new_files"], json!(["notes.txt"]));

        // 돌려보내기: 의견이 있어야 하고, 앞 실행의 대화를 이어 다시 돈다
        assert!(b.asg.decide(id, "return", Some("  ")).is_err());
        let first_run = b.asg.row(id).unwrap()["run_id"].as_i64().unwrap();
        b.asg.decide(id, "return", Some("한 줄 더 적어 줘")).unwrap();
        until("다시 확인 대기", || state(&b, id) == "review").await;
        let second = &calls(&b)[1];
        assert!(second.contains(&format!("--resume run")), "앞 실행의 세션을 이어 감: {second}");
        assert!(second.contains("사람의 의견: 한 줄 더 적어 줘"), "{second}");
        let a = b.asg.row(id).unwrap();
        assert_ne!(a["run_id"].as_i64().unwrap(), first_run);
        assert_eq!(a["rounds"], 2);
        assert_eq!(a["result"], "의견대로 고쳤어요");

        // 승인: 작업이 완료로 닫히고 결과가 비고로 남는다
        b.asg.decide(id, "approve", None).unwrap();
        assert_eq!(state(&b, id), "done");
        let t = rows_json(&b.db.conn(), "SELECT status, note, details FROM session_tasks WHERE id = ?1", params![task]).remove(0);
        assert_eq!(t["status"], "done");
        assert!(t["note"].as_str().unwrap().starts_with("의견대로 고쳤어요"), "{t}");
        assert_eq!(b.db.waiting_count(), 0);
        assert!(b.asg.active().is_empty());
    }

    #[tokio::test]
    async fn fresh_read_only_and_cancel() {
        let b = bench("fresh");
        let work = b.dir.join("work");
        let pid = b.db.agent_project(&json!({ "name": "조사", "done_when": "끝", "folder": work.to_string_lossy() })).unwrap();
        // 대화 기록이 없는 세션이 남긴 일: 이어서를 골라도 새로 시작하고 프로젝트 폴더에서 돈다
        let task = b.db.add_task("99999999-2222-3333-4444-555555555555", "구조 조사하기", "agent", None, None, Some(pid));
        let r = b.asg.assign(task, "continue", "read").unwrap();
        assert_eq!(r["mode"], "fresh");
        assert!(r["note"].as_str().unwrap().contains("찾지 못해"));
        let id = r["id"].as_i64().unwrap();
        until("확인 대기", || state(&b, id) == "review").await;
        let call = &calls(&b)[0];
        assert!(!call.contains("--resume"), "{call}");
        assert!(!call.contains(" Edit ") && !call.contains(" Bash "), "조사만이면 고치는 도구가 없다: {call}");
        assert!(call.contains("파일을 바꾸지 말고"), "{call}");

        // 그만두기: 작업은 남은 일 그대로
        b.asg.decide(id, "cancel", None).unwrap();
        assert_eq!(state(&b, id), "cancelled");
        let t = rows_json(&b.db.conn(), "SELECT status FROM session_tasks WHERE id = ?1", params![task]).remove(0);
        assert_eq!(t["status"], "todo");
        // 끝난 일은 맡길 수 없다
        b.db.set_task(task, "human", Some("done"), None, None, None, Some("x"), None, None, None, false);
        assert!(b.asg.assign(task, "fresh", "read").is_err());
    }
}
