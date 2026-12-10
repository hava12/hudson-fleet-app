//! Antigravity 앱 세션 (#507): 앱이 띄우는 Antigravity 도우미를 정식 통로 ACP(`agy acp`, Agent Client Protocol)로 돌린다.
//!
//! - 세션마다 `agy acp` 를 하나 띄운다 (작업 기록 도구 MCP 가 이 세션 번호를 알도록 환경 변수 HUDSON_FLEET_MCP_SID 를 그 프로세스에 준다)
//! - 대화는 `session/new`(새로)·`session/load`(이어서)로 열고, 모델은 `session/set_model`, 권한 모드는 `session/set_mode`
//! - 부탁은 `session/prompt` 로 보낸다. 그 요청의 답(`stopReason`)이 오면 차례가 끝난 것이다. 답 글은 그동안 온 `agent_message_chunk`
//! - 허락은 agy 가 요청으로 묻는다 (`session/request_permission`, 보기 allow·deny 등). 나를 기다리는 일에 [허락]·[거절] 로 보인다.
//!   작업 기록 도구(hudson-fleet MCP) 허락은 묻지 않고 허락한다 (터미널에서 `--settings` 로 허락하던 것과 같음)
//! - 대화 내용은 통로가 보내 준 것을 메모리에 모아 화면에 보인다 (이어 열 때 agy 가 지난 대화를 다시 보내 준다)
//! - 세션 번호(sid) → agy 대화 id 는 기록 폴더 agy-hosts.json 에 적어, 앱을 다시 켜도 다음에 보낼 때 그 대화를 다시 연다

use fleet_core::events::Event;
use fleet_core::host::{Ask as HostAsk, HostState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Duration;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn iso_now() -> String {
    fleet_core::records::iso_utc(now())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 적어 두는 세션 하나
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rec {
    sid: String,
    conv: String,
    folder: String,
    started_at: i64,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    first: Option<String>,
}

/// agy 가 묻고 답을 기다리는 허락
#[derive(Clone)]
struct Pending {
    rpc: Value,
    /// [(optionId, kind)]
    options: Vec<(String, String)>,
    ask: HostAsk,
}

/// 세션 하나의 통로와 상태
#[derive(Default)]
struct Sess {
    /// 이 통로에 연 agy 대화 id
    conv: Mutex<String>,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    dead: AtomicBool,
    /// 답을 기다리는 부르기 (JSON-RPC id → 받을 곳)
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    st: Mutex<Live>,
}

#[derive(Default)]
struct Live {
    /// 이 통로에 대화가 열려 있나
    loaded: bool,
    busy: bool,
    /// 지금 도는 차례 (session/prompt 의 요청 id)
    turn: Option<u64>,
    /// 차례마다 모은 답 글
    answers: HashMap<u64, String>,
    /// 끝난 차례 → (stopReason 또는 "failed", 오류)
    done: HashMap<u64, (String, Option<String>)>,
    asks: Vec<Pending>,
    error: Option<String>,
    sent: u32,
    /// 화면에 보일 대화 (최근 400줄)
    events: Vec<Event>,
    /// 일하는 중에 사람이 보낸 말 (차례가 끝나면 차례로 보낸다)
    queue: Vec<String>,
    /// 다시 열 때 agy 가 지난 대화를 다시 보내는 중이면 차례 답에 넣지 않는다
    replay: bool,
}

impl Sess {
    fn write(&self, v: &Value) -> Result<(), String> {
        let mut g = lock(&self.stdin);
        let w = g.as_mut().ok_or("Antigravity 통로가 없어요")?;
        let mut line = v.to_string();
        line.push('\n');
        w.write_all(line.as_bytes())
            .and_then(|_| w.flush())
            .map_err(|e| format!("Antigravity 통로에 쓰지 못했어요: {e}"))
    }
    fn alive(&self) -> bool {
        !self.dead.load(Ordering::SeqCst)
            && lock(&self.child)
                .as_mut()
                .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    }
}

pub struct AcpHost {
    file: PathBuf,
    recs: Mutex<HashMap<String, Rec>>,
    sess: Mutex<HashMap<String, Arc<Sess>>>,
    next: Arc<AtomicU64>,
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// 세션 열기
pub struct Start<'a> {
    pub sid: &'a str,
    pub folder: &'a str,
    pub model: Option<&'a str>,
    /// default · accept-edits · auto · plan
    pub mode: Option<&'a str>,
    /// 이 대화를 이어서 연다 (agy 대화 id)
    pub resume: Option<&'a str>,
    /// agy 프로세스에 줄 환경 변수 (작업 기록 도구 MCP 가 넘겨받는다)
    pub env: Vec<(String, String)>,
}

/// 허락에 하는 답
pub enum Decision {
    Accept,
    AcceptAlways,
    Decline,
}

/// 터미널로 이어 열 때 쓸 것
pub struct Opened {
    pub conv: String,
    pub folder: String,
    pub model: Option<String>,
    pub mode: Option<String>,
}

impl AcpHost {
    pub fn new(data_dir: &Path) -> Self {
        let file = data_dir.join("agy-hosts.json");
        let recs: Vec<Rec> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            file,
            recs: Mutex::new(recs.into_iter().map(|r| (r.sid.clone(), r)).collect()),
            sess: Mutex::default(),
            next: Arc::new(AtomicU64::new(1)),
            on_change: Mutex::default(),
        }
    }

    pub fn set_on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.on_change) = Some(f);
    }

    fn persist(&self) {
        let list: Vec<Rec> = lock(&self.recs).values().cloned().collect();
        if let Ok(text) = serde_json::to_string_pretty(&list) {
            let tmp = self.file.with_extension("json.tmp");
            let _ = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.file));
        }
    }

    fn sess(&self, sid: &str) -> Option<Arc<Sess>> {
        lock(&self.sess).get(sid).cloned()
    }

    pub fn is_hosted(&self, sid: &str) -> bool {
        lock(&self.recs).contains_key(sid)
    }

    /// agy 대화 id
    pub fn thread(&self, sid: &str) -> Option<String> {
        lock(&self.recs).get(sid).map(|r| r.conv.clone())
    }

    pub fn opened(&self, sid: &str) -> Option<Opened> {
        lock(&self.recs).get(sid).map(|r| Opened {
            conv: r.conv.clone(),
            folder: r.folder.clone(),
            model: r.model.clone(),
            mode: r.mode.clone(),
        })
    }

    fn call(&self, s: &Sess, method: &str, params: Value, secs: u64) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        lock(&s.waiting).insert(id, tx);
        if let Err(e) =
            s.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
        {
            lock(&s.waiting).remove(&id);
            return Err(e);
        }
        let v = rx.recv_timeout(Duration::from_secs(secs)).map_err(|_| {
            lock(&s.waiting).remove(&id);
            format!("Antigravity 가 답하지 않았어요 ({method})")
        })?;
        if let Some(e) = v.get("error") {
            return Err(format!(
                "Antigravity {method}: {}",
                e["message"].as_str().unwrap_or("오류")
            ));
        }
        Ok(v["result"].clone())
    }

    /// `agy acp` 를 띄우고 인사한다
    fn spawn(&self, folder: &str, env: &[(String, String)]) -> Result<Arc<Sess>, String> {
        let program = super::which("agy").ok_or("Antigravity(agy) 가 깔려 있지 않아요")?;
        let mut cmd = Command::new(program);
        cmd.arg("acp")
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut c = cmd
            .spawn()
            .map_err(|e| format!("agy acp 를 띄우지 못했어요: {e}"))?;
        let (Some(stdin), Some(stdout)) = (c.stdin.take(), c.stdout.take()) else {
            return Err("agy acp 입출력을 잡지 못했어요".into());
        };
        let s = Arc::new(Sess {
            stdin: Mutex::new(Some(stdin)),
            child: Mutex::new(Some(c)),
            ..Default::default()
        });
        {
            let (s2, next, cb) = (s.clone(), self.next.clone(), lock(&self.on_change).clone());
            std::thread::spawn(move || read_loop(s2, next, stdout, cb));
        }
        if let Err(e) = self.call(
            &s,
            "initialize",
            json!({ "protocolVersion": 1, "clientCapabilities": {} }),
            30,
        ) {
            kill(&s);
            return Err(e);
        }
        Ok(s)
    }

    /// 세션을 연다 (새 대화 또는 이어서) → sid
    pub fn start(&self, o: Start) -> Result<String, String> {
        if !Path::new(o.folder).is_dir() {
            return Err(format!("폴더가 없어요: {}", o.folder));
        }
        let s = self.spawn(o.folder, &o.env)?;
        let opened = (|| -> Result<String, String> {
            let conv = match o.resume {
                Some(c) => {
                    lock(&s.st).replay = true;
                    let r = self.call(
                        &s,
                        "session/load",
                        json!({ "sessionId": c, "cwd": o.folder, "mcpServers": [] }),
                        120,
                    );
                    lock(&s.st).replay = false;
                    r?;
                    c.to_string()
                }
                None => {
                    let r = self.call(
                        &s,
                        "session/new",
                        json!({ "cwd": o.folder, "mcpServers": [] }),
                        120,
                    )?;
                    r["sessionId"]
                        .as_str()
                        .map(String::from)
                        .ok_or("Antigravity 가 대화 번호를 주지 않았어요")?
                }
            };
            if let Some(m) = o.model.filter(|m| !m.is_empty()) {
                self.call(
                    &s,
                    "session/set_model",
                    json!({ "sessionId": conv, "modelId": m }),
                    30,
                )?;
            }
            if let Some(m) = o.mode.filter(|m| !m.is_empty()) {
                self.call(
                    &s,
                    "session/set_mode",
                    json!({ "sessionId": conv, "modeId": m }),
                    30,
                )?;
            }
            Ok(conv)
        })();
        let conv = match opened {
            Ok(c) => c,
            Err(e) => {
                kill(&s);
                return Err(e);
            }
        };
        lock(&s.st).loaded = true;
        *lock(&s.conv) = conv.clone();
        let first = lock(&self.recs).get(o.sid).and_then(|r| r.first.clone());
        let rec = Rec {
            sid: o.sid.to_string(),
            conv,
            folder: o.folder.to_string(),
            started_at: now(),
            model: o.model.map(String::from),
            mode: o.mode.map(String::from),
            first,
        };
        lock(&self.recs).insert(o.sid.to_string(), rec);
        if let Some(old) = lock(&self.sess).insert(o.sid.to_string(), s) {
            kill(&old);
        }
        self.persist();
        Ok(o.sid.to_string())
    }

    /// 통로가 없거나 끊겼으면(앱을 다시 켠 뒤) 그 대화를 다시 연다
    pub fn reopen(&self, sid: &str, env: Vec<(String, String)>) -> Result<(), String> {
        if self
            .sess(sid)
            .is_some_and(|s| s.alive() && lock(&s.st).loaded)
        {
            return Ok(());
        }
        let r = lock(&self.recs)
            .get(sid)
            .cloned()
            .ok_or("Antigravity 앱 세션이 아니에요")?;
        self.start(Start {
            sid,
            folder: &r.folder,
            model: r.model.as_deref(),
            mode: r.mode.as_deref(),
            resume: Some(&r.conv),
            env,
        })
        .map(|_| ())
    }

    /// 글을 보낸다 → 차례 id
    pub fn send(&self, sid: &str, text: &str) -> Result<u64, String> {
        let s = self
            .sess(sid)
            .filter(|s| s.alive())
            .ok_or("Antigravity 통로가 닫혔어요")?;
        let id = prompt(&s, &self.next, text)?;
        let mut g = lock(&self.recs);
        if let Some(r) = g.get_mut(sid).filter(|r| r.first.is_none()) {
            r.first = Some(fleet_core::records::cut(
                &text.split_whitespace().collect::<Vec<_>>().join(" "),
                60,
            ));
            drop(g);
            self.persist();
        }
        Ok(id)
    }

    /// 사람이 대화창에서 보낸 말: 쉬는 중이면 바로, 일하는 중이면 차례가 끝난 뒤 보낸다 (ACP 에는 도는 차례에 끼워 넣기가 없다)
    pub fn say(&self, sid: &str, text: &str) -> Result<&'static str, String> {
        let s = self
            .sess(sid)
            .filter(|s| s.alive())
            .ok_or("Antigravity 통로가 닫혔어요. 도우미에게 부탁하면 다시 열려요")?;
        if lock(&s.st).busy {
            lock(&s.st).queue.push(text.to_string());
            return Ok("queued");
        }
        self.send(sid, text).map(|_| "turn")
    }

    /// 지금 차례를 멈춘다
    pub fn interrupt(&self, sid: &str) -> Result<(), String> {
        let Some(s) = self.sess(sid) else {
            return Ok(());
        };
        let conv = self.thread(sid).ok_or("Antigravity 앱 세션이 아니에요")?;
        // 묻는 중이면 그 허락은 취소로 답하고 멈춘다
        let asks: Vec<Pending> = std::mem::take(&mut lock(&s.st).asks);
        for p in asks {
            let _ = s.write(&json!({ "jsonrpc": "2.0", "id": p.rpc, "result": { "outcome": { "outcome": "cancelled" } } }));
        }
        lock(&s.st).queue.clear();
        s.write(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": conv } }))
    }

    /// 세션을 놓는다 (agy 대화는 agy 기록에 그대로 남는다)
    pub fn stop(&self, sid: &str) {
        let _ = self.interrupt(sid);
        lock(&self.recs).remove(sid);
        if let Some(s) = lock(&self.sess).remove(sid) {
            kill(&s);
        }
        self.persist();
    }

    /// 허락에 답한다 (key 는 그 허락의 번호)
    pub fn answer(&self, sid: &str, key: &str, d: Decision) -> Result<(), String> {
        let s = self.sess(sid).ok_or("Antigravity 앱 세션이 아니에요")?;
        let p = {
            let mut l = lock(&s.st);
            let at = l
                .asks
                .iter()
                .position(|p| p.ask.id == key)
                .ok_or("지금은 묻고 있지 않아요 (이미 답했을 수 있어요)")?;
            l.asks.remove(at)
        };
        let pick = |kinds: &[&str]| {
            p.options
                .iter()
                .find(|(_, k)| kinds.contains(&k.as_str()))
                .map(|(id, _)| id.clone())
        };
        let opt = match d {
            Decision::Accept => pick(&["allow_once", "allow_always"]),
            Decision::AcceptAlways => pick(&["allow_always", "allow_once"]),
            Decision::Decline => pick(&["reject_once", "reject_always"]),
        };
        let outcome = match opt {
            Some(id) => json!({ "outcome": "selected", "optionId": id }),
            None => json!({ "outcome": "cancelled" }),
        };
        s.write(&json!({ "jsonrpc": "2.0", "id": p.rpc, "result": { "outcome": outcome } }))
    }

    /// 이 허락에 "늘 허락" 보기가 있나
    pub fn can_always(&self, sid: &str) -> bool {
        self.sess(sid).is_some_and(|s| {
            lock(&s.st)
                .asks
                .first()
                .is_some_and(|p| p.options.iter().any(|(_, k)| k == "allow_always"))
        })
    }

    /// 끝난 차례면 (stopReason, 오류)
    pub fn turn_done(&self, sid: &str, turn: u64) -> Option<(String, Option<String>)> {
        self.sess(sid)
            .and_then(|s| lock(&s.st).done.get(&turn).cloned())
    }

    /// 그 차례의 답 글
    pub fn answer_of(&self, sid: &str, turn: u64) -> Option<String> {
        self.sess(sid)
            .and_then(|s| lock(&s.st).answers.get(&turn).cloned())
    }

    pub fn running(&self, sid: &str) -> bool {
        self.sess(sid).is_some_and(|s| lock(&s.st).busy)
    }

    /// 통로가 살아 있나 (끊겼으면 다음에 보낼 때 다시 연다)
    pub fn alive(&self, sid: &str) -> bool {
        self.sess(sid).is_some_and(|s| s.alive())
    }

    /// 화면에 보일 대화 (최근 max 줄)
    pub fn events(&self, sid: &str, max: usize) -> Vec<Event> {
        self.sess(sid)
            .map(|s| {
                let l = lock(&s.st);
                let from = l.events.len().saturating_sub(max);
                l.events[from..].to_vec()
            })
            .unwrap_or_default()
    }

    pub fn state(&self, sid: &str) -> Option<HostState> {
        let rec = lock(&self.recs).get(sid).cloned()?;
        let s = self.sess(sid);
        let (busy, asks, error, sent) = match &s {
            Some(s) => {
                let l = lock(&s.st);
                (
                    l.busy,
                    l.asks.iter().map(|p| p.ask.clone()).collect(),
                    l.error.clone(),
                    l.sent,
                )
            }
            None => (false, Vec::new(), None, 0),
        };
        Some(HostState {
            sid: rec.sid,
            folder: rec.folder,
            alive: true,
            busy,
            model: rec.model,
            permission_mode: rec.mode,
            error,
            started_at: rec.started_at,
            ended_at: None,
            sent,
            first: rec.first,
            asks,
            ..Default::default()
        })
    }

    pub fn list(&self) -> Vec<HostState> {
        let sids: Vec<String> = lock(&self.recs).keys().cloned().collect();
        let mut v: Vec<HostState> = sids.iter().filter_map(|s| self.state(s)).collect();
        v.sort_by_key(|h| std::cmp::Reverse(h.started_at));
        v
    }
}

fn kill(s: &Sess) {
    s.dead.store(true, Ordering::SeqCst);
    lock(&s.stdin).take();
    if let Some(mut c) = lock(&s.child).take() {
        let _ = c.kill();
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    }
}

fn push_event(list: &mut Vec<Event>, e: Event) {
    list.push(e);
    if list.len() > 400 {
        list.drain(..list.len() - 400);
    }
}

/// 통로의 출력: 답은 기다리는 곳으로(session/prompt 의 답이면 차례 끝), 알림은 대화·답 글로, 허락 요청은 묻는 것으로
fn read_loop(
    s: Arc<Sess>,
    next: Arc<AtomicU64>,
    stdout: std::process::ChildStdout,
    cb: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    let notify = || {
        if let Some(f) = &cb {
            f();
        }
    };
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let method = v["method"].as_str().map(String::from);
        match (v.get("id"), method) {
            (Some(id), None) => {
                let n = id.as_u64().unwrap_or(0);
                // 도는 차례의 끝
                let is_turn =
                    lock(&s.st).answers.contains_key(&n) && !lock(&s.st).done.contains_key(&n);
                if is_turn {
                    let (reason, err) = match v.get("error") {
                        Some(e) => (
                            "failed".to_string(),
                            e["message"].as_str().map(String::from),
                        ),
                        None => (
                            v["result"]["stopReason"]
                                .as_str()
                                .unwrap_or("end_turn")
                                .to_string(),
                            None,
                        ),
                    };
                    let queued = {
                        let mut l = lock(&s.st);
                        if reason == "failed" {
                            l.error = err.clone();
                        }
                        l.done.insert(n, (reason, err));
                        if l.turn == Some(n) {
                            l.turn = None;
                            l.busy = false;
                        }
                        l.asks.clear();
                        if l.done.len() > 100 {
                            let mut keys: Vec<u64> = l.done.keys().copied().collect();
                            keys.sort();
                            for k in keys.iter().take(l.done.len() - 100) {
                                l.done.remove(k);
                                l.answers.remove(k);
                            }
                        }
                        if l.queue.is_empty() {
                            None
                        } else {
                            Some(l.queue.remove(0))
                        }
                    };
                    // 일하는 중에 사람이 보낸 말: 이제 보낸다
                    if let Some(text) = queued {
                        let _ = prompt(&s, &next, &text);
                    }
                    notify();
                } else if let Some(tx) = lock(&s.waiting).remove(&n) {
                    let _ = tx.send(v);
                }
            }
            (Some(id), Some(m)) => {
                on_request(&s, id.clone(), &m, &v["params"]);
                notify();
            }
            (None, Some(m)) if m == "session/update" => on_update(&s, &v["params"]["update"]),
            _ => {}
        }
    }
    s.dead.store(true, Ordering::SeqCst);
    lock(&s.stdin).take();
    lock(&s.waiting).clear();
    {
        let mut l = lock(&s.st);
        l.loaded = false;
        if l.busy {
            l.busy = false;
            if let Some(t) = l.turn.take() {
                l.done.insert(
                    t,
                    ("failed".into(), Some("Antigravity 통로가 끊겼어요".into())),
                );
            }
        }
        l.asks.clear();
        l.queue.clear();
    }
    notify();
}

/// 차례 하나를 보낸다 (session/prompt — 그 요청의 답이 오면 차례가 끝난 것) → 차례 id
fn prompt(s: &Sess, next: &AtomicU64, text: &str) -> Result<u64, String> {
    let conv = lock(&s.conv).clone();
    let id = next.fetch_add(1, Ordering::SeqCst);
    {
        let mut l = lock(&s.st);
        l.busy = true;
        l.turn = Some(id);
        l.sent += 1;
        l.error = None;
        l.answers.insert(id, String::new());
        push_event(
            &mut l.events,
            Event {
                kind: "user",
                text: text.to_string(),
                ok: None,
                at: Some(iso_now()),
            },
        );
    }
    if let Err(e) = s.write(&json!({ "jsonrpc": "2.0", "id": id, "method": "session/prompt", "params": { "sessionId": conv, "prompt": [{ "type": "text", "text": text }] } })) {
        let mut l = lock(&s.st);
        l.busy = false;
        l.turn = None;
        return Err(e);
    }
    Ok(id)
}

fn on_update(s: &Sess, u: &Value) {
    let mut l = lock(&s.st);
    let kind = u["sessionUpdate"].as_str().unwrap_or("");
    match kind {
        "agent_message_chunk" | "user_message_chunk" => {
            let text = u["content"]["text"].as_str().unwrap_or("");
            if text.is_empty() {
                return;
            }
            let role = if kind == "user_message_chunk" {
                "user"
            } else {
                "text"
            };
            // 차례의 답 글 (다시 보내 주는 지난 대화는 빼고)
            if role == "text"
                && !l.replay
                && let Some(t) = l.turn
                && let Some(a) = l.answers.get_mut(&t)
            {
                a.push_str(text);
            }
            match l.events.last_mut() {
                Some(e) if e.kind == role => e.text.push_str(text),
                _ => push_event(
                    &mut l.events,
                    Event {
                        kind: role,
                        text: text.to_string(),
                        ok: None,
                        at: Some(iso_now()),
                    },
                ),
            }
        }
        "tool_call" => {
            let title = tool_line(u);
            // 도구 뒤의 답은 새 문단으로
            if !l.replay
                && let Some(t) = l.turn
                && let Some(a) = l.answers.get_mut(&t)
                && !a.is_empty()
                && !a.ends_with("\n\n")
            {
                a.push_str("\n\n");
            }
            push_event(
                &mut l.events,
                Event {
                    kind: "tool",
                    text: title,
                    ok: None,
                    at: Some(iso_now()),
                },
            );
        }
        "tool_call_update" => {
            let status = u["status"].as_str().unwrap_or("");
            if (status == "failed" || status == "completed")
                && let Some(e) = l.events.iter_mut().rev().find(|e| e.kind == "tool")
                && e.ok.is_none()
            {
                e.ok = Some(status == "completed");
            }
        }
        _ => {}
    }
}

/// 도구 줄: 다른 에이전트 대화와 같은 "도구이름 내용" 모양 (Bash echo hi · Read 경로 · MCP helper_list)
fn tool_line(u: &Value) -> String {
    let raw = &u["rawInput"];
    let path = u["locations"][0]["path"]
        .as_str()
        .or(raw["Path"].as_str())
        .or(raw["TargetFile"].as_str())
        .or(raw["AbsolutePath"].as_str());
    let title = u["title"].as_str().unwrap_or("");
    if u["name"] == "call_mcp_tool" {
        return format!("MCP {}", raw["ToolName"].as_str().unwrap_or(title));
    }
    let (name, what) = match u["kind"].as_str().unwrap_or("") {
        "execute" => (
            "Bash",
            raw["CommandLine"].as_str().unwrap_or(title).to_string(),
        ),
        "read" => ("Read", path.unwrap_or(title).to_string()),
        "edit" => ("Edit", path.unwrap_or(title).to_string()),
        "delete" => ("Delete", path.unwrap_or(title).to_string()),
        "move" => ("Move", path.unwrap_or(title).to_string()),
        "search" => ("Search", title.to_string()),
        "fetch" => ("Fetch", title.to_string()),
        _ => (u["name"].as_str().unwrap_or("Tool"), title.to_string()),
    };
    if what.is_empty() {
        name.to_string()
    } else {
        format!("{name} {what}")
    }
}

fn on_request(s: &Sess, rpc: Value, method: &str, p: &Value) {
    if method != "session/request_permission" {
        let _ = s.write(&json!({ "jsonrpc": "2.0", "id": rpc, "error": { "code": -32601, "message": format!("hudson-fleet 은 {method} 에 답하지 않아요") } }));
        return;
    }
    let tc = &p["toolCall"];
    let options: Vec<(String, String)> = p["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            Some((
                o["optionId"].as_str()?.to_string(),
                o["kind"].as_str().unwrap_or("").to_string(),
            ))
        })
        .collect();
    let name = tc["name"].as_str().unwrap_or("").to_string();
    let title = tc["title"].as_str().unwrap_or("").to_string();
    // 작업 기록 도구(hudson-fleet MCP)는 묻지 않고 허락 (call_mcp_tool 의 ServerName)
    let ours = tc["rawInput"]["ServerName"] == "hudson-fleet"
        || tc["args"]["ServerName"] == "hudson-fleet";
    if ours
        && let Some((id, _)) = options
            .iter()
            .find(|(_, k)| k == "allow_once" || k == "allow_always")
    {
        let _ = s.write(&json!({ "jsonrpc": "2.0", "id": rpc, "result": { "outcome": { "outcome": "selected", "optionId": id } } }));
        return;
    }
    let kind = tc["kind"].as_str().unwrap_or("");
    let tool = match kind {
        "execute" => "Bash",
        "edit" | "delete" | "move" => "Edit",
        _ => "Tool",
    };
    let cmd = tc["rawInput"]["CommandLine"].as_str().map(String::from);
    let key = format!(
        "ag{}",
        rpc.as_u64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| rpc.to_string().trim_matches('"').to_string())
    );
    let ask = HostAsk {
        id: key,
        tool: tool.into(),
        input: tc["rawInput"].clone(),
        description: Some(cmd.unwrap_or(if title.is_empty() { name } else { title })),
        blocked_path: None,
        session_edits: options.iter().any(|(_, k)| k == "allow_always"),
        question: false,
        at: now(),
    };
    lock(&s.st).asks.push(Pending { rpc, options, ask });
}
