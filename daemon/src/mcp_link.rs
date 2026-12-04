//! [MCP 연결] 버튼: 이 앱의 작업 기록 도구를 Claude Code 사용자 설정에 MCP 서버(표준 입출력)로 등록한다.
//!
//! Claude Code 명령만 쓰고, Claude Code 설정 파일을 직접 고치지 않는다.
//! - 연결: `claude mcp remove --scope user hudson-fleet` (있으면) → `claude mcp add --scope user hudson-fleet -- <이 실행 파일> mcp`
//! - 상태: `claude mcp get hudson-fleet` (등록된 명령과, Claude Code 가 실제로 띄워 본 결과)
//! - 끊기: `claude mcp remove --scope user hudson-fleet`
//!
//! 등록되면 Claude Code 가 세션마다 `<이 실행 파일> mcp` 를 띄우고, 도구 이름은 `mcp__hudson-fleet__task_start` 처럼 된다.

use fleet_core::{job::expand, runner::SESSION_VARS};
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
};

/// Claude Code 에 등록하는 MCP 서버 이름
pub const NAME: &str = "hudson-fleet";

pub struct McpLink {
    /// 실행할 claude 명령 (시험에서는 가짜)
    pub claude: PathBuf,
    /// 등록할 실행 파일 (이 앱). Claude Code 가 `<exe> mcp` 로 띄운다
    pub exe: PathBuf,
    /// 기록 도구에 넘길 환경 변수. 앱이 기본이 아닌 데이터 폴더를 쓸 때만 그 폴더를 넘긴다
    pub env: Vec<(String, String)>,
    /// 명령을 돌릴 폴더. 어떤 프로젝트 폴더의 .mcp.json 도 섞이지 않게 홈에서 돌린다
    pub cwd: PathBuf,
}

impl McpLink {
    /// 지금 도는 이 실행 파일을 등록한다 (Mac 앱이면 /Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app).
    pub fn for_this_app(data_dir: &Path) -> Self {
        let exe = std::env::current_exe().map(|p| p.canonicalize().unwrap_or(p)).unwrap_or_default();
        let env = if data_dir == expand(crate::DEFAULT_DATA_DIR) {
            Vec::new()
        } else {
            vec![("HUDSON_FLEET_APP_DATA".to_string(), data_dir.display().to_string())]
        };
        Self { claude: PathBuf::from("claude"), exe, env, cwd: expand("~") }
    }

    /// 등록할 명령 (화면에 보여 준다)
    fn command(&self) -> String {
        format!("{} mcp", self.exe.display())
    }

    /// claude 명령을 돌려 (성공 여부, 출력)을 준다. claude 가 없으면 Err.
    fn run(&self, args: &[&str]) -> Result<(bool, String), String> {
        let mut c = Command::new(&self.claude);
        c.args(args).current_dir(&self.cwd);
        // Claude Code 세션 안에서 띄운 앱이어도 바깥 사용자 설정을 다루게 세션 변수를 뺀다
        for v in SESSION_VARS {
            c.env_remove(v);
        }
        match fleet_core::output_within(&mut c, std::time::Duration::from_secs(20)) {
            Ok(None) => Err("claude 가 20초 안에 답하지 않았어요. 잠시 뒤에 다시 눌러 주세요".into()),
            Ok(Some(o)) => {
                let text = format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                Ok((o.status.success(), text.trim().to_string()))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                Err("Claude Code(claude 명령)를 찾지 못했어요. Claude Code 를 설치한 뒤 다시 눌러 주세요.".into())
            }
            Err(e) => Err(format!("claude 를 실행하지 못했어요: {e}")),
        }
    }

    /// 연결 상태.
    /// state: connected(이 앱으로 등록됨) · elsewhere(같은 이름이 다른 명령을 가리킴) · none(등록 안 됨) · no_claude
    pub fn status(&self) -> Value {
        let mut out = json!({ "name": NAME, "command": self.command() });
        let o = out.as_object_mut().expect("객체");
        match self.run(&["mcp", "get", NAME]) {
            Err(e) => {
                o.insert("state".into(), "no_claude".into());
                o.insert("message".into(), e.into());
            }
            Ok((false, _)) => {
                o.insert("state".into(), "none".into());
            }
            Ok((true, text)) => {
                let field = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key).map(|v| v.trim().to_string()));
                let current = match (field("Command:"), field("Args:")) {
                    (Some(c), Some(a)) if !a.is_empty() => format!("{c} {a}"),
                    (Some(c), _) => c,
                    _ => String::new(),
                };
                let status = field("Status:").unwrap_or_default();
                let ours = current == self.command();
                o.insert("state".into(), if ours { "connected" } else { "elsewhere" }.into());
                o.insert("current".into(), current.into());
                o.insert("scope".into(), field("Scope:").unwrap_or_default().into());
                // Claude Code 가 방금 띄워 본 결과 (✔ Connected / ✘ Failed to connect)
                o.insert("healthy".into(), (status.contains('✔') || status.to_lowercase().starts_with("connected")).into());
                o.insert("check".into(), status.into());
            }
        }
        out
    }

    /// 이 앱으로 등록한다. 같은 이름이 있으면 지우고 다시 등록한다.
    pub fn connect(&self) -> Result<Value, String> {
        if self.exe.as_os_str().is_empty() {
            return Err("이 앱의 실행 파일 위치를 알 수 없어요".into());
        }
        // 사용자 설정에 없으면 실패하지만 상관없다
        self.run(&["mcp", "remove", "--scope", "user", NAME])?;
        let exe = self.exe.display().to_string();
        let env: Vec<String> = self.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let mut args = vec!["mcp", "add", "--scope", "user", NAME];
        for e in &env {
            args.extend(["-e", e.as_str()]);
        }
        args.extend(["--", exe.as_str(), "mcp"]);
        let (ok, text) = self.run(&args)?;
        if !ok {
            return Err(format!("Claude Code 에 등록하지 못했어요: {text}"));
        }
        Ok(self.status())
    }

    /// 등록을 지운다. 원래 없었으면 그대로 둔다.
    pub fn disconnect(&self) -> Result<Value, String> {
        let (ok, text) = self.run(&["mcp", "remove", "--scope", "user", NAME])?;
        if !ok && !text.contains("No MCP server") {
            return Err(format!("연결을 끊지 못했어요: {text}"));
        }
        Ok(self.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// `claude mcp add/get/remove` 를 흉내 내는 가짜 claude: 등록 내용을 한 파일에 두고, 받은 인자를 적는다.
    fn fake_claude(dir: &Path) -> PathBuf {
        let path = dir.join("claude");
        std::fs::write(
            &path,
            r#"#!/bin/sh
D="$(dirname "$0")"
echo "$*" >> "$D/calls.log"
case "$1 $2" in
  "mcp get")
    [ -f "$D/registered" ] || { echo "No MCP server named \"$3\"." >&2; exit 1; }
    printf '%s:\n  Scope: User config (available in all your projects)\n  Status: ✔ Connected\n  Type: stdio\n%s\n  Environment:\n' "$3" "$(cat "$D/registered")"
    ;;
  "mcp add")
    [ -f "$D/registered" ] && { echo "MCP server $5 already exists in user config" >&2; exit 1; }
    shift 5
    while [ "$1" = "-e" ]; do shift 2; done
    shift
    printf '  Command: %s\n  Args: %s\n' "$1" "$2" > "$D/registered"
    ;;
  "mcp remove")
    [ -f "$D/registered" ] || { echo "No MCP server named \"$5\" in user scope" >&2; exit 1; }
    rm "$D/registered"
    ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn link(name: &str) -> (McpLink, PathBuf) {
        let dir = std::env::temp_dir().join(format!("fleet-mcp-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let link = McpLink {
            claude: fake_claude(&dir),
            exe: PathBuf::from("/Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app"),
            env: Vec::new(),
            cwd: dir.clone(),
        };
        (link, dir)
    }

    #[test]
    fn connects_reports_and_disconnects() {
        let (link, dir) = link("cycle");
        assert_eq!(link.status()["state"], "none");

        let s = link.connect().unwrap();
        assert_eq!(s["state"], "connected");
        assert_eq!(s["healthy"], true);
        assert_eq!(s["current"], "/Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app mcp");
        // 다시 눌러도 (이미 있어도) 지우고 다시 등록해 그대로 연결됨
        assert_eq!(link.connect().unwrap()["state"], "connected");

        assert_eq!(link.disconnect().unwrap()["state"], "none");
        // 이미 끊긴 것을 또 끊어도 괜찮다
        assert_eq!(link.disconnect().unwrap()["state"], "none");

        let calls = std::fs::read_to_string(dir.join("calls.log")).unwrap();
        assert!(calls.contains(
            "mcp add --scope user hudson-fleet -- /Applications/hudson-fleet.app/Contents/MacOS/hudson-fleet-app mcp"
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notices_a_registration_pointing_elsewhere_and_passes_data_dir() {
        let (mut link, dir) = link("elsewhere");
        std::fs::write(dir.join("registered"), "  Command: /old/place/hudson-fleet\n  Args: mcp\n").unwrap();
        let s = link.status();
        assert_eq!(s["state"], "elsewhere");
        assert_eq!(s["current"], "/old/place/hudson-fleet mcp");

        link.env = vec![("HUDSON_FLEET_APP_DATA".into(), "/tmp/data".into())];
        assert_eq!(link.connect().unwrap()["state"], "connected");
        let calls = std::fs::read_to_string(dir.join("calls.log")).unwrap();
        assert!(calls.contains("mcp add --scope user hudson-fleet -e HUDSON_FLEET_APP_DATA=/tmp/data -- "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn says_so_when_claude_is_missing() {
        let (mut link, dir) = link("missing");
        link.claude = dir.join("no-such-claude");
        let s = link.status();
        assert_eq!(s["state"], "no_claude");
        assert!(s["message"].as_str().unwrap().contains("찾지 못했어요"));
        assert!(link.connect().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
