//! 세션 프리셋: 에이전트·모델·effort·권한을 미리 정해 두고, 새 세션을 띄우거나 Job 을 만들 때 골라 쓴다.
//! 기록 폴더의 presets.json 에 적는다. 고를 때 값을 복사해 쓰므로, 프리셋을 고쳐도 이미 만든 세션·Job 은 그대로다.
//!
//! 하위 프리셋(계층): 프리셋에 하위 프리셋을 정해 두면, 그 프리셋으로 띄운 세션이 필요할 때 하위 프리셋으로 세션을 띄워 일을 맡긴다
//! (도우미 도구 helper_ask). 처음 띄운 세션이 1단계, 4단계까지. 하위로 불릴 때 띄우는 방식(보이는 세션 · 뒤에서)과
//! 작업 공간(저장소 복사본)에서 할지는 불리는 쪽 프리셋에 적는다.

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
/// 계층은 4단계까지 (처음 띄운 세션이 1단계)
pub const MAX_LEVELS: usize = 4;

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
    /// 맡는 일: 위 세션이 하위로 부를 때 보는 설명 (예: "코드를 고치고 테스트까지 돌림")
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub desc: String,
    /// 하위 프리셋 id: 이 프리셋으로 띄운 세션이 필요할 때 띄워 일을 맡길 수 있는 것
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<String>,
    /// 하위로 불릴 때 띄우는 방식: "" · "session" (보이는 앱 터미널 세션, 일 끝나고 쉬면 닫힘) · "background" (화면 없이 돌리고 답만)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run: String,
    /// 하위로 불릴 때 저장소 복사본(작업 공간)에서 (보이는 세션일 때)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace: bool,
    /// 일회성: 하위로 불려 부탁 하나를 마치면 바로 닫는다. 끄면(지속) 부탁한 세션이 끝날 때까지 남아 맥락을 이어 쓴다.
    /// 뒤에서(background)는 늘 부탁마다 새로 돈다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
}

impl Preset {
    /// 하위로 불릴 때 화면 없이 도나
    pub fn background(&self) -> bool {
        self.run == "background"
    }
}

/// 하위 프리셋이 돌고 돌거나 4단계를 넘으면 오류 (모든 프리셋을 본다)
pub fn check_tree(all: &[Preset]) -> Result<(), String> {
    let name = |id: &str| all.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| id.to_string());
    fn walk(all: &[Preset], id: &str, path: &mut Vec<String>) -> Result<usize, Vec<String>> {
        if let Some(at) = path.iter().position(|x| x == id) {
            let mut c = path[at..].to_vec();
            c.push(id.to_string());
            return Err(c);
        }
        let Some(p) = all.iter().find(|p| p.id == id) else { return Ok(0) };
        path.push(id.to_string());
        let mut deepest = 0;
        for s in &p.subs {
            deepest = deepest.max(walk(all, s, path)?);
        }
        path.pop();
        Ok(deepest + 1)
    }
    for p in all {
        match walk(all, &p.id, &mut Vec::new()) {
            Err(cycle) => return Err(format!("하위 프리셋이 돌고 돌아요: {}", cycle.iter().map(|x| name(x)).collect::<Vec<_>>().join(" → "))),
            Ok(d) if d > MAX_LEVELS => return Err(format!("하위 프리셋은 {MAX_LEVELS}단계까지예요 (\"{}\" 아래로 {d}단계)", p.name)),
            Ok(_) => {}
        }
    }
    Ok(())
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
        // 하위 프리셋: 있는 것만, 자기 자신은 빼고, 돌고 돌거나 4단계를 넘으면 안 됨
        if let Some(bad) = p.subs.iter().find(|s| *s == &p.id || !all.iter().any(|x| &x.id == *s)) {
            return Err(if bad == &p.id { "자기 자신을 하위 프리셋으로 넣을 수는 없어요".to_string() } else { format!("하위 프리셋 \"{bad}\" 이 없어요") });
        }
        check_tree(&all)?;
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
        // 다른 프리셋의 하위 목록에서도 뺀다
        for x in &mut all {
            x.subs.retain(|s| s != id);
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
    p.desc = p.desc.split_whitespace().collect::<Vec<_>>().join(" ");
    if p.desc.chars().count() > 200 {
        return Err("맡는 일은 200자까지예요".into());
    }
    let mut subs: Vec<String> = Vec::new();
    for x in p.subs.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        if !subs.contains(&x) {
            subs.push(x);
        }
    }
    p.subs = subs;
    p.run = match p.run.trim() {
        "" | "session" => String::new(),
        "background" => "background".into(),
        r => return Err(format!("띄우는 방식 \"{r}\" 은 몰라요 (session, background)")),
    };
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
    fn keeps_sub_presets_in_a_tree() {
        let dir = std::env::temp_dir().join(format!("fleet-preset-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ps = Presets::new(&dir);
        let mk = |name: &str, subs: Vec<String>| Preset { name: name.into(), agent: "claude".into(), subs, ..Preset::default() };
        let d = ps.save(Preset { desc: "  단순   작업 ".into(), run: "background".into(), ..mk("단순", vec![]) }).unwrap();
        let c = ps.save(mk("테스트", vec![d.clone(), d.clone(), " ".into()])).unwrap();
        let b = ps.save(Preset { workspace: true, ..mk("개발", vec![c.clone()]) }).unwrap();
        let a = ps.save(mk("리드", vec![b.clone()])).unwrap();
        let got = |id: &str| ps.list().into_iter().find(|p| p.id == id).unwrap();
        assert_eq!(got(&c).subs, vec![d.clone()], "겹친·빈 하위는 뺀다");
        assert_eq!((got(&d).desc.as_str(), got(&d).background(), got(&b).workspace), ("단순 작업", true, true));
        // 다섯 단계째는 안 됨
        assert!(ps.save(mk("총괄", vec![a.clone()])).unwrap_err().contains("4단계"));
        // 돌고 도는 것·자기 자신·없는 것은 안 됨
        assert!(ps.save(Preset { id: d.clone(), ..mk("단순", vec![a.clone()]) }).unwrap_err().contains("돌고"));
        assert!(ps.save(Preset { id: d.clone(), ..mk("단순", vec![d.clone()]) }).unwrap_err().contains("자기 자신"));
        assert!(ps.save(mk("없음", vec!["p99".into()])).unwrap_err().contains("없어요"));
        assert!(ps.save(Preset { run: "warp".into(), ..mk("방식", vec![]) }).is_err());
        assert_eq!(got(&d).subs, Vec::<String>::new(), "실패한 저장은 남지 않는다");
        // 지우면 다른 프리셋의 하위 목록에서도 빠진다
        ps.delete(&c).unwrap();
        assert!(got(&b).subs.is_empty());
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
