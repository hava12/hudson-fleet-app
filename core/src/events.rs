//! 실행 기록 파일(stream-json 한 줄씩)을 화면에 보일 줄로 줄인다.
//! 에이전트의 말, 쓴 도구, 도구 결과, 마지막 답, 실행기 기록, 오류 출력만 남긴다.
//! Claude Code 세션의 대화 기록(~/.claude/projects/*/<sid>.jsonl)도 같은 모양이라 그대로 읽는다 (사람이 한 말과 시각이 더 있다).

use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub struct Event {
    /// start · user · text · tool · tool_result · result · fleet · stderr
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
        match v["type"].as_str().unwrap_or("") {
            "fleet" => push(&mut out, "fleet", s(&v["text"]), None),
            "stderr" | "stdout" => push(&mut out, "stderr", s(&v["text"]), None),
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
                // 사람이 한 말 (메타·압축 요약·<로 시작하는 명령 출력은 뺀다)
                let meta = v["isMeta"].as_bool() == Some(true) || v["isCompactSummary"].as_bool() == Some(true);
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
            r#"{"type":"assistant","timestamp":"2026-12-03T01:00:05Z","message":{"content":[{"type":"thinking","thinking":"..."}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-03T01:00:06Z","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"git status"}}]}}"#,
        ]
        .join("\n");
        let ev = from_log(&log, 100);
        let kinds: Vec<_> = ev.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["user", "tool"]);
        assert_eq!(ev[0].at.as_deref(), Some("2026-12-03T01:00:00Z"));
        assert_eq!(ev[1].text, "Bash git status");
    }
}
