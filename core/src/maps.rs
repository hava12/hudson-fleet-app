//! 프로젝트 구조도: 기능 지도(기획)와 계층 구조도(개발)를 한 번에 그린다.
//!
//! - [구조도 그리기]: 프로젝트 코드 폴더에서 읽기 전용 `claude -p` 를 돌린다 (Job id `map-<프로젝트>`, 진행 기록은 Job 화면과 같다).
//!   지시문에는 정해 둔 틀, 그 프로젝트의 작업 기록, 지난 그림(같은 것은 같은 id 를 쓰게)을 넣는다.
//! - 마지막 답의 JSON 을 검사해 고친 뒤(길이·개수 제한, 없는 작업 번호·파일·연결은 뺌, id 는 겹치지 않게) `project_maps` 에 남긴다.
//! - 그림의 상태 색은 저장하지 않고 볼 때마다 연결된 작업의 지금 상태로 정한다 (다시 그리지 않아도 작업이 끝나면 색이 바뀐다).
//! - 지난 그림과 id 를 견줘 새로 생긴 것과 빠진 것을 알려 준다.
//! - 따로 도는 것 둘: 보안 점검(`security`)과 데이터 구조(`erd`, 스키마를 읽어 테이블·컬럼·키·관계를 까마귀발 ERD 로).

use crate::{
    db::Db,
    job::Job,
    now,
    records::{cut, iso_utc, rows_json},
    runner::{Launch, Runner},
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast::error::RecvError;

/// 읽기만: 코드를 훑는 데 필요한 것
const TOOLS: &[&str] = &[
    "Read",
    "Grep",
    "Glob",
    "Bash(git log:*)",
    "Bash(git ls-files:*)",
    "Bash(git show:*)",
    "Bash(ls:*)",
    "Bash(wc:*)",
];
/// 고치기·커밋·작업 기록 도구는 막는다 (작업 기록은 이 앱이 한다)
const DENY: &[&str] = &[
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Bash(rm:*)",
    "Bash(git commit:*)",
    "Bash(git push:*)",
    "Bash(git reset:*)",
    "Bash(git checkout:*)",
    "mcp__hudson-fleet",
];

pub const MODELS: &[&str] = &["sonnet", "opus", "haiku", "fable"];

/// 고른 모델 값 → (에이전트, 모델). Claude Code 는 "sonnet"·"opus" … 그대로, Codex 는 "codex:<모델>", Antigravity 는 "agy:<모델>".
/// 모르는 값이면 Claude Sonnet
pub fn model_spec(spec: Option<&str>) -> (&'static str, String) {
    let ok_id = |m: &str| !m.is_empty() && m.len() <= 80 && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    match spec.map(str::trim).and_then(|s| s.split_once(':')) {
        Some(("codex", m)) if ok_id(m) => ("codex", m.to_string()),
        Some(("agy", m)) if ok_id(m) => ("agy", m.to_string()),
        Some(("claude", m)) if MODELS.contains(&m) => ("claude", m.to_string()),
        _ => ("claude", spec.map(str::trim).filter(|m| MODELS.contains(m)).unwrap_or("sonnet").to_string()),
    }
}

// 개수·길이 제한 (화면에 들어가게)
const MAX_GROUPS: usize = 10;
const MAX_FEATURES: usize = 12;
const MAX_LAYERS: usize = 6;
const MAX_COMPS: usize = 8;
const MAX_LINKS: usize = 40;
const MAX_FILES: usize = 6;
const MAX_TASKS: usize = 40;
const MAX_STACK: usize = 10;
const MAX_STEPS: usize = 8;
const MAX_OUTPUTS: usize = 4;
/// 지시문에 넣는 작업 수 (최근 것부터)
const PROMPT_TASKS: usize = 400;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Map {
    pub plan: Plan,
    pub dev: Dev,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub summary: String,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub features: Vec<Feature>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Feature {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub tasks: Vec<i64>,
    pub files: Vec<String>,
    /// 이 기능이 어떻게 도는지 (코드가 아직 없는 기능은 없음)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
}

/// 기능별 플로우차트: 시작 → 단계(갈림길) → 결과. 작업 흐름도와 같은 모양에 단계마다 맡은 구성요소를 더했다
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Flow {
    pub trigger: String,
    pub steps: Vec<Step>,
    pub outputs: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Step {
    pub title: String,
    #[serde(default)]
    pub detail: String,
    /// 조건에 따라 갈리면 "조건 → 처리"
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch: String,
    /// 이 단계를 맡은 구성요소 id (계층 구조도)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comp: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Dev {
    pub summary: String,
    pub stack: Vec<String>,
    pub layers: Vec<Layer>,
    pub links: Vec<Link>,
    /// 시스템 구성도의 배치 영역(경계): 실제로 어디서 도는지 (예: 사용자 Mac · 클라우드 서버 · 외부 서비스). 예전 그림에는 없음
    #[serde(default)]
    pub zones: Vec<Zone>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    /// user · device · server · cloud · external (모르면 빈 글)
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub desc: String,
}

/// 구성요소 종류 (시스템 구성도의 모양): 사람 · 화면/앱 · 웹 서버 · API · 서비스 · 백그라운드 · 명령줄 · DB · 캐시 · 큐 · 파일 저장소 · 바깥 시스템
pub const COMP_KINDS: &[&str] = &["person", "client", "web", "api", "service", "worker", "cli", "db", "cache", "queue", "storage", "external"];
const ZONE_KINDS: &[&str] = &["user", "device", "server", "cloud", "external"];

/// 종류 글을 정해 둔 것 중 하나로 (비슷한 말도 받는다). 모르면 빈 글
fn comp_kind(raw: &str) -> String {
    let k = raw.trim().to_lowercase();
    let k = match k.as_str() {
        "user" | "actor" | "human" | "사람" | "사용자" => "person",
        "app" | "ui" | "frontend" | "browser" | "mobile" | "desktop" | "spa" | "화면" | "앱" => "client",
        "server" | "backend" | "daemon" | "서버" | "서비스" => "service",
        "job" | "batch" | "cron" | "scheduler" | "background" => "worker",
        "database" | "rdb" | "sql" | "데이터베이스" => "db",
        "file" | "files" | "fs" | "bucket" | "s3" | "object-storage" | "파일" => "storage",
        "mq" | "broker" | "pubsub" | "stream" => "queue",
        "saas" | "third-party" | "3rd-party" | "외부" | "바깥" => "external",
        "terminal" | "shell" | "command" => "cli",
        other => other,
    };
    if COMP_KINDS.contains(&k) { k.to_string() } else { String::new() }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub components: Vec<Comp>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Comp {
    pub id: String,
    pub name: String,
    pub tech: String,
    pub desc: String,
    pub files: Vec<String>,
    pub tasks: Vec<i64>,
    /// 이 구성요소가 맡은 기능 (기능 지도의 기능 id)
    pub features: Vec<String>,
    /// 시스템 구성도의 모양 (COMP_KINDS 중 하나, 예전 그림은 빈 글)
    #[serde(default)]
    pub kind: String,
    /// 도는 배치 영역 id (없으면 빈 글)
    #[serde(default)]
    pub zone: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub label: String,
}

/// 보안 점검: 코드에서 찾은 보안 문제 (근거 파일:줄이 있는 것만)
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Security {
    pub summary: String,
    /// 실제로 살펴본 항목 (비밀 값·인증·권한 등)
    pub checked: Vec<String>,
    pub findings: Vec<Finding>,
    /// 암호화 정리: 이 프로젝트가 암호·해시·서명·열쇠를 어디에 어떻게 쓰는지 (문제가 아니라 지금 모습, 결과 맨 위에 보임)
    #[serde(default)]
    pub crypto: Crypto,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Crypto {
    /// 사용자가 다루는 것 위주로 한두 문장
    pub summary: String,
    pub uses: Vec<CryptoUse>,
    /// 방식이 여러 갈래인 까닭·열쇠를 나눠 쓰는 까닭처럼 알아 두면 좋은 것
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CryptoUse {
    /// 쓰는 곳 (예: 원격 연결(ssh))
    pub place: String,
    /// 무엇을 지키나
    pub protects: String,
    /// 실제 방식·알고리즘 이름 (예: mlkem768x25519 키 교환 · Ed25519 서명 · AES-GCM)
    pub how: String,
    /// 도구 종류: symmetric · hash · public-key · signature · key-exchange · kdf · random
    pub kinds: Vec<String>,
    /// 근거 "경로:줄"
    pub files: Vec<String>,
}

/// 암호화 정리의 도구 종류 이름을 고정된 것으로 (모르는 것은 버린다)
fn crypto_kind(k: &str) -> Option<&'static str> {
    let k = k.trim().to_lowercase();
    Some(match k.as_str() {
        "symmetric" | "대칭" | "대칭 암호" | "aes" | "cipher" | "encryption" => "symmetric",
        "hash" | "해시" | "digest" => "hash",
        "public-key" | "public key" | "asymmetric" | "공개 키" | "공개 키 암호" | "rsa" => "public-key",
        "signature" | "서명" | "mac" | "hmac" | "서명·확인" => "signature",
        "key-exchange" | "key exchange" | "kex" | "키 교환" | "ecdh" | "dh" => "key-exchange",
        "kdf" | "password" | "비밀번호" | "비밀번호→열쇠" | "pbkdf2" | "bcrypt" | "argon2" | "scrypt" => "kdf",
        "random" | "token" | "secret" | "무작위" | "무작위 비밀 값" | "난수" => "random",
        _ => return None,
    })
}

const MAX_CRYPTO_USES: usize = 12;

/// Claude 가 낸 암호화 정리(답의 crypto)를 고친다: 빈 곳은 빼고, 종류는 고정 이름으로, 근거는 있는 파일만
fn normalize_crypto(raw: &Value, root: &Path) -> Crypto {
    let c = &raw["crypto"];
    let uses = list(c, "uses")
        .iter()
        .filter_map(|u| {
            let place = text(u, "place", 60);
            if place.is_empty() {
                return None;
            }
            let mut kinds: Vec<String> = Vec::new();
            for k in list(u, "kinds").iter().filter_map(Value::as_str).filter_map(crypto_kind) {
                if !kinds.iter().any(|x| x == k) {
                    kinds.push(k.to_string());
                }
            }
            Some(CryptoUse { place, protects: text(u, "protects", 160), how: text(u, "how", 200), kinds, files: file_lines(u, root) })
        })
        .take(MAX_CRYPTO_USES)
        .collect();
    let notes = list(c, "notes").iter().filter_map(Value::as_str).map(|x| cut(x.trim(), 220)).filter(|x| !x.is_empty()).take(4).collect();
    Crypto { summary: text(c, "summary", 240), uses, notes }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Finding {
    pub id: String,
    pub title: String,
    /// high · medium · low
    pub severity: String,
    pub category: String,
    /// 계층 구조도의 구성요소 id (없으면 빈 글)
    #[serde(default)]
    pub comp: String,
    /// "경로:줄"
    pub files: Vec<String>,
    pub why: String,
    pub fix: String,
    /// [남은 일로 남기기] 로 만든 작업 번호
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<i64>,
}

const MAX_FINDINGS: usize = 20;

/// 데이터 구조(ERD): 코드의 스키마(SQL·마이그레이션·ORM)에서 읽은 테이블. 관계는 컬럼의 fk 로 나타낸다
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Erd {
    pub summary: String,
    /// 데이터베이스 종류와 쓰는 방법 (예: "SQLite · rusqlite")
    pub db: String,
    pub tables: Vec<Table>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Table {
    pub id: String,
    pub name: String,
    /// 테이블이 많을 때 주제 묶음 (없으면 빈 글)
    #[serde(default)]
    pub group: String,
    pub desc: String,
    /// 정의한 곳 "경로:줄"
    pub files: Vec<String>,
    /// 이 테이블을 읽고 쓰는 계층 구조도 구성요소 id
    pub comps: Vec<String>,
    pub columns: Vec<Column>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub pk: bool,
    /// 가리키는 "테이블.컬럼" (실제 이름으로 맞춘 것, 없으면 빈 글)
    #[serde(default)]
    pub fk: String,
    /// 스키마에 외래 키 제약이 있음 (false 면 코드가 값으로 잇기만 함)
    #[serde(default)]
    pub declared: bool,
    pub null: bool,
    pub unique: bool,
    #[serde(default)]
    pub note: String,
}

/// 이 앱이 만든 구조도 문서 표시 (이 표시가 있는 파일만 묻지 않고 덮어쓴다)
pub const EXPORT_MARK: &str = r#"<meta name="generator" content="hudson-fleet">"#;

const MAX_TABLES: usize = 80;
const MAX_COLUMNS: usize = 60;

impl Map {
    /// 모든 상자의 (id, 이름): 기능 묶음·기능·층·구성요소
    fn names(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        for g in &self.plan.groups {
            v.push((g.id.clone(), g.name.clone()));
            v.extend(g.features.iter().map(|f| (f.id.clone(), f.name.clone())));
        }
        for l in &self.dev.layers {
            v.push((l.id.clone(), l.name.clone()));
            v.extend(l.components.iter().map(|c| (c.id.clone(), c.name.clone())));
        }
        v
    }

    fn task_ids(&self) -> HashSet<i64> {
        let mut s: HashSet<i64> = HashSet::new();
        for g in &self.plan.groups {
            for f in &g.features {
                s.extend(&f.tasks);
            }
        }
        for l in &self.dev.layers {
            for c in &l.components {
                s.extend(&c.tasks);
            }
        }
        s
    }
}

// ── 답 읽기와 고치기 ──

/// 마지막 답에서 JSON 을 꺼낸다: 코드 울타리를 벗기고 첫 `{` 부터 마지막 `}` 까지
pub fn extract(text: &str) -> Result<Value, String> {
    let (Some(a), Some(b)) = (text.find('{'), text.rfind('}')) else {
        return Err("마지막 답에 JSON 이 없어요".into());
    };
    if b < a {
        return Err("마지막 답에 JSON 이 없어요".into());
    }
    serde_json::from_str(&text[a..=b]).map_err(|e| format!("마지막 답의 JSON 을 읽지 못했어요: {e}"))
}

fn text(v: &Value, key: &str, n: usize) -> String {
    let s = match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(x) => x.to_string(),
        _ => String::new(),
    };
    cut(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// 작업 번호: 12, "12", "#12" 를 받고 이 프로젝트의 작업만 남긴다
fn task_list(v: &Value, valid: &HashSet<i64>) -> Vec<i64> {
    let mut out = Vec::new();
    for x in list(v, "tasks") {
        let n = match x {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.trim().trim_start_matches('#').parse().ok(),
            _ => None,
        };
        if let Some(n) = n.filter(|n| valid.contains(n) && !out.contains(n)) {
            out.push(n);
        }
        if out.len() >= MAX_TASKS {
            break;
        }
    }
    out
}

/// 파일: 코드 폴더 기준 상대 경로로 바꾸고(`./`·`:줄` 은 뗌), 폴더 밖이거나 없는 것은 뺀다
fn file_list(v: &Value, root: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in list(v, "files") {
        let Some(s) = x.as_str() else { continue };
        let mut s = s.trim().to_string();
        // 끝의 :12 나 :12-30 (줄 번호)
        if let Some((head, tail)) = s.rsplit_once(':')
            && !tail.is_empty()
            && tail.chars().all(|c| c.is_ascii_digit() || c == '-')
        {
            s = head.to_string();
        }
        let p = Path::new(&s);
        let rel = if p.is_absolute() {
            match p.strip_prefix(root) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            }
        } else {
            p.to_path_buf()
        };
        if rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            continue;
        }
        let rel: std::path::PathBuf = rel.components().filter(|c| matches!(c, Component::Normal(_))).collect();
        let shown = rel.to_string_lossy().trim_end_matches('/').to_string();
        if shown.is_empty() || !root.join(&rel).exists() || out.contains(&shown) {
            continue;
        }
        out.push(shown);
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out
}

/// 플로우차트: 단계가 둘 이상일 때만 (구성요소 id 는 계층 구조도를 읽은 뒤 거른다)
fn flow_of(v: &Value) -> Option<Flow> {
    let f = &v["flow"];
    if !f.is_object() {
        return None;
    }
    let steps: Vec<Step> = list(f, "steps")
        .iter()
        .filter_map(|s| {
            let title = text(s, "title", 40);
            (!title.is_empty()).then(|| Step { title, detail: text(s, "detail", 100), branch: text(s, "branch", 100), comp: text(s, "comp", 60) })
        })
        .take(MAX_STEPS)
        .collect();
    if steps.len() < 2 {
        return None;
    }
    let outputs = match &f["outputs"] {
        Value::String(x) => vec![cut(x.trim(), 80)],
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(|x| cut(x.trim(), 80)).filter(|x| !x.is_empty()).take(MAX_OUTPUTS).collect(),
        _ => Vec::new(),
    };
    Some(Flow { trigger: text(f, "trigger", 100), steps, outputs })
}

/// id: 영어 소문자·숫자·- 만 남긴다. 비었거나 이미 쓴 것이면 `<앞>-<번호>`
fn unique_id(raw: &str, prefix: &str, used: &mut HashSet<String>) -> String {
    let mut id: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    id.truncate(48);
    if id.is_empty() || used.contains(&id) {
        let mut n = used.len() + 1;
        loop {
            let c = format!("{prefix}-{n}");
            if !used.contains(&c) {
                id = c;
                break;
            }
            n += 1;
        }
    }
    used.insert(id.clone());
    id
}

/// Claude 가 낸 JSON 을 그림으로 쓸 수 있게 고친다. 그릴 것이 하나도 없으면 오류
pub fn normalize(raw: &Value, valid_tasks: &HashSet<i64>, root: &Path) -> Result<Map, String> {
    let mut used = HashSet::new();
    let plan_raw = &raw["plan"];
    let mut plan = Plan { summary: text(plan_raw, "summary", 200), groups: Vec::new() };
    for g in list(plan_raw, "groups").iter().take(MAX_GROUPS) {
        let name = text(g, "name", 40);
        if name.is_empty() {
            continue;
        }
        let id = unique_id(&text(g, "id", 60), "g", &mut used);
        let mut features = Vec::new();
        for f in list(g, "features").iter().take(MAX_FEATURES) {
            let fname = text(f, "name", 40);
            if fname.is_empty() {
                continue;
            }
            features.push(Feature {
                id: unique_id(&text(f, "id", 60), "f", &mut used),
                name: fname,
                desc: text(f, "desc", 120),
                tasks: task_list(f, valid_tasks),
                files: file_list(f, root),
                flow: flow_of(f),
            });
        }
        plan.groups.push(Group { id, name, desc: text(g, "desc", 120), features });
    }
    let features: HashSet<String> = plan.groups.iter().flat_map(|g| g.features.iter().map(|f| f.id.clone())).collect();

    let dev_raw = &raw["dev"];
    let mut dev = Dev {
        summary: text(dev_raw, "summary", 200),
        stack: list(dev_raw, "stack").iter().filter_map(Value::as_str).map(|s| cut(s.trim(), 30)).filter(|s| !s.is_empty()).take(MAX_STACK).collect(),
        layers: Vec::new(),
        links: Vec::new(),
        zones: Vec::new(),
    };
    for z in list(dev_raw, "zones").iter().take(MAX_LAYERS + 2) {
        let name = text(z, "name", 40);
        if name.is_empty() {
            continue;
        }
        let kind = text(z, "kind", 20).to_lowercase();
        dev.zones.push(Zone {
            id: unique_id(&text(z, "id", 60), "z", &mut used),
            name,
            kind: if ZONE_KINDS.contains(&kind.as_str()) { kind } else { String::new() },
            desc: text(z, "desc", 120),
        });
    }
    let zones: HashSet<String> = dev.zones.iter().map(|z| z.id.clone()).collect();
    for l in list(dev_raw, "layers").iter().take(MAX_LAYERS) {
        let name = text(l, "name", 40);
        if name.is_empty() {
            continue;
        }
        let id = unique_id(&text(l, "id", 60), "l", &mut used);
        let mut components = Vec::new();
        for c in list(l, "components").iter().take(MAX_COMPS) {
            let cname = text(c, "name", 40);
            if cname.is_empty() {
                continue;
            }
            let mut fs: Vec<String> = Vec::new();
            for f in list(c, "features").iter().filter_map(Value::as_str) {
                let f = f.trim().to_string();
                if features.contains(&f) && !fs.contains(&f) {
                    fs.push(f);
                }
            }
            components.push(Comp {
                id: unique_id(&text(c, "id", 60), "c", &mut used),
                name: cname,
                tech: text(c, "tech", 40),
                desc: text(c, "desc", 120),
                files: file_list(c, root),
                tasks: task_list(c, valid_tasks),
                features: fs,
                kind: comp_kind(&text(c, "kind", 30)),
                zone: Some(text(c, "zone", 60)).filter(|z| zones.contains(z)).unwrap_or_default(),
            });
        }
        dev.layers.push(Layer { id, name, desc: text(l, "desc", 120), components });
    }
    let comps: HashSet<String> = dev.layers.iter().flat_map(|l| l.components.iter().map(|c| c.id.clone())).collect();
    // 플로우차트 단계의 구성요소는 있는 것만
    for g in &mut plan.groups {
        for f in &mut g.features {
            if let Some(fl) = &mut f.flow {
                for st in &mut fl.steps {
                    if !comps.contains(&st.comp) {
                        st.comp.clear();
                    }
                }
            }
        }
    }
    let mut seen = HashSet::new();
    for k in list(dev_raw, "links") {
        let (from, to) = (text(k, "from", 60), text(k, "to", 60));
        if from == to || !comps.contains(&from) || !comps.contains(&to) || !seen.insert((from.clone(), to.clone())) {
            continue;
        }
        dev.links.push(Link { from, to, label: text(k, "label", 30) });
        if dev.links.len() >= MAX_LINKS {
            break;
        }
    }
    if plan.groups.iter().all(|g| g.features.is_empty()) && dev.layers.iter().all(|l| l.components.is_empty()) {
        return Err("구조도에 그릴 내용이 없어요 (기능도 구성요소도 비어 있음)".into());
    }
    Ok(Map { plan, dev })
}

/// 근거 파일: "경로:줄" 의 줄 번호는 남기고 경로만 확인한다 (폴더 밖·없는 파일은 뺀다)
fn file_lines(v: &Value, root: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in list(v, "files") {
        let Some(raw) = x.as_str() else { continue };
        let raw = raw.trim();
        let (path, line) = match raw.rsplit_once(':') {
            Some((p, l)) if !l.is_empty() && l.chars().all(|c| c.is_ascii_digit() || c == '-') => (p, Some(l)),
            _ => (raw, None),
        };
        let Some(rel) = file_list(&json!({ "files": [path] }), root).pop() else { continue };
        let shown = match line {
            Some(l) => format!("{rel}:{l}"),
            None => rel,
        };
        if !out.contains(&shown) {
            out.push(shown);
        }
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out
}

/// Claude 가 낸 보안 점검 JSON 을 고친다: 위험도는 high·medium·low 로, 없는 구성요소는 지우고, 위험한 것부터
pub fn normalize_security(raw: &Value, comps: &HashSet<String>, root: &Path) -> Result<Security, String> {
    if !raw.is_object() || !(raw["findings"].is_array() || raw["summary"].is_string()) {
        return Err("보안 점검 답의 모양이 맞지 않아요 (findings 가 없음)".into());
    }
    let mut used = HashSet::new();
    let mut findings: Vec<Finding> = list(raw, "findings")
        .iter()
        .filter_map(|f| {
            let title = text(f, "title", 60);
            if title.is_empty() {
                return None;
            }
            let sev = text(f, "severity", 20).to_lowercase();
            let severity = match sev.as_str() {
                "high" | "critical" | "높음" | "심각" => "high",
                "low" | "info" | "낮음" | "참고" => "low",
                _ => "medium",
            };
            let comp = text(f, "comp", 60);
            Some(Finding {
                id: unique_id(&text(f, "id", 60), "s", &mut used),
                title,
                severity: severity.into(),
                category: text(f, "category", 30),
                comp: if comps.contains(&comp) { comp } else { String::new() },
                files: file_lines(f, root),
                why: text(f, "why", 300),
                fix: text(f, "fix", 300),
                task: None,
            })
        })
        .take(MAX_FINDINGS)
        .collect();
    let rank = |s: &str| match s {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    };
    findings.sort_by_key(|f| rank(&f.severity));
    let checked = list(raw, "checked").iter().filter_map(Value::as_str).map(|x| cut(x.trim(), 30)).filter(|x| !x.is_empty()).take(12).collect();
    Ok(Security { summary: text(raw, "summary", 200), checked, findings, crypto: normalize_crypto(raw, root) })
}

/// Claude 가 낸 데이터 구조 JSON 을 고친다: 이름 겹침·빈 것은 빼고, fk 는 있는 테이블·컬럼으로 맞추고(컬럼이 없으면 그 테이블의 기본 키), 없는 구성요소는 지운다.
/// 데이터베이스가 없는 프로젝트면 tables 가 빈 채로 돌려준다 (오류 아님)
pub fn normalize_erd(raw: &Value, comps: &HashSet<String>, root: &Path) -> Result<Erd, String> {
    if !raw.is_object() || !(raw["tables"].is_array() || raw["summary"].is_string()) {
        return Err("데이터 구조 답의 모양이 맞지 않아요 (tables 가 없음)".into());
    }
    let mut used = HashSet::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut tables: Vec<Table> = Vec::new();
    let mut raw_fks: Vec<Vec<(String, bool)>> = Vec::new();
    for t in list(raw, "tables") {
        if tables.len() >= MAX_TABLES {
            break;
        }
        let name = text(t, "name", 60);
        if name.is_empty() || !names.insert(name.to_lowercase()) {
            continue;
        }
        let mut columns = Vec::new();
        let mut fks = Vec::new();
        let mut seen = HashSet::new();
        for c in list(t, "columns") {
            if columns.len() >= MAX_COLUMNS {
                break;
            }
            let cname = text(c, "name", 60);
            if cname.is_empty() || !seen.insert(cname.to_lowercase()) {
                continue;
            }
            let b = |k: &str| match &c[k] {
                Value::Bool(x) => *x,
                Value::String(x) => matches!(x.trim().to_lowercase().as_str(), "true" | "yes" | "y" | "1"),
                Value::Number(n) => n.as_i64() == Some(1),
                _ => false,
            };
            let fk = match &c["fk"] {
                Value::String(x) => x.trim().to_string(),
                Value::Object(o) => format!("{}.{}", o.get("table").and_then(Value::as_str).unwrap_or(""), o.get("column").and_then(Value::as_str).unwrap_or("")),
                _ => String::new(),
            };
            fks.push((fk, c["declared"].as_bool().unwrap_or(true)));
            let pk = b("pk");
            columns.push(Column { name: cname, ty: text(c, "type", 40), pk, fk: String::new(), declared: false, null: b("null") && !pk, unique: b("unique"), note: text(c, "note", 60) });
        }
        let rid = text(t, "id", 60);
        let id = unique_id(if rid.is_empty() { &name } else { &rid }, "t", &mut used);
        let mut cs: Vec<String> = Vec::new();
        for x in list(t, "comps").iter().filter_map(Value::as_str) {
            let x = x.trim().to_string();
            if comps.contains(&x) && !cs.contains(&x) {
                cs.push(x);
            }
        }
        tables.push(Table { id, name, group: text(t, "group", 30), desc: text(t, "desc", 120), files: file_lines(t, root), comps: cs, columns });
        raw_fks.push(fks);
    }
    // fk 를 실제 이름으로: "테이블.컬럼" · "스키마.테이블.컬럼" · "테이블(컬럼)" · "테이블" (→ 그 테이블의 기본 키)
    let lookup: HashMap<String, usize> = tables.iter().enumerate().map(|(i, t)| (t.name.to_lowercase(), i)).collect();
    for (ti, fks) in raw_fks.iter().enumerate() {
        for (ci, (fk, declared)) in fks.iter().enumerate() {
            let clean: String = fk.replace('(', ".").chars().filter(|c| !matches!(c, ')' | '"' | '`' | '[' | ']' | '\'')).collect();
            let parts: Vec<&str> = clean.split('.').map(str::trim).filter(|x| !x.is_empty()).collect();
            let (table, col) = match parts.len() {
                0 => continue,
                1 => (lookup.get(&parts[0].to_lowercase()), None),
                n => match lookup.get(&parts[n - 2].to_lowercase()) {
                    Some(i) => (Some(i), Some(parts[n - 1])),
                    // "스키마.테이블" 처럼 컬럼이 빠진 것
                    None => (lookup.get(&parts[n - 1].to_lowercase()), None),
                },
            };
            let Some(&pi) = table else { continue };
            let target = &tables[pi];
            let found = col.and_then(|c| target.columns.iter().find(|x| x.name.eq_ignore_ascii_case(c))).or_else(|| target.columns.iter().find(|x| x.pk));
            let Some(found) = found else { continue };
            let s = format!("{}.{}", target.name, found.name);
            let c = &mut tables[ti].columns[ci];
            c.fk = s;
            c.declared = *declared;
        }
    }
    Ok(Erd { summary: text(raw, "summary", 200), db: text(raw, "db", 60), tables })
}

const ERD_SHAPE: &str = r#"{ "summary": "작업 기록·실행·구조도를 SQLite 한 파일에 담음. 세션 작업이 중심",
  "db": "SQLite · rusqlite",
  "tables": [
    { "id": "t-runs", "name": "runs", "group": "실행", "desc": "Job 을 한 번 돌린 기록 (상태·결과·비용)", "files": ["core/src/db.rs:40"], "comps": ["c-core"],
      "columns": [
        { "name": "id", "type": "INTEGER", "pk": true },
        { "name": "job_id", "type": "TEXT", "fk": "jobs.id", "declared": false },
        { "name": "status", "type": "TEXT", "note": "running·success·failed" },
        { "name": "session_id", "type": "TEXT", "null": true, "unique": true } ] } ] }"#;

/// 데이터 구조 지시문: 스키마를 찾는 곳과 규칙, 계층 구조도 구성요소, 지난 그림의 테이블 id
pub fn erd_prompt(history: &Value, map: Option<&Map>, prev: Option<&Erd>) -> String {
    let p = &history["project"];
    let mut s = format!(
        "이 폴더는 프로젝트 \"{}\" 의 코드 폴더예요. 코드를 읽고 이 프로젝트가 쓰는 데이터베이스의 구조(ERD: 테이블·컬럼·키·관계)를 JSON 하나로 알려 주세요.\n\
         파일은 고치지 않아요 (읽기만). 작업 기록 도구(mcp__hudson-fleet__*)도 쓰지 않아요.\n\n\
         ## 찾는 곳\n\
         - 먼저 `git ls-files` 와 Grep(CREATE TABLE, ALTER TABLE, @Entity, model , Schema(, Table( 등)으로 스키마가 있는 곳을 찾고, 그 파일만 읽어요\n\
         - SQL: 마이그레이션·스키마 파일(*.sql, migrations/), 코드 안의 CREATE TABLE · ALTER TABLE … ADD COLUMN 문자열\n\
         - ORM·스키마 정의: Prisma(schema.prisma), TypeORM·MikroORM 엔터티, Sequelize·Drizzle·Knex, Django models.py, SQLAlchemy, Rails db/schema.rb, JPA @Entity, GORM, Mongoose 스키마(컬렉션도 테이블처럼) 등\n\n\
         ## 규칙\n\
         - 실제로 있는 테이블만 써요. 지금 코드 기준이에요 (마지막 마이그레이션·ALTER TABLE 로 더한 컬럼까지)\n\
         - columns: 모든 컬럼을 정의된 순서로. type 은 스키마에 적힌 타입 그대로 짧게 (예: INTEGER, TEXT, varchar(255), timestamptz)\n\
         - pk: 기본 키면 true (복합 키면 그 컬럼 모두). null: NULL 을 허용하면 true (NOT NULL 이면 생략). unique: UNIQUE 면 true\n\
         - fk: 다른 테이블을 가리키면 \"테이블.컬럼\". declared 는 스키마에 REFERENCES·외래 키 제약(ORM 관계 정의 포함)이 있으면 true, 제약은 없지만 코드가 그 값으로 다른 테이블을 찾으면(JOIN·조회) false\n\
         - note: 값의 뜻이 이름만으로 모호할 때만 짧게 (30자 안팎, 예: \"todo·done·rejected\")\n\
         - desc 는 그 테이블이 무엇을 담는지 쉬운 말 한 줄 (50자 안팎), files 는 정의한 곳 \"경로:줄\" 1~2개 (이 폴더 기준)\n\
         - group: 테이블이 10개를 넘으면 주제로 묶은 이름 (예: \"작업 기록\", \"실행\"), 아니면 생략\n\
         - comps: 그 테이블을 읽고 쓰는 계층 구조도 구성요소 id (아래 목록에서, 없으면 빈 배열)\n\
         - db: 데이터베이스 종류와 쓰는 방법 (예: \"SQLite · rusqlite\", \"PostgreSQL · Prisma\")\n\
         - id: 테이블 이름을 영어 소문자·- 로 (예: t-session-tasks). 지난 그림에 같은 테이블이 있으면 그 id 를 그대로\n\
         - 데이터베이스가 없으면(설정·JSON 파일에만 저장하는 경우 등) tables 를 비우고 summary 에 어디에 저장하는지 써요\n\n\
         ## 답 형식\n\
         마지막 답은 아래 모양의 JSON 하나만 써요. 설명 글이나 코드 울타리(```)는 붙이지 않아요.\n{ERD_SHAPE}\n\n\
         ## 계층 구조도 구성요소\n",
        p["name"].as_str().unwrap_or("")
    );
    match map {
        Some(m) => {
            let comps: Vec<Value> = m.dev.layers.iter().flat_map(|l| l.components.iter().map(move |c| json!({ "id": c.id, "name": c.name, "layer": l.name }))).collect();
            s.push_str(&serde_json::to_string(&comps).unwrap_or_default());
        }
        None => s.push_str("(구조도를 아직 그리지 않았어요. comps 는 빈 배열로)"),
    }
    if let Some(e) = prev.filter(|e| !e.tables.is_empty()) {
        s.push_str("\n\n## 지난 그림의 테이블 id (같은 테이블은 이 id 를 그대로)\n");
        let ids: Vec<Value> = e.tables.iter().map(|t| json!({ "id": t.id, "name": t.name })).collect();
        s.push_str(&serde_json::to_string(&ids).unwrap_or_default());
    }
    s.push_str("\n\n## 프로젝트\n");
    s.push_str(&serde_json::to_string(&json!({ "name": p["name"], "done_when": p["done_when"] })).unwrap_or_default());
    s.push('\n');
    s
}

const SEC_SHAPE: &str = r#"{ "summary": "높음 1, 보통 2. 웹훅 서명 검사가 빠진 것이 가장 급함",
  "checked": ["비밀 값", "인증·권한", "입력 검사", "외부 명령·파일", "네트워크 노출", "의존성·설정", "데이터 보호"],
  "findings": [
    { "id": "s-webhook-sig", "title": "결제 웹훅 서명을 확인하지 않음", "severity": "high", "category": "인증·권한", "comp": "c-api",
      "files": ["src/webhook.js:12"], "why": "누구나 가짜 결제 완료 요청을 보내 주문을 결제된 것으로 바꿀 수 있어요.",
      "fix": "결제사가 주는 서명 머리글을 비밀 키로 검사하고, 맞지 않으면 거절해요." } ],
  "crypto": { "summary": "로그인은 비밀번호 해시와 세션 쿠키 하나, 결제사와는 HTTPS 와 웹훅 서명으로 주고받아요",
    "uses": [
      { "place": "로그인 비밀번호", "protects": "저장된 비밀번호가 새도 원래 값을 모르게", "how": "bcrypt (비용 12)", "kinds": ["kdf"], "files": ["src/auth.js:40"] },
      { "place": "로그인 세션", "protects": "로그인한 사람만 자기 주문을 보게", "how": "무작위 32바이트 세션 id 쿠키 (HttpOnly)", "kinds": ["random"], "files": ["src/session.js:8"] },
      { "place": "결제 웹훅", "protects": "결제사가 보낸 요청인지", "how": "HMAC-SHA256 서명 확인 (현재 빠져 있음, findings 참고)", "kinds": ["hash", "signature"], "files": ["src/webhook.js:12"] } ],
    "notes": ["비밀번호·세션·웹훅은 하는 일이 달라 방식도 달라요. 웹훅 비밀 키는 다른 비밀과 따로 둬서, 하나가 새도 나머지는 안전해요."] } }"#;

/// 보안 점검 지시문: 살펴볼 것과 규칙, 계층 구조도 구성요소(이어 붙이게), 프로젝트
pub fn security_prompt(history: &Value, map: Option<&Map>) -> String {
    let p = &history["project"];
    let mut s = format!(
        "이 폴더는 프로젝트 \"{}\" 의 코드 폴더예요. 코드를 읽고 보안 문제를 찾아 JSON 하나로 알려 주세요.\n\
         파일은 고치지 않아요 (읽기만). 작업 기록 도구(mcp__hudson-fleet__*)도 쓰지 않아요.\n\n\
         ## 살펴볼 것\n\
         - 비밀 값: 코드·설정·예시 파일에 박힌 키·토큰·비밀번호, 로그에 찍히는 비밀 값\n\
         - 인증·권한: 로그인·권한 검사가 빠진 주소나 화면, 남의 데이터에 닿는 길\n\
         - 입력 검사: SQL·명령·경로·HTML 에 바깥 입력이 그대로 들어가는 곳 (인젝션, 경로 넘나들기, XSS)\n\
         - 외부 명령·파일: 셸 실행, 파일 읽기·쓰기·지우기가 닿는 범위\n\
         - 네트워크 노출: 열어 둔 주소·포트, CORS, 웹훅 검증, 바깥으로 보내는 데이터\n\
         - 의존성·설정: 위험한 기본값, 꺼 둔 보안 설정, 잠금 파일에 보이는 오래된 패키지\n\
         - 데이터 보호: 개인 정보·기록의 저장 위치와 권한\n\
         - 암호화: 암호·해시·서명·열쇠·인증서·무작위 비밀 값을 쓰는 곳 (아래 \"암호화 정리\" 로)\n\n\
         ## 암호화 정리 (답의 crypto, 결과 맨 위에 보여요)\n\
         문제를 찾는 칸이 아니라 지금 모습을 정리하는 칸이에요. 문제는 findings 에 써요.\n\
         - 이 프로젝트가 암호화·해시·서명·키 교환·비밀번호에서 열쇠 만들기·인증서·무작위 비밀 값(토큰·세션 id·API 열쇠)을 쓰는 곳을 코드와 설정에서 찾아요 (직접 짠 것, 라이브러리·외부 도구를 불러 쓰는 것 모두)\n\
         - uses 는 곳마다 하나, 많아야 12개: place(쓰는 곳 20자 안팎) · protects(무엇을 지키나 한 문장) · how(코드·설정에서 확인한 실제 방식·알고리즘 이름, 모르면 \"라이브러리 기본값\" 처럼 확인한 만큼만) · kinds(symmetric·hash·public-key·signature·key-exchange·kdf·random 중에서) · files(근거 \"경로:줄\" 1~3개)\n\
         - summary 는 사용자가 실제로 다루는 것 위주로 한두 문장 (예: \"연결은 전부 ssh 하나, 기기마다 열쇠 하나, 앱은 서명 인증서 하나\")\n\
         - notes 는 방식이 여러 갈래인 까닭, 열쇠를 용도마다 나눠 쓰는 까닭, 바깥(운영체제·서비스)이 정해 바꿀 수 없는 것처럼 알아 두면 좋은 것 0~4개, 한 문장씩\n\
         - 암호를 전혀 쓰지 않으면 uses 를 비우고 summary 에 그렇게 써요\n\n\
         ## 규칙\n\
         - 코드에서 근거(파일:줄)를 찾은 것만 써요. 추측이나 일반론은 쓰지 않아요. 문제가 없으면 findings 를 비워요\n\
         - 많아야 15개, 위험한 것부터\n\
         - severity: high(바로 악용될 수 있음) · medium(조건이 맞으면 문제) · low(지키면 좋은 것)\n\
         - title 은 30자 안팎, why 는 무엇이 문제이고 어떤 일이 생길 수 있는지 쉬운 말 한두 문장, fix 는 어떻게 고치면 되는지 한두 문장\n\
         - comp 는 아래 계층 구조도 구성요소의 id (맞는 것이 없으면 빈 글), files 는 근거 \"경로:줄\" 1~3개 (이 폴더 기준)\n\
         - checked 에는 실제로 살펴본 항목 이름을, summary 에는 전체를 한 줄로\n\n\
         ## 답 형식\n\
         마지막 답은 아래 모양의 JSON 하나만 써요. 설명 글이나 코드 울타리(```)는 붙이지 않아요.\n{SEC_SHAPE}\n\n\
         ## 계층 구조도 구성요소\n",
        p["name"].as_str().unwrap_or("")
    );
    match map {
        Some(m) => {
            let comps: Vec<Value> = m
                .dev
                .layers
                .iter()
                .flat_map(|l| l.components.iter().map(move |c| json!({ "id": c.id, "name": c.name, "layer": l.name, "files": c.files })))
                .collect();
            s.push_str(&serde_json::to_string(&comps).unwrap_or_default());
        }
        None => s.push_str("(구조도를 아직 그리지 않았어요. comp 는 빈 글로)"),
    }
    s.push_str("\n\n## 프로젝트\n");
    s.push_str(&serde_json::to_string(&json!({ "name": p["name"], "done_when": p["done_when"] })).unwrap_or_default());
    s.push('\n');
    s
}

// ── 지시문 ──

/// 작업 하나를 한 줄 JSON 으로 (흐름도는 단계 제목·설명만)
fn task_line(t: &Value) -> String {
    let mut o = json!({
        "id": t["id"], "date": t["date"], "status": t["status"], "tag": t["tag"],
        "text": cut(t["text"].as_str().unwrap_or(""), 160),
    });
    if let Some(n) = t["note"].as_str().filter(|s| !s.is_empty()) {
        o["note"] = json!(cut(n, 160));
    }
    if let Some(d) = t["details"].as_array().filter(|d| !d.is_empty()) {
        o["details"] = json!(d.iter().filter_map(Value::as_str).map(|s| cut(s, 100)).collect::<Vec<_>>());
    }
    if t["flow"].is_object() {
        let f = &t["flow"];
        let steps: Vec<String> = list(f, "steps")
            .iter()
            .map(|s| cut(&format!("{}: {}", s["title"].as_str().unwrap_or(""), s["detail"].as_str().unwrap_or("")), 100))
            .collect();
        o["flow"] = json!({ "trigger": f["trigger"], "steps": steps, "outputs": f["outputs"] });
    }
    serde_json::to_string(&o).unwrap_or_default()
}

const SHAPE: &str = r#"{
  "plan": {
    "summary": "이 프로젝트가 무엇인지 한 줄",
    "groups": [
      { "id": "g-sessions", "name": "세션 보기", "desc": "묶음 설명 한 줄",
        "features": [
          { "id": "f-overview", "name": "현황 카드", "desc": "열린 세션의 상태와 하는 일을 한눈에 보여 줌", "tasks": [12, 31], "files": ["ui/fleet.js"],
            "flow": { "trigger": "현황 화면을 열 때",
                      "steps": [ { "title": "세션 목록 읽기", "detail": "열린 세션과 상태를 2초마다 묻는다", "comp": "c-api" },
                                 { "title": "카드 그리기", "detail": "상태별 색과 지금 하는 일을 보여 준다", "branch": "답을 기다리는 세션 → 주황 테두리로 맨 앞", "comp": "c-web" } ],
                      "outputs": ["세션마다 상태와 하는 일이 카드로 보임"] } }
        ] }
    ]
  },
  "dev": {
    "summary": "어떻게 만들었는지 한 줄",
    "stack": ["Rust", "axum", "SQLite"],
    "zones": [
      { "id": "z-mac", "name": "사용자 Mac", "kind": "device", "desc": "앱과 서버가 함께 도는 곳" },
      { "id": "z-ext", "name": "외부 서비스", "kind": "external" }
    ],
    "layers": [
      { "id": "l-ui", "name": "화면", "desc": "층 설명 한 줄",
        "components": [
          { "id": "c-user", "name": "사용자", "kind": "person", "desc": "앱으로 세션을 보고 일을 맡김", "files": [], "tasks": [], "features": [] },
          { "id": "c-web", "name": "웹 화면", "kind": "client", "zone": "z-mac", "tech": "HTML · JS", "desc": "앱 화면을 그림", "files": ["ui/app.js"], "tasks": [4], "features": ["f-overview"] }
        ] }
    ],
    "links": [ { "from": "c-user", "to": "c-web", "label": "사용" }, { "from": "c-web", "to": "c-api", "label": "HTTP·웹소켓" } ]
  }
}"#;

/// 구조도 지시문: 틀과 규칙, 프로젝트, 작업 기록, 지난 그림
pub fn prompt(history: &Value, prev: Option<&Map>) -> String {
    let p = &history["project"];
    let tasks = history["tasks"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let skip = tasks.len().saturating_sub(PROMPT_TASKS);
    let mut s = format!(
        "이 폴더는 프로젝트 \"{}\" 의 코드 폴더예요.\n\
         아래 작업 기록과 이 폴더의 코드를 읽고, 이 프로젝트의 기획 구조도(기능 지도)와 개발 구조도(계층 구조도)를 JSON 하나로 만들어 주세요.\n\
         코드를 읽지 않는 사람도 이 그림으로 무엇을 만들었고 어떻게 만들었는지 알 수 있어야 해요.\n\n\
         ## 읽는 법\n\
         1. `git ls-files`, README·문서, 진입점(main·라우터·화면) 순으로 전체 모양을 잡아요. 구조를 알 만큼만 읽고 파일을 다 읽지 않아요.\n\
         2. 작업 기록에서 기능을 찾아요. 작업 하나하나가 아니라 사용자가 보는 기능으로 묶어요.\n\
         3. 파일은 고치지 않아요 (읽기만). 작업 기록 도구(mcp__hudson-fleet__*)도 쓰지 않아요.\n\n\
         ## 기능 지도 (plan)\n\
         - groups: 큰 기능 묶음 3~8개. 사용자가 보는 기능으로 나눠요 (코드 폴더 기준이 아님)\n\
         - features: 묶음마다 2~8개. name 은 14자 안팎 명사구, desc 는 무엇을 하는지 쉬운 말 한 줄 (60자 안팎)\n\
         - tasks: 그 기능을 만들거나 고친 작업 번호 (아래 작업 기록의 id 만). 남은 일·멈춘 일도 넣어요. 앱이 이 번호들의 지금 상태로 색을 칠해요\n\
         - 작업 기록에는 없지만 코드에 있는 기능도 넣고 (tasks 는 빈 배열), 아직 코드가 없고 남은 일로만 있는 기능도 넣어요\n\
         - files: 그 기능의 핵심 파일 1~3개 (이 폴더 기준 상대 경로, 있는 파일만)\n\
         - flow: 그 기능이 어떻게 도는지 플로우차트. trigger 는 무엇이 시작하나(사용자 동작·요청·일정), steps 는 실제로 도는 순서 2~7개(title 14자 안팎, detail 40자 안팎, 화면 → 서버 → 저장처럼), 조건에 따라 갈리면 그 단계의 branch 에 \"조건 → 처리\", comp 는 그 단계를 맡은 계층 구조도 구성요소 id, outputs 는 사용자가 보게 되는 결과 1~3개. 작업 기록의 흐름도가 있으면 모아 기능 하나의 흐름으로 정리하고 코드로 맞는지 확인해요. 쉬운 말로 쓰고 코드 이름은 꼭 필요할 때만 괄호로. 코드가 아직 없는 기능(남은 일뿐)은 flow 를 빼요\n\n\
         ## 계층 구조도·시스템 구성도 (dev)\n\
         - layers: 위에서 아래로 3~5층. 사용자 쪽(화면)에서 시작해 저장소·바깥 서비스로 끝나요. 층 이름은 이 프로젝트에 맞게 (예: 화면 / 서버 / 핵심 로직 / 저장소·바깥)\n\
         - components: 층마다 1~6개. name 은 쉬운 이름, tech 는 기술 (예: \"Rust · axum\"), desc 는 맡은 일 한 줄, files 는 핵심 파일·폴더 1~3개, features 는 이 구성요소가 맡은 기능 id, tasks 는 이 구성요소를 만들거나 고친 작업 번호\n\
         - links: 구성요소 사이의 중요한 연결 4~15개. from 은 부르는 쪽, to 는 불리는 쪽, label 은 어떻게 잇는지 12자 안팎 (예: \"HTTP·웹소켓\", \"SQL\", \"claude -p 실행\")\n\
         - stack: 주요 기술 3~8개\n\
         - 같은 구성요소로 흔히 쓰는 시스템 구성도(C4 컨테이너 그림처럼)도 그려요. zones 는 실제로 어디서 도는지 나눈 배치 영역 2~6개예요 (예: \"사용자 Mac\", \"브라우저\", \"클라우드 서버\", \"외부 서비스\"). 사용자 쪽 → 서버 → 저장소·바깥 차례로 써요. kind 는 user·device·server·cloud·external 중 하나\n\
         - 구성요소마다 kind 와 zone 을 적어요. kind 는 person(사람·역할), client(앱·화면·브라우저), web(웹 서버), api, service(백엔드·로직), worker(백그라운드·일정), cli(명령줄 도구), db(데이터베이스), cache, queue, storage(파일·객체 저장소), external(바깥 서비스·API·다른 프로그램) 중 하나. zone 은 그 구성요소가 도는 zones 의 id (사람은 비워요)\n\
         - 이 시스템을 쓰는 사람(사용자·관리자)과 이 시스템이 부르는 바깥 시스템(결제·AI API·다른 CLI 등)도 구성요소로 넣고, 사람 → 화면처럼 쓰는 연결도 links 에 넣어요\n\n\
         ## id\n\
         - 영어 소문자·숫자·- 로 써요 (예: g-sessions, f-overview, l-server, c-api). 그림 안에서 겹치지 않게 해요\n\
         - 지난 그림이 있으면 같은 것은 지난 그림의 id 를 그대로 써요. 앱이 id 로 새로 생긴 것과 빠진 것을 보여 줘요\n\n\
         ## 답 형식\n\
         마지막 답은 아래 모양의 JSON 하나만 써요. 설명 글이나 코드 울타리(```)는 붙이지 않아요.\n{SHAPE}\n\n\
         ## 프로젝트\n",
        p["name"].as_str().unwrap_or("")
    );
    s.push_str(&serde_json::to_string(&json!({ "name": p["name"], "done_when": p["done_when"], "status": p["status"], "start": p["start"] })).unwrap_or_default());
    s.push_str(&format!("\n\n## 작업 기록 ({}개{})\n", tasks.len() - skip, if skip > 0 { format!(", 오래된 {skip}개는 뺌") } else { String::new() }));
    if tasks.is_empty() {
        s.push_str("(아직 없음. 코드만 보고 그려요)\n");
    }
    for t in &tasks[skip..] {
        s.push_str(&task_line(t));
        s.push('\n');
    }
    if let Some(m) = prev {
        s.push_str("\n## 지난 그림의 id (같은 것은 이 id 를 그대로)\n");
        let slim = json!({
            "groups": m.plan.groups.iter().map(|g| json!({ "id": g.id, "name": g.name, "features": g.features.iter().map(|f| json!({ "id": f.id, "name": f.name })).collect::<Vec<_>>() })).collect::<Vec<_>>(),
            "layers": m.dev.layers.iter().map(|l| json!({ "id": l.id, "name": l.name, "components": l.components.iter().map(|c| json!({ "id": c.id, "name": c.name })).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        });
        s.push_str(&serde_json::to_string(&slim).unwrap_or_default());
        s.push('\n');
    }
    s
}

// ── 그리기·보관 ──

pub struct Maps {
    db: Arc<Db>,
    runner: Arc<Runner>,
    lock: Mutex<()>,
}

impl Maps {
    pub fn new(db: Arc<Db>, runner: Arc<Runner>) -> Self {
        let _ = db.conn().execute_batch(
            "CREATE TABLE IF NOT EXISTS project_maps (id INTEGER PRIMARY KEY AUTOINCREMENT, project_id INT, run_id INT, state TEXT,
               model TEXT, folder TEXT, data TEXT, error TEXT, created_at INT, updated_at INT);
             CREATE INDEX IF NOT EXISTS project_maps_project ON project_maps (project_id);",
        );
        // map (구조도) · security (보안 점검). 예전 줄은 비어 있어 구조도로 본다
        let _ = db.conn().execute("ALTER TABLE project_maps ADD COLUMN kind TEXT", []);
        Self { db, runner, lock: Mutex::new(()) }
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 마지막으로 다 그린 그림 (없으면 None)
    fn latest(&self, project: i64, before: Option<i64>) -> Option<(Value, Map)> {
        let row = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, model, folder, data, created_at FROM project_maps
             WHERE project_id = ?1 AND state = 'done' AND id < ?2 AND coalesce(kind, 'map') = 'map' ORDER BY id DESC LIMIT 1",
            params![project, before.unwrap_or(i64::MAX)],
        )
        .pop()?;
        let map: Map = serde_json::from_str(row["data"].as_str().unwrap_or("")).ok()?;
        Some((row, map))
    }

    /// 그리기 시작 → {id, run_id}. 코드 폴더가 없거나 이미 그리는 중이면 오류
    pub fn draw(&self, project: i64, model: Option<&str>) -> Result<Value, String> {
        self.start(project, model, "map")
    }

    /// 보안 점검 시작 → {id, run_id}
    pub fn check(&self, project: i64, model: Option<&str>) -> Result<Value, String> {
        self.start(project, model, "security")
    }

    /// 데이터 구조(ERD) 그리기 시작 → {id, run_id}
    pub fn erd(&self, project: i64, model: Option<&str>) -> Result<Value, String> {
        self.start(project, model, "erd")
    }

    /// 마지막으로 다 그린 데이터 구조 (before 보다 앞의 것)
    fn latest_erd(&self, project: i64, before: Option<i64>) -> Option<(i64, Erd)> {
        let row = rows_json(
            &self.db.conn(),
            "SELECT id, data FROM project_maps WHERE project_id = ?1 AND kind = 'erd' AND state = 'done' AND id < ?2 ORDER BY id DESC LIMIT 1",
            params![project, before.unwrap_or(i64::MAX)],
        )
        .pop()?;
        Some((row["id"].as_i64()?, serde_json::from_str(row["data"].as_str().unwrap_or("")).ok()?))
    }

    fn start(&self, project: i64, model: Option<&str>, kind: &str) -> Result<Value, String> {
        let _g = self.guard();
        let history = self.db.project_history(project).ok_or("프로젝트를 찾지 못했어요")?;
        let folder = history["project"]["folder"].as_str().unwrap_or("").to_string();
        if folder.is_empty() || !Path::new(&folder).is_dir() {
            return Err("코드 폴더를 먼저 정해 주세요".into());
        }
        let busy = rows_json(
            &self.db.conn(),
            "SELECT run_id FROM project_maps WHERE project_id = ?1 AND state = 'running' AND coalesce(kind, 'map') = ?2",
            params![project, kind],
        );
        if busy.iter().any(|r| r["run_id"].as_i64().and_then(|id| self.db.get(id)).is_some_and(|run| run.status == "running")) {
            return Err(if kind == "security" { "이미 점검하는 중이에요" } else { "이미 그리는 중이에요" }.into());
        }
        let (agent, model_id) = model_spec(model);
        // 그림에 남길 모델 값 (화면이 이름을 보인다): Claude 는 그대로, 나머지는 "에이전트:모델"
        let model = if agent == "claude" { model_id.clone() } else { format!("{agent}:{model_id}") };
        let prev = self.latest(project, None).map(|(_, m)| m);
        let name = history["project"]["name"].as_str().unwrap_or("").to_string();
        let (job_id, job_name, job_prompt) = if kind == "security" {
            (format!("sec-{project}"), format!("보안 점검: {name}"), security_prompt(&history, prev.as_ref()))
        } else if kind == "erd" {
            let old = self.latest_erd(project, None).map(|(_, e)| e);
            (format!("erd-{project}"), format!("데이터 구조 그리기: {name}"), erd_prompt(&history, prev.as_ref(), old.as_ref()))
        } else {
            (format!("map-{project}"), format!("구조도 그리기: {name}"), prompt(&history, prev.as_ref()))
        };
        let job = Job {
            id: job_id,
            file: String::new(),
            name: cut(&job_name, 80),
            folder: folder.clone(),
            prompt: job_prompt,
            check: None,
            tools: TOOLS.iter().map(|s| s.to_string()).collect(),
            deny: DENY.iter().map(|s| s.to_string()).chain(crate::fence::deny_reads(&crate::job::home(), self.runner.data_dir())).collect(),
            model: Some(model_id.clone()),
            // Antigravity 는 모델 이름에 생각 깊이가 들어 있다
            effort: if agent == "agy" { None } else { Some("medium".into()) },
            session: None,
            timeout_secs: 20 * 60,
            retry: 0,
            artifacts: Vec::new(),
            schedule: None,
        };
        // 읽기만: 샌드박스로 어디에도 쓰지 못하게, 비밀 폴더는 읽지 못하게
        let fence = crate::fence::read_only(Path::new(&folder), &crate::job::home(), self.runner.data_dir());
        let launch = if agent == "claude" { Launch { settings: Some(fence), ..Launch::default() } } else { Launch { agent: Some(agent.to_string()), ..Launch::default() } };
        let run_id = self.runner.start_with(job, launch)?;
        let c = self.db.conn();
        c.execute(
            "INSERT INTO project_maps (project_id, run_id, state, model, folder, created_at, updated_at, kind) VALUES (?1, ?2, 'running', ?3, ?4, ?5, ?5, ?6)",
            params![project, run_id, model, folder, now(), kind],
        )
        .map_err(|e| e.to_string())?;
        Ok(json!({ "id": c.last_insert_rowid(), "run_id": run_id }))
    }

    /// 실행이 끝나면 답을 읽어 그림으로 남기거나 실패로 적는다
    fn settle(&self, run_id: i64) {
        let Some(row) = rows_json(&self.db.conn(), "SELECT id, project_id, folder, coalesce(kind, 'map') AS kind FROM project_maps WHERE run_id = ?1 AND state = 'running'", params![run_id]).pop() else {
            return;
        };
        let Some(run) = self.db.get(run_id) else { return };
        if run.status == "running" {
            return;
        }
        let id = row["id"].as_i64().unwrap_or(0);
        let project = row["project_id"].as_i64().unwrap_or(0);
        let outcome = if run.status != "success" {
            Err(match run.status.as_str() {
                "stopped" => "멈췄어요".to_string(),
                _ => format!("실행이 실패했어요: {}", run.error.clone().unwrap_or_default()),
            })
        } else if row["kind"] == "security" || row["kind"] == "erd" {
            let comps: HashSet<String> = self.latest(project, None).map(|(_, m)| m.dev.layers.iter().flat_map(|l| l.components.iter().map(|c| c.id.clone())).collect()).unwrap_or_default();
            let root = Path::new(row["folder"].as_str().unwrap_or(""));
            let v = extract(run.result.as_deref().unwrap_or(""));
            if row["kind"] == "erd" {
                v.and_then(|v| normalize_erd(&v, &comps, root)).map(|e| serde_json::to_string(&e).unwrap_or_default())
            } else {
                v.and_then(|v| normalize_security(&v, &comps, root)).map(|sec| serde_json::to_string(&sec).unwrap_or_default())
            }
        } else {
            let valid: HashSet<i64> = rows_json(&self.db.conn(), "SELECT id FROM session_tasks WHERE project_id = ?1", params![project])
                .iter()
                .filter_map(|r| r["id"].as_i64())
                .collect();
            extract(run.result.as_deref().unwrap_or(""))
                .and_then(|v| normalize(&v, &valid, Path::new(row["folder"].as_str().unwrap_or(""))))
                .map(|m| serde_json::to_string(&m).unwrap_or_default())
        };
        let (state, data, error) = match outcome {
            Ok(d) => ("done", Some(d), None),
            Err(e) => ("failed", None, Some(cut(&e, 400))),
        };
        let _ = self.db.conn().execute(
            "UPDATE project_maps SET state = ?1, data = ?2, error = ?3, updated_at = ?4 WHERE id = ?5",
            params![state, data, error, now(), id],
        );
    }

    /// 도는 그림이 끝났는지 다시 본다 (앱이 꺼진 사이 끝난 것)
    fn settle_all(&self) {
        let runs: Vec<i64> = rows_json(&self.db.conn(), "SELECT run_id FROM project_maps WHERE state = 'running'", [])
            .iter()
            .filter_map(|r| r["run_id"].as_i64())
            .collect();
        for r in runs {
            match self.db.get(r) {
                Some(_) => self.settle(r),
                None => {
                    let _ = self.db.conn().execute(
                        "UPDATE project_maps SET state = 'failed', error = '실행 기록이 없어요', updated_at = ?1 WHERE run_id = ?2 AND state = 'running'",
                        params![now(), r],
                    );
                }
            }
        }
    }

    /// 실행이 끝날 때마다 구조도 실행인지 본다 (앱 서버가 켜질 때 한 번 띄운다)
    pub async fn listen(self: Arc<Self>) {
        let mut done = self.runner.subscribe();
        let me = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _g = me.guard();
            me.settle_all();
        })
        .await;
        loop {
            let run = match done.recv().await {
                Ok(r) => Some(r),
                Err(RecvError::Lagged(_)) => None,
                Err(RecvError::Closed) => break,
            };
            let me = self.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _g = me.guard();
                match run {
                    Some(r) => me.settle(r),
                    None => me.settle_all(),
                }
            })
            .await;
        }
    }

    /// 따로 도는 것(security·erd)의 마지막 결과와 도는 중·실패: (마지막 결과 줄, {running, failed})
    fn kind_rows(&self, project: i64, kind: &str) -> (Option<Value>, Value) {
        let done = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, model, data, created_at FROM project_maps WHERE project_id = ?1 AND kind = ?2 AND state = 'done' ORDER BY id DESC LIMIT 1",
            params![project, kind],
        )
        .pop();
        let running = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, model, created_at FROM project_maps WHERE project_id = ?1 AND kind = ?2 AND state = 'running' ORDER BY id DESC LIMIT 1",
            params![project, kind],
        )
        .pop();
        let running = running.filter(|r| r["run_id"].as_i64().and_then(|id| self.db.get(id)).is_some_and(|run| run.status == "running"));
        let failed = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, error, updated_at FROM project_maps WHERE project_id = ?1 AND kind = ?2 AND state = 'failed' AND id > ?3 ORDER BY id DESC LIMIT 1",
            params![project, kind, done.as_ref().and_then(|r| r["id"].as_i64()).unwrap_or(0)],
        )
        .pop();
        (done, json!({ "running": running, "failed": failed }))
    }

    /// 결과 줄의 data 를 펴고 id·run_id·model·created_at 을 붙인다
    fn spread<T: Serialize + serde::de::DeserializeOwned>(row: &Value) -> Option<Value> {
        let x: T = serde_json::from_str(row["data"].as_str().unwrap_or("")).ok()?;
        let mut v = serde_json::to_value(&x).ok()?;
        for k in ["id", "run_id", "model", "created_at"] {
            v[k] = row[k].clone();
        }
        Some(v)
    }

    /// 마지막 보안 점검(있으면)과 도는 중·실패: {check: {id, run_id, model, created_at, summary, checked, findings} | null, running, failed}
    fn security_view(&self, project: i64) -> Value {
        let (done, mut v) = self.kind_rows(project, "security");
        v["check"] = done.as_ref().and_then(Self::spread::<Security>).unwrap_or(Value::Null);
        v
    }

    /// 마지막 데이터 구조와 도는 중·실패: {data: {id, run_id, model, created_at, summary, db, tables, new, gone} | null, running, failed}.
    /// new·gone 은 지난 데이터 구조와 견준 테이블 이름
    fn erd_view(&self, project: i64) -> Value {
        let (done, mut v) = self.kind_rows(project, "erd");
        let mut data = done.as_ref().and_then(Self::spread::<Erd>).unwrap_or(Value::Null);
        if let Some(cur) = done.as_ref().and_then(|r| serde_json::from_str::<Erd>(r["data"].as_str().unwrap_or("")).ok())
            && let Some((_, old)) = self.latest_erd(project, done.as_ref().and_then(|r| r["id"].as_i64()))
        {
            let names = |e: &Erd| e.tables.iter().map(|t| t.name.to_lowercase()).collect::<HashSet<_>>();
            let (a, b) = (names(&cur), names(&old));
            data["new"] = json!(cur.tables.iter().filter(|t| !b.contains(&t.name.to_lowercase())).map(|t| t.name.clone()).collect::<Vec<_>>());
            data["gone"] = json!(old.tables.iter().filter(|t| !a.contains(&t.name.to_lowercase())).map(|t| t.name.clone()).collect::<Vec<_>>());
        }
        v["data"] = data;
        v
    }

    /// 보안 점검에서 찾은 문제 하나를 그 프로젝트의 남은 일로 남긴다 → 작업 번호. 이미 남겼으면 그 번호.
    /// 작업은 점검한 대화(세션)에 붙여, 나중에 맡기면 그 대화를 이어 고친다
    pub fn finding_task(&self, project: i64, check: i64, finding: &str) -> Result<i64, String> {
        let _g = self.guard();
        let row = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, model, data, created_at FROM project_maps WHERE id = ?1 AND project_id = ?2 AND kind = 'security' AND state = 'done'",
            params![check, project],
        )
        .pop()
        .ok_or("그 보안 점검을 찾지 못했어요")?;
        let mut sec: Security = serde_json::from_str(row["data"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
        let f = sec.findings.iter_mut().find(|f| f.id == finding).ok_or("그 문제를 찾지 못했어요")?;
        if let Some(t) = f.task {
            return Ok(t);
        }
        let sid = row["run_id"].as_i64().and_then(|id| self.db.get(id)).and_then(|r| r.session_id).ok_or("점검한 대화를 찾지 못했어요")?;
        let sev = match f.severity.as_str() {
            "high" => "높음",
            "low" => "낮음",
            _ => "보통",
        };
        let date = crate::records::iso_utc(row["created_at"].as_i64().unwrap_or(0));
        let comp = self.latest(project, None).and_then(|(_, m)| m.dev.layers.iter().flat_map(|l| l.components.iter()).find(|c| c.id == f.comp).map(|c| c.name.clone()));
        let text = cut(&format!("보안 문제를 고친다: {}", f.title), 120);
        let id = self.db.add_task(&sid, &text, "app", Some(&json!("개발")), Some(&json!([cut(&f.why, 100), cut(&f.fix, 100)])), Some(project))?;
        let brief = format!(
            "## 왜\n보안 점검({}, {})에서 찾은 문제 — 위험도 {sev}{}\n{}\n\n## 할 일\n1. {}\n2. 고친 뒤 구조도의 [다시 점검]으로 이 문제가 나오지 않는지 확인한다\n\n## 완료 조건\n- [ ] 다시 점검에서 \"{}\" 이 나오지 않는다\n\n## 지금 상태\n시작 안 함\n\n## 참고\n- 근거: {}\n{}",
            &date[..10.min(date.len())],
            row["model"].as_str().unwrap_or(""),
            if f.category.is_empty() { String::new() } else { format!(" · {}", f.category) },
            f.why,
            f.fix,
            f.title,
            if f.files.is_empty() { "(파일 없음)".to_string() } else { f.files.join(", ") },
            comp.map(|c| format!("- 구성요소: {c}\n")).unwrap_or_default(),
        );
        self.db.web_task(&json!({ "id": id, "brief": brief }), &|_| false)?;
        f.task = Some(id);
        let _ = self.db.conn().execute(
            "UPDATE project_maps SET data = ?1, updated_at = ?2 WHERE id = ?3",
            params![serde_json::to_string(&sec).unwrap_or_default(), now(), check],
        );
        Ok(id)
    }

    /// 구조도 문서를 코드 폴더의 `docs/architecture.html` 에 쓴다 → 쓴 경로. 이 앱이 만든 표시가 없는 같은 이름 파일은 force 없이 덮어쓰지 않는다
    pub fn export_html(&self, project: i64, html: &str, force: bool) -> Result<String, String> {
        let path = self.export_path(project)?;
        if html.len() > 8 * 1024 * 1024 {
            return Err("문서가 너무 커요 (8MB 넘음)".into());
        }
        if !html.contains(EXPORT_MARK) {
            return Err("문서 모양이 맞지 않아요".into());
        }
        if let Ok(old) = std::fs::read_to_string(&path)
            && !old.contains(EXPORT_MARK)
            && !force
        {
            return Err(format!("EXISTS:{}", path.display()));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("docs 폴더를 만들지 못했어요: {e}"))?;
        }
        std::fs::write(&path, html).map_err(|e| format!("파일을 쓰지 못했어요: {e}"))?;
        Ok(path.display().to_string())
    }

    /// 내보낼 곳: 코드 폴더(정한 것, 없으면 작업한 세션의 폴더)/docs/architecture.html
    pub fn export_path(&self, project: i64) -> Result<std::path::PathBuf, String> {
        let p = rows_json(&self.db.conn(), "SELECT folder FROM projects WHERE id = ?1", params![project]).pop().ok_or("프로젝트를 찾지 못했어요")?;
        let folder = self.db.code_folder(project, p["folder"].as_str()).filter(|f| Path::new(f).is_dir()).ok_or("코드 폴더를 먼저 정해 주세요")?;
        Ok(Path::new(&folder).join("docs").join("architecture.html"))
    }

    /// 화면에 보낼 것: 프로젝트 폴더, 마지막 그림과 상자마다 상태, 새로 생긴 것·빠진 것, 도는 중·실패, 그 뒤로 바뀐 작업 수.
    /// `cols` 는 작업 번호 → Tasks 칸(todo·doing·review·stopped·done) (열린 세션이 하는 일까지 반영한 지금 상태)
    pub fn view(&self, project: i64, cols: &HashMap<i64, String>) -> Result<Value, String> {
        let p = rows_json(&self.db.conn(), "SELECT id, name, folder FROM projects WHERE id = ?1", params![project]).pop().ok_or("프로젝트를 찾지 못했어요")?;
        let effective = self.db.code_folder(project, p["folder"].as_str());
        let explicit = p["folder"].as_str().filter(|s| !s.is_empty()).map(String::from);
        let latest = self.latest(project, None);
        // 연결을 놓은 뒤 실행 상태를 본다 (DB 연결은 하나라 같은 문장 안에서 두 번 잡으면 멈춘다)
        let running = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, model, created_at FROM project_maps WHERE project_id = ?1 AND state = 'running' AND coalesce(kind, 'map') = 'map' ORDER BY id DESC LIMIT 1",
            params![project],
        )
        .pop();
        let running = running.filter(|r| r["run_id"].as_i64().and_then(|id| self.db.get(id)).is_some_and(|run| run.status == "running"));
        let failed = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, error, updated_at FROM project_maps WHERE project_id = ?1 AND state = 'failed' AND id > ?2 AND coalesce(kind, 'map') = 'map' ORDER BY id DESC LIMIT 1",
            params![project, latest.as_ref().and_then(|(r, _)| r["id"].as_i64()).unwrap_or(0)],
        )
        .pop();
        let mut out = json!({
            "project": { "id": project, "name": p["name"], "folder": explicit, "effective": effective },
            "running": running, "failed": failed, "map": null, "models": MODELS,
            "security": self.security_view(project),
            "erd": self.erd_view(project),
        });
        let Some((row, map)) = latest else { return Ok(out) };
        // 연결된 작업의 지금 상태
        let ids: Vec<i64> = map.task_ids().into_iter().collect();
        let mut tasks = serde_json::Map::new();
        if !ids.is_empty() {
            let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let c = self.db.conn();
            let mut stmt = c.prepare(&format!("SELECT id, status, text FROM session_tasks WHERE id IN ({marks})")).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(ids.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                .map_err(|e| e.to_string())?;
            for (id, status, text) in rows.flatten() {
                let col = cols.get(&id).cloned().unwrap_or_else(|| match status.as_str() {
                    "todo" => "todo".into(),
                    "stopped" => "stopped".into(),
                    "rejected" => "rejected".into(),
                    _ => "done".into(),
                });
                tasks.insert(id.to_string(), json!({ "text": text, "col": col }));
            }
        }
        let state_of = |ts: &[i64]| -> &'static str {
            let cols: Vec<&str> = ts.iter().filter_map(|t| tasks.get(&t.to_string())).filter_map(|t| t["col"].as_str()).collect();
            if cols.is_empty() {
                "none"
            } else if cols.iter().any(|c| *c == "doing" || *c == "review") {
                "doing"
            } else if cols.iter().any(|c| *c == "stopped") {
                "stopped"
            } else if cols.iter().any(|c| *c == "todo") {
                "todo"
            } else if cols.iter().any(|c| *c == "done") {
                "done"
            } else {
                "none"
            }
        };
        let mut status = serde_json::Map::new();
        for g in &map.plan.groups {
            for f in &g.features {
                status.insert(f.id.clone(), json!(state_of(&f.tasks)));
            }
        }
        for l in &map.dev.layers {
            for c in &l.components {
                status.insert(c.id.clone(), json!(state_of(&c.tasks)));
            }
        }
        // 지난 그림과 견주기
        let (fresh, gone) = match self.latest(project, row["id"].as_i64()) {
            Some((_, old)) => {
                let now_ids: HashSet<String> = map.names().into_iter().map(|(id, _)| id).collect();
                let old_names = old.names();
                let old_ids: HashSet<&String> = old_names.iter().map(|(id, _)| id).collect();
                let fresh: Vec<String> = map.names().into_iter().map(|(id, _)| id).filter(|id| !old_ids.contains(id)).collect();
                let gone: Vec<String> = old_names.iter().filter(|(id, _)| !now_ids.contains(id)).map(|(_, n)| n.clone()).collect();
                (fresh, gone)
            }
            None => (Vec::new(), Vec::new()),
        };
        let at = row["created_at"].as_i64().unwrap_or(0);
        let since: i64 = self
            .db
            .conn()
            .query_row(
                "SELECT count(*) FROM session_tasks WHERE project_id = ?1 AND updated_at >= ?2",
                params![project, iso_utc(at)],
                |r| r.get(0),
            )
            .unwrap_or(0);
        out["map"] = json!({
            "id": row["id"], "run_id": row["run_id"], "model": row["model"], "folder": row["folder"], "created_at": at,
            "plan": map.plan, "dev": map.dev, "status": status, "tasks": tasks, "new": fresh, "gone": gone, "since": since,
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn reads_model_choices() {
        assert_eq!(model_spec(None), ("claude", "sonnet".to_string()));
        assert_eq!(model_spec(Some("opus")), ("claude", "opus".to_string()));
        assert_eq!(model_spec(Some("haiku")), ("claude", "haiku".to_string()));
        assert_eq!(model_spec(Some("codex:gpt-6.2-sol")), ("codex", "gpt-6.2-sol".to_string()));
        assert_eq!(model_spec(Some("agy:gemini-4-hydrogen-high")), ("agy", "gemini-4-hydrogen-high".to_string()));
        assert_eq!(model_spec(Some("agy:--bad")), ("claude", "sonnet".to_string()), "옵션처럼 보이는 모델은 받지 않는다");
        assert_eq!(model_spec(Some("codex:a b")), ("claude", "sonnet".to_string()));
        assert_eq!(model_spec(Some("gpt-x")), ("claude", "sonnet".to_string()));
    }

    use super::*;
    use std::time::Duration;

    fn sample(f_tasks: Value) -> Value {
        json!({
            "plan": { "summary": "  할 일   앱 ", "groups": [
                { "id": "G Sessions!", "name": "세션", "features": [
                    { "id": "f-a", "name": "목록", "desc": "보기", "tasks": f_tasks, "files": ["src/a.rs:12", "./src/a.rs", "../x", "/etc/passwd", "nope.rs"],
                      "flow": { "trigger": "목록을 열 때", "outputs": "목록이 보임", "steps": [
                          { "title": "읽기", "detail": "DB 에서", "comp": "c-core" },
                          { "title": "", "detail": "제목 없는 단계는 뺀다" },
                          { "title": "그리기", "branch": "비었음 → 안내 글", "comp": "c-없음" } ] } },
                    { "id": "f-a", "name": "겹친 id", "tasks": [], "flow": { "steps": [ { "title": "하나뿐" } ] } },
                    { "name": "" }
                ] },
                { "name": "", "features": [] }
            ] },
            "dev": { "stack": ["Rust", ""], "zones": [ { "id": "z-mac", "name": "사용자 Mac", "kind": "device" }, { "name": "" }, { "id": "z-mac", "name": "겹친 id", "kind": "우주" } ], "layers": [
                { "id": "l-ui", "name": "화면", "components": [ { "id": "c-ui", "name": "웹", "kind": "Frontend", "zone": "z-mac", "features": ["f-a", "f-없음"], "files": ["src"] } ] },
                { "id": "l-core", "name": "핵심", "components": [ { "id": "c-core", "name": "로직", "kind": "로봇", "zone": "z-없음", "tasks": [1] } ] }
            ], "links": [
                { "from": "c-ui", "to": "c-core", "label": "부름" }, { "from": "c-ui", "to": "c-core", "label": "또" },
                { "from": "c-ui", "to": "c-x" }, { "from": "c-ui", "to": "c-ui" }
            ] }
        })
    }

    #[test]
    fn reads_and_tidies_the_answer() {
        let root = std::env::temp_dir().join(format!("fleet-maps-norm-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "x").unwrap();
        let valid: HashSet<i64> = [1, 2, 3].into();
        let text = format!("다 봤어요.\n```json\n{}\n```", sample(json!([1, "#2", "9", 1])));
        let m = normalize(&extract(&text).unwrap(), &valid, &root).unwrap();
        assert_eq!(m.plan.summary, "할 일 앱");
        assert_eq!(m.plan.groups.len(), 1, "이름 없는 묶음은 뺀다");
        let g = &m.plan.groups[0];
        assert_eq!(g.id, "g-sessions");
        assert_eq!(g.features.len(), 2, "이름 없는 기능은 뺀다");
        assert_eq!(g.features[0].tasks, vec![1, 2], "없는 작업·겹친 번호는 뺀다");
        assert_eq!(g.features[0].files, vec!["src/a.rs".to_string()], "줄 번호를 떼고 폴더 밖·없는 파일은 뺀다");
        assert_ne!(g.features[1].id, "f-a", "겹친 id 는 새로");
        let fl = g.features[0].flow.as_ref().expect("플로우차트");
        assert_eq!((fl.trigger.as_str(), fl.outputs.clone()), ("목록을 열 때", vec!["목록이 보임".to_string()]));
        assert_eq!(fl.steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), vec!["읽기", "그리기"], "제목 없는 단계는 뺀다");
        assert_eq!((fl.steps[0].comp.as_str(), fl.steps[1].comp.as_str()), ("c-core", ""), "없는 구성요소는 지운다");
        assert_eq!(fl.steps[1].branch, "비었음 → 안내 글");
        assert!(g.features[1].flow.is_none(), "단계가 하나뿐이면 플로우차트 없음");
        assert_eq!(m.dev.stack, vec!["Rust".to_string()]);
        assert_eq!(m.dev.layers[0].components[0].features, vec!["f-a".to_string()], "없는 기능 id 는 뺀다");
        assert_eq!(m.dev.layers[0].components[0].files, vec!["src".to_string()]);
        assert_eq!(m.dev.links.len(), 1, "겹친 연결·없는 상자·자기 자신은 뺀다");
        assert_eq!(m.dev.zones.len(), 2, "이름 없는 영역은 뺀다");
        assert_eq!((m.dev.zones[0].id.as_str(), m.dev.zones[0].kind.as_str()), ("z-mac", "device"));
        assert!(m.dev.zones[1].id.starts_with("z-") && m.dev.zones[1].id != "z-mac" && m.dev.zones[1].kind.is_empty(), "겹친 id 는 새로, 모르는 종류는 비운다");
        assert_eq!((m.dev.layers[0].components[0].kind.as_str(), m.dev.layers[0].components[0].zone.as_str()), ("client", "z-mac"), "비슷한 말(frontend)도 종류로");
        assert_eq!((m.dev.layers[1].components[0].kind.as_str(), m.dev.layers[1].components[0].zone.as_str()), ("", ""), "모르는 종류·없는 영역은 비운다");
        assert!(extract("JSON 없음").is_err());
        assert!(normalize(&json!({ "plan": { "groups": [] }, "dev": {} }), &valid, &root).is_err(), "빈 그림은 오류");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tidies_the_erd_answer() {
        let root = std::env::temp_dir().join(format!("fleet-maps-erd-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/db.rs"), "x").unwrap();
        let comps: HashSet<String> = ["c-core".to_string()].into();
        let raw = json!({ "summary": "기록 DB", "db": "SQLite", "tables": [
            { "id": "t-jobs", "name": "jobs", "files": ["src/db.rs:10", "nope.rs:1"], "comps": ["c-core", "c-없음"], "columns": [
                { "name": "id", "type": "TEXT", "pk": true, "null": true }, { "name": "name", "type": "TEXT" } ] },
            { "name": "runs", "columns": [
                { "name": "id", "type": "INTEGER", "pk": "true" },
                { "name": "job_id", "type": "TEXT", "fk": "jobs.id", "declared": false },
                { "name": "job2", "fk": "\"main\".\"JOBS\"(id)" },
                { "name": "owner", "fk": "jobs" },
                { "name": "lost", "fk": "users.id" },
                { "name": "id", "type": "겹친 컬럼" },
                { "name": "parent", "fk": { "table": "runs", "column": "id" }, "null": true, "unique": 1 } ] },
            { "name": "JOBS", "columns": [] },
            { "name": "", "columns": [] }
        ] });
        let e = normalize_erd(&raw, &comps, &root).unwrap();
        assert_eq!((e.summary.as_str(), e.db.as_str(), e.tables.len()), ("기록 DB", "SQLite", 2), "이름 겹친·빈 테이블은 뺀다");
        let jobs = &e.tables[0];
        assert_eq!(jobs.files, vec!["src/db.rs:10".to_string()]);
        assert_eq!(jobs.comps, vec!["c-core".to_string()], "없는 구성요소는 뺀다");
        assert!(jobs.columns[0].pk && !jobs.columns[0].null, "기본 키는 NULL 아님");
        let runs = &e.tables[1];
        assert_eq!(runs.id, "runs", "id 가 없으면 이름으로");
        assert_eq!(runs.columns.len(), 6, "겹친 컬럼은 뺀다");
        let col = |n: &str| runs.columns.iter().find(|c| c.name == n).unwrap();
        assert!(col("id").pk, "\"true\" 도 받는다");
        assert_eq!((col("job_id").fk.as_str(), col("job_id").declared), ("jobs.id", false));
        assert_eq!((col("job2").fk.as_str(), col("job2").declared), ("jobs.id", true), "스키마·따옴표·괄호·대소문자를 맞춘다");
        assert_eq!(col("owner").fk, "jobs.id", "테이블만 적으면 그 기본 키");
        assert_eq!(col("lost").fk, "", "없는 테이블은 지운다");
        assert!(col("parent").fk == "runs.id" && col("parent").null && col("parent").unique, "자기 참조·객체 모양");
        assert!(normalize_erd(&json!({ "summary": "DB 없음 — 설정 파일에만 저장", "tables": [] }), &comps, &root).unwrap().tables.is_empty(), "DB 가 없으면 빈 채로");
        assert!(normalize_erd(&json!({ "plan": {} }), &comps, &root).is_err());
        let p = erd_prompt(&json!({ "project": { "name": "앱" } }), None, Some(&e));
        assert!(p.contains("CREATE TABLE") && p.contains("\"t-jobs\"") && p.contains("comps 는 빈 배열로"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prompt_carries_tasks_and_previous_ids() {
        let history = json!({
            "project": { "name": "할 일 앱", "done_when": "앱스토어에 낸다" },
            "tasks": [ { "id": 7, "date": "2026-12-01", "status": "done", "tag": "개발", "text": "마감일 정렬",
                         "flow": { "trigger": "목록 열기", "steps": [ { "title": "정렬", "detail": "마감일 순" } ], "outputs": ["순서대로 보임"] } } ]
        });
        let prev = Map { plan: Plan { summary: String::new(), groups: vec![Group { id: "g-old".into(), name: "옛 묶음".into(), ..Default::default() }] }, ..Default::default() };
        let p = prompt(&history, Some(&prev));
        for want in ["프로젝트 \"할 일 앱\"", "\"id\":7", "정렬: 마감일 순", "앱스토어에 낸다", "## 지난 그림", "\"g-old\"", "코드 울타리", "- flow: 그 기능이 어떻게 도는지"] {
            assert!(p.contains(want), "{want} 없음");
        }
        assert!(!prompt(&history, None).contains("## 지난 그림"));
    }

    /// 가짜 claude: 지시문을 남기고, 구조도 JSON 을 마지막 답으로 낸다 (두 번째부터는 기능 하나를 바꿈)
    const FAKE: &str = r#"#!/bin/sh
d="$(dirname "$0")"
p=$(cat)
n=$(ls "$d/calls" 2>/dev/null | wc -l | tr -d ' ')
mkdir -p "$d/calls"
printf '%s\n' "$*" "$p" > "$d/calls/$n.log"
echo '{"type":"system","subtype":"init","session_id":"map'$$'","model":"fake"}'
if [ "$n" = "0" ]; then f='{\"id\":\"f-sort\",\"name\":\"마감일 정렬\",\"tasks\":[TASK]}'; else f='{\"id\":\"f-repeat\",\"name\":\"반복 일정\",\"tasks\":[]}'; fi
r='{\"plan\":{\"summary\":\"할 일 앱\",\"groups\":[{\"id\":\"g-todo\",\"name\":\"할 일\",\"features\":['"$f"']}]},\"dev\":{\"layers\":[{\"id\":\"l-ui\",\"name\":\"화면\",\"components\":[{\"id\":\"c-ui\",\"name\":\"목록 화면\",\"tasks\":[TASK]}]}]}}'
printf '{"type":"result","subtype":"success","is_error":false,"result":"%s","total_cost_usd":0}\n' "$r"
"#;

    #[test]
    fn reads_security_answer() {
        let root = std::env::temp_dir().join(format!("fleet-maps-sec-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/hook.js"), "x").unwrap();
        let comps: HashSet<String> = ["c-api".to_string()].into();
        let raw = json!({ "summary": "높음 1", "checked": ["비밀 값", ""], "findings": [
            { "id": "s-low", "title": "로그 수준", "severity": "info", "files": ["src/hook.js"] },
            { "id": "s-hook", "title": "웹훅 서명 없음", "severity": "Critical", "category": "인증·권한", "comp": "c-api",
              "files": ["src/hook.js:12", "nope.js:3", "/etc/passwd:1"], "why": "가짜 요청", "fix": "서명 검사" },
            { "id": "s-mid", "title": "CORS 넓음", "severity": "뭐지", "comp": "c-없음" },
            { "title": "" } ],
            "crypto": { "summary": "연결은 ssh 하나", "uses": [
                { "place": "원격 연결", "protects": "오가는 글자", "how": "mlkem768x25519 · Ed25519 · AES-GCM", "kinds": ["키 교환", "signature", "AES", "모름", "kex"], "files": ["src/hook.js:3", "nope.js:1"] },
                { "place": "", "how": "빈 곳" } ], "notes": ["열쇠는 용도마다 따로", "  "] } });
        let sec = normalize_security(&raw, &comps, &root).unwrap();
        assert_eq!(sec.checked, vec!["비밀 값".to_string()]);
        assert_eq!(sec.findings.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), vec!["s-hook", "s-mid", "s-low"], "위험한 것부터");
        let hook = &sec.findings[0];
        assert_eq!((hook.severity.as_str(), hook.comp.as_str()), ("high", "c-api"));
        assert_eq!(hook.files, vec!["src/hook.js:12".to_string()], "줄 번호는 남기고 없는·밖의 파일은 뺀다");
        assert_eq!((sec.findings[1].severity.as_str(), sec.findings[1].comp.as_str()), ("medium", ""), "모르는 위험도는 보통, 없는 구성요소는 지움");
        assert_eq!(sec.findings[2].severity, "low");
        assert_eq!(sec.crypto.summary, "연결은 ssh 하나");
        assert_eq!(sec.crypto.uses.len(), 1, "쓰는 곳이 빈 줄은 뺀다");
        let u = &sec.crypto.uses[0];
        assert_eq!(u.kinds, vec!["key-exchange".to_string(), "signature".into(), "symmetric".into()], "종류는 고정 이름으로, 모르는 것·겹친 것은 뺀다");
        assert_eq!(u.files, vec!["src/hook.js:3".to_string()]);
        assert_eq!(sec.crypto.notes, vec!["열쇠는 용도마다 따로".to_string()]);
        let none = normalize_security(&json!({ "summary": "문제 없음", "findings": [] }), &comps, &root).unwrap();
        assert!(none.findings.is_empty() && none.crypto.uses.is_empty(), "문제가 없어도, 암호화 정리가 없어도 된다");
        let old: Security = serde_json::from_str(r#"{"summary":"예전","checked":[],"findings":[]}"#).unwrap();
        assert!(old.crypto.summary.is_empty(), "암호화 정리가 없던 예전 점검도 읽힌다");
        assert!(normalize_security(&json!({ "plan": {} }), &comps, &root).is_err());
        let m = Map { dev: Dev { layers: vec![Layer { id: "l".into(), name: "서버".into(), components: vec![Comp { id: "c-api".into(), name: "API".into(), ..Default::default() }], ..Default::default() }], ..Default::default() }, ..Default::default() };
        let p = security_prompt(&json!({ "project": { "name": "가게" } }), Some(&m));
        for want in ["프로젝트 \"가게\"", "\"c-api\"", "근거(파일:줄)", "비밀 값", "암호화 정리", "\"crypto\""] {
            assert!(p.contains(want), "{want} 없음");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 가짜 claude (보안 점검): 세션 id 와 함께 보안 점검 JSON 을 낸다
    const SEC_FAKE: &str = r#"#!/bin/sh
p=$(cat)
echo '{"type":"system","subtype":"init","session_id":"22222222-3333-4444-5555-666666666666","model":"fake"}'
r='{\"summary\":\"높음 1\",\"checked\":[\"인증·권한\"],\"findings\":[{\"id\":\"s-open\",\"title\":\"주소에 권한 검사 없음\",\"severity\":\"high\",\"category\":\"인증·권한\",\"files\":[\"app.js:3\"],\"why\":\"누구나 지움\",\"fix\":\"권한을 본다\"}]}'
printf '{"type":"result","subtype":"success","is_error":false,"result":"%s","total_cost_usd":0}\n' "$r"
"#;

    #[tokio::test]
    async fn checks_security_and_leaves_tasks() {
        let dir = std::env::temp_dir().join(format!("fleet-maps-secrun-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("app.js"), "x").unwrap();
        let work = work.canonicalize().unwrap();
        let db = Arc::new(Db::open(&dir.join("fleet.db")).unwrap());
        db.save_project(&json!({ "name": "가게", "done_when": "연다", "folder": work.to_string_lossy() })).unwrap();
        let pid: i64 = db.conn().query_row("SELECT max(id) FROM projects", [], |r| r.get(0)).unwrap();
        let fake = dir.join("fake-claude");
        std::fs::write(&fake, SEC_FAKE).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let runner = Arc::new(Runner::with_claude(db.clone(), dir.clone(), fake.to_string_lossy().into_owned()));
        let maps = Arc::new(Maps::new(db.clone(), runner));
        tokio::spawn(maps.clone().listen());
        maps.check(pid, None).unwrap();
        until("보안 점검", || maps.view(pid, &HashMap::new()).unwrap()["security"]["check"].is_object()).await;
        let v = maps.view(pid, &HashMap::new()).unwrap();
        assert!(v["map"].is_null(), "보안 점검은 구조도로 보지 않는다");
        let c = &v["security"]["check"];
        assert_eq!((c["summary"].as_str(), c["findings"][0]["severity"].as_str()), (Some("높음 1"), Some("high")));
        assert_eq!(c["findings"][0]["files"], json!(["app.js:3"]));
        let check = c["id"].as_i64().unwrap();
        let task = maps.finding_task(pid, check, "s-open").unwrap();
        assert_eq!(maps.finding_task(pid, check, "s-open").unwrap(), task, "두 번 눌러도 한 번만");
        assert_eq!(maps.view(pid, &HashMap::new()).unwrap()["security"]["check"]["findings"][0]["task"], task);
        let (text, sid, brief, proj): (String, String, String, i64) = db
            .conn()
            .query_row("SELECT text, sid, brief, project_id FROM session_tasks WHERE id = ?1", params![task], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap();
        assert_eq!((text.as_str(), sid.as_str(), proj), ("보안 문제를 고친다: 주소에 권한 검사 없음", "22222222-3333-4444-5555-666666666666", pid));
        for want in ["## 왜", "위험도 높음 · 인증·권한", "1. 권한을 본다", "근거: app.js:3"] {
            assert!(brief.contains(want), "{want} 없음: {brief}");
        }
        assert!(maps.finding_task(pid, check, "s-없음").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what} 을(를) 기다리다 시간이 다 됨");
    }

    #[tokio::test]
    async fn draws_keeps_and_compares() {
        let dir = std::env::temp_dir().join(format!("fleet-maps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let work = work.canonicalize().unwrap();
        let db = Arc::new(Db::open(&dir.join("fleet.db")).unwrap());
        db.save_project(&json!({ "name": "할 일 앱", "done_when": "낸다" })).unwrap();
        let pid: i64 = db.conn().query_row("SELECT max(id) FROM projects", [], |r| r.get(0)).unwrap();
        let task = db.add_task("11111111-2222-3333-4444-555555555555", "마감일 순으로 정렬한다", "agent", None, None, Some(pid)).unwrap();
        let fake = dir.join("fake-claude");
        std::fs::write(&fake, FAKE.replace("TASK", &task.to_string())).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let runner = Arc::new(Runner::with_claude(db.clone(), dir.clone(), fake.to_string_lossy().into_owned()));
        let maps = Arc::new(Maps::new(db.clone(), runner));
        tokio::spawn(maps.clone().listen());

        assert_eq!(maps.draw(pid, None).unwrap_err(), "코드 폴더를 먼저 정해 주세요");
        db.save_project(&json!({ "id": pid, "folder": work.to_string_lossy() })).unwrap();
        let v = maps.view(pid, &HashMap::new()).unwrap();
        assert_eq!(v["project"]["folder"], json!(work.to_string_lossy()));
        assert!(v["map"].is_null());

        let first = maps.draw(pid, Some("opus")).unwrap();
        until("첫 그림", || maps.view(pid, &HashMap::new()).unwrap()["map"].is_object()).await;
        let call = std::fs::read_to_string(dir.join("calls/0.log")).unwrap();
        for want in ["--model opus", "--allowedTools", "마감일 순으로 정렬한다", "기능 지도"] {
            assert!(call.contains(want), "{want} 없음: {}", &call[..call.len().min(400)]);
        }
        assert!(call.contains("Edit") && call.contains("--disallowedTools"), "고치기는 막는다");
        let v = maps.view(pid, &HashMap::from([(task, "doing".to_string())])).unwrap();
        let m = &v["map"];
        assert_eq!(m["run_id"], first["run_id"]);
        assert_eq!(m["model"], "opus");
        assert_eq!(m["plan"]["groups"][0]["features"][0]["tasks"], json!([task]));
        assert_eq!(m["status"]["f-sort"], "doing", "상태는 작업의 지금 칸으로");
        assert_eq!(m["status"]["c-ui"], "doing");
        assert_eq!(m["tasks"][task.to_string()]["text"], "마감일 순으로 정렬한다");
        assert_eq!(maps.view(pid, &HashMap::new()).unwrap()["map"]["status"]["f-sort"], "todo", "칸을 모르면 작업 상태로");
        assert_eq!(m["new"], json!([]), "처음 그림은 견줄 것이 없음");

        // 다시 그리기: 지난 그림을 지시문에 넣고, 바뀐 것을 알려 준다
        maps.draw(pid, None).unwrap();
        until("두 번째 그림", || maps.view(pid, &HashMap::new()).unwrap()["map"]["new"].as_array().is_some_and(|a| !a.is_empty())).await;
        let call = std::fs::read_to_string(dir.join("calls/1.log")).unwrap();
        assert!(call.contains("--model sonnet") && call.contains("## 지난 그림") && call.contains("\"f-sort\""));
        let m = maps.view(pid, &HashMap::new()).unwrap()["map"].clone();
        assert_eq!(m["new"], json!(["f-repeat"]));
        assert_eq!(m["gone"], json!(["마감일 정렬"]));
        assert_eq!(m["status"]["f-repeat"], "none", "작업이 없는 기능");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
