//! 현황: 지금 살아 있는 Claude Code 세션 (기존 hudson-fleet 의 /api/graph 와 같은 모양으로 옮김).
//!
//! - 목록: `claude agents --json --all` (5초 동안 다시 쓰고, 읽지 못하면 지난 목록을 그대로 둔다)
//! - `~/.claude/sessions/<pid>.json` 의 entrypoint 가 sdk-cli(= claude -p)면 "자동 호출"(kind auto),
//!   파일이 없으면 방금 끝난 세션이라 뺀다
//! - 제목·모델·컨텍스트: 대화 기록 `~/.claude/projects/*/<sid>.jsonl`, 서브에이전트: `<sid>/subagents/agent-*.jsonl`
//! - 상태는 claude 가 알려 준 글자를 그대로 쓴다 (busy·running 작업 중, blocked·waiting·needs_input 입력 대기, 나머지 쉬는 중)

use crate::{db::Db, job::home};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

/// 끝난 상태
pub const DEAD: [&str; 4] = ["stopped", "completed", "done", "failed"];

/// claude 가 알려 준 상태 → work(작업 중) · wait(입력 대기) · idle(쉬는 중)
pub fn group(status: &str) -> &'static str {
    match status {
        "busy" | "running" => "work",
        "blocked" | "waiting" | "needs_input" => "wait",
        _ => "idle",
    }
}

/// 찾은 글의 앞뒤 (맞은 자리 앞 40자·뒤 80자쯤, 줄바꿈은 빈칸으로). pos·len 은 소문자로 바꾼 글의 바이트 자리
fn snippet(body: &str, pos: usize, len: usize) -> String {
    let low = body.to_lowercase();
    // 소문자로 바꾸면 길이가 달라지는 글자가 있을 수 있어, 글자 수로 자리를 옮긴다
    let at = low[..pos.min(low.len())].chars().count();
    let n = low[pos.min(low.len())..(pos + len).min(low.len())].chars().count();
    let chars: Vec<char> = body.chars().collect();
    let a = at.saturating_sub(40);
    let b = (at + n + 80).min(chars.len());
    let mut s: String = chars[a..b].iter().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if a > 0 {
        s.insert(0, '…');
    }
    if b < chars.len() {
        s.push('…');
    }
    s
}

/// 서브에이전트 기록 파일이 이만큼(초) 늘지 않으면 끝난 것으로 본다
const SUBAGENT_QUIET_SECS: u64 = 180;

struct SubAgent {
    id: String,
    desc: String,
    /// general-purpose · Explore 같은 종류
    kind: String,
    done: bool,
    updated: std::time::SystemTime,
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// `claude --resume` 이나 Job 이 아닌, 이 앱이 띄운 claude 를 목록에서 빼려고 붙이는 이름
pub const INTERNAL: &str = "hudson-fleet-internal";

pub struct Live {
    list: Mutex<(Option<Instant>, Vec<Value>)>,
    titles: Mutex<HashMap<PathBuf, (u64, String, String)>>,
    apps: Mutex<HashMap<i64, Option<String>>>,
    paths: Mutex<HashMap<String, PathBuf>>,
    /// 이 앱이 띄워 붙잡고 있는 세션 id (host 가 고친다)
    hosted: Mutex<std::collections::HashSet<String>>,
    /// 그중 허락이나 답을 기다리는 세션 id
    asking: Mutex<std::collections::HashSet<String>>,
    /// 대화 기록 → (여기까지 읽음, 모델 정보). 기록이 늘면 새로 붙은 부분만 읽는다 (세션 목록이 자주 묻는다)
    models: Mutex<HashMap<PathBuf, (u64, Option<Value>)>>,
    /// 대화 기록 → 그 세션이 만들거나 고친 파일 (늘어난 만큼만 이어 읽는다)
    files: Mutex<HashMap<PathBuf, FileScan>>,
    /// 대화 기록이 없던 세션 id → 확인한 때. Codex·Antigravity·셸 터미널은 Claude 대화 기록이 없어
    /// 세션 목록을 낼 때마다 ~/.claude/projects 를 다 훑었다: 잠깐 기억해 두고 다시 훑지 않는다
    misses: Mutex<HashMap<String, Instant>>,
    /// 대화 기록 → 이어 읽는 최근 활동 (읽은 자리, 최근 사건). 기록이 늘면 새로 붙은 부분만 읽어 덧붙인다
    acts: Mutex<HashMap<PathBuf, ActTail>>,
    /// 대화 기록 → 요약 (늘어난 만큼만 이어 읽는다)
    ovs: Mutex<HashMap<PathBuf, Overview>>,
    /// 대화 기록 → (길이, 바뀐 때, 마지막 차례를 시작한 것)
    origins: Mutex<HashMap<PathBuf, OriginAt>>,
}

/// 기억해 둔 마지막 차례의 시작: (기록 길이, 바뀐 때, human·auto)
type OriginAt = (u64, std::time::SystemTime, Option<&'static str>);

/// 사람이 시키지 않고 스스로 시작하는 차례의 첫 글 (백그라운드 작업 알림·예약 깨우기·다른 세션의 메시지).
/// `<` 로 시작해도 붙여넣기(<pasted_content>)·! 명령(<bash-input>)·/명령(<command-name>)은 사람이 친 것
const AUTO_TURN: [&str; 4] = ["<task-notification", "<scheduled-", "<cross-session-message", "<teammate-message"];

/// 이어 읽는 최근 활동
struct ActTail {
    /// 여기까지 읽음 (마지막 줄바꿈 다음)
    offset: u64,
    /// 최근 사건 (오래된 것부터, 많아야 ACT_KEEP)
    events: std::collections::VecDeque<crate::events::Event>,
}

/// 대화 기록마다 들고 있는 최근 사건 수 (화면은 많아야 300 줄을 묻는다)
const ACT_KEEP: usize = 300;

/// 대화 기록이 없던 세션을 다시 찾아보기까지
const MISS_TTL: std::time::Duration = std::time::Duration::from_secs(10);

/// 세션이 만들거나 고친 파일 하나
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Touch {
    pub path: String,
    /// new 새로 만듦 · edit 고침 (만든 뒤 고쳐도 new)
    pub kind: &'static str,
    /// 마지막으로 만들거나 고친 때 (대화 기록에 적힌 시각 그대로)
    pub at: String,
    /// tool 파일 도구로 만들거나 고침 · folder 세션이 도는 동안 그 폴더에서 바뀐 파일 (명령으로 만든 영상 등)
    pub src: &'static str,
}

/// 폴더에서 `from`~`to` (유닉스 초) 사이에 바뀐 파일, 최근 것부터 `limit` 개.
/// 명령(ffmpeg 등)으로 만든 파일은 파일 도구 기록에 없어서 이것으로 찾는다. 숨은 폴더·node_modules·target 같은 것은 보지 않고,
/// 길어야 3만 개 항목까지만 훑는다. 홈 폴더나 / 는 너무 넓어 훑지 않는다
pub fn folder_changes(dir: &Path, from: i64, to: i64, limit: usize) -> Vec<Touch> {
    const SKIP: &[&str] = &["node_modules", "target", "__pycache__", "venv", "Pods", "DerivedData", "coverage", "bower_components"];
    if dir == home() || dir == Path::new("/") || !dir.is_dir() {
        return Vec::new();
    }
    let secs = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    let mut out: Vec<(i64, Touch)> = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut seen = 0usize;
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 30_000 {
                break;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < 8 && !SKIP.contains(&name.as_ref()) {
                    stack.push((e.path(), depth + 1));
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let Some(mt) = secs(m.modified()) else { continue };
            if mt < from || mt > to {
                continue;
            }
            // 이 세션이 도는 동안 생긴 파일이면 만듦, 그 전부터 있던 파일이면 고침
            let kind = if secs(m.created()).is_some_and(|c| c >= from) { "new" } else { "edit" };
            out.push((mt, Touch { path: e.path().to_string_lossy().into_owned(), kind, at: crate::records::iso_utc(mt), src: "folder" }));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().take(limit).map(|(_, t)| t).collect()
}

/// 대화 기록 하나를 어디까지 읽었고 무엇을 찾았나
#[derive(Default)]
pub struct FileScan {
    offset: u64,
    touches: Vec<Touch>,
    /// 결과를 아직 못 본 파일 도구 부르기: 도구 id → (경로, Write 인지, 시각)
    pending: HashMap<String, (String, bool, String)>,
    /// 대화 기록에 적힌 첫·마지막 시각 (세션이 언제부터 언제까지 일했나)
    first: Option<String>,
    last: Option<String>,
}

impl FileScan {
    /// 늘어난 줄만 읽어 파일 도구(Write·Edit·MultiEdit·NotebookEdit)와 그 결과를 짝짓는다. 실패한 것은 뺀다
    fn read(&mut self, path: &Path) {
        let Ok(meta) = std::fs::metadata(path) else { return };
        let len = meta.len();
        if len < self.offset {
            *self = FileScan::default();
        }
        if len == self.offset {
            return;
        }
        // 다 쓰인 줄까지만 한 줄씩 (마지막 줄은 아직 쓰는 중일 수 있다)
        let from = self.offset;
        self.offset = read_lines(path, from, false, |line| {
            self.line(line);
            true
        });
    }

    fn line(&mut self, line: &str) {
        // 시각만 빠르게 (모든 줄을 풀지 않는다)
        if let Some(i) = line.find("\"timestamp\":\"") {
            let t = &line[i + 13..];
            if let Some(j) = t.find('"') {
                let t = t[..j].to_string();
                if self.first.is_none() {
                    self.first = Some(t.clone());
                }
                self.last = Some(t);
            }
        }
        if !line.contains("\"tool_use\"") && !line.contains("\"tool_result\"") {
            return;
        }
        let Ok(rec) = serde_json::from_str::<Value>(line) else { return };
        let at = rec["timestamp"].as_str().unwrap_or("").to_string();
        for item in rec["message"]["content"].as_array().into_iter().flatten() {
            match item["type"].as_str() {
                Some("tool_use") => {
                    let name = item["name"].as_str().unwrap_or("");
                    if !matches!(name, "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
                        continue;
                    }
                    let input = &item["input"];
                    let Some(p) = input["file_path"].as_str().or(input["notebook_path"].as_str()).filter(|p| !p.is_empty()) else { continue };
                    if let Some(id) = item["id"].as_str() {
                        self.pending.insert(id.to_string(), (p.to_string(), name == "Write", at.clone()));
                    }
                }
                Some("tool_result") => {
                    let Some((p, write, at)) = item["tool_use_id"].as_str().and_then(|id| self.pending.remove(id)) else { continue };
                    if item["is_error"] == true {
                        continue;
                    }
                    let text = match &item["content"] {
                        Value::String(s) => s.clone(),
                        Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join(" "),
                        _ => String::new(),
                    };
                    // Write 는 결과 글로 새 파일인지 덮어썼는지 안다 ("File created successfully" · "has been updated")
                    let kind = if write && !text.contains("updated") { "new" } else { "edit" };
                    match self.touches.iter_mut().find(|t| t.path == p) {
                        Some(t) => {
                            t.at = at;
                            if t.kind != "new" {
                                t.kind = kind;
                            }
                        }
                        None => self.touches.push(Touch { path: p, kind, at, src: "tool" }),
                    }
                }
                _ => {}
            }
        }
    }
}

impl Default for Live {
    fn default() -> Self {
        Self::new()
    }
}

impl Live {
    pub fn new() -> Self {
        Self {
            list: Mutex::new((None, Vec::new())),
            titles: Mutex::default(),
            apps: Mutex::default(),
            paths: Mutex::default(),
            hosted: Mutex::default(),
            asking: Mutex::default(),
            models: Mutex::default(),
            files: Mutex::default(),
            misses: Mutex::default(),
            acts: Mutex::default(),
            ovs: Mutex::default(),
            origins: Mutex::default(),
        }
    }

    /// 이 앱이 띄워 붙잡고 있는 세션(앱 세션)으로 표시하거나 지운다 (host 가 부른다)
    pub fn set_hosted(&self, sid: &str, on: bool) {
        let mut g = self.hosted.lock().unwrap_or_else(|e| e.into_inner());
        if on {
            g.insert(sid.to_string());
        } else {
            g.remove(sid);
        }
    }

    /// 앱 세션이 허락이나 답을 기다리는지 표시한다 (host 가 부른다)
    pub fn set_asking(&self, sid: &str, on: bool) {
        let mut g = self.asking.lock().unwrap_or_else(|e| e.into_inner());
        if on {
            g.insert(sid.to_string());
        } else {
            g.remove(sid);
        }
    }

    /// 이 pid 의 세션을 무엇이 띄웠나: cli(터미널), claude-desktop, sdk-cli … (세션 기록 파일의 entrypoint)
    pub fn entrypoint_of(&self, pid: i64) -> Option<String> {
        let v = read_json(&Self::sessions_dir().join(format!("{pid}.json")))?;
        v["entrypoint"].as_str().map(String::from)
    }

    /// 이 pid 의 세션 상태(작업 중·쉬는 중·입력 대기)가 바뀐 때 (유닉스 초, 세션 기록 파일의 statusUpdatedAt)
    pub fn status_since(&self, pid: i64) -> Option<i64> {
        let v = read_json(&Self::sessions_dir().join(format!("{pid}.json")))?;
        v["statusUpdatedAt"].as_i64().or_else(|| v["updatedAt"].as_i64()).map(|ms| ms / 1000)
    }

    /// 열린 세션 목록을 다음에 부를 때 새로 읽게 한다 (세션을 끝내거나 옮긴 뒤)
    pub fn refresh(&self) {
        self.list.lock().unwrap_or_else(|e| e.into_inner()).0 = None;
    }

    pub fn is_asking(&self, sid: &str) -> bool {
        self.asking.lock().unwrap_or_else(|e| e.into_inner()).contains(sid)
    }

    pub fn is_hosted(&self, sid: &str) -> bool {
        self.hosted.lock().unwrap_or_else(|e| e.into_inner()).contains(sid)
    }

    fn sessions_dir() -> PathBuf {
        home().join(".claude/sessions")
    }

    fn projects_dir() -> PathBuf {
        home().join(".claude/projects")
    }

    /// `claude agents --json --all` 날것 (5초 캐시). 읽지 못하거나 8초 안에 답하지 않으면 지난 목록.
    pub fn agent_list(&self) -> Vec<Value> {
        let mut g = self.list.lock().unwrap_or_else(|e| e.into_inner());
        if g.0.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return g.1.clone();
        }
        let claude = std::env::var("CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
        let mut cmd = Command::new(claude);
        cmd.args(["agents", "--json", "--all"]).current_dir(home());
        for k in crate::runner::SESSION_VARS {
            cmd.env_remove(k);
        }
        if let Ok(Some(out)) = crate::output_within(&mut cmd, Duration::from_secs(8)) {
            if let Ok(Value::Array(a)) = serde_json::from_slice::<Value>(&out.stdout) {
                g.1 = a;
            }
        }
        g.0 = Some(Instant::now());
        g.1.clone()
    }

    /// 화면에 보일 세션: 끝나서 파일이 없는 것과 이 앱이 띄운 Job 용 claude 는 빼고, 앱 세션은 app, 다른 프로그램의 claude -p 는 auto
    pub fn agents(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for s in self.agent_list() {
            let Some(pid) = s.get("pid").and_then(Value::as_i64) else {
                out.push(s);
                continue;
            };
            let file = Self::sessions_dir().join(format!("{pid}.json"));
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let info: Value = serde_json::from_str(&text).unwrap_or(json!({}));
            if info["entrypoint"] == "sdk-cli" {
                if info["name"] == INTERNAL {
                    continue;
                }
                // 이 앱이 띄운 앱 세션은 app, 다른 프로그램의 claude -p 는 auto
                let mut s = s;
                let hosted = s["sessionId"].as_str().is_some_and(|sid| self.is_hosted(sid));
                s["kind"] = json!(if hosted { "app" } else { "auto" });
                // 앱에 허락을 묻고 기다리는 중이면 입력 대기로 보인다
                if hosted && s["sessionId"].as_str().is_some_and(|sid| self.is_asking(sid)) {
                    s["status"] = json!("waiting");
                }
                out.push(s);
            } else {
                out.push(s);
            }
        }
        out
    }

    /// 대화 내용 찾기 (⌘K): 모든 세션의 대화 기록에서 내 말과 답의 글을 찾는다 (생각·도구 결과는 빼고, 대소문자 가리지 않음).
    /// 최근에 쓴 기록부터, 세션마다 마지막 맞은 줄 3개까지. budget 이 지나면 거기까지만 (truncated)
    /// → (결과 [{sid, at, role, snippet}], 끝까지 훑었는지)
    pub fn search_text(&self, q: &str, limit: usize, budget: Duration) -> (Vec<Value>, bool) {
        let q = q.trim();
        if q.chars().count() < 2 {
            return (Vec::new(), true);
        }
        let needle = q.to_lowercase();
        let t0 = Instant::now();
        // 세션 기록 파일들 (서브에이전트 기록은 빼고), 최근에 쓴 것부터
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(Self::projects_dir()) {
            for proj in rd.flatten() {
                let Ok(inner) = std::fs::read_dir(proj.path()) else { continue };
                for f in inner.flatten() {
                    let p = f.path();
                    if p.extension().is_some_and(|e| e == "jsonl") {
                        let m = f.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                        files.push((m, p));
                    }
                }
            }
        }
        files.sort_by(|a, b| b.0.cmp(&a.0));
        let mut out = Vec::new();
        let mut complete = true;
        for (_, p) in files {
            if out.len() >= limit {
                complete = false;
                break;
            }
            if t0.elapsed() > budget {
                complete = false;
                break;
            }
            let Some(sid) = p.file_stem().and_then(|s| s.to_str()).filter(|s| crate::records::valid_sid(s)).map(String::from) else { continue };
            // 한 줄씩 읽는다 (수백 MB 기록을 통째로 올리지 않고, 그림 원본처럼 큰 글 값은 비운 채로). 시간 제한은 파일 안에서도 본다
            let (hits, late) = search_file(&p, &sid, q, &needle, t0 + budget);
            out.extend(hits);
            if late {
                complete = false;
                break;
            }
        }
        out.truncate(limit);
        (out, complete)
    }

    /// 대화 기록 파일 (~/.claude/projects/*/<sid>.jsonl)
    pub fn transcript(&self, sid: &str) -> Option<PathBuf> {
        if !crate::records::valid_sid(sid) {
            return None;
        }
        if let Some(p) = self.paths.lock().unwrap_or_else(|e| e.into_inner()).get(sid) {
            if p.is_file() {
                return Some(p.clone());
            }
        }
        if self.misses.lock().unwrap_or_else(|e| e.into_inner()).get(sid).is_some_and(|at| at.elapsed() < MISS_TTL) {
            return None;
        }
        let Some(p) = find_transcript(sid) else {
            let mut g = self.misses.lock().unwrap_or_else(|e| e.into_inner());
            if g.len() > 1000 {
                g.retain(|_, at| at.elapsed() < MISS_TTL);
            }
            g.insert(sid.to_string(), Instant::now());
            return None;
        };
        self.misses.lock().unwrap_or_else(|e| e.into_inner()).remove(sid);
        self.paths.lock().unwrap_or_else(|e| e.into_inner()).insert(sid.to_string(), p.clone());
        Some(p)
    }

    /// 마지막 차례를 무엇이 시작했나: "human" 사람이 친 말 · "auto" 백그라운드 작업 알림처럼 스스로 (모르면 None).
    /// 기록 끝부분에서 도구 결과·메타(훅·명령 출력)·압축 요약이 아닌 마지막 user 줄을 본다. 기록이 그대로면 지난 결과
    pub fn turn_origin(&self, sid: &str) -> Option<&'static str> {
        let path = self.transcript(sid)?;
        let meta = std::fs::metadata(&path).ok()?;
        let (len, modified) = (meta.len(), meta.modified().ok()?);
        if let Some((l, m, v)) = self.origins.lock().unwrap_or_else(|e| e.into_inner()).get(&path)
            && *l == len
            && *m == modified
        {
            return *v;
        }
        let mut f = std::fs::File::open(&path).ok()?;
        // 끝 1MB 부터, 못 찾으면 4·16MB (그림·긴 도구 결과로 줄이 커서 끝부분에 user 줄이 적다)
        let mut v = None;
        for size in [1_000_000u64, 4_000_000, 16_000_000] {
            let from = len.saturating_sub(size);
            let mut buf = Vec::new();
            f.seek(SeekFrom::Start(from)).ok()?;
            f.read_to_end(&mut buf).ok()?;
            let text = String::from_utf8_lossy(&buf);
            let text = if from > 0 { text.split_once('\n').map(|(_, r)| r).unwrap_or("") } else { &text };
            v = text.lines().rev().filter(|l| l.contains("\"type\":\"user\"")).find_map(turn_start);
            if v.is_some() || from == 0 {
                break;
            }
        }
        let mut g = self.origins.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 200 {
            g.clear();
        }
        g.insert(path, (len, modified, v));
        v
    }

    /// 대화 기록 요약 (제목·내가 한 말·처음·마지막 시각). 늘어난 만큼만 한 줄씩 이어 읽는다 (다 쓰지 않은 마지막 줄은 다음에)
    pub fn overview_of(&self, path: &Path) -> Value {
        let mut g = self.ovs.lock().unwrap_or_else(|e| e.into_inner());
        let o = g.entry(path.to_path_buf()).or_default();
        let Ok(meta) = std::fs::metadata(path) else { return json!({}) };
        let len = meta.len();
        if len < o.offset {
            *o = Overview::default();
        }
        if len > o.offset {
            let from = o.offset;
            o.offset = read_lines(path, from, false, |line| {
                o.feed(line);
                true
            });
        }
        o.value()
    }

    /// 제목: customTitle 이 있으면 그것, 없으면 aiTitle. 파일을 이어 읽는다 (다 쓰지 않은 마지막 줄은 다음에).
    pub fn title_of(&self, sid: &str) -> String {
        let Some(path) = self.transcript(sid) else { return String::new() };
        let mut g = self.titles.lock().unwrap_or_else(|e| e.into_inner());
        let entry = g.entry(path.clone()).or_insert((0, String::new(), String::new()));
        let Ok(meta) = std::fs::metadata(&path) else { return String::new() };
        if meta.len() < entry.0 {
            *entry = (0, String::new(), String::new());
        }
        if meta.len() > entry.0 {
            // 한 줄씩 (수백 MB 기록을 통째로 올리지 않는다)
            let (from, custom, ai) = (entry.0, &mut entry.1, &mut entry.2);
            entry.0 = read_lines(&path, from, false, |line| {
                if line.contains("Title\"")
                    && let Ok(rec) = serde_json::from_str::<Value>(line)
                {
                    if let Some(t) = rec["customTitle"].as_str().filter(|t| !t.is_empty()) {
                        *custom = t.to_string();
                    }
                    if let Some(t) = rec["aiTitle"].as_str().filter(|t| !t.is_empty()) {
                        *ai = t.to_string();
                    }
                }
                true
            });
        }
        if entry.1.is_empty() { entry.2.clone() } else { entry.1.clone() }
    }

    /// 끝난 세션의 Claude Code 이름을 바꾼다: `/rename` 이 남기는 것과 같은 줄을 대화 기록 끝에 덧붙인다.
    /// 다음에 이 세션을 열면 터미널 제목·/resume 목록에도 이 이름이 보인다.
    /// 열린 세션은 자기 이름을 기억하고 다시 적어서 바뀌지 않으므로 부르지 않는다. 바꾼 이름을 돌려준다
    pub fn rename(&self, sid: &str, title: &str) -> Result<String, String> {
        let t = crate::records::cut(&title.split_whitespace().collect::<Vec<_>>().join(" "), 100);
        if t.is_empty() {
            return Err("이름을 적어 주세요".into());
        }
        let path = self.transcript(sid).ok_or("그 세션의 대화 기록을 찾지 못했어요")?;
        let mut f = std::fs::OpenOptions::new().read(true).append(true).open(&path).map_err(|e| e.to_string())?;
        // 마지막 줄이 줄바꿈으로 끝나지 않았으면 먼저 줄을 바꾼다
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut last = *b"\n";
        if len > 0 {
            f.seek(SeekFrom::Start(len - 1)).and_then(|_| f.read_exact(&mut last)).map_err(|e| e.to_string())?;
        }
        // Claude Code 가 적는 것과 같은 순서로
        let line = format!(r#"{{"type":"custom-title","customTitle":{},"sessionId":"{sid}"}}"#, Value::from(t.as_str()));
        let lead = if last[0] == b'\n' { "" } else { "\n" };
        f.write_all(format!("{lead}{line}\n").as_bytes()).map_err(|e| e.to_string())?;
        Ok(t)
    }

    /// 모델·생각 깊이·컨텍스트: 대화 기록 끝 256KB 에서 마지막 assistant 줄
    pub fn model_of(&self, sid: &str) -> Option<Value> {
        let path = self.transcript(sid)?;
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut g = self.models.lock().unwrap_or_else(|e| e.into_inner());
        match g.get(&path) {
            Some((at, v)) if *at == len => return v.clone(),
            // 늘었으면: 새로 붙은 부분에 assistant 줄이 있으면 그것, 없으면 그대로
            Some((at, v)) if *at < len => {
                let (at, old) = (*at, v.clone());
                let (read, found) = model_since(&path, at);
                let v = found.or(old);
                g.insert(path, (at + read, v.clone()));
                return v;
            }
            _ => {}
        }
        // 처음 (또는 기록이 줄었으면): 끝 256KB 에서
        let (end, v) = model_in(&path);
        g.insert(path, (end, v.clone()));
        v
    }

    /// 이 세션(과 그 서브에이전트)이 만들거나 고친 파일, 최근 것부터. 같은 파일은 한 줄 (만든 적이 있으면 new)
    pub fn files_of(&self, sid: &str) -> Vec<Touch> {
        let Some(path) = self.transcript(sid) else { return Vec::new() };
        let mut sources = vec![path.clone()];
        if let Ok(rd) = std::fs::read_dir(path.with_extension("").join("subagents")) {
            sources.extend(rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("agent-") && n.ends_with(".jsonl"))));
        }
        let mut g = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<Touch> = Vec::new();
        for src in sources {
            let scan = g.entry(src.clone()).or_default();
            scan.read(&src);
            for t in &scan.touches {
                match out.iter_mut().find(|o| o.path == t.path) {
                    Some(o) => {
                        if t.at > o.at {
                            o.at = t.at.clone();
                        }
                        if t.kind == "new" {
                            o.kind = "new";
                        }
                    }
                    None => out.push(t.clone()),
                }
            }
        }
        out.sort_by(|a, b| b.at.cmp(&a.at));
        out
    }

    /// 세션이 일한 때: 대화 기록의 첫 시각 ~ 마지막 시각 (유닉스 초). files_of 를 부른 뒤에 정확하다
    pub fn window_of(&self, sid: &str) -> Option<(i64, i64)> {
        let path = self.transcript(sid)?;
        let mut g = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let scan = g.entry(path.clone()).or_default();
        scan.read(&path);
        let a = crate::records::parse_iso(scan.first.as_deref()?)?;
        let b = crate::records::parse_iso(scan.last.as_deref()?)?;
        Some((a, b.max(a)))
    }

    /// 서브에이전트: (id, 설명, 끝났는지).
    /// Claude Code 는 끝났다는 표시를 따로 남기지 않아서, 기록 파일이 3분 넘게 늘지 않았으면 끝난 것으로 본다
    /// (meta.json 에 finished 가 있으면 그것을 따른다)
    pub fn subagents(&self, sid: &str) -> Vec<(String, String, bool)> {
        self.subagent_list(sid).into_iter().map(|a| (a.id, a.desc, a.done)).collect()
    }

    /// 지금 도는 서브에이전트 (세션 목록에 그 세션 아래로 보인다): [{id, desc, type}], 최근에 움직인 것부터
    pub fn running_subagents(&self, sid: &str) -> Vec<Value> {
        let mut v: Vec<SubAgent> = self.subagent_list(sid).into_iter().filter(|a| !a.done).collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.updated));
        v.into_iter().map(|a| json!({ "id": a.id, "desc": a.desc, "type": a.kind })).collect()
    }

    fn subagent_list(&self, sid: &str) -> Vec<SubAgent> {
        let Some(path) = self.transcript(sid) else { return Vec::new() };
        let dir = path.with_extension("").join("subagents");
        let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("agent-") && n.ends_with(".jsonl")
            })
            .collect();
        files.sort();
        let now = std::time::SystemTime::now();
        files
            .into_iter()
            .map(|p| {
                let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").trim_start_matches("agent-").to_string();
                let meta = read_json(&p.with_extension("meta.json")).unwrap_or(Value::Null);
                let desc = meta["description"].as_str().unwrap_or("").to_string();
                let kind = meta["agentType"].as_str().unwrap_or("").to_string();
                let updated = std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                let quiet = now.duration_since(updated).map(|d| d.as_secs() > SUBAGENT_QUIET_SECS).unwrap_or(false);
                let done = meta["finished"].as_bool().unwrap_or(false) || meta["finished"].is_number() || quiet;
                SubAgent { id, desc, kind, done, updated }
            })
            .collect()
    }

    /// 프로세스 줄기: 이 pid 부터 부모를 따라 올라간다 (pid, 이름, 경로)
    pub fn proc_chain(pid: i64) -> Vec<Value> {
        let mut out = Vec::new();
        let mut pid = pid;
        while pid > 1 && out.len() < 32 {
            let Ok(o) = Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid.to_string()]).output() else { break };
            let line = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let Some((ppid, comm)) = line.split_once(char::is_whitespace) else { break };
            let comm = comm.trim();
            let name = match comm.find(".app/") {
                Some(i) => Path::new(&comm[..i]).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
                None => Path::new(comm).file_name().and_then(|n| n.to_str()).unwrap_or(comm).trim_start_matches('-').to_string(),
            };
            out.push(json!({ "pid": pid, "name": name, "path": comm }));
            pid = ppid.trim().parse().unwrap_or(0);
        }
        out
    }

    /// 이 세션을 띄운 앱 (Ghostty, Terminal 등). pid 마다 한 번만 찾는다.
    pub fn host_app(&self, pid: i64) -> Option<String> {
        if let Some(v) = self.apps.lock().unwrap_or_else(|e| e.into_inner()).get(&pid) {
            return v.clone();
        }
        let app = Self::proc_chain(pid).into_iter().find_map(|p| {
            let path = p["path"].as_str()?;
            let i = path.find(".app/")?;
            Path::new(&path[..i]).file_name().and_then(|n| n.to_str()).map(String::from)
        });
        let mut g = self.apps.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 256 {
            g.clear();
        }
        g.insert(pid, app.clone());
        app
    }

    /// 현황 그림: 프로젝트(폴더) → 세션 → 서브에이전트
    pub fn graph(&self, db: &Db) -> Value {
        let mut nodes: Vec<Value> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut edges: Vec<Value> = Vec::new();
        for s in self.agents() {
            let sid = s["sessionId"].as_str().unwrap_or("").to_string();
            let cwd = s["cwd"].as_str().unwrap_or("").to_string();
            let pkey = format!("p:{cwd}");
            if seen.insert(pkey.clone()) {
                let label = Path::new(&cwd).file_name().and_then(|n| n.to_str()).unwrap_or(&cwd).to_string();
                nodes.push(json!({ "type": "project", "label": label, "bgId": null, "id": pkey }));
            }
            let mut node = s.clone();
            if let Some(pid) = s["pid"].as_i64() {
                if let Some(app) = self.host_app(pid) {
                    node["app"] = json!(app);
                }
            }
            if let Some(m) = self.model_of(&sid) {
                for (k, v) in m.as_object().cloned().unwrap_or_default() {
                    node[k] = v;
                }
            }
            let status = s["status"].as_str().filter(|x| !x.is_empty()).or_else(|| s["state"].as_str()).unwrap_or("").to_string();
            let title = db.my_title(&sid).unwrap_or_else(|| self.title_of(&sid));
            node["type"] = json!("session");
            node["label"] = s.get("name").filter(|n| !n.is_null()).cloned().unwrap_or_else(|| s["id"].clone());
            node["title"] = json!(title);
            node["task"] = db.last_task(&sid).unwrap_or(Value::Null);
            node["status"] = json!(status);
            node["bgId"] = s.get("id").cloned().unwrap_or(Value::Null);
            node["id"] = json!(format!("s:{sid}"));
            nodes.push(node);
            edges.push(json!({ "source": pkey, "target": format!("s:{sid}") }));
            for (aid, desc, done) in self.subagents(&sid) {
                let akey = format!("a:{aid}");
                nodes.push(json!({ "type": "agent", "label": if desc.is_empty() { aid.clone() } else { desc }, "sid": sid,
                                   "status": if done { "done" } else { "running" }, "bgId": null, "id": akey }));
                edges.push(json!({ "source": format!("s:{sid}"), "target": akey }));
            }
        }
        json!({ "home": home(), "nodes": nodes, "edges": edges })
    }

    /// 세션 옆 칸: 프로세스 줄기, 대화 요약(제목·내가 한 말·처음·마지막 시각), 작업 목록
    pub fn session_detail(&self, db: &Db, sid: &str) -> Value {
        let raw = self.agent_list().into_iter().find(|s| s["sessionId"] == sid);
        let proc_ = raw.and_then(|s| s["pid"].as_i64()).map(Self::proc_chain).unwrap_or_default();
        let mut overview = self.transcript(sid).map(|p| self.overview_of(&p)).unwrap_or_else(|| json!({}));
        if let Some(t) = db.my_title(sid) {
            overview["title"] = json!(t);
        }
        let m = self.model_of(sid).unwrap_or_default();
        json!({ "home": home(), "proc": proc_, "overview": overview, "tasks": db.shown_tasks(sid), "activity": self.activity(sid, 30), "model": m["model"], "effort": m["effort"] })
    }

    /// 대화 기록에 적힌 그 세션의 폴더 (`claude --resume` 은 이 폴더에서 해야 대화를 찾는다)
    pub fn cwd_of(&self, sid: &str) -> Option<String> {
        use std::io::BufRead;
        let f = std::fs::File::open(self.transcript(sid)?).ok()?;
        std::io::BufReader::new(f)
            .lines()
            .take(200)
            .map_while(Result::ok)
            .find_map(|l| serde_json::from_str::<Value>(&l).ok()?.get("cwd")?.as_str().map(String::from))
    }

    /// 세션의 최근 활동: 대화 기록 끝부분에서 사람이 한 말, 에이전트의 말, 쓴 도구, 도구 결과.
    /// 끝에서 400KB 부터 읽고, 그림처럼 큰 줄 때문에 `max` 줄이 안 나오면 더 앞에서부터 (최대 8MB) 다시 읽는다.
    pub fn activity(&self, sid: &str, max: usize) -> Vec<crate::events::Event> {
        let Some(path) = self.transcript(sid) else { return Vec::new() };
        self.activity_at(path, max)
    }

    /// 대화 기록 파일의 최근 활동 (activity 가 쓴다)
    fn activity_at(&self, path: PathBuf, max: usize) -> Vec<crate::events::Event> {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(&path) else { return Vec::new() };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        // 이어 읽기: 그대로면 들고 있는 것, 늘었으면 새로 붙은 다 쓴 줄만 읽어 덧붙인다 (사건은 줄마다 따로라 이어 붙여도 같다)
        {
            let mut g = self.acts.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(t) = g.get_mut(&path)
                && t.offset <= len
                && max <= ACT_KEEP
            {
                if t.offset < len && f.seek(SeekFrom::Start(t.offset)).is_ok() {
                    let mut buf = Vec::new();
                    let _ = f.read_to_end(&mut buf);
                    if let Some(i) = buf.iter().rposition(|b| *b == b'\n') {
                        t.offset += i as u64 + 1;
                        t.events.extend(crate::events::from_log(&String::from_utf8_lossy(&buf[..i]), usize::MAX));
                        let over = t.events.len().saturating_sub(ACT_KEEP);
                        t.events.drain(..over);
                    }
                }
                return t.events.iter().skip(t.events.len().saturating_sub(max)).cloned().collect();
            }
        }
        // 처음 (또는 기록이 줄었으면): 끝부분에서 최근 사건을 모은다
        let want = max.max(ACT_KEEP);
        let mut out = Vec::new();
        let mut end = 0u64;
        for size in [400_000u64, 2_000_000, 8_000_000] {
            let from = len.saturating_sub(size);
            let mut buf = Vec::new();
            if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut buf).is_err() {
                break;
            }
            let text = String::from_utf8_lossy(&buf);
            // 중간부터 읽었으면 잘린 첫 줄은 버린다
            let text = if from > 0 { text.split_once('\n').map(|(_, r)| r).unwrap_or("") } else { &text };
            out = crate::events::from_log(text, want);
            // 다 쓴 줄까지 읽은 자리 (마지막 줄이 아직 쓰는 중이면 다음에)
            end = if buf.last() == Some(&b'\n') { len } else { from + buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i as u64 + 1) };
            if out.len() >= want || from == 0 {
                break;
            }
        }
        let mut g = self.acts.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 200 {
            g.clear();
        }
        let keep: std::collections::VecDeque<_> = out.iter().skip(out.len().saturating_sub(ACT_KEEP)).cloned().collect();
        g.insert(path, ActTail { offset: end, events: keep });
        out.iter().skip(out.len().saturating_sub(max)).cloned().collect()
    }

    /// 살아 있는(목록에 있는) 세션인지
    pub fn is_live(&self, sid: &str) -> bool {
        self.agent_list().iter().any(|s| s["sessionId"] == sid)
    }
}

/// 대화 기록 하나에서 찾기 (⌘K): 내 말과 답의 글에서, 마지막(가장 최근) 3개를 최근 것부터 → (찾은 것, 시간이 다 돼 중간에 멈췄는지).
/// q 는 다듬은 찾는 말, needle 은 그 소문자. 영문은 대소문자 없이, 그 밖의 글은 그대로 줄에서 찾은 뒤 글 본문에서 다시 본다
fn search_file(p: &Path, sid: &str, q: &str, needle: &str, deadline: Instant) -> (Vec<Value>, bool) {
    let ascii_needle = needle.is_ascii();
    let mut hits: std::collections::VecDeque<Value> = std::collections::VecDeque::new();
    let mut n = 0usize;
    let mut late = false;
    read_lines(p, 0, true, |line| {
        n += 1;
        if n % 256 == 0 && Instant::now() > deadline {
            late = true;
            return false;
        }
        let found = if ascii_needle {
            line.as_bytes().windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
        } else {
            line.contains(q)
        };
        if !found {
            return true;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { return true };
        let role = match v["type"].as_str() {
            Some("user") => "user",
            Some("assistant") => "assistant",
            _ => return true,
        };
        if v["isMeta"] == true || v["isSidechain"] == true {
            return true;
        }
        let body = match &v["message"]["content"] {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts.iter().filter(|x| x["type"] == "text").filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
            _ => return true,
        };
        // 앱이 붙인 안내·명령 꼬리표(<command-name> 등)는 빼고 사람의 글만
        if body.trim_start().starts_with('<') {
            return true;
        }
        let Some(pos) = body.to_lowercase().find(needle) else { return true };
        hits.push_back(json!({ "sid": sid, "at": v["timestamp"], "role": role, "snippet": snippet(&body, pos, needle.len()) }));
        if hits.len() > 3 {
            hits.pop_front();
        }
        true
    });
    (hits.into_iter().rev().collect(), late)
}

/// 1MB 를 넘는 줄은 그 안에서 이보다 긴 글 값(그림 원본 base64 등)을 읽으면서 "" 로 비운다 (Codex 쪽 LineFilter 와 같은 생각)
const BIG_STRING: usize = 1 << 20;
/// 글 값을 비우고도 이보다 긴 줄은 통째로 건너뛴다
const BIG_LINE: usize = 16 << 20;

/// 줄 하나의 큰 글 값을 비우며 모은다 (줄바꿈이 없는 조각을 차례로 받는다). 따옴표 안의 \ 이스케이프를 따라가 글의 끝을 찾는다
#[derive(Default)]
struct BigStrings {
    out: Vec<u8>,
    in_str: bool,
    esc: bool,
    /// 지금 글 값이 시작한 자리 (out 안)
    start: usize,
    /// 지금 글 값을 비우는 중
    skip: bool,
    /// BIG_LINE 을 넘어 이 줄은 버린다
    over: bool,
}

impl BigStrings {
    fn feed(&mut self, mut s: &[u8]) {
        while !s.is_empty() && !self.over {
            if !self.in_str {
                let i = s.iter().position(|&b| b == b'"').unwrap_or(s.len());
                self.out.extend_from_slice(&s[..i]);
                if i < s.len() {
                    self.in_str = true;
                    self.start = self.out.len();
                    self.out.push(b'"');
                }
                s = &s[(i + 1).min(s.len())..];
            } else if self.esc {
                self.esc = false;
                if !self.skip {
                    self.out.push(s[0]);
                }
                s = &s[1..];
            } else {
                let i = s.iter().position(|&b| b == b'"' || b == b'\\').unwrap_or(s.len());
                if !self.skip {
                    self.out.extend_from_slice(&s[..i]);
                    if self.out.len() - self.start > BIG_STRING {
                        self.out.truncate(self.start + 1);
                        self.skip = true;
                    }
                }
                match s.get(i) {
                    Some(b'"') => {
                        self.in_str = false;
                        self.skip = false;
                        self.out.push(b'"');
                    }
                    Some(_) => {
                        self.esc = true;
                        if !self.skip {
                            self.out.push(b'\\');
                        }
                    }
                    None => {}
                }
                s = &s[(i + 1).min(s.len())..];
            }
            if self.out.len() > BIG_LINE {
                self.over = true;
                self.out = Vec::new();
            }
        }
    }
}

/// 대화 기록(JSONL)을 from 부터 한 줄씩 읽는다 (파일을 통째로 메모리에 올리지 않는다). 1MB 를 넘는 줄은 그 안의 1MB 넘는 글 값을 비우고,
/// 그래도 16MB 를 넘으면 건너뛴다 (그보다 작은 줄은 그대로). f 가 false 를 돌려주면 그 줄에서 멈춘다.
/// tail 이면 줄바꿈으로 끝나지 않은 마지막 줄도 (다 쓴 파일을 한 번 읽을 때), 아니면 다음에 (아직 쓰는 중일 수 있어 이어 읽을 때).
/// → 읽은 줄의 끝 자리
fn read_lines(path: &Path, from: u64, tail: bool, mut f: impl FnMut(&str) -> bool) -> u64 {
    use std::io::BufRead;
    let Ok(mut file) = std::fs::File::open(path) else { return from };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return from;
    }
    let mut r = std::io::BufReader::with_capacity(256 << 10, file);
    let mut pos = from;
    // 지금 줄: 작으면 그대로(line), 1MB 를 넘으면 큰 글 값을 비우며(big)
    let mut line: Vec<u8> = Vec::new();
    let mut big: Option<BigStrings> = None;
    let mut taken = 0u64;
    let add = |line: &mut Vec<u8>, big: &mut Option<BigStrings>, s: &[u8]| match big {
        Some(b) => b.feed(s),
        None => {
            line.extend_from_slice(s);
            if line.len() > BIG_STRING {
                let mut b = BigStrings::default();
                b.feed(line);
                *line = Vec::new();
                *big = Some(b);
            }
        }
    };
    let mut emit = |line: &mut Vec<u8>, big: &mut Option<BigStrings>| -> bool {
        let bytes: Option<&[u8]> = match big {
            Some(b) if b.over => None,
            Some(b) => Some(&b.out),
            None => Some(line),
        };
        let go = bytes.is_none_or(|b| {
            let b = b.strip_suffix(b"\r").unwrap_or(b);
            f(&String::from_utf8_lossy(b))
        });
        line.clear();
        *big = None;
        go
    };
    loop {
        let buf = match r.fill_buf() {
            Ok(b) if !b.is_empty() => b,
            _ => break,
        };
        let n = buf.len();
        let mut rest = buf;
        while let Some(i) = rest.iter().position(|&b| b == b'\n') {
            add(&mut line, &mut big, &rest[..i]);
            pos += taken + i as u64 + 1;
            taken = 0;
            if !emit(&mut line, &mut big) {
                return pos;
            }
            rest = &rest[i + 1..];
        }
        add(&mut line, &mut big, rest);
        taken += rest.len() as u64;
        r.consume(n);
    }
    if tail && taken > 0 {
        pos += taken;
        emit(&mut line, &mut big);
    }
    pos
}

/// 대화 기록 파일 (~/.claude/projects/*/<sid>.jsonl) 을 찾는다 (Live 없이 쓰는 곳: 실행기)
pub fn find_transcript(sid: &str) -> Option<PathBuf> {
    if !crate::records::valid_sid(sid) {
        return None;
    }
    let name = format!("{sid}.jsonl");
    std::fs::read_dir(Live::projects_dir()).ok()?.flatten().map(|d| d.path().join(&name)).find(|p| p.is_file())
}

/// 그 세션이 일하던 폴더 (대화 기록 줄의 cwd). Job 이 그 세션을 부르고 일할 폴더를 비워 두면 여기서 일한다
pub fn session_cwd(sid: &str) -> Option<String> {
    use std::io::BufRead;
    let f = std::fs::File::open(find_transcript(sid)?).ok()?;
    std::io::BufReader::new(f)
        .lines()
        .take(200)
        .map_while(Result::ok)
        .filter(|l| l.contains("\"cwd\""))
        .find_map(|l| serde_json::from_str::<Value>(&l).ok()?["cwd"].as_str().filter(|c| !c.is_empty()).map(String::from))
}

/// 그 세션이 마지막으로 쓴 모델과 effort (claude-opus-5-5, xhigh 같은). Job 이 그 세션을 부를 때 같은 모델로 이어 가려고
pub fn last_model(sid: &str) -> Option<(String, Option<String>)> {
    let v = model_in(&find_transcript(sid)?).1?;
    Some((v["model"].as_str()?.to_string(), v["effort"].as_str().map(String::from)))
}

/// 대화 기록 끝 256KB 에서 마지막 assistant 줄의 모델·생각 깊이·컨텍스트
/// → (여기까지 읽음: 마지막 줄바꿈 다음, 모델 정보)
fn model_in(path: &Path) -> (u64, Option<Value>) {
    let Ok(mut f) = std::fs::File::open(path) else { return (0, None) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(262_144);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut buf).is_err() {
        return (0, None);
    }
    let end = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    (from + end as u64, model_scan(&String::from_utf8_lossy(&buf[..end])))
}

/// at 부터 새로 붙은 다 쓴 줄에서 → (읽은 바이트, 모델 정보)
fn model_since(path: &Path, at: u64) -> (u64, Option<Value>) {
    let Ok(mut f) = std::fs::File::open(path) else { return (0, None) };
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(at)).is_err() || f.read_to_end(&mut buf).is_err() {
        return (0, None);
    }
    let Some(i) = buf.iter().rposition(|b| *b == b'\n') else { return (0, None) };
    ((i + 1) as u64, model_scan(&String::from_utf8_lossy(&buf[..=i])))
}

/// 글에서 마지막 assistant 줄의 모델·생각 깊이·컨텍스트
fn model_scan(text: &str) -> Option<Value> {
    for line in text.lines().rev() {
        if !line.contains("\"type\":\"assistant\"") {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(line) else { continue };
        let model = rec["message"]["model"].as_str().unwrap_or("").to_string();
        // 오류 안내 같은 것은 "<synthetic>" 으로 적힌다
        if !model.starts_with("claude") {
            continue;
        }
        let u = &rec["message"]["usage"];
        let n = |k: &str| u[k].as_i64().unwrap_or(0);
        let ctx = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
        let small = model.contains("claude-3") || old_four(&model);
        let ctx_max = if small && ctx <= 200_000 { 200_000 } else { 1_000_000 };
        return Some(json!({ "model": model, "effort": rec.get("effort").cloned().unwrap_or(Value::Null), "ctx": ctx, "ctxMax": ctx_max }));
    }
    None
}

/// 이 pid 의 프로세스가 살아 있나
pub fn alive(pid: i64) -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// 5초마다 도는 확인: 알림, 세션 상태 기록, 끝난 세션 닫기, /clear·/resume 이어짐 기록
pub struct Watcher {
    /// 지난번 살아 있던 세션 (자동 호출 포함): sid → 칸
    prev: HashMap<String, Value>,
    /// 지난번 사람이 쓰는 세션의 상태 (알림용): sid → 칸
    shown: HashMap<String, Value>,
    /// pid → 지난번 그 pid 의 세션 (세션이 바뀌면 이어짐)
    pids: HashMap<i64, String>,
    primed: bool,
}

impl Watcher {
    /// 앱이 꺼져 있는 동안 끝난 세션도 닫도록, DB 에 열려 있는 세션부터 지켜본다
    pub fn new(db: &Db) -> Self {
        let prev = db.unclosed_sessions().into_iter().filter_map(|n| Some((n["sessionId"].as_str()?.to_string(), n))).collect();
        Self { prev, shown: HashMap::new(), pids: HashMap::new(), primed: false }
    }

    /// 한 번 확인한다. notify(제목, 내용, 세션 id) 는 입력 대기로 바뀌거나 끝난 세션을 알릴 때 불린다.
    pub fn tick(&mut self, live: &Live, db: &Db, notify: &dyn Fn(&str, &str, &str)) {
        let g = live.graph(db);
        let home_dir = home().to_string_lossy().into_owned();
        let sessions: Vec<&Value> = g["nodes"].as_array().map(|a| a.iter().filter(|n| n["type"] == "session").collect()).unwrap_or_default();
        let listed: HashMap<String, String> =
            sessions.iter().map(|n| (n["sessionId"].as_str().unwrap_or("").to_string(), n["status"].as_str().unwrap_or("").to_string())).collect();
        let alive_now: HashMap<String, Value> = sessions
            .iter()
            .filter(|n| !DEAD.contains(&n["status"].as_str().unwrap_or("")))
            .map(|n| (n["sessionId"].as_str().unwrap_or("").to_string(), (*n).clone()))
            .collect();

        // 알림: 사람이 쓰는 세션(자동 호출 빼고)이 입력 대기로 바뀌거나 사라지면
        let shown: HashMap<String, Value> = alive_now.iter().filter(|(_, n)| n["kind"] != "auto").map(|(k, v)| (k.clone(), v.clone())).collect();
        if self.primed {
            for (sid, p) in &self.shown {
                let name = p["title"].as_str().filter(|t| !t.is_empty()).or_else(|| p["label"].as_str()).unwrap_or("세션");
                let cwd = p["cwd"].as_str().unwrap_or("").replacen(&home_dir, "~", 1);
                match shown.get(sid) {
                    None => notify(&format!("{name} 끝났습니다"), &cwd, sid),
                    Some(n) if group(n["status"].as_str().unwrap_or("")) == "wait" && group(p["status"].as_str().unwrap_or("")) != "wait" => {
                        notify(&format!("{name} 입력을 기다립니다"), &cwd, sid)
                    }
                    _ => {}
                }
            }
        }
        self.shown = shown;
        self.primed = true;

        // 같은 프로세스에서 세션이 바뀌면(/clear·/resume) 이어짐으로 적는다
        for (sid, n) in &alive_now {
            if let Some(pid) = n["pid"].as_i64() {
                if let Some(old) = self.pids.insert(pid, sid.clone()) {
                    if &old != sid {
                        db.link_sessions(&old, sid, "switched");
                    }
                }
            }
        }

        // 끝난 세션 닫기 (목록에서 잠깐 빠졌지만 프로세스가 같은 세션으로 살아 있으면 기다린다)
        let mut kept = HashMap::new();
        for (sid, n) in std::mem::take(&mut self.prev) {
            if alive_now.contains_key(&sid) {
                continue;
            }
            if !listed.contains_key(&sid) && still_running(&n) {
                kept.insert(sid, n);
                continue;
            }
            let status = listed.get(&sid).map(String::as_str).unwrap_or("gone");
            archive(live, db, &n, status);
        }
        for (sid, n) in &alive_now {
            db.track_session(n, group(n["status"].as_str().unwrap_or("")));
            kept.insert(sid.clone(), n.clone());
        }
        self.prev = kept;
    }
}

/// 목록에서 빠졌지만 그 프로세스가 아직 같은 세션으로 살아 있나 (잠깐 빠진 것)
fn still_running(n: &Value) -> bool {
    let Some(pid) = n["pid"].as_i64() else { return false };
    if !alive(pid) {
        return false;
    }
    match read_json(&Live::sessions_dir().join(format!("{pid}.json"))) {
        Some(info) => info["sessionId"] == n["sessionId"],
        None => true,
    }
}

/// 끝난 세션을 닫는다: 끝난 이유(switched 세션 전환 · exited 프로세스 종료 · gone 사라짐 · 백그라운드는 그 상태)와 제목
fn archive(live: &Live, db: &Db, n: &Value, status: &str) {
    let reason = if n["kind"] == "background" {
        status.to_string()
    } else {
        match n["pid"].as_i64() {
            None => "gone".into(),
            Some(pid) if alive(pid) => "switched".into(),
            Some(_) => "exited".into(),
        }
    };
    let sid = n["sessionId"].as_str().unwrap_or("");
    match live.transcript(sid) {
        Some(p) => {
            // 화면이 이어 읽던 요약이 있으면 늘어난 만큼만 읽는다 (수백 MB 기록을 닫을 때마다 다시 읽지 않게). 닫은 세션의 것은 더 들고 있지 않는다
            let ov = live.overview_of(&p);
            live.ovs.lock().unwrap_or_else(|e| e.into_inner()).remove(&p);
            db.close_session(n, ov["title"].as_str(), ov["first"].as_str(), ov["last"].as_str(), &reason);
        }
        None => db.close_session(n, None, None, None, &reason),
    }
}

/// 모델 이름에 -4-0 ~ -4-5 (뒤에 숫자가 더 붙지 않음)가 있나 (200K 컨텍스트 모델)
fn old_four(model: &str) -> bool {
    let b = model.as_bytes();
    model.match_indices("-4-").any(|(i, _)| {
        let d = b.get(i + 3).copied();
        let next = b.get(i + 4).copied();
        matches!(d, Some(b'0'..=b'5')) && !next.is_some_and(|c| c.is_ascii_digit())
    })
}

/// 대화 기록 한 줄이 차례를 시작한 user 줄이면 그것을 무엇이 시작했나 ("human" · "auto"). 도구 결과·메타·압축 요약·빈 글은 None
fn turn_start(line: &str) -> Option<&'static str> {
    let rec: Value = serde_json::from_str(line).ok()?;
    if rec["type"] != "user" || rec["isMeta"] == true || rec["isCompactSummary"] == true {
        return None;
    }
    let t = match &rec["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            if a.iter().any(|b| b["type"] == "tool_result") {
                return None;
            }
            a.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(" ")
        }
        _ => return None,
    };
    let t = t.trim_start();
    if t.is_empty() {
        return None;
    }
    Some(if AUTO_TURN.iter().any(|p| t.starts_with(p)) { "auto" } else { "human" })
}

#[cfg(test)]
mod tail_tests {
    use super::*;
    use std::io::Write;

    fn line(i: usize) -> String {
        format!("{{\"type\":\"assistant\",\"timestamp\":\"t{i}\",\"message\":{{\"model\":\"claude-opus-5-5\",\"usage\":{{\"input_tokens\":{i}}},\"content\":[{{\"type\":\"text\",\"text\":\"말 {i}\"}}]}}}}\n")
    }

    #[test]
    fn reads_only_what_was_appended() {
        let dir = std::env::temp_dir().join(format!("fleet-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let mut f = std::fs::File::create(&p).unwrap();
        for i in 0..10 { f.write_all(line(i).as_bytes()).unwrap(); }
        let live = Live::new();
        let texts = |v: Vec<crate::events::Event>| v.into_iter().map(|e| e.text).collect::<Vec<_>>();
        assert_eq!(texts(live.activity_at(p.clone(), 3)), ["말 7", "말 8", "말 9"]);
        // 덧붙임 + 아직 쓰는 중인 반쪽 줄
        for i in 10..13 { f.write_all(line(i).as_bytes()).unwrap(); }
        let half = line(13);
        f.write_all(&half.as_bytes()[..20]).unwrap();
        f.flush().unwrap();
        assert_eq!(texts(live.activity_at(p.clone(), 3)), ["말 10", "말 11", "말 12"]);
        // 반쪽 줄을 마저 쓰면 다음에 그 줄도
        f.write_all(&half.as_bytes()[20..]).unwrap();
        f.flush().unwrap();
        let inc = texts(live.activity_at(p.clone(), 5));
        let fresh = texts(Live::new().activity_at(p.clone(), 5));
        assert_eq!(inc, fresh);
        assert_eq!(inc, ["말 9", "말 10", "말 11", "말 12", "말 13"]);
        // 모델: 처음은 끝부분에서, 늘면 새로 붙은 부분에서
        let (end, v) = model_in(&p);
        assert_eq!(v.unwrap()["ctx"], 13);
        f.write_all(line(14).as_bytes()).unwrap();
        f.flush().unwrap();
        let (read, v) = model_since(&p, end);
        assert_eq!(v.unwrap()["ctx"], 14);
        assert_eq!(end + read, std::fs::metadata(&p).unwrap().len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod turn_tests {
    use super::turn_start;

    #[test]
    fn tells_who_started_the_turn() {
        assert_eq!(turn_start(r#"{"type":"user","message":{"content":"배포해 줘"}}"#), Some("human"));
        assert_eq!(turn_start(r#"{"type":"user","message":{"content":[{"type":"text","text":"<task-notification> 끝남"}]}}"#), Some("auto"));
        assert_eq!(turn_start(r#"{"type":"user","message":{"content":"<pasted_content id=\"a\">x</pasted_content> 봐 줘"}}"#), Some("human"));
        assert_eq!(turn_start(r#"{"type":"user","message":{"content":"<bash-input>ls</bash-input>"}}"#), Some("human"));
        assert_eq!(turn_start(r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#), None);
        assert_eq!(turn_start(r#"{"type":"user","isMeta":true,"message":{"content":"hook"}}"#), None);
        assert_eq!(turn_start(r#"{"type":"assistant","message":{"content":"hi"}}"#), None);
    }
}

/// 대화 기록 요약을 읽어 가는 중의 상태 (이어 읽기용)
#[derive(Default)]
struct Overview {
    offset: u64,
    custom: String,
    ai: String,
    first: Value,
    last: Value,
    prompts: Vec<Value>,
}

impl Overview {
    /// 줄 하나
    fn feed(&mut self, line: &str) {
        let Ok(rec) = serde_json::from_str::<Value>(line) else { return };
        if let Some(t) = rec["customTitle"].as_str().filter(|t| !t.is_empty()) {
            self.custom = t.into();
        }
        if let Some(t) = rec["aiTitle"].as_str().filter(|t| !t.is_empty()) {
            self.ai = t.into();
        }
        if let Some(ts) = rec.get("timestamp").filter(|t| t.is_string()) {
            if self.first.is_null() {
                self.first = ts.clone();
            }
            self.last = ts.clone();
        }
        if let Some(p) = prompt_text(&rec) {
            self.prompts.push(json!({ "ts": rec["timestamp"], "text": p.chars().take(300).collect::<String>() }));
        }
    }

    fn value(&self) -> Value {
        let title = if self.custom.is_empty() { &self.ai } else { &self.custom };
        json!({ "title": title, "prompts": self.prompts, "first": self.first, "last": self.last })
    }
}

/// 대화 기록 요약: 제목, 내가 한 말(300자씩), 처음·마지막 시각 (한 번만 읽을 때, 한 줄씩. 자주 묻는 곳은 Live::overview_of)
pub fn overview(path: &Path) -> Value {
    if !path.is_file() {
        return json!({});
    }
    let mut o = Overview::default();
    read_lines(path, 0, true, |line| {
        o.feed(line);
        true
    });
    o.value()
}

/// 사람이 친 말 (메타·압축 요약·<로 시작하는 명령 출력은 뺀다)
fn prompt_text(rec: &Value) -> Option<String> {
    if rec["type"] != "user" || rec["isMeta"].as_bool() == Some(true) || rec["isCompactSummary"].as_bool() == Some(true) {
        return None;
    }
    let c = &rec["message"]["content"];
    let t = match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => return None,
    };
    let t = t.trim().to_string();
    (!t.is_empty() && !t.starts_with('<')).then_some(t)
}

#[cfg(test)]
mod search_tests {
    #[test]
    fn makes_snippets_around_the_match() {
        let body = format!("{}배포 순서를 정하자{}", "가".repeat(60), "나".repeat(100));
        let pos = body.to_lowercase().find("배포").unwrap();
        let s = super::snippet(&body, pos, "배포".len());
        assert!(s.starts_with('…') && s.ends_with('…'), "{s}");
        assert!(s.contains("배포 순서를 정하자"), "{s}");
        assert_eq!(super::snippet("Deploy the APP now", 11, 3), "Deploy the APP now");
    }

    use super::*;

    /// 시험용 대화 기록 줄
    fn rec(v: Value) -> String {
        format!("{v}\n")
    }

    #[test]
    fn finds_in_a_transcript_line_by_line_skipping_huge_values() {
        let dir = std::env::temp_dir().join(format!("fleet-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let img = "ok".repeat(1 << 20); // 2MB 그림 원본 (찾는 말이 들어 있어도 맞지 않아야 함)
        let mut text = String::new();
        text += &rec(json!({ "type": "user", "timestamp": "t1", "message": { "content": "배포 순서를 정하자" } }));
        text += &rec(json!({ "type": "user", "timestamp": "t2", "message": { "content": [{ "type": "image", "source": { "data": img } }, { "type": "text", "text": "이 화면 봐 줘" }] } }));
        text += &rec(json!({ "type": "assistant", "timestamp": "t3", "message": { "content": [{ "type": "text", "text": "OK, 배포는 내일" }] } }));
        text += &rec(json!({ "type": "user", "isMeta": true, "timestamp": "t4", "message": { "content": "ok 메타" } }));
        text += &rec(json!({ "type": "user", "timestamp": "t5", "message": { "content": "<command-name>ok</command-name>" } }));
        for i in 0..4 {
            text += &rec(json!({ "type": "user", "timestamp": format!("u{i}"), "message": { "content": format!("Ok 다시 {i}") } }));
        }
        // 끝까지 쓰이지 않은 줄도 (다 쓴 파일처럼 읽는다)
        text += r#"{"type":"assistant","timestamp":"t9","message":{"content":"마지막 ok"}}"#;
        std::fs::write(&p, &text).unwrap();
        let far = Instant::now() + Duration::from_secs(60);
        let (hits, late) = search_file(&p, "sid", "ok", "ok", far);
        assert!(!late);
        let at: Vec<&str> = hits.iter().filter_map(|h| h["at"].as_str()).collect();
        assert_eq!(at, ["t9", "u3", "u2"], "마지막 3개, 최근 것부터 (그림 원본·메타·명령 꼬리표는 빼고)");
        let (hits, _) = search_file(&p, "sid", "배포", "배포", far);
        let at: Vec<&str> = hits.iter().filter_map(|h| h["at"].as_str()).collect();
        assert_eq!(at, ["t3", "t1"]);
        assert_eq!(hits[1]["snippet"], "배포 순서를 정하자");
        // 시간이 다 되면 파일 중간에서도 멈춘다
        let many: String = (0..600).map(|i| rec(json!({ "type": "user", "message": { "content": format!("말 {i}") } }))).collect();
        std::fs::write(&p, many).unwrap();
        let (_, late) = search_file(&p, "sid", "말", "말", Instant::now());
        assert!(late);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_lines_without_loading_the_whole_file() {
        let dir = std::env::temp_dir().join(format!("fleet-lines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        let small = [r#"{"a":"가\"나\\","b":1}"#, r#"{"c":"crlf"}"#];
        let big = json!({ "type": "user", "message": { "content": [{ "type": "image", "source": { "data": "Q".repeat(3 << 20) } }, { "type": "text", "text": "따옴표 \" 와 \\ 도" }] }, "timestamp": "t" }).to_string();
        // 900KB 글 값이 20개: 비워도 16MB 를 넘는 줄은 건너뛴다
        let huge = json!({ "parts": (0..20).map(|_| "W".repeat(900_000)).collect::<Vec<_>>() }).to_string();
        let text = format!("{}\n{}\r\n{big}\n{huge}\n{{\"after\":true}}\n{{\"half\":", small[0], small[1]);
        std::fs::write(&p, &text).unwrap();
        let mut got: Vec<String> = Vec::new();
        let end = read_lines(&p, 0, false, |l| {
            got.push(l.to_string());
            true
        });
        assert_eq!(end as usize, text.rfind('\n').unwrap() + 1, "다 쓴 줄 끝까지");
        assert_eq!(got.len(), 4, "16MB 넘는 줄은 건너뛰고, 다 쓰지 않은 줄은 다음에");
        assert_eq!(got[0], small[0], "작은 줄은 그대로");
        assert_eq!(got[1], small[1], "줄 끝의 \\r 은 뺀다");
        let v: Value = serde_json::from_str(&got[2]).unwrap();
        assert_eq!(v["message"]["content"][0]["source"]["data"], "", "1MB 넘는 글 값은 비운다");
        assert_eq!(v["message"]["content"][1]["text"], "따옴표 \" 와 \\ 도");
        assert_eq!(v["timestamp"], "t");
        assert_eq!(got[3], r#"{"after":true}"#);
        // 이어 읽기와 다 쓴 파일로 읽기
        let mut rest = Vec::new();
        assert_eq!(read_lines(&p, end, false, |l| { rest.push(l.to_string()); true }), end);
        assert!(rest.is_empty());
        assert_eq!(read_lines(&p, end, true, |l| { rest.push(l.to_string()); true }) as usize, text.len());
        assert_eq!(rest, [r#"{"half":"#]);
        // 큰 글 값 비우기는 조각을 어떻게 나눠 받아도 같다 (이스케이프·따옴표가 조각 경계에 걸려도)
        let line = big.as_bytes();
        let whole = {
            let mut b = BigStrings::default();
            b.feed(line);
            b.out
        };
        for size in [1usize, 3, 7777, 300_001] {
            let mut b = BigStrings::default();
            for c in line.chunks(size) {
                b.feed(c);
            }
            assert_eq!(b.out, whole, "조각 {size}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn title_files_and_overview_read_big_transcripts_incrementally() {
        let dir = std::env::temp_dir().join(format!("fleet-bigtx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sid = "abcdef01-2222-3333-4444-555555555555";
        let p = dir.join(format!("{sid}.jsonl"));
        let mut text = String::new();
        text += &rec(json!({ "type": "user", "timestamp": "2026-12-01T01:00:00Z", "message": { "content": "그림 그려 줘" } }));
        text += &rec(json!({ "type": "user", "timestamp": "2026-12-01T01:01:00Z", "message": { "content": [{ "type": "image", "source": { "data": "A".repeat(3 << 20) } }] } }));
        text += &rec(json!({ "type": "assistant", "timestamp": "2026-12-01T01:02:00Z", "message": { "content": [{ "type": "tool_use", "id": "w1", "name": "Write", "input": { "file_path": "/x/big.txt", "content": "B".repeat(3 << 20) } }] } }));
        text += &rec(json!({ "type": "user", "timestamp": "2026-12-01T01:03:00Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": "w1", "content": "File created successfully at: /x/big.txt" }] } }));
        text += &rec(json!({ "type": "ai-title", "aiTitle": "그림 그리기" }));
        std::fs::write(&p, &text).unwrap();
        let live = Live::new();
        live.paths.lock().unwrap().insert(sid.to_string(), p.clone());
        assert_eq!(live.title_of(sid), "그림 그리기");
        let files = live.files_of(sid);
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].path.as_str(), files[0].kind, files[0].at.as_str()), ("/x/big.txt", "new", "2026-12-01T01:02:00Z"));
        let o = live.overview_of(&p);
        assert_eq!(o["prompts"].as_array().unwrap().len(), 1);
        assert_eq!((o["first"].as_str(), o["last"].as_str()), (Some("2026-12-01T01:00:00Z"), Some("2026-12-01T01:03:00Z")));
        assert_eq!(overview(&p), o, "한 번 읽기와 이어 읽기가 같다");
        // 늘어난 만큼만 이어 읽는다
        let mut more = String::new();
        more += &rec(json!({ "type": "custom-title", "customTitle": "내 제목" }));
        more += &rec(json!({ "type": "user", "timestamp": "2026-12-01T02:00:00Z", "message": { "content": "하나 더" } }));
        std::fs::OpenOptions::new().append(true).open(&p).and_then(|mut f| f.write_all(more.as_bytes())).unwrap();
        assert_eq!(live.title_of(sid), "내 제목");
        let o = live.overview_of(&p);
        assert_eq!((o["title"].as_str(), o["prompts"].as_array().unwrap().len(), o["last"].as_str()), (Some("내 제목"), 2, Some("2026-12-01T02:00:00Z")));
        assert_eq!(live.window_of(sid).map(|(a, b)| b - a), Some(3600));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_files_a_session_wrote_or_edited() {
        let dir = std::env::temp_dir().join(format!("fleet-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let use_ = |id: &str, name: &str, path: &str, at: &str| {
            format!(r#"{{"type":"assistant","timestamp":"{at}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{{"file_path":"{path}"}}}}]}}}}"#)
        };
        let res = |id: &str, text: &str, err: bool| {
            format!(r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","is_error":{err},"content":"{text}"}}]}}}}"#)
        };
        let lines = [
            use_("a", "Write", "/w/new.md", "2026-12-04T01:00:00Z"),
            res("a", "File created successfully at: /w/new.md", false),
            use_("b", "Edit", "/w/old.rs", "2026-12-04T01:01:00Z"),
            res("b", "The file /w/old.rs has been updated.", false),
            use_("c", "Edit", "/w/bad.rs", "2026-12-04T01:02:00Z"),
            res("c", "String not found", true),
            use_("d", "Read", "/w/read.rs", "2026-12-04T01:03:00Z"),
            res("d", "...", false),
            use_("e", "Write", "/w/over.txt", "2026-12-04T01:04:00Z"),
            res("e", "The file /w/over.txt has been updated.", false),
            use_("f", "Edit", "/w/new.md", "2026-12-04T01:05:00Z"),
            res("f", "The file /w/new.md has been updated.", false),
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let mut scan = FileScan::default();
        scan.read(&p);
        let got: Vec<(&str, &str, &str)> = scan.touches.iter().map(|t| (t.path.as_str(), t.kind, t.at.as_str())).collect();
        assert_eq!(
            got,
            vec![("/w/new.md", "new", "2026-12-04T01:05:00Z"), ("/w/old.rs", "edit", "2026-12-04T01:01:00Z"), ("/w/over.txt", "edit", "2026-12-04T01:04:00Z")],
            "실패한 고치기·읽기는 빼고, 덮어쓴 것은 고침, 만든 뒤 고친 것은 만듦"
        );
        // 늘어난 줄만 이어 읽는다 (아직 결과가 안 온 것은 결과가 오면)
        let more = [use_("g", "Write", "/w/later.md", "2026-12-04T02:00:00Z")];
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all((more.join("\n") + "\n").as_bytes()).unwrap();
        scan.read(&p);
        assert_eq!(scan.touches.len(), 3);
        f.write_all((res("g", "File created successfully at: /w/later.md", false) + "\n").as_bytes()).unwrap();
        scan.read(&p);
        assert_eq!(scan.touches.last().map(|t| (t.path.as_str(), t.kind)), Some(("/w/later.md", "new")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renames_a_closed_session() {
        let live = Live::new();
        let sid = "11111111-2222-3333-4444-777777777777";
        let dir = std::env::temp_dir().join(format!("fleet-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{sid}.jsonl"));
        // 마지막 줄이 줄바꿈 없이 끝난 기록
        std::fs::write(&p, r#"{"type":"ai-title","aiTitle":"처음 제목"}"#).unwrap();
        live.paths.lock().unwrap().insert(sid.into(), p.clone());
        // /rename 과 같은 줄을 덧붙이고, 이 앱도 그 이름을 읽는다
        assert_eq!(live.rename(sid, "  새\n 이름 ").unwrap(), "새 이름");
        assert_eq!(live.title_of(sid), "새 이름");
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.lines().count(), 2);
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(last, json!({ "type": "custom-title", "customTitle": "새 이름", "sessionId": sid }));
        assert!(text.lines().last().unwrap().starts_with(r#"{"type":"custom-title","customTitle":"새 이름""#));
        assert!(text.ends_with('\n'));
        assert!(live.rename(sid, "   ").is_err());
        assert!(live.rename("not-a-sid", "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_and_context() {
        assert_eq!(group("busy"), "work");
        assert_eq!(group("needs_input"), "wait");
        assert_eq!(group("idle"), "idle");
        assert_eq!(group(""), "idle");
        assert!(old_four("claude-sonnet-4-5"));
        assert!(!old_four("claude-sonnet-4-50"));
        assert!(!old_four("claude-opus-5-5"));
        assert!(!old_four("claude-opus-4-6"));
    }

    #[test]
    fn reads_overview_and_prompts() {
        let dir = std::env::temp_dir().join(format!("fleet-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        std::fs::write(
            &p,
            [
                r#"{"type":"user","timestamp":"2026-12-01T01:00:00Z","message":{"content":"옥상고 고쳐 줘"}}"#,
                r#"{"type":"ai-title","aiTitle":"옥상고 수정"}"#,
                r#"{"type":"user","isMeta":true,"timestamp":"2026-12-01T01:01:00Z","message":{"content":"메타"}}"#,
                r#"{"type":"user","timestamp":"2026-12-01T01:02:00Z","message":{"content":[{"type":"text","text":"<command>x</command>"}]}}"#,
                r#"{"type":"custom-title","customTitle":"내 제목"}"#,
                r#"{"type":"assistant","timestamp":"2026-12-01T01:03:00Z","message":{"model":"claude-opus-5-5"}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let o = overview(&p);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(o["title"], "내 제목");
        assert_eq!(o["prompts"].as_array().unwrap().len(), 1);
        assert_eq!(o["first"], "2026-12-01T01:00:00Z");
        assert_eq!(o["last"], "2026-12-01T01:03:00Z");
    }
}
