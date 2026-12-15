//! 작업 기록 도구(MCP). Claude Code 가 세션마다 하나씩 띄우고, 표준 입출력으로 JSON-RPC 를 한 줄씩 주고받는다.
//!
//! - 도구 이름·설명·규칙 문구는 기존 hudson-fleet(0.5.73)에서 뽑은 `mcp_tools.json` 을 바탕으로, 남은 일 형식(brief, 규칙 11)을 더했다.
//!   다만 도구 이름은 플러그인 없이 MCP 서버 `hudson-fleet` 으로 등록하므로 `mcp__hudson-fleet__*` 다 ([MCP 연결], mcp_link.rs).
//! - 작업 기록은 DB 를 직접 열지 않고 앱 서버(/api/agent-task)로 보낸다. 앱 비밀 값(기록 폴더의 secret)을 X-HF-Key 머리글로 붙인다.
//!   앱에 닿지 않으면 다시 켜지는 중(업데이트 등)일 수 있어 20초까지 다시 해 본다. 그래도 안 되면 쓰는 기록은 들고 있다가(기록 폴더 outbox/mcp-<pid>.jsonl)
//!   3초마다 다시 보내 본다 (다음 도구 부르기를 기다리지 않는다). 2분 넘게 닿지 않을 때만 한 번 "앱을 켜 달라고 알려 달라" 고 돌려준다. task_start·project_save·resource_save 는 임시 번호(음수)를 주고, 보낼 때 그 번호를 쓰는 칸(id·project)을
//!   진짜 번호로 바꿔 둔다. 이 MCP 가 먼저 끝나면 앱이 켜질 때 넣는다.
//! - 세션 id 는 부를 때마다 찾는다 (/clear 로 바뀔 수 있음): 부모 프로세스를 따라 올라가며 ~/.claude/sessions/<pid>.json,
//!   없으면 CLAUDE_CODE_SESSION_ID (claude --teleport 로 옮겨 온 세션은 파일이 없다).
//! - 앱이 띄운 Codex·Antigravity 도 이 도구를 다 쓴다 (작업 기록·프로젝트·도우미). 세션 id 는 앱이 붙인 앱 터미널 세션 번호(HUDSON_FLEET_MCP_SID):
//!   Codex 는 앱이 `-c mcp_servers.hudson-fleet.*` 로 넘기는 env 로, Antigravity 는 agy 전역 MCP 설정(~/.gemini/config/mcp_config.json)에
//!   등록해 두고 앱이 agy 를 띄울 때 그 환경 변수를 주면 agy 가 MCP 서버에 그대로 넘긴다.
//!   앱 밖에서 켠 agy 는 세션 번호가 없어 도구를 보이지 않는다.
//! - 도우미 도구(helper_*)는 앱이 도우미 터미널에 입력해야 해서 앱 서버(127.0.0.1:포트)에 묻는다. 앱이 꺼져 있으면 쓸 수 없다.

use crate::Config;
use fleet_core::{job::expand, records::py_json};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::OnceLock,
};

/// 기록 폴더 (앱 비밀 값 파일·보낼 함). 훅처럼 run 없이 부르면 환경 값으로
static DATA: OnceLock<PathBuf> = OnceLock::new();

fn data_dir() -> PathBuf {
    DATA.get().cloned().unwrap_or_else(|| Config::from_env().data_dir)
}

const TOOLS: &str = include_str!("mcp_tools.json");

/// 앱 밖에서 켠 agy 에 주는 말 (도구 없음)
const OUTSIDE_AGY: &str = "hudson-fleet 작업 기록 도구는 hudson-fleet 앱에서 연 Antigravity 세션에서만 써요. 이 세션에서는 쓸 도구가 없어요.";

/// 이 MCP 를 띄운 프로세스가 Antigravity CLI(agy, 실행 파일 이름 antigravity·agy)인지
fn parent_is_agy() -> bool {
    #[cfg(unix)]
    let ppid = std::os::unix::process::parent_id();
    #[cfg(not(unix))]
    let ppid = 0u32;
    let Ok(o) = Command::new("ps").args(["-o", "comm=", "-p", &ppid.to_string()]).output() else { return false };
    let comm = String::from_utf8_lossy(&o.stdout).trim().to_string();
    let name = comm.rsplit('/').next().unwrap_or("");
    name == "antigravity" || name == "agy"
}

/// 세션을 못 찾았을 때의 말
fn no_session() -> String {
    if parent_is_agy() { "hudson-fleet 앱에서 연 Antigravity 세션에서만 작업을 기록해요".into() } else { "Claude Code 세션을 찾지 못했습니다".into() }
}

/// 표준 입력이 닫힐 때까지 요청에 답한다.
pub fn run(cfg: &Config) -> ExitCode {
    let spec: Value = match serde_json::from_str(TOOLS) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("mcp_tools.json 을 읽지 못했습니다: {e}");
            return ExitCode::FAILURE;
        }
    };
    // 앱 밖에서 켠 Antigravity(agy): 전역 설정으로 이 MCP 가 뜨지만 앱 세션 번호가 없어 기록할 곳이 없다 → 도구를 보이지 않는다
    let outside_agy = std::env::var_os("HUDSON_FLEET_MCP_SID").is_none() && parent_is_agy();
    let tools: Value = if outside_agy { json!([]) } else { spec["tools"].clone() };
    let instructions: Value = if outside_agy { json!(OUTSIDE_AGY) } else { spec["instructions"].clone() };
    // 이 세션에 연결된 도우미 (세션이 시작될 때 기준): 규칙 글과 helper_ask 설명에 덧붙여 Claude 가 helper_list 없이도 바로 알게 한다.
    // 앱이 꺼져 있거나 세션을 못 찾거나 도우미가 없으면 덧붙이지 않는다 (그 뒤에 연결한 것은 [도우미 알림] 훅이 말할 때마다 알린다)
    let note = my_session().and_then(|sid| helpers_note(cfg.port, &sid));
    if let Ok(path) = std::env::var("HUDSON_FLEET_MCP_DEBUG") {
        let _ = std::fs::write(path, format!("sid={:?}\nnote={:?}\n", my_session(), note));
    }
    let (instructions, tools) = with_helpers_note(instructions, tools, note.as_deref());
    let _ = DATA.set(cfg.data_dir.clone());
    let outbox = std::sync::Arc::new(std::sync::Mutex::new(Outbox::new(&cfg.data_dir)));
    // 들고 있는 기록은 3초마다 다시 보내 본다 (세션이 쉬는 동안에도 앱이 켜지면 바로 대시보드에 보이게)
    {
        let (outbox, port) = (outbox.clone(), cfg.port);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(FLUSH_EVERY);
                let mut ob = outbox.lock().unwrap_or_else(|e| e.into_inner());
                if !ob.items.is_empty() && ob.flush(port) {
                    ob.reached();
                }
            }
        });
    }
    let stdin = std::io::stdin();
    // 답은 여러 스레드가 쓴다 (도우미를 기다리는 동안에도 다른 도구 부르기가 막히지 않게)
    let out = std::sync::Arc::new(std::sync::Mutex::new(std::io::stdout()));
    let cancelled: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>> = Default::default();
    let send = |out: &std::sync::Mutex<std::io::Stdout>, reply: &Value| -> bool {
        let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(o, "{reply}").and_then(|_| o.flush()).is_ok()
    };
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(m) = msg.as_object() else { continue }; // 묶음 요청은 받지 않는다
        let id = m.get("id").cloned().unwrap_or(Value::Null);
        let method = m.get("method").and_then(Value::as_str).unwrap_or("");
        let params = m.get("params").cloned().unwrap_or_else(|| json!({}));
        if id.is_null() {
            // 알림에는 답하지 않는다. 사람이 Esc 로 멈춘 도구 부르기는 끝나도 답을 보내지 않는다 (도우미는 하던 일을 이어 하고, helper_wait 로 다시 받을 수 있다)
            if method == "notifications/cancelled" {
                if let Some(r) = params.get("requestId") {
                    cancelled.lock().unwrap_or_else(|e| e.into_inner()).insert(r.to_string());
                }
            }
            continue;
        }
        // 도우미 부탁·기다리기는 몇 분 걸린다: 따로 돌려 그동안 task_start 같은 다른 부르기가 바로 답하게
        let tool = params.get("name").and_then(Value::as_str).unwrap_or("");
        if method == "tools/call" && matches!(tool, "helper_ask" | "helper_wait") {
            let (out, cancelled, port) = (out.clone(), cancelled.clone(), cfg.port);
            std::thread::spawn(move || {
                let (text, is_error) = helper_entry(port, &params);
                if cancelled.lock().unwrap_or_else(|e| e.into_inner()).remove(&id.to_string()) {
                    return;
                }
                send(&out, &ok(&id, json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })));
            });
            continue;
        }
        let reply = match method {
            "initialize" => ok(&id, json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or_else(|| json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "instructions": instructions,
                "serverInfo": { "name": "hudson-fleet", "version": fleet_core::VERSION },
            })),
            "tools/list" => ok(&id, json!({ "tools": tools })),
            "tools/call" => {
                let (text, is_error) = call(&outbox, cfg.port, &params);
                ok(&id, json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
            }
            "ping" => ok(&id, json!({})),
            _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("method not found: {method}") } }),
        };
        if !send(&out, &reply) {
            break;
        }
    }
    ExitCode::SUCCESS
}

fn ok(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// 도우미 도구 하나 (따로 도는 스레드에서도 부른다)
fn helper_entry(port: u16, p: &Value) -> (String, bool) {
    let Some(sid) = my_session() else {
        return (no_session(), true);
    };
    let name = p.get("name").and_then(Value::as_str).unwrap_or("");
    let args = p.get("arguments").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
    helper_call(port, &sid, name, &args)
}

/// 앱에 닿지 않을 때 이만큼(초) 다시 해 본 뒤에 들고 있는다 (앱이 업데이트로 잠깐 다시 켜지는 동안). 시험에서는 HUDSON_FLEET_MCP_RETRY_SECS
const RETRY_SECS: u64 = 20;
/// 들고 있는 기록을 다시 보내 보는 간격
const FLUSH_EVERY: std::time::Duration = std::time::Duration::from_secs(3);
/// 이만큼 넘게 앱에 닿지 않으면 그때 한 번 사용자에게 앱을 켜 달라고 알리게 한다
const ASK_AFTER: std::time::Duration = std::time::Duration::from_secs(120);

fn retry_window() -> std::time::Duration {
    let secs = std::env::var("HUDSON_FLEET_MCP_RETRY_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(RETRY_SECS);
    std::time::Duration::from_secs(secs)
}

/// 앱에 닿지 않을 때 들고 있는 작업 기록 (이 MCP 가 끝날 때까지 메모리에, 끝나도 앱이 넣게 파일에도)
struct Outbox {
    file: PathBuf,
    /// 보낼 것들, 차례대로: {payload, temp}
    items: Vec<Value>,
    /// 임시 번호(음수) → 앱이 준 진짜 번호
    map: HashMap<i64, i64>,
    next: i64,
    /// 다시 해 봐도 앱에 닿지 않기 시작한 때 (닿으면 None). 이때는 다시 해 보지 않고 바로 들고 있는다
    down_since: Option<std::time::Instant>,
    /// 이번에 닿지 않는 동안 "앱을 켜 달라고 알려 달라" 를 이미 돌려줬나 (한 번만)
    told: bool,
}

impl Outbox {
    fn new(data: &Path) -> Self {
        Self {
            file: data.join("outbox").join(format!("mcp-{}.jsonl", std::process::id())),
            items: Vec::new(),
            map: HashMap::new(),
            next: -1,
            down_since: None,
            told: false,
        }
    }

    /// 앱이 답했다 (다음에 닿지 않으면 다시 해 보고, 오래가면 다시 알린다)
    fn reached(&mut self) {
        self.down_since = None;
        self.told = false;
    }

    /// 들고 있던 것을 먼저 보내고(차례를 지키려고) 이것을 보낸다. 들고 있던 것을 다 못 보냈으면 이것도 못 보낸 것으로
    fn send(&mut self, port: u16, payload: &mut Value) -> Result<Value, Fail> {
        if !self.items.is_empty() && !self.flush(port) {
            return Err(Fail::Down);
        }
        remap(&self.map, payload);
        app_try(port, "POST", "/api/agent-task", Some(payload), 30)
    }

    fn save(&self) {
        if self.items.is_empty() {
            let _ = std::fs::remove_file(&self.file);
            return;
        }
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text: String = self.items.iter().map(|i| format!("{i}\n")).collect();
        let tmp = self.file.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }

    /// 들고 있던 것을 차례로 보낸다. 다 보냈으면 true, 앱이 아직 꺼져 있으면 false
    fn flush(&mut self, port: u16) -> bool {
        while let Some(item) = self.items.first().cloned() {
            let mut payload = item["payload"].clone();
            remap(&self.map, &mut payload);
            // 임시 번호의 프로젝트를 넣지 못했으면(앱이 거절) 작업은 프로젝트 없이라도 넣는다
            if payload["project"].as_i64().is_some_and(|p| p < 0) {
                payload["project"] = Value::Null;
            }
            match app_try(port, "POST", "/api/agent-task", Some(&payload), 30) {
                Ok(r) => {
                    if let (Some(t), Some(id)) = (item["temp"].as_i64(), r["id"].as_i64()) {
                        self.map.insert(t, id);
                    }
                    self.items.remove(0);
                    // 남은 것의 임시 번호도 바로 바꿔 둔다: 보내다 앱이 다시 꺼진 채 이 MCP 가 먼저 끝나면 앱이 파일에서 넣는데, 앱은 이 번호를 모른다
                    for it in &mut self.items {
                        remap(&self.map, &mut it["payload"]);
                    }
                }
                Err(Fail::Down) => {
                    self.save();
                    return false;
                }
                Err(Fail::Said(e)) => {
                    // 넣을 수 없는 기록(없는 번호 등)은 버리고 다음으로
                    eprintln!("들고 있던 기록 하나를 넣지 못함: {e}");
                    self.items.remove(0);
                }
            }
        }
        self.save();
        true
    }

    /// 앱에 닿지 않을 때: 쓰는 기록은 들고 있고(저절로 보낸다), 읽는 것은 못 한다고 돌려준다.
    /// 잠깐(업데이트로 다시 켜지는 동안 등)이면 들고 있다고만 하고, ASK_AFTER 넘게 닿지 않으면 그때 한 번 앱을 켜 달라고 사용자에게 알리게 한다
    fn hold(&mut self, name: &str, op: &str, payload: Value) -> (String, bool) {
        let long = self.down_since.is_some_and(|t| t.elapsed() >= ASK_AFTER);
        let ask = if long && !self.told {
            self.told = true;
            "\n\nhudson-fleet 앱이 2분 넘게 꺼져 있어요. 사용자에게 hudson-fleet 앱을 켜 달라고 한 번만 알려 주세요 (작업 기록은 들고 있다가 앱이 켜지면 저절로 넣어요)."
        } else {
            ""
        };
        let writes = matches!(op, "start" | "update" | "project_archive" | "project_folder" | "project_save" | "resource_save");
        if !writes {
            return (format!("hudson-fleet 앱에 잠시 닿지 않아 {name} 을(를) 읽지 못했어요. 조금 뒤 다시 불러 보세요.{ask}"), true);
        }
        let temp = (op == "start" || op == "resource_save" || (op == "project_save" && payload["id"].is_null())).then(|| {
            let t = self.next;
            self.next -= 1;
            t
        });
        self.items.push(json!({ "payload": payload, "temp": temp }));
        self.save();
        const LATER: &str = "앱이 다시 켜지면 저절로 넣으니 그대로 이어서 일하면 돼요.";
        let text = match temp {
            Some(t) if op == "start" => format!("{{\"id\": {t}}}\n\n앱에 잠시 닿지 않아 임시 번호 {t} 로 받아 두었어요. 이 번호로 task_update 하면 돼요. {LATER}"),
            Some(t) => format!("{{\"id\": {t}}}\n\n앱에 잠시 닿지 않아 기록을 들고 있어요. {LATER}"),
            None => format!("앱에 잠시 닿지 않아 기록을 들고 있어요. {LATER}"),
        };
        (format!("{text}{ask}"), false)
    }
}

/// 임시 번호(음수)를 앱이 준 진짜 번호로 (이미 보낸 것만): 작업·프로젝트 번호(id)와,
/// task_start·task_update·resource_save 가 붙는 프로젝트(project: 앱이 꺼진 동안 project_save 로 만든 것)
fn remap(map: &HashMap<i64, i64>, payload: &mut Value) {
    for k in ["id", "project"] {
        if let Some(real) = payload[k].as_i64().filter(|i| *i < 0).and_then(|t| map.get(&t)) {
            payload[k] = json!(real);
        }
    }
}

/// 도구 하나를 부른다: (돌려줄 글, 오류인지)
fn call(outbox: &std::sync::Mutex<Outbox>, port: u16, p: &Value) -> (String, bool) {
    let name = p.get("name").and_then(Value::as_str).unwrap_or("");
    if name.starts_with("helper_") {
        return helper_entry(port, p);
    }
    let Some(sid) = my_session() else {
        return (no_session(), true);
    };
    let args = p.get("arguments").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
    let (op, keys): (&str, &[&str]) = match name {
        "task_start" => ("start", &["text", "tag", "details", "project", "brief"]),
        "task_update" => ("update", &["id", "status", "note", "details", "project", "flow", "brief"]),
        "task_list" => ("list", &["id", "all"]),
        "project_list" => ("projects", &[]),
        "project_archive" => ("project_archive", &["id"]),
        "resource_save" => ("resource_save", &["title", "summary", "body", "project", "area"]),
        "resource_search" => ("resource_search", &["query"]),
        "project_history" => ("project_history", &["id"]),
        "project_save" => ("project_save", &["id", "name", "done_when", "folder", "area"]),
        "project_folder" => ("project_folder", &["id", "folder"]),
        _ => return (format!("없는 도구: {name}"), true),
    };
    let mut payload = json!({ "op": op, "sid": sid });
    for k in keys {
        payload[*k] = args.get(*k).cloned().unwrap_or(Value::Null);
    }
    let mut outbox = outbox.lock().unwrap_or_else(|e| e.into_inner());
    let mut answer = outbox.send(port, &mut payload);
    // 앱에 닿지 않으면 다시 켜지는 중일 수 있어 잠시 다시 해 본다 (이미 닿지 않는 중이면 기다리지 않고 바로 들고 있는다)
    if matches!(answer, Err(Fail::Down)) && outbox.down_since.is_none() {
        let end = std::time::Instant::now() + retry_window();
        while matches!(answer, Err(Fail::Down)) && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(500));
            answer = outbox.send(port, &mut payload);
        }
    }
    if matches!(answer, Err(Fail::Down)) {
        outbox.down_since.get_or_insert_with(std::time::Instant::now);
    } else {
        outbox.reached();
    }
    match answer {
        Err(Fail::Down) => outbox.hold(name, op, payload),
        Err(Fail::Said(e)) => (e, true),
        Ok(r) => {
            let text = match name {
                "task_update" => {
                    let open = r.get("open").and_then(Value::as_array).filter(|o| !o.is_empty());
                    match (open, r.get("hint")) {
                        (None, None) => "기록했습니다".into(),
                        (open, hint) => {
                            let mut o = json!({ "ok": true });
                            if let Some(open) = open {
                                o["open"] = json!(open);
                                if let Some(more) = r.get("open_more") {
                                    o["open_more"] = more.clone();
                                }
                                o["open_hint"] = r["open_hint"].clone();
                            }
                            if let Some(h) = hint {
                                o["hint"] = h.clone();
                            }
                            py_json(&o)
                        }
                    }
                }
                // 한 줄(id)이면 그 줄, 아니면 목록과 안내 (예전 앱은 {tasks} 만 준다)
                "task_list" => py_json(r.get("task").unwrap_or(&r)),
                "resource_search" => py_json(&r["resources"]),
                "project_archive" => "보관했습니다".into(),
                "project_folder" => "적었습니다".into(),
                "resource_save" | "project_save" => py_json(&json!({ "id": r["id"] })),
                _ => py_json(&r), // task_start, project_list, project_history
            };
            (text, false)
        }
    }
}

// ── 도우미 도구: 앱 서버에 묻는다 ──

const STATUS: [(&str, &str); 7] = [
    ("queued", "차례를 기다리는 중"),
    ("starting", "도우미를 띄우는 중"),
    ("sent", "도우미에게 보냄"),
    ("working", "도우미가 일하는 중"),
    ("waiting", "도우미가 사람의 답(허락·폴더 믿기)을 기다리는 중"),
    ("done", "끝남"),
    ("offline", "다른 Mac 에 닿지 않아 다시 이어 보는 중"),
];

fn helper_call(port: u16, sid: &str, name: &str, a: &Value) -> (String, bool) {
    let wait = a["wait_seconds"].as_u64().unwrap_or(300).clamp(5, 600);
    let r = match name {
        "helper_list" => app_http(port, "GET", &format!("/api/helpers?sid={sid}"), None, 30).map(|v| (helper_list_text(&v), false)),
        "helper_ask" => app_http(port, "POST", "/api/helper/ask", Some(&json!({ "owner": sid, "role": a["role"], "message": a["message"], "fresh": a["fresh"].as_bool().unwrap_or(false), "files": a["files"].as_array().cloned().unwrap_or_default() })), 30)
            .and_then(|v| v["id"].as_u64().ok_or_else(|| "부탁 번호를 받지 못했어요".to_string()))
            .and_then(|id| helper_wait(port, sid, id, wait)),
        "helper_wait" => match a["id"].as_u64() {
            Some(id) => helper_wait(port, sid, id, wait),
            None => Err("id (부탁 번호) 가 없어요".into()),
        },
        _ => Err(format!("없는 도구: {name}")),
    };
    r.unwrap_or_else(|e| (e, true))
}

/// 이 세션에 연결된 도우미를 Claude 에게 알리는 글 (세션 시작 때의 규칙·도구 설명, 말할 때마다의 [도우미 알림] 훅).
/// 도우미가 없거나 앱이 꺼져 있으면 None
pub(crate) fn helpers_note(port: u16, sid: &str) -> Option<String> {
    let v = app_http(port, "GET", &format!("/api/helpers?sid={sid}"), None, 2).ok()?;
    helpers_note_text(&v)
}

/// 도우미 알림 글 (helper::view 의 결과에서). 세션 시작 때·[도우미 알림] 훅·task_start 답에 같이 쓴다
pub(crate) fn helpers_note_text(v: &Value) -> Option<String> {
    let links = v["links"].as_array().filter(|l| !l.is_empty())?;
    let list: Vec<String> = links
        .iter()
        .map(|l| {
            let who = l["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("도우미 세션");
            let state = if !l["peer"].is_null() { "다른 Mac 에서 처리" } else if l["alive"].as_bool() == Some(true) { "열려 있음" } else { "꺼져 있으면 부탁할 때 띄움" };
            let job = l["desc"].as_str().filter(|d| !d.is_empty()).map(|d| format!(" — 맡는 일: {d}")).unwrap_or_default();
            format!("role \"{}\" → {who} ({}, {state}){job}", l["role"].as_str().unwrap_or(""), l["agent"].as_str().unwrap_or("codex"))
        })
        .collect();
    // 다른 Mac 의 도우미는 이 Mac 의 파일을 보지 못한다 (그 Mac 의 폴더에서 돈다)
    let remote = if links.iter().any(|l| !l["peer"].is_null()) { " 다른 Mac 에서 처리하는 도우미는 이 Mac 의 파일을 볼 수 없으니, 읽어야 할 파일은 helper_ask 의 files 로 붙이고(그 Mac 으로 전달됨) 필요한 내용(조건·맥락)은 부탁 글에 담는다. 그 도우미가 돌려준 파일은 이 Mac 에 받아 두고 경로를 알려 준다." } else { "" };
    Some(format!(
        "이 세션에 연결된 도우미가 있다: {}. 그 역할에 맞는 일(예: 그림 그리기는 그림 도우미)은 mcp__hudson-fleet__helper_ask 로 그 도우미에게 맡기고, 돌아온 답·파일 경로로 이어서 일한다. 도우미는 이 대화를 모르니 부탁에 필요한 것을 다 적는다.{remote}",
        list.join("; ")
    ))
}

/// 세션 시작 때 받은 도우미 글을 규칙 끝과 helper_ask 설명 끝에 덧붙인다
fn with_helpers_note(instructions: Value, mut tools: Value, note: Option<&str>) -> (Value, Value) {
    let Some(n) = note else { return (instructions, tools) };
    let instructions = json!(format!("{}\n\n지금 이 세션에 연결된 도우미 (hudson-fleet 앱): {n}", instructions.as_str().unwrap_or("")));
    if let Some(t) = tools.as_array_mut().and_then(|a| a.iter_mut().find(|t| t["name"] == "helper_ask")) {
        let d = t["description"].as_str().unwrap_or("").to_string();
        t["description"] = json!(format!("{d}\n\n{n}"));
    }
    (instructions, tools)
}

fn helper_list_text(v: &Value) -> String {
    let links = v["links"].as_array().cloned().unwrap_or_default();
    if links.is_empty() {
        return "이 세션에 연결된 도우미가 없어요. 사용자가 hudson-fleet 앱의 세션 위쪽 [+ 도우미 연결] 로 연결할 수 있어요.".into();
    }
    let lines: Vec<String> = links
        .iter()
        .map(|l| {
            let who = l["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("도우미 세션");
            let state = if l["alive"].as_bool() == Some(true) {
                match l["group"].as_str() {
                    Some("work") => "일하는 중",
                    Some("wait") => "사람의 답을 기다리는 중",
                    _ => "쉬는 중",
                }
            } else if l["preset"].is_string() {
                "꺼져 있음 (부탁하면 프리셋으로 띄움)"
            } else {
                "꺼져 있음"
            };
            if l["auto"].as_bool() == Some(true) {
                // 하위 프리셋: 맡는 일과 띄우는 방식
                let how = if l["run"] == "background" {
                    "뒤에서 화면 없이 돌고 답만 돌려줌 · 부탁마다 새로 (지난 부탁을 기억 못 함)".to_string()
                } else {
                    let life = if l["once"].as_bool() == Some(true) { "일회성: 부탁 하나를 마치면 닫힘, 다음 부탁은 새 세션" } else { "지속: 이 세션이 끝날 때까지 남아 지난 부탁의 맥락을 이어 씀" };
                    format!("보이는 세션{} · {life}", if l["workspace"].as_bool() == Some(true) { " · 저장소 복사본에서" } else { "" })
                };
                let state = if l["alive"].as_bool() == Some(true) { state } else { "부탁하면 띄움" };
                let desc = l["desc"].as_str().filter(|d| !d.is_empty()).map(|d| format!(" — 맡는 일: {d}")).unwrap_or_default();
                return format!("- role \"{}\": 띄우는 도우미 ({}, {how}, {state}){desc}", l["role"].as_str().unwrap_or(""), l["agent"].as_str().unwrap_or("claude"));
            }
            format!("- role \"{}\": {} ({}, {})", l["role"].as_str().unwrap_or(""), who, l["agent"].as_str().unwrap_or("codex"), state)
        })
        .collect();
    let mut out = format!("연결된 도우미:\n{}", lines.join("\n"));
    if links.iter().any(|l| l["auto"].as_bool() == Some(true)) {
        out.push_str("\n\n띄우는 도우미는 이 세션의 일 가운데 그 역할에 맞는 부분을 helper_ask 로 맡기는 하위 세션이에요. 맡길 때는 무엇을 어디까지 해서 무엇을 돌려줘야 하는지 분명히 적고, 여러 하위에 동시에 맡긴 뒤 helper_wait 로 모아 받을 수 있어요. 대화를 이어 가는 도우미라도 앞 부탁과 상관없는 일이면 helper_ask 의 fresh: true 로 새로 시작하게 할 수 있어요.");
    }
    out
}

/// 부탁이 끝날 때까지 (길어야 wait 초) 기다렸다가 답을 글로 → (글, 오류인지)
fn helper_wait(port: u16, sid: &str, id: u64, wait: u64) -> Result<(String, bool), String> {
    // 앱이 다시 켜지는 동안(업데이트 등) 끊기면 잠시 기다렸다 남은 시간만큼 이어서 묻는다 (부탁은 앱이 적어 두어 다시 켜져도 이어진다)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(wait);
    let give_up = end + std::time::Duration::from_secs(APP_BACK_SECS);
    let a = loop {
        let left = end.saturating_duration_since(std::time::Instant::now()).as_secs().max(1);
        match app_try(port, "GET", &format!("/api/helper/request?id={id}&wait={left}&sid={sid}"), None, left + 30) {
            Ok(v) => break v,
            Err(Fail::Said(e)) if !e.starts_with("앱의 답을") => return Err(e),
            Err(_) if std::time::Instant::now() < give_up => std::thread::sleep(std::time::Duration::from_secs(2)),
            Err(Fail::Down) => return Err(APP_DOWN.to_string()),
            Err(Fail::Said(e)) => return Err(e),
        }
    };
    let role = a["role"].as_str().unwrap_or("");
    Ok(match a["status"].as_str().unwrap_or("") {
        "done" => {
            let mut text = format!("도우미 \"{role}\" 의 답 (부탁 #{id}):\n{}", a["answer"].as_str().unwrap_or(""));
            let images: Vec<&str> = a["images"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if !images.is_empty() {
                text.push_str(&format!("\n\n도우미가 만든 그림 파일:\n{}", images.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")));
            }
            let outputs: Vec<&str> = a["outputs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if !outputs.is_empty() {
                text.push_str(&format!("\n\n도우미가 돌려준 파일 (이 Mac 에 받아 둠):\n{}", outputs.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")));
            }
            (text, false)
        }
        "failed" => (format!("도우미 \"{role}\" 에게 맡긴 부탁 #{id} 가 실패했어요: {}", a["error"].as_str().unwrap_or("")), true),
        "cancelled" => (format!("사용자가 도우미 \"{role}\" 에게 맡긴 부탁 #{id} 를 취소했어요"), true),
        s => {
            let label = STATUS.iter().find(|(k, _)| *k == s).map(|(_, l)| *l).unwrap_or(s);
            let why = a["note"].as_str().filter(|n| !n.is_empty()).map(|n| format!(" — {n}")).unwrap_or_default();
            (format!("부탁 #{id} 는 아직 {label}{why} (도우미 \"{role}\"). helper_wait 에 id {id} 를 주어 이어서 기다려요."), false)
        }
    })
}

/// 도우미 부탁을 기다리다 앱이 꺼지면(다시 켜지는 중) 이만큼(초) 더 기다려 본다
const APP_BACK_SECS: u64 = 120;
const APP_DOWN: &str = "hudson-fleet 앱이 켜져 있지 않아 도우미에게 맡길 수 없어요";

/// 앱 서버에 묻기가 안 된 까닭: 앱이 꺼져 있음(연결 안 됨) · 앱이 거절함(그 말)
enum Fail {
    Down,
    Said(String),
}

/// 앱 서버에 JSON 으로 묻는다 (도우미 도구용: 앱이 꺼져 있으면 그 말로)
fn app_http(port: u16, method: &str, path: &str, body: Option<&Value>, timeout: u64) -> Result<Value, String> {
    app_try(port, method, path, body, timeout).map_err(|f| match f {
        Fail::Down => "hudson-fleet 앱이 켜져 있지 않아 도우미에게 맡길 수 없어요".to_string(),
        Fail::Said(e) => e,
    })
}

/// 앱 서버에 JSON 으로 묻는다 (127.0.0.1 만, 본문은 JSON, 앱 비밀 값을 머리글로)
fn app_try(port: u16, method: &str, path: &str, body: Option<&Value>, timeout: u64) -> Result<Value, Fail> {
    use std::io::Read;
    use std::net::TcpStream;
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|_| Fail::Down)?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(timeout)));
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let key = fleet_core::secret::read(&data_dir()).map(|k| format!("{}: {k}\r\n", fleet_core::secret::HEADER)).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{key}Connection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|_| Fail::Down)?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(|e| Fail::Said(format!("앱의 답을 받지 못했어요: {e}")))?;
    let at = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or(Fail::Said("앱의 답을 읽지 못했어요".into()))?;
    let head = String::from_utf8_lossy(&buf[..at]).to_ascii_lowercase();
    let rest = &buf[at + 4..];
    let code: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let raw = if head.contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_vec() };
    let body = String::from_utf8_lossy(&raw);
    let v: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({ "error": body.trim() }));
    if !(200..300).contains(&code) {
        return Err(Fail::Said(v["error"].as_str().map(String::from).unwrap_or_else(|| format!("앱이 {code} 로 답했어요"))));
    }
    Ok(v)
}

/// HTTP 조각 전송(chunked) 풀기 (바이트로: 조각 경계가 한글 글자 가운데일 수 있다)
fn dechunk(mut s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = s.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&s[..i]).trim(), 16).unwrap_or(0);
        let rest = &s[i + 2..];
        if n == 0 || rest.len() < n {
            break;
        }
        out.extend_from_slice(&rest[..n]);
        s = rest[n..].strip_prefix(b"\r\n").unwrap_or(&rest[n..]);
    }
    out
}

/// 이 기록 도구를 띄운 Claude Code 세션의 id.
fn my_session() -> Option<String> {
    // 시험에서만 쓰는 값: 정해 둔 세션 id
    if let Ok(sid) = std::env::var("HUDSON_FLEET_MCP_SID") {
        return Some(sid);
    }
    #[cfg(unix)]
    let pid = i64::from(std::os::unix::process::parent_id());
    #[cfg(not(unix))]
    let pid = 0i64;
    session_file_up(&expand("~/.claude/sessions"), pid).or_else(|| std::env::var("CLAUDE_CODE_SESSION_ID").ok().filter(|s| !s.is_empty()))
}

/// pid 부터 부모를 따라 올라가며 세션 파일(<pid>.json)의 sessionId. 파일을 읽지 못하면 그만 (환경 변수로).
/// 예전에 죽은 claude 가 남긴 파일과 번호만 겹친 것(procStart 가 지금 그 번호의 프로세스와 다름)은 건너뛰고 더 위로
fn session_file_up(dir: &Path, mut pid: i64) -> Option<String> {
    while pid > 1 {
        let file = dir.join(format!("{pid}.json"));
        if file.is_file() {
            let v = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())?;
            if same_process(pid, v["procStart"].as_str()) {
                return v["sessionId"].as_str().map(String::from);
            }
        }
        pid = parent_of(pid);
    }
    None
}

/// 세션 파일의 procStart(그 claude 프로세스가 켜진 때, `ps -o lstart` 모양으로 UTC: "Tue Dec  8 01:39:30 2026")가
/// 지금 그 번호의 프로세스와 같은가. 적혀 있지 않거나 모양을 모르거나(다른 판) ps 가 답하지 않으면 같다고 본다
fn same_process(pid: i64, proc_start: Option<&str>) -> bool {
    let Some(want) = proc_start.map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")) else { return true };
    let f: Vec<&str> = want.split(' ').collect();
    let shape = f.len() == 5
        && f[0].len() == 3
        && f[1].len() == 3
        && f[2].parse::<u8>().is_ok()
        && f[3].len() == 8
        && f[3].bytes().filter(|b| *b == b':').count() == 2
        && f[4].parse::<u16>().is_ok();
    if !shape {
        return true;
    }
    // UTC(지금 Claude Code 가 적는 모양)와 이 컴퓨터 시간대 둘 다 견준다
    let seen: Vec<String> = [true, false].iter().filter_map(|utc| lstart(pid, *utc)).collect();
    seen.is_empty() || seen.iter().any(|s| *s == want)
}

/// `ps -o lstart=` (영어 날짜, 빈칸은 하나로)
fn lstart(pid: i64, utc: bool) -> Option<String> {
    let mut c = Command::new("ps");
    c.args(["-o", "lstart=", "-p", &pid.to_string()]).env("LC_ALL", "C");
    if utc {
        c.env("TZ", "UTC");
    }
    let o = c.output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

fn parent_of(pid: i64) -> i64 {
    Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dechunks_bytes_even_inside_a_korean_letter() {
        let word = "그림".as_bytes(); // 6 바이트: 조각을 글자 가운데서 자른다
        let mut body = Vec::new();
        body.extend_from_slice(format!("{:x}\r\n", 4).as_bytes());
        body.extend_from_slice(&word[..4]);
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(format!("{:x}\r\n", 2).as_bytes());
        body.extend_from_slice(&word[4..]);
        body.extend_from_slice(b"\r\n0\r\n\r\n");
        assert_eq!(String::from_utf8(super::dechunk(&body)).unwrap(), "그림");
    }

    /// 한 번만 답하는 가짜 앱: 요청을 받으면 먼저 귀를 닫고(다음 연결은 꺼진 앱처럼 거절) 답한다
    fn answer_once(body: &'static str) -> u16 {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            drop(l);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
        port
    }

    #[test]
    fn rewrites_held_temp_numbers_as_soon_as_the_app_gives_real_ones() {
        let dir = std::env::temp_dir().join(format!("fleet-mcp-remap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 시험 기록 폴더 (앱 비밀 값을 여기서 찾는다)
        let _ = super::DATA.set(dir.clone());
        let mut ob = super::Outbox::new(&dir);
        let sid = "11111111-2222-3333-4444-555555555555";
        // 꺼진 동안: 프로젝트를 만들고(-1), 거기에 작업을 시작하고(-2), 그 작업을 끝냄
        ob.hold("project_save", "project_save", serde_json::json!({ "op": "project_save", "sid": sid, "id": null, "name": "새 프로젝트", "done_when": "x" }));
        ob.hold("task_start", "start", serde_json::json!({ "op": "start", "sid": sid, "text": "일", "tag": "개발", "project": -1 }));
        ob.hold("task_update", "update", serde_json::json!({ "op": "update", "sid": sid, "id": -2, "status": "done", "project": -1 }));
        // 앱이 프로젝트 하나만 받고(7번) 다시 꺼진다
        let port = answer_once(r#"{"id": 7}"#);
        assert!(!ob.flush(port));
        assert_eq!(ob.items.len(), 2);
        // 남은 것은 파일에도 진짜 프로젝트 번호로 (이 MCP 가 먼저 끝나 앱이 파일에서 넣어도 맞게)
        let saved: Vec<serde_json::Value> =
            std::fs::read_to_string(&ob.file).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(saved[0]["payload"]["project"], 7);
        assert_eq!(saved[1]["payload"]["project"], 7);
        assert_eq!(saved[1]["payload"]["id"], -2, "작업은 아직 못 넣었으니 임시 번호 그대로");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asks_for_the_app_only_after_a_long_outage_and_only_once() {
        let dir = std::env::temp_dir().join(format!("fleet-mcp-ask-{}", std::process::id()));
        let mut ob = super::Outbox::new(&dir);
        let start = || serde_json::json!({ "op": "start", "sid": "11111111-2222-3333-4444-555555555555", "text": "일", "tag": "개발" });
        // 잠깐이면 들고 있다고만
        ob.down_since = Some(std::time::Instant::now());
        let (t, e) = ob.hold("task_start", "start", start());
        assert!(!e && t.starts_with("{\"id\": -1}") && t.contains("저절로") && !t.contains("켜 달라고"), "{t}");
        // 2분 넘게 닿지 않으면 한 번만 알리게
        ob.down_since = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(200));
        let (t, _) = ob.hold("task_list", "list", serde_json::json!({}));
        assert!(t.contains("읽지 못했어요") && t.contains("켜 달라고"), "{t}");
        let (t, _) = ob.hold("task_start", "start", start());
        assert!(!t.contains("켜 달라고"), "{t}");
        // 앱에 닿았다가 다시 오래 꺼지면 다시 알린다
        ob.reached();
        ob.down_since = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(200));
        assert!(ob.hold("task_start", "start", start()).0.contains("켜 달라고"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_a_stale_session_file_whose_process_start_differs() {
        let me = i64::from(std::process::id());
        let started = super::lstart(me, true).unwrap();
        assert!(super::same_process(me, Some(&started)));
        // ps 처럼 날짜 앞 빈칸이 둘이어도
        assert!(super::same_process(me, Some(&started.replacen(' ', "  ", 2))));
        assert!(!super::same_process(me, Some("Mon Jan  1 00:00:00 2001")));
        // 적혀 있지 않거나 모양을 모르면 그대로 믿는다
        assert!(super::same_process(me, None));
        assert!(super::same_process(me, Some("2001-01-01T00:00:00Z")));
        // 세션 파일 따라 올라가기: 번호만 겹친 예전 파일은 건너뛴다
        let dir = std::env::temp_dir().join(format!("fleet-mcp-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{me}.json"));
        let sid = "11111111-2222-3333-4444-555555555555";
        std::fs::write(&file, serde_json::json!({ "pid": me, "sessionId": sid, "procStart": "Mon Jan  1 00:00:00 2001" }).to_string()).unwrap();
        assert_eq!(super::session_file_up(&dir, me), None);
        std::fs::write(&file, serde_json::json!({ "pid": me, "sessionId": sid, "procStart": started }).to_string()).unwrap();
        assert_eq!(super::session_file_up(&dir, me).as_deref(), Some(sid));
        // procStart 가 없는 예전 판의 파일은 그대로
        std::fs::write(&file, serde_json::json!({ "pid": me, "sessionId": sid }).to_string()).unwrap();
        assert_eq!(super::session_file_up(&dir, me).as_deref(), Some(sid));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lists_helpers_as_text() {
        let v = serde_json::json!({ "links": [{ "role": "그림 그리기", "title": "이미지", "agent": "codex", "alive": false, "preset": "p1" }] });
        let t = super::helper_list_text(&v);
        assert!(t.contains("role \"그림 그리기\"") && t.contains("프리셋으로 띄움"));
        assert!(super::helper_list_text(&serde_json::json!({ "links": [] })).contains("연결된 도우미가 없어요"));
    }

    #[test]
    fn tells_claude_about_this_sessions_helpers_at_start() {
        let v = serde_json::json!({ "links": [{ "role": "그림 그리기", "title": "그림 그리기 도우미", "agent": "codex", "alive": true }] });
        let note = super::helpers_note_text(&v).unwrap();
        assert!(note.contains("role \"그림 그리기\" → 그림 그리기 도우미 (codex, 열려 있음)") && note.contains("helper_ask"));
        assert!(super::helpers_note_text(&serde_json::json!({ "links": [] })).is_none());
        let tools = serde_json::json!([{ "name": "task_start", "description": "a" }, { "name": "helper_ask", "description": "맡긴다." }]);
        let (ins, tools) = super::with_helpers_note(serde_json::json!("규칙"), tools, Some(&note));
        assert!(ins.as_str().unwrap().starts_with("규칙\n\n지금 이 세션에 연결된 도우미"));
        assert!(tools[1]["description"].as_str().unwrap().starts_with("맡긴다.\n\n이 세션에 연결된 도우미가 있다"));
        assert_eq!(tools[0]["description"], "a");
        // 도우미가 없으면 그대로
        let (ins, _) = super::with_helpers_note(serde_json::json!("규칙"), serde_json::json!([]), None);
        assert_eq!(ins, "규칙");
    }
}
