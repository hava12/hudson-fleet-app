//! 실행 기록 파일(stream-json 한 줄씩)을 화면에 보일 줄로 줄인다.
//! 에이전트의 말, 쓴 도구, 도구 결과, 마지막 답, 실행기 기록, 오류 출력만 남긴다.
//! Claude Code 세션의 대화 기록(~/.claude/projects/*/<sid>.jsonl)도 같은 모양이라 그대로 읽는다 (사람이 한 말과 시각이 더 있다).

use serde::Serialize;
use serde_json::Value;

#[derive(Serialize, Clone)]
pub struct Event {
    /// start · user · app(이 앱에서 보낸 말) · peer(다른 세션의 메시지) · text · tool · tool_result · result · fleet · stderr · denied(권한이 없어 막힘)
    pub kind: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// 대화 기록에 적힌 시각 (실행 기록에는 없다)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// 마지막 `max` 줄만 돌려준다.
pub fn from_log(log: &str, max: usize) -> Vec<Event> {
    let mut out = Vec::new();
    for line in log.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let at = v["timestamp"].as_str().map(String::from);
        let push = |out: &mut Vec<Event>, kind: &'static str, text: String, ok: Option<bool>| {
            if !text.trim().is_empty() {
                out.push(Event { kind, text, ok, at: at.clone() });
            }
        };
        // Antigravity(agy -p --output-format stream-json): init · step_update · result
        if let Some(ev) = v["event"].as_str() {
            match ev {
                "init" => push(&mut out, "start", format!("세션 시작, 모델 {}", v["init"]["model"].as_str().unwrap_or("?")), None),
                "step_update" if v["step_update"]["state"] == "DONE" => {
                    let st = &v["step_update"];
                    let kind = st["step_type"].as_str().unwrap_or("");
                    if !matches!(kind, "user_input" | "agent_response" | "") {
                        let what = [st["name"].as_str(), st["tool_name"].as_str(), st["command"].as_str(), st["path"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                        push(&mut out, "tool", cut(&format!("{kind} {what}").trim().to_string(), 400), None);
                    }
                }
                "result" => push(&mut out, "result", s(&v["result"]["response"]), Some(v["result"]["status"].as_str() == Some("SUCCESS"))),
                _ => {}
            }
            continue;
        }
        match v["type"].as_str().unwrap_or("") {
            // Codex(codex exec --json): 마지막 답·명령·오류
            "item.completed" => {
                let it = &v["item"];
                match it["type"].as_str().unwrap_or("") {
                    "agent_message" => push(&mut out, "text", s(&it["text"]), None),
                    "command_execution" => push(&mut out, "tool", cut(&format!("명령 {}", s(&it["command"])), 400), it["exit_code"].as_i64().map(|c| c == 0)),
                    "file_change" => push(&mut out, "tool", cut(&format!("파일 {}", it["changes"]), 400), None),
                    "mcp_tool_call" => push(&mut out, "tool", format!("{} {}", s(&it["server"]), s(&it["tool"])), None),
                    _ => {}
                }
            }
            "turn.failed" | "error" => push(&mut out, "stderr", s(&v["error"]["message"]).to_string() + &s(&v["message"]), None),
            "fleet" => push(&mut out, "fleet", s(&v["text"]), None),
            // 권한이 없어 막힌 도구 (실행기가 결과 줄의 permission_denials 로 남긴 것)
            "denied" => {
                for it in v["items"].as_array().into_iter().flatten() {
                    let target = s(&it["target"]);
                    let what = if target.is_empty() { s(&it["tool"]) } else { format!("{} {}", s(&it["tool"]), cut(&target, 300)) };
                    push(&mut out, "denied", format!("{what} — 허락하려면 Job 의 허용 도구에 {}", s(&it["rule"])), Some(false));
                }
            }
            "stderr" | "stdout" => push(&mut out, "stderr", s(&v["text"]), None),
            // / 명령의 결과 (Claude 에게 보내지 않고 Claude Code 가 바로 처리한 것)
            "system" if v["subtype"] == "local_command" => {
                let raw = s(&v["content"]);
                let body = between(&raw, "<local-command-stdout>", "</local-command-stdout>")
                    .or_else(|| between(&raw, "<local-command-stderr>", "</local-command-stderr>"))
                    .unwrap_or(&raw);
                push(&mut out, "cmdout", cut(body.trim(), 4000), None)
            }
            "system" if v["subtype"] == "init" => push(
                &mut out,
                "start",
                format!("세션 시작, 모델 {}", v["model"].as_str().unwrap_or("?")),
                None,
            ),
            "assistant" => {
                for b in blocks(&v) {
                    match b["type"].as_str() {
                        Some("text") => push(&mut out, "text", s(&b["text"]), None),
                        Some("tool_use") => push(&mut out, "tool", format!("{} {}", s(&b["name"]), brief(&b["input"])), None),
                        _ => {}
                    }
                }
            }
            "user" => {
                // 다른 세션이 보낸 메시지: 이 앱에서 보낸 것은 app, 그 밖은 peer
                if let Some((from, body)) = peer_message(&v) {
                    match body.strip_prefix(crate::talk::PREFIX) {
                        Some(rest) => push(&mut out, "app", cut(rest.trim(), 2000), None),
                        None => push(&mut out, "peer", cut(&format!("{from}: {}", body.trim()), 2000), None),
                    }
                    continue;
                }
                // 사람이 친 / 명령: <command-name>/context</command-name> … <command-args>…</command-args>
                let meta = v["isMeta"].as_bool() == Some(true) || v["isCompactSummary"].as_bool() == Some(true);
                if let Some(t) = v["message"]["content"].as_str().filter(|_| !meta)
                    && let Some(name) = between(t, "<command-name>", "</command-name>")
                {
                    let args = between(t, "<command-args>", "</command-args>").unwrap_or("").trim();
                    let name = name.trim();
                    let name = if name.starts_with('/') { name.to_string() } else { format!("/{name}") };
                    push(&mut out, "command", if args.is_empty() { name } else { format!("{name} {}", cut(args, 400)) }, None);
                    continue;
                }
                // 사람이 한 말 (메타·압축 요약·<로 시작하는 명령 출력은 뺀다)
                if let Some(t) = v["message"]["content"].as_str().filter(|t| !meta && !t.trim_start().starts_with('<')) {
                    push(&mut out, "user", cut(t.trim(), 600), None);
                }
                for b in blocks(&v) {
                    if b["type"] == "text" && !meta {
                        let t = s(&b["text"]);
                        if !t.trim_start().starts_with('<') {
                            push(&mut out, "user", cut(t.trim(), 600), None);
                        }
                    }
                    if b["type"] == "tool_result" {
                        let ok = !b["is_error"].as_bool().unwrap_or(false);
                        push(&mut out, "tool_result", cut(&content_text(&b["content"]), 300), Some(ok));
                    }
                }
            }
            "result" => push(&mut out, "result", s(&v["result"]), Some(!v["is_error"].as_bool().unwrap_or(false))),
            _ => {}
        }
    }
    let skip = out.len().saturating_sub(max);
    out.into_iter().skip(skip).collect()
}

/// `<cross-session-message from-name="…">본문</cross-session-message>` 이 든 줄이면 (보낸 이름, 본문)
fn peer_message(v: &Value) -> Option<(String, String)> {
    let c = &v["message"]["content"];
    let text = match c {
        Value::String(t) => t.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => return None,
    };
    let start = text.find("<cross-session-message")?;
    let rest = &text[start..];
    let open_end = rest.find('>')?;
    let head = &rest[..open_end];
    let from = head
        .split("from-name=\"")
        .nth(1)
        .and_then(|x| x.split('"').next())
        .unwrap_or("다른 세션")
        .to_string();
    let body = &rest[open_end + 1..];
    let body = body.split("</cross-session-message>").next().unwrap_or(body);
    Some((from, body.trim().to_string()))
}

/// a 와 b 사이의 글
fn between<'a>(text: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = text.find(a)? + a.len();
    let j = text[i..].find(b)? + i;
    Some(&text[i..j])
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn blocks(v: &Value) -> Vec<Value> {
    v["message"]["content"].as_array().cloned().unwrap_or_default()
}

/// 도구 입력에서 사람이 알아볼 한 가지 (파일 경로, 명령 등)
fn brief(input: &Value) -> String {
    for k in ["file_path", "command", "pattern", "path", "url", "description", "prompt"] {
        if let Some(x) = input[k].as_str() {
            return cut(x, 160);
        }
    }
    cut(&input.to_string(), 160)
}

fn content_text(c: &Value) -> String {
    match c {
        Value::String(t) => t.clone(),
        Value::Array(items) => items.iter().filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn cut(text: &str, n: usize) -> String {
    match text.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stream_json() {
        let log = [
            r#"{"type":"fleet","text":"시도 1/1"}"#,
            r#"{"type":"system","subtype":"init","session_id":"s1","model":"haiku"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"읽어 볼게요"},{"type":"tool_use","name":"Read","input":{"file_path":"/x/README.md"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":[{"type":"text","text":"내용"}],"is_error":false}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"한 줄 요약"}"#,
            "깨진 줄",
        ]
        .join("\n");
        let ev = from_log(&log, 100);
        let kinds: Vec<_> = ev.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["fleet", "start", "text", "tool", "tool_result", "result"]);
        assert_eq!(ev[3].text, "Read /x/README.md");
        assert_eq!(ev[4].ok, Some(true));
        assert_eq!(from_log(&log, 2).len(), 2);
    }

    #[test]
    fn reads_a_session_transcript() {
        let log = [
            r#"{"type":"user","timestamp":"2026-12-03T01:00:00Z","message":{"content":"[hudson-fleet 요청] #9 를 해 주세요"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"메타"}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/mcp</command-name>"}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>sonnet</command-args>"}}"#,
            r#"{"type":"system","subtype":"local_command","content":"<local-command-stdout>Set model to Sonnet 5.5</local-command-stdout>"}"#,
            r#"{"type":"assistant","timestamp":"2026-12-03T01:00:05Z","message":{"content":[{"type":"thinking","thinking":"..."}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-03T01:00:06Z","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"git status"}}]}}"#,
        ]
        .join("\n");
        let ev = from_log(&log, 100);
        let kinds: Vec<_> = ev.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["user", "command", "command", "cmdout", "tool"]);
        assert_eq!(ev[0].at.as_deref(), Some("2026-12-03T01:00:00Z"));
        // / 명령과 그 결과
        assert_eq!((ev[1].text.as_str(), ev[2].text.as_str(), ev[3].text.as_str()), ("/mcp", "/model sonnet", "Set model to Sonnet 5.5"));
        assert_eq!(ev[4].text, "Bash git status");
        // 다른 세션의 메시지: 이 앱에서 보낸 것과 다른 세션이 보낸 것
        let peer = [
            r#"{"type":"user","isMeta":true,"message":{"content":"Another Claude session sent a message:\n<cross-session-message from=\"uds:/x\" from-name=\"hudson-fleet 앱\" from-mode=\"prompting\">\n[hudson-fleet 앱에서 사용자가 보낸 말]\n왜 그렇게 했어?\n</cross-session-message>\n\nThis came from another"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"Another Claude session sent a message:\n<cross-session-message from=\"uds:/y\" from-name=\"worker\">\n테스트 통과\n</cross-session-message>"}}"#,
        ]
        .join("\n");
        let ev = from_log(&peer, 10);
        assert_eq!((ev[0].kind, ev[0].text.as_str()), ("app", "왜 그렇게 했어?"));
        assert_eq!((ev[1].kind, ev[1].text.as_str()), ("peer", "worker: 테스트 통과"));
    }
}
