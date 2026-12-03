//! 앱 세션: 이 앱이 Claude Code 를 "프로그램이 조종하는 모드"(stream-json 입출력)로 띄워 붙잡고 있는 세션.
//!
//! - 사람의 말과 `/` 명령을 입력 통로로 그대로 보낸다 (Claude 데스크톱 앱·VS Code 와 같은 방식). 동료 메시지가 아니라 사람의 말이다.
//! - 출력 통로로 상태(작업 중·쉬는 중), 모델, 쓸 수 있는 명령 목록(설명 포함)이 온다.
//! - 대화는 Claude Code 가 평소처럼 대화 기록 파일에 남기므로 화면은 그 파일을 읽는다.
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
    /// 보낸 말의 수
    pub sent: u32,
    /// 처음 보낸 말 (Claude Code 가 제목을 붙이기 전까지 제목 대신 쓴다)
    pub first: Option<String>,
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
    map: Mutex<HashMap<String, Arc<Hosted>>>,
    /// 가장 최근에 받은 명령 목록 (끝난 세션 입력창의 자동완성에 쓴다)
    last_cmds: Arc<Mutex<Commands>>,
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
        Self { claude: claude.to_string(), live, map: Mutex::default(), last_cmds: Arc::default() }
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
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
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
            let (h2, live, last) = (h.clone(), self.live.clone(), self.last_cmds.clone());
            std::thread::spawn(move || read_loop(h2, stdout, live, last));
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

    /// 사람의 말이나 `/` 명령을 보낸다. 일하는 중이면 Claude Code 가 받아 두었다가 차례로 처리한다
    pub fn send(&self, sid: &str, text: &str) -> Result<(), String> {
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
        Ok(())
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
            st.alive || now() - st.started_at < 600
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

fn write_line(h: &Hosted, v: &Value) -> Result<(), String> {
    let mut g = h.stdin.lock().unwrap_or_else(|e| e.into_inner());
    let w = g.as_mut().ok_or("세션 입력이 닫혔어요")?;
    w.write_all(format!("{v}\n").as_bytes()).and_then(|_| w.flush()).map_err(|e| format!("세션에 보내지 못했어요: {e}"))
}

/// 출력 통로를 읽어 상태를 고친다. 끝나면 오류 출력을 남기고 앱 세션 표시를 지운다
fn read_loop(h: Arc<Hosted>, out: std::process::ChildStdout, live: Arc<Live>, last: Arc<Mutex<Commands>>) {
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        apply(&h, &v, &last);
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
    st.busy = false;
    if code != Some(0) && st.error.is_none() {
        let why = if tail.trim().is_empty() { format!("세션이 끝났어요 (코드 {})", code.map_or("?".into(), |c| c.to_string())) } else { cut(tail.trim(), 400) };
        st.error = Some(why);
    }
    live.set_hosted(&st.sid, false);
}

fn apply(h: &Hosted, v: &Value, last: &Mutex<Commands>) {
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
        ("result", _) => {
            let mut st = h.st.lock().unwrap_or_else(|e| e.into_inner());
            st.busy = false;
            if v["is_error"].as_bool() == Some(true) {
                st.error = Some(cut(v["result"].as_str().unwrap_or("오류로 끝났어요"), 400));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 가짜 claude: 시작 인사에 명령 목록으로 답하고, 받은 말마다 init·결과를 내보낸다. "/boom" 이면 오류로 끝난다
    const FAKE: &str = r#"#!/bin/sh
d="$(dirname "$0")"
printf '%s\n' "$*" > "$d/args.log"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$d/in.log"
  case "$line" in
    *'"subtype":"initialize"'*)
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"hf-init","response":{"commands":[{"name":"model","description":"모델 바꾸기","argumentHint":"[model]"},{"name":"doctor","description":"점검"}],"current_permission_mode":"auto"}}}' ;;
    *'"subtype":"interrupt"'*) echo '{"type":"control_response","response":{"subtype":"success","request_id":"x","response":{}}}' ;;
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
        assert!(args.starts_with(&format!("-p --input-format stream-json --output-format stream-json --verbose --session-id {sid} --model sonnet")), "{args}");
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
        host.interrupt(&sid).unwrap();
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
