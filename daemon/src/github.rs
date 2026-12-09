//! GitHub 연결: 앱 안에서 GitHub 에 로그인하고(기기 코드 방식 — github.com 에서 8자리 코드를 넣는다),
//! 프로젝트·세션 폴더의 저장소마다 열린 PR·이슈를 GitHub API 로 읽는다. 앱 로그인이 없고 gh 가 로그인돼 있으면 gh 의 토큰을 빌린다.
//! 읽기만 한다 (PR 만들기처럼 GitHub 에 무언가를 올리지 않는다). 이슈는 작업으로 가져올 수 있다(앱 안의 기록만).
//! 토큰은 macOS 키체인에만 둔다. security·curl 에는 표준 입력으로 넘겨 명령줄(ps)에 드러나지 않게 한다.
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    process::Command,
    sync::{Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

/// GitHub 에 등록한 OAuth 앱 "hudson-fleet" 의 Client ID (비밀값이 아니다). 비어 있으면 앱으로 로그인하지 못한다.
const CLIENT_ID: &str = "";
/// 열린 PR·이슈 읽기 (비공개 저장소 포함)
const SCOPE: &str = "repo";
/// 키체인 항목 이름
const KC_SERVICE: &str = "hudson-fleet GitHub";

/// 저장소 → (그 저장소의 폴더들, 프로젝트)
type RepoMap = BTreeMap<String, (Vec<String>, Option<(i64, String)>)>;

/// 저장소를 찾을 폴더 하나: 폴더 · 그 폴더의 프로젝트(있으면)
pub struct Source {
    pub folder: String,
    pub project: Option<(i64, String)>,
}

fn cache() -> &'static Mutex<Option<(Instant, Value)>> {
    static C: OnceLock<Mutex<Option<(Instant, Value)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}
fn clear_cache() {
    *cache().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn env_or(key: &str, def: &str) -> String {
    std::env::var(key).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| def.to_string())
}
// 시험할 때 바꾼다: HF_GITHUB_CLIENT_ID · HF_GITHUB_WEB · HF_GITHUB_API · HF_GITHUB_KEYCHAIN(키체인 파일) · HF_GITHUB_NO_GH(gh 토큰 안 빌림)
fn client_id() -> String {
    env_or("HF_GITHUB_CLIENT_ID", CLIENT_ID)
}
fn web_base() -> String {
    env_or("HF_GITHUB_WEB", "https://github.com")
}
fn api_base() -> String {
    env_or("HF_GITHUB_API", "https://api.github.com")
}

/// GitHub 토큰 모양 (gho_… · ghp_… · github_pat_…)
fn token_ok(t: &str) -> bool {
    (20..=255).contains(&t.len()) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
fn login_ok(l: &str) -> bool {
    !l.is_empty() && l.len() <= 39 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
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

// ── 키체인: 앱으로 로그인한 토큰 ──

fn security(args: &[&str], input: Option<&str>) -> Result<String, String> {
    let mut c = Command::new("/usr/bin/security");
    c.args(args);
    match fleet_core::output_within_input(&mut c, input.map(str::as_bytes), Duration::from_secs(15)) {
        Ok(Some(o)) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(Some(o)) => Err(String::from_utf8_lossy(&o.stderr).trim().chars().take(200).collect()),
        Ok(None) => Err("키체인이 답하지 않았어요".into()),
        Err(e) => Err(e.to_string()),
    }
}
fn kc_file() -> Option<String> {
    std::env::var("HF_GITHUB_KEYCHAIN").ok().filter(|s| !s.is_empty())
}
fn kc_args<'a>(mut a: Vec<&'a str>, file: &'a Option<String>) -> Vec<&'a str> {
    if let Some(f) = file {
        a.push(f);
    }
    a
}
fn kc_get() -> Option<String> {
    let f = kc_file();
    security(&kc_args(vec!["find-generic-password", "-s", KC_SERVICE, "-w"], &f), None).ok().map(|s| s.trim().to_string()).filter(|t| token_ok(t))
}
fn kc_delete() -> bool {
    let f = kc_file();
    let mut any = false;
    for _ in 0..5 {
        if security(&kc_args(vec!["delete-generic-password", "-s", KC_SERVICE], &f), None).is_err() {
            break;
        }
        any = true;
    }
    any
}
fn kc_save(login: &str, token: &str) -> Result<(), String> {
    if !token_ok(token) || !login_ok(login) {
        return Err("받은 토큰 모양이 이상해요".into());
    }
    kc_delete();
    // security -i 는 명령을 표준 입력으로 받는다 → 토큰이 명령줄에 보이지 않는다
    let kc = kc_file().map(|f| format!(" \"{}\"", f.replace('"', ""))).unwrap_or_default();
    let line = format!("add-generic-password -U -a \"{login}\" -s \"{KC_SERVICE}\" -l \"{KC_SERVICE}\" -w \"{token}\"{kc}\n");
    security(&["-i"], Some(&line))?;
    if kc_get().as_deref() == Some(token) { Ok(()) } else { Err("키체인에 넣지 못했어요".into()) }
}

/// 쓸 토큰: 앱으로 로그인한 것 → 없으면 gh 의 것. (토큰, "app" | "gh")
fn token() -> Option<(String, &'static str)> {
    if let Some(t) = kc_get() {
        return Some((t, "app"));
    }
    if std::env::var_os("HF_GITHUB_NO_GH").is_none()
        && let Ok(t) = run("gh", &["auth", "token"], None, 10)
        && token_ok(t.trim())
    {
        return Some((t.trim().to_string(), "gh"));
    }
    None
}

// ── GitHub 에 요청 (curl) ──

fn curl_bin() -> Option<String> {
    if std::path::Path::new("/usr/bin/curl").is_file() { Some("/usr/bin/curl".into()) } else { super::which("curl") }
}

/// 요청 하나 → (HTTP 상태, 본문). body 는 (Content-Type, 내용). 토큰은 curl 설정(-K -)으로 표준 입력에 넣는다
fn http(url: &str, token: Option<&str>, body: Option<(&str, &str)>, secs: u64) -> Result<(u16, String), String> {
    let bin = curl_bin().ok_or("curl 을 찾지 못했어요")?;
    let mut c = Command::new(bin);
    let limit = secs.to_string();
    c.args(["-sS", "--max-time", limit.as_str(), "-H", "Accept: application/json", "-H", "User-Agent: hudson-fleet", "-w", "\n%{http_code}"]);
    if let Some((ct, data)) = body {
        c.arg("-H").arg(format!("Content-Type: {ct}")).arg("--data-binary").arg(data);
    }
    let cfg = token.filter(|t| token_ok(t)).map(|t| format!("header = \"Authorization: bearer {t}\"\n"));
    if cfg.is_some() {
        c.args(["-K", "-"]);
    }
    c.arg(url);
    match fleet_core::output_within_input(&mut c, cfg.as_deref().map(str::as_bytes), Duration::from_secs(secs + 5)) {
        Ok(Some(o)) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).into_owned();
            let (b, code) = s.rsplit_once('\n').unwrap_or(("", s.as_str()));
            Ok((code.trim().parse().unwrap_or(0), b.to_string()))
        }
        Ok(Some(o)) => Err(format!("GitHub 에 닿지 못했어요: {}", String::from_utf8_lossy(&o.stderr).trim().chars().take(200).collect::<String>())),
        Ok(None) => Err(format!("GitHub 가 {secs}초 안에 답하지 않았어요")),
        Err(e) => Err(e.to_string()),
    }
}

fn urlenc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

// ── 앱으로 로그인: 기기 코드 방식 (https://docs.github.com/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow) ──

#[derive(Default)]
struct Flow {
    /// "" 쉼 · "wait" 코드를 넣기 기다림 · "done" 마침 · "fail" 못 함
    phase: &'static str,
    code: String,
    uri: String,
    until: Option<Instant>,
    note: String,
    login: String,
    /// 새로 시작하거나 그만두면 올라간다 (이전 기다림은 스스로 멈춘다)
    run: u64,
}
fn flow() -> MutexGuard<'static, Flow> {
    static F: OnceLock<Mutex<Flow>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(Flow::default())).lock().unwrap_or_else(|e| e.into_inner())
}

/// 로그인 진행: {phase: idle|wait|done|fail, code, uri, left(초), note, login}
pub fn login_status() -> Value {
    let f = flow();
    let wait = f.phase == "wait";
    let left = f.until.map(|u| u.saturating_duration_since(Instant::now()).as_secs()).unwrap_or(0);
    json!({
        "phase": if f.phase.is_empty() { "idle" } else { f.phase },
        "code": if wait { f.code.as_str() } else { "" }, "uri": if wait { f.uri.as_str() } else { "" }, "left": left,
        "note": f.note, "login": f.login,
    })
}

#[derive(Debug, PartialEq)]
enum Reply {
    Token(String),
    Pending,
    SlowDown(u64),
    Fail(String),
}

/// 토큰을 달라고 물은 답 읽기
fn token_reply(v: &Value) -> Reply {
    if let Some(t) = v["access_token"].as_str() {
        return if token_ok(t) { Reply::Token(t.to_string()) } else { Reply::Fail("받은 토큰 모양이 이상해요".into()) };
    }
    match v["error"].as_str().unwrap_or("") {
        "authorization_pending" => Reply::Pending,
        "slow_down" => Reply::SlowDown(v["interval"].as_u64().unwrap_or(0)),
        "expired_token" | "token_expired" => Reply::Fail("코드를 넣을 시간이 지났어요. 다시 로그인해 주세요.".into()),
        "access_denied" => Reply::Fail("GitHub 에서 [Cancel] 을 눌러 로그인을 그만뒀어요.".into()),
        "" => Reply::Fail("GitHub 의 답을 읽지 못했어요".into()),
        e => Reply::Fail(device_error(e, v["error_description"].as_str())),
    }
}
fn device_error(e: &str, desc: Option<&str>) -> String {
    match e {
        "device_flow_disabled" => "GitHub 의 OAuth 앱 설정에서 [Enable Device Flow] 가 꺼져 있어요.".into(),
        "incorrect_client_credentials" | "unsupported_grant_type" | "incorrect_device_code" => format!("GitHub 앱 등록 정보가 맞지 않아요 ({e})"),
        _ => format!("GitHub: {}", desc.unwrap_or(e)),
    }
}

/// 로그인 시작 → github.com/login/device 에 넣을 코드. 서버가 뒤에서 기다리다 사용자가 [Authorize] 하면 토큰을 키체인에 넣는다
pub fn login_start() -> Result<Value, String> {
    let id = client_id();
    if id.is_empty() {
        return Err("이 판에는 GitHub 앱 등록 정보(Client ID)가 없어 앱으로 로그인할 수 없어요".into());
    }
    if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Client ID 모양이 이상해요".into());
    }
    let form = format!("client_id={id}&scope={SCOPE}");
    let (status, body) = http(&format!("{}/login/device/code", web_base()), None, Some(("application/x-www-form-urlencoded", &form)), 20)?;
    let v: Value = serde_json::from_str(&body).map_err(|_| format!("GitHub 의 답을 읽지 못했어요 (HTTP {status})"))?;
    if let Some(e) = v["error"].as_str() {
        return Err(device_error(e, v["error_description"].as_str()));
    }
    let device = v["device_code"].as_str().filter(|s| !s.is_empty()).ok_or("GitHub 의 답에 기기 코드가 없어요")?.to_string();
    let code = v["user_code"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>();
    let uri = v["verification_uri"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://127.0.0.1")).unwrap_or("https://github.com/login/device").to_string();
    let expires = v["expires_in"].as_u64().unwrap_or(900).clamp(60, 1800);
    let interval = v["interval"].as_u64().unwrap_or(5).clamp(1, 60);
    let run = {
        let mut f = flow();
        let run = f.run + 1;
        *f = Flow { phase: "wait", code, uri, until: Some(Instant::now() + Duration::from_secs(expires)), note: String::new(), login: String::new(), run };
        run
    };
    std::thread::spawn(move || poll(run, id, device, interval, expires));
    Ok(login_status())
}

fn poll(run: u64, id: String, device: String, mut interval: u64, expires: u64) {
    let end = Instant::now() + Duration::from_secs(expires);
    let still = || {
        let f = flow();
        f.run == run && f.phase == "wait"
    };
    let finish = |phase: &'static str, note: String, login: String| {
        let mut f = flow();
        if f.run == run {
            f.phase = phase;
            f.note = note;
            f.login = login;
            f.code.clear();
            f.until = None;
        }
    };
    loop {
        std::thread::sleep(Duration::from_secs(interval));
        if !still() {
            return;
        }
        if Instant::now() >= end {
            return finish("fail", "코드를 넣을 시간이 지났어요. 다시 로그인해 주세요.".into(), String::new());
        }
        let form = format!("client_id={id}&device_code={}&grant_type={}", urlenc(&device), urlenc("urn:ietf:params:oauth:grant-type:device_code"));
        // 잠깐 안 닿으면 다음 차례에 다시
        let Ok((_, body)) = http(&format!("{}/login/oauth/access_token", web_base()), None, Some(("application/x-www-form-urlencoded", &form)), 20) else { continue };
        match token_reply(&serde_json::from_str(&body).unwrap_or(Value::Null)) {
            Reply::Pending => {}
            Reply::SlowDown(n) => interval = n.max(interval + 5).min(60),
            Reply::Fail(e) => return finish("fail", e, String::new()),
            Reply::Token(t) => {
                if !still() {
                    return;
                }
                match whoami(&t).and_then(|login| kc_save(&login, &t).map(|_| login)) {
                    Ok(login) => {
                        clear_cache();
                        finish("done", String::new(), login);
                    }
                    Err(e) => finish("fail", e, String::new()),
                }
                return;
            }
        }
    }
}

/// 토큰의 계정 이름
fn whoami(token: &str) -> Result<String, String> {
    let (status, body) = http(&format!("{}/user", api_base()), Some(token), None, 20)?;
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    v["login"].as_str().filter(|l| login_ok(l)).map(String::from).ok_or_else(|| format!("GitHub 계정을 확인하지 못했어요 (HTTP {status})"))
}

/// 기다리던 로그인을 그만둔다
pub fn login_cancel() {
    let mut f = flow();
    let run = f.run + 1;
    *f = Flow { run, ..Flow::default() };
}

/// 앱 로그인을 지운다 (키체인의 토큰). GitHub 쪽 권한은 github.com 설정 → Applications 에서 거둔다
pub fn logout() -> Result<(), String> {
    login_cancel();
    let had = kc_delete();
    clear_cache();
    if had || kc_get().is_none() { Ok(()) } else { Err("키체인에서 지우지 못했어요".into()) }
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

/// PR 의 마지막 커밋 검사 결과(statusCheckRollup.state)를 한 낱말로: pass · fail · pending · (없으면 null)
pub fn rollup_state(s: Option<&str>) -> Option<&'static str> {
    match s? {
        "SUCCESS" => Some("pass"),
        "FAILURE" | "ERROR" => Some("fail"),
        "PENDING" | "EXPECTED" => Some("pending"),
        _ => None,
    }
}

const REPO_FIELDS: &str = "pullRequests(states: OPEN, first: 15, orderBy: {field: UPDATED_AT, direction: DESC}) { nodes { number title url isDraft headRefName updatedAt reviewDecision author { login } commits(last: 1) { nodes { commit { statusCheckRollup { state } } } } } } \
issues(states: OPEN, first: 15, orderBy: {field: UPDATED_AT, direction: DESC}) { nodes { number title url updatedAt author { login } labels(first: 10) { nodes { name } } assignees(first: 5) { nodes { login } } } }";

/// 저장소 여럿의 열린 PR·이슈와 내 계정을 한 번에 묻는 GraphQL (저장소 i 는 별칭 r{i})
pub fn graphql_body(repos: &[String]) -> Value {
    let mut vars = serde_json::Map::new();
    let mut decl = Vec::new();
    let mut parts = vec!["viewer { login }".to_string()];
    for (i, r) in repos.iter().enumerate() {
        let Some((o, n)) = r.split_once('/') else { continue };
        decl.push(format!("$o{i}: String!, $n{i}: String!"));
        parts.push(format!("r{i}: repository(owner: $o{i}, name: $n{i}) {{ ...R }}"));
        vars.insert(format!("o{i}"), json!(o));
        vars.insert(format!("n{i}"), json!(n));
    }
    let head = if decl.is_empty() { "query".to_string() } else { format!("query({})", decl.join(", ")) };
    let frag = if decl.is_empty() { String::new() } else { format!(" fragment R on Repository {{ {REPO_FIELDS} }}") };
    json!({ "query": format!("{head} {{ {} }}{frag}", parts.join(" ")), "variables": vars })
}

fn nodes(v: &Value) -> impl Iterator<Item = &Value> {
    v["nodes"].as_array().into_iter().flatten()
}

/// GraphQL 의 저장소 하나 → (열린 PR, 열린 이슈)
pub fn repo_lists(r: &Value) -> (Vec<Value>, Vec<Value>) {
    let prs = nodes(&r["pullRequests"])
        .map(|p| {
            json!({
                "number": p["number"], "title": p["title"], "author": p["author"]["login"], "branch": p["headRefName"],
                "draft": p["isDraft"].as_bool().unwrap_or(false), "review": p["reviewDecision"].as_str().filter(|s| !s.is_empty()),
                "checks": rollup_state(p["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str()), "updated": p["updatedAt"], "url": p["url"],
            })
        })
        .collect();
    let issues = nodes(&r["issues"])
        .map(|i| {
            json!({
                "number": i["number"], "title": i["title"], "author": i["author"]["login"],
                "labels": nodes(&i["labels"]).filter_map(|x| x["name"].as_str()).collect::<Vec<_>>(),
                "assignees": nodes(&i["assignees"]).filter_map(|x| x["login"].as_str()).collect::<Vec<_>>(),
                "updated": i["updatedAt"], "url": i["url"],
            })
        })
        .collect();
    (prs, issues)
}

/// GraphQL 오류를 별칭(r0…)마다 쉬운 말로
fn alias_errors(v: &Value) -> BTreeMap<String, Vec<String>> {
    let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in v["errors"].as_array().into_iter().flatten() {
        let key = e["path"][0].as_str().unwrap_or("").to_string();
        let msg = e["message"].as_str().unwrap_or("");
        let say = if e["type"] == "NOT_FOUND" {
            "저장소를 찾지 못했어요 (지운 저장소이거나 이 계정에 볼 권한이 없어요)".to_string()
        } else if msg.contains("OAuth App access restrictions") {
            "이 조직은 OAuth 앱 접근을 막아 두었어요. 조직 설정에서 hudson-fleet 을 허용해 주세요".to_string()
        } else {
            msg.chars().take(200).collect()
        };
        m.entry(key).or_default().push(say);
    }
    m
}

/// 저장소마다 열린 PR·이슈 (1분 30초 동안 기억, fresh 면 다시 읽는다)
/// → {login, source: app|gh|null, can_login, note?, expired?, repos: [{repo, url, folders, project, prs, issues, errors}], at}
pub fn overview(fresh: bool, sources: Vec<Source>) -> Value {
    if !fresh && let Some((at, v)) = cache().lock().unwrap_or_else(|e| e.into_inner()).as_ref() && at.elapsed() < Duration::from_secs(90) {
        return v.clone();
    }
    let can_login = !client_id().is_empty();
    let Some((token, source)) = token() else {
        return json!({ "login": null, "source": null, "can_login": can_login, "note": "GitHub 에 로그인하면 프로젝트·세션 폴더의 저장소마다 열린 PR·이슈를 여기서 볼 수 있어요.", "repos": [] });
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
    let names: Vec<String> = list.iter().map(|(r, _)| r.clone()).collect();
    let fail = |note: String, expired: bool| json!({ "login": null, "source": source, "can_login": can_login, "note": note, "expired": expired, "repos": [] });
    let (status, text) = match http(&format!("{}/graphql", api_base()), Some(&token), Some(("application/json", &graphql_body(&names).to_string())), 30) {
        Ok(x) => x,
        Err(e) => return fail(e, false),
    };
    if status == 401 {
        return fail(
            if source == "app" { "GitHub 로그인이 풀렸어요 (GitHub 에서 권한을 거둔 것 같아요). 다시 로그인해 주세요." } else { "gh 로그인이 풀렸어요. 앱으로 로그인하거나 터미널에서 gh auth login 을 다시 해 주세요." }.into(),
            true,
        );
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let Some(login) = v["data"]["viewer"]["login"].as_str().map(String::from) else {
        let why = v["message"].as_str().or_else(|| v["errors"][0]["message"].as_str()).unwrap_or("");
        return fail(format!("GitHub 에서 읽지 못했어요 (HTTP {status}) {}", why.chars().take(200).collect::<String>()).trim().to_string(), false);
    };
    let errs = alias_errors(&v);
    let out: Vec<Value> = list
        .into_iter()
        .enumerate()
        .map(|(i, (repo, (folders, project)))| {
            let key = format!("r{i}");
            let node = &v["data"][key.as_str()];
            let (prs, issues) = repo_lists(node);
            let mut errors = errs.get(&key).cloned().unwrap_or_default();
            if node.is_null() && errors.is_empty() {
                errors.push("저장소를 읽지 못했어요".into());
            }
            json!({
                "repo": repo, "url": format!("https://github.com/{repo}"), "folders": folders,
                "project": project.map(|(id, name)| json!({ "id": id, "name": name })),
                "prs": prs, "issues": issues, "errors": errors,
            })
        })
        .collect();
    let v = json!({ "login": login, "source": source, "can_login": can_login, "repos": out, "at": fleet_core::now() });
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
        assert_eq!(rollup_state(None), None);
        assert_eq!(rollup_state(Some("SUCCESS")), Some("pass"));
        assert_eq!(rollup_state(Some("ERROR")), Some("fail"));
        assert_eq!(rollup_state(Some("EXPECTED")), Some("pending"));
    }

    #[test]
    fn asks_all_repos_in_one_query() {
        let b = graphql_body(&["o/a".into(), "p/b.c".into()]);
        let q = b["query"].as_str().unwrap();
        assert!(q.starts_with("query($o0: String!, $n0: String!, $o1: String!, $n1: String!) { viewer { login } r0: repository(owner: $o0, name: $n0)"));
        assert!(q.contains("fragment R on Repository"));
        assert_eq!(b["variables"]["n1"], "b.c");
        // 저장소가 없으면 계정만 (안 쓰는 fragment 는 GraphQL 오류라 넣지 않는다)
        assert_eq!(graphql_body(&[])["query"], "query { viewer { login } }");
    }

    #[test]
    fn reads_graphql_repo() {
        let r = json!({
            "pullRequests": { "nodes": [{ "number": 3, "title": "고침", "url": "u", "isDraft": true, "headRefName": "fix", "reviewDecision": "APPROVED",
                "author": { "login": "a" }, "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] } }] },
            "issues": { "nodes": [{ "number": 9, "title": "버그", "author": null, "labels": { "nodes": [{ "name": "bug" }] }, "assignees": { "nodes": [] } }] }
        });
        let (prs, issues) = repo_lists(&r);
        assert_eq!(prs[0]["checks"], "fail");
        assert_eq!(prs[0]["draft"], true);
        assert_eq!(prs[0]["review"], "APPROVED");
        assert_eq!(issues[0]["labels"], json!(["bug"]));
        assert!(issues[0]["author"].is_null());
        let e = alias_errors(&json!({ "errors": [{ "path": ["r1"], "type": "NOT_FOUND", "message": "x" }] }));
        assert!(e["r1"][0].contains("찾지 못했어요"));
    }

    #[test]
    fn reads_device_flow_replies() {
        assert_eq!(token_reply(&json!({ "error": "authorization_pending" })), Reply::Pending);
        assert_eq!(token_reply(&json!({ "error": "slow_down", "interval": 10 })), Reply::SlowDown(10));
        assert_eq!(token_reply(&json!({ "access_token": "gho_abcdefghijklmnopqrstuvwxyz0123", "token_type": "bearer" })), Reply::Token("gho_abcdefghijklmnopqrstuvwxyz0123".into()));
        assert!(matches!(token_reply(&json!({ "access_token": "bad token\"" })), Reply::Fail(_)));
        assert!(matches!(token_reply(&json!({ "error": "access_denied" })), Reply::Fail(_)));
        assert!(matches!(token_reply(&json!({ "error": "device_flow_disabled" })), Reply::Fail(m) if m.contains("Enable Device Flow")));
        assert_eq!(urlenc("urn:a b"), "urn%3Aa%20b");
        assert!(!token_ok("gho_short"));
        assert!(login_ok("hava12") && !login_ok("a b"));
    }

    #[test]
    fn issue_to_task_words() {
        assert_eq!(issue_text("o/r", 12, " 로그인 오류 "), "[o/r#12] 로그인 오류");
        assert_eq!(issue_tag(&["bug".into()]), "디버그");
        assert_eq!(issue_tag(&["enhancement".into()]), "개발");
    }
}
