//! Antigravity CLI(`agy`, Google): 앱 터미널에서 띄우고, 그 터미널이 쓰는 대화·제목·모델 목록·남은 사용량을 읽는다.
//!
//! agy 는 `~/.gemini/antigravity-cli/` 에 기록을 둔다:
//! - `presence/<대화 id>.lock`: 돌고 있는 agy 가 지금 쓰는 대화를 열어 둔다 (Codex 의 thread-writer-locks 와 같음). lsof 로 터미널 → 대화
//! - `cache/conversation_metadata.json`: 대화마다 {summary: {Title, Preview, UpdatedAt, NumSteps, WorkspaceURIs}}
//! - 이어 열기: `agy --conversation <id>`, 첫 마디: `agy -i "<말>"`, 모델: `--model <id>`, 권한: `--mode accept-edits|auto|plan`
//! - 화면: 일하는 중이면 맨 아래 상태 줄이 `esc to cancel …`, 쉬면 `? for shortcuts …`

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// agy 기록 폴더
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".gemini").join("antigravity-cli"))
}

fn lsof_bin() -> &'static str {
    if std::path::Path::new("/usr/sbin/lsof").is_file() { "/usr/sbin/lsof" } else { "lsof" }
}

/// lsof -Fn 출력에서 presence/<id>.lock 의 id 들
fn ids_in_lsof(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = text
        .lines()
        .filter_map(|l| l.strip_prefix('n'))
        .filter_map(|p| p.split_once("/antigravity-cli/presence/").map(|(_, f)| f))
        .filter_map(|f| f.strip_suffix(".lock"))
        .filter(|id| !id.starts_with('.') && !id.contains('/'))
        .map(String::from)
        .collect();
    ids.dedup();
    ids
}

/// 그 프로세스가 지금 잡고 있는 대화 (여럿이면 가장 최근에 바뀐 것)
pub fn conversation_of(pid: i32) -> Option<String> {
    let out = Command::new(lsof_bin()).args(["-n", "-P", "-a", "-p", &pid.to_string(), "-Fn"]).stderr(Stdio::null()).output().ok()?;
    let ids = ids_in_lsof(&String::from_utf8_lossy(&out.stdout));
    if ids.len() <= 1 {
        return ids.into_iter().next();
    }
    ids.into_iter().max_by_key(|id| info(id).and_then(|i| i["UpdatedAt"].as_str().map(String::from)).unwrap_or_default())
}

/// conversation_metadata.json 을 바뀔 때만 다시 읽는다
static META: Mutex<Option<(SystemTime, Value)>> = Mutex::new(None);

fn metadata() -> Value {
    let Some(p) = home().map(|h| h.join("cache").join("conversation_metadata.json")) else { return Value::Null };
    let Ok(mtime) = std::fs::metadata(&p).and_then(|m| m.modified()) else { return Value::Null };
    let mut g = META.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, v)) = g.as_ref()
        && *t == mtime
    {
        return v.clone();
    }
    let v: Value = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    *g = Some((mtime, v.clone()));
    v
}

/// 대화 하나의 요약 {ID, Title, Preview, UpdatedAt, NumSteps, WorkspaceURIs, …}
pub fn info(id: &str) -> Option<Value> {
    let v = metadata()["conversations"][id]["summary"].clone();
    (!v.is_null()).then_some(v)
}

/// 대화 제목: agy 가 대화 중에 바로 쓰는 annotations/<id>.pbtxt 의 title, 없으면 요약 목록의 Title·첫 말 Preview
/// (conversation_metadata.json 은 agy 를 새로 켤 때 갱신돼 도는 동안의 제목이 늦다)
pub fn title(id: &str) -> Option<String> {
    if id.contains('/') || id.starts_with('.') {
        return None;
    }
    let live = home().and_then(|h| std::fs::read_to_string(h.join("annotations").join(format!("{id}.pbtxt"))).ok()).and_then(|t| pbtxt_str(&t, "title"));
    if let Some(t) = live.filter(|t| !t.trim().is_empty()) {
        return Some(t);
    }
    let i = info(id)?;
    i["Title"].as_str().filter(|t| !t.trim().is_empty()).or_else(|| i["Preview"].as_str().filter(|t| !t.trim().is_empty())).map(String::from)
}

/// protobuf 글 모양(pbtxt)에서 `key:"…"` 의 글 (\" \\ \n 과 8진 \353\260… 바이트를 푼다)
fn pbtxt_str(text: &str, key: &str) -> Option<String> {
    let start = text.find(&format!("{key}:\""))? + key.len() + 2;
    let b = text.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'"' => return Some(String::from_utf8_lossy(&out).into_owned()),
            b'\\' if i + 1 < b.len() => {
                let c = b[i + 1];
                if c.is_ascii_digit() {
                    let digits: Vec<u8> = b[i + 1..].iter().take(3).take_while(|d| (b'0'..=b'7').contains(d)).copied().collect();
                    let v = digits.iter().fold(0u32, |a, d| a * 8 + u32::from(d - b'0'));
                    out.push(v as u8);
                    i += 1 + digits.len();
                    continue;
                }
                out.push(match c {
                    b'n' => b'\n',
                    b't' => b'\t',
                    other => other,
                });
                i += 2;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    None
}

/// 대화가 마지막으로 바뀐 때 (유닉스 초)
pub fn updated_at(id: &str) -> Option<i64> {
    let s = info(id)?["UpdatedAt"].as_str()?.to_string();
    chrono_secs(&s)
}

/// "2026-12-08T03:48:07.491569Z" → 유닉스 초 (UTC 만)
fn chrono_secs(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, dd) = (d.next()??, d.next()??, d.next()??);
    let time = time.trim_end_matches('Z');
    let time = time.split(['+']).next()?;
    let mut t = time.split(':');
    let (hh, mi) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let ss = t.next()?.split('.').next()?.parse::<i64>().ok()?;
    // 1970-01-01 부터 날 수 (그레고리력)
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hh * 3600 + mi * 60 + ss)
}

/// 명령을 시간 안에 돌려 표준 출력 (못 돌리면 None)
fn run(program: &str, args: &[&str], secs: u64) -> Option<String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < Duration::from_secs(secs) => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    Some(s)
}

/// `agy models` → [{id, name}]. 받으면 한 번 읽어 둔다. 못 받으면(로그인 전·오프라인) 5분 동안은 다시 묻지 않는다
/// (새 세션 창을 열 때마다 agy 를 불러 늦어지지 않게)
pub fn models(program: &str) -> Vec<Value> {
    static CACHE: Mutex<Option<(Instant, Vec<Value>)>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, v)) = g.as_ref()
        && (!v.is_empty() || at.elapsed() < Duration::from_secs(300))
    {
        return v.clone();
    }
    let list = run(program, &["models"], 15).map(|o| parse_models(&o)).unwrap_or_default();
    *g = Some((Instant::now(), list.clone()));
    list
}

fn parse_models(out: &str) -> Vec<Value> {
    out.lines()
        .filter_map(|l| {
            let (id, name) = l.split_once('\t')?;
            let (id, name) = (id.trim(), name.trim());
            (!id.is_empty() && !id.contains(' ')).then(|| json!({ "id": id, "name": if name.is_empty() { id } else { name } }))
        })
        .collect()
}

/// `agy usage` → {ok, limits: [{label, used, resets}], note?} (Claude·Codex 사용량과 같은 모양: used 는 쓴 %)
pub fn usage(program: &str) -> Value {
    match run(program, &["usage"], 25) {
        Some(o) => parse_usage(&o),
        None => json!({ "ok": false, "note": "Antigravity 사용량을 읽지 못했어요" }),
    }
}

fn parse_usage(out: &str) -> Value {
    if out.to_lowercase().contains("sign in") {
        return json!({ "ok": false, "note": "Antigravity 에 로그인하지 않았어요. 터미널에서 agy 를 켜서 로그인해 주세요" });
    }
    // "Gemini Models\tWeekly Limit Remaining\t99%\t2026-12-15T03:48:08Z"
    let limits: Vec<Value> = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').map(str::trim).collect();
            if f.len() < 3 {
                return None;
            }
            let pct = f.iter().find_map(|x| x.strip_suffix('%').and_then(|n| n.trim().parse::<f64>().ok()))?;
            let window = f[1].to_lowercase();
            let remaining = window.contains("remaining");
            let used = if remaining { 100.0 - pct } else { pct };
            let span = if window.contains("weekly") { "이번 주" } else if window.contains("daily") { "오늘" } else if window.contains("hour") { "5시간" } else { "" };
            let label = if span.is_empty() { f[0].to_string() } else { format!("{span} · {}", f[0]) };
            let resets = f.iter().find_map(|x| chrono_secs(x));
            Some(json!({ "label": label, "used": used, "resets_at": resets }))
        })
        .collect();
    if limits.is_empty() {
        return json!({ "ok": false, "note": crate::records::cut(&format!("Antigravity 사용량을 알아보지 못했어요: {}", out.trim()), 160) });
    }
    json!({ "ok": true, "limits": limits })
}

/// 대화를 공식 통로 ACP(`agy acp`, Agent Client Protocol)로 다시 받아 말 차례 [(user|agent, 글)] 로.
/// session/load 가 지난 대화를 user_message_chunk·agent_message_chunk·tool_call 로 다시 보내 준다 (도구 호출 사이의 답은 따로 끊는다)
pub fn read_messages(program: &str, conv: &str, cwd: &str, wait: Duration) -> Result<Vec<(String, String)>, String> {
    use std::io::{BufRead, BufReader, Write};
    if conv.is_empty() || conv.contains(['/', ' ']) {
        return Err("대화 id 가 이상해요".into());
    }
    let mut child = Command::new(program)
        .arg("acp")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("agy acp 를 띄우지 못했어요: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("agy acp 입력을 열지 못했어요")?;
    let stdout = child.stdout.take().ok_or("agy acp 출력을 열지 못했어요")?;
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let send = |stdin: &mut std::process::ChildStdin, v: Value| writeln!(stdin, "{v}").and_then(|_| stdin.flush());
    let deadline = Instant::now() + wait;
    let result = (|| -> Result<Vec<(String, String)>, String> {
        send(&mut stdin, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1, "clientCapabilities": {} } })).map_err(|e| e.to_string())?;
        let mut loaded = false;
        let mut out: Vec<(String, String)> = Vec::new();
        let mut cut = false; // 도구 호출 뒤의 답은 새 말로
        while Instant::now() < deadline {
            let Ok(v) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
            if v["id"] == 1 && !loaded {
                if v.get("error").is_some() {
                    return Err(format!("agy acp 가 시작하지 못했어요: {}", v["error"]));
                }
                send(&mut stdin, json!({ "jsonrpc": "2.0", "id": 2, "method": "session/load", "params": { "sessionId": conv, "cwd": cwd, "mcpServers": [] } })).map_err(|e| e.to_string())?;
                loaded = true;
                continue;
            }
            if v["id"] == 2 {
                if let Some(e) = v.get("error") {
                    return Err(format!("대화를 불러오지 못했어요: {}", e["message"].as_str().unwrap_or("")));
                }
                return Ok(out);
            }
            let u = &v["params"]["update"];
            let role = match u["sessionUpdate"].as_str() {
                Some("user_message_chunk") => "user",
                Some("agent_message_chunk") => "agent",
                Some("tool_call") => {
                    cut = true;
                    continue;
                }
                _ => continue,
            };
            let text = u["content"]["text"].as_str().unwrap_or("");
            match out.last_mut() {
                Some((r, t)) if r == role && !cut => t.push_str(text),
                _ => out.push((role.to_string(), text.to_string())),
            }
            cut = false;
        }
        Err("agy acp 가 시간 안에 대화를 다 주지 않았어요".into())
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// 터미널 화면 아래쪽 상태 줄이 일하는 중("esc to cancel")인지
pub fn busy_on_screen(screen: &str) -> bool {
    screen.lines().filter(|l| !l.trim().is_empty()).rev().take(3).any(|l| l.trim_start().to_lowercase().starts_with("esc to cancel"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_locks_models_usage() {
        let lsof = "p3605\nfcwd\nn/Users/me/w\nf63\nn/Users/me/.gemini/antigravity-cli/presence/9c3a6f4e-4897-417e-8563-3a8e22c6994a.lock\nf64\nn/Users/me/.gemini/antigravity-cli/conversations/9c3a.db\n";
        assert_eq!(ids_in_lsof(lsof), ["9c3a6f4e-4897-417e-8563-3a8e22c6994a"]);
        let m = parse_models("Fetching available models...\ngemini-4-hydrogen-high\tGemini 4 Hydrogen (High)\ngemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n");
        assert_eq!(m, vec![json!({ "id": "gemini-4-hydrogen-high", "name": "Gemini 4 Hydrogen (High)" }), json!({ "id": "gemini-4-hydrogen-low", "name": "Gemini 4 Hydrogen (Low)" })]);
        let u = parse_usage("Gemini Models\tWeekly Limit Remaining\t99%\t2026-12-15T03:48:08Z\n");
        assert_eq!(u["ok"], true);
        assert_eq!(u["limits"][0]["label"], "이번 주 · Gemini Models");
        assert_eq!(u["limits"][0]["used"], 1.0);
        assert_eq!(u["limits"][0]["resets_at"], 1797306488);
        assert_eq!(parse_usage("Error: Please sign in to view account usage.")["ok"], false);
        assert_eq!(chrono_secs("1970-01-02T00:00:00Z"), Some(86400));
        assert_eq!(pbtxt_str("title:\"Korean Greeting\"\n", "title").as_deref(), Some("Korean Greeting"));
        assert_eq!(pbtxt_str("title:\"\\354\\225\\210\\353\\205\\225 \\\"hi\\\"\"", "title").as_deref(), Some("안녕 \"hi\""));
        assert_eq!(pbtxt_str("other:1", "title"), None);
        assert!(busy_on_screen("> hi\n⣾  Generating...\n───\n> Auto mode\n───\nesc to cancel                         auto · Gemini 4 Hydrogen · low\n"));
        assert!(!busy_on_screen("  PONG\n───\n> Auto mode\n───\n? for shortcuts                       auto · Gemini 4 Hydrogen · low\n"));
    }
}
