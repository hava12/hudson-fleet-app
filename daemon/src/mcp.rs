//! 작업 기록 도구(MCP). Claude Code 가 세션마다 하나씩 띄우고, 표준 입출력으로 JSON-RPC 를 한 줄씩 주고받는다.
//!
//! - 도구 이름·설명·규칙 문구는 기존 hudson-fleet(0.5.73)에서 뽑은 `mcp_tools.json` 을 바탕으로, 남은 일 형식(brief, 규칙 11)을 더했다.
//!   다만 도구 이름은 플러그인 없이 MCP 서버 `hudson-fleet` 으로 등록하므로 `mcp__hudson-fleet__*` 다 ([MCP 연결], mcp_link.rs).
//! - 기존과 달리 앱 서버를 거치지 않고 같은 DB 에 바로 적는다. 앱이 꺼져 있어도 기록된다.
//! - 세션 id 는 부를 때마다 찾는다 (/clear 로 바뀔 수 있음): 부모 프로세스를 따라 올라가며 ~/.claude/sessions/<pid>.json,
//!   없으면 CLAUDE_CODE_SESSION_ID (claude --teleport 로 옮겨 온 세션은 파일이 없다).

use crate::Config;
use fleet_core::{db::Db, job::expand, records::py_json};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    process::{Command, ExitCode},
};

const TOOLS: &str = include_str!("mcp_tools.json");

/// 표준 입력이 닫힐 때까지 요청에 답한다.
pub fn run(cfg: &Config) -> ExitCode {
    let spec: Value = match serde_json::from_str(TOOLS) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("mcp_tools.json 을 읽지 못했습니다: {e}");
            return ExitCode::FAILURE;
        }
    };
    let _ = std::fs::create_dir_all(&cfg.data_dir);
    let db = Db::open(&cfg.data_dir.join("fleet.db")).map_err(|e| format!("기록 DB 를 열지 못했습니다: {e}"));
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(m) = msg.as_object() else { continue }; // 묶음 요청은 받지 않는다
        let id = m.get("id").cloned().unwrap_or(Value::Null);
        if id.is_null() {
            continue; // 알림(notifications/initialized 등)에는 답하지 않는다
        }
        let method = m.get("method").and_then(Value::as_str).unwrap_or("");
        let params = m.get("params").cloned().unwrap_or_else(|| json!({}));
        let reply = match method {
            "initialize" => ok(&id, json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or_else(|| json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "instructions": spec["instructions"],
                "serverInfo": { "name": "hudson-fleet", "version": fleet_core::VERSION },
            })),
            "tools/list" => ok(&id, json!({ "tools": spec["tools"] })),
            "tools/call" => {
                let (text, is_error) = call(db.as_ref(), &params);
                ok(&id, json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
            }
            "ping" => ok(&id, json!({})),
            _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("method not found: {method}") } }),
        };
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}

fn ok(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// 도구 하나를 부른다: (돌려줄 글, 오류인지)
fn call(db: Result<&Db, &String>, p: &Value) -> (String, bool) {
    let Some(sid) = my_session() else {
        return ("Claude Code 세션을 찾지 못했습니다".into(), true);
    };
    let db = match db {
        Ok(db) => db,
        Err(e) => return (e.clone(), true),
    };
    let name = p.get("name").and_then(Value::as_str).unwrap_or("");
    let args = p.get("arguments").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
    let (op, keys): (&str, &[&str]) = match name {
        "task_start" => ("start", &["text", "tag", "details", "project", "brief"]),
        "task_update" => ("update", &["id", "status", "note", "details", "project", "flow", "brief"]),
        "task_list" => ("list", &[]),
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
    match db.agent_task(&payload) {
        Err(e) => (e, true),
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
                                o["open_hint"] = r["open_hint"].clone();
                            }
                            if let Some(h) = hint {
                                o["hint"] = h.clone();
                            }
                            py_json(&o)
                        }
                    }
                }
                "task_list" => py_json(&r["tasks"]),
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

/// 이 기록 도구를 띄운 Claude Code 세션의 id.
fn my_session() -> Option<String> {
    // 시험에서만 쓰는 값: 정해 둔 세션 id
    if let Ok(sid) = std::env::var("HUDSON_FLEET_MCP_SID") {
        return Some(sid);
    }
    let dir = expand("~/.claude/sessions");
    #[cfg(unix)]
    let mut pid = i64::from(std::os::unix::process::parent_id());
    #[cfg(not(unix))]
    let mut pid = 0i64;
    while pid > 1 {
        let file = dir.join(format!("{pid}.json"));
        if file.is_file() {
            let sid = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| v["sessionId"].as_str().map(String::from));
            if sid.is_some() {
                return sid;
            }
            break; // 읽지 못하면 아래 환경 변수로
        }
        pid = parent_of(pid);
    }
    std::env::var("CLAUDE_CODE_SESSION_ID").ok().filter(|s| !s.is_empty())
}

fn parent_of(pid: i64) -> i64 {
    Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}
