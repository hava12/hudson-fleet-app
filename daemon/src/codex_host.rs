//! Codex 앱 세션 (#502): 앱이 띄우는 Codex 도우미를 Codex 의 정식 통로(`codex app-server`)로 돌린다.
//!
//! - 통로 하나(표준 입출력, 한 줄에 JSON-RPC 하나)를 띄워 두고, 세션마다 그 위에 Codex 대화(thread)를 연다 (`thread/start`·`thread/resume`)
//! - 부탁은 `turn/start` 로 보내고, 끝남은 Codex 가 알려 준다 (`turn/completed`). 화면을 읽거나 키를 치지 않는다
//! - 명령 실행·파일 바꾸기 허락은 Codex 가 요청으로 묻는다 (`item/commandExecution/requestApproval`·`item/fileChange/requestApproval`).
//!   나를 기다리는 일에 [허락]·[이번 세션 동안 허락]·[거절] 로 보이고, 고른 답을 그 요청에 돌려준다
//! - 세션 번호(sid)는 이 앱이 정한다 (작업 기록 도구가 그 번호로 이 세션을 안다). sid → Codex 대화 id 는 기록 폴더 codex-hosts.json 에 적어,
//!   앱을 다시 켜도 그 대화를 이어 간다 (통로를 새로 띄우면 다음에 보낼 때 `thread/resume` 으로 다시 연다)
//! - 대화 내용은 Codex 가 평소처럼 남기므로 화면은 그 대화를 읽어 보인다 (Codex::events)

use fleet_core::host::{Ask as HostAsk, HostState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Duration;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 적어 두는 세션 하나
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rec {
    sid: String,
    thread: String,
    folder: String,
    started_at: i64,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    approval: Option<String>,
    #[serde(default)]
    sandbox: Option<String>,
    /// 다시 열 때 넘길 Codex 설정 덮어쓰기 (작업 기록 도구 MCP)
    #[serde(default)]
    config: Option<Value>,
    #[serde(default)]
    first: Option<String>,
}

/// Codex 가 묻고 답을 기다리는 것 (허락)
#[derive(Clone)]
struct Pending {
    key: String,
    rpc: Value,
    ask: HostAsk,
}

/// 세션의 지금 상태 (통로가 알려 준 것)
#[derive(Clone, Default)]
struct Live {
    /// 이 통로에 대화가 열려 있나 (통로를 새로 띄우면 false → 보낼 때 다시 연다)
    loaded: bool,
    busy: bool,
    turn: Option<String>,
    /// 끝난 차례 → (상태, 오류)
    done: HashMap<String, (String, Option<String>)>,
    /// 이 통로가 보낸 차례들 (통로·앱을 다시 켜기 전 차례인지 가린다)
    started: std::collections::HashSet<String>,
    asks: Vec<Pending>,
    error: Option<String>,
    sent: u32,
}

#[derive(Default)]
struct Shared {
    recs: Mutex<HashMap<String, Rec>>,
    live: Mutex<HashMap<String, Live>>,
    /// 답을 기다리는 부르기 (JSON-RPC id → 받을 곳)
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    /// 통로의 입력 (읽는 쪽도 Codex 의 요청에 답할 때 쓴다)
    stdin: Mutex<Option<ChildStdin>>,
    /// 통로가 끊겼나
    dead: std::sync::atomic::AtomicBool,
    /// 끝남·허락이 오면 부르는 것 (도우미 기계를 바로 깨움)
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    fn changed(&self) {
        let f = lock(&self.on_change).clone();
        if let Some(f) = f {
            f();
        }
    }
    fn sid_of(&self, thread: &str) -> Option<String> {
        lock(&self.recs)
            .values()
            .find(|r| r.thread == thread)
            .map(|r| r.sid.clone())
    }
    fn write(&self, v: &Value) -> Result<(), String> {
        let mut g = lock(&self.stdin);
        let w = g.as_mut().ok_or("Codex 통로가 없어요")?;
        let mut line = v.to_string();
        line.push('\n');
        w.write_all(line.as_bytes())
            .and_then(|_| w.flush())
            .map_err(|e| format!("Codex 통로에 쓰지 못했어요: {e}"))
    }
}

pub struct CodexHost {
    file: PathBuf,
    shared: Arc<Shared>,
    child: Mutex<Option<Child>>,
    next: AtomicU64,
}

/// 세션 열기
pub struct Start<'a> {
    pub sid: &'a str,
    pub folder: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// untrusted · on-request · never (없으면 Codex 설정 그대로)
    pub approval: Option<&'a str>,
    /// read-only · workspace-write · danger-full-access
    pub sandbox: Option<&'a str>,
    /// 이 대화를 이어서 연다 (Codex 대화 id)
    pub resume: Option<&'a str>,
    /// Codex 설정 덮어쓰기 (작업 기록 도구 MCP 등)
    pub config: Option<Value>,
}

/// 열려 있는 세션의 설정 (터미널로 이어 열 때)
pub struct Opened {
    pub thread: String,
    pub folder: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub approval: Option<String>,
    pub sandbox: Option<String>,
}

/// 허락에 하는 답
pub enum Decision {
    Accept,
    AcceptForSession,
    Decline,
}

impl CodexHost {
    pub fn new(data_dir: &Path) -> Self {
        let file = data_dir.join("codex-hosts.json");
        let recs: Vec<Rec> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let shared = Shared::default();
        {
            let mut g = lock(&shared.recs);
            let mut l = lock(&shared.live);
            for r in recs {
                l.insert(r.sid.clone(), Live::default());
                g.insert(r.sid.clone(), r);
            }
        }
        Self {
            file,
            shared: Arc::new(shared),
            child: Mutex::default(),
            next: AtomicU64::new(1),
        }
    }

    fn persist(&self) {
        let list: Vec<Rec> = lock(&self.shared.recs).values().cloned().collect();
        if let Ok(text) = serde_json::to_string_pretty(&list) {
            let tmp = self.file.with_extension("json.tmp");
            let _ = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.file));
        }
    }

    /// 통로가 없거나 끊겼으면 띄운다
    fn ensure(&self) -> Result<(), String> {
        let mut child = lock(&self.child);
        let alive = child
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none())
            && !self.shared.dead.load(Ordering::SeqCst);
        if alive {
            return Ok(());
        }
        let program = super::which("codex").ok_or("Codex 가 깔려 있지 않아요")?;
        let mut c = Command::new(program)
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("codex app-server 를 띄우지 못했어요: {e}"))?;
        let (Some(stdin), Some(stdout)) = (c.stdin.take(), c.stdout.take()) else {
            return Err("codex app-server 입출력을 잡지 못했어요".into());
        };
        *lock(&self.shared.stdin) = Some(stdin);
        self.shared.dead.store(false, Ordering::SeqCst);
        // 새 통로에는 열린 대화가 없다 → 보낼 때 다시 연다
        for l in lock(&self.shared.live).values_mut() {
            l.loaded = false;
        }
        let shared = self.shared.clone();
        std::thread::spawn(move || read_loop(shared, stdout));
        *child = Some(c);
        drop(child);
        self.call("initialize", json!({ "clientInfo": { "name": "hudson-fleet", "title": "hudson-fleet", "version": env!("CARGO_PKG_VERSION") } }), 20)?;
        self.shared.write(&json!({ "method": "initialized" }))
    }

    fn call(&self, method: &str, params: Value, secs: u64) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        lock(&self.shared.waiting).insert(id, tx);
        if let Err(e) = self
            .shared
            .write(&json!({ "id": id, "method": method, "params": params }))
        {
            lock(&self.shared.waiting).remove(&id);
            return Err(e);
        }
        let v = rx.recv_timeout(Duration::from_secs(secs)).map_err(|_| {
            lock(&self.shared.waiting).remove(&id);
            format!("Codex 가 답하지 않았어요 ({method})")
        })?;
        if let Some(e) = v.get("error") {
            return Err(format!(
                "Codex {method}: {}",
                e["message"].as_str().unwrap_or("오류")
            ));
        }
        Ok(v["result"].clone())
    }

    pub fn is_hosted(&self, sid: &str) -> bool {
        lock(&self.shared.recs).contains_key(sid)
    }

    pub fn set_on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.shared.on_change) = Some(f);
    }

    /// 이 통로(지금 띄운 app-server)가 보낸 차례인가
    pub fn knows_turn(&self, sid: &str, turn: &str) -> bool {
        lock(&self.shared.live).get(sid).is_some_and(|l| l.started.contains(turn) && l.loaded)
    }

    pub fn thread(&self, sid: &str) -> Option<String> {
        lock(&self.shared.recs).get(sid).map(|r| r.thread.clone())
    }

    /// 세션을 연다 (Codex 대화를 새로 시작하거나 이어서) → sid
    pub fn start(&self, o: Start) -> Result<String, String> {
        if !Path::new(o.folder).is_dir() {
            return Err(format!("폴더가 없어요: {}", o.folder));
        }
        self.ensure()?;
        let mut params = json!({ "cwd": o.folder });
        if let Some(m) = o.model.filter(|m| !m.is_empty()) {
            params["model"] = json!(m);
        }
        if let Some(a) = o.approval.filter(|a| !a.is_empty()) {
            params["approvalPolicy"] = json!(a);
        }
        if let Some(s) = o.sandbox.filter(|s| !s.is_empty()) {
            params["sandbox"] = json!(s);
        }
        if let Some(c) = &o.config {
            params["config"] = c.clone();
        }
        let r = match o.resume {
            Some(th) => {
                params["threadId"] = json!(th);
                params["excludeTurns"] = json!(true);
                self.call("thread/resume", params, 90)?
            }
            None => self.call("thread/start", params, 90)?,
        };
        let thread = r["thread"]["id"]
            .as_str()
            .map(String::from)
            .ok_or("Codex 가 대화 번호를 주지 않았어요")?;
        let rec = Rec {
            sid: o.sid.to_string(),
            thread,
            folder: o.folder.to_string(),
            started_at: now(),
            model: o.model.map(String::from),
            effort: o.effort.map(String::from),
            approval: o.approval.map(String::from),
            sandbox: o.sandbox.map(String::from),
            config: o.config,
            first: None,
        };
        lock(&self.shared.recs).insert(o.sid.to_string(), rec);
        lock(&self.shared.live).insert(
            o.sid.to_string(),
            Live {
                loaded: true,
                ..Default::default()
            },
        );
        self.persist();
        Ok(o.sid.to_string())
    }

    /// 이 통로에 대화가 열려 있지 않으면 다시 연다 (앱·통로를 다시 켠 뒤)
    fn loaded(&self, sid: &str) -> Result<(), String> {
        self.ensure()?;
        if lock(&self.shared.live).get(sid).is_some_and(|l| l.loaded) {
            return Ok(());
        }
        let rec = lock(&self.shared.recs)
            .get(sid)
            .cloned()
            .ok_or("Codex 앱 세션이 아니에요")?;
        let mut params = json!({ "threadId": rec.thread, "cwd": rec.folder, "excludeTurns": true });
        if let Some(m) = &rec.model {
            params["model"] = json!(m);
        }
        if let Some(a) = &rec.approval {
            params["approvalPolicy"] = json!(a);
        }
        if let Some(s) = &rec.sandbox {
            params["sandbox"] = json!(s);
        }
        if let Some(c) = &rec.config {
            params["config"] = c.clone();
        }
        self.call("thread/resume", params, 90)?;
        lock(&self.shared.live)
            .entry(sid.to_string())
            .or_default()
            .loaded = true;
        Ok(())
    }

    /// 글을 보낸다 → 차례 id
    pub fn send(&self, sid: &str, text: &str) -> Result<String, String> {
        self.loaded(sid)?;
        let rec = lock(&self.shared.recs)
            .get(sid)
            .cloned()
            .ok_or("Codex 앱 세션이 아니에요")?;
        let mut params =
            json!({ "threadId": rec.thread, "input": [{ "type": "text", "text": text }] });
        if let Some(e) = rec.effort.as_deref().filter(|e| !e.is_empty()) {
            params["effort"] = json!(e);
        }
        let r = self.call("turn/start", params, 60)?;
        let turn = r["turn"]["id"]
            .as_str()
            .map(String::from)
            .ok_or("Codex 가 차례 번호를 주지 않았어요")?;
        {
            let mut l = lock(&self.shared.live);
            let e = l.entry(sid.to_string()).or_default();
            e.busy = true;
            e.turn = Some(turn.clone());
            e.started.insert(turn.clone());
            e.sent += 1;
            e.error = None;
        }
        if rec.first.is_none() {
            let first = fleet_core::records::cut(
                &text.split_whitespace().collect::<Vec<_>>().join(" "),
                60,
            );
            if let Some(r) = lock(&self.shared.recs).get_mut(sid) {
                r.first = Some(first);
            }
            self.persist();
        }
        Ok(turn)
    }

    /// 사람이 대화창에서 보낸 말: 일하는 중이면 그 차례에 끼워 넣고(`turn/steer`, 터미널에서 일하는 중에 치는 것과 같다), 쉬는 중이면 새 차례로
    pub fn say(&self, sid: &str, text: &str) -> Result<&'static str, String> {
        let running = lock(&self.shared.live)
            .get(sid)
            .filter(|l| l.busy)
            .and_then(|l| l.turn.clone());
        if let Some(turn) = running {
            let thread = self.thread(sid).ok_or("Codex 앱 세션이 아니에요")?;
            match self.call("turn/steer", json!({ "threadId": thread, "expectedTurnId": turn, "input": [{ "type": "text", "text": text }] }), 30) {
                Ok(_) => return Ok("steer"),
                // 그사이 차례가 끝났으면 새 차례로
                Err(_) if !self.running(sid) => {}
                Err(e) => return Err(e),
            }
        }
        self.send(sid, text).map(|_| "turn")
    }

    /// 지금 차례를 멈춘다
    pub fn interrupt(&self, sid: &str) -> Result<(), String> {
        let thread = self.thread(sid).ok_or("Codex 앱 세션이 아니에요")?;
        let Some(turn) = lock(&self.shared.live)
            .get(sid)
            .and_then(|l| l.turn.clone())
        else {
            return Ok(());
        };
        self.call(
            "turn/interrupt",
            json!({ "threadId": thread, "turnId": turn }),
            20,
        )
        .map(|_| ())
    }

    /// 세션을 놓는다 (Codex 대화는 Codex 기록에 그대로 남는다). 통로에서도 그 대화를 내려놓아, 터미널 등 다른 곳이 이어 써도 둘이 한 대화에 쓰지 않게 한다
    pub fn stop(&self, sid: &str) {
        let _ = self.interrupt(sid);
        let thread = self.thread(sid);
        let loaded = lock(&self.shared.live).get(sid).is_some_and(|l| l.loaded);
        lock(&self.shared.recs).remove(sid);
        lock(&self.shared.live).remove(sid);
        self.persist();
        if let Some(th) = thread.filter(|_| loaded && !self.shared.dead.load(Ordering::SeqCst)) {
            let _ = self.call("thread/unsubscribe", json!({ "threadId": th }), 10);
        }
    }

    /// 다른 곳(앱 터미널)에서 이어 열 때 쓸 것: 대화 id · 폴더 · 모델 · effort · 묻기 방식 · 샌드박스
    pub fn opened(&self, sid: &str) -> Option<Opened> {
        lock(&self.shared.recs).get(sid).map(|r| Opened {
            thread: r.thread.clone(),
            folder: r.folder.clone(),
            model: r.model.clone(),
            effort: r.effort.clone(),
            approval: r.approval.clone(),
            sandbox: r.sandbox.clone(),
        })
    }

    /// 허락에 답한다
    pub fn answer(&self, sid: &str, key: &str, d: Decision) -> Result<(), String> {
        let p = {
            let mut l = lock(&self.shared.live);
            let live = l.get_mut(sid).ok_or("Codex 앱 세션이 아니에요")?;
            let at = live
                .asks
                .iter()
                .position(|p| p.key == key)
                .ok_or("지금은 묻고 있지 않아요 (이미 답했을 수 있어요)")?;
            live.asks.remove(at)
        };
        let decision = match d {
            Decision::Accept => "accept",
            Decision::AcceptForSession => "acceptForSession",
            Decision::Decline => "decline",
        };
        self.shared
            .write(&json!({ "id": p.rpc, "result": { "decision": decision } }))
    }

    /// 끝난 차례면 (상태, 오류)
    pub fn turn_done(&self, sid: &str, turn: &str) -> Option<(String, Option<String>)> {
        lock(&self.shared.live)
            .get(sid)
            .and_then(|l| l.done.get(turn).cloned())
    }

    /// 지금 이 차례가 도는 중인가
    pub fn running(&self, sid: &str) -> bool {
        lock(&self.shared.live).get(sid).is_some_and(|l| l.busy)
    }

    pub fn state(&self, sid: &str) -> Option<HostState> {
        let rec = lock(&self.shared.recs).get(sid).cloned()?;
        let l = lock(&self.shared.live)
            .get(sid)
            .cloned()
            .unwrap_or_default();
        Some(HostState {
            sid: rec.sid,
            folder: rec.folder,
            alive: true,
            busy: l.busy,
            model: rec.model,
            permission_mode: rec.approval,
            error: l.error,
            started_at: rec.started_at,
            ended_at: None,
            sent: l.sent,
            first: rec.first,
            asks: l.asks.iter().map(|p| p.ask.clone()).collect(),
            ..Default::default()
        })
    }

    pub fn list(&self) -> Vec<HostState> {
        let sids: Vec<String> = lock(&self.shared.recs).keys().cloned().collect();
        let mut v: Vec<HostState> = sids.iter().filter_map(|s| self.state(s)).collect();
        v.sort_by_key(|h| std::cmp::Reverse(h.started_at));
        v
    }
}

/// 통로의 출력: 답은 기다리는 곳으로, 알림은 상태로, Codex 의 요청(허락)은 묻는 것으로. 끊기면 도는 차례를 끝난 것으로
fn read_loop(shared: Arc<Shared>, stdout: std::process::ChildStdout) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let method = v["method"].as_str().map(String::from);
        match (v.get("id"), method) {
            (Some(id), None) => {
                if let Some(tx) = id.as_u64().and_then(|i| lock(&shared.waiting).remove(&i)) {
                    let _ = tx.send(v);
                }
            }
            (Some(id), Some(m)) => {
                on_request(&shared, id.clone(), &m, &v["params"]);
                shared.changed();
            }
            (None, Some(m)) => {
                let done = m == "turn/completed";
                on_note(&shared, &m, &v["params"]);
                if done {
                    shared.changed();
                }
            }
            _ => {}
        }
    }
    shared.dead.store(true, Ordering::SeqCst);
    *lock(&shared.stdin) = None;
    // 기다리던 부르기는 끊김으로
    lock(&shared.waiting).clear();
    for l in lock(&shared.live).values_mut() {
        l.loaded = false;
        if l.busy {
            l.busy = false;
            if let Some(t) = l.turn.take() {
                l.done
                    .insert(t, ("failed".into(), Some("Codex 통로가 끊겼어요".into())));
            }
        }
        l.asks.clear();
    }
    shared.changed();
}

fn on_note(shared: &Shared, method: &str, p: &Value) {
    let Some(sid) = p["threadId"].as_str().and_then(|t| shared.sid_of(t)) else {
        return;
    };
    let mut g = lock(&shared.live);
    let l = g.entry(sid).or_default();
    match method {
        "turn/started" => {
            l.busy = true;
            l.turn = p["turn"]["id"].as_str().map(String::from).or(l.turn.take());
        }
        "turn/completed" => {
            let id = p["turn"]["id"].as_str().unwrap_or("").to_string();
            let status = p["turn"]["status"]
                .as_str()
                .unwrap_or("completed")
                .to_string();
            let err = p["turn"]["error"]["message"].as_str().map(String::from);
            if status == "failed" {
                l.error = err.clone();
            }
            l.done.insert(id, (status, err));
            // 오래된 것은 100개까지만
            if l.done.len() > 100 {
                let k: Vec<String> = l.done.keys().take(l.done.len() - 100).cloned().collect();
                for x in k {
                    l.done.remove(&x);
                }
            }
            l.busy = false;
            l.turn = None;
            l.asks.clear();
        }
        "thread/closed" => l.loaded = false,
        _ => {}
    }
}

fn on_request(shared: &Shared, rpc: Value, method: &str, p: &Value) {
    let sid = p["threadId"].as_str().and_then(|t| shared.sid_of(t));
    let ask = match method {
        "item/commandExecution/requestApproval" => sid.as_ref().map(|_| {
            let cmd = p["command"].as_str().unwrap_or("").to_string();
            HostAsk {
                id: String::new(),
                tool: "Bash".into(),
                input: json!({ "command": cmd, "cwd": p["cwd"], "reason": p["reason"] }),
                description: Some(if cmd.is_empty() {
                    p["reason"].as_str().unwrap_or("명령 실행").to_string()
                } else {
                    cmd
                }),
                blocked_path: None,
                session_edits: false,
                question: false,
                at: now(),
            }
        }),
        "item/fileChange/requestApproval" => sid.as_ref().map(|_| HostAsk {
            id: String::new(),
            tool: "Edit".into(),
            input: json!({ "reason": p["reason"], "grantRoot": p["grantRoot"] }),
            description: Some(
                p["reason"]
                    .as_str()
                    .or(p["grantRoot"].as_str())
                    .unwrap_or("파일 바꾸기")
                    .to_string(),
            ),
            blocked_path: p["grantRoot"].as_str().map(String::from),
            session_edits: false,
            question: false,
            at: now(),
        }),
        _ => None,
    };
    match (sid, ask) {
        (Some(sid), Some(mut ask)) => {
            let key = format!(
                "cx{}",
                rpc.as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| rpc.to_string().trim_matches('"').to_string())
            );
            ask.id = key.clone();
            lock(&shared.live)
                .entry(sid)
                .or_default()
                .asks
                .push(Pending { key, rpc, ask });
        }
        // 이 앱이 답하지 않는 요청: 모른다고 답해 Codex 가 기다리지 않게
        _ => {
            let _ = shared.write(&json!({ "id": rpc, "error": { "code": -32601, "message": format!("hudson-fleet 은 {method} 에 답하지 않아요") } }));
        }
    }
}
