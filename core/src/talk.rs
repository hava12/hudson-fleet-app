//! Sessions 탭의 [보내기]: 앱에서 세션에 말을 건다.
//!
//! - 열려 있는 세션(Ghostty·VS Code·Claude 앱·뒤에서 도는 세션): Claude Code 의 세션 간 메시지로 보낸다.
//!   이 앱은 Claude 세션이 아니라 직접 보낼 수 없으므로, 전달만 하는 작은 claude(haiku, 이름 "hudson-fleet 앱")를
//!   잠깐 띄워 SendMessage 로 보낸다. 받는 세션은 동료 세션의 요청으로 받아 자기 권한 안에서 처리한다.
//!   일하는 중이면 지금 일을 마친 뒤 받고, 쉬는 중이면 바로 받는다.
//! - 끝난 세션: `claude --bg --resume <sid> "<말>"` 로 같은 세션 번호를 뒤에서 다시 띄워 이어서 말한다.

use crate::{job::home, records::cut, runner::SESSION_VARS};
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// 전달용 claude 의 이름 (받는 세션에는 이 이름에서 온 메시지로 보인다)
pub const RELAY_NAME: &str = "hudson-fleet 앱";
/// 앱에서 보낸 말 앞에 붙이는 줄 (대화 화면에서 "나 (앱)" 으로 보인다)
pub const PREFIX: &str = "[hudson-fleet 앱에서 사용자가 보낸 말]";

fn clean(cmd: &mut Command) {
    for v in SESSION_VARS {
        cmd.env_remove(v);
    }
}

/// 열려 있는 세션에 메시지를 보낸다. name: claude agents 목록의 이름, kind: interactive·background (같은 이름이 여럿일 때 고르는 단서)
pub fn relay(claude: &str, name: &str, kind: &str, text: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("세션 이름을 알 수 없어 보낼 수 없어요".into());
    }
    let kind = if kind == "background" { "bg" } else { kind };
    let prompt = format!(
        "너는 메시지를 전달만 하는 도우미다. 다른 일은 하지 마라.\n\
         SendMessage 를 한 번만 불러 to=\"{name}\" 에게 아래 --- 다음 글을 한 글자도 바꾸지 말고 그대로 보내라.\n\
         이름이 같은 세션이 여럿이라 보내지 못하면 ListAgents 로 보고 '{kind}' 인 것의 '이름 [ref]' 로 보내라. 그래도 하나로 못 고르면 보내지 마라.\n\
         보냈으면 sent, 못 보냈으면 failed: 와 이유 한 줄만 답하고 끝내라.\n---\n{PREFIX}\n{text}"
    );
    let mut cmd = Command::new(claude);
    cmd.args(["-p", "-n", RELAY_NAME, "--model", "haiku", "--strict-mcp-config", "--no-session-persistence"])
        .args(["--tools", "SendMessage,ListAgents", "--allowedTools", "SendMessage ListAgents", "--output-format", "json"])
        .current_dir(home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    clean(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("claude 를 실행하지 못했어요: {e}"))?;
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(prompt.as_bytes());
    }
    // 90초 안에 끝나지 않으면 끈다
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() > Duration::from_secs(90) => {
                let _ = child.kill();
                return Err("전달이 90초 안에 끝나지 않았어요".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let result = v["result"].as_str().unwrap_or("").trim().to_string();
    if result.starts_with("sent") {
        return Ok(());
    }
    let why = if result.is_empty() { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { result };
    Err(format!("보내지 못했어요: {}", cut(why.trim_start_matches("failed:").trim(), 300)))
}

/// 고를 수 있는 effort (claude --effort)
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// 앱이 세션을 띄울 때 고른 모델·effort → claude 인자. 비운 것은 넘기지 않는다 (세션이 쓰던 것·Claude Code 기본 그대로).
/// model: 별명(opus·sonnet·haiku·fable)이나 claude-opus-5-5 같은 전체 이름
pub fn model_args(model: Option<&str>, effort: Option<&str>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
        let ok = m.len() <= 80
            && m.starts_with(|c: char| c.is_ascii_alphanumeric())
            && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c));
        if !ok {
            return Err(format!("모델 이름을 읽지 못했어요: {}", cut(m, 80)));
        }
        out.extend(["--model".to_string(), m.to_string()]);
    }
    if let Some(e) = effort.map(str::trim).filter(|e| !e.is_empty()) {
        if !EFFORTS.contains(&e) {
            return Err(format!("effort 는 {} 중 하나예요", EFFORTS.join(", ")));
        }
        out.extend(["--effort".to_string(), e.to_string()]);
    }
    Ok(out)
}

/// 다시 띄운 결과. copy: 뒤에서 돌던 세션은 자기 설정을 지켜서, 모델·effort 를 바꾸면 Claude Code 가 복사본(새 세션)을 띄운다
pub struct Resumed {
    pub bg_id: String,
    pub copy: bool,
}

/// 끝난 세션을 같은 번호로 뒤에서 다시 띄워 이어서 말한다. extra: model_args 로 만든 모델·effort
pub fn resume(claude: &str, sid: &str, folder: &str, text: &str, extra: &[String]) -> Result<Resumed, String> {
    if !Path::new(folder).is_dir() {
        return Err(format!("그 세션의 폴더가 없어요: {folder}"));
    }
    let mut cmd = Command::new(claude);
    cmd.args(["--bg", "--resume", sid]).args(extra).arg(text).current_dir(folder).stdin(Stdio::null());
    clean(&mut cmd);
    let out = cmd.output().map_err(|e| format!("claude 를 실행하지 못했어요: {e}"))?;
    let all = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if all.contains("not trusted") {
        return Err(format!(
            "이 폴더는 아직 Claude Code 가 신뢰하지 않아요: {folder}\n터미널에서 그 폴더로 가 claude 를 한 번 열고 신뢰를 허락한 뒤 다시 보내세요"
        ));
    }
    let bg_id = crate::assign::parse_bg_id(&all).ok_or_else(|| format!("세션을 띄우지 못했어요: {}", cut(all.trim(), 300)))?;
    Ok(Resumed { copy: all.contains("started a copy"), bg_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 가짜 claude: 받은 인자와 입력을 적고, 입력에 "실패" 가 있으면 failed 로 답한다
    const FAKE: &str = r#"#!/bin/sh
d="$(dirname "$0")"
if [ "$1" = "--bg" ]; then
  printf '%s\n' "$*" > "$d/bg.log"
  case "$*" in *--model*) echo "note: background session abc keeps its own saved options, so the flags you passed started a copy as def67890."; echo "backgrounded · def67890"; exit 0 ;; esac
  echo "backgrounded · abc12345"; exit 0
fi
p=$(cat)
printf 'ARGS %s\n%s\n' "$*" "$p" > "$d/relay.log"
case "$p" in *실패*) r='failed: 같은 이름이 여럿' ;; *) r='sent' ;; esac
printf '{"type":"result","result":"%s"}\n' "$r"
"#;

    fn fake(name: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("fleet-talk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("claude");
        std::fs::write(&f, FAKE).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = f.to_string_lossy().into_owned();
        (dir, s)
    }

    #[test]
    fn relays_and_resumes() {
        let (dir, claude) = fake("relay");
        relay(&claude, "hudson-fleet-6c", "interactive", "방금 바꾼 것 설명해 줘").unwrap();
        let log = std::fs::read_to_string(dir.join("relay.log")).unwrap();
        assert!(log.contains("-p -n hudson-fleet 앱 --model haiku"), "{log}");
        assert!(log.contains("--tools SendMessage,ListAgents"));
        assert!(log.contains("to=\"hudson-fleet-6c\""));
        assert!(log.contains(&format!("{PREFIX}\n방금 바꾼 것 설명해 줘")));
        assert!(relay(&claude, "x", "background", "실패해 봐").unwrap_err().contains("같은 이름이 여럿"));
        assert!(relay(&claude, " ", "interactive", "x").is_err());
        let folder = dir.to_string_lossy().into_owned();
        let r = resume(&claude, "11111111-2222-3333-4444-555555555555", &folder, "이어서 해 줘", &[]).unwrap();
        assert_eq!((r.bg_id.as_str(), r.copy), ("abc12345", false));
        assert!(std::fs::read_to_string(dir.join("bg.log")).unwrap().starts_with("--bg --resume 11111111-2222-3333-4444-555555555555 이어서 해 줘"));
        // 모델·effort 를 고르면 같이 넘긴다
        let extra = model_args(Some("haiku"), Some("low")).unwrap();
        // 뒤에서 돌던 세션은 복사본으로 이어진다
        let r = resume(&claude, "11111111-2222-3333-4444-555555555555", &folder, "가볍게", &extra).unwrap();
        assert_eq!((r.bg_id.as_str(), r.copy), ("def67890", true));
        assert!(std::fs::read_to_string(dir.join("bg.log")).unwrap().starts_with("--bg --resume 11111111-2222-3333-4444-555555555555 --model haiku --effort low 가볍게"));
        assert!(resume(&claude, "x", "/no/such/folder", "x", &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checks_model_and_effort() {
        assert!(model_args(None, None).unwrap().is_empty());
        assert!(model_args(Some(" "), Some("")).unwrap().is_empty());
        assert_eq!(model_args(Some("claude-opus-5-5[1m]"), None).unwrap(), ["--model", "claude-opus-5-5[1m]"]);
        assert_eq!(model_args(None, Some("max")).unwrap(), ["--effort", "max"]);
        assert!(model_args(Some("--dangerously-skip-permissions"), None).is_err());
        assert!(model_args(Some("opus; rm"), None).is_err());
        assert!(model_args(None, Some("ultra")).unwrap_err().contains("low, medium"));
    }
}
