//! 남은 일 맡기기: 작업 기록의 남은 일 하나를 Claude 에게 넘겨 뒤에서 돌리고, 끝나면 사람이 확인해 정한다.
//!
//! - 맡기기: 그 일을 남긴 세션의 대화를 복사해 이어서(`--resume <sid> --fork-session`) 그 세션의 폴더에서 돌린다.
//!   대화를 찾지 못하거나 "새로 시작"을 고르면 프로젝트 폴더(없으면 세션 폴더)에서 새 대화로 돌린다.
//! - 실행은 Job 실행기로 돌린다 (Job id `task-<작업 번호>`). 진행 기록·멈추기는 Job 화면과 같다.
//! - 끝나면 '확인 대기'로 두고 알린다. 사람이 [승인]하면 작업을 완료로 닫고(결과 한 줄과 한 일을 적음),
//!   [돌려보내기]하면 의견을 붙여 그 실행의 대화를 이어 다시 돌리고, [그만두기]하면 작업은 그대로 둔다.
//! - 고치기는 git 저장소면 프로젝트 복사본(git worktree, `worktree` 모듈)에서 한다. 원래 폴더는 사람이 승인할 때만 바뀌고,
//!   바뀐 내용에는 맡긴 일이 복사본에서 바꾼 것만 보인다 (같은 폴더에서 다른 세션이 고친 것이 섞이지 않음).
//!   승인하면 원래 폴더에 넣고(커밋은 사람이), 그사이 같은 곳이 바뀌어 안 들어가면 `hudson/task-<번호>` 브랜치로 남길 수 있다.
//!   승인·그만두기 뒤에는 복사본을 지운다. git 저장소가 아닌 폴더와 조사만은 원래 폴더에서 돌린다.
//! - 맡긴 claude 는 커밋·push 를 못 하게 막는다. 복사본이 아니면 바뀐 내용은 맡길 때의 git 상태(`git stash create`, 없으면 HEAD)와 비교해 보여 준다.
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
    runner::{Launch, Runner},
    worktree::{self, Copy, Refused},
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast::error::RecvError;

/// 조사만: 파일을 바꾸지 않는다
const READ_TOOLS: &[&str] = &[
    "Read",
    "Grep",
    "Glob",
    "WebSearch",
    "TodoWrite",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
];
/// 고치기: 파일 수정과 명령 실행까지
const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit", "Bash"];
/// 늘 막는 것: 커밋·push·되돌리기(사람이 확인한 뒤 커밋한다), 작업 기록 도구(앱이 기록한다).
/// 앞머리로 막는 것이라 돌려 쓰는 길(git -C … commit, /usr/bin/git, sh -c '…')도 흔한 것은 막는다. 완전한 벽은 아니다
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
    "Bash(git -C:*)",
    "Bash(git -c:*)",
    "Bash(git --git-dir:*)",
    "Bash(git --work-tree:*)",
    "Bash(/usr/bin/git:*)",
    "Bash(/opt/homebrew/bin/git:*)",
    "Bash(sh -c:*)",
    "Bash(bash -c:*)",
    "Bash(zsh -c:*)",
    "Bash(eval:*)",
    "Bash(git diff --output:*)",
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

    /// 맡긴 일의 프로젝트 복사본을 두는 곳 (기록 폴더/worktrees)
    fn copies_dir(&self) -> PathBuf {
        self.runner.data_dir().join("worktrees")
    }

    /// 맡긴 일 줄의 복사본 (없으면 None)
    fn copy_of(a: &Value) -> Option<Copy> {
        a["wt"].as_str().and_then(|w| serde_json::from_str(w).ok())
    }

    /// 끝난(승인·그만둠) 맡긴 일의 복사본과 주인 없는 복사본을 지운다. 실행이 아직 돌면 끝난 뒤에 지운다.
    /// 맡기기와 겹치지 않게 gate 를 쥔 채로 부른다
    fn tidy(&self) {
        let Ok(dir) = self.copies_dir().canonicalize() else { return };
        let rows = rows_json(
            &self.db.conn(),
            "SELECT a.state, a.wt, r.status AS run_status FROM assignments a LEFT JOIN runs r ON r.id = a.run_id WHERE a.wt IS NOT NULL",
            [],
        );
        let mut keep = HashSet::new();
        for r in &rows {
            let Some(c) = Self::copy_of(r) else { continue };
            let root = PathBuf::from(&c.root);
            let ended = ["done", "cancelled"].contains(&r["state"].as_str().unwrap_or("")) && r["run_status"].as_str() != Some("running");
            if !ended {
                keep.insert(root);
            } else if root.starts_with(&dir) {
                worktree::discard(&root);
            }
        }
        // 앱이 꺼진 사이 끝났거나 만들다 만 복사본
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if !keep.contains(&e.path()) {
                    worktree::discard(&e.path());
                }
            }
        }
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
            Ok(p) => json!({ "ok": true, "copy": worktree::can_copy(Path::new(&p.folder)), "folder": p.folder, "mode": p.mode, "note": p.note }),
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

    fn job(t: &Task, folder: &str, power: &str, prompt: String, copy: Option<&Copy>) -> Job {
        let mut tools: Vec<String> = READ_TOOLS.iter().map(|s| s.to_string()).collect();
        if power == "edit" {
            tools.extend(EDIT_TOOLS.iter().map(|s| s.to_string()));
        }
        let mut deny: Vec<String> = DENY.iter().map(|s| s.to_string()).collect();
        // 복사본에서 일하면 원래 저장소의 파일은 고치지 못하게 (Edit 규칙은 Write·MultiEdit 에도 적용, // 는 절대 경로)
        if let Some(c) = copy {
            deny.push(format!("Edit(/{}/**)", c.top));
        }
        Job {
            id: format!("task-{}", t.id),
            file: String::new(),
            name: cut(&format!("맡긴 일 #{}: {}", t.id, t.text), 80),
            folder: folder.to_string(),
            prompt,
            check: None,
            tools,
            deny,
            model: None,
            effort: None,
            session: None,
            timeout_secs: 30 * 60,
            retry: 0,
            artifacts: Vec::new(),
            schedule: None,
        }
    }

    /// 실행 울타리 (Claude Code 샌드박스): 조사는 어디에도 못 쓰게, 고치기는 복사본(없으면 일하는 폴더)과 빌드 캐시에만 쓰고 원래 저장소는 막는다
    fn fence(&self, power: &str, folder: &str, copy: Option<&Copy>) -> String {
        let data = self.runner.data_dir();
        if power == "edit" {
            let root = copy.map_or(folder, |c| c.root.as_str());
            crate::fence::editing(Path::new(root), copy.map(|c| Path::new(c.top.as_str())), &home(), data)
        } else {
            crate::fence::read_only(Path::new(folder), &home(), data)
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

    /// copy: 복사본에서 할 때 (원래 폴더, 복사본)
    fn prompt(t: &Task, power: &str, copy: Option<(&str, &Copy)>) -> String {
        let mut p = format!("[맡긴 일] 작업 #{}: {}\n", t.id, t.text);
        p.push_str(&Self::describe(t));
        p.push_str("\n지킬 것:\n- 이 일만 하고 끝나면 멈추세요. 사람이 결과를 확인한 뒤 승인합니다.\n");
        if let Some((origin, c)) = copy {
            p.push_str(&format!(
                "- 이 일은 프로젝트 복사본 폴더({})에서 합니다. 원래 폴더({origin})의 파일은 고치지 마세요. 앞 대화나 기록에 원래 폴더 경로가 나오면 이 복사본의 같은 경로로 바꿔 읽으세요. 사람이 승인하면 앱이 바뀐 내용을 원래 폴더에 넣습니다.\n",
                c.dir
            ));
            p.push_str("- 이 복사본에는 git 에 올리지 않는 빌드 결과(target, dist 등)가 없습니다. 빌드·시험이 필요하면 새로 만들어도 됩니다.\n");
        }
        p.push_str("- 커밋·push·되돌리기는 하지 마세요. 바꾼 내용은 사람이 확인하고 커밋합니다.\n");
        p.push_str("- 작업 기록 도구(mcp__hudson-fleet__*)는 쓰지 마세요. 이 앱이 대신 기록합니다.\n");
        if power != "edit" {
            p.push_str("- 파일을 바꾸지 말고 조사·정리만 하세요.\n");
        }
        p.push_str("- 사람이 정하거나 답해야 할 것이 있으면 추측해서 진행하지 말고, 마지막 답의 '정할 것:' 아래에 한 줄씩 묻고 멈추세요. 사람이 답하면 같은 대화로 이어서 합니다.\n");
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

    /// 세션에 요청할 준비: 요청할 수 있는 일인지 보고 (그 세션의 폴더, 보낼 요청 글). sid 가 없으면 새 세션을 열 폴더.
    /// 실제로 보내는 것(앱 터미널에 입력하거나 이어 열기)은 앱 서버가 하고, 보낸 뒤 record_request 로 적는다
    pub fn request_plan(&self, task_id: i64, sid: Option<&str>, message: &str) -> Result<(String, String), String> {
        let t = self.task(task_id)?;
        if !["todo", "stopped"].contains(&t.status.as_str()) {
            return Err("남은 일(할 일·중단)만 요청할 수 있어요".into());
        }
        if self.active_for(task_id).is_some() {
            return Err("맡겨서 도는 중이에요. 맡긴 일을 그만둔 뒤 요청하세요".into());
        }
        let folder = match sid.filter(|s| !s.is_empty()) {
            Some(sid) => {
                let tr = self.transcript(sid).ok_or("그 세션의 대화 기록을 찾지 못했어요")?;
                Self::cwd_of(&tr).filter(|p| Path::new(p).is_dir()).ok_or("그 세션의 폴더를 찾지 못했어요")?
            }
            None => self.plan(&t, "fresh")?.folder,
        };
        Ok((folder, Self::request_prompt(&t, message)))
    }

    /// 보낸 요청을 적는다 → 요청 번호. kind: term(앱 터미널의 그 세션에 입력) · continue(끝난 세션을 앱 터미널로 이어 엶) ·
    /// move(앱 밖의 세션을 앱 터미널로 옮겨 엶) · new(새 세션). 멈춤이던 일은 할 일로 되돌린다
    pub fn record_request(&self, task_id: i64, sid: Option<&str>, folder: &str, kind: &str, message: &str) -> Result<i64, String> {
        let _g = self.lock();
        let t = self.task(task_id)?;
        let c = self.db.conn();
        c.execute(
            "INSERT INTO requests (task_id, sid, bg_id, folder, kind, message, created_at) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6)",
            params![task_id, sid, folder, kind, (!message.trim().is_empty()).then(|| cut(message.trim(), 2000)), now()],
        )
        .map_err(|e| e.to_string())?;
        let id = c.last_insert_rowid();
        drop(c);
        if t.status == "stopped" {
            self.db.set_task(task_id, "human", Some("todo"), None, None, None, None, None, None, None, false);
        }
        Ok(id)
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
        // 고치기는 프로젝트 복사본에서 (커밋이 있는 git 저장소일 때). 원래 폴더는 승인할 때만 바뀐다
        let copy = match (&base, power) {
            (Some(base), "edit") => Some(
                worktree::create(Path::new(&plan.folder), &self.copies_dir().join(format!("task-{}-{}", t.id, now())), base)
                    .map_err(|e| format!("프로젝트 복사본을 만들지 못했어요: {e}"))?,
            ),
            _ => None,
        };
        let run_folder = copy.as_ref().map_or_else(|| plan.folder.clone(), |c| c.dir.clone());
        let prompt = Self::prompt(&t, power, copy.as_ref().map(|c| (plan.folder.as_str(), c)));
        let mut job = Self::job(&t, &run_folder, power, prompt, copy.as_ref());
        // 비밀 폴더(열쇠·토큰·앱 기록)는 읽기 도구로도 읽지 못하게 (명령은 샌드박스가 막는다)
        job.deny.extend(crate::fence::deny_reads(&home(), self.runner.data_dir()));
        let fence = self.fence(power, &run_folder, copy.as_ref());
        let run_id = match self.runner.start_with(job, Launch { resume: plan.resume.clone(), settings: Some(fence), ..Launch::default() }) {
            Ok(r) => r,
            Err(e) => {
                if let Some(c) = &copy {
                    worktree::discard(Path::new(&c.root));
                }
                return Err(e);
            }
        };
        let t0 = now();
        let wt = copy.as_ref().and_then(|c| serde_json::to_string(c).ok());
        let id = {
            let c = self.db.conn();
            c.execute(
                "INSERT INTO assignments (task_id, run_id, mode, power, from_sid, folder, base, state, created_at, updated_at, wt)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'running', ?8, ?8, ?9)",
                params![task_id, run_id, plan.mode, power, plan.resume, plan.folder, base, t0, wt],
            )
            .map_err(|e| e.to_string())?;
            c.last_insert_rowid()
        };
        // 아주 빨리 끝났으면 끝남 알림을 놓쳤을 수 있다
        self.settle(run_id);
        Ok(json!({ "id": id, "run_id": run_id, "mode": plan.mode, "folder": plan.folder, "copy": copy.map(|c| c.dir), "note": plan.note }))
    }

    /// 실행이 끝났으면 그 맡긴 일을 확인 대기로 옮긴다. 이미 옮겼으면 아무것도 안 한다.
    fn settle(&self, run_id: i64) {
        let Some(run) = self.db.get(run_id) else { return };
        if run.status == "running" {
            return;
        }
        let (summary, details) = parse_result(run.result.as_deref().unwrap_or(""));
        let questions = parse_questions(run.result.as_deref().unwrap_or(""));
        let summary = summary.or_else(|| match run.status.as_str() {
            "stopped" => Some("멈춤".to_string()),
            "failed" => Some(format!("실패: {}", run.error.clone().unwrap_or_default())),
            _ => None,
        });
        let changed = self
            .db
            .conn()
            .execute(
                "UPDATE assignments SET state = 'review', result = ?1, details = ?2, questions = ?5, updated_at = ?3
                 WHERE run_id = ?4 AND state = 'running'",
                params![summary, serde_json::to_string(&details).ok(), now(), run_id, (!questions.is_empty()).then(|| serde_json::to_string(&questions).unwrap_or_default())],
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
        // 앱이 꺼진 사이 끝났거나 남은 복사본 정리
        let me = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _g = me.lock();
            me.tidy();
        })
        .await;
        loop {
            match done.recv().await {
                Ok(run_id) => {
                    let me = self.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _g = me.lock();
                        me.settle(run_id);
                        me.tidy();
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

    /// 사람의 결정. approve: 작업을 완료로 닫음 (복사본이면 바뀐 내용을 원래 폴더에 넣고) · branch: 복사본 모습을 브랜치로 남기고 완료로 닫음
    /// · return: 의견을 붙여 다시 맡김 · answer: 물은 것에 답하고 이어서 · cancel: 그만둠 (작업은 그대로, 복사본은 지움)
    /// 원래 폴더에 넣지 못하면(그사이 같은 곳이 바뀜) 아무것도 바꾸지 않고 {conflict: true, files} 를 돌려준다
    pub fn decide(&self, id: i64, action: &str, feedback: Option<&str>) -> Result<Value, String> {
        let _g = self.lock();
        let a = self.row(id)?;
        let state = a["state"].as_str().unwrap_or("");
        let task_id = a["task_id"].as_i64().unwrap_or(0);
        let run_id = a["run_id"].as_i64();
        let copy = Self::copy_of(&a);
        let t0 = now();
        let mut out = json!({});
        match action {
            "approve" | "branch" => {
                if state != "review" {
                    return Err("확인 대기인 맡긴 일만 승인할 수 있어요".into());
                }
                let how = match (action, &copy) {
                    ("approve", Some(c)) => match worktree::bring_back(c) {
                        Ok(files) => {
                            out["applied"] = json!(files.len());
                            (!files.is_empty()).then(|| format!("원래 폴더에 넣음: 파일 {}개", files.len()))
                        }
                        Err(Refused::Conflict(files)) => return Ok(json!({ "id": id, "conflict": true, "files": files })),
                        Err(Refused::Failed(e)) => return Err(format!("바뀐 내용을 원래 폴더에 넣지 못했어요: {e}")),
                    },
                    ("branch", Some(c)) => {
                        let text = self.task(task_id).map(|t| t.text).unwrap_or_default();
                        let name = worktree::keep_branch(c, task_id, &format!("hudson-fleet 맡긴 일 #{id}: {text}"))?;
                        out["branch"] = json!(name);
                        Some(format!("브랜치 {name} 에 남김"))
                    }
                    ("branch", None) => return Err("복사본에서 한 맡긴 일만 브랜치로 남길 수 있어요".into()),
                    _ => None,
                };
                let details: Vec<String> = a["details"].as_str().and_then(|d| serde_json::from_str(d).ok()).unwrap_or_default();
                let note = a["result"].as_str().filter(|r| !r.is_empty()).map(String::from).unwrap_or_else(|| "맡긴 일을 확인하고 승인함".into());
                let note = format!("{note} (맡긴 일 #{id} 승인{})", how.map(|h| format!(", {h}")).unwrap_or_default());
                let details = (!details.is_empty()).then(|| json!(details));
                if !self.db.set_task(task_id, "human", Some("done"), None, None, details.as_ref(), Some(&note), None, None, None, false) {
                    return Err(format!("작업 #{task_id} 을 닫지 못했어요 (지운 작업일 수 있어요)"));
                }
                self.set_state(id, "done", t0)?;
            }
            "return" | "answer" => {
                let answer = action == "answer";
                if state != "review" {
                    return Err(if answer { "확인 대기인 맡긴 일에만 답할 수 있어요" } else { "확인 대기인 맡긴 일만 돌려보낼 수 있어요" }.into());
                }
                let feedback = feedback.map(str::trim).filter(|f| !f.is_empty()).ok_or(if answer { "답을 적어 주세요" } else { "돌려보낼 때는 의견을 적어 주세요" })?;
                let t = self.task(task_id)?;
                let power = a["power"].as_str().unwrap_or("edit").to_string();
                let origin = a["folder"].as_str().unwrap_or("").to_string();
                // 복사본에서 하던 일은 같은 복사본에서 이어서
                let folder = match &copy {
                    Some(c) if Path::new(&c.dir).is_dir() => c.dir.clone(),
                    Some(_) => return Err("이 맡긴 일의 복사본이 없어요. 그만두고 다시 맡겨 주세요".into()),
                    None => origin.clone(),
                };
                let last = run_id.and_then(|r| self.db.get(r));
                let resume = last.as_ref().and_then(|r| r.session_id.clone());
                let prompt = match (&resume, answer) {
                    // 앞 실행의 대화를 이어서: 의견(답)만 준다
                    (Some(_), false) => format!(
                        "[돌려보냄] 작업 #{} 의 결과를 사람이 확인하고 돌려보냈습니다.\n사람의 의견: {feedback}\n\n의견대로 고치세요. 지킬 것은 앞과 같습니다.\n{FORMAT}",
                        t.id
                    ),
                    (Some(_), true) => format!("[답] 작업 #{} 에서 물은 것에 사람이 답했습니다.\n사람의 답: {feedback}\n\n이 답대로 이어서 하세요. 지킬 것은 앞과 같습니다.\n{FORMAT}", t.id),
                    // 대화를 이을 수 없으면 처음 지시에 붙인다
                    (None, false) => format!("{}\n[돌려보냄] 앞서 한 결과에 대한 사람의 의견: {feedback}\n", Self::prompt(&t, &power, copy.as_ref().map(|c| (origin.as_str(), c)))),
                    (None, true) => format!("{}\n[답] 앞서 물은 것에 대한 사람의 답: {feedback}\n", Self::prompt(&t, &power, copy.as_ref().map(|c| (origin.as_str(), c)))),
                };
                let mut job = Self::job(&t, &folder, &power, prompt, copy.as_ref());
                job.deny.extend(crate::fence::deny_reads(&home(), self.runner.data_dir()));
                let fence = self.fence(&power, &folder, copy.as_ref());
                let new_run = self.runner.start_with(job, Launch { resume, settings: Some(fence), ..Launch::default() })?;
                let all = match a["feedback"].as_str().filter(|f| !f.is_empty()) {
                    Some(old) => format!("{old}\n{feedback}"),
                    None => feedback.to_string(),
                };
                self.db
                    .conn()
                    .execute(
                        "UPDATE assignments SET state = 'running', run_id = ?1, feedback = ?2, rounds = rounds + 1,
                           result = NULL, details = NULL, questions = NULL, updated_at = ?3 WHERE id = ?4",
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
            _ => return Err("approve·branch·return·answer·cancel 만 됩니다".into()),
        }
        self.tidy();
        self.count_changed();
        let mut row = self.row(id)?;
        if let (Some(r), Some(o)) = (row.as_object_mut(), out.as_object()) {
            r.extend(o.clone());
        }
        Ok(row)
    }

    /// 앱 터미널로 넘기기 1: 넘기는 중으로 두고(끝남 알림·복사본 정리가 끼어들지 않게) 도는 실행을 멈춘다
    pub fn begin_handover(&self, id: i64) -> Result<(), String> {
        let _g = self.lock();
        let a = self.row(id)?;
        if !["running", "review"].contains(&a["state"].as_str().unwrap_or("")) {
            return Err("이미 끝난 맡긴 일이에요".into());
        }
        self.set_state(id, "handover", now())?;
        if let Some(r) = a["run_id"].as_i64() {
            self.runner.stop(r);
        }
        self.count_changed();
        Ok(())
    }

    /// 앱 터미널로 넘기기 2 (실행이 멈춘 뒤): 복사본에서 바꾼 것을 원래 폴더에 넣고 맡긴 일을 그만둔다
    /// → (이어 할 폴더 = 원래 폴더, 복사본에서 했으면 넣은 파일들). 넣지 못하면 확인 대기로 되돌리고 까닭을 돌려준다
    pub fn finish_handover(&self, id: i64) -> Result<(String, Option<Vec<String>>), String> {
        let _g = self.lock();
        let a = self.row(id)?;
        if a["state"] != "handover" {
            return Err("넘기는 중인 맡긴 일이 아니에요".into());
        }
        let folder = a["folder"].as_str().unwrap_or("").to_string();
        let brought = match Self::copy_of(&a) {
            None => None,
            Some(c) => match worktree::bring_back(&c) {
                Ok(files) => Some(files),
                Err(e) => {
                    self.set_state(id, "review", now())?;
                    self.count_changed();
                    return Err(match e {
                        Refused::Conflict(files) => format!(
                            "그사이 원래 폴더에서 같은 곳이 바뀌어 바뀐 내용을 넣지 못했어요 ({}). 맡긴 일 화면에서 [브랜치로 남기기]를 쓰세요",
                            files.join(", ")
                        ),
                        Refused::Failed(e) => format!("바뀐 내용을 원래 폴더에 넣지 못했어요: {e}"),
                    });
                }
            },
        };
        self.set_state(id, "cancelled", now())?;
        self.tidy();
        self.count_changed();
        Ok((folder, brought))
    }

    /// 넘기기를 이어 가지 못했을 때 확인 대기로 되돌린다
    pub fn abort_handover(&self, id: i64) {
        let _g = self.lock();
        if self.row(id).is_ok_and(|a| a["state"] == "handover") {
            let _ = self.set_state(id, "review", now());
            self.count_changed();
        }
    }

    /// 맡긴 일의 복사본 폴더 (Finder 로 열 때). 없으면 까닭
    pub fn copy_dir(&self, id: i64) -> Result<String, String> {
        let c = Self::copy_of(&self.row(id)?).ok_or("원래 폴더에서 한 맡긴 일이에요 (복사본 없음)")?;
        if !Path::new(&c.dir).is_dir() {
            return Err("복사본은 이미 정리했어요".into());
        }
        Ok(c.dir)
    }

    fn set_state(&self, id: i64, state: &str, t: i64) -> Result<(), String> {
        self.db
            .conn()
            .execute("UPDATE assignments SET state = ?1, updated_at = ?2 WHERE id = ?3", params![state, t, id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    const LIST: &'static str = "SELECT a.id, a.task_id, a.run_id, a.mode, a.power, a.folder, a.wt, a.state, a.result, a.details, a.questions, a.feedback,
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
        let (base, wt): (Option<String>, Option<String>) =
            self.db.conn().query_row("SELECT base, wt FROM assignments WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_default();
        let folder = a["folder"].as_str().unwrap_or("").to_string();
        a["runs"] = json!(runs);
        a["changes"] = match wt.as_deref().and_then(|w| serde_json::from_str::<Copy>(w).ok()) {
            Some(c) => worktree::changes(&c, DIFF_MAX),
            None => changes(&folder, base.as_deref(), since),
        };
        Ok(a)
    }
}

/// 맡긴 claude 의 마지막 답 형식
const FORMAT: &str = "\n마지막 답은 이렇게 끝내세요:\n결과: (한 줄. 무엇을 했는지, 못 했으면 왜인지)\n한 일:\n- (한 일 1~3줄)\n정할 것:\n- (사람이 정하거나 답해야 할 것을 한 줄에 하나씩. 없으면 '정할 것:' 줄도 빼세요)\n";


fn decode_details(r: &mut Value) {
    let d = r["details"].as_str().and_then(|d| serde_json::from_str::<Value>(d).ok()).unwrap_or(json!([]));
    r["details"] = d;
    // 복사본: {dir, gone} 만 화면에 (없으면 null)
    r["wt"] = match r["wt"].as_str().and_then(|w| serde_json::from_str::<Copy>(w).ok()) {
        Some(c) => json!({ "dir": c.dir, "gone": !Path::new(&c.root).is_dir() }),
        None => Value::Null,
    };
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

/// 마지막 답의 "정할 것:" 아래 질문들 (사람이 답해야 이어 갈 수 있는 것). 자리 표시 글은 뺀다
pub fn parse_questions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut on = false;
    for line in text.lines() {
        let l = line.trim().trim_matches('*').trim();
        if l.starts_with("정할 것") {
            on = true;
            let rest = l.trim_start_matches("정할 것").trim_start_matches([' ', ':']).trim();
            if !rest.is_empty() && !rest.starts_with('(') && rest != "없음" {
                out.push(cut(rest, 300));
            }
            continue;
        }
        if !on {
            continue;
        }
        match l.strip_prefix("- ").or_else(|| l.strip_prefix("• ")).or_else(|| l.strip_prefix("* ")).or_else(|| l.split_once(". ").filter(|(n, _)| n.chars().all(|c| c.is_ascii_digit())).map(|(_, r)| r)) {
            Some(q) => {
                let q = q.trim();
                if !q.is_empty() && !(q.starts_with('(') && q.ends_with(')')) && q != "없음" && out.len() < 10 {
                    out.push(cut(q, 300));
                }
            }
            None if l.is_empty() => {}
            None => on = false,
        }
    }
    out
}

fn git(folder: &str, args: &[&str]) -> Option<String> {
    let o = Command::new("git").arg("-C").arg(folder).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// 맡길 때의 git 상태: 커밋 안 된 변경까지 담은 커밋(`git stash create`, 저장소는 바꾸지 않음), 없으면 HEAD
pub fn git_base(folder: &str) -> Option<String> {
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
        let task = b.db.add_task(SID, "보고서를 고친다", "agent", None, None, None).unwrap();
        b.db.web_task(
            &json!({ "id": task, "status": "stopped", "note": "결정 필요", "brief": "## 왜\n틀린 숫자\n## 할 일\n1. 고친다\n## 완료 조건\n- [ ] 숫자가 맞다" }),
            &|_| false,
        )
        .unwrap();
        let work = b.dir.join("work").to_string_lossy().into_owned();
        let pv = b.asg.request_preview(task, &[]).unwrap();
        assert_eq!(pv["sessions"][0]["sid"].as_str(), Some(SID));
        assert_eq!(pv["sessions"][0]["folder"], work);
        assert_eq!(pv["fresh"]["ok"], true);
        // 그 세션의 폴더와 보낼 요청 글
        let (folder, prompt) = b.asg.request_plan(task, Some(SID), "표 2 도 봐 줘").unwrap();
        assert_eq!(folder, work);
        assert!(prompt.starts_with(&format!("[hudson-fleet 요청] 작업 기록에 남은 일 #{task} ")), "{prompt}");
        for want in ["# 보고서를 고친다", "## 완료 조건\n- [ ] 숫자가 맞다", "지난번에 멈춘 이유: 결정 필요", "표 2 도 봐 줘", "task_start 로 새로 만들지 마세요"] {
            assert!(prompt.contains(want), "{want} 없음: {prompt}");
        }
        assert!(prompt.contains(&format!("task_update(id={task}, status=\"done\")")));
        // 새 세션은 일의 폴더
        assert!(b.asg.request_plan(task, None, "").is_ok());
        // 보낸 뒤 적기: 멈춘 일은 남은 일로 돌아온다
        b.asg.record_request(task, Some(SID), &folder, "continue", "표 2 도 봐 줘").unwrap();
        assert_eq!(b.db.saved_tasks(SID)[0]["status"], "todo");
        let rows = rows_json(&b.db.conn(), "SELECT sid, kind, message, bg_id FROM requests ORDER BY id", []);
        assert_eq!((rows[0]["sid"].as_str(), rows[0]["kind"].as_str(), rows[0]["message"].as_str(), rows[0]["bg_id"].is_null()), (Some(SID), Some("continue"), Some("표 2 도 봐 줘"), true));
        // 대화 기록이 없는 세션, 끝난 일
        assert!(b.asg.request_plan(task, Some("99999999-2222-3333-4444-000000000000"), "").is_err());
        b.db.web_task(&json!({ "id": task, "status": "done" }), &|_| false).unwrap();
        assert!(b.asg.request_plan(task, None, "").unwrap_err().contains("남은 일"));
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
        // 정할 것: 질문 한 줄에 하나, 자리 표시 글·없음은 뺀다
        let q = parse_questions("결과: 두 안을 만들었어요\n한 일:\n- 안 A·B\n**정할 것:**\n- 색은 A 와 B 중 어느 쪽?\n- (없으면 빼세요)\n2. 배포는 오늘 할까요?\n\n끝");
        assert_eq!(q, ["색은 A 와 B 중 어느 쪽?", "배포는 오늘 할까요?"]);
        assert!(parse_questions("결과: 다 했어요\n정할 것:\n- 없음\n").is_empty());
        assert!(parse_questions("결과: 다 했어요\n한 일:\n- 고침\n").is_empty());
        assert_eq!(parse_questions("정할 것: 이름을 바꿀까요?"), ["이름을 바꿀까요?"]);
    }

    #[tokio::test]
    async fn assign_review_return_and_approve() {
        let b = bench("cycle");
        let pid = b.db.agent_project(&json!({ "name": "시험", "done_when": "끝" })).unwrap();
        let task = b.db.add_task(SID, "notes 파일 만들기", "agent", None, Some(&json!(["메모를 남긴다"])), Some(pid)).unwrap();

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
        // 고치기는 프로젝트 복사본에서: 원래 폴더 파일 고치기는 막고, 지시문에 알린다
        let work = b.dir.join("work").canonicalize().unwrap();
        assert!(first.contains("/worktrees/task-"), "복사본에서 돈다: {first}");
        assert!(first.contains(&format!("Edit(/{}/**)", work.display())), "{first}");
        assert!(first.contains("프로젝트 복사본 폴더("), "{first}");
        assert!(!work.join("notes.txt").exists(), "원래 폴더는 그대로");
        assert!(first.contains("--disallowedTools Bash(git commit:*)"), "{first}");
        // 고치기는 샌드박스 안에서: 원래 저장소에는 쓰지 못하고, 비밀 폴더는 읽지 못한다
        assert!(first.contains("--settings {\"sandbox\"") && first.contains("\"allowUnsandboxedCommands\":false"), "{first}");
        assert!(first.contains(&format!("\"denyWrite\":[\"{}\"]", work.display())), "원래 저장소 쓰기 막기: {first}");
        assert!(first.contains("Read(//") && first.contains("/.ssh/**)"), "비밀 폴더 읽기 막기: {first}");
        assert!(first.contains("Bash(git push:*)") && first.contains("mcp__hudson-fleet"), "{first}");
        assert!(first.contains("--allowedTools Read") && first.contains(" Edit "), "{first}");
        assert!(first.contains("[맡긴 일] 작업 #") && first.contains("- 메모를 남긴다") && first.contains("완료 조건: 끝"), "{first}");

        // 확인: 결과 한 줄, 한 일, 바뀐 내용(새 파일)
        let d = b.asg.detail(id).unwrap();
        assert_eq!(d["result"], "notes.txt 를 만들었어요");
        assert_eq!(d["details"], json!(["notes.txt 를 만들었다", "내용을 적었다"]));
        assert_eq!(d["changes"]["git"], true);
        assert_eq!(d["changes"]["copy"], true);
        assert_eq!(d["changes"]["new_files"], json!(["notes.txt"]));
        let copy_dir = d["wt"]["dir"].as_str().unwrap().to_string();
        assert_eq!(d["wt"]["gone"], false);
        assert_eq!(b.asg.copy_dir(id).unwrap(), copy_dir);

        // 돌려보내기: 의견이 있어야 하고, 앞 실행의 대화를 이어 다시 돈다
        assert!(b.asg.decide(id, "return", Some("  ")).is_err());
        let first_run = b.asg.row(id).unwrap()["run_id"].as_i64().unwrap();
        b.asg.decide(id, "return", Some("한 줄 더 적어 줘")).unwrap();
        until("다시 확인 대기", || state(&b, id) == "review").await;
        let second = &calls(&b)[1];
        assert!(second.contains(&format!("--resume run")), "앞 실행의 세션을 이어 감: {second}");
        assert!(second.contains(&format!("CWD {copy_dir}")), "같은 복사본에서 이어서: {second}");
        assert!(second.contains("사람의 의견: 한 줄 더 적어 줘"), "{second}");
        let a = b.asg.row(id).unwrap();
        assert_ne!(a["run_id"].as_i64().unwrap(), first_run);
        assert_eq!(a["rounds"], 2);
        assert_eq!(a["result"], "의견대로 고쳤어요");

        // 승인: 바뀐 내용이 원래 폴더에 들어가고, 작업이 완료로 닫히고 결과가 비고로 남고, 복사본은 지운다
        let r = b.asg.decide(id, "approve", None).unwrap();
        assert_eq!(r["applied"], 1);
        assert_eq!(state(&b, id), "done");
        assert_eq!(std::fs::read_to_string(work.join("notes.txt")).unwrap(), "처음\n고침\n");
        assert!(!Path::new(&copy_dir).exists(), "복사본은 지운다");
        let t = rows_json(&b.db.conn(), "SELECT status, note, details FROM session_tasks WHERE id = ?1", params![task]).remove(0);
        assert_eq!(t["status"], "done");
        assert!(t["note"].as_str().unwrap().starts_with("의견대로 고쳤어요"), "{t}");
        assert!(t["note"].as_str().unwrap().contains("원래 폴더에 넣음: 파일 1개"), "{t}");
        assert_eq!(b.db.waiting_count(), 0);
        assert!(b.asg.active().is_empty());
    }

    #[tokio::test]
    async fn copy_keeps_other_work_apart_and_branches_on_conflict() {
        let b = bench("copy");
        let work = b.dir.join("work").canonicalize().unwrap();
        let task = b.db.add_task(SID, "notes 파일 만들기", "agent", None, None, None).unwrap();
        let id = b.asg.assign(task, "fresh", "edit").unwrap()["id"].as_i64().unwrap();
        until("확인 대기", || state(&b, id) == "review").await;
        // 그사이 원래 폴더에서 다른 세션이 다른 파일과 같은 파일(notes.txt)을 만든다
        std::fs::write(work.join("other.txt"), "다른 세션\n").unwrap();
        let d = b.asg.detail(id).unwrap();
        assert!(!d["changes"]["stat"].as_str().unwrap().contains("other.txt"), "다른 세션이 고친 것은 섞이지 않는다");
        std::fs::write(work.join("notes.txt"), "원래 폴더에서\n").unwrap();
        // 승인: 같은 파일이 걸려 넣지 않고 알린다 (아무것도 안 바뀜)
        let r = b.asg.decide(id, "approve", None).unwrap();
        assert_eq!(r["conflict"], true);
        assert_eq!(r["files"], json!(["notes.txt"]));
        assert_eq!(state(&b, id), "review");
        assert_eq!(std::fs::read_to_string(work.join("notes.txt")).unwrap(), "원래 폴더에서\n");
        // 브랜치로 남기고 승인
        let r = b.asg.decide(id, "branch", None).unwrap();
        assert_eq!(r["branch"], format!("hudson/task-{task}"));
        assert_eq!(state(&b, id), "done");
        let show = Command::new("git").arg("-C").arg(&work).args(["show", &format!("hudson/task-{task}:notes.txt")]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&show.stdout), "처음\n");
        let t = rows_json(&b.db.conn(), "SELECT status, note FROM session_tasks WHERE id = ?1", params![task]).remove(0);
        assert!(t["note"].as_str().unwrap().contains(&format!("브랜치 hudson/task-{task} 에 남김")), "{t}");
        assert!(std::fs::read_dir(b.dir.join("worktrees")).unwrap().next().is_none(), "복사본은 지운다");

        // 앱 터미널로 넘기기: 멈추고, 복사본에서 바꾼 것을 원래 폴더에 넣고, 그만둔다
        std::fs::remove_file(work.join("notes.txt")).unwrap();
        let task2 = b.db.add_task(SID, "두 번째", "agent", None, None, None).unwrap();
        let id2 = b.asg.assign(task2, "fresh", "edit").unwrap()["id"].as_i64().unwrap();
        until("확인 대기", || state(&b, id2) == "review").await;
        b.asg.begin_handover(id2).unwrap();
        assert_eq!(state(&b, id2), "handover");
        assert!(b.asg.active().is_empty(), "넘기는 중에는 목록에 없다");
        let (folder, brought) = b.asg.finish_handover(id2).unwrap();
        assert_eq!(Path::new(&folder).canonicalize().unwrap(), work);
        assert_eq!(brought, Some(vec!["notes.txt".to_string()]));
        assert_eq!(state(&b, id2), "cancelled");
        assert_eq!(std::fs::read_to_string(work.join("notes.txt")).unwrap(), "처음\n");

        // 그만두기: 복사본에서 바꾼 것은 버리고 원래 폴더는 그대로
        std::fs::remove_file(work.join("notes.txt")).unwrap();
        let task3 = b.db.add_task(SID, "세 번째", "agent", None, None, None).unwrap();
        let id3 = b.asg.assign(task3, "fresh", "edit").unwrap()["id"].as_i64().unwrap();
        until("확인 대기", || state(&b, id3) == "review").await;
        b.asg.decide(id3, "cancel", None).unwrap();
        assert!(!work.join("notes.txt").exists());
        assert!(std::fs::read_dir(b.dir.join("worktrees")).unwrap().next().is_none(), "복사본은 지운다");
        let list = Command::new("git").arg("-C").arg(&work).args(["worktree", "list", "--porcelain"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&list.stdout).matches("worktree ").count(), 1, "git 의 복사본 목록도 정리");
    }

    #[tokio::test]
    async fn fresh_read_only_and_cancel() {
        let b = bench("fresh");
        let work = b.dir.join("work");
        let pid = b.db.agent_project(&json!({ "name": "조사", "done_when": "끝", "folder": work.to_string_lossy() })).unwrap();
        // 대화 기록이 없는 세션이 남긴 일: 이어서를 골라도 새로 시작하고 프로젝트 폴더에서 돈다
        let task = b.db.add_task("99999999-2222-3333-4444-555555555555", "구조 조사하기", "agent", None, None, Some(pid)).unwrap();
        let r = b.asg.assign(task, "continue", "read").unwrap();
        assert_eq!(r["mode"], "fresh");
        assert!(r["copy"].is_null(), "조사만은 원래 폴더에서");
        assert!(r["note"].as_str().unwrap().contains("찾지 못해"));
        let id = r["id"].as_i64().unwrap();
        until("확인 대기", || state(&b, id) == "review").await;
        let call = &calls(&b)[0];
        assert!(!call.contains("--resume"), "{call}");
        assert!(!call.contains(" Edit ") && !call.contains(" Bash "), "조사만이면 고치는 도구가 없다: {call}");
        assert!(call.contains("파일을 바꾸지 말고"), "{call}");
        assert!(call.contains("\"denyWrite\":[") && call.contains("\"allowedDomains\":[]"), "조사는 어디에도 못 쓰고 네트워크도 막는다: {call}");
        assert!(!call.contains("WebFetch"), "웹 페이지 가져오기는 기본으로 주지 않는다: {call}");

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
