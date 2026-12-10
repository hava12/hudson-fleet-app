//! 앱 세션: 이 앱이 Claude Code 를 "프로그램이 조종하는 모드"(stream-json 입출력)로 띄워 붙잡고 있는 세션.
//!
//! - 사람의 말과 `/` 명령을 입력 통로로 그대로 보낸다 (Claude 데스크톱 앱·VS Code 와 같은 방식). 동료 메시지가 아니라 사람의 말이다.
//! - 출력 통로로 상태(작업 중·쉬는 중), 모델, 쓸 수 있는 명령 목록(설명 포함)이 온다.
//! - 대화는 Claude Code 가 평소처럼 대화 기록 파일에 남기므로 화면은 그 파일을 읽는다.
//! - 허락이 필요한 일(파일 고치기, 명령 실행 등)과 보기 중에 고르는 질문은 앱에 묻는다 (`--permission-prompt-tool stdio`).
//!   세션은 답이 올 때까지 기다리고, 앱 화면에 [허락]·[거절] 카드나 보기 버튼이 뜬다.
//! - 앱이 꺼지면 입력 통로가 닫혀 세션도 끝난다. 대화는 남아 같은 번호로 이어 갈 수 있다.

use crate::{live::Live, records::cut, runner::SESSION_VARS};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// 앱 세션의 지금 상태 (화면에 보낸다)
#[derive(Clone, Default, Serialize)]
pub struct HostState {
    pub sid: String,
    pub folder: String,
    /// 프로세스가 살아 있는지
    pub alive: bool,
    /// 보낸 말을 처리하는 중인지 (결과가 오면 false)
    pub busy: bool,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    /// 마지막 오류 (결과 오류, 끝날 때의 오류 출력)
    pub error: Option<String>,
    pub started_at: i64,
    /// 끝난 때 (살아 있으면 없음)
    pub ended_at: Option<i64>,
    /// 보낸 말의 수
    pub sent: u32,
    /// 처음 보낸 말 (Claude Code 가 제목을 붙이기 전까지 제목 대신 쓴다)
    pub first: Option<String>,
    /// 세션이 앱에 묻고 답을 기다리는 것들 (오래된 것 먼저)
    pub asks: Vec<Ask>,
    /// 지금까지 온 결과(result)의 수 — 보낸 말이 몇 번째 결과 뒤에 보냈는지로 그 말의 결과를 찾는다
    #[serde(skip)]
    pub results: u64,
    /// 최근 결과들 (번호, 결과 글, 오류인지, subtype). 30개까지
    #[serde(skip)]
    pub recent: Vec<(u64, String, bool, String)>,
}

/// 세션이 앱에 묻는 것: 도구를 써도 되는지, 또는 보기 중에 고르라는 질문(AskUserQuestion)
#[derive(Clone, Serialize)]
pub struct Ask {
    /// 답할 때 쓰는 번호 (Claude Code 의 request_id)
    pub id: String,
    /// 도구 이름 (Bash, Write, Edit, AskUserQuestion ...)
    pub tool: String,
    /// 그 도구가 받을 입력 그대로 (명령, 파일 경로·내용, 질문과 보기)
    pub input: Value,
    /// Claude Code 가 붙인 짧은 설명 (명령 그 자체나 파일 이름)
    pub description: Option<String>,
    /// 허락이 필요한 까닭이 된 경로 (작업 폴더 밖 등)
    pub blocked_path: Option<String>,
    /// "이 세션 동안 파일 고치기는 묻지 않기"를 고를 수 있는지 (Claude Code 가 그렇게 제안했을 때)
    pub session_edits: bool,
    /// 보기 중에 고르는 질문인지
    pub question: bool,
    pub at: i64,
}

/// 앱이 묻는 것에 하는 답
pub enum Reply<'a> {
    Allow,
    /// 허락하고, 이 세션이 끝날 때까지 파일 고치기는 묻지 않게 한다 (설정 파일은 건드리지 않는다)
    AllowEdits,
    /// 거절. 할 말이 있으면 세션에 그대로 전한다
    Deny(&'a str),
    /// 보기 질문의 답 {질문: 고른 보기(여럿이면 ", " 로 이음)}
    Answers(Value),
}

/// 명령 목록: 시작할 때 Claude Code 가 알려 준다
#[derive(Clone, Default, Serialize)]
pub struct Commands {
    /// [{name, description, argumentHint, aliases?}]
    pub commands: Vec<Value>,
    /// 터미널에서만 되는 명령 이름 (doctor, color 같은)
    pub terminal_only: Vec<String>,
}

struct Hosted {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    st: Mutex<HostState>,
    cmds: Mutex<Commands>,
    /// 시작 인사(initialize)에 답이 왔는지
    ready: Mutex<bool>,
    stderr: Mutex<Vec<String>>,
    /// 오류 출력을 끝까지 읽었는지
    stderr_done: Mutex<bool>,
}

pub struct Host {
    claude: String,
    live: Arc<Live>,
    /// 상태가 바뀌면(결과·질문·끝남) 부르는 것: 도우미 기계가 1초를 기다리지 않고 바로 한 걸음 가게
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    map: Mutex<HashMap<String, Arc<Hosted>>>,
    /// 가장 최근에 받은 명령 목록 (끝난 세션 입력창의 자동완성에 쓴다)
    last_cmds: Arc<Mutex<Commands>>,
    /// 폴더마다 받아 둔 명령 목록 (앱 세션이 없을 때 잠깐 띄워 받은 것)
    probed: Mutex<HashMap<String, Commands>>,
}

/// 새 앱 세션 띄우기
pub struct Start<'a> {
    /// 이 폴더에서 연다 (이어 가기면 그 세션의 폴더)
    pub folder: &'a str,
    /// 이어 갈 세션 id. 없으면 새 세션
    pub resume: Option<&'a str>,
    /// 모델·effort (talk::model_args)
    pub extra: &'a [String],
    /// 띄우자마자 보낼 첫 말
    pub text: Option<&'a str>,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 새 세션 id (UUID v4)
pub fn new_sid() -> String {
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        b = (t ^ (std::process::id() as u128) << 64).to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

impl Host {
    pub fn new(claude: &str, live: Arc<Live>) -> Self {
        Self { claude: claude.to_string(), live, on_change: Mutex::default(), map: Mutex::default(), last_cmds: Arc::default(), probed: Mutex::default() }
    }

    /// 상태가 바뀔 때 부를 것을 정한다
    pub fn set_on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *self.on_change.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    fn changed_cb(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.on_change.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 보낸 말(send 가 돌려준 번호) 뒤에 온 첫 결과 → (결과 글, 오류인지, subtype)
    pub fn result_after(&self, sid: &str, n: u64) -> Option<(String, bool, String)> {
        let h = self.get(sid)?;
        let st = h.st.lock().unwrap_or_else(|e| e.into_inner());
        st.recent.iter().find(|r| r.0 > n).map(|r| (r.1.clone(), r.2, r.3.clone()))
    }

    /// 프로세스가 끝날 때까지 기다린다 (길어야 secs 초) → 끝났으면 true
    pub fn wait_exit(&self, sid: &str, secs: u64) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(secs) {
            if !self.is_hosted(sid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        !self.is_hosted(sid)
    }

    fn get(&self, sid: &str) -> Option<Arc<Hosted>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).get(sid).cloned()
    }

    /// 앱 세션을 띄운다. 시작 인사에 답이 올 때까지(길어야 15초) 기다려, 바로 끝나 버리면 그 까닭을 돌려준다
    pub fn start(&self, o: Start) -> Result<String, String> {
        if !Path::new(o.folder).is_dir() {
            return Err(format!("폴더가 없어요: {}", o.folder));
        }
        let sid = match o.resume {
            Some(s) if crate::records::valid_sid(s) => s.to_string(),
            Some(_) => return Err("세션 번호가 올바르지 않아요".into()),
            None => new_sid(),
        };
        if self.get(&sid).is_some_and(|h| h.st.lock().unwrap_or_else(|e| e.into_inner()).alive) {
            return Ok(sid);
        }
        let mut cmd = Command::new(&self.claude);
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--permission-prompt-tool", "stdio"]);
        if o.resume.is_some() {
            cmd.args(["--resume", &sid]);
        } else {
            cmd.args(["--session-id", &sid]);
        }
        cmd.args(o.extra).current_dir(o.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for v in SESSION_VARS {
            cmd.env_remove(v);
        }
        let mut child = cmd.spawn().map_err(|e| format!("claude 를 실행하지 못했어요: {e}"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("claude 출력을 읽지 못했어요")?;
        let stderr = child.stderr.take();
        let h = Arc::new(Hosted {
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            st: Mutex::new(HostState { sid: sid.clone(), folder: o.folder.to_string(), alive: true, started_at: now(), ..Default::default() }),
            cmds: Mutex::default(),
            ready: Mutex::new(false),
            stderr: Mutex::default(),
            stderr_done: Mutex::new(stderr.is_none()),
        });
        self.map.lock().unwrap_or_else(|e| e.into_inner()).insert(sid.clone(), h.clone());
        self.live.set_hosted(&sid, true);
        // 오류 출력은 끝의 몇 줄만 둔다
        if let Some(err) = stderr {
            let h2 = h.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let mut g = h2.stderr.lock().unwrap_or_else(|e| e.into_inner());
                    g.push(line);
                    if g.len() > 20 {
                        g.remove(0);
                    }
                }
                *h2.stderr_done.lock().unwrap_or_else(|e| e.into_inner()) = true;
            });
        }
        {
            let (h2, live, last, cb) = (h.clone(), self.live.clone(), self.last_cmds.clone(), self.changed_cb());
            std::thread::spawn(move || read_loop(h2, stdout, live, last, cb));
        }
        write_line(&h, &json!({ "type": "control_request", "request_id": "hf-init", "request": { "subtype": "initialize" } }))?;
        let t0 = Instant::now();
        loop {
            if *h.ready.lock().unwrap_or_else(|e| e.into_inner()) {
                break;
            }
            let st = h.st.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !st.alive {
                return Err(st.error.unwrap_or_else(|| "세션이 바로 끝났어요".into()));
            }
            if t0.elapsed() > Duration::from_secs(15) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Some(t) = o.text.map(str::trim).filter(|t| !t.is_empty()) {
            self.send(&sid, t)?;
        }
        Ok(sid)
    }

    /// 사람의 말이나 `/` 명령을 보낸다. 일하는 중이면 Claude Code 가 받아 두었다가 차례로 처리한다.
    /// → 보낼 때까지 온 결과 수 (이 말의 결과는 그보다 큰 번호로 온다: result_after)
    pub fn send(&self, sid: &str, text: &str) -> Result<u64, String> {
        let h = self.get(sid).ok_or("앱 세션이 아니에요")?;
        if !h.st.lock().unwrap_or_else(|e| e.into_inner()).alive {
            return Err("세션이 끝났어요. 다시 보내면 같은 번호로 이어서 열어요".into());
        }
        write_line(&h, &json!({ "type": "user", "message": { "role": "user", "content": text } }))?;
        let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = true;
        st.sent += 1;
        if st.first.is_none() {
            st.first = Some(cut(&text.split_whitespace().collect::<Vec<_>>().join(" "), 60));
        }
        st.error = None;
        Ok(st.results)
    }

    /// 하던 일을 멈춘다 (Esc 와 같다)
    pub fn interrupt(&self, sid: &str) -> Result<(), String> {
        let h = self.get(sid).ok_or("앱 세션이 아니에요")?;
        write_line(&h, &json!({ "type": "control_request", "request_id": format!("hf-int-{}", now()), "request": { "subtype": "interrupt" } }))
    }

    /// 세션을 닫는다: 하던 일을 멈추고 입력 통로를 닫는다. 10초 안에 끝나지 않으면 끈다
    pub fn stop(&self, sid: &str) -> Result<(), String> {
        let h = self.get(sid).ok_or("앱 세션이 아니에요")?;
        let _ = self.interrupt(sid);
        h.stdin.lock().unwrap_or_else(|e| e.into_inner()).take();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            if h.st.lock().unwrap_or_else(|e| e.into_inner()).alive {
                let _ = h.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
        });
        Ok(())
    }

    /// 세션이 물은 것에 답한다. 이미 답했거나 세션이 취소한 질문이면 오류
    pub fn answer(&self, sid: &str, id: &str, reply: Reply) -> Result<(), String> {
        let h = self.get(sid).ok_or("앱 세션이 아니에요")?;
        let ask = {
            let st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.asks.iter().find(|a| a.id == id).cloned().ok_or("이미 답했거나 세션이 거둔 질문이에요")?
        };
        let resp = match reply {
            Reply::Allow => json!({ "behavior": "allow", "updatedInput": ask.input }),
            Reply::AllowEdits if ask.session_edits => json!({
                "behavior": "allow", "updatedInput": ask.input,
                "updatedPermissions": [{ "type": "setMode", "mode": "acceptEdits", "destination": "session" }],
            }),
            Reply::AllowEdits => return Err("이 질문은 세션 동안 허락을 고를 수 없어요".into()),
            Reply::Deny(m) => {
                let m = m.trim();
                let msg = if m.is_empty() { "사용자가 앱에서 거절했어요".to_string() } else { format!("사용자가 앱에서 거절하며 남긴 말: {m}") };
                json!({ "behavior": "deny", "message": msg })
            }
            Reply::Answers(a) => {
                if !ask.question || !a.is_object() {
                    return Err("보기 질문의 답이 아니에요".into());
                }
                let mut input = ask.input.clone();
                input["answers"] = a;
                json!({ "behavior": "allow", "updatedInput": input })
            }
        };
        write_line(&h, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": resp } }))?;
        let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
        st.asks.retain(|a| a.id != id);
        if matches!(reply_mode(&resp), Some("acceptEdits")) {
            st.permission_mode = Some("acceptEdits".into());
        }
        self.live.set_asking(sid, !st.asks.is_empty());
        Ok(())
    }

    /// 살아 있는 앱 세션인지
    pub fn is_hosted(&self, sid: &str) -> bool {
        self.get(sid).is_some_and(|h| h.st.lock().unwrap_or_else(|e| e.into_inner()).alive)
    }

    pub fn state(&self, sid: &str) -> Option<HostState> {
        self.get(sid).map(|h| h.st.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// 살아 있는 앱 세션들. 끝난 지 10분 넘은 것은 목록에서 지운다
    pub fn list(&self) -> Vec<HostState> {
        let mut g = self.map.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|_, h| {
            let st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.alive || now() - st.ended_at.unwrap_or(st.started_at) < 600
        });
        g.values().map(|h| h.st.lock().unwrap_or_else(|e| e.into_inner()).clone()).filter(|s| s.alive).collect()
    }

    /// 이 세션에서 쓸 수 있는 명령. 앱 세션이 아니면 가장 최근에 받은 목록
    pub fn commands(&self, sid: Option<&str>) -> Commands {
        if let Some(h) = sid.and_then(|s| self.get(s)) {
            let c = h.cmds.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !c.commands.is_empty() {
                return c;
            }
        }
        self.last_cmds.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// 답에 담은 모드 바꾸기 (세션 동안 파일 고치기 허락)
fn reply_mode(resp: &Value) -> Option<&str> {
    resp["updatedPermissions"].as_array()?.iter().find(|p| p["type"] == "setMode").and_then(|p| p["mode"].as_str())
}

impl Host {
    /// 그 폴더에서 쓸 수 있는 `/` 명령. 앱 세션이 없어도 되게 Claude Code 를 잠깐 띄워 시작 인사로만 받는다
    /// (모델을 부르지 않고 대화도 남기지 않음). 폴더마다 한 번 받아 둔다. 프로젝트 스킬이 폴더마다 달라서다
    pub fn commands_in(&self, folder: &str) -> Commands {
        if let Some(c) = self.probed.lock().unwrap_or_else(|e| e.into_inner()).get(folder) {
            return c.clone();
        }
        let c = self.probe(folder).unwrap_or_default();
        if !c.commands.is_empty() {
            self.probed.lock().unwrap_or_else(|e| e.into_inner()).insert(folder.to_string(), c.clone());
            *self.last_cmds.lock().unwrap_or_else(|e| e.into_inner()) = c.clone();
        }
        c
    }

    fn probe(&self, folder: &str) -> Option<Commands> {
        if !Path::new(folder).is_dir() {
            return None;
        }
        let mut cmd = Command::new(&self.claude);
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence"])
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for v in SESSION_VARS {
            cmd.env_remove(v);
        }
        let mut child = cmd.spawn().ok()?;
        let mut stdin = child.stdin.take()?;
        let out = child.stdout.take()?;
        let _ = writeln!(stdin, "{}", json!({ "type": "control_request", "request_id": "hf-init", "request": { "subtype": "initialize" } }));
        let _ = stdin.flush();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if v["type"] == "control_response" && v["response"]["request_id"] == "hf-init" {
                    let _ = tx.send(v);
                    break;
                }
            }
        });
        let v = rx.recv_timeout(Duration::from_secs(20)).ok();
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        let commands = v?["response"]["response"]["commands"].as_array()?.clone();
        // 터미널에서는 터미널 전용 명령도 되므로 비워 둔다
        Some(Commands { commands, terminal_only: Vec::new() })
    }
}

fn write_line(h: &Hosted, v: &Value) -> Result<(), String> {
    let mut g = h.stdin.lock().unwrap_or_else(|e| e.into_inner());
    let w = g.as_mut().ok_or("세션 입력이 닫혔어요")?;
    w.write_all(format!("{v}\n").as_bytes()).and_then(|_| w.flush()).map_err(|e| format!("세션에 보내지 못했어요: {e}"))
}

/// 출력 통로를 읽어 상태를 고친다. 끝나면 오류 출력을 남기고 앱 세션 표시를 지운다
fn read_loop(h: Arc<Hosted>, out: std::process::ChildStdout, live: Arc<Live>, last: Arc<Mutex<Commands>>, cb: Option<Arc<dyn Fn() + Send + Sync>>) {
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        apply(&h, &v, &last, &live);
        if let Some(f) = &cb
            && matches!(v["type"].as_str(), Some("result" | "control_request" | "control_cancel_request"))
        {
            f();
        }
    }
    let code = h.child.lock().unwrap_or_else(|e| e.into_inner()).wait().ok().and_then(|s| s.code());
    for _ in 0..20 {
        if *h.stderr_done.lock().unwrap_or_else(|e| e.into_inner()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let tail = h.stderr.lock().unwrap_or_else(|e| e.into_inner()).join("\n");
    let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
    st.alive = false;
    st.ended_at = Some(now());
    st.busy = false;
    st.asks.clear();
    live.set_asking(&st.sid, false);
    if code != Some(0) && st.error.is_none() {
        let why = if tail.trim().is_empty() { format!("세션이 끝났어요 (코드 {})", code.map_or("?".into(), |c| c.to_string())) } else { cut(tail.trim(), 400) };
        st.error = Some(why);
    }
    live.set_hosted(&st.sid, false);
    drop(st);
    if let Some(f) = &cb {
        f();
    }
}

fn apply(h: &Hosted, v: &Value, last: &Mutex<Commands>, live: &Live) {
    match (v["type"].as_str().unwrap_or(""), v["subtype"].as_str().unwrap_or("")) {
        ("control_response", _) if v["response"]["request_id"] == "hf-init" => {
            let r = &v["response"]["response"];
            {
                let mut c = h.cmds.lock().unwrap_or_else(|e| e.into_inner());
                c.commands = r["commands"].as_array().cloned().unwrap_or_default();
                if !c.commands.is_empty() {
                    *last.lock().unwrap_or_else(|e| e.into_inner()) = c.clone();
                }
            }
            if let Some(m) = r["current_permission_mode"].as_str() {
                h.st.lock().unwrap_or_else(|e| e.into_inner()).permission_mode = Some(m.to_string());
            }
            *h.ready.lock().unwrap_or_else(|e| e.into_inner()) = true;
        }
        ("system", "init") => {
            let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.model = v["model"].as_str().map(String::from);
            st.permission_mode = v["permissionMode"].as_str().map(String::from).or(st.permission_mode.take());
            drop(st);
            if let Some(t) = v["terminal_slash_commands"].as_array() {
                let mut c = h.cmds.lock().unwrap_or_else(|e| e.into_inner());
                c.terminal_only = t.iter().filter_map(|x| x.as_str().map(String::from)).collect();
                let mut l = last.lock().unwrap_or_else(|e| e.into_inner());
                l.terminal_only = c.terminal_only.clone();
            }
        }
        // 허락이 필요하거나 보기 질문이 생겼다: 답할 때까지 세션이 기다린다
        ("control_request", _) => {
            let id = v["request_id"].as_str().unwrap_or("").to_string();
            let r = &v["request"];
            if r["subtype"] != "can_use_tool" || id.is_empty() {
                // 앱이 아직 다루지 못하는 요청은 바로 거절해 세션이 멈춰 있지 않게 한다
                let _ = write_line(h, &json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": "hudson-fleet 앱이 아직 다루지 못하는 요청이에요" } }));
                return;
            }
            let tool = r["tool_name"].as_str().unwrap_or("").to_string();
            let session_edits = r["permission_suggestions"]
                .as_array()
                .is_some_and(|l| l.iter().any(|p| p["type"] == "setMode" && p["mode"] == "acceptEdits" && p["destination"] == "session"));
            let ask = Ask {
                id,
                question: tool == "AskUserQuestion",
                tool,
                input: r["input"].clone(),
                description: r["description"].as_str().map(String::from),
                blocked_path: r["blocked_path"].as_str().map(String::from),
                session_edits,
                at: now(),
            };
            let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.asks.push(ask);
            live.set_asking(&st.sid, true);
        }
        // 멈추기 등으로 세션이 질문을 거뒀다
        ("control_cancel_request", _) => {
            let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.asks.retain(|a| v["request_id"] != a.id.as_str());
            live.set_asking(&st.sid, !st.asks.is_empty());
        }
        ("result", sub) => {
            let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.busy = false;
            st.asks.clear();
            live.set_asking(&st.sid, false);
            let err = v["is_error"].as_bool() == Some(true) || (sub != "success" && !sub.is_empty());
            if v["is_error"].as_bool() == Some(true) {
                st.error = Some(cut(v["result"].as_str().unwrap_or("오류로 끝났어요"), 400));
            }
            st.results += 1;
            let n = st.results;
            st.recent.push((n, v["result"].as_str().unwrap_or("").to_string(), err, sub.to_string()));
            if st.recent.len() > 30 {
                st.recent.remove(0);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 가짜 claude: 시작 인사에 명령 목록으로 답하고, 받은 말마다 init·결과를 내보낸다. "/boom" 이면 오류로 끝난다.
    /// "허락 시험" 이면 Write 허락을 묻고 답이 오면 결과를, "질문 시험" 이면 보기 질문, "취소 시험" 이면 묻고 멈추기에 질문을 거둔다
    const FAKE: &str = r#"#!/bin/sh
d="$(dirname "$0")"
printf '%s\n' "$*" > "$d/args.log"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$d/in.log"
  case "$line" in
    *'"subtype":"initialize"'*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"hf-init","response":{"commands":[{"name":"model","description":"모델 바꾸기","argumentHint":"[model]"},{"name":"doctor","description":"점검"}],"current_permission_mode":"auto"}}}' ;;
    *'"subtype":"interrupt"'*)
      echo '{"type":"control_cancel_request","request_id":"p3"}'
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"x","response":{}}}'
      echo '{"type":"result","subtype":"error_during_execution","is_error":false}' ;;
    *'"behavior":'*) echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}' ;;
    *'허락 시험'*)
      echo '{"type":"control_request","request_id":"hk","request":{"subtype":"hook_callback","callback_id":"x"}}'
      echo '{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"/w/a.txt","content":"hi"},"description":"a.txt","permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}],"tool_use_id":"t1"}}' ;;
    *'질문 시험'*)
      echo '{"type":"control_request","request_id":"p2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"무슨 색?","header":"색","multiSelect":false,"options":[{"label":"빨강","description":""},{"label":"파랑","description":""}]}]},"requires_user_interaction":true}}' ;;
    *'취소 시험'*)
      echo '{"type":"control_request","request_id":"p3","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm x"},"blocked_path":"/w/x"}}' ;;
    *'/boom'*) echo "망가짐" >&2; exit 3 ;;
    *'"type":"user"'*)
      echo '{"type":"system","subtype":"init","model":"claude-haiku-5-5","permissionMode":"auto","terminal_slash_commands":["doctor"]}'
      echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}' ;;
  esac
done
"#;

    fn fake(name: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("fleet-host-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("claude");
        std::fs::write(&f, FAKE).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = f.to_string_lossy().into_owned();
        (dir, s)
    }

    fn wait(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{what} 을 기다리다 끝남");
    }

    #[test]
    fn hosts_a_session_and_sends_commands() {
        let (dir, claude) = fake("main");
        let live = Arc::new(Live::new());
        let host = Host::new(&claude, live.clone());
        let folder = dir.to_string_lossy().into_owned();
        let extra = crate::talk::model_args(Some("sonnet"), None).unwrap();
        let sid = host.start(Start { folder: &folder, resume: None, extra: &extra, text: Some("안녕") }).unwrap();
        let args = std::fs::read_to_string(dir.join("args.log")).unwrap();
        assert!(args.starts_with(&format!("-p --input-format stream-json --output-format stream-json --verbose --permission-prompt-tool stdio --session-id {sid} --model sonnet")), "{args}");
        assert!(live.is_hosted(&sid));
        // 시작 인사로 받은 명령 목록, 말을 보내면 init 으로 모델과 터미널 전용 명령
        assert_eq!(host.commands(Some(&sid)).commands.len(), 2);
        wait("결과", || host.state(&sid).is_some_and(|s| !s.busy && s.model.is_some()));
        let st = host.state(&sid).unwrap();
        assert_eq!((st.model.as_deref(), st.permission_mode.as_deref(), st.sent), (Some("claude-haiku-5-5"), Some("auto"), 1));
        assert_eq!(host.commands(None).terminal_only, ["doctor"]);
        // / 명령도 사람의 말로 그대로 간다
        host.send(&sid, "/model opus").unwrap();
        wait("두 번째 결과", || host.state(&sid).is_some_and(|s| !s.busy));
        let input = std::fs::read_to_string(dir.join("in.log")).unwrap();
        assert!(input.contains(r#"{"message":{"content":"/model opus","role":"user"},"type":"user"}"#), "{input}");
        // 허락: 묻는 동안 기다림으로 보이고, 답하면 세션에 가고 질문이 사라진다. 다루지 못하는 요청은 바로 거절
        host.send(&sid, "허락 시험").unwrap();
        wait("허락 질문", || host.state(&sid).is_some_and(|s| s.asks.len() == 1));
        let a = host.state(&sid).unwrap().asks[0].clone();
        assert_eq!((a.id.as_str(), a.tool.as_str(), a.session_edits, a.question, a.description.as_deref()), ("p1", "Write", true, false, Some("a.txt")));
        assert!(live.is_asking(&sid));
        assert!(host.answer(&sid, "nope", Reply::Allow).is_err());
        host.answer(&sid, "p1", Reply::AllowEdits).unwrap();
        wait("허락 뒤 결과", || host.state(&sid).is_some_and(|s| !s.busy));
        let st = host.state(&sid).unwrap();
        assert!(st.asks.is_empty() && !live.is_asking(&sid));
        assert_eq!(st.permission_mode.as_deref(), Some("acceptEdits"));
        let input = std::fs::read_to_string(dir.join("in.log")).unwrap();
        assert!(input.contains(r#"{"response":{"error":"hudson-fleet 앱이 아직 다루지 못하는 요청이에요","request_id":"hk","subtype":"error"},"type":"control_response"}"#), "{input}");
        assert!(input.contains(r#"{"response":{"request_id":"p1","response":{"behavior":"allow","updatedInput":{"content":"hi","file_path":"/w/a.txt"},"updatedPermissions":[{"destination":"session","mode":"acceptEdits","type":"setMode"}]},"subtype":"success"},"type":"control_response"}"#), "{input}");
        // 보기 질문: 고른 답을 입력에 더해 돌려준다. 허락 질문이 아니라 세션 동안 허락은 고를 수 없다
        host.send(&sid, "질문 시험").unwrap();
        wait("보기 질문", || host.state(&sid).is_some_and(|s| s.asks.len() == 1));
        assert!(host.state(&sid).unwrap().asks[0].question);
        assert!(host.answer(&sid, "p2", Reply::AllowEdits).is_err());
        host.answer(&sid, "p2", Reply::Answers(json!({ "무슨 색?": "파랑" }))).unwrap();
        wait("답 뒤 결과", || host.state(&sid).is_some_and(|s| !s.busy && s.asks.is_empty()));
        let input = std::fs::read_to_string(dir.join("in.log")).unwrap();
        assert!(input.contains(r#""answers":{"무슨 색?":"파랑"}"#), "{input}");
        // 묻는 중에 멈추면 세션이 질문을 거두고, 거절은 남긴 말을 붙여 전한다
        host.send(&sid, "취소 시험").unwrap();
        wait("취소할 질문", || host.state(&sid).is_some_and(|s| s.asks.len() == 1));
        assert_eq!(host.state(&sid).unwrap().asks[0].blocked_path.as_deref(), Some("/w/x"));
        host.interrupt(&sid).unwrap();
        wait("거둔 질문", || host.state(&sid).is_some_and(|s| s.asks.is_empty() && !s.busy));
        assert!(!live.is_asking(&sid));
        assert!(host.answer(&sid, "p3", Reply::Deny("")).is_err());
        assert_eq!(host.list().len(), 1);
        // 닫으면 끝나고 목록에서 빠진다
        host.stop(&sid).unwrap();
        wait("끝남", || !host.is_hosted(&sid));
        assert!(!live.is_hosted(&sid));
        assert!(host.list().is_empty());
        assert!(host.send(&sid, "x").unwrap_err().contains("끝났어요"));
        // 이어 가기는 --resume, 오류로 끝나면 그 까닭
        let sid2 = host.start(Start { folder: &folder, resume: Some(&sid), extra: &[], text: Some("/boom") }).unwrap();
        assert_eq!(sid2, sid);
        assert!(std::fs::read_to_string(dir.join("args.log")).unwrap().contains(&format!("--resume {sid}")));
        wait("오류로 끝남", || host.state(&sid).is_some_and(|s| !s.alive));
        assert!(host.state(&sid).unwrap().error.unwrap().contains("망가짐"));
        assert!(host.start(Start { folder: "/no/such", resume: None, extra: &[], text: None }).is_err());
        // 앱 세션 없이 폴더의 명령 목록만 받기 (대화를 남기지 않는 시작 인사만)
        let c = host.commands_in(&folder);
        assert_eq!(c.commands.len(), 2);
        assert!(c.terminal_only.is_empty());
        assert!(std::fs::read_to_string(dir.join("args.log")).unwrap().contains("--no-session-persistence"));
        assert!(host.commands_in("/no/such").commands.is_empty());
        assert!(host.start(Start { folder: &folder, resume: Some("x"), extra: &[], text: None }).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn makes_session_ids() {
        let a = new_sid();
        assert!(crate::records::valid_sid(&a), "{a}");
        assert_ne!(a, new_sid());
        assert_eq!(&a[14..15], "4");
    }
}
