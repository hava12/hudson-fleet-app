//! 작업 기록과 PARA (기존 hudson-fleet 에서 옮김).
//!
//! - 세션마다 뜨는 기록 도구(MCP)가 `agent_task` 로 작업을 적고, 앱 화면은 같은 표를 읽고 고친다.
//! - 규칙·오류 문구·길이 제한은 기존 hudson-fleet(0.5.73)과 같다. 길이는 바이트가 아니라 글자 수로 센다.
//! - 기존과 다르게 고친 것: 지운 번호를 다시 쓰지 않음(AUTOINCREMENT), 프로젝트를 만들면 그 번호를 돌려줌,
//!   보관할 때 남은 일(todo·stopped)을 모두 반려로 정리함 (기존은 todo 만 정리해 끝난 프로젝트의 중단 줄이 Tasks 판에 계속 남았다).

use crate::{db::Db, job::expand};
use rusqlite::{Connection, OptionalExtension, params, types::ValueRef};
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// 작업 기록·PARA 표. 기존 hudson-fleet 의 표와 칸 이름이 같아 그대로 옮겨 올 수 있다.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (sid TEXT PRIMARY KEY, name TEXT, title TEXT, cwd TEXT, kind TEXT, app TEXT,
  status TEXT, status_since TEXT, started_at TEXT, last_seen TEXT, ended_at TEXT, end_reason TEXT, tokens INT,
  tasks_mtime REAL, my_title TEXT, deleted_at TEXT);
CREATE TABLE IF NOT EXISTS session_tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, sid TEXT, sort REAL, status TEXT,
  text TEXT, source TEXT, created_at TEXT, updated_at TEXT, tag TEXT, details TEXT, note TEXT, flow TEXT, project_id INT,
  brief TEXT);
CREATE INDEX IF NOT EXISTS session_tasks_sid ON session_tasks (sid, sort, id);
CREATE INDEX IF NOT EXISTS session_tasks_project ON session_tasks (project_id, status);
CREATE TABLE IF NOT EXISTS areas (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE, keep TEXT, created_at TEXT, archived_at TEXT);
CREATE TABLE IF NOT EXISTS projects (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT, area_id INT, done_when TEXT, status TEXT,
  start TEXT, end TEXT, hidden_at TEXT, folder TEXT);
CREATE TABLE IF NOT EXISTS resources (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT, summary TEXT, body TEXT,
  project_id INT, area_id INT, sid TEXT, created_at TEXT);
CREATE TABLE IF NOT EXISTS pushes (id TEXT PRIMARY KEY, ts TEXT, sid TEXT, cwd TEXT, remote TEXT, ref TEXT, old TEXT, new TEXT, commits TEXT,
  repo TEXT);
CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT);
CREATE TABLE IF NOT EXISTS task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id INT, sid TEXT, status TEXT, note TEXT, at TEXT);
CREATE INDEX IF NOT EXISTS task_events_task ON task_events (task_id);
CREATE TABLE IF NOT EXISTS session_links (from_sid TEXT, to_sid TEXT, kind TEXT, at TEXT, PRIMARY KEY (from_sid, to_sid, kind));
";

/// 일의 종류 (tag)
pub const TAGS: [&str; 9] = ["개발", "디자인", "기획", "테스트", "문서", "디버그", "데이터", "운영", "기타"];
/// todo 남은 일 · done 완료 · stopped 중단 · rejected 반려
pub const STATUSES: [&str; 4] = ["todo", "done", "stopped", "rejected"];
/// pending 시작 전 · active 진행 중 · done 끝남(보관)
pub const PROJECT_STATUSES: [&str; 3] = ["pending", "active", "done"];

/// 숨긴 프로젝트의 작업을 사람이 보는 곳에서 뺀다 (기록 도구 쪽은 빼지 않는다)
const SHOWN: &str = "(project_id IS NULL OR project_id NOT IN (SELECT id FROM projects WHERE hidden_at IS NOT NULL))";

const OPEN_HINT: &str = "이 프로젝트의 남은 일이다(규칙 10). 이번 일과 같은 일이면 이 일을 끝낼 때 같이 done 으로, 이미 끝났으면 done, 방향이 바뀌었으면 rejected 로 근거를 note 에 적어 닫는다. 날짜를 기다리는 판단은 todo 로 둔다";

/// task_start·task_update 답의 open(프로젝트의 남은 일)에 붙이는 줄 수 (최근 것부터). 나머지는 수만 알린다
const OPEN_MAX: usize = 20;
/// 프로젝트 없이 task_start 했을 때 답에 붙이는 프로젝트 수 (id·이름만)
const PROJECTS_MAX: usize = 30;
/// task_list 기본: 끝낸 일(done·rejected)은 최근 이만큼만
const LIST_DONE: i64 = 15;
/// task_list 기본: 남은 일(todo·stopped)도 많아야 이만큼 (최근 것부터)
const LIST_OPEN: i64 = 100;

const BAD_OP: &str = "op 확인 (start·update·list·projects·project_save·project_archive·resource_save·resource_search·project_history·project_folder)";

// ── 시각 ──

/// UTC, 초 단위, +00:00 (기존과 같은 모양: 2026-12-03T05:12:34+00:00)
pub fn now_iso() -> String {
    iso_utc(crate::now())
}

pub fn iso_utc(secs: i64) -> String {
    let (y, m, d) = civil(secs.div_euclid(86400));
    let r = secs.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00", r / 3600, r % 3600 / 60, r % 60)
}

/// ISO 시각(2026-12-04T05:12:34.123Z · +00:00 · +09:00) → 유닉스 초
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    // 날짜 → 유닉스 날 수 (civil 의 거꾸로)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    // 시간대: 끝의 +hh:mm / -hh:mm (Z 나 없으면 UTC)
    let rest = &s[19..];
    let off = rest.rfind(['+', '-']).and_then(|i| {
        let t = &rest[i + 1..];
        let h: i64 = t.get(0..2)?.parse().ok()?;
        let mi: i64 = t.get(3..5).and_then(|x| x.parse().ok()).unwrap_or(0);
        Some(if rest.as_bytes()[i] == b'-' { -(h * 3600 + mi * 60) } else { h * 3600 + mi * 60 })
    });
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - off.unwrap_or(0))
}

/// 유닉스 날 수 → (년, 월, 일)
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// 이 컴퓨터 시간대의 오늘 (프로젝트 시작일·끝난 날)
pub fn local_today() -> String {
    #[cfg(unix)]
    {
        let t = crate::now() as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&t, &mut tm) };
        format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
    }
    #[cfg(not(unix))]
    {
        now_iso()[..10].to_string()
    }
}

// ── 값 다루기 (기존 Python 의 동작에 맞춤) ──

/// 글자 수로 자른다
pub fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Python 의 참·거짓
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// 정수 (숫자나 숫자 글자)
fn as_int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|x| x.fract() == 0.0).map(|x| x as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// 정수만 (Python isinstance(x, int))
fn strict_int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// 글자로 (Python str())
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// 문장에 넣을 값 (숫자는 그대로, 글자는 따옴표 없이)
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn str_of(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// Python json.dumps 모양(", " 와 ": ")으로 적는다. 기록 도구의 응답 글이 기존과 같도록.
pub fn py_json(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(py_json).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter().map(|(k, v)| format!("{}: {}", Value::String(k.clone()), py_json(v))).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_string(),
    }
}

pub fn valid_sid(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase() || c == '-')
}

/// 태그: 한글만 남겨 TAGS 에 있으면 그대로, 아니면 기타
pub fn norm_tag(v: Option<&Value>) -> String {
    let raw = v.map(text_of).unwrap_or_default();
    let t: String = raw.chars().filter(|c| ('가'..='힣').contains(c)).collect();
    if TAGS.contains(&t.as_str()) { t } else { "기타".into() }
}

/// 설명 줄: null 이면 그대로 둠(None), 한 줄씩 다듬어 120자, 빈 줄 빼고 3줄까지, JSON 글로
pub fn norm_details(v: Option<&Value>) -> Option<String> {
    let v = v.filter(|v| !v.is_null())?;
    let items: Vec<Value> = match v {
        Value::Array(a) => a.clone(),
        other => vec![other.clone()],
    };
    let lines: Vec<String> =
        items.iter().map(|x| cut(text_of(x).trim(), 120)).filter(|s| !s.is_empty()).take(3).collect();
    Some(serde_json::to_string(&lines).unwrap_or_else(|_| "[]".into()))
}

/// 흐름도: {trigger, steps: [{title, detail, branch?}], outputs, inputs?, rules?, summary?}. 단계가 없으면 오류.
/// 남은 일 형식(brief)의 다섯 제목. 이 이름·순서로 `## 제목` 을 쓰고 그 아래에 적는다
pub const BRIEF_HEADINGS: [&str; 5] = ["왜", "할 일", "완료 조건", "지금 상태", "참고"];

/// 남은 일 형식(마크다운). 적지 않았으면(null) None = 그대로 둠, 빈 글이면 Some("") = 지움
pub fn norm_brief(v: Option<&Value>) -> Option<String> {
    let text = match v? {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        _ => return None,
    };
    Some(cut(text.replace('\r', "").trim(), 8000))
}

pub fn norm_flow(v: &Value) -> Result<Value, ()> {
    let empty = Map::new();
    let o = v.as_object().unwrap_or(&empty);
    let s = |k: &str, n: usize| cut(o.get(k).map(text_of).unwrap_or_default().trim(), n);
    let list = |k: &str, max: usize| -> Vec<String> {
        o.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|x| cut(text_of(x).trim(), 120)).filter(|x| !x.is_empty()).take(max).collect())
            .unwrap_or_default()
    };
    let steps: Vec<Value> = o
        .get("steps")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_object)
                .take(10)
                .map(|st| {
                    let f = |k: &str, n: usize| {
                        cut(st.get(k).filter(|x| !x.is_null()).map(text_of).unwrap_or_default().trim(), n)
                    };
                    json!({ "title": f("title", 40), "detail": f("detail", 160), "branch": f("branch", 160) })
                })
                .collect()
        })
        .unwrap_or_default();
    if steps.is_empty() {
        return Err(());
    }
    Ok(json!({
        "summary": s("summary", 200),
        "trigger": s("trigger", 160),
        "inputs": list("inputs", 6),
        "steps": steps,
        "outputs": list("outputs", 6),
        "rules": list("rules", 3),
    }))
}

/// 질의 결과를 칸 이름 그대로 JSON 으로
pub(crate) fn rows_json(c: &Connection, sql: &str, p: impl rusqlite::Params) -> Vec<Value> {
    let mut st = match c.prepare(sql) {
        Ok(st) => st,
        Err(e) => {
            // 잘못된 질의를 조용히 빈 목록으로 넘기지 않도록 남긴다
            eprintln!("SQL 오류: {e}\n{sql}");
            debug_assert!(false, "SQL 오류: {e}");
            return Vec::new();
        }
    };
    let names: Vec<String> = st.column_names().into_iter().map(String::from).collect();
    let rows = st.query_map(p, |r| {
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                ValueRef::Integer(x) => json!(x),
                ValueRef::Real(x) => json!(x),
                ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
            };
            m.insert(n.clone(), v);
        }
        Ok(Value::Object(m))
    });
    let out: Vec<Value> = match rows {
        Ok(it) => it.flatten().collect(),
        Err(_) => Vec::new(),
    };
    out
}

/// JSON 글로 든 칸(details, flow)을 풀어 둔다
fn decode(v: &mut Value, keys: &[&str]) {
    if let Value::Object(m) = v {
        for k in keys {
            if let Some(Value::String(s)) = m.get(*k) {
                let parsed = serde_json::from_str(s).unwrap_or(Value::Null);
                m.insert((*k).to_string(), parsed);
            }
        }
    }
}

fn e2s(e: rusqlite::Error) -> String {
    e.to_string()
}

/// 코드 폴더: 비우면 None, 절대 경로여야 하고, 없으면 바로 위 폴더가 있을 때만 만든다.
fn new_folder(raw: Option<&Value>) -> Result<Option<String>, String> {
    let s = str_of(raw);
    if s.is_empty() {
        return Ok(None);
    }
    let p = expand(&s);
    if !p.is_absolute() {
        return Err(format!("코드 폴더는 절대 경로로 적으세요 (예: ~/Project/새이름): {}", p.display()));
    }
    if !p.is_dir() {
        let trimmed = PathBuf::from(p.to_string_lossy().trim_end_matches('/'));
        let parent = trimmed.parent().map(PathBuf::from).unwrap_or_default();
        if !parent.is_dir() {
            return Err(format!("상위 폴더가 없습니다: {}", parent.display()));
        }
        std::fs::create_dir(&trimmed).map_err(|e| format!("폴더를 만들지 못했습니다: {e}"))?;
    }
    Ok(Some(std::fs::canonicalize(&p).unwrap_or(p).to_string_lossy().into_owned()))
}

/// 기획명세서 파일 위치: 설정 폴더/<프로젝트 이름>-기획명세서.html
pub fn spec_file(id: i64, name: &str) -> String {
    let dir = std::env::var("HUDSON_FLEET_SPEC_DIR").unwrap_or_else(|_| "~/hudson-fleet-specs".into());
    let clean: String = name.chars().map(|c| if matches!(c, '/' | ':' | '\\') { '-' } else { c }).collect();
    let clean = clean.trim_matches(|c| c == '.' || c == ' ');
    let clean = if clean.is_empty() { format!("프로젝트{id}") } else { clean.to_string() };
    expand(&dir).join(format!("{clean}-기획명세서.html")).to_string_lossy().into_owned()
}

impl Db {
    // ── 기록 도구(MCP)의 요청 ──

    /// 기록 도구의 요청 하나 `{op, sid, …}`. 결과 JSON, 또는 오류 문장.
    pub fn agent_task(&self, b: &Value) -> Result<Value, String> {
        let sid = b.get("sid").and_then(Value::as_str).unwrap_or("");
        if !valid_sid(sid) {
            return Err("세션 ID 확인".into());
        }
        let pj_raw = b.get("project");
        let pj = if truthy(pj_raw) {
            let id = as_int(pj_raw).filter(|id| self.has_project(*id));
            match id {
                Some(id) => Some(id),
                None => return Err(format!("없는 프로젝트 id 입니다: {}. project_list 로 확인하세요", shown(pj_raw.unwrap()))),
            }
        } else {
            None
        };
        let op = b.get("op").and_then(Value::as_str).unwrap_or("");
        match op {
            "start" => {
                let text = b.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).ok_or(BAD_OP)?;
                let tid = self.add_task(sid, &cut(text, 160), "agent", b.get("tag"), b.get("details"), pj)?;
                if let Some(brief) = norm_brief(b.get("brief")) {
                    self.set_task(tid, "agent", None, None, None, None, None, None, None, Some(&brief), false);
                }
                let mut out = Map::new();
                out.insert("id".into(), json!(tid));
                if pj.is_none() {
                    // id·이름만, 최근 것부터 PROJECTS_MAX 개 (완료 조건·영역은 project_list 로)
                    let mut projects =
                        rows_json(&self.conn(), "SELECT id, name FROM projects WHERE status != 'done' ORDER BY start DESC, id DESC", []);
                    if !projects.is_empty() {
                        let more = projects.len().saturating_sub(PROJECTS_MAX);
                        projects.truncate(PROJECTS_MAX);
                        out.insert("projects".into(), Value::Array(projects));
                        if more > 0 {
                            out.insert("projects_more".into(), json!(more));
                        }
                        out.insert(
                            "hint".into(),
                            json!(format!(
                                "이 일이 이 중 한 프로젝트의 일이면 task_update(id={tid}, status=\"todo\", project=번호) 로 적으세요. 없으면 그대로 둡니다"
                            )),
                        );
                        return Ok(Value::Object(out));
                    }
                }
                out.extend(self.open_hint(pj, tid));
                Ok(Value::Object(out))
            }
            "update" => {
                let flow = if truthy(b.get("flow")) {
                    Some(norm_flow(&b["flow"]).map_err(|_| {
                        "flow 에 steps(단계)가 없습니다. flow 는 {trigger, steps: [{title, detail, branch?}], outputs} 모양입니다".to_string()
                    })?)
                } else {
                    None
                };
                let id = as_int(b.get("id")).unwrap_or(-1);
                let status = b.get("status").and_then(Value::as_str);
                let note = b.get("note").and_then(Value::as_str);
                // project: 0 은 빼기, 적으면 바로잡기
                let project = if truthy(pj_raw) { pj } else { as_int(pj_raw).filter(|x| *x == 0) };
                let brief = norm_brief(b.get("brief"));
                let ok = self.set_task(id, "agent", status, None, None, b.get("details"), note, project, flow.as_ref(), brief.as_deref(), false);
                if !ok {
                    return Err("없는 작업 id 이거나 분류가 잘못됐습니다".into());
                }
                // 누가 분류를 바꿨나 (다른 세션의 남은 일을 닫으면 프로젝트 흐름에 "넘겨받음" 화살표가 된다)
                if let Some(st) = status {
                    let _ = self.conn().execute(
                        "INSERT INTO task_events (task_id, sid, status, note, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![id, sid, st, note.map(|n| cut(n.trim(), 200)), now_iso()],
                    );
                }
                let mut out = Map::new();
                out.insert("ok".into(), json!(true));
                // 멈추는데 남은 일 형식이 비어 있으면 채우라고 알린다 (규칙 11)
                if status == Some("stopped") && brief.as_deref().is_none_or(str::is_empty) {
                    let has: Option<String> = self
                        .conn()
                        .query_row("SELECT brief FROM session_tasks WHERE id = ?1", params![id], |r| r.get(0))
                        .optional()
                        .ok()
                        .flatten()
                        .flatten();
                    if has.is_none_or(|b| b.trim().is_empty()) {
                        out.insert("hint".into(), json!(format!(
                            "멈춘 일은 다른 세션이 이어받을 수 있게 남은 일 형식으로 적어 두세요 (규칙 11): task_update(id={id}, status=\"stopped\", brief=\"## 왜\\n...\\n## 할 일\\n...\\n## 완료 조건\\n- [ ] ...\\n## 지금 상태\\n...\\n## 참고\\n...\")"
                        )));
                    }
                }
                if pj.is_some() {
                    out.extend(self.open_hint(pj, id));
                }
                Ok(Value::Object(out))
            }
            "list" => self.agent_list(sid, b),
            "projects" => Ok(self.agent_view()),
            "project_archive" => {
                let id = as_int(b.get("id")).unwrap_or(-1);
                self.archive_project(id, b.get("id").unwrap_or(&Value::Null)).map(|_| json!({ "ok": true }))
            }
            "resource_save" => self.save_resource(b, sid, pj).map(|id| json!({ "id": id })),
            "resource_search" => Ok(json!({ "resources": self.search_resources(b.get("query").and_then(Value::as_str).unwrap_or("")) })),
            "project_history" => {
                let missing = || format!("없는 프로젝트 id 입니다: {}. project_list 로 확인하세요", shown(b.get("id").unwrap_or(&Value::Null)));
                let id = strict_int(b.get("id")).ok_or_else(missing)?;
                self.project_history(id).ok_or_else(missing)
            }
            "project_save" => self.agent_project(b).map(|id| json!({ "id": id })),
            "project_folder" => {
                let id = strict_int(b.get("id")).ok_or("프로젝트 id 확인")?;
                self.set_folder(id, b.get("folder")).map(|_| json!({ "ok": true }))
            }
            _ => Err(BAD_OP.into()),
        }
    }

    /// 이 글로 시작하는 작업 (가져온 이슈를 다시 가져오지 않게)
    pub fn task_with_prefix(&self, prefix: &str) -> Option<i64> {
        let like = format!("{}%", prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        self.conn()
            .query_row("SELECT id FROM session_tasks WHERE text LIKE ?1 ESCAPE '\\' ORDER BY id DESC LIMIT 1", params![like], |r| r.get(0))
            .ok()
    }

    /// 끝나지 않은 프로젝트의 코드 폴더 (id, 이름, 폴더). 보관한(끝남) 프로젝트는 status 'done' 이다
    pub fn project_folders(&self) -> Vec<(i64, String, String)> {
        self.folders_where("status IS NOT 'done'")
    }

    /// 보관한 것까지 모든 프로젝트의 코드 폴더 (같은 저장소를 쓰는 프로젝트를 가릴 때: 보관한 프로젝트가 올린 push 도 그 프로젝트 것으로 남게)
    pub fn all_project_folders(&self) -> Vec<(i64, String, String)> {
        self.folders_where("1")
    }

    fn folders_where(&self, cond: &str) -> Vec<(i64, String, String)> {
        let rows: Vec<(i64, String, Option<String>)> = {
            let c = self.conn();
            let Ok(mut q) = c.prepare(&format!("SELECT id, name, folder FROM projects WHERE {cond} ORDER BY id")) else { return Vec::new() };
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|it| it.flatten().collect()).unwrap_or_default()
        };
        rows.into_iter().filter_map(|(id, name, f)| self.code_folder(id, f.as_deref()).map(|folder| (id, name, folder))).collect()
    }

    /// 작업 한 줄을 만든다 (분류는 남은 일).
    #[allow(clippy::too_many_arguments)]
    pub fn add_task(&self, sid: &str, text: &str, source: &str, tag: Option<&Value>, details: Option<&Value>, project: Option<i64>) -> Result<i64, String> {
        let c = self.conn();
        let _ = c.execute("INSERT INTO sessions (sid) VALUES (?1) ON CONFLICT(sid) DO NOTHING", params![sid]);
        let sort: f64 = c
            .query_row("SELECT coalesce(max(sort), 0) + 1 FROM session_tasks WHERE sid = ?1", params![sid], |r| r.get(0))
            .unwrap_or(1.0);
        let t = now_iso();
        // 넣지 못했으면(기록 DB 가 바쁨·디스크 가득) 오류로: last_insert_rowid 는 예전에 넣은 다른 줄의 id 라 엉뚱한 작업을 고치게 된다
        c.execute(
            "INSERT INTO session_tasks (sid, sort, status, text, source, created_at, updated_at, tag, details, project_id)
             VALUES (?1, ?2, 'todo', ?3, ?4, ?5, ?5, ?6, ?7, ?8)",
            params![sid, sort, text, source, t, norm_tag(tag), norm_details(details), project],
        )
        .map_err(|e| format!("작업을 기록하지 못했습니다: {e}"))?;
        Ok(c.last_insert_rowid())
    }

    /// 작업을 고친다. 적지 않은 칸(None)은 그대로 둔다. project: Some(0) 이면 프로젝트를 뺀다.
    #[allow(clippy::too_many_arguments)]
    pub fn set_task(
        &self,
        id: i64,
        by: &str,
        status: Option<&str>,
        sort: Option<f64>,
        tag: Option<&str>,
        details: Option<&Value>,
        note: Option<&str>,
        project: Option<i64>,
        flow: Option<&Value>,
        brief: Option<&str>,
        delete: bool,
    ) -> bool {
        if status.is_some_and(|s| !STATUSES.contains(&s)) || tag.is_some_and(|t| !TAGS.contains(&t)) {
            return false;
        }
        let c = self.conn();
        if delete {
            return c.execute("DELETE FROM session_tasks WHERE id = ?1", params![id]).unwrap_or(0) == 1;
        }
        let note = note.map(str::trim).filter(|n| !n.is_empty()).map(|n| cut(n, 200));
        let flow = flow.map(Value::to_string);
        c.execute(
            "UPDATE session_tasks SET status = coalesce(?1, status), sort = coalesce(?2, sort), tag = coalesce(?3, tag),
               details = coalesce(?4, details), note = coalesce(?5, note), flow = coalesce(?6, flow), updated_at = ?7,
               project_id = CASE WHEN ?8 IS NULL THEN project_id ELSE nullif(?8, 0) END,
               source = CASE WHEN ?9 = 'human' AND source = 'haiku' THEN 'human' ELSE source END,
               brief = CASE WHEN ?11 IS NULL THEN brief ELSE nullif(?11, '') END
             WHERE id = ?10",
            params![status, sort, tag, norm_details(details), note, flow, now_iso(), project, by, id, brief],
        )
        .unwrap_or(0)
            == 1
    }

    pub fn has_project(&self, id: i64) -> bool {
        self.conn().query_row("SELECT 1 FROM projects WHERE id = ?1", params![id], |_| Ok(())).optional().ok().flatten().is_some()
    }

    /// 끝나지 않은 프로젝트와 보관하지 않은 영역 (숨긴 프로젝트도 넣는다)
    pub fn agent_view(&self) -> Value {
        let c = self.conn();
        json!({
            "projects": rows_json(&c, "SELECT p.id, p.name, p.done_when, p.status, a.name AS area FROM projects p
                                       LEFT JOIN areas a ON a.id = p.area_id WHERE p.status != 'done' ORDER BY p.start DESC, p.id DESC", []),
            "areas": rows_json(&c, "SELECT id, name, keep FROM areas WHERE archived_at IS NULL ORDER BY name", []),
        })
    }

    /// 프로젝트의 남은 일(todo·stopped), 이번 일은 빼고, 모든 세션에서
    pub fn open_tasks(&self, project: i64, skip: i64) -> Vec<Value> {
        rows_json(
            &self.conn(),
            "SELECT id, date(created_at, 'localtime') AS date, status, text FROM session_tasks
             WHERE project_id = ?1 AND status IN ('todo', 'stopped') AND id != ?2 ORDER BY created_at, id",
            params![project, skip],
        )
    }

    /// 답에 붙이는 프로젝트의 남은 일: 최근 것부터 OPEN_MAX 개, 나머지는 수(open_more)만
    fn open_hint(&self, project: Option<i64>, tid: i64) -> Map<String, Value> {
        let mut m = Map::new();
        if let Some(p) = project {
            let mut rows = self.open_tasks(p, tid);
            if !rows.is_empty() {
                rows.reverse();
                let more = rows.len().saturating_sub(OPEN_MAX);
                rows.truncate(OPEN_MAX);
                m.insert("open".into(), Value::Array(rows));
                if more > 0 {
                    m.insert("open_more".into(), json!(more));
                    m.insert("open_hint".into(), json!(format!("{OPEN_HINT}. 더 오래된 남은 일 {more}개는 project_history 로 본다")));
                } else {
                    m.insert("open_hint".into(), json!(OPEN_HINT));
                }
            }
        }
        m
    }

    /// 기록 도구 task_list. id 를 주면 그 작업 하나를 모두(설명·흐름도는 JSON 으로 풀어서, 다른 세션 것도) → {task}.
    /// 아니면 이 세션의 줄을 가볍게(id·상태·종류·내용·프로젝트·고친 때·비고) 최근 것부터 → {tasks, more?, hint?}:
    /// 남은 일(todo·stopped)은 다, 끝낸 일(done·rejected)은 최근에 고친 LIST_DONE 개. all 이면 모든 줄
    fn agent_list(&self, sid: &str, b: &Value) -> Result<Value, String> {
        if let Some(raw) = b.get("id").filter(|v| !v.is_null()) {
            let missing = || format!("없는 작업 id 입니다: {}", shown(raw));
            let id = as_int(Some(raw)).ok_or_else(missing)?;
            let mut t = rows_json(
                &self.conn(),
                "SELECT t.id, t.sid, t.status, t.tag, t.text, t.project_id AS project, p.name AS project_name, t.note, t.details, t.flow,
                        t.brief, t.created_at, t.updated_at
                 FROM session_tasks t LEFT JOIN projects p ON p.id = t.project_id WHERE t.id = ?1",
                params![id],
            )
            .pop()
            .ok_or_else(missing)?;
            decode(&mut t, &["details", "flow"]);
            if let Some(o) = t.as_object_mut() {
                // 이 세션 것이면 세션 id 는 뺀다 (다른 세션 것이면 어느 세션인지 남긴다)
                if o.get("sid").and_then(Value::as_str) == Some(sid) {
                    o.remove("sid");
                }
                o.retain(|_, v| !v.is_null());
            }
            return Ok(json!({ "task": t }));
        }
        let cols = "id, status, tag, text, project_id AS project, strftime('%m-%d %H:%M', updated_at, 'localtime') AS updated, note,
                    (brief IS NOT NULL AND brief != '') AS brief";
        let c = self.conn();
        let mut rows = if truthy(b.get("all")) {
            rows_json(&c, &format!("SELECT {cols} FROM session_tasks WHERE sid = ?1 ORDER BY id DESC"), params![sid])
        } else {
            let mut r = rows_json(
                &c,
                &format!("SELECT {cols} FROM session_tasks WHERE sid = ?1 AND status IN ('todo', 'stopped') ORDER BY id DESC LIMIT ?2"),
                params![sid, LIST_OPEN],
            );
            r.extend(rows_json(
                &c,
                &format!(
                    "SELECT {cols} FROM session_tasks WHERE sid = ?1 AND status NOT IN ('todo', 'stopped')
                     ORDER BY updated_at DESC, id DESC LIMIT ?2"
                ),
                params![sid, LIST_DONE],
            ));
            r.sort_by_key(|t| std::cmp::Reverse(t["id"].as_i64()));
            r
        };
        let total: i64 = c.query_row("SELECT count(*) FROM session_tasks WHERE sid = ?1", params![sid], |r| r.get(0)).unwrap_or(0);
        drop(c);
        for t in &mut rows {
            if let Some(o) = t.as_object_mut() {
                if let Some(n) = o.get("note").and_then(Value::as_str).filter(|n| n.chars().count() > 100) {
                    let short = format!("{}…", cut(n, 100));
                    o.insert("note".into(), json!(short));
                }
                // 남은 일 형식(brief)이 있는 줄만 brief: true (내용은 id 로 읽는다)
                let has_brief = o.get("brief").and_then(Value::as_i64) == Some(1);
                o.remove("brief");
                if has_brief {
                    o.insert("brief".into(), json!(true));
                }
                o.retain(|_, v| !v.is_null());
            }
        }
        let more = total - rows.len() as i64;
        let mut out = json!({ "tasks": rows });
        if more > 0 {
            out["more"] = json!(more);
            out["hint"] = json!(format!(
                "끝낸 일(done·rejected)은 최근 {LIST_DONE}개만 보인다. 나머지 {more}개까지 보려면 task_list(all=true), 한 줄의 설명·흐름도·남은 일 형식은 task_list(id=번호)"
            ));
        }
        Ok(out)
    }

    /// 세션의 작업 전부 (숨긴 프로젝트도). details·flow 는 JSON 글 그대로.
    pub fn saved_tasks(&self, sid: &str) -> Vec<Value> {
        rows_json(
            &self.conn(),
            "SELECT id, sort, status, text, source, tag, details, note, project_id, flow, brief FROM session_tasks WHERE sid = ?1 ORDER BY sort, id",
            params![sid],
        )
    }

    /// 사람이 보는 세션 작업 목록 (숨긴 프로젝트 빼고)
    pub fn shown_tasks(&self, sid: &str) -> Vec<Value> {
        rows_json(
            &self.conn(),
            &format!(
                "SELECT id, sort, status, text, source, tag, details, note, project_id, flow, brief FROM session_tasks
                 WHERE sid = ?1 AND {SHOWN} ORDER BY sort, id"
            ),
            params![sid],
        )
    }

    /// 세션 카드의 최근 작업 (가장 나중에 시작한 것)
    pub fn last_task(&self, sid: &str) -> Option<Value> {
        rows_json(
            &self.conn(),
            &format!("SELECT text, status FROM session_tasks WHERE sid = ?1 AND {SHOWN} ORDER BY id DESC LIMIT 1"),
            params![sid],
        )
        .pop()
    }

    /// 프로젝트를 끝남(보관)으로, 남은 일(todo·stopped)은 반려로
    pub fn archive_project(&self, id: i64, raw: &Value) -> Result<(), String> {
        let c = self.conn();
        let status: Option<String> =
            c.query_row("SELECT status FROM projects WHERE id = ?1", params![id], |r| r.get(0)).optional().map_err(e2s)?;
        match status.as_deref() {
            None => Err(format!("없는 프로젝트 id 입니다: {}", shown(raw))),
            Some("done") => Err("이미 보관한 프로젝트입니다".into()),
            Some(_) => {
                c.execute("UPDATE projects SET status = 'done', end = ?1 WHERE id = ?2", params![local_today(), id]).map_err(e2s)?;
                close_todos(&c, id);
                Ok(())
            }
        }
    }

    /// 자료 한 건. 제목과 한 줄 요약(100자)은 꼭.
    pub fn save_resource(&self, b: &Value, sid: &str, project: Option<i64>) -> Result<i64, String> {
        let title = str_of(b.get("title"));
        let summary = str_of(b.get("summary"));
        let body = str_of(b.get("body"));
        if title.is_empty() || summary.is_empty() {
            return Err("제목과 한 줄 요약(summary)을 넣으세요".into());
        }
        let n = summary.chars().count();
        if n > 100 {
            return Err(format!("한 줄 요약은 100자 이내로 줄이세요 (지금 {n}자)"));
        }
        let c = self.conn();
        let area = match b.get("area").filter(|a| truthy(Some(a))) {
            Some(raw) => {
                let id = as_int(Some(raw));
                let ok = id.and_then(|id| {
                    c.query_row("SELECT id FROM areas WHERE id = ?1 AND archived_at IS NULL", params![id], |r| r.get::<_, i64>(0))
                        .optional()
                        .ok()
                        .flatten()
                });
                Some(ok.ok_or_else(|| format!("없거나 보관한 영역 id 입니다: {}", shown(raw)))?)
            }
            None => project.and_then(|p| {
                c.query_row("SELECT area_id FROM projects WHERE id = ?1", params![p], |r| r.get::<_, Option<i64>>(0)).ok().flatten()
            }),
        };
        c.execute(
            "INSERT INTO resources (title, summary, body, project_id, area_id, sid, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![cut(&title, 80), summary, cut(&body, 20000), project, area, sid, now_iso()],
        )
        .map_err(e2s)?;
        Ok(c.last_insert_rowid())
    }

    /// 자료 찾기: 낱말 5개까지, 모두 든 것, 최근 5건, 본문 1500자까지
    pub fn search_resources(&self, query: &str) -> Vec<Value> {
        let words: Vec<String> = query.split_whitespace().take(5).map(|w| format!("%{w}%")).collect();
        let mut sql = "SELECT r.id, r.title, r.summary, substr(r.body, 1, 1500) AS body, p.name AS project, a.name AS area, r.created_at
                       FROM resources r LEFT JOIN projects p ON p.id = r.project_id LEFT JOIN areas a ON a.id = r.area_id WHERE 1"
            .to_string();
        for _ in &words {
            sql.push_str(" AND (r.title || ' ' || r.summary || ' ' || coalesce(r.body, '')) LIKE ?");
        }
        sql.push_str(" ORDER BY r.id DESC LIMIT 5");
        rows_json(&self.conn(), &sql, rusqlite::params_from_iter(words.iter()))
    }

    /// 코드 폴더를 바꾼다. 비우면 작업 기록에서 고른다.
    pub fn set_folder(&self, id: i64, folder: Option<&Value>) -> Result<(), String> {
        if !self.has_project(id) {
            return Err("프로젝트를 찾지 못했습니다".into());
        }
        let folder = new_folder(folder)?;
        self.conn().execute("UPDATE projects SET folder = ?1 WHERE id = ?2", params![folder, id]).map_err(e2s)?;
        Ok(())
    }

    /// 보관하지 않은 영역이면 그 id, 아니면 None
    fn live_area(&self, v: Option<&Value>) -> Option<i64> {
        let id = as_int(v).filter(|x| *x != 0)?;
        self.conn()
            .query_row("SELECT id FROM areas WHERE id = ?1 AND archived_at IS NULL", params![id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    fn create_project(&self, name: &str, done_when: &str, area: Option<i64>, folder: Option<&Value>, status: &str) -> Result<i64, String> {
        if name.is_empty() || done_when.is_empty() {
            return Err("이름과 완료 조건을 넣으세요. 완료 조건을 한 줄로 못 적으면 프로젝트가 아니라 영역입니다".into());
        }
        let folder = new_folder(folder)?;
        let c = self.conn();
        c.execute(
            "INSERT INTO projects (name, area_id, done_when, status, start, folder) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![cut(name, 80), area, cut(done_when, 120), status, local_today(), folder],
        )
        .map_err(e2s)?;
        Ok(c.last_insert_rowid())
    }

    /// 화면의 프로젝트 만들기·고치기·숨기기·지우기 `{id?, name, done_when, area_id, status, folder?, hidden?, delete?}`
    pub fn save_project(&self, b: &Value) -> Result<(), String> {
        let keys: Vec<&str> = b.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
        let id = as_int(b.get("id")).filter(|x| *x != 0);
        let only = |set: &[&str]| keys.len() == set.len() && set.iter().all(|k| keys.contains(k));
        if only(&["id", "folder"]) {
            return self.set_folder(id.unwrap_or(-1), b.get("folder"));
        }
        if only(&["id", "hidden"]) {
            let n = self
                .conn()
                .execute(
                    "UPDATE projects SET hidden_at = CASE WHEN ?1 THEN coalesce(hidden_at, ?2) END WHERE id = ?3",
                    params![truthy(b.get("hidden")), now_iso(), id.unwrap_or(-1)],
                )
                .map_err(e2s)?;
            return if n == 1 { Ok(()) } else { Err("프로젝트를 찾지 못했습니다".into()) };
        }
        let name = str_of(b.get("name"));
        let done_when = str_of(b.get("done_when"));
        let status = str_of(b.get("status"));
        if truthy(b.get("delete")) {
            let c = self.conn();
            let pid = id.unwrap_or(-1);
            c.execute("UPDATE session_tasks SET project_id = NULL WHERE project_id = ?1", params![pid]).map_err(e2s)?;
            c.execute("UPDATE resources SET project_id = NULL WHERE project_id = ?1", params![pid]).map_err(e2s)?;
            let n = c.execute("DELETE FROM projects WHERE id = ?1", params![pid]).map_err(e2s)?;
            return if n == 1 { Ok(()) } else { Err("프로젝트를 찾지 못했습니다".into()) };
        }
        let Some(pid) = id else {
            return self.create_project(&name, &done_when, self.live_area(b.get("area_id")), b.get("folder"), "pending").map(|_| ());
        };
        let row: Option<(String, Option<i64>)> = self
            .conn()
            .query_row("SELECT status, area_id FROM projects WHERE id = ?1", params![pid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(e2s)?;
        let Some((old_status, old_area)) = row else { return Err("프로젝트를 찾지 못했습니다".into()) };
        if name.is_empty() || done_when.is_empty() || !PROJECT_STATUSES.contains(&status.as_str()) {
            return Err("이름·완료 조건·상태를 확인하세요".into());
        }
        // 그대로 둔 영역은 보관한 영역이어도 남긴다 (끝난 프로젝트를 되살릴 때)
        let given = as_int(b.get("area_id"));
        let area = if given.is_some() && given == old_area { old_area } else { self.live_area(b.get("area_id")) };
        let c = self.conn();
        c.execute(
            "UPDATE projects SET name = ?1, done_when = ?2, area_id = ?3, status = ?4,
               end = CASE WHEN ?4 = 'done' THEN coalesce(end, ?5) END WHERE id = ?6",
            params![cut(&name, 80), cut(&done_when, 120), area, status, local_today(), pid],
        )
        .map_err(e2s)?;
        if status == "done" && old_status != "done" {
            close_todos(&c, pid);
        }
        Ok(())
    }

    /// 기록 도구의 프로젝트 만들기(id 없이, 진행 중으로)·고치기(id, 이름·완료 조건만)
    pub fn agent_project(&self, b: &Value) -> Result<i64, String> {
        let Some(id) = as_int(b.get("id")).filter(|x| *x != 0) else {
            let area = self.live_area(b.get("area"));
            return self.create_project(&str_of(b.get("name")), &str_of(b.get("done_when")), area, b.get("folder"), "active");
        };
        let row: Option<(String, String)> = self
            .conn()
            .query_row("SELECT name, done_when FROM projects WHERE id = ?1 AND status != 'done'", params![id], |r| {
                Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default()))
            })
            .optional()
            .map_err(e2s)?;
        let Some((old_name, old_done)) = row else {
            return Err(format!("없거나 끝난 프로젝트입니다: {}. project_list 로 확인하세요", shown(&b["id"])));
        };
        let pick = |k: &str, old: String| {
            let v = str_of(b.get(k));
            if v.is_empty() { old.trim().to_string() } else { v }
        };
        self.conn()
            .execute(
                "UPDATE projects SET name = ?1, done_when = ?2 WHERE id = ?3",
                params![cut(&pick("name", old_name), 80), cut(&pick("done_when", old_done), 120), id],
            )
            .map_err(e2s)?;
        Ok(id)
    }

    /// 프로젝트의 코드 폴더 (사람이 정한 것, 없으면 작업을 가장 많이 기록한 세션의 폴더)
    pub fn project_code_folder(&self, id: i64) -> Option<String> {
        let explicit: Option<String> =
            self.conn().query_row("SELECT folder FROM projects WHERE id = ?1", params![id], |r| r.get(0)).optional().ok().flatten().flatten();
        self.code_folder(id, explicit.as_deref())
    }

    /// 코드 폴더: 사람이 정한 폴더, 없으면 이 프로젝트 작업을 가장 많이 기록한 세션의 폴더(있을 때만)
    pub fn code_folder(&self, id: i64, explicit: Option<&str>) -> Option<String> {
        if let Some(f) = explicit.filter(|f| !f.is_empty()) {
            return Some(f.to_string());
        }
        let row: Option<String> = self
            .conn()
            .query_row(
                "SELECT s.cwd FROM session_tasks t JOIN sessions s USING (sid) WHERE t.project_id = ?1 AND s.cwd IS NOT NULL
                 GROUP BY s.cwd ORDER BY count(*) DESC, max(t.created_at) DESC LIMIT 1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        row.filter(|d| std::path::Path::new(d).is_dir())
    }

    /// 프로젝트 하나의 지난 기록 (기록 도구 project_history)
    pub fn project_history(&self, id: i64) -> Option<Value> {
        let p = rows_json(
            &self.conn(),
            "SELECT p.id, p.name, p.done_when, p.status, p.start, p.end, p.folder, a.name AS area
             FROM projects p LEFT JOIN areas a ON a.id = p.area_id WHERE p.id = ?1",
            params![id],
        )
        .pop()?;
        let name = p["name"].as_str().unwrap_or("").to_string();
        let folder = self.code_folder(id, p["folder"].as_str());
        // 세션이 올린 push (코드 폴더의 저장소, 폴더가 없으면 이 프로젝트 작업을 한 세션) — 오래된 것부터
        let mut pushes: Vec<Value> = crate::pushes::for_project(self, id, folder.as_deref(), 200)
            .into_iter()
            .rev()
            .filter(|x| x["mine"] == true)
            .map(|x| json!({ "date": x["date"], "cwd": x["cwd"], "remote": x["remote"], "ref": x["ref"], "commits": x["commits"] }))
            .collect();
        pushes.retain(|x| x["commits"].as_array().is_some_and(|c| !c.is_empty()));
        let mut project = p;
        project["folder"] = json!(folder);
        let c = self.conn();
        let mut tasks = rows_json(
            &c,
            "SELECT t.id, date(t.created_at, 'localtime') AS date, t.status, t.tag, t.text, t.note, t.details, t.flow, t.brief, s.cwd
             FROM session_tasks t LEFT JOIN sessions s USING (sid) WHERE t.project_id = ?1 ORDER BY t.created_at, t.id",
            params![id],
        );
        for t in &mut tasks {
            decode(t, &["details", "flow"]);
        }
        let resources = rows_json(
            &c,
            "SELECT id, date(created_at, 'localtime') AS date, title, summary FROM resources WHERE project_id = ?1 ORDER BY id",
            params![id],
        );
        Some(json!({ "project": project, "tasks": tasks, "pushes": pushes, "resources": resources, "spec_file": spec_file(id, &name) }))
    }

    // ── 화면 ──

    /// 영역 만들기·고치기·보관·지우기 `{id?, name, keep, archive?, delete?}`
    pub fn save_area(&self, b: &Value) -> Result<(), String> {
        let name = cut(&str_of(b.get("name")), 60);
        let keep = cut(&str_of(b.get("keep")), 120);
        let has_archive = b.get("archive").is_some();
        let delete = truthy(b.get("delete"));
        if !has_archive && !delete && name.is_empty() {
            return Err("영역 이름을 넣으세요".into());
        }
        let id = as_int(b.get("id")).filter(|x| *x != 0);
        let c = self.conn();
        let res = if delete {
            let aid = id.unwrap_or(-1);
            let _ = c.execute("UPDATE projects SET area_id = NULL WHERE area_id = ?1", params![aid]);
            let _ = c.execute("UPDATE resources SET area_id = NULL WHERE area_id = ?1", params![aid]);
            c.execute("DELETE FROM areas WHERE id = ?1", params![aid])
        } else if has_archive {
            let at = truthy(b.get("archive")).then(now_iso);
            c.execute("UPDATE areas SET archived_at = ?1 WHERE id = ?2", params![at, id.unwrap_or(-1)])
        } else if let Some(aid) = id {
            c.execute("UPDATE areas SET name = ?1, keep = ?2 WHERE id = ?3", params![name, keep, aid])
        } else {
            c.execute("INSERT INTO areas (name, keep, created_at) VALUES (?1, ?2, ?3)", params![name, keep, now_iso()])
        };
        match res {
            Ok(0) => Err("영역을 찾지 못했습니다".into()),
            Ok(_) => Ok(()),
            Err(e) if e.to_string().contains("UNIQUE") => Err("같은 이름의 영역이 있습니다".into()),
            Err(e) => Err(e2s(e)),
        }
    }

    pub fn delete_resource(&self, id: i64) -> bool {
        self.conn().execute("DELETE FROM resources WHERE id = ?1", params![id]).unwrap_or(0) == 1
    }

    /// PARA 화면: 영역·프로젝트(작업 포함)·자료 전부
    pub fn para(&self) -> Value {
        let c = self.conn();
        let areas = rows_json(&c, "SELECT * FROM areas ORDER BY name", []);
        let mut projects = rows_json(&c, "SELECT * FROM projects ORDER BY start DESC, id DESC", []);
        for p in &mut projects {
            let hidden = !p["hidden_at"].is_null();
            let tasks = if hidden {
                Vec::new()
            } else {
                rows_json(
                    &c,
                    "SELECT t.id, t.sid, t.status, t.text, t.source, t.tag, t.details, t.note, t.project_id, t.flow, t.brief,
                            coalesce(s.my_title, s.title, s.name) AS session
                     FROM session_tasks t LEFT JOIN sessions s USING (sid) WHERE t.project_id = ?1 ORDER BY t.created_at, t.id",
                    params![p["id"].as_i64()],
                )
            };
            p["tasks"] = Value::Array(tasks);
        }
        let resources = rows_json(
            &c,
            "SELECT r.*, p.name AS project, a.name AS area, coalesce(s.my_title, s.title, s.name) AS session
             FROM resources r LEFT JOIN projects p ON p.id = r.project_id LEFT JOIN areas a ON a.id = r.area_id
             LEFT JOIN sessions s ON s.sid = r.sid
             WHERE r.project_id IS NULL OR r.project_id NOT IN (SELECT id FROM projects WHERE hidden_at IS NOT NULL)
             ORDER BY r.id DESC",
            [],
        );
        json!({ "areas": areas, "projects": projects, "resources": resources })
    }

    /// 살아 있는 세션의 지금 상태를 적는다 (끝났다가 되살아난 세션은 다시 연다)
    pub fn track_session(&self, n: &Value, state: &str) {
        let t = now_iso();
        let started = n["startedAt"].as_i64().map(|ms| iso_utc(ms / 1000));
        let _ = self.conn().execute(
            "INSERT INTO sessions (sid, name, cwd, kind, app, status, status_since, started_at, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?7)
             ON CONFLICT(sid) DO UPDATE SET name = excluded.name, app = excluded.app, last_seen = excluded.last_seen,
               cwd = coalesce(sessions.cwd, excluded.cwd), kind = coalesce(sessions.kind, excluded.kind),
               started_at = coalesce(sessions.started_at, excluded.started_at),
               ended_at = NULL, end_reason = NULL, deleted_at = NULL,
               status_since = CASE WHEN sessions.status IS excluded.status THEN sessions.status_since ELSE excluded.status_since END,
               status = excluded.status",
            params![
                n["sessionId"].as_str(),
                n["label"].as_str(),
                n["cwd"].as_str(),
                n["kind"].as_str(),
                n["app"].as_str(),
                state,
                t,
                started
            ],
        );
    }

    /// 앱 터미널의 Codex·Antigravity 세션: 이름·폴더를 세션 표에 적는다 (Claude Code 세션 목록에 없어서 Tasks·대시보드가 이름을 찾게)
    pub fn note_term_session(&self, sid: &str, title: &str, cwd: &str, app: &str) {
        if !valid_sid(sid) {
            return;
        }
        let t = now_iso();
        let _ = self.conn().execute(
            "INSERT INTO sessions (sid, name, title, cwd, kind, app, started_at, last_seen) VALUES (?1, ?2, ?2, ?3, 'interactive', ?4, ?5, ?5)
             ON CONFLICT(sid) DO UPDATE SET name = excluded.name, title = excluded.title, cwd = coalesce(sessions.cwd, excluded.cwd),
               app = excluded.app, last_seen = excluded.last_seen, ended_at = NULL, deleted_at = NULL",
            params![sid, title, cwd, app, t],
        );
    }

    /// 끝난 세션을 닫는다. ended_at 은 대화 기록의 마지막 시각 (없으면 지금)
    #[allow(clippy::too_many_arguments)]
    pub fn close_session(&self, n: &Value, title: Option<&str>, first: Option<&str>, last: Option<&str>, reason: &str) {
        let sid = n["sessionId"].as_str().unwrap_or("");
        let c = self.conn();
        let _ = c.execute(
            "INSERT INTO sessions (sid, name, cwd, kind, app, started_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(sid) DO UPDATE SET name = coalesce(sessions.name, excluded.name), cwd = coalesce(sessions.cwd, excluded.cwd),
               kind = coalesce(sessions.kind, excluded.kind), app = coalesce(sessions.app, excluded.app),
               started_at = coalesce(sessions.started_at, excluded.started_at)",
            params![sid, n["label"].as_str(), n["cwd"].as_str(), n["kind"].as_str(), n["app"].as_str(), first],
        );
        let now = now_iso();
        let _ = c.execute(
            "UPDATE sessions SET title = coalesce(?1, title), status = 'closed', status_since = ?2, ended_at = ?3, end_reason = ?4 WHERE sid = ?5",
            params![title.filter(|t| !t.is_empty()), now, last.unwrap_or(&now), reason, sid],
        );
    }

    /// 닫지 않은 세션 (앱이 꺼져 있는 동안 끝난 것을 다음에 켤 때 닫으려고)
    pub fn unclosed_sessions(&self) -> Vec<Value> {
        rows_json(
            &self.conn(),
            "SELECT sid AS sessionId, name AS label, cwd, kind, app FROM sessions WHERE status IN ('work', 'wait', 'idle')",
            [],
        )
    }

    /// 기존 hudson-fleet DB(metrics.db)의 작업 기록·PARA 를 번호 그대로 가져온다.
    /// 기존 파일은 읽기 전용으로 열고, 새 DB 에 이미 같은 번호가 있으면 건너뛴다 (여러 번 돌려도 같다).
    /// 표마다 (가져온 수, 건너뛴 수).
    pub fn import_old(&self, old: &std::path::Path) -> Result<Value, String> {
        if !old.is_file() {
            return Err(format!("기존 DB 가 없습니다: {}", old.display()));
        }
        let uri = format!("file:{}?mode=ro", old.to_string_lossy().replace('?', "%3f").replace('#', "%23"));
        let c = self.conn();
        c.execute("ATTACH DATABASE ?1 AS old", params![uri]).map_err(e2s)?;
        let tables: [(&str, &str); 6] = [
            ("areas", "id, name, keep, created_at, archived_at"),
            ("projects", "id, name, area_id, done_when, status, start, end, hidden_at, folder"),
            ("sessions", "sid, name, title, cwd, kind, app, status, status_since, started_at, last_seen, ended_at, end_reason, tokens, tasks_mtime, my_title, deleted_at"),
            ("session_tasks", "id, sid, sort, status, text, source, created_at, updated_at, tag, details, note, flow, project_id"),
            ("resources", "id, title, summary, body, project_id, area_id, sid, created_at"),
            ("pushes", "id, ts, sid, cwd, remote, ref, old, new, commits"),
        ];
        let mut out = Map::new();
        let mut result = Ok(());
        for (table, cols) in tables {
            let has: bool = c
                .query_row("SELECT count(*) FROM old.sqlite_master WHERE type = 'table' AND name = ?1", params![table], |r| r.get::<_, i64>(0))
                .map(|n| n > 0)
                .unwrap_or(false);
            if !has {
                continue;
            }
            // 기존 표에 없는 칸(예전 판)은 NULL 로
            let old_cols: Vec<String> = rows_json(&c, &format!("PRAGMA old.table_info({table})"), [])
                .into_iter()
                .filter_map(|r| r["name"].as_str().map(String::from))
                .collect();
            let select: Vec<String> =
                cols.split(", ").map(|col| if old_cols.iter().any(|o| o == col) { col.to_string() } else { format!("NULL AS {col}") }).collect();
            let total: i64 = c.query_row(&format!("SELECT count(*) FROM old.{table}"), [], |r| r.get(0)).unwrap_or(0);
            match c.execute(&format!("INSERT OR IGNORE INTO main.{table} ({cols}) SELECT {} FROM old.{table}", select.join(", ")), []) {
                Ok(n) => {
                    out.insert(table.into(), json!({ "imported": n, "skipped": total - n as i64 }));
                }
                Err(e) => {
                    result = Err(format!("{table} 를 가져오지 못했습니다: {e}"));
                    break;
                }
            }
        }
        let _ = c.execute("DETACH DATABASE old", []);
        result?;
        let _ = c.execute(
            "INSERT INTO settings (name, value) VALUES ('imported_from_hudson_fleet', ?1)
             ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            params![now_iso()],
        );
        Ok(Value::Object(out))
    }

    /// 같은 프로세스에서 세션이 바뀐 것(/clear·/resume)을 적는다: from → to
    pub fn link_sessions(&self, from: &str, to: &str, kind: &str) {
        let _ = self.conn().execute(
            "INSERT OR IGNORE INTO session_links (from_sid, to_sid, kind, at) VALUES (?1, ?2, ?3, ?4)",
            params![from, to, kind, now_iso()],
        );
    }

    /// 프로젝트 흐름: 이 프로젝트 일을 한 세션들(칸)과 그 사이의 이어짐(화살표).
    /// - handoff: 다른 세션이 남긴 작업을 이 세션이 닫거나 바꿈 (task_events)
    /// - switched: 같은 터미널에서 /clear·/resume 으로 세션이 바뀜 (session_links)
    /// - next: 위 둘로 이어지지 않은 세션은 시간 순서로 바로 앞 세션과 잇는다 (예전 기록은 이것뿐)
    pub fn project_flow(&self, project: i64) -> Value {
        let c = self.conn();
        let mut sessions = rows_json(
            &c,
            "SELECT t.sid, coalesce(s.my_title, s.title, s.name) AS title, s.name, s.cwd, s.status, s.ended_at, s.last_seen,
                    min(t.created_at) AS first, max(t.updated_at) AS last, count(*) AS n,
                    sum(t.status = 'todo') AS todo, sum(t.status = 'done') AS done,
                    sum(t.status = 'stopped') AS stopped, sum(t.status = 'rejected') AS rejected
             FROM session_tasks t LEFT JOIN sessions s USING (sid) WHERE t.project_id = ?1
             GROUP BY t.sid ORDER BY first, t.sid",
            params![project],
        );
        for s in &mut sessions {
            let sid = s["sid"].as_str().unwrap_or("").to_string();
            s["tasks"] = Value::Array(rows_json(
                &c,
                "SELECT id, status, tag, text, note FROM session_tasks WHERE sid = ?1 AND project_id = ?2 ORDER BY sort, id",
                params![sid, project],
            ));
        }
        let ids: std::collections::HashSet<String> =
            sessions.iter().filter_map(|s| s["sid"].as_str().map(String::from)).collect();
        let mut edges: Vec<Value> = Vec::new();
        let mut has_in: std::collections::HashSet<String> = std::collections::HashSet::new();
        let handoffs = rows_json(
            &c,
            "SELECT t.sid AS src, e.sid AS dst, group_concat(DISTINCT '#' || t.id) AS tasks
             FROM task_events e JOIN session_tasks t ON t.id = e.task_id
             WHERE t.project_id = ?1 AND e.sid != t.sid GROUP BY t.sid, e.sid",
            params![project],
        );
        for h in handoffs {
            let (src, dst) = (h["src"].as_str().unwrap_or(""), h["dst"].as_str().unwrap_or(""));
            if ids.contains(src) && ids.contains(dst) {
                has_in.insert(dst.to_string());
                edges.push(json!({ "from": src, "to": dst, "kind": "handoff", "label": format!("{} 이어받음", h["tasks"].as_str().unwrap_or("")) }));
            }
        }
        for l in rows_json(&c, "SELECT from_sid, to_sid, kind FROM session_links", []) {
            let (src, dst) = (l["from_sid"].as_str().unwrap_or(""), l["to_sid"].as_str().unwrap_or(""));
            if ids.contains(src) && ids.contains(dst) {
                has_in.insert(dst.to_string());
                edges.push(json!({ "from": src, "to": dst, "kind": "switched", "label": "/clear·/resume" }));
            }
        }
        for w in sessions.windows(2) {
            let (a, b) = (w[0]["sid"].as_str().unwrap_or(""), w[1]["sid"].as_str().unwrap_or(""));
            if !has_in.contains(b) {
                edges.push(json!({ "from": a, "to": b, "kind": "next", "label": "" }));
            }
        }
        json!({ "sessions": sessions, "edges": edges })
    }

    /// Sessions 탭의 최근 세션 (지운 것·자동 호출 빼고, 최근 것부터)
    pub fn recent_sessions(&self, limit: i64) -> Vec<Value> {
        rows_json(
            &self.conn(),
            "SELECT sid, coalesce(nullif(my_title, ''), nullif(title, ''), nullif(name, '')) AS title, name, cwd, status, kind,
                    coalesce(last_seen, ended_at, started_at) AS last
             FROM sessions WHERE deleted_at IS NULL AND (kind IS NULL OR kind != 'auto')
             ORDER BY last IS NULL, last DESC LIMIT ?1",
            params![limit],
        )
    }

    /// 작업 줄의 프로젝트 고르기 칸 (숨긴 프로젝트 빼고)
    pub fn project_picker(&self) -> Value {
        Value::Array(rows_json(&self.conn(), "SELECT id, name, status FROM projects WHERE hidden_at IS NULL ORDER BY id DESC", []))
    }

    /// 남은 작업: 모든 세션의 todo (지운 세션·숨긴 프로젝트 빼고)
    pub fn todo(&self) -> Value {
        Value::Array(rows_json(
            &self.conn(),
            &format!(
                "SELECT t.id, t.sid, t.status, t.text, t.source, t.tag, t.details, t.project_id, t.flow, t.brief,
                        coalesce(s.my_title, s.title) AS title, s.name, s.cwd, s.status AS sst
                 FROM session_tasks t JOIN sessions s USING (sid)
                 WHERE t.status = 'todo' AND s.deleted_at IS NULL
                   AND (t.project_id IS NULL OR t.project_id NOT IN (SELECT id FROM projects WHERE hidden_at IS NOT NULL))
                 ORDER BY coalesce(s.ended_at, s.last_seen) DESC, t.sort, t.id"
            ),
            [],
        ))
    }

    /// Tasks 칸반: 남은 일·중단은 모두, 완료·반려는 최근 `days` 일. 칸(col)까지 정해 준다.
    /// col: todo 남은 일 · doing 하는 중 (맡겨서 도는 중이거나, 살아 있는 세션의 가장 최근 작업. 남은 일 형식을 적어 둔 일은 빼고) ·
    /// review 맡긴 일 확인 대기 · stopped 중단 · done 완료·반려. 세션에 요청한 일은 그 세션이 살아 있으면 하는 중
    pub fn board(&self, days: i64, is_live: &dyn Fn(&str) -> bool) -> Value {
        let days = days.clamp(1, 365);
        // 분 단위로 (알림 통로가 지켜볼 때 답이 초마다 바뀌지 않게)
        let since = iso_utc((crate::now() - days * 86400) / 60 * 60);
        let mut rows = rows_json(
            &self.conn(),
            "SELECT t.id, t.sid, t.status, t.text, t.source, t.tag, t.details, t.note, t.flow, t.brief, t.project_id, p.name AS project,
                    coalesce(s.my_title, s.title) AS title, s.name, t.created_at, t.updated_at,
                    t.id = (SELECT max(x.id) FROM session_tasks x WHERE x.sid = t.sid
                              AND (x.project_id IS NULL OR x.project_id NOT IN (SELECT id FROM projects WHERE hidden_at IS NOT NULL))) AS last,
                    a.id AS asg_id, a.state AS asg_state, a.result AS asg_result, a.questions AS asg_questions, a.run_id AS asg_run,
                    q.id AS req_id, q.sid AS req_sid, q.bg_id AS req_bg, q.kind AS req_kind, q.created_at AS req_at,
                    coalesce(qs.my_title, qs.title, qs.name) AS req_title
             FROM session_tasks t
             LEFT JOIN sessions s ON s.sid = t.sid
             LEFT JOIN projects p ON p.id = t.project_id
             LEFT JOIN assignments a ON a.id = (SELECT max(id) FROM assignments WHERE task_id = t.id AND state IN ('running', 'review'))
             LEFT JOIN requests q ON q.id = (SELECT max(id) FROM requests WHERE task_id = t.id)
             LEFT JOIN sessions qs ON qs.sid = q.sid
             WHERE s.deleted_at IS NULL
               AND (t.project_id IS NULL OR p.hidden_at IS NULL)
               AND (t.status IN ('todo', 'stopped') OR t.updated_at >= ?1 OR a.id IS NOT NULL)
             ORDER BY t.updated_at DESC, t.id DESC",
            params![since],
        );
        for r in &mut rows {
            let live = is_live(r["sid"].as_str().unwrap_or(""));
            // 세션에 요청한 일: 그 세션이 살아 있는 동안은 하는 중
            let req_live = r["req_sid"].as_str().is_some_and(is_live);
            // 남은 일 형식(brief)을 적어 둔 일은 나중에 하려고 남긴 일이라, 열린 세션의 최근 작업이어도 하는 중으로 보지 않는다
            let left_for_later = r["brief"].as_str().is_some_and(|b| !b.trim().is_empty());
            let col = match (r["asg_state"].as_str(), r["status"].as_str().unwrap_or("")) {
                (Some("running"), _) => "doing",
                (Some("review"), _) => "review",
                (_, "todo") if req_live || (live && !left_for_later && r["last"].as_i64() == Some(1)) => "doing",
                (_, "todo") => "todo",
                (_, "stopped") => "stopped",
                _ => "done",
            };
            r["col"] = json!(col);
            r["live"] = json!(live);
            r["req_live"] = json!(req_live);
        }
        json!({ "days": days, "since": since, "tasks": rows })
    }

    pub fn my_title(&self, sid: &str) -> Option<String> {
        self.conn()
            .query_row("SELECT my_title FROM sessions WHERE sid = ?1", params![sid], |r| r.get::<_, Option<String>>(0))
            .optional()
            .ok()
            .flatten()
            .flatten()
    }

    /// 화면에서만 쓰는 세션 제목 (120자, 비우면 지움)
    pub fn set_title(&self, sid: &str, title: &str) -> Result<(), String> {
        if !valid_sid(sid) {
            return Err("세션 확인".into());
        }
        let t = cut(title.trim(), 120);
        let t = (!t.is_empty()).then_some(t);
        let c = self.conn();
        c.execute(
            "INSERT INTO sessions (sid, my_title) VALUES (?1, ?2) ON CONFLICT(sid) DO UPDATE SET my_title = excluded.my_title",
            params![sid, t],
        )
        .map_err(e2s)?;
        Ok(())
    }

    /// 화면의 작업 고치기 `{id, status?, tag?, sort?, project?, note?, brief?, delete?}` 와 옮기기 `{id, to}` (to 는 살아 있는 세션)
    pub fn web_task(&self, b: &Value, is_live: &dyn Fn(&str) -> bool) -> Result<(), String> {
        let id = as_int(b.get("id")).unwrap_or(-1);
        if let Some(to) = b.get("to") {
            let to = to.as_str().unwrap_or("");
            if !valid_sid(to) || !is_live(to) {
                return Err("살아 있는 세션으로만 옮길 수 있습니다".into());
            }
            let c = self.conn();
            let _ = c.execute("INSERT OR IGNORE INTO sessions (sid) VALUES (?1)", params![to]);
            let n = c
                .execute(
                    "UPDATE session_tasks SET sid = ?1, updated_at = ?2, source = replace(source, 'haiku', 'human'),
                       sort = (SELECT coalesce(max(sort), 0) + 1 FROM session_tasks WHERE sid = ?1)
                     WHERE id = ?3 AND status = 'todo'",
                    params![to, now_iso(), id],
                )
                .map_err(e2s)?;
            return if n == 1 { Ok(()) } else { Err("남은 일만 옮길 수 있습니다".into()) };
        }
        let project = as_int(b.get("project"));
        if project.is_some_and(|p| p != 0 && !self.has_project(p)) {
            return Err("없는 프로젝트입니다".into());
        }
        let ok = self.set_task(
            id,
            "human",
            b.get("status").and_then(Value::as_str),
            b.get("sort").and_then(Value::as_f64),
            b.get("tag").and_then(Value::as_str),
            None,
            b.get("note").and_then(Value::as_str),
            project,
            None,
            norm_brief(b.get("brief")).as_deref(),
            truthy(b.get("delete")),
        );
        if ok { Ok(()) } else { Err("작업 또는 분류 확인".into()) }
    }
}

/// 프로젝트가 끝나면 그 프로젝트의 남은 일(todo·stopped)을 반려로
fn close_todos(c: &Connection, project: i64) {
    let _ = c.execute(
        "UPDATE session_tasks SET status = 'rejected', note = '프로젝트 끝남', updated_at = ?1 WHERE project_id = ?2 AND status IN ('todo', 'stopped')",
        params![now_iso(), project],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso_times() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-12-04T05:12:34.123Z"), parse_iso("2026-12-04T05:12:34+00:00"));
        assert_eq!(parse_iso("2026-12-04T14:12:34+09:00"), parse_iso("2026-12-04T05:12:34Z"));
        let t = crate::now();
        assert_eq!(parse_iso(&iso_utc(t)), Some(t));
        assert_eq!(parse_iso("2024-02-29T12:00:00Z").map(|x| iso_utc(x)), Some("2024-02-29T12:00:00+00:00".to_string()));
        assert_eq!(parse_iso("nope"), None);
    }

    const SID: &str = "11111111-2222-3333-4444-555555555555";

    fn db(name: &str) -> (Db, PathBuf) {
        let path = std::env::temp_dir().join(format!("fleet-records-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        (Db::open(&path).unwrap(), path)
    }

    fn op(db: &Db, v: Value) -> Result<Value, String> {
        let mut v = v;
        v["sid"] = json!(SID);
        db.agent_task(&v)
    }

    #[test]
    fn times_and_text_helpers() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_utc(1_796_230_703), "2026-12-02T16:58:23+00:00");
        assert_eq!(local_today().len(), 10);
        assert_eq!(cut("가나다라", 2), "가나");
        assert!(valid_sid(SID) && !valid_sid("nope") && !valid_sid(&SID.to_uppercase().replace('1', "A")));
        assert_eq!(norm_tag(Some(&json!(" 개발!"))), "개발");
        assert_eq!(norm_tag(Some(&json!("dev"))), "기타");
        assert_eq!(norm_details(None), None);
        assert_eq!(norm_details(Some(&json!("한 줄"))).unwrap(), "[\"한 줄\"]");
        assert_eq!(norm_details(Some(&json!(["a", " ", "b", "c", "d"]))).unwrap(), "[\"a\",\"b\",\"c\"]");
        assert!(norm_flow(&json!({ "trigger": "x" })).is_err());
        let f = norm_flow(&json!({ "trigger": "누름", "steps": [{ "title": "화면", "detail": "보임" }, "x"], "outputs": ["결과", ""] })).unwrap();
        assert_eq!(f["steps"].as_array().unwrap().len(), 1);
        assert_eq!(f["steps"][0]["branch"], "");
        assert_eq!(f["outputs"], json!(["결과"]));
        assert_eq!(py_json(&json!({ "id": 7, "open": [{ "a": "가" }] })), "{\"id\": 7, \"open\": [{\"a\": \"가\"}]}");
    }

    #[test]
    fn start_update_and_open_tasks() {
        let (db, path) = db("tasks");
        // 프로젝트가 없으면 id 만
        let r = op(&db, json!({ "op": "start", "text": "첫 일", "tag": "개발" })).unwrap();
        assert_eq!(r, json!({ "id": 1 }));
        // 빈 글은 op 확인
        assert!(op(&db, json!({ "op": "start", "text": "  " })).unwrap_err().starts_with("op 확인"));
        // 기록 도구로 프로젝트를 만들면 진행 중
        let p = op(&db, json!({ "op": "project_save", "name": "옥상고", "done_when": "배포함" })).unwrap();
        assert_eq!(p, json!({ "id": 1 }));
        assert_eq!(db.agent_view()["projects"][0]["status"], "active");
        // 이제 프로젝트 없이 시작하면 목록과 안내
        let r = op(&db, json!({ "op": "start", "text": "둘째 일" })).unwrap();
        assert_eq!(r["projects"][0]["name"], "옥상고");
        assert!(r["hint"].as_str().unwrap().contains("task_update(id=2,"));
        // 없는 프로젝트는 오류
        assert!(op(&db, json!({ "op": "start", "text": "x", "project": 99 })).unwrap_err().contains("없는 프로젝트 id 입니다: 99"));
        // 프로젝트를 적으면 그 프로젝트의 남은 일이 온다 (이번 일은 빼고). 거절된 시작은 번호를 쓰지 않는다
        let a = op(&db, json!({ "op": "start", "text": "셋째", "project": 1 })).unwrap();
        assert_eq!(a, json!({ "id": 3 }));
        let b = op(&db, json!({ "op": "start", "text": "넷째", "project": 1, "details": ["계획"] })).unwrap();
        assert_eq!(b["id"], 4);
        assert_eq!(b["open"][0]["id"], 3);
        assert_eq!(b["open_hint"], OPEN_HINT);
        // 고치기: 분류·비고·흐름도
        let u = op(&db, json!({ "op": "update", "id": 4, "status": "done", "note": " 끝냄 ",
                               "flow": { "trigger": "누름", "steps": [{ "title": "화면" }] } }))
        .unwrap();
        assert_eq!(u, json!({ "ok": true }));
        assert!(op(&db, json!({ "op": "update", "id": 4, "flow": { "trigger": "x" } })).unwrap_err().starts_with("flow 에 steps"));
        assert!(op(&db, json!({ "op": "update", "id": 4, "status": "nope" })).is_err());
        assert!(op(&db, json!({ "op": "update", "id": 999, "status": "done" })).is_err());
        // 프로젝트를 바로잡으면(1) 남은 일이 오고, 0 이면 뺀다
        let fixed = op(&db, json!({ "op": "update", "id": 2, "project": 1 })).unwrap();
        assert_eq!(fixed["open"][0]["id"], 3);
        op(&db, json!({ "op": "update", "id": 3, "project": 0 })).unwrap();
        // 목록은 가볍게: 설명·흐름도·남은 일 형식은 싣지 않고, 최근 것부터
        let list = op(&db, json!({ "op": "list" })).unwrap();
        let ids: Vec<i64> = list["tasks"].as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect();
        assert_eq!(ids, [4, 3, 2, 1]);
        let find = |id: i64| list["tasks"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
        let t4 = find(4);
        assert_eq!(t4["note"], "끝냄");
        assert!(t4.get("details").is_none() && t4.get("flow").is_none() && t4.get("brief").is_none(), "{t4}");
        assert!(find(3).get("project").is_none());
        assert_eq!(find(2)["project"], 1);
        assert!(list.get("more").is_none());
        // id 를 주면 그 줄 하나를 모두: 설명·흐름도는 JSON 으로 풀어서
        let one = op(&db, json!({ "op": "list", "id": 4 })).unwrap();
        let t = &one["task"];
        assert_eq!(t["details"], json!(["계획"]));
        assert_eq!(t["flow"]["trigger"], "누름");
        assert_eq!((t["project"].as_i64(), t["project_name"].as_str()), (Some(1), Some("옥상고")));
        assert!(t.get("sid").is_none(), "이 세션 것이면 세션 id 는 뺀다");
        assert!(op(&db, json!({ "op": "list", "id": 999 })).unwrap_err().contains("없는 작업 id 입니다: 999"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn projects_areas_resources_and_history() {
        let (db, path) = db("para");
        db.save_area(&json!({ "name": "게임", "keep": "주 1회 배포" })).unwrap();
        assert_eq!(db.save_area(&json!({ "name": "게임" })).unwrap_err(), "같은 이름의 영역이 있습니다");
        assert!(db.save_project(&json!({ "name": "페이퍼 좀비 런", "done_when": "" })).unwrap_err().starts_with("이름과 완료 조건"));
        db.save_project(&json!({ "name": "페이퍼 좀비 런", "done_when": "출시", "area_id": 1 })).unwrap();
        let para = db.para();
        assert_eq!(para["projects"][0]["status"], "pending");
        assert_eq!(para["projects"][0]["area_id"], 1);
        // 남은 일을 두고 끝남으로 바꾸면 반려로 정리
        let tid = db.add_task(SID, "남은 일", "agent", None, None, Some(1)).unwrap();
        db.save_project(&json!({ "id": 1, "name": "페이퍼 좀비 런", "done_when": "출시", "status": "done", "area_id": 1 })).unwrap();
        let t = &db.saved_tasks(SID)[0];
        assert_eq!((t["id"].as_i64().unwrap(), t["status"].as_str().unwrap(), t["note"].as_str().unwrap()), (tid, "rejected", "프로젝트 끝남"));
        // 숨기기는 사람이 보는 곳에서만 뺀다
        db.save_project(&json!({ "id": 1, "hidden": true })).unwrap();
        assert!(db.last_task(SID).is_none());
        assert_eq!(db.saved_tasks(SID).len(), 1);
        assert_eq!(db.project_picker(), json!([]));
        db.save_project(&json!({ "id": 1, "hidden": false })).unwrap();
        // 자료
        assert!(db.save_resource(&json!({ "title": "t", "summary": "가".repeat(101) }), SID, None).unwrap_err().contains("101자"));
        let rid = db.save_resource(&json!({ "title": "배포 메모", "summary": "Cloudflare 설정", "body": "본문" }), SID, Some(1)).unwrap();
        assert_eq!(db.search_resources("cloudflare")[0]["id"], rid);
        assert_eq!(db.search_resources("없는말").len(), 0);
        // 지난 기록
        let h = db.project_history(1).unwrap();
        assert_eq!(h["project"]["area"], "게임");
        assert_eq!(h["tasks"][0]["status"], "rejected");
        assert!(h["spec_file"].as_str().unwrap().ends_with("페이퍼 좀비 런-기획명세서.html"));
        // 보관
        let q = db.agent_project(&json!({ "name": "새 일", "done_when": "끝" })).unwrap();
        // 보관하면 남은 일(todo·stopped)은 모두 반려로, 끝낸 일은 그대로
        let left = db.add_task(SID, "남은 일", "agent", None, None, Some(q)).unwrap();
        let stopped = db.add_task(SID, "멈춘 일", "agent", None, None, Some(q)).unwrap();
        let fin = db.add_task(SID, "끝낸 일", "agent", None, None, Some(q)).unwrap();
        db.set_task(stopped, "agent", Some("stopped"), None, None, None, Some("결정 필요"), None, None, None, false);
        db.set_task(fin, "agent", Some("done"), None, None, None, Some("됐음"), None, None, None, false);
        db.archive_project(q, &json!(q)).unwrap();
        let after = |id: i64| rows_json(&db.conn(), "SELECT status, note FROM session_tasks WHERE id = ?1", params![id]).pop().unwrap();
        assert_eq!(after(left), json!({ "status": "rejected", "note": "프로젝트 끝남" }));
        assert_eq!(after(stopped), json!({ "status": "rejected", "note": "프로젝트 끝남" }));
        assert_eq!(after(fin), json!({ "status": "done", "note": "됐음" }));
        assert_eq!(db.archive_project(q, &json!(q)).unwrap_err(), "이미 보관한 프로젝트입니다");
        // 폴더 규칙
        assert!(db.set_folder(q, Some(&json!("relative/path"))).unwrap_err().starts_with("코드 폴더는 절대 경로"));
        assert!(db.set_folder(q, Some(&json!("/no/such/parent/x"))).unwrap_err().starts_with("상위 폴더가 없습니다"));
        // 지우면 작업은 프로젝트 없음으로 남는다
        db.save_project(&json!({ "id": 1, "delete": true })).unwrap();
        assert!(db.saved_tasks(SID)[0]["project_id"].is_null());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn task_list_and_open_lists_stay_small() {
        let (db, path) = db("small");
        let other = "bbbbbbbb-2222-3333-4444-555555555555";
        // 끝낸 일 20개, 남은 일 2개, 남은 일 형식을 적고 멈춘 일 1개
        for i in 0..20 {
            let id = op(&db, json!({ "op": "start", "text": format!("끝낸 일 {i}") })).unwrap()["id"].as_i64().unwrap();
            op(&db, json!({ "op": "update", "id": id, "status": if i % 2 == 0 { "done" } else { "rejected" }, "note": "가".repeat(150),
                            "details": ["한 일"], "flow": { "trigger": "x", "steps": [{ "title": "a", "detail": "b" }] } }))
            .unwrap();
        }
        let todo = op(&db, json!({ "op": "start", "text": "남은 일" })).unwrap()["id"].as_i64().unwrap();
        let stop = op(&db, json!({ "op": "start", "text": "멈춘 일", "brief": "## 왜\n이유" })).unwrap()["id"].as_i64().unwrap();
        op(&db, json!({ "op": "update", "id": stop, "status": "stopped", "note": "결정 필요" })).unwrap();
        let first = op(&db, json!({ "op": "start", "text": "맨 처음 남은 일" })).unwrap()["id"].as_i64().unwrap();
        db.conn().execute("UPDATE session_tasks SET id = 0 WHERE id = ?1", params![first]).unwrap();
        let list = op(&db, json!({ "op": "list" })).unwrap();
        let rows = list["tasks"].as_array().unwrap();
        // 남은 일 3개 + 최근 끝낸 일 15개, 최근 것(번호 큰 것)부터
        assert_eq!(rows.len(), 3 + 15);
        assert_eq!(rows[0]["id"], stop);
        assert_eq!(rows[1]["id"], todo);
        assert_eq!(rows.last().unwrap()["id"], 0, "남은 일은 오래돼도 다 온다");
        assert!(rows.windows(2).all(|w| w[0]["id"].as_i64() > w[1]["id"].as_i64()));
        assert_eq!(list["more"], 5);
        assert!(list["hint"].as_str().unwrap().contains("task_list(all=true)"));
        assert_eq!(rows[0]["brief"], true);
        assert!(rows[1].get("brief").is_none());
        assert_eq!(rows[2]["note"].as_str().unwrap().chars().count(), 101, "긴 비고는 100자 + …");
        assert!(rows.iter().all(|r| r.get("details").is_none() && r.get("flow").is_none()));
        assert!(rows[0]["updated"].as_str().unwrap().len() == 11, "{}", rows[0]["updated"]);
        // 다 보기
        let all = op(&db, json!({ "op": "list", "all": true })).unwrap();
        assert_eq!(all["tasks"].as_array().unwrap().len(), 23);
        assert!(all.get("more").is_none());
        // 다른 세션의 줄도 id 로 읽는다 (그 세션 id 가 함께 온다)
        let theirs = db.add_task(other, "다른 세션 일", "agent", None, None, None).unwrap();
        let t = op(&db, json!({ "op": "list", "id": theirs })).unwrap();
        assert_eq!((t["task"]["text"].as_str(), t["task"]["sid"].as_str()), (Some("다른 세션 일"), Some(other)));
        assert!(t["task"].get("flow").is_none(), "없는 칸은 뺀다");

        // 프로젝트의 남은 일(open)은 최근 20개만, 나머지는 수만
        let p = op(&db, json!({ "op": "project_save", "name": "큰 프로젝트", "done_when": "x" })).unwrap()["id"].as_i64().unwrap();
        let mut made = Vec::new();
        for i in 0..25 {
            made.push(db.add_task(other, &format!("남은 일 {i}"), "agent", None, None, Some(p)).unwrap());
        }
        let r = op(&db, json!({ "op": "start", "text": "새 일", "project": p })).unwrap();
        let open = r["open"].as_array().unwrap();
        assert_eq!(open.len(), 20);
        assert_eq!(open[0]["id"], *made.last().unwrap(), "최근 것부터");
        assert_eq!(r["open_more"], 5);
        assert!(r["open_hint"].as_str().unwrap().contains("5개는 project_history"));

        // 프로젝트 없이 시작하면 프로젝트는 id·이름만, 30개까지
        for i in 0..34 {
            op(&db, json!({ "op": "project_save", "name": format!("프로젝트 {i}"), "done_when": "x" })).unwrap();
        }
        let r = op(&db, json!({ "op": "start", "text": "어디 일인지 모름" })).unwrap();
        let ps = r["projects"].as_array().unwrap();
        assert_eq!(ps.len(), 30);
        assert_eq!(r["projects_more"], 5);
        assert_eq!(ps[0].as_object().unwrap().keys().collect::<Vec<_>>(), ["id", "name"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unfinished_project_folders_leave_out_archived() {
        let (db, path) = db("folders");
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        let open = db.agent_project(&json!({ "name": "하는 중", "done_when": "x", "folder": dir })).unwrap();
        let gone = db.agent_project(&json!({ "name": "보관할 것", "done_when": "x", "folder": dir })).unwrap();
        db.archive_project(gone, &json!(gone)).unwrap();
        let ids = |v: Vec<(i64, String, String)>| v.into_iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(ids(db.project_folders()), [open], "보관(done)한 프로젝트는 빠진다");
        assert_eq!(ids(db.all_project_folders()), [open, gone]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn imports_old_hudson_fleet_db() {
        // 기존 hudson-fleet 모양의 DB (예전 판의 쓰지 않는 칸 kind·epic 이 섞여 있고, my_title 칸은 없음)
        let old = std::env::temp_dir().join(format!("fleet-old-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&old);
        {
            let o = Connection::open(&old).unwrap();
            o.execute_batch(
                "CREATE TABLE areas (id INTEGER PRIMARY KEY, name TEXT UNIQUE, keep TEXT, created_at TEXT, archived_at TEXT);
                 CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT, area_id INT, done_when TEXT, status TEXT, start TEXT, end TEXT,
                   kind TEXT, epic TEXT UNIQUE, hidden_at TEXT, folder TEXT);
                 CREATE TABLE sessions (sid TEXT PRIMARY KEY, name TEXT, title TEXT, cwd TEXT, kind TEXT, app TEXT, status TEXT,
                   status_since TEXT, started_at TEXT, last_seen TEXT, ended_at TEXT, end_reason TEXT, tokens INT, tasks_mtime REAL);
                 CREATE TABLE session_tasks (id INTEGER PRIMARY KEY, sid TEXT, sort REAL, status TEXT, text TEXT, source TEXT,
                   created_at TEXT, updated_at TEXT, tag TEXT, details TEXT, note TEXT, flow TEXT, project_id INT);
                 INSERT INTO areas VALUES (1, '게임', '주 1회', '2026-11-01', NULL);
                 INSERT INTO projects VALUES (7, '옥상고', 1, '배포', 'active', '2026-11-01', NULL, NULL, NULL, NULL, '/tmp');
                 INSERT INTO sessions (sid, name, status) VALUES ('11111111-2222-3333-4444-555555555555', 'old', 'closed');
                 INSERT INTO session_tasks VALUES (41, '11111111-2222-3333-4444-555555555555', 1, 'todo', '남은 일', 'agent',
                   '2026-11-02', '2026-11-02', '개발', NULL, NULL, NULL, 7);",
            )
            .unwrap();
        }
        let (db, path) = db("import");
        let r = db.import_old(&old).unwrap();
        assert_eq!(r["projects"], json!({ "imported": 1, "skipped": 0 }));
        assert_eq!(r["session_tasks"]["imported"], 1);
        assert!(r.get("resources").is_none(), "기존에 없던 표는 건너뜀");
        // 번호가 그대로라 에이전트가 쓰던 프로젝트 id·작업 id 가 이어진다
        assert_eq!(db.agent_view()["projects"][0]["id"], 7);
        assert_eq!(db.open_tasks(7, 0)[0]["id"], 41);
        // 다음 번호는 가져온 번호 뒤부터
        assert_eq!(db.add_task(SID, "새 일", "agent", None, None, None).unwrap(), 42);
        // 다시 돌려도 같다
        let again = db.import_old(&old).unwrap();
        assert_eq!(again["projects"], json!({ "imported": 0, "skipped": 1 }));
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn project_flow_links_sessions() {
        let (db, path) = db("flow");
        let a = "aaaaaaaa-2222-3333-4444-555555555555";
        let b = "bbbbbbbb-2222-3333-4444-555555555555";
        let c = "cccccccc-2222-3333-4444-555555555555";
        let d = "dddddddd-2222-3333-4444-555555555555";
        let p = db.agent_project(&json!({ "name": "옥상고", "done_when": "배포" })).unwrap();
        let t1 = db.add_task(a, "기획", "agent", None, None, Some(p)).unwrap();
        db.add_task(b, "구현", "agent", None, None, Some(p)).unwrap();
        db.add_task(c, "검토", "agent", None, None, Some(p)).unwrap();
        db.add_task(d, "배포", "agent", None, None, Some(p)).unwrap();
        // b 가 a 의 남은 일을 닫는다 → a → b (넘겨받음)
        db.agent_task(&json!({ "op": "update", "sid": b, "id": t1, "status": "done", "note": "b 에서 끝냄" })).unwrap();
        // c 는 b 에서 /clear 로 바뀐 세션 → b → c
        db.link_sessions(b, c, "switched");
        let f = db.project_flow(p);
        assert_eq!(f["sessions"].as_array().unwrap().len(), 4);
        let edges: Vec<(String, String, String)> = f["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["from"].as_str().unwrap()[..1].to_string(), e["to"].as_str().unwrap()[..1].to_string(), e["kind"].as_str().unwrap().to_string()))
            .collect();
        assert!(edges.contains(&("a".into(), "b".into(), "handoff".into())), "{edges:?}");
        assert!(edges.contains(&("b".into(), "c".into(), "switched".into())), "{edges:?}");
        // d 는 이어진 곳이 없어 시간 순서로 c 다음
        assert!(edges.contains(&("c".into(), "d".into(), "next".into())), "{edges:?}");
        assert_eq!(edges.len(), 3, "{edges:?}");
        assert_eq!(f["edges"][0]["label"], format!("#{t1} 이어받음"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn web_task_edit_and_move() {
        let (db, path) = db("web");
        let id = db.add_task(SID, "일", "haiku", None, None, None).unwrap();
        db.web_task(&json!({ "id": id, "tag": "문서" }), &|_| false).unwrap();
        assert_eq!(db.saved_tasks(SID)[0]["source"], "human");
        assert_eq!(db.web_task(&json!({ "id": id, "tag": "없는태그" }), &|_| false).unwrap_err(), "작업 또는 분류 확인");
        let to = "99999999-2222-3333-4444-555555555555";
        assert!(db.web_task(&json!({ "id": id, "to": to }), &|_| false).is_err());
        db.web_task(&json!({ "id": id, "to": to }), &|_| true).unwrap();
        assert_eq!(db.saved_tasks(to).len(), 1);
        // 남은 작업: 옮긴 todo 가 보이고, 숨긴 프로젝트의 todo 는 빠진다
        assert_eq!(db.todo().as_array().unwrap().len(), 1);
        let p = db.agent_project(&json!({ "name": "숨길 것", "done_when": "x" })).unwrap();
        db.add_task(to, "숨긴 일", "agent", None, None, Some(p)).unwrap();
        assert_eq!(db.todo().as_array().unwrap().len(), 2);
        db.save_project(&json!({ "id": p, "hidden": true })).unwrap();
        assert_eq!(db.todo().as_array().unwrap().len(), 1);
        db.set_title(to, "  내 제목 ").unwrap();
        assert_eq!(db.my_title(to).as_deref(), Some("내 제목"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn board_puts_tasks_in_columns() {
        let (db, path) = db("board");
        let other = "bbbbbbbb-2222-3333-4444-555555555555";
        let old = db.add_task(SID, "예전 남은 일", "agent", None, None, None).unwrap();
        let now = db.add_task(SID, "지금 하는 일", "agent", None, None, None).unwrap();
        let left = db.add_task(other, "끝난 세션의 남은 일", "agent", None, None, None).unwrap();
        let stop = db.add_task(other, "멈춘 일", "agent", None, None, None).unwrap();
        let fin = db.add_task(other, "끝낸 일", "agent", None, None, None).unwrap();
        let gone = db.add_task(other, "오래전에 끝낸 일", "agent", None, None, None).unwrap();
        let asg = db.add_task(other, "맡긴 일", "agent", None, None, None).unwrap();
        db.web_task(&json!({ "id": stop, "status": "stopped", "note": " 결정 필요 " }), &|_| false).unwrap();
        db.web_task(&json!({ "id": fin, "status": "done", "note": "됐음" }), &|_| false).unwrap();
        db.web_task(&json!({ "id": gone, "status": "done" }), &|_| false).unwrap();
        let c = db.conn();
        c.execute("UPDATE session_tasks SET updated_at = '2020-01-01T00:00:00+00:00' WHERE id = ?1", params![gone]).unwrap();
        c.execute(
            "INSERT INTO assignments (task_id, mode, power, folder, state, rounds, created_at, updated_at) VALUES (?1, 'fresh', 'edit', '/tmp', 'review', 1, 0, 0)",
            params![asg],
        )
        .unwrap();
        drop(c);
        // SID 만 살아 있다: 그 세션의 가장 최근 일만 하는 중
        let b = db.board(7, &|sid| sid == SID);
        let col = |id: i64| b["tasks"].as_array().unwrap().iter().find(|t| t["id"] == id).map(|t| t["col"].as_str().unwrap().to_string());
        assert_eq!(col(old).as_deref(), Some("todo"));
        assert_eq!(col(now).as_deref(), Some("doing"));
        // 남은 일 형식을 적어 두면 나중에 할 일이라 남은 일 칸
        db.web_task(&json!({ "id": now, "brief": "## 왜\n나중에" }), &|_| false).unwrap();
        let b2 = db.board(7, &|sid| sid == SID);
        assert_eq!(b2["tasks"].as_array().unwrap().iter().find(|t| t["id"] == now).unwrap()["col"], "todo");
        assert_eq!(col(left).as_deref(), Some("todo"));
        assert_eq!(col(stop).as_deref(), Some("stopped"));
        assert_eq!(col(fin).as_deref(), Some("done"));
        assert_eq!(col(gone), None, "기간 밖 완료는 빠진다");
        assert_eq!(col(asg).as_deref(), Some("review"));
        let t = b["tasks"].as_array().unwrap().iter().find(|t| t["id"] == stop).unwrap().clone();
        assert_eq!(t["note"], "결정 필요");
        assert_eq!(b["days"], 7);
        assert_eq!(db.board(9999, &|_| false)["days"], 365);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn brief_is_saved_edited_and_hinted() {
        let (db, path) = db("brief");
        let text = "## 왜\n이유\n## 할 일\n1. 하기\n## 완료 조건\n- [ ] 됨\n## 지금 상태\n시작 안 함\n## 참고\n#1";
        let id = op(&db, json!({ "op": "start", "text": "미룬 일", "brief": text })).unwrap()["id"].as_i64().unwrap();
        assert_eq!(db.saved_tasks(SID)[0]["brief"], text);
        // 형식이 있으면 멈춰도 알림 없음
        let u = op(&db, json!({ "op": "update", "id": id, "status": "stopped", "note": "결정 필요" })).unwrap();
        assert!(u.get("hint").is_none(), "{u}");
        // 화면에서 고치기, 빈 글이면 지우기
        db.web_task(&json!({ "id": id, "brief": "## 왜\r\n바뀜 " }), &|_| false).unwrap();
        assert_eq!(db.saved_tasks(SID)[0]["brief"], "## 왜\n바뀜");
        db.web_task(&json!({ "id": id, "brief": "  " }), &|_| false).unwrap();
        assert!(db.saved_tasks(SID)[0]["brief"].is_null());
        // 형식 없이 멈추면 채우라는 알림
        let u = op(&db, json!({ "op": "update", "id": id, "status": "stopped", "note": "x" })).unwrap();
        assert!(u["hint"].as_str().unwrap().contains("규칙 11"), "{u}");
        // 기록 도구로 고칠 수도 있다
        op(&db, json!({ "op": "update", "id": id, "status": "todo", "brief": "## 왜\n다시" })).unwrap();
        assert_eq!(db.saved_tasks(SID)[0]["brief"], "## 왜\n다시");
        // 다른 세션에 요청한 일: 그 세션이 살아 있는 동안 하는 중
        db.add_task(SID, "나중 일", "agent", None, None, None).unwrap();
        let other = "bbbbbbbb-2222-3333-4444-555555555555";
        db.conn()
            .execute("INSERT INTO requests (task_id, sid, bg_id, folder, kind, created_at) VALUES (?1, ?2, 'bg1', '/tmp', 'copy', 0)", params![id, other])
            .unwrap();
        let find = |b: &Value| b["tasks"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
        let t = find(&db.board(7, &|s| s == other));
        assert_eq!((t["col"].as_str(), t["req_bg"].as_str(), t["req_live"].as_bool()), (Some("doing"), Some("bg1"), Some(true)));
        assert_eq!(t["brief"], "## 왜\n다시");
        assert_eq!(find(&db.board(7, &|_| false))["col"], "todo");
        let _ = std::fs::remove_file(&path);
    }
}
