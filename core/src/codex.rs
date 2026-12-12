//! Codex 대화 기록 읽기.
//! Codex 의 공식 통로(`codex app-server`: 표준 입출력으로 한 줄에 JSON-RPC 하나)를 하나 띄워 두고 대화 정보·차례를 묻는다.
//! 앱 터미널의 Codex 가 지금 어느 대화를 쓰는지는, 그 프로세스가 열어 둔 대화 잠금 파일
//! (~/.codex/thread-writer-locks/<대화 id>.lock)로 안다. 잠금 파일을 볼 수 없으면 폴더·시각으로 짐작한다.

use crate::events::Event;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// 한 번 묻고 답을 기다리는 가장 긴 시간
const WAIT: Duration = Duration::from_secs(15);
/// 터미널 → 대화 짝을 다시 확인하는 간격 (/new 로 대화가 바뀌면 이만큼 뒤에 따라간다)
const PID_TTL: Duration = Duration::from_secs(3);
/// 대화 이름·모델을 다시 읽는 간격
const INFO_TTL: Duration = Duration::from_secs(10);
/// 대화 기록 파일이 그대로면 이만큼은 다시 묻지 않는다 (이름만 바꾼 것은 이만큼 늦게 따라간다)
const INFO_STALE: Duration = Duration::from_secs(1800);
/// 차례를 한 번에 받는 수. 그림을 만든 21차례 대화(기록 296MB)로 재 보니 8개씩 나눠 받는 쪽이
/// 우리 쪽 최고 메모리(70MB 대 102MB)도, Codex(app-server) 쪽(675MB 대 740MB)도 낮았다
const PAGE: u32 = 8;
/// 대화 기록 파일이 바뀌었을 때 다시 받는 최근 차례 수 (기억해 둔 차례에 잇는다. 다 끝난 차례는 바뀌지 않는다)
const RECENT: u32 = 4;
/// 대화마다 기억해 두는 가장 많은 차례
const KEEP_TURNS: usize = 50;
/// 대화 기록 파일을 모를 때 기억해 둔 차례를 쓰는 시간 (한 화면이 대화·바뀐 파일을 연달아 물을 때)
const TURNS_TTL: Duration = Duration::from_secs(2);
/// 이보다 긴 글 칸은 앞부분만 기억한다 (명령 출력·고친 내용. 화면에는 2000자까지만 쓴다)
const LONG: usize = 16_000;

enum Fail {
    /// 통로가 끊김 (다시 띄워 한 번 더 해 본다)
    Dead(String),
    /// Codex 가 오류로 답함
    Rpc(String),
}

struct Conn {
    child: Child,
    stdin: ChildStdin,
    /// 답 줄 (id 가 있는 것만)
    rx: mpsc::Receiver<Value>,
    next: u64,
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Conn {
    fn open(program: &str) -> Result<Conn, Fail> {
        let mut child = Command::new(program)
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Fail::Dead(format!("codex app-server 를 띄우지 못함: {e}")))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Fail::Dead("codex app-server 입출력을 잡지 못함".into()));
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // 읽으면서 1MB 넘는 글 값(그림 원본)은 비운다: 통째로 받아 풀면 줄 하나가 수백 MB 라 메모리가 크게 튄다
            let mut r = BufReader::new(stdout);
            let mut lines = LineFilter::default();
            loop {
                let n = match r.fill_buf() {
                    Ok(b) if !b.is_empty() => {
                        let mut gone = false;
                        lines.feed(b, |line| {
                            // 알림(method 만 있음)과 Codex 가 묻는 요청(method + id)은 버리고 답만 넘긴다
                            if let Ok(v) = serde_json::from_slice::<Value>(line)
                                && v.get("id").is_some()
                                && v.get("method").is_none()
                                && tx.send(v).is_err()
                            {
                                gone = true;
                            }
                        });
                        if gone {
                            return;
                        }
                        b.len()
                    }
                    _ => return,
                };
                r.consume(n);
            }
        });
        let mut c = Conn { child, stdin, rx, next: 1 };
        c.call("initialize", json!({ "clientInfo": { "name": "hudson-fleet", "title": "hudson-fleet", "version": env!("CARGO_PKG_VERSION") } }))?;
        c.send(&json!({ "method": "initialized" }))?;
        Ok(c)
    }

    fn send(&mut self, v: &Value) -> Result<(), Fail> {
        let mut line = v.to_string();
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| Fail::Dead(format!("codex app-server 에 쓰지 못함: {e}")))
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, Fail> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({ "id": id, "method": method, "params": params }))?;
        let end = Instant::now() + WAIT;
        loop {
            let mut v = self
                .rx
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| Fail::Dead(format!("codex app-server 가 답하지 않음 ({method})")))?;
            // 앞서 기다리다 놓친 답은 건너뛴다
            if v["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(e) = v.get("error") {
                return Err(Fail::Rpc(format!("Codex {method}: {}", e["message"].as_str().unwrap_or("오류"))));
            }
            // 큰 답(차례 목록)을 한 벌 더 만들지 않게 꺼내 넘긴다
            return Ok(v["result"].take());
        }
    }
}

#[derive(Default)]
pub struct Codex {
    conn: Mutex<Option<Conn>>,
    /// 터미널 프로그램 pid → (그 Codex 가 지금 쓰는 대화, 확인한 때)
    by_pid: Mutex<HashMap<i32, (Option<String>, Instant)>>,
    /// 대화 id → (대화 정보, 읽은 때, 그때의 대화 기록 파일)
    info: Mutex<HashMap<String, InfoAt>>,
    /// 마지막으로 Codex 에 물은 때 (오래 쉬면 통로를 닫는다: reap)
    last_call: Mutex<Option<Instant>>,
    /// 대화 id → 기억해 둔 최근 차례. 대화 기록 파일이 그대로면 Codex 에 다시 묻지 않는다
    /// (그림을 만든 대화는 차례 목록이 수백 MB 라, 화면이 몇 초마다 물으면 메모리·CPU 를 크게 쓴다)
    turn_cache: Mutex<HashMap<String, Turns>>,
}

/// 기억해 둔 대화 정보: (정보, 읽은 때, 그때의 대화 기록 파일 크기·바뀐 때)
type InfoAt = (Value, Instant, Option<(u64, std::time::SystemTime)>);

/// 기억해 둔 차례
struct Turns {
    /// 받을 때의 대화 기록 파일 (크기, 바뀐 때)
    stamp: Option<(u64, std::time::SystemTime)>,
    at: Instant,
    /// 오래된 것부터, 큰 칸은 덜어 낸 것
    list: Vec<Value>,
    /// 대화의 차례를 다 가졌나 (더 앞 차례가 없음)
    all: bool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Codex {
    /// Codex 에 묻는다. 통로가 없거나 끊겼으면 새로 띄워 한 번 더 해 본다
    pub fn call(&self, program: &str, method: &str, params: Value) -> Result<Value, String> {
        *lock(&self.last_call) = Some(Instant::now());
        let mut g = lock(&self.conn);
        for _ in 0..2 {
            if g.is_none() {
                match Conn::open(program) {
                    Ok(c) => *g = Some(c),
                    Err(Fail::Dead(e) | Fail::Rpc(e)) => return Err(e),
                }
            }
            let Some(c) = g.as_mut() else { break };
            match c.call(method, params.clone()) {
                Ok(v) => return Ok(v),
                Err(Fail::Rpc(e)) => return Err(e),
                Err(Fail::Dead(_)) => *g = None,
            }
        }
        Err(format!("Codex 에 묻지 못함 ({method})"))
    }

    /// 앱 터미널의 Codex(pid)가 지금 쓰는 대화. 아직 한 마디도 안 했으면 대화가 없다 (None).
    /// others: 같은 폴더의 다른 Codex 터미널이 이미 쓰는 대화 (짐작할 때 빼려고)
    pub fn thread_of(&self, program: &str, pid: i32, folder: &str, since: i64, others: &[String]) -> Option<String> {
        if let Some((t, at)) = lock(&self.by_pid).get(&pid)
            && at.elapsed() < PID_TTL
        {
            return t.clone();
        }
        let found = match locks_held(pid) {
            Some(ids) => self.pick_root(program, ids),
            None => self.guess(program, folder, since, others),
        };
        let mut g = lock(&self.by_pid);
        g.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(600));
        g.insert(pid, (found.clone(), Instant::now()));
        found
    }

    /// 한 프로세스가 대화를 여럿 잡고 있으면 (하위 에이전트) 부모가 없는 것 중 가장 최근 것
    fn pick_root(&self, program: &str, ids: Vec<String>) -> Option<String> {
        if ids.len() <= 1 {
            return ids.into_iter().next();
        }
        ids.into_iter()
            .filter_map(|id| {
                let t = self.info(program, &id)?;
                (t["parentThreadId"].is_null() && t["agentNickname"].is_null()).then(|| (t["updatedAt"].as_i64().unwrap_or(0), id))
            })
            .max()
            .map(|(_, id)| id)
    }

    /// 잠금 파일을 못 볼 때: 그 폴더에서 터미널이 뜬 뒤 쓰인 대화 중 가장 최근 것 (다른 터미널 것은 빼고)
    fn guess(&self, program: &str, folder: &str, since: i64, others: &[String]) -> Option<String> {
        let r = self.call(program, "thread/list", json!({ "cwd": cwds(folder), "limit": 20, "sortKey": "updated_at" })).ok()?;
        r["data"]
            .as_array()?
            .iter()
            .filter(|t| t["parentThreadId"].is_null() && t["updatedAt"].as_i64().unwrap_or(0) >= since - 5)
            .filter_map(|t| t["id"].as_str())
            .find(|id| !others.iter().any(|o| o == id))
            .map(String::from)
    }

    /// 대화 정보 (이름 name, 모델 model, effort reasoningEffort, 폴더 cwd …). 10초 동안은 읽어 둔 것,
    /// 그 뒤에도 대화 기록 파일(path)이 그대로면 30분까지 읽어 둔 것 (Codex 에 묻지 않아 읽기 프로세스가 쉬다 꺼질 수 있게)
    pub fn info(&self, program: &str, thread: &str) -> Option<Value> {
        if let Some((v, at, stamp)) = lock(&self.info).get(thread)
            && (at.elapsed() < INFO_TTL || (at.elapsed() < INFO_STALE && stamp.is_some() && *stamp == v["path"].as_str().and_then(file_stamp)))
        {
            return Some(v.clone());
        }
        let t = self.call(program, "thread/read", json!({ "threadId": thread })).ok()?["thread"].clone();
        if t.is_null() {
            return None;
        }
        let stamp = t["path"].as_str().and_then(file_stamp);
        lock(&self.info).insert(thread.to_string(), (t.clone(), Instant::now(), stamp));
        Some(t)
    }

    /// 읽어 둔 대화 정보만 (Codex 에 묻지 않음. 목록처럼 자주 그리는 곳에서)
    pub fn cached(&self, thread: &str) -> Option<Value> {
        lock(&self.info).get(thread).map(|(v, _, _)| v.clone())
    }

    /// idle 넘게 묻지 않았으면 Codex 읽기 통로(codex app-server)를 닫는다 → 닫았나. 다음에 물을 때 다시 띄운다.
    /// 그림을 만든 대화를 한 번 받으면 그 프로세스가 수백 MB 를 붙잡고 있어서, 쉴 때 내려놓는다 (묻는 중이면 그대로)
    pub fn reap(&self, idle: Duration) -> bool {
        if lock(&self.last_call).is_none_or(|t| t.elapsed() < idle) {
            return false;
        }
        let Ok(mut g) = self.conn.try_lock() else { return false };
        g.take().is_some()
    }

    /// 최근 차례들 (오래된 것부터, 항목까지. 그림 원본·긴 출력은 덜어 냄).
    /// 대화 기록 파일(크기·바뀐 때)이 그대로면 기억해 둔 것을 주고, 바뀌었으면 최근 몇 차례만 받아 잇는다
    pub fn turns(&self, program: &str, thread: &str, limit: u32) -> Result<Vec<Value>, String> {
        let n = (limit as usize).max(1);
        let stamp = self.info(program, thread).and_then(|t| t["path"].as_str().and_then(file_stamp));
        let old = {
            let g = lock(&self.turn_cache);
            match g.get(thread) {
                Some(c) => {
                    let fresh = match (stamp, c.stamp) {
                        (Some(a), Some(b)) => a == b,
                        _ => c.at.elapsed() < TURNS_TTL,
                    };
                    if fresh && (c.all || c.list.len() >= n) {
                        return Ok(tail(&c.list, n));
                    }
                    Some((c.list.clone(), c.all))
                }
                None => None,
            }
        };
        let mut got = None;
        if let Some((list, all)) = &old
            && !list.is_empty()
            && (*all || list.len() >= n)
        {
            got = merge(list, *all, self.fetch(program, thread, RECENT)?, RECENT as usize);
        }
        let (mut list, mut all) = match got {
            Some(x) => x,
            // 처음이거나 사이에 차례가 더 생겼으면: 필요한 만큼 다시
            None => {
                let want = n.max(old.as_ref().map_or(0, |(l, _)| l.len())).min(KEEP_TURNS);
                let page = self.fetch(program, thread, want as u32)?;
                let all = page.len() < want;
                (page, all)
            }
        };
        if list.len() > KEEP_TURNS {
            list.drain(..list.len() - KEEP_TURNS);
            all = false;
        }
        let out = tail(&list, n);
        let mut g = lock(&self.turn_cache);
        g.retain(|_, c| c.at.elapsed() < Duration::from_secs(1800));
        g.insert(thread.to_string(), Turns { stamp, at: Instant::now(), list, all });
        Ok(out)
    }

    /// Codex 에 최근 limit 차례를 묻는다: 8개씩 나눠(nextCursor 로 더 오래된 쪽) 받고 받는 대로 큰 칸을 덜어 낸다
    /// (한 번에 받으면 그림을 만든 대화는 답 한 줄이 200MB 가 넘는다). 최근 것부터 오니 다 받고 뒤집는다
    fn fetch(&self, program: &str, thread: &str, limit: u32) -> Result<Vec<Value>, String> {
        let mut out: Vec<Value> = Vec::new();
        let mut cursor: Option<Value> = None;
        while (out.len() as u32) < limit {
            let mut params = json!({ "threadId": thread, "itemsView": "full", "limit": (limit - out.len() as u32).min(PAGE) });
            if let Some(c) = &cursor {
                params["cursor"] = c.clone();
            }
            let mut r = self.call(program, "thread/turns/list", params)?;
            let mut page = match r["data"].take() {
                Value::Array(a) => a,
                _ => Vec::new(),
            };
            page.iter_mut().for_each(slim);
            let got = page.len();
            out.extend(page);
            cursor = match r["nextCursor"].take() {
                Value::Null => None,
                c => Some(c),
            };
            if cursor.is_none() || got == 0 {
                break;
            }
        }
        out.reverse();
        Ok(out)
    }

    pub fn events(&self, program: &str, thread: &str, max: usize) -> Result<(Vec<Event>, bool), String> {
        let turns = self.turns(program, thread, 40)?;
        let busy = turns.last().is_some_and(|t| t["status"] == "inProgress");
        let mut out = Vec::new();
        for t in &turns {
            turn_events(&mut out, t);
        }
        let skip = out.len().saturating_sub(max);
        out.drain(..skip);
        Ok((out, busy))
    }
}

/// 이보다 긴 글 값은 읽으면서 비운다 (그림 원본 base64 — 화면에는 저장 경로 savedPath 만 쓴다)
const BIG_STRING: usize = 1 << 20;

/// 한 줄에 JSON 하나씩 오는 답을 바이트로 읽으며 줄을 나누고, BIG_STRING 넘는 글 값은 "" 로 비운다.
/// 따옴표 안의 \\ 이스케이프를 따라가 글의 끝을 찾는다 (글 안의 줄바꿈은 \\n 으로 오므로 날 줄바꿈은 줄 끝뿐)
#[derive(Default)]
struct LineFilter {
    out: Vec<u8>,
    in_str: bool,
    esc: bool,
    start: usize,
    skip: bool,
}

impl LineFilter {
    fn feed(&mut self, bytes: &[u8], mut done: impl FnMut(&[u8])) {
        for &b in bytes {
            if self.in_str {
                if self.esc {
                    self.esc = false;
                } else if b == b'\\' {
                    self.esc = true;
                } else if b == b'"' {
                    self.in_str = false;
                    self.skip = false;
                    self.out.push(b);
                    continue;
                }
                if !self.skip {
                    self.out.push(b);
                    if self.out.len() - self.start > BIG_STRING {
                        self.out.truncate(self.start + 1);
                        self.skip = true;
                    }
                }
            } else if b == b'"' {
                self.in_str = true;
                self.start = self.out.len();
                self.out.push(b);
            } else if b == b'\n' {
                done(&self.out);
                self.out.clear();
            } else {
                self.out.push(b);
            }
        }
    }
}

/// 대화 기록 파일의 크기·바뀐 때 (Codex 가 대화를 이어 쓰면 바뀐다)
fn file_stamp(path: &str) -> Option<(u64, std::time::SystemTime)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// 끝에서 n 개
fn tail(list: &[Value], n: usize) -> Vec<Value> {
    list[list.len().saturating_sub(n)..].to_vec()
}

/// 기억해 둔 차례(old)에 새로 받은 최근 차례(page, limit 만큼 물은 것)를 잇는다.
/// page 가 limit 보다 적으면 대화 전체다. 이을 자리가 없으면(사이에 차례가 더 있음) None
fn merge(old: &[Value], all: bool, page: Vec<Value>, limit: usize) -> Option<(Vec<Value>, bool)> {
    if page.len() < limit {
        return Some((page, true));
    }
    let first = page.first()?["id"].clone();
    let i = old.iter().position(|t| t["id"] == first)?;
    let mut l = old[..i].to_vec();
    l.extend(page);
    Some((l, all))
}

/// 기억해 둘 차례에서 큰 칸을 덜어 낸다: 그림 원본(base64, 한 장에 1MB 넘게)은 빼고(저장 경로 savedPath 는 둔다),
/// 명령 출력·고친 내용 같은 긴 글은 앞부분만. 에이전트의 말은 그대로 (도우미 답으로 쓴다)
fn slim(turn: &mut Value) {
    for it in turn.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
        if it["type"] == "agentMessage" {
            continue;
        }
        if it["type"] == "imageGeneration"
            && let Some(o) = it.as_object_mut()
        {
            o.remove("result");
        }
        cap(it);
    }
}

fn cap(v: &mut Value) {
    match v {
        Value::String(s) if s.len() > LONG => {
            let mut i = LONG;
            while !s.is_char_boundary(i) {
                i -= 1;
            }
            s.truncate(i);
            s.push('…');
        }
        Value::Array(a) => a.iter_mut().for_each(cap),
        Value::Object(o) => o.values_mut().for_each(cap),
        _ => {}
    }
}

/// 같은 폴더를 가리키는 경로들 (Codex 는 실제 경로로 적는다: /tmp → /private/tmp 등)
fn cwds(folder: &str) -> Vec<String> {
    let mut v = vec![folder.to_string()];
    if let Ok(real) = std::fs::canonicalize(folder)
        && let Some(r) = real.to_str()
        && r != folder
    {
        v.push(r.to_string());
    }
    v
}

/// 이 프로세스가 잡고 있는 Codex 대화 잠금 파일의 대화 id 들. 볼 수 없으면 None (lsof 가 없거나 Codex 가 잠금 파일을 안 쓰면)
fn locks_held(pid: i32) -> Option<Vec<String>> {
    let home = codex_home()?;
    if !home.join("thread-writer-locks").is_dir() {
        return None;
    }
    let out = Command::new(lsof_bin()).args(["-n", "-P", "-a", "-p", &pid.to_string(), "-Fn"]).stderr(Stdio::null()).output().ok()?;
    // 프로세스가 없거나 열린 파일이 없어도 lsof 는 1 로 끝난다: 그때는 빈 목록
    let text = String::from_utf8_lossy(&out.stdout);
    Some(ids_in_lsof(&text))
}

/// lsof -Fn 출력에서 thread-writer-locks/<id>.lock 의 id 들
fn ids_in_lsof(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = text
        .lines()
        .filter_map(|l| l.strip_prefix('n'))
        .filter_map(|p| p.split_once("/thread-writer-locks/").map(|(_, f)| f))
        .filter_map(|f| f.strip_suffix(".lock"))
        .filter(|id| !id.starts_with('.') && !id.contains('/'))
        .map(String::from)
        .collect();
    ids.dedup();
    ids
}

/// 이 대화의 잠금을 잡고 있는, 터미널 없이 남은(부모가 launchd 인) Codex 프로세스들.
/// 앱이 갑자기 꺼지면 Codex 는 SIGHUP 을 무시해 뒤에 남는다. 이어 열기 전에 끝내려고
pub fn orphans_holding(thread: &str) -> Vec<i32> {
    let Some(home) = codex_home() else { return Vec::new() };
    let file = home.join("thread-writer-locks").join(format!("{thread}.lock"));
    if thread.contains('/') || !file.is_file() {
        return Vec::new();
    }
    let Ok(out) = Command::new(lsof_bin()).arg("-t").arg(&file).stderr(Stdio::null()).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<i32>().ok())
        .filter(|pid| {
            let Ok(ps) = Command::new("/bin/ps").args(["-o", "ppid=,comm=", "-p", &pid.to_string()]).output() else { return false };
            let line = String::from_utf8_lossy(&ps.stdout);
            let mut it = line.split_whitespace();
            it.next() == Some("1") && it.next().is_some_and(|c| c.ends_with("codex"))
        })
        .collect()
}

/// 이 대화를 잡고 남은 Codex 를 끝낸다 (SIGTERM, 3초 안에 안 끝나면 SIGKILL) → 끝낸 pid 들
pub fn end_orphans(thread: &str) -> Vec<i32> {
    let pids = orphans_holding(thread);
    for &pid in &pids {
        if !crate::term::end_process(pid, Duration::from_secs(3)) {
            // SAFETY: 터미널 없이 남은 그 Codex 하나만
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    pids
}

pub fn codex_home() -> Option<std::path::PathBuf> {
    std::env::var("CODEX_HOME").map(std::path::PathBuf::from).ok().or_else(|| std::env::var("HOME").ok().map(|h| std::path::Path::new(&h).join(".codex")))
}

fn lsof_bin() -> &'static str {
    ["/usr/sbin/lsof", "/usr/bin/lsof"].into_iter().find(|p| std::path::Path::new(p).exists()).unwrap_or("lsof")
}

fn cut(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

/// Codex 는 명령을 `/bin/zsh -lc '…'` 로 감싸 적는다: 보일 때는 안의 명령만
fn unwrap_shell(cmd: &str) -> String {
    for pre in ["/bin/zsh -lc ", "/bin/bash -lc ", "zsh -lc ", "bash -lc ", "/bin/sh -c ", "sh -c "] {
        if let Some(rest) = cmd.strip_prefix(pre) {
            let rest = rest.trim();
            if let Some(inner) = rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
                return inner.replace(r"'\''", "'");
            }
            if let Some(inner) = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
                return inner.to_string();
            }
            return rest.to_string();
        }
    }
    cmd.to_string()
}

fn ms_iso(ms: Option<i64>) -> Option<String> {
    ms.map(|ms| crate::records::iso_utc(ms / 1000))
}

/// 한 차례의 항목들 → 대화 보기 줄 (Claude Code 대화 기록과 같은 kind 를 쓴다)
fn turn_events(out: &mut Vec<Event>, turn: &Value) {
    let turn_at = turn["startedAt"].as_i64().map(crate::records::iso_utc);
    for it in turn["items"].as_array().into_iter().flatten() {
        let at = ms_iso(it["startedAtMs"].as_i64()).or_else(|| turn_at.clone());
        let mut push = |kind: &'static str, text: String, ok: Option<bool>| {
            if !text.trim().is_empty() {
                out.push(Event { kind, text, ok, at: at.clone() });
            }
        };
        match it["type"].as_str().unwrap_or("") {
            "userMessage" => {
                let text = it["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| match c["type"].as_str() {
                        Some("text") => c["text"].as_str().unwrap_or("").to_string(),
                        Some("image" | "localImage") => "[이미지]".to_string(),
                        _ => String::new(),
                    })
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                push("user", cut(&text, 600), None)
            }
            "agentMessage" => push("text", it["text"].as_str().unwrap_or("").to_string(), None),
            "plan" => push("tool", format!("Plan {}", cut(it["text"].as_str().unwrap_or(""), 300)), None),
            "commandExecution" => {
                push("tool", format!("Bash {}", cut(&unwrap_shell(it["command"].as_str().unwrap_or("")), 300)), None);
                let status = it["status"].as_str().unwrap_or("");
                let output = it["aggregatedOutput"].as_str().unwrap_or("");
                match status {
                    "declined" => push("tool_result", "실행하지 않음 (거절)".into(), Some(false)),
                    "inProgress" => {}
                    _ => {
                        let ok = it["exitCode"].as_i64().map(|c| c == 0).unwrap_or(status == "completed");
                        let text = if output.trim().is_empty() { "(출력 없음)".to_string() } else { cut(output, 2000) };
                        push("tool_result", text, Some(ok))
                    }
                }
            }
            "fileChange" => {
                let paths: Vec<String> = it["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let p = c["path"].as_str().unwrap_or("");
                        match c["kind"]["type"].as_str() {
                            Some("add") => format!("+{p}"),
                            Some("delete") => format!("-{p}"),
                            _ => p.to_string(),
                        }
                    })
                    .collect();
                push("tool", format!("Edit {}", cut(&paths.join(", "), 300)), None);
                match it["status"].as_str() {
                    Some("declined") => push("tool_result", "고치지 않음 (거절)".into(), Some(false)),
                    Some("failed") => push("tool_result", "고치지 못함".into(), Some(false)),
                    _ => {}
                }
            }
            "mcpToolCall" => {
                let name = format!("mcp__{}__{}", it["server"].as_str().unwrap_or("?"), it["tool"].as_str().unwrap_or("?"));
                push("tool", format!("{name} {}", cut(&it["arguments"].to_string(), 200)), None);
                if let Some(e) = it["error"]["message"].as_str() {
                    push("tool_result", cut(e, 1000), Some(false))
                }
            }
            "dynamicToolCall" => push("tool", format!("{} {}", it["tool"].as_str().unwrap_or("tool"), cut(&it["arguments"].to_string(), 200)), None),
            "collabAgentToolCall" => push("tool", format!("Agent {}", cut(it["prompt"].as_str().unwrap_or(""), 200)), None),
            "webSearch" => push("tool", format!("WebSearch {}", cut(it["query"].as_str().unwrap_or(""), 200)), None),
            "imageView" => push("tool", format!("ImageView {}", it["path"].as_str().unwrap_or("")), None),
            "imageGeneration" => push("tool", "ImageGeneration".into(), None),
            "contextCompaction" => push("fleet", "대화를 줄였어요 (compact)".into(), None),
            _ => {}
        }
    }
    if let Some(e) = turn["error"]["message"].as_str() {
        out.push(Event { kind: "stderr", text: cut(e, 1000), ok: Some(false), at: turn_at.clone() });
    } else if turn["status"] == "interrupted" {
        out.push(Event { kind: "fleet", text: "멈춤".into(), ok: None, at: turn_at.clone() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 이 프로세스만의 최고 메모리 (MB, getrusage RUSAGE_SELF)
    fn self_peak_mb() -> i64 {
        // macOS 의 ru_maxrss 는 바이트
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
        u.ru_maxrss / 1_048_576
    }

    /// 실제 Codex 대화로 나눠 받기 (읽기만): CODEX_TEST_THREAD=<대화 id> cargo test -p fleet-core pages_real_thread -- --ignored --nocapture
    #[test]
    #[ignore]
    fn pages_real_thread() {
        let Ok(th) = std::env::var("CODEX_TEST_THREAD") else { return };
        let c = Codex::default();
        let t0 = Instant::now();
        let turns = c.turns("codex", &th, 40).unwrap();
        let images = turns.iter().flat_map(|t| t["items"].as_array().cloned().unwrap_or_default()).filter(|i| i["type"] == "imageGeneration").count();
        let leftover = turns.iter().flat_map(|t| t["items"].as_array().cloned().unwrap_or_default()).filter(|i| i.get("result").is_some()).count();
        let ids: std::collections::HashSet<String> = turns.iter().filter_map(|t| t["id"].as_str().map(String::from)).collect();
        println!("turns={} unique={} images={} leftover_result={} took={:?}", turns.len(), ids.len(), images, leftover, t0.elapsed());
        println!("self peak {}MB", self_peak_mb());
        assert_eq!(ids.len(), turns.len());
        assert_eq!(leftover, 0);
    }

    /// 비교용: 예전처럼 한 번에 40차례를 받고 나서 덜어 내기 (메모리 최고치 비교)
    #[test]
    #[ignore]
    fn oneshot_real_thread() {
        let Ok(th) = std::env::var("CODEX_TEST_THREAD") else { return };
        let c = Codex::default();
        let mut r = c.call("codex", "thread/turns/list", json!({ "threadId": th, "itemsView": "full", "limit": 40 })).unwrap();
        let mut turns = match r["data"].take() { Value::Array(a) => a, _ => Vec::new() };
        turns.iter_mut().for_each(slim);
        println!("oneshot turns={}", turns.len());
        println!("self peak {}MB", self_peak_mb());
    }

    #[test]
    fn filters_big_strings_while_reading() {
        let big = "Q".repeat(20 << 20);
        let line = format!("{{\"id\":1,\"result\":{{\"data\":[{{\"type\":\"imageGeneration\",\"result\":\"{big}\",\"savedPath\":\"/x/a \\\"q\\\".png\"}}]}}}}\n{{\"id\":2,\"result\":{{\"t\":\"a\\\\b\\nc\"}}}}\n");
        let mut f = LineFilter::default();
        let mut got: Vec<Value> = Vec::new();
        // 조각조각 넣어도 (이스케이프·따옴표가 조각 경계에 걸려도) 같게
        for chunk in line.as_bytes().chunks(7777) {
            f.feed(chunk, |l| got.push(serde_json::from_slice(l).unwrap()));
        }
        assert_eq!(got.len(), 2);
        let it = &got[0]["result"]["data"][0];
        assert_eq!(it["result"], "");
        assert_eq!(it["savedPath"], "/x/a \"q\".png");
        assert_eq!(got[1]["result"]["t"], "a\\b\nc");
        assert!(f.out.capacity() <= 4 << 20, "버퍼가 글 크기만큼 자라지 않음: {}", f.out.capacity());
    }

    #[test]
    fn slims_images_and_long_output() {
        let mut t = json!({ "id": "t1", "items": [
            { "type": "imageGeneration", "result": "A".repeat(2_000_000), "savedPath": "/x/a.png", "status": "completed" },
            { "type": "commandExecution", "aggregatedOutput": "가".repeat(10_000), "command": "ls", "status": "completed" },
            { "type": "agentMessage", "text": "나".repeat(10_000) },
        ]});
        slim(&mut t);
        let it = &t["items"];
        assert!(it[0].get("result").is_none() && it[0]["savedPath"] == "/x/a.png");
        let out = it[1]["aggregatedOutput"].as_str().unwrap();
        assert!(out.len() <= LONG + 3 && out.ends_with('…') && out.starts_with("가가"));
        assert_eq!(it[2]["text"].as_str().unwrap().chars().count(), 10_000);
    }

    #[test]
    fn merges_recent_turns() {
        let t = |id: &str, s: &str| json!({ "id": id, "status": s });
        let old = vec![t("a", "completed"), t("b", "completed"), t("c", "inProgress")];
        // 이어지는 최근 차례: c 를 새 것으로 바꾸고 d 를 붙인다
        let (l, all) = merge(&old, false, vec![t("c", "completed"), t("d", "inProgress")], 2).unwrap();
        assert_eq!(l.iter().map(|x| x["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        assert!(!all && l[2]["status"] == "completed");
        // 사이에 차례가 더 있으면 이을 수 없다
        assert!(merge(&old, false, vec![t("x", "completed"), t("y", "completed")], 2).is_none());
        // 물은 것보다 적게 오면 그것이 대화 전체
        let (l, all) = merge(&old, false, vec![t("a", "completed")], 4).unwrap();
        assert!(all && l.len() == 1);
        assert_eq!(tail(&old, 2).len(), 2);
        assert_eq!(tail(&old, 9).len(), 3);
    }

    #[test]
    fn finds_thread_ids_in_lsof_output() {
        let text = "p9129\nfcwd\nn/private/tmp/w\nf42\nn/Users/a/.codex/sessions/2026/12/04/rollout-x.jsonl\nf46\nn/Users/a/.codex/thread-writer-locks/01a23c9b-36d6-70a1.lock\nf47\nn/Users/a/.codex/thread-writer-locks/.coordination.lock\n";
        assert_eq!(ids_in_lsof(text), ["01a23c9b-36d6-70a1"]);
        assert!(ids_in_lsof("p1\nfcwd\nn/\n").is_empty());
    }

    #[test]
    fn unwraps_codex_shell_commands() {
        assert_eq!(unwrap_shell("/bin/zsh -lc 'touch /tmp/a'"), "touch /tmp/a");
        assert_eq!(unwrap_shell(r"/bin/zsh -lc 'echo '\''hi'\'''"), "echo 'hi'");
        assert_eq!(unwrap_shell("ls -la"), "ls -la");
    }

    #[test]
    fn turns_become_chat_lines() {
        let turn = json!({
            "startedAt": 1796313138, "status": "completed",
            "items": [
                { "type": "userMessage", "content": [{ "type": "text", "text": "Reply pong" }], "startedAtMs": 1796313138769i64 },
                { "type": "reasoning", "summary": [], "content": [] },
                { "type": "commandExecution", "command": "ls", "status": "completed", "exitCode": 0, "aggregatedOutput": "a\nb\n" },
                { "type": "commandExecution", "command": "mkdir /x", "status": "declined", "exitCode": null, "aggregatedOutput": null },
                { "type": "fileChange", "status": "completed", "changes": [{ "path": "a.txt", "kind": { "type": "add" }, "diff": "" }] },
                { "type": "agentMessage", "text": "pong", "phase": "final_answer" }
            ]
        });
        let mut out = Vec::new();
        turn_events(&mut out, &turn);
        let got: Vec<(&str, &str, Option<bool>)> = out.iter().map(|e| (e.kind, e.text.as_str(), e.ok)).collect();
        assert_eq!(
            got,
            [
                ("user", "Reply pong", None),
                ("tool", "Bash ls", None),
                ("tool_result", "a\nb", Some(true)),
                ("tool", "Bash mkdir /x", None),
                ("tool_result", "실행하지 않음 (거절)", Some(false)),
                ("tool", "Edit +a.txt", None),
                ("text", "pong", None),
            ]
        );
        assert_eq!(out[0].at.as_deref(), Some(crate::records::iso_utc(1796313138).as_str()));
    }
}
