//! 확장 관리: Claude Code · Codex · Antigravity 마다 사람이 들인 플러그인 · 스킬 · MCP 서버를 모은다.
//! 처음부터 들어 있는 것(Claude Code 의 @builtin 플러그인, Codex 의 .system 스킬, Antigravity 의 builtin/)은 뺀다.
//!
//! 각 에이전트의 관리 명령을 그대로 쓴다: `claude plugin list --json` · `claude mcp list` · `codex plugin list --json` ·
//! `codex mcp list --json`, 스킬은 그 에이전트의 스킬 폴더에서 SKILL.md 를 찾아 이름·설명을 읽는다.
//! 켜기·끄기·지우기는 같은 명령(`claude plugin enable|disable|uninstall`, `codex plugin remove`)으로, 목록에 있던 것만 한다.
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

/// 마지막으로 모은 목록과 그때 본 스킬 파일들 (보기·Finder 는 이 안의 것만)
struct Cache {
    at: Option<Instant>,
    data: Value,
    paths: HashSet<PathBuf>,
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { at: None, data: Value::Null, paths: HashSet::new() }))
}

fn lock() -> std::sync::MutexGuard<'static, Cache> {
    cache().lock().unwrap_or_else(|e| e.into_inner())
}

fn home() -> PathBuf {
    fleet_core::job::home()
}

/// 명령을 돌려 표준 출력을 준다 (Claude Code 세션 안에서 돌아도 바깥 사용자 설정을 다루게 세션 변수를 뺀다)
fn run(cmd: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let bin = super::which(cmd).ok_or_else(|| format!("{cmd} 를 찾지 못했어요"))?;
    let mut c = Command::new(bin);
    c.args(args).current_dir(home());
    for v in fleet_core::runner::SESSION_VARS {
        c.env_remove(v);
    }
    match fleet_core::output_within(&mut c, Duration::from_secs(secs)) {
        Ok(Some(o)) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(Some(o)) => {
            let e = String::from_utf8_lossy(&o.stderr);
            let e = if e.trim().is_empty() { String::from_utf8_lossy(&o.stdout).into_owned() } else { e.into_owned() };
            Err(e.trim().chars().take(300).collect())
        }
        Ok(None) => Err(format!("{cmd} 가 {secs}초 안에 답하지 않았어요")),
        Err(e) => Err(e.to_string()),
    }
}

/// SKILL.md 의 앞머리(--- … ---)에서 name·description (description 이 여러 줄이면 이어 붙인다)
pub fn skill_meta(text: &str) -> (String, String) {
    let mut name = String::new();
    let mut desc = String::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (name, desc);
    }
    let mut in_desc = false;
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        let unq = |v: &str| v.trim().trim_matches('"').trim_matches('\'').to_string();
        if let Some(v) = l.strip_prefix("name:") {
            name = unq(v);
            in_desc = false;
        } else if let Some(v) = l.strip_prefix("description:") {
            let v = v.trim();
            desc = if v == ">" || v == "|" || v == ">-" || v == "|-" { String::new() } else { unq(v) };
            in_desc = true;
        } else if in_desc && (l.starts_with(' ') || l.starts_with('\t')) {
            if !desc.is_empty() {
                desc.push(' ');
            }
            desc.push_str(l.trim());
        } else if !l.starts_with(' ') {
            in_desc = false;
        }
    }
    if desc.chars().count() > 300 {
        desc = desc.chars().take(297).collect::<String>() + "…";
    }
    (name, desc)
}

/// 폴더 아래(점으로 시작하는 폴더는 건너뜀) SKILL.md 를 찾아 스킬 목록으로
fn skills_in(dir: &Path, source: &str, out: &mut Vec<Value>, paths: &mut HashSet<PathBuf>) {
    fn walk(d: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        if depth > 4 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                let skill = p.join("SKILL.md");
                if skill.is_file() {
                    found.push(skill);
                } else {
                    walk(&p, depth + 1, found);
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, 0, &mut found);
    for f in found {
        one_skill(&f, source, out, paths);
    }
}

/// SKILL.md 하나를 목록 한 줄로
fn one_skill(f: &Path, source: &str, out: &mut Vec<Value>, paths: &mut HashSet<PathBuf>) {
    let text = std::fs::read_to_string(f).unwrap_or_default();
    let (mut name, desc) = skill_meta(&text);
    if name.is_empty() {
        name = f.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    }
    let folder = f.parent().map(Path::to_path_buf).unwrap_or_default();
    paths.insert(f.to_path_buf());
    paths.insert(folder.clone());
    out.push(json!({ "name": name, "desc": desc, "source": source, "path": f.to_string_lossy(), "folder": folder.to_string_lossy() }));
}

/// claude.ai 계정에서 받은 스킬 (synced/<계정>/): Anthropic 이 기본으로 주는 것(manifest 의 source 가 anthropic…)은 빼고,
/// 플러그인에 딸린 것(source plugin)은 플러그인 쪽에서 보이므로 뺀다
fn synced_skills(dir: &Path, out: &mut Vec<Value>, paths: &mut HashSet<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for acct in rd.flatten() {
        let a = acct.path();
        if !a.is_dir() || acct.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let manifest: Value = std::fs::read_to_string(a.join("manifest.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let builtin: HashSet<String> = manifest["skills"]
            .as_array()
            .map(|l| l.iter().filter(|x| x["source"].as_str().is_some_and(|s| s.starts_with("anthropic") || s == "plugin")).filter_map(|x| x["name"].as_str().map(String::from)).collect())
            .unwrap_or_default();
        let mut found = Vec::new();
        skills_in(&a, "claude.ai 계정", &mut found, paths);
        for s in found {
            let folder = s["folder"].as_str().and_then(|f| Path::new(f).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !builtin.contains(s["name"].as_str().unwrap_or("")) && !builtin.contains(&folder) {
                out.push(s);
            }
        }
    }
}

fn claude(paths: &mut HashSet<PathBuf>) -> Value {
    if super::which("claude").is_none() {
        return json!({ "ok": false, "note": "Claude Code 가 깔려 있지 않아요" });
    }
    let (plugins, mcp) = std::thread::scope(|s| {
        let p = s.spawn(|| run("claude", &["plugin", "list", "--json"], 30));
        let m = s.spawn(|| run("claude", &["mcp", "list"], 45));
        (p.join().unwrap_or_else(|_| Err("멈춤".into())), m.join().unwrap_or_else(|_| Err("멈춤".into())))
    });
    let mut errors = Vec::new();
    let mut list = Vec::new();
    match plugins.and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())) {
        Ok(Value::Array(items)) => {
            for x in items {
                let id = x["id"].as_str().unwrap_or("").to_string();
                if id.is_empty() || id.ends_with("@builtin") {
                    continue;
                }
                let (name, source) = id.split_once('@').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((id.clone(), String::new()));
                list.push(json!({
                    "id": id, "name": x["displayName"].as_str().unwrap_or(&name), "source": source,
                    "version": x["version"].as_str().filter(|v| *v != "unknown"), "enabled": x["enabled"].as_bool().unwrap_or(true),
                    "path": x["installPath"].as_str(), "scope": x["scope"].as_str(), "summary": x["summary"].as_str(),
                }));
            }
        }
        Ok(_) => errors.push("플러그인 목록 모양이 달라요".to_string()),
        Err(e) => errors.push(format!("플러그인: {e}")),
    }
    let mut skills = Vec::new();
    let user = home().join(".claude/skills");
    // 내 스킬(바로 아래)과 claude.ai 계정에서 받은 스킬(synced/), 지운 것(.trash)은 빼고
    if let Ok(rd) = std::fs::read_dir(&user) {
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let n = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            if n.starts_with('.') || !p.is_dir() {
                continue;
            }
            if n == "synced" {
                synced_skills(&p, &mut skills, paths);
            } else if p.join("SKILL.md").is_file() {
                one_skill(&p.join("SKILL.md"), "내 스킬", &mut skills, paths);
            }
        }
    }
    for p in &list {
        if let Some(dir) = p["path"].as_str() {
            skills_in(&Path::new(dir).join("skills"), &format!("플러그인 {}", p["name"].as_str().unwrap_or("")), &mut skills, paths);
        }
    }
    let mut servers = Vec::new();
    match mcp {
        Ok(text) => {
            for l in text.lines() {
                let Some((name, rest)) = l.split_once(": ") else { continue };
                let Some((target, status)) = rest.rsplit_once(" - ") else { continue };
                let ok = status.contains('✔') || status.to_lowercase().contains("connected");
                servers.push(json!({ "name": name.trim(), "target": target.trim(), "status": status.trim().trim_start_matches(['✔', '✗', '✘', '!', ' ']), "ok": ok }));
            }
        }
        Err(e) => errors.push(format!("MCP: {e}")),
    }
    json!({ "ok": true, "plugins": list, "skills": skills, "mcp": servers, "errors": errors })
}

fn codex(paths: &mut HashSet<PathBuf>) -> Value {
    if super::which("codex").is_none() {
        return json!({ "ok": false, "note": "Codex 가 깔려 있지 않아요" });
    }
    let (plugins, mcp) = std::thread::scope(|s| {
        let p = s.spawn(|| run("codex", &["plugin", "list", "--json"], 30));
        let m = s.spawn(|| run("codex", &["mcp", "list", "--json"], 20));
        (p.join().unwrap_or_else(|_| Err("멈춤".into())), m.join().unwrap_or_else(|_| Err("멈춤".into())))
    });
    let mut errors = Vec::new();
    let mut list = Vec::new();
    match plugins.and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())) {
        Ok(v) => {
            for x in v["installed"].as_array().cloned().unwrap_or_default() {
                let id = x["pluginId"].as_str().or_else(|| x["id"].as_str()).or_else(|| x["name"].as_str()).unwrap_or("").to_string();
                // 처음부터 깔려 오는 것(INSTALLED_BY_DEFAULT)은 뺀다
                if id.is_empty() || x["installPolicy"].as_str() == Some("INSTALLED_BY_DEFAULT") {
                    continue;
                }
                let (name, source) = id.split_once('@').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((id.clone(), String::new()));
                let source = x["marketplaceName"].as_str().map(String::from).unwrap_or(source);
                list.push(json!({ "id": id, "name": x["displayName"].as_str().or_else(|| x["display_name"].as_str()).or_else(|| x["name"].as_str()).unwrap_or(&name), "source": source, "version": x["version"].as_str(), "enabled": x["enabled"].as_bool().unwrap_or(true) }));
            }
        }
        Err(e) => errors.push(format!("플러그인: {e}")),
    }
    let mut skills = Vec::new();
    skills_in(&home().join(".codex/skills"), "내 스킬", &mut skills, paths);
    let mut servers = Vec::new();
    match mcp.and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())) {
        Ok(Value::Array(items)) => {
            for x in items {
                let target = x["transport"]["url"].as_str().map(String::from).or_else(|| x["transport"]["command"].as_str().map(String::from)).or_else(|| x["command"].as_str().map(String::from)).unwrap_or_default();
                servers.push(json!({ "name": x["name"].as_str().unwrap_or(""), "target": target, "status": if x["enabled"].as_bool() == Some(false) { "꺼짐" } else { "켜짐" }, "ok": x["enabled"].as_bool() != Some(false) }));
            }
        }
        Ok(_) => {}
        Err(e) => errors.push(format!("MCP: {e}")),
    }
    json!({ "ok": true, "plugins": list, "skills": skills, "mcp": servers, "errors": errors })
}

fn agy(paths: &mut HashSet<PathBuf>) -> Value {
    let installed = super::which("agy").is_some();
    let base = home().join(".gemini/antigravity-cli");
    if !installed && !base.exists() {
        return json!({ "ok": false, "note": "Antigravity 가 깔려 있지 않아요" });
    }
    let mut skills = Vec::new();
    // builtin/ 아래는 처음부터 들어 있는 것이라 뺀다
    skills_in(&base.join("skills"), "내 스킬", &mut skills, paths);
    let mut plugins = Vec::new();
    if let Ok(rd) = std::fs::read_dir(base.join("plugins")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.starts_with('.') && e.path().is_dir() {
                plugins.push(json!({ "id": n, "name": n, "source": "", "enabled": true }));
            }
        }
    }
    let mut servers = Vec::new();
    let cfg = home().join(".gemini/config/mcp_config.json");
    if let Ok(v) = std::fs::read_to_string(&cfg).map(|t| serde_json::from_str::<Value>(&t).unwrap_or(Value::Null))
        && let Some(m) = v["mcpServers"].as_object()
    {
        for (name, x) in m {
            let target = x["url"].as_str().or_else(|| x["serverUrl"].as_str()).or_else(|| x["command"].as_str()).unwrap_or("");
            let off = x["disabled"].as_bool() == Some(true);
            servers.push(json!({ "name": name, "target": target, "status": if off { "꺼짐" } else { "켜짐" }, "ok": !off }));
        }
    }
    json!({ "ok": true, "plugins": plugins, "skills": skills, "mcp": servers, "errors": [] })
}

/// 세 에이전트의 확장 목록 (1분 동안 기억, fresh 면 다시 모은다)
pub fn list(fresh: bool) -> Value {
    {
        let c = lock();
        if !fresh && c.at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return c.data.clone();
        }
    }
    let (a, b, c) = std::thread::scope(|s| {
        let a = s.spawn(|| {
            let mut p = HashSet::new();
            (claude(&mut p), p)
        });
        let b = s.spawn(|| {
            let mut p = HashSet::new();
            (codex(&mut p), p)
        });
        let c = s.spawn(|| {
            let mut p = HashSet::new();
            (agy(&mut p), p)
        });
        (a.join(), b.join(), c.join())
    });
    let mut paths = HashSet::new();
    let mut part = |r: std::thread::Result<(Value, HashSet<PathBuf>)>| match r {
        Ok((v, p)) => {
            paths.extend(p);
            v
        }
        Err(_) => json!({ "ok": false, "note": "목록을 모으다 멈췄어요" }),
    };
    let data = json!({ "claude": part(a), "codex": part(b), "agy": part(c), "at": fleet_core::now() });
    let mut c = lock();
    c.at = Some(Instant::now());
    c.data = data.clone();
    c.paths = paths;
    data
}

/// 스킬 파일 내용 (목록에 있던 SKILL.md 만, 200 KB 까지)
pub fn skill_text(path: &str) -> Result<String, String> {
    let p = PathBuf::from(path);
    if !lock().paths.contains(&p) || p.file_name().and_then(|n| n.to_str()) != Some("SKILL.md") {
        return Err("목록에 있는 스킬만 볼 수 있어요".into());
    }
    let t = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
    Ok(if t.len() > 200_000 { t.chars().take(200_000).collect() } else { t })
}

/// 켜기 · 끄기 · 지우기 · Finder 에서 보기 `{agent, op, id?, path?}`
pub fn act(b: &Value) -> Result<Value, String> {
    let agent = b["agent"].as_str().unwrap_or("");
    let op = b["op"].as_str().unwrap_or("");
    if op == "reveal" {
        let p = PathBuf::from(b["path"].as_str().unwrap_or(""));
        if !lock().paths.contains(&p) {
            return Err("목록에 있는 것만 열 수 있어요".into());
        }
        Command::new("/usr/bin/open").arg("-R").arg(&p).spawn().map_err(|e| e.to_string())?;
        return Ok(json!({ "ok": true }));
    }
    let id = b["id"].as_str().unwrap_or("").to_string();
    // 목록에 있던 플러그인만 (아무 글자나 명령에 넘기지 않게)
    let known = {
        let c = lock();
        c.data[agent]["plugins"].as_array().is_some_and(|l| l.iter().any(|x| x["id"].as_str() == Some(id.as_str())))
    };
    if id.is_empty() || !known {
        return Err("목록에 있는 플러그인만 다룰 수 있어요. 새로 읽은 뒤 다시 해 주세요".into());
    }
    let out = match (agent, op) {
        ("claude", "enable" | "disable" | "uninstall") => run("claude", &["plugin", op, &id], 60)?,
        ("codex", "remove") => run("codex", &["plugin", "remove", &id], 60)?,
        _ => return Err("할 수 없는 동작이에요".into()),
    };
    lock().at = None;
    Ok(json!({ "ok": true, "out": out.trim().chars().take(400).collect::<String>() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_skill_front_matter() {
        let t = "---\nname: docx\ndescription: \"Word 문서를 만들어요\"\nmetadata:\n  x: 1\n---\n# 본문";
        assert_eq!(skill_meta(t), ("docx".into(), "Word 문서를 만들어요".into()));
        let t = "---\nname: long\ndescription: >\n  첫 줄\n  둘째 줄\nother: y\n---\n";
        assert_eq!(skill_meta(t), ("long".into(), "첫 줄 둘째 줄".into()));
        assert_eq!(skill_meta("# 앞머리 없음"), (String::new(), String::new()));
    }

    #[test]
    fn finds_skills_but_not_hidden_ones() {
        let d = std::env::temp_dir().join(format!("hf-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("mine/one")).unwrap();
        std::fs::write(d.join("mine/one/SKILL.md"), "---\nname: one\ndescription: 하나\n---\n").unwrap();
        std::fs::create_dir_all(d.join(".system/builtin")).unwrap();
        std::fs::write(d.join(".system/builtin/SKILL.md"), "---\nname: builtin\n---\n").unwrap();
        let mut out = Vec::new();
        let mut paths = HashSet::new();
        skills_in(&d, "내 스킬", &mut out, &mut paths);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["name"], "one");
        assert!(paths.contains(&d.join("mine/one/SKILL.md")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
