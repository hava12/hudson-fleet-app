//! [도우미 알림] (Claude Code 훅): 사람이 말을 보낼 때마다, 그 세션에 연결된 도우미를 Claude 에게 알린다.
//!
//! - `<앱> hook prompt`: Claude Code 가 UserPromptSubmit 훅으로 부른다. 표준 입력의 session_id 로 앱에 도우미를 묻고,
//!   있으면 `{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":"…"}}` 를 낸다.
//!   도우미가 없거나 앱이 꺼져 있으면 아무것도 내지 않는다 (늘 0 으로 끝나 말 보내기를 막지 않는다).
//! - HookLink: 설정 화면의 [켜기]·[끄기]. Claude Code 사용자 설정(~/.claude/settings.json)의 hooks.UserPromptSubmit 에
//!   그 명령 한 줄을 더하거나 뺀다. 다른 설정은 글자 그대로(키 순서까지) 두고, 바꾸기 전 기록 폴더에 복사본을 남긴다.
//!   Claude Code 에는 훅을 등록하는 명령이 없어 이 파일만 직접 고친다.

use crate::Config;
use fleet_core::job::expand;
use indexmap::IndexMap;
use serde_json::{Value, json, value::RawValue};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::ExitCode,
};

/// `<앱> hook <이름>` 을 돈다
pub fn run(cfg: &Config, which: &str) -> ExitCode {
    if which == "prompt" {
        let mut input = String::new();
        let _ = std::io::stdin().read_to_string(&mut input);
        if let Some(out) = prompt_output(cfg.port, &input) {
            println!("{out}");
        }
    }
    ExitCode::SUCCESS
}

/// UserPromptSubmit 훅의 출력: 그 세션에 도우미가 있으면 Claude 에게 덧붙일 글
fn prompt_output(port: u16, input: &str) -> Option<String> {
    let v: Value = serde_json::from_str(input).ok()?;
    let sid = v["session_id"].as_str().filter(|s| fleet_core::records::valid_sid(s))?;
    let note = crate::mcp::helpers_note(port, sid)?;
    Some(json!({ "hookSpecificOutput": { "hookEventName": "UserPromptSubmit", "additionalContext": format!("[hudson-fleet] {note}") } }).to_string())
}

pub struct HookLink {
    /// Claude Code 사용자 설정 파일
    pub file: PathBuf,
    /// 훅으로 부를 실행 파일 (이 앱)
    pub exe: PathBuf,
    /// 기본이 아닌 포트·기록 폴더를 쓸 때만 넘기는 환경 변수
    pub env: Vec<(String, String)>,
    /// 바꾸기 전 설정의 복사본
    pub backup: PathBuf,
}

/// 셸에서 한 낱말로 읽히게 감싼다
fn quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-=".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// 이 앱이 넣은 훅인가 (실행 파일 위치가 달라도: hudson-fleet 의 `hook prompt`)
fn ours(cmd: &str) -> bool {
    cmd.contains("hudson-fleet") && cmd.trim_end().ends_with("hook prompt")
}

type Obj = IndexMap<String, Box<RawValue>>;

fn raw<T: serde::Serialize>(v: &T) -> Result<Box<RawValue>, String> {
    RawValue::from_string(serde_json::to_string_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

impl HookLink {
    pub fn for_this_app(data_dir: &Path, port: u16) -> Self {
        let exe = std::env::current_exe().map(|p| p.canonicalize().unwrap_or(p)).unwrap_or_default();
        let mut env = Vec::new();
        if port != 8770 {
            env.push(("HUDSON_FLEET_APP_PORT".to_string(), port.to_string()));
        }
        if data_dir != expand(crate::DEFAULT_DATA_DIR) {
            env.push(("HUDSON_FLEET_APP_DATA".to_string(), data_dir.display().to_string()));
        }
        Self { file: expand("~/.claude/settings.json"), exe, env, backup: data_dir.join("claude-settings.before-hook.json") }
    }

    /// 훅으로 넣을 명령
    pub fn command(&self) -> String {
        let env: Vec<String> = self.env.iter().map(|(k, v)| format!("{k}={}", quote(v))).collect();
        let exe = quote(&self.exe.to_string_lossy());
        if env.is_empty() { format!("{exe} hook prompt") } else { format!("{} {exe} hook prompt", env.join(" ")) }
    }

    fn read(&self) -> Result<Obj, String> {
        match std::fs::read_to_string(&self.file) {
            Ok(t) if t.trim().is_empty() => Ok(Obj::new()),
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("Claude Code 설정 파일을 읽지 못했어요 ({}): {e}", self.file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Obj::new()),
            Err(e) => Err(format!("Claude Code 설정 파일을 열지 못했어요: {e}")),
        }
    }

    /// 지금 UserPromptSubmit 훅들 (묶음 [{matcher?, hooks:[{type, command}]}])
    fn groups(top: &Obj) -> Result<(Obj, Vec<Value>), String> {
        let hooks: Obj = match top.get("hooks") {
            Some(r) => serde_json::from_str(r.get()).map_err(|e| format!("hooks 를 읽지 못했어요: {e}"))?,
            None => Obj::new(),
        };
        let groups: Vec<Value> = match hooks.get("UserPromptSubmit") {
            Some(r) => serde_json::from_str(r.get()).map_err(|e| format!("UserPromptSubmit 훅을 읽지 못했어요: {e}"))?,
            None => Vec::new(),
        };
        Ok((hooks, groups))
    }

    /// {state: on · elsewhere · off, command, current?, file}
    pub fn status(&self) -> Value {
        let mine = self.command();
        let found: Vec<String> = self
            .read()
            .and_then(|top| Self::groups(&top))
            .map(|(_, g)| {
                g.iter()
                    .flat_map(|x| x["hooks"].as_array().cloned().unwrap_or_default())
                    .filter_map(|h| h["command"].as_str().map(String::from))
                    .filter(|c| ours(c))
                    .collect()
            })
            .unwrap_or_default();
        let state = if found.iter().any(|c| c == &mine) {
            "on"
        } else if found.is_empty() {
            "off"
        } else {
            "elsewhere"
        };
        json!({ "state": state, "command": mine, "current": found.first(), "file": self.file.display().to_string() })
    }

    /// 켜기(on)·끄기. 이 앱의 훅만 빼고 넣는다
    pub fn set(&self, on: bool) -> Result<Value, String> {
        let mut top = self.read()?;
        let (mut hooks, groups) = Self::groups(&top)?;
        // 이 앱의 훅을 빼고, 비게 된 묶음은 지운다
        let mut kept: Vec<Value> = Vec::new();
        for mut g in groups {
            let had = g["hooks"].as_array().map(|a| a.len()).unwrap_or(0);
            if let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) {
                list.retain(|h| !h["command"].as_str().is_some_and(ours));
                if list.is_empty() && had > 0 {
                    continue;
                }
            }
            kept.push(g);
        }
        if on {
            kept.push(json!({ "hooks": [{ "type": "command", "command": self.command(), "timeout": 5 }] }));
        }
        if kept.is_empty() {
            hooks.shift_remove("UserPromptSubmit");
        } else {
            hooks.insert("UserPromptSubmit".into(), raw(&kept)?);
        }
        if hooks.is_empty() {
            top.shift_remove("hooks");
        } else {
            top.insert("hooks".into(), raw(&hooks)?);
        }
        // 바꾸기 전 설정을 남기고, 다 쓴 뒤 바꿔 끼운다
        if self.file.is_file() {
            std::fs::copy(&self.file, &self.backup).map_err(|e| format!("설정 복사본을 남기지 못했어요: {e}"))?;
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&top).map_err(|e| e.to_string())?;
        let tmp = self.file.with_extension("json.hudson-fleet.tmp");
        std::fs::write(&tmp, format!("{text}\n")).and_then(|_| std::fs::rename(&tmp, &self.file)).map_err(|e| format!("Claude Code 설정을 쓰지 못했어요: {e}"))?;
        Ok(self.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(dir: &Path) -> HookLink {
        HookLink { file: dir.join("settings.json"), exe: PathBuf::from("/Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app"), env: vec![], backup: dir.join("backup.json") }
    }

    #[test]
    fn turns_on_and_off_keeping_other_settings_as_they_were() {
        let dir = std::env::temp_dir().join(format!("fleet-hook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = "{\n  \"model\": \"opus\",\n  \"modelSettings\": {\"z\": 1, \"a\": 2},\n  \"hooks\": {\n    \"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"say done\"}]}],\n    \"UserPromptSubmit\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"my-own-hook\"}]}]\n  },\n  \"theme\": \"dark\"\n}\n";
        std::fs::write(dir.join("settings.json"), before).unwrap();
        let l = link(&dir);
        assert_eq!(l.status()["state"], "off");
        assert_eq!(l.set(true).unwrap()["state"], "on");
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        // 키 순서와 다른 값은 그대로 (modelSettings 안의 z·a 순서도)
        assert!(text.find("\"model\"").unwrap() < text.find("\"modelSettings\"").unwrap() && text.find("\"hooks\"").unwrap() < text.find("\"theme\"").unwrap());
        assert!(text.contains("{\"z\": 1, \"a\": 2}"));
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["command"], "say done");
        let ups = v["hooks"]["UserPromptSubmit"].as_array().unwrap();
        assert_eq!(ups.len(), 2);
        assert_eq!(ups[0]["hooks"][0]["command"], "my-own-hook");
        assert_eq!(ups[1]["hooks"][0]["command"], "/Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app hook prompt");
        assert_eq!(std::fs::read_to_string(dir.join("backup.json")).unwrap(), before);
        // 두 번 켜도 하나
        l.set(true).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(v["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 2);
        // 끄면 이 앱의 것만 빠진다
        assert_eq!(l.set(false).unwrap()["state"], "off");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(v["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 1);
        assert_eq!(v["model"], "opus");
    }

    #[test]
    fn removes_empty_hooks_and_works_without_a_file() {
        let dir = std::env::temp_dir().join(format!("fleet-hook2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = link(&dir);
        assert_eq!(l.status()["state"], "off");
        l.set(true).unwrap();
        l.set(false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap().trim(), "{}");
        // 다른 곳의 이 앱 훅 (앱을 옮김) → elsewhere
        std::fs::write(dir.join("settings.json"), "{\"hooks\":{\"UserPromptSubmit\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"/old/hudson-fleet-app hook prompt\"}]}]}}").unwrap();
        assert_eq!(l.status()["state"], "elsewhere");
        l.set(true).unwrap();
        assert_eq!(l.status()["state"], "on");
    }

    #[test]
    fn quotes_paths_and_env() {
        let l = HookLink { file: PathBuf::new(), exe: PathBuf::from("/A B/hudson-fleet"), env: vec![("HUDSON_FLEET_APP_PORT".into(), "8771".into())], backup: PathBuf::new() };
        assert_eq!(l.command(), "HUDSON_FLEET_APP_PORT=8771 '/A B/hudson-fleet' hook prompt");
        assert!(prompt_output(1, "not json").is_none());
        assert!(prompt_output(1, "{\"session_id\":\"../x\"}").is_none());
    }
}
