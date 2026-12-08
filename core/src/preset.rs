//! 세션 프리셋: 에이전트·모델·effort·권한을 미리 정해 두고, 새 세션을 띄우거나 Job 을 만들 때 골라 쓴다.
//! 기록 폴더의 presets.json 에 적는다. 고를 때 값을 복사해 쓰므로, 프리셋을 고쳐도 이미 만든 세션·Job 은 그대로다.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Claude Code 권한 모드 (--permission-mode). 비우면 Claude Code 기본(물어봄)
pub const MODES: [&str; 4] = ["auto", "acceptEdits", "plan", "bypassPermissions"];
/// Codex 샌드박스 (-s)
pub const SANDBOXES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];
/// Codex 승인 (-a)
pub const APPROVALS: [&str; 2] = ["on-request", "never"];
/// Antigravity(agy) 권한 모드 (--mode). 비우면 agy 기본
pub const AGY_MODES: [&str; 3] = ["accept-edits", "auto", "plan"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// claude · codex · agy (Antigravity)
    #[serde(default = "claude")]
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Claude Code: 권한 모드·묻지 않고 쓸 도구·막을 도구
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<String>,
    /// Codex: 샌드박스·승인
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

fn claude() -> String {
    "claude".into()
}

pub struct Presets {
    file: PathBuf,
}

impl Presets {
    pub fn new(data_dir: &Path) -> Self {
        Self { file: data_dir.join("presets.json") }
    }

    pub fn list(&self) -> Vec<Preset> {
        std::fs::read_to_string(&self.file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// 검사해 저장한다 (id 가 없거나 모르는 id 면 새로) → id
    pub fn save(&self, mut p: Preset) -> Result<String, String> {
        tidy(&mut p)?;
        let mut all = self.list();
        if all.iter().any(|x| x.name == p.name && x.id != p.id) {
            return Err(format!("\"{}\" 이름의 프리셋이 이미 있어요", p.name));
        }
        match all.iter_mut().find(|x| !p.id.is_empty() && x.id == p.id) {
            Some(x) => *x = p.clone(),
            None => {
                p.id = new_id(&all);
                all.push(p.clone());
            }
        }
        self.write(&all)?;
        Ok(p.id)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut all = self.list();
        let n = all.len();
        all.retain(|x| x.id != id);
        if all.len() == n {
            return Err("그런 프리셋이 없어요".into());
        }
        self.write(&all)
    }

    fn write(&self, all: &[Preset]) -> Result<(), String> {
        let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.file)).map_err(|e| format!("프리셋을 적지 못했어요: {e}"))
    }
}

fn new_id(all: &[Preset]) -> String {
    (1..).map(|n| format!("p{n}")).find(|id| !all.iter().any(|x| &x.id == id)).unwrap_or_default()
}

fn clean(v: &mut Option<String>) {
    *v = v.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
}

/// 빈 값은 없앤 뒤 고를 수 있는 값인지 본다. 에이전트에 맞지 않는 칸은 비운다
fn tidy(p: &mut Preset) -> Result<(), String> {
    p.name = p.name.trim().to_string();
    if p.agent.trim().is_empty() {
        p.agent = "claude".into();
    }
    if p.name.is_empty() {
        return Err("이름을 적어 주세요".into());
    }
    if p.name.chars().count() > 60 {
        return Err("이름은 60자까지예요".into());
    }
    for v in [&mut p.model, &mut p.effort, &mut p.mode, &mut p.sandbox, &mut p.approval] {
        clean(v);
    }
    for list in [&mut p.tools, &mut p.deny] {
        *list = list.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    if let Some(m) = &p.model
        && (m.len() > 80 || !m.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c)))
    {
        return Err(format!("모델 이름 \"{m}\" 은 쓸 수 없어요"));
    }
    perm_args(&p.agent, p.mode.as_deref(), &p.tools, &p.deny, p.sandbox.as_deref(), p.approval.as_deref())?;
    match p.agent.as_str() {
        "claude" => {
            if let Some(e) = &p.effort
                && !crate::job::EFFORTS.contains(&e.as_str())
            {
                return Err(format!("effort 는 {} 중 하나예요", crate::job::EFFORTS.join(", ")));
            }
            p.sandbox = None;
            p.approval = None;
        }
        "codex" => {
            p.mode = None;
            p.tools.clear();
            p.deny.clear();
        }
        "agy" => {
            p.effort = None;
            p.tools.clear();
            p.deny.clear();
            p.sandbox = None;
            p.approval = None;
        }
        a => return Err(format!("에이전트 \"{a}\" 은 몰라요 (claude, codex, agy)")),
    }
    Ok(())
}

/// 권한 값 → 그 에이전트의 인자. Claude Code: --permission-mode, --allowedTools=…, --disallowedTools=…
/// (여러 값을 받는 옵션이라 = 로 한 덩이로 넘겨 뒤의 첫 마디를 삼키지 않게). Codex: -s, -a. Antigravity: --mode
pub fn perm_args(agent: &str, mode: Option<&str>, tools: &[String], deny: &[String], sandbox: Option<&str>, approval: Option<&str>) -> Result<Vec<String>, String> {
    let some = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let tool_ok = |t: &str| !t.is_empty() && t.len() <= 200 && !t.contains(['\n', '\r', ',']) && !t.starts_with('-');
    let mut out = Vec::new();
    match agent {
        "agy" => {
            if let Some(m) = some(mode) {
                if !AGY_MODES.contains(&m.as_str()) {
                    return Err(format!("Antigravity 권한 모드는 {} 중 하나예요", AGY_MODES.join(", ")));
                }
                out.extend(["--mode".to_string(), m]);
            }
        }
        "codex" => {
            if let Some(s) = some(sandbox) {
                if !SANDBOXES.contains(&s.as_str()) {
                    return Err(format!("샌드박스는 {} 중 하나예요", SANDBOXES.join(", ")));
                }
                out.extend(["-s".to_string(), s]);
            }
            if let Some(a) = some(approval) {
                if !APPROVALS.contains(&a.as_str()) {
                    return Err(format!("승인은 {} 중 하나예요", APPROVALS.join(", ")));
                }
                out.extend(["-a".to_string(), a]);
            }
        }
        _ => {
            if let Some(m) = some(mode) {
                if !MODES.contains(&m.as_str()) {
                    return Err(format!("권한 모드는 {} 중 하나예요", MODES.join(", ")));
                }
                out.extend(["--permission-mode".to_string(), m]);
            }
            for (flag, list) in [("--allowedTools", tools), ("--disallowedTools", deny)] {
                let list: Vec<&str> = list.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
                if let Some(bad) = list.iter().find(|t| !tool_ok(t)) {
                    return Err(format!("도구 \"{bad}\" 은 쓸 수 없어요 (쉼표·줄바꿈 없이 하나씩)"));
                }
                if !list.is_empty() {
                    out.push(format!("{flag}={}", list.join(",")));
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_checks_and_deletes() {
        let dir = std::env::temp_dir().join(format!("fleet-preset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ps = Presets::new(&dir);
        let id = ps
            .save(Preset { name: " 검토용 ".into(), agent: "claude".into(), model: Some("opus".into()), effort: Some("high".into()), mode: Some("plan".into()), tools: vec!["Read".into(), " ".into()], sandbox: Some("read-only".into()), ..Preset::default() })
            .unwrap();
        let got = &ps.list()[0];
        assert_eq!((got.id.as_str(), got.name.as_str(), got.tools.len(), got.sandbox.as_deref()), (id.as_str(), "검토용", 1, None));
        // 같은 이름은 안 되고, 고칠 때는 같은 id
        assert!(ps.save(Preset { name: "검토용".into(), ..Preset::default() }).is_err());
        let id2 = ps.save(Preset { id: id.clone(), name: "검토용".into(), agent: "codex".into(), sandbox: Some("workspace-write".into()), mode: Some("plan".into()), ..Preset::default() }).unwrap();
        assert_eq!(id2, id);
        assert_eq!(ps.list()[0].mode, None);
        assert!(ps.save(Preset { name: "x".into(), effort: Some("turbo".into()), ..Preset { agent: "claude".into(), ..Preset::default() } }).is_err());
        assert!(ps.save(Preset { name: "y".into(), agent: "gemini".into(), ..Preset::default() }).is_err());
        ps.delete(&id).unwrap();
        assert!(ps.list().is_empty());
        assert!(ps.delete(&id).is_err());
    }

    #[test]
    fn builds_permission_args() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            perm_args("claude", Some("auto"), &t(&["Read", "Bash(git log:*)"]), &t(&["Bash(git push:*)"]), None, None).unwrap(),
            ["--permission-mode", "auto", "--allowedTools=Read,Bash(git log:*)", "--disallowedTools=Bash(git push:*)"]
        );
        assert_eq!(perm_args("codex", Some("auto"), &t(&["Read"]), &[], Some("read-only"), Some("never")).unwrap(), ["-s", "read-only", "-a", "never"]);
        assert!(perm_args("claude", Some("yolo"), &[], &[], None, None).is_err());
        assert!(perm_args("claude", None, &t(&["--dangerous"]), &[], None, None).is_err());
        assert!(perm_args("codex", None, &[], &[], Some("all"), None).is_err());
        assert!(perm_args("claude", None, &[], &[], None, None).unwrap().is_empty());
    }
}
