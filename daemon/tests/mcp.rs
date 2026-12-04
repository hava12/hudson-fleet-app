//! 작업 기록 도구(MCP)를 실제 실행 파일로 띄워 JSON-RPC 를 주고받는다.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

const SID: &str = "11111111-2222-3333-4444-555555555555";

#[test]
fn speaks_mcp_and_records_tasks() {
    let dir = std::env::temp_dir().join(format!("fleet-mcp-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut child = Command::new(env!("CARGO_BIN_EXE_hudson-fleet"))
        .arg("mcp")
        .env("HUDSON_FLEET_APP_DATA", &dir)
        .env("HUDSON_FLEET_MCP_SID", SID)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }).to_string(),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        "이건 JSON 이 아님".to_string(),
        "[1, 2]".to_string(),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "task_start", "arguments": { "text": "기록 도구를 시험한다", "tag": "테스트" } } }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "task_update", "arguments": { "id": 1, "status": "done", "note": "됨" } } }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "task_list" } }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "task_update", "arguments": { "id": 99, "status": "done" } } }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "nope" } }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 8, "method": "ping" }).to_string(),
        json!({ "jsonrpc": "2.0", "id": 9, "method": "resources/list" }).to_string(),
    ];
    {
        let mut stdin = child.stdin.take().unwrap();
        for l in lines {
            writeln!(stdin, "{l}").unwrap();
        }
    }
    let replies: Vec<Value> = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    child.wait().unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    // 알림·깨진 줄·묶음에는 답하지 않는다: 답은 id 1~9 의 9개
    let ids: Vec<i64> = replies.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let init = &replies[0]["result"];
    assert_eq!(init["serverInfo"]["name"], "hudson-fleet");
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert!(init["instructions"].as_str().unwrap().starts_with("Hudson Fleet 작업 기록"));
    let names: Vec<&str> = replies[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "task_start", "task_update", "task_list", "project_list", "project_archive", "resource_save", "resource_search", "project_history", "project_save", "project_folder",
            "helper_list", "helper_ask", "helper_wait",
        ]
    );
    let text = |i: usize| replies[i]["result"]["content"][0]["text"].as_str().unwrap().to_string();
    let err = |i: usize| replies[i]["result"]["isError"].as_bool().unwrap();
    assert_eq!((text(2), err(2)), ("{\"id\": 1}".to_string(), false));
    assert_eq!((text(3), err(3)), ("기록했습니다".to_string(), false));
    let tasks: Value = serde_json::from_str(&text(4)).unwrap();
    assert_eq!(tasks[0]["status"], "done");
    assert_eq!(tasks[0]["tag"], "테스트");
    assert_eq!(tasks[0]["note"], "됨");
    assert_eq!((text(5), err(5)), ("없는 작업 id 이거나 분류가 잘못됐습니다".to_string(), true));
    assert_eq!((text(6), err(6)), ("없는 도구: nope".to_string(), true));
    assert_eq!(replies[7]["result"], json!({}));
    assert_eq!(replies[8]["error"]["code"], -32601);
}
