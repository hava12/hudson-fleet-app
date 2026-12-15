//! 작업 기록 도구(MCP)를 실제 실행 파일로 띄워 JSON-RPC 를 주고받는다.
//! 작업 기록은 앱 서버를 거치므로 시험마다 앱 서버(serve)도 따로 띄운다 (빈 포트, 시험용 기록 폴더).

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const SID: &str = "11111111-2222-3333-4444-555555555555";
const BIN: &str = env!("CARGO_BIN_EXE_hudson-fleet");

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn fresh_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fleet-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("jobs")).unwrap();
    dir
}

/// 앱 서버를 띄우고 포트가 열릴 때까지 기다린다
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(port: u16, dir: &Path) -> Server {
    let child = Command::new(BIN)
        .args(["serve", "--port", &port.to_string(), "--data-dir", &dir.to_string_lossy(), "--jobs-dir", &dir.join("jobs").to_string_lossy()])
        // 진짜 claude 를 부르지 않게 (세션 목록은 비어 있게)
        .env("CLAUDE_BIN", "/usr/bin/true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Server(child);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("앱 서버가 켜지지 않음");
}

/// MCP 한 줄 보내고 한 줄 받기
struct Mcp {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    next: i64,
}

impl Mcp {
    fn start(port: u16, dir: &Path) -> Self {
        Self::start_with_retry(port, dir, 1)
    }

    /// retry: 앱에 닿지 않을 때 다시 해 보는 시간(초)
    fn start_with_retry(port: u16, dir: &Path, retry: u64) -> Self {
        let mut child = Command::new(BIN)
            .arg("mcp")
            .env("HUDSON_FLEET_APP_PORT", port.to_string())
            .env("HUDSON_FLEET_APP_DATA", dir)
            .env("HUDSON_FLEET_MCP_SID", SID)
            .env("HUDSON_FLEET_MCP_RETRY_SECS", retry.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut m = Self { child, stdin, out, next: 1 };
        m.ask("initialize", json!({ "protocolVersion": "2025-06-18" }));
        m
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        writeln!(self.stdin, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], id);
        v
    }

    /// 도구를 부르고 (글, 오류인지)
    fn tool(&mut self, name: &str, args: Value) -> (String, bool) {
        let r = self.ask("tools/call", json!({ "name": name, "arguments": args }));
        (r["result"]["content"][0]["text"].as_str().unwrap().to_string(), r["result"]["isError"].as_bool().unwrap())
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn speaks_mcp_and_records_tasks() {
    let dir = fresh_dir("speak");
    let port = free_port();
    let _server = serve(port, &dir);
    let mut child = Command::new(BIN)
        .arg("mcp")
        .env("HUDSON_FLEET_APP_PORT", port.to_string())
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
        json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": { "name": "task_list", "arguments": { "id": 1 } } }).to_string(),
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

    // 알림·깨진 줄·묶음에는 답하지 않는다: 답은 id 1~10 의 10개
    let ids: Vec<i64> = replies.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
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
    let list: Value = serde_json::from_str(&text(4)).unwrap();
    let tasks = &list["tasks"];
    assert_eq!(tasks[0]["status"], "done");
    assert_eq!(tasks[0]["tag"], "테스트");
    assert_eq!(tasks[0]["note"], "됨");
    assert_eq!((text(5), err(5)), ("없는 작업 id 이거나 분류가 잘못됐습니다".to_string(), true));
    assert_eq!((text(6), err(6)), ("없는 도구: nope".to_string(), true));
    assert_eq!(replies[7]["result"], json!({}));
    assert_eq!(replies[8]["error"]["code"], -32601);
    // id 를 주면 그 줄 하나 (목록이 아니라)
    let one: Value = serde_json::from_str(&text(9)).unwrap();
    assert_eq!((one["id"].as_i64(), one["text"].as_str(), one["note"].as_str()), (Some(1), Some("기록 도구를 시험한다"), Some("됨")));
    assert!(one.get("tasks").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn holds_records_while_the_app_is_off_and_sends_them_later() {
    let dir = fresh_dir("offline");
    let port = free_port(); // 아직 아무도 듣지 않는 포트 = 앱이 꺼져 있음
    let mut mcp = Mcp::start(port, &dir);

    // 잠깐 닿지 않는 것이면 들고 있다가 저절로 넣는다고만 한다 (사용자에게 앱을 켜 달라고 하지 않는다)
    let t0 = std::time::Instant::now();
    let (t, e) = mcp.tool("project_save", json!({ "name": "꺼진 동안 만든 프로젝트", "done_when": "끝" }));
    assert!(!e && t.starts_with("{\"id\": -1}") && t.contains("저절로") && !t.contains("켜 달라고"), "{t}");
    assert!(t0.elapsed() >= std::time::Duration::from_secs(1), "들고 있기 전에 잠시 다시 해 본다");
    // 이미 닿지 않는 중이면 다시 기다리지 않는다
    let t0 = std::time::Instant::now();
    let (t, e) = mcp.tool("task_start", json!({ "text": "꺼진 동안 시작한 일", "tag": "테스트", "project": -1 }));
    assert!(!e && t.starts_with("{\"id\": -2}") && t.contains("임시 번호 -2") && !t.contains("켜 달라고"), "{t}");
    assert!(t0.elapsed() < std::time::Duration::from_millis(900), "{:?}", t0.elapsed());
    let (t, e) = mcp.tool("task_update", json!({ "id": -2, "status": "done", "note": "꺼진 동안 끝냄" }));
    assert!(!e && t.contains("들고 있어요") && !t.contains("켜 달라고"), "{t}");
    let (t, e) = mcp.tool("task_list", json!({}));
    assert!(e && t.contains("읽지 못했어요") && !t.contains("켜 달라고"), "{t}");
    let outbox = dir.join("outbox").join(format!("mcp-{}.jsonl", mcp.child.id()));
    assert_eq!(std::fs::read_to_string(&outbox).unwrap().lines().count(), 3, "끝나도 앱이 넣게 파일에도");

    // 앱을 켜면 도구를 부르지 않아도 몇 초 안에 들고 있던 것을 보낸다 (임시 번호 -1·-2 는 진짜 번호로, 작업이 붙은 프로젝트도)
    let _server = serve(port, &dir);
    let t0 = std::time::Instant::now();
    while outbox.exists() && t0.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(!outbox.exists(), "다 보냈으면 보낼 함을 지운다");
    let (t, e) = mcp.tool("task_list", json!({}));
    assert!(!e, "{t}");
    let list: Value = serde_json::from_str(&t).unwrap();
    let tasks = &list["tasks"];
    assert_eq!(tasks[0]["text"], "꺼진 동안 시작한 일");
    assert_eq!(tasks[0]["status"], "done");
    assert_eq!(tasks[0]["note"], "꺼진 동안 끝냄");
    assert_eq!(tasks[0]["project"], 1);
    // 그 뒤로 임시 번호로 고쳐도 진짜 작업이 고쳐진다
    let (t, e) = mcp.tool("task_update", json!({ "id": -2, "status": "todo" }));
    assert!(!e, "{t}");
    drop(mcp);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn waits_for_an_app_that_is_restarting() {
    let dir = fresh_dir("restart");
    let port = free_port();
    let mut mcp = Mcp::start_with_retry(port, &dir, 15);
    // 앱이 업데이트로 다시 켜지는 중: 1.5초 뒤에 켜진다
    let (d, p) = (dir.clone(), port);
    let up = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        serve(p, &d)
    });
    // 그 사이에 부른 기록은 기다렸다가 바로 넣는다 (임시 번호가 아니라 진짜 번호)
    let (t, e) = mcp.tool("task_start", json!({ "text": "다시 켜지는 동안 시작한 일", "tag": "테스트" }));
    let _server = up.join().unwrap();
    assert!(!e && t.starts_with("{\"id\": 1"), "{t}");
    assert!(!dir.join("outbox").join(format!("mcp-{}.jsonl", mcp.child.id())).exists());
    drop(mcp);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_app_imports_what_an_ended_session_left_behind() {
    let dir = fresh_dir("import");
    // 이미 끝난 MCP(없는 pid)가 남긴 보낼 함
    std::fs::create_dir_all(dir.join("outbox")).unwrap();
    // 꺼진 동안 만든 프로젝트(임시 -1)에 붙인 작업(임시 -2)도 진짜 번호로 넣는다
    let lines = [
        json!({ "payload": { "op": "project_save", "sid": SID, "id": null, "name": "꺼진 동안 만든 프로젝트", "done_when": "끝" }, "temp": -1 }),
        json!({ "payload": { "op": "start", "sid": SID, "text": "끝난 세션이 남긴 일", "tag": "테스트", "project": -1 }, "temp": -2 }),
        json!({ "payload": { "op": "update", "sid": SID, "id": -2, "status": "done", "note": "남긴 채 끝남", "project": -1 }, "temp": null }),
    ];
    std::fs::write(dir.join("outbox/mcp-999999.jsonl"), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let port = free_port();
    let _server = serve(port, &dir);
    let mut mcp = Mcp::start(port, &dir);
    let mut found = Value::Null;
    for _ in 0..30 {
        let (t, _) = mcp.tool("task_list", json!({}));
        let list: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        if list["tasks"].as_array().is_some_and(|a| !a.is_empty()) {
            found = list["tasks"].clone();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert_eq!(found[0]["text"], "끝난 세션이 남긴 일");
    assert_eq!(found[0]["status"], "done");
    assert_eq!(found[0]["project"], 1, "임시 프로젝트 번호가 진짜 번호로");
    assert!(!dir.join("outbox/mcp-999999.jsonl").exists());
    // 비밀 값 없이 부르면 거절
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = json!({ "op": "list", "sid": SID }).to_string();
    write!(s, "POST /api/agent-task HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut s, &mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
    drop(mcp);
    let _ = std::fs::remove_dir_all(&dir);
}
