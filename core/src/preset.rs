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
    /// 맨 위면 구성 이름, 도우미 줄이면 역할 이름 (도우미 연결에 담을 때는 비워도 연결의 역할 이름이 들어간다)
    #[serde(default)]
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
    /// 예전 하위 프리셋 id 목록 (읽을 때만 — 목록을 읽을 때 아래 helpers 로 옮기고 비운다)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<String>,
    /// 도우미로 불릴 때 띄우는 방식: "" · "session" (보이는 앱 터미널 세션) · "background" (화면 없이 돌리고 답만).
    /// 아래 세 칸(run·workspace·once)은 이 줄이 누군가의 도우미일 때의 관계 설정이다 (맨 위 프리셋에서는 쓰지 않음)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run: String,
    /// 도우미로 불릴 때 저장소 복사본(작업 공간)에서 (보이는 세션일 때)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace: bool,
    /// 부탁마다 새로: 부탁 하나를 마치면 바로 닫는다. 끄면(대화 이어 가기) 부탁한 세션이 끝날 때까지 남아 맥락을 이어 쓴다.
    /// 뒤에서(background)는 늘 부탁마다 새로 돈다. 부탁할 때 helper_ask 의 fresh 로도 새로 시작할 수 있다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// 도우미 줄: 부탁 하나를 길어야 이만큼(분) 기다린다. 없으면 30분 (그림 여러 장처럼 오래 걸리는 도우미면 늘린다).
    /// 이 줄로 붙는 도우미 연결이 그 값을 쓴다 (연결에 따로 적으면 그것이 먼저)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_min: Option<u32>,
    /// 도우미 트리: 이 구성으로 띄운 세션에 붙는 도우미들. 줄마다 일하는 방식과 관계(run·workspace·once)를 직접 담고,
    /// name 은 그 도우미의 역할 이름이다. 그 아래로도 이어져 4단계까지 (처음 띄운 세션이 1단계)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<Preset>,
}

impl Preset {
    /// 하위로 불릴 때 화면 없이 도나
    pub fn background(&self) -> bool {
        self.run == "background"
    }
}

/// 예전 하위 프리셋(id) 목록이 돌고 돌거나 4단계를 넘으면 오류 (모든 프리셋을 본다). 옮긴 뒤에는 트리가 사본이라 쓰지 않는다
#[allow(dead_code)]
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
        let all: Vec<Preset> = std::fs::read_to_string(&self.file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if all.iter().any(has_subs) {
            // 예전 모양: 하위 프리셋을 id 로 가리키던 것을 그 프리셋의 사본(트리)으로 옮긴다 (한 번만)
            let moved: Vec<Preset> = all.iter().map(|p| expand(&all, p, 1, &mut vec![p.id.clone()])).collect();
            let _ = self.write(&moved);
            return moved;
        }
        all
    }

    /// 검사해 저장한다 (id 가 없거나 모르는 id 면 새로) → id.
    /// 예전 화면처럼 subs(다른 프리셋 id)로 보내면 그 프리셋들의 사본을 도우미 트리로 넣는다
    pub fn save(&self, mut p: Preset) -> Result<String, String> {
        let mut all = self.list();
        if has_subs(&p) {
            if let Some(bad) = p.subs.iter().map(|s| s.trim()).find(|s| !s.is_empty() && (*s == p.id || !all.iter().any(|x| x.id == *s))) {
                return Err(if bad == p.id { "자기 자신을 하위 프리셋으로 넣을 수는 없어요".to_string() } else { format!("하위 프리셋 \"{bad}\" 이 없어요") });
            }
            let mut path = vec![p.id.clone()];
            p = expand(&all, &p, 1, &mut path);
        }
        tidy(&mut p)?;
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
        // 다른 구성 안의 도우미는 사본이라 그대로 남는다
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

fn has_subs(p: &Preset) -> bool {
    p.subs.iter().any(|s| !s.trim().is_empty())
}

/// 예전 하위 프리셋(id) → 그 프리셋의 사본을 도우미로 (자기를 다시 부르는 고리와 4단계 넘는 것은 뺀다). level: 이 줄의 단계 (맨 위 1)
fn expand(all: &[Preset], p: &Preset, level: usize, path: &mut Vec<String>) -> Preset {
    let mut out = p.clone();
    out.subs.clear();
    if level >= MAX_LEVELS {
        return out;
    }
    for id in p.subs.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if path.iter().any(|x| x == id) || out.helpers.iter().any(|h| h.name == all.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default()) {
            continue;
        }
        let Some(c) = all.iter().find(|x| x.id == id) else { continue };
        path.push(id.to_string());
        let mut node = expand(all, c, level + 1, path);
        path.pop();
        node.id.clear();
        out.helpers.push(node);
    }
    out
}

/// 맨 위 프리셋을 다듬는다 (도우미 트리까지)
fn tidy(p: &mut Preset) -> Result<(), String> {
    tidy_node(p, 1)
}

/// 도우미 연결에 담을 한 줄(그 아래 트리까지)을 검사해 다듬는다 (이름이 비면 "도우미" — 연결 쪽에서 역할 이름으로 바꿈)
pub fn checked_node(mut p: Preset) -> Result<Preset, String> {
    if p.name.trim().is_empty() {
        p.name = "도우미".into();
    }
    tidy_node(&mut p, 2)?;
    Ok(p)
}

/// 빈 값은 없앤 뒤 고를 수 있는 값인지 본다. 에이전트에 맞지 않는 칸은 비운다. level 1 은 맨 위(구성 이름), 그 아래는 도우미(역할 이름)
/// 도우미 부탁 하나를 기다리는 기본 시간과 가장 긴 시간 (분)
pub const DEFAULT_WAIT_MIN: u32 = 30;
pub const MAX_WAIT_MIN: u32 = 24 * 60;

fn tidy_node(p: &mut Preset, level: usize) -> Result<(), String> {
    p.name = p.name.trim().to_string();
    if p.agent.trim().is_empty() {
        p.agent = "claude".into();
    }
    if level > 1 {
        p.id.clear();
        if p.name.is_empty() {
            return Err("도우미의 역할 이름을 적어 주세요 (예: 코드 리뷰)".into());
        }
        if p.name.chars().count() > 40 {
            return Err(format!("도우미 역할 이름 \"{}\" 은 40자까지예요", p.name));
        }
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
    p.subs.clear();
    // 기다리는 시간: 맨 위 세션은 부탁받지 않으니 비우고, 30분(기본)이면 비운다. 많아야 하루
    p.wait_min = p.wait_min.filter(|m| level > 1 && *m > 0 && *m != DEFAULT_WAIT_MIN);
    if let Some(m) = p.wait_min
        && m > MAX_WAIT_MIN
    {
        return Err(format!("\"{}\" 도우미를 기다리는 시간은 {}시간까지예요", p.name, MAX_WAIT_MIN / 60));
    }
    if !p.helpers.is_empty() && level >= MAX_LEVELS {
        return Err(format!("도우미는 {MAX_LEVELS}단계까지예요 (\"{}\" 아래)", p.name));
    }
    let mut names: Vec<String> = Vec::new();
    for h in &mut p.helpers {
        tidy_node(h, level + 1)?;
        if names.contains(&h.name) {
            return Err(format!("\"{}\" 아래에 \"{}\" 역할이 둘 있어요. 역할 이름을 다르게 해 주세요", p.name, h.name));
        }
        names.push(h.name.clone());
    }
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
    fn tidies_helper_wait_time() {
        let mut p = Preset { name: "리드".into(), agent: "claude".into(), wait_min: Some(60), ..Preset::default() };
        p.helpers = vec![
            Preset { name: "그림".into(), agent: "codex".into(), wait_min: Some(120), ..Preset::default() },
            Preset { name: "리뷰".into(), agent: "claude".into(), wait_min: Some(DEFAULT_WAIT_MIN), ..Preset::default() },
        ];
        tidy_node(&mut p, 1).unwrap();
        assert_eq!(p.wait_min, None, "맨 위 세션은 부탁받지 않아 비움");
        assert_eq!(p.helpers[0].wait_min, Some(120));
        assert_eq!(p.helpers[1].wait_min, None, "30분은 기본이라 비움");
        p.helpers[0].wait_min = Some(MAX_WAIT_MIN + 1);
        assert!(tidy_node(&mut p, 1).unwrap_err().contains("시간까지"));
    }

    #[test]
    fn keeps_helper_trees_and_moves_old_sub_presets() {
        let dir = std::env::temp_dir().join(format!("fleet-preset-helpers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 예전 모양: 하위 프리셋을 id 로 가리킴 → 읽으면 사본 트리로 옮겨진다
        let old = r#"[
            {"id":"p1","name":"리드","agent":"claude","subs":["p2"]},
            {"id":"p2","name":"개발","agent":"claude","workspace":true,"subs":["p3"]},
            {"id":"p3","name":"테스트","agent":"codex","run":"background","once":true,"subs":["p1"]}
        ]"#;
        std::fs::write(dir.join("presets.json"), old).unwrap();
        let ps = Presets::new(&dir);
        let all = ps.list();
        let lead = all.iter().find(|p| p.id == "p1").unwrap();
        assert!(lead.subs.is_empty(), "옮긴 뒤 id 목록은 비운다");
        assert_eq!(lead.helpers[0].name, "개발");
        assert!(lead.helpers[0].workspace, "관계 설정도 함께");
        assert_eq!(lead.helpers[0].helpers[0].name, "테스트");
        assert!(lead.helpers[0].helpers[0].background() && lead.helpers[0].helpers[0].once);
        assert!(lead.helpers[0].helpers[0].helpers.is_empty(), "자기를 다시 부르는 고리는 뺀다");
        assert!(lead.helpers[0].id.is_empty(), "도우미 줄에는 id 가 없다");
        assert!(!std::fs::read_to_string(dir.join("presets.json")).unwrap().contains("\"subs\""), "옮긴 모양으로 다시 적는다");
        // 트리로 저장: 역할 이름은 같은 자리에서 겹치면 안 되고, 4단계까지
        let node = |name: &str, helpers: Vec<Preset>| Preset { name: name.into(), agent: "claude".into(), helpers, ..Preset::default() };
        let id = ps.save(node("팀", vec![node(" 리뷰 ", vec![]), node("그림", vec![node("색칠", vec![])])])).unwrap();
        let team = ps.list().into_iter().find(|p| p.id == id).unwrap();
        assert_eq!(team.helpers[0].name, "리뷰");
        assert!(ps.save(node("팀2", vec![node("리뷰", vec![]), node("리뷰", vec![])])).unwrap_err().contains("둘"));
        assert!(ps.save(node("팀3", vec![node("", vec![])])).unwrap_err().contains("역할 이름"));
        let deep = node("1", vec![node("2", vec![node("3", vec![node("4", vec![node("5", vec![])])])])]);
        assert!(ps.save(deep).unwrap_err().contains("4단계"));
        // 예전 화면처럼 subs 로 보내도 사본으로 들어간다
        let id2 = ps.save(Preset { name: "새 리드".into(), agent: "claude".into(), subs: vec!["p2".into()], ..Preset::default() }).unwrap();
        let x = ps.list().into_iter().find(|p| p.id == id2).unwrap();
        assert_eq!((x.subs.len(), x.helpers[0].name.as_str()), (0, "개발"));
        assert!(ps.save(Preset { name: "없음".into(), subs: vec!["p99".into()], ..Preset::default() }).unwrap_err().contains("없어요"));
        // 지워도 다른 구성 안의 사본은 남는다
        ps.delete("p2").unwrap();
        assert_eq!(ps.list().into_iter().find(|p| p.id == "p1").unwrap().helpers[0].name, "개발");
    }

    #[test]
    #[allow(dead_code)]
    fn old_sub_preset_check_still_finds_cycles() {
        let mk = |id: &str, subs: Vec<&str>| Preset { id: id.into(), name: id.into(), subs: subs.into_iter().map(String::from).collect(), ..Preset::default() };
        assert!(check_tree(&[mk("a", vec!["b"]), mk("b", vec!["a"])]).unwrap_err().contains("돌고"));
    }

    #[cfg(any())]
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
