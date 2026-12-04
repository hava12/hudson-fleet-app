//! 프로젝트 구조도: 기능 지도(기획)와 계층 구조도(개발)를 한 번에 그린다.
//!
//! - [구조도 그리기]: 프로젝트 코드 폴더에서 읽기 전용 `claude -p` 를 돌린다 (Job id `map-<프로젝트>`, 진행 기록은 Job 화면과 같다).
//!   지시문에는 정해 둔 틀, 그 프로젝트의 작업 기록, 지난 그림(같은 것은 같은 id 를 쓰게)을 넣는다.
//! - 마지막 답의 JSON 을 검사해 고친 뒤(길이·개수 제한, 없는 작업 번호·파일·연결은 뺌, id 는 겹치지 않게) `project_maps` 에 남긴다.
//! - 그림의 상태 색은 저장하지 않고 볼 때마다 연결된 작업의 지금 상태로 정한다 (다시 그리지 않아도 작업이 끝나면 색이 바뀐다).
//! - 지난 그림과 id 를 견줘 새로 생긴 것과 빠진 것을 알려 준다.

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

pub const MODELS: &[&str] = &["sonnet", "opus"];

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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub label: String,
}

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
    };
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
    "layers": [
      { "id": "l-ui", "name": "화면", "desc": "층 설명 한 줄",
        "components": [
          { "id": "c-web", "name": "웹 화면", "tech": "HTML · JS", "desc": "앱 화면을 그림", "files": ["ui/app.js"], "tasks": [4], "features": ["f-overview"] }
        ] }
    ],
    "links": [ { "from": "c-web", "to": "c-api", "label": "HTTP" } ]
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
         ## 계층 구조도 (dev)\n\
         - layers: 위에서 아래로 3~5층. 사용자 쪽(화면)에서 시작해 저장소·바깥 서비스로 끝나요. 층 이름은 이 프로젝트에 맞게 (예: 화면 / 서버 / 핵심 로직 / 저장소·바깥)\n\
         - components: 층마다 1~6개. name 은 쉬운 이름, tech 는 기술 (예: \"Rust · axum\"), desc 는 맡은 일 한 줄, files 는 핵심 파일·폴더 1~3개, features 는 이 구성요소가 맡은 기능 id, tasks 는 이 구성요소를 만들거나 고친 작업 번호\n\
         - links: 구성요소 사이의 중요한 연결 4~15개. from 은 부르는 쪽, to 는 불리는 쪽, label 은 어떻게 잇는지 12자 안팎 (예: \"HTTP·웹소켓\", \"SQL\", \"claude -p 실행\")\n\
         - stack: 주요 기술 3~8개\n\n\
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
             WHERE project_id = ?1 AND state = 'done' AND id < ?2 ORDER BY id DESC LIMIT 1",
            params![project, before.unwrap_or(i64::MAX)],
        )
        .pop()?;
        let map: Map = serde_json::from_str(row["data"].as_str().unwrap_or("")).ok()?;
        Some((row, map))
    }

    /// 그리기 시작 → {id, run_id}. 코드 폴더가 없거나 이미 그리는 중이면 오류
    pub fn draw(&self, project: i64, model: Option<&str>) -> Result<Value, String> {
        let _g = self.guard();
        let history = self.db.project_history(project).ok_or("프로젝트를 찾지 못했어요")?;
        let folder = history["project"]["folder"].as_str().unwrap_or("").to_string();
        if folder.is_empty() || !Path::new(&folder).is_dir() {
            return Err("코드 폴더를 먼저 정해 주세요".into());
        }
        let busy = rows_json(&self.db.conn(), "SELECT run_id FROM project_maps WHERE project_id = ?1 AND state = 'running'", params![project]);
        if busy.iter().any(|r| r["run_id"].as_i64().and_then(|id| self.db.get(id)).is_some_and(|run| run.status == "running")) {
            return Err("이미 그리는 중이에요".into());
        }
        let model = model.filter(|m| MODELS.contains(m)).unwrap_or("sonnet").to_string();
        let prev = self.latest(project, None).map(|(_, m)| m);
        let name = history["project"]["name"].as_str().unwrap_or("").to_string();
        let job = Job {
            id: format!("map-{project}"),
            file: String::new(),
            name: cut(&format!("구조도 그리기: {name}"), 80),
            folder: folder.clone(),
            prompt: prompt(&history, prev.as_ref()),
            check: None,
            tools: TOOLS.iter().map(|s| s.to_string()).collect(),
            deny: DENY.iter().map(|s| s.to_string()).collect(),
            model: Some(model.clone()),
            effort: Some("medium".into()),
            session: None,
            timeout_secs: 20 * 60,
            retry: 0,
            artifacts: Vec::new(),
            schedule: None,
        };
        let run_id = self.runner.start_with(job, Launch::default())?;
        let c = self.db.conn();
        c.execute(
            "INSERT INTO project_maps (project_id, run_id, state, model, folder, created_at, updated_at) VALUES (?1, ?2, 'running', ?3, ?4, ?5, ?5)",
            params![project, run_id, model, folder, now()],
        )
        .map_err(|e| e.to_string())?;
        Ok(json!({ "id": c.last_insert_rowid(), "run_id": run_id }))
    }

    /// 실행이 끝나면 답을 읽어 그림으로 남기거나 실패로 적는다
    fn settle(&self, run_id: i64) {
        let Some(row) = rows_json(&self.db.conn(), "SELECT id, project_id, folder FROM project_maps WHERE run_id = ?1 AND state = 'running'", params![run_id]).pop() else {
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
        } else {
            let valid: HashSet<i64> = rows_json(&self.db.conn(), "SELECT id FROM session_tasks WHERE project_id = ?1", params![project])
                .iter()
                .filter_map(|r| r["id"].as_i64())
                .collect();
            extract(run.result.as_deref().unwrap_or("")).and_then(|v| normalize(&v, &valid, Path::new(row["folder"].as_str().unwrap_or(""))))
        };
        let (state, data, error) = match outcome {
            Ok(m) => ("done", serde_json::to_string(&m).ok(), None),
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
            "SELECT id, run_id, model, created_at FROM project_maps WHERE project_id = ?1 AND state = 'running' ORDER BY id DESC LIMIT 1",
            params![project],
        )
        .pop();
        let running = running.filter(|r| r["run_id"].as_i64().and_then(|id| self.db.get(id)).is_some_and(|run| run.status == "running"));
        let failed = rows_json(
            &self.db.conn(),
            "SELECT id, run_id, error, updated_at FROM project_maps WHERE project_id = ?1 AND state = 'failed' AND id > ?2 ORDER BY id DESC LIMIT 1",
            params![project, latest.as_ref().and_then(|(r, _)| r["id"].as_i64()).unwrap_or(0)],
        )
        .pop();
        let mut out = json!({
            "project": { "id": project, "name": p["name"], "folder": explicit, "effective": effective },
            "running": running, "failed": failed, "map": null, "models": MODELS,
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
            "dev": { "stack": ["Rust", ""], "layers": [
                { "id": "l-ui", "name": "화면", "components": [ { "id": "c-ui", "name": "웹", "features": ["f-a", "f-없음"], "files": ["src"] } ] },
                { "id": "l-core", "name": "핵심", "components": [ { "id": "c-core", "name": "로직", "tasks": [1] } ] }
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
        assert!(extract("JSON 없음").is_err());
        assert!(normalize(&json!({ "plan": { "groups": [] }, "dev": {} }), &valid, &root).is_err(), "빈 그림은 오류");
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
