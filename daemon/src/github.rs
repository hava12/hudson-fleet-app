//! GitHub 연결: 이 Mac 에 로그인한 gh(GitHub CLI)로, 프로젝트·세션 폴더의 저장소마다 열린 PR·이슈를 읽는다.
//! 읽기만 한다 (PR 만들기처럼 GitHub 에 무언가를 올리는 일은 하지 않는다). 이슈는 작업으로 가져올 수 있다(앱 안의 기록만).
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    process::Command,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

/// 저장소를 찾을 폴더 하나: 폴더 · 그 폴더의 프로젝트(있으면)
/// 저장소 → (그 저장소의 폴더들, 프로젝트)
type RepoMap = BTreeMap<String, (Vec<String>, Option<(i64, String)>)>;

pub struct Source {
    pub folder: String,
    pub project: Option<(i64, String)>,
}

fn cache() -> &'static Mutex<Option<(Instant, Value)>> {
    static C: OnceLock<Mutex<Option<(Instant, Value)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

fn run(bin: &str, args: &[&str], dir: Option<&str>, secs: u64) -> Result<String, String> {
    let path = super::which(bin).ok_or_else(|| format!("{bin} 를 찾지 못했어요"))?;
    let mut c = Command::new(path);
    c.args(args);
    if let Some(d) = dir {
        c.current_dir(d);
    }
    // 묻는 창을 띄우지 않게
    c.env("GH_PROMPT_DISABLED", "1").env("GIT_TERMINAL_PROMPT", "0");
    match fleet_core::output_within(&mut c, Duration::from_secs(secs)) {
        Ok(Some(o)) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(Some(o)) => Err(String::from_utf8_lossy(&o.stderr).trim().chars().take(300).collect()),
        Ok(None) => Err(format!("{bin} 가 {secs}초 안에 답하지 않았어요")),
        Err(e) => Err(e.to_string()),
    }
}

/// git 원격 주소 → "owner/name" (github.com 만)
pub fn parse_remote(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("git@github.com:")
        .or_else(|| u.strip_prefix("ssh://git@github.com/"))
        .or_else(|| u.strip_prefix("https://github.com/"))
        .or_else(|| u.strip_prefix("http://github.com/"))
        .or_else(|| u.split_once("@github.com/").map(|(_, r)| r))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut it = rest.split('/');
    let (owner, name) = (it.next()?, it.next()?);
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(owner) && ok(name) && it.next().is_none()).then(|| format!("{owner}/{name}"))
}

/// PR 의 검사 결과를 한 낱말로: pass · fail · pending · (없으면 null)
pub fn checks_state(rollup: &Value) -> Option<&'static str> {
    let list = rollup.as_array()?;
    if list.is_empty() {
        return None;
    }
    let mut pending = false;
    for c in list {
        let concl = c["conclusion"].as_str().unwrap_or("").to_ascii_uppercase();
        let state = c["state"].as_str().unwrap_or("").to_ascii_uppercase();
        let status = c["status"].as_str().unwrap_or("").to_ascii_uppercase();
        if ["FAILURE", "CANCELLED", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"].contains(&concl.as_str()) || ["FAILURE", "ERROR"].contains(&state.as_str()) {
            return Some("fail");
        }
        if (!status.is_empty() && status != "COMPLETED") || state == "PENDING" || state == "EXPECTED" {
            pending = true;
        }
    }
    Some(if pending { "pending" } else { "pass" })
}

fn repo_data(repo: &str) -> Value {
    let (prs, issues) = std::thread::scope(|s| {
        let p = s.spawn(|| run("gh", &["pr", "list", "-R", repo, "--state", "open", "--limit", "15", "--json", "number,title,author,headRefName,isDraft,reviewDecision,statusCheckRollup,updatedAt,url"], None, 30));
        let i = s.spawn(|| run("gh", &["issue", "list", "-R", repo, "--state", "open", "--limit", "15", "--json", "number,title,author,labels,assignees,updatedAt,url"], None, 30));
        (p.join().unwrap_or_else(|_| Err("멈춤".into())), i.join().unwrap_or_else(|_| Err("멈춤".into())))
    });
    let mut errors = Vec::new();
    let prs: Vec<Value> = match prs.and_then(|t| serde_json::from_str::<Vec<Value>>(&t).map_err(|e| e.to_string())) {
        Ok(l) => l
            .into_iter()
            .map(|p| {
                json!({
                    "number": p["number"], "title": p["title"], "author": p["author"]["login"], "branch": p["headRefName"],
                    "draft": p["isDraft"].as_bool().unwrap_or(false), "review": p["reviewDecision"].as_str().filter(|s| !s.is_empty()),
                    "checks": checks_state(&p["statusCheckRollup"]), "updated": p["updatedAt"], "url": p["url"],
                })
            })
            .collect(),
        Err(e) => {
            errors.push(format!("PR: {e}"));
            Vec::new()
        }
    };
    let issues: Vec<Value> = match issues.and_then(|t| serde_json::from_str::<Vec<Value>>(&t).map_err(|e| e.to_string())) {
        Ok(l) => l
            .into_iter()
            .map(|i| {
                let labels: Vec<Value> = i["labels"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str().map(|s| json!(s))).collect()).unwrap_or_default();
                let assignees: Vec<Value> = i["assignees"].as_array().map(|a| a.iter().filter_map(|x| x["login"].as_str().map(|s| json!(s))).collect()).unwrap_or_default();
                json!({ "number": i["number"], "title": i["title"], "author": i["author"]["login"], "labels": labels, "assignees": assignees, "updated": i["updatedAt"], "url": i["url"] })
            })
            .collect(),
        Err(e) => {
            errors.push(format!("이슈: {e}"));
            Vec::new()
        }
    };
    json!({ "prs": prs, "issues": issues, "errors": errors })
}

/// 저장소마다 열린 PR·이슈 (1분 30초 동안 기억, fresh 면 다시 읽는다)
pub fn overview(fresh: bool, sources: Vec<Source>) -> Value {
    if !fresh && let Some((at, v)) = cache().lock().unwrap_or_else(|e| e.into_inner()).as_ref() && at.elapsed() < Duration::from_secs(90) {
        return v.clone();
    }
    if super::which("gh").is_none() {
        return json!({ "gh": false, "note": "GitHub CLI(gh)가 없어요. 터미널에서 brew install gh 로 깔고 gh auth login 으로 로그인해 주세요.", "repos": [] });
    }
    let login = run("gh", &["api", "user", "--jq", ".login"], None, 20).map(|s| s.trim().to_string());
    let login = match login {
        Ok(l) if !l.is_empty() => l,
        Ok(_) | Err(_) => {
            return json!({ "gh": true, "login": null, "note": "gh 에 로그인되어 있지 않아요. 터미널에서 gh auth login 으로 로그인해 주세요.", "repos": [] });
        }
    };
    // 폴더 → 저장소 (같은 저장소의 폴더는 묶는다)
    let mut repos: RepoMap = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    for s in sources {
        if !seen.insert(s.folder.clone()) || !std::path::Path::new(&s.folder).is_dir() {
            continue;
        }
        let Ok(url) = run("git", &["remote", "get-url", "origin"], Some(&s.folder), 5) else { continue };
        let Some(repo) = parse_remote(&url) else { continue };
        let e = repos.entry(repo).or_insert_with(|| (Vec::new(), None));
        e.0.push(s.folder.clone());
        if e.1.is_none() {
            e.1 = s.project.clone();
        }
    }
    let list: Vec<_> = repos.into_iter().take(10).collect();
    let datas: Vec<Value> = std::thread::scope(|s| {
        let hs: Vec<_> = list.iter().map(|(r, _)| s.spawn(move || repo_data(r))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| json!({ "prs": [], "issues": [], "errors": ["멈춤"] }))).collect()
    });
    let out: Vec<Value> = list
        .into_iter()
        .zip(datas)
        .map(|((repo, (folders, project)), d)| {
            json!({
                "repo": repo, "url": format!("https://github.com/{repo}"), "folders": folders,
                "project": project.map(|(id, name)| json!({ "id": id, "name": name })),
                "prs": d["prs"], "issues": d["issues"], "errors": d["errors"],
            })
        })
        .collect();
    let v = json!({ "gh": true, "login": login, "repos": out, "at": fleet_core::now() });
    *cache().lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
    v
}

/// 가져온 이슈를 담는 작업 세션 (앱이 만든 일을 모아 두는 자리)
pub const ISSUE_SID: &str = "00000000-0000-4000-8000-00000000a1a1";

/// 이슈 → 작업 글: "[owner/name#12] 제목"
pub fn issue_text(repo: &str, number: i64, title: &str) -> String {
    format!("[{repo}#{number}] {}", title.trim())
}

/// 이슈 라벨 → 작업 분류
pub fn issue_tag(labels: &[String]) -> &'static str {
    let has = |w: &[&str]| labels.iter().any(|l| w.iter().any(|x| l.to_lowercase().contains(x)));
    if has(&["bug", "버그", "fix"]) {
        "디버그"
    } else if has(&["design", "ui", "디자인"]) {
        "디자인"
    } else if has(&["doc", "문서"]) {
        "문서"
    } else {
        "개발"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_remotes() {
        assert_eq!(parse_remote("git@github.com:hava12/hudson-fleet-app.git").as_deref(), Some("hava12/hudson-fleet-app"));
        assert_eq!(parse_remote("https://github.com/hava12/x.y\n").as_deref(), Some("hava12/x.y"));
        assert_eq!(parse_remote("https://token@github.com/o/r.git").as_deref(), Some("o/r"));
        assert_eq!(parse_remote("ssh://git@github.com/o/r").as_deref(), Some("o/r"));
        assert_eq!(parse_remote("https://gitlab.com/o/r.git"), None);
        assert_eq!(parse_remote("https://github.com/o/r/extra"), None);
        assert_eq!(parse_remote("https://github.com/o/r;rm -rf"), None);
    }

    #[test]
    fn sums_up_checks() {
        assert_eq!(checks_state(&json!([])), None);
        assert_eq!(checks_state(&json!([{ "status": "COMPLETED", "conclusion": "SUCCESS" }])), Some("pass"));
        assert_eq!(checks_state(&json!([{ "status": "IN_PROGRESS" }, { "status": "COMPLETED", "conclusion": "SUCCESS" }])), Some("pending"));
        assert_eq!(checks_state(&json!([{ "status": "COMPLETED", "conclusion": "FAILURE" }, { "status": "IN_PROGRESS" }])), Some("fail"));
        assert_eq!(checks_state(&json!([{ "state": "PENDING" }])), Some("pending"));
    }

    #[test]
    fn issue_to_task_words() {
        assert_eq!(issue_text("o/r", 12, " 로그인 오류 "), "[o/r#12] 로그인 오류");
        assert_eq!(issue_tag(&["bug".into()]), "디버그");
        assert_eq!(issue_tag(&["enhancement".into()]), "개발");
    }
}
