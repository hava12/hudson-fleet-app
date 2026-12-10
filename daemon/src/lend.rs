//! 다른 Mac 에 도우미 빌려주기 (#468): 연결한 다른 Mac 의 세션이 이 Mac 의 세션·프리셋을 도우미로 쓴다.
//!
//! - 이 Mac 의 설정(기록 폴더 lend.json)에서 켜야 받는다 (기본 꺼짐). 켜는 것은 이 Mac 에서만 (원격용 값으로는 못 바꿈)
//! - `GET /api/helper/lend`: 빌려줄 수 있는 것 (프리셋 · 열린 앱 터미널 세션). 꺼져 있으면 {on: false}
//! - `POST /api/helper/lend/ask`: 부탁 받기 → 이 Mac 에 연결(from = 부탁한 Mac 이름)을 만들고 이 Mac 의 도우미 기계(helper::step)가
//!   도우미를 띄우고·보내고·답을 모은다. 부탁한 Mac 은 `GET /api/helper/lend/ask?id=` 로 진행·답을, `/api/helper/image` 로 그림을 가져간다
//! - 한 번에 많아야 LIMIT 개, 부탁 글은 많아야 MAX_CHARS 자. 받은 부탁은 설정 화면의 기록에 보인다
//! - 프리셋으로 띄우는 도우미는 정해 둔 폴더(기본 ~/hudson-fleet-helpers)에서 돈다. 30분 쉬면 닫는다 (helper::tree_tick)

use super::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// 한 번에 받는 다른 Mac 의 부탁 수
pub const LIMIT: usize = 3;
/// 부탁 글 길이
pub const MAX_CHARS: usize = 20_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LendCfg {
    /// 다른 Mac 이 이 Mac 의 세션·프리셋을 도우미로 쓰기
    #[serde(default)]
    pub on: bool,
    /// 프리셋으로 띄우는 도우미가 일할 폴더 (없으면 ~/hudson-fleet-helpers)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("lend.json")
}

pub fn load(data_dir: &Path) -> LendCfg {
    std::fs::read_to_string(file(data_dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(data_dir: &Path, cfg: &LendCfg) -> Result<(), String> {
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(file(data_dir), text).map_err(|e| format!("설정을 적지 못했어요: {e}"))
}

pub fn default_folder() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("hudson-fleet-helpers")
}

/// 빌려준 도우미가 일할 폴더 (없으면 만든다)
pub fn folder(data_dir: &Path) -> Result<String, String> {
    let cfg = load(data_dir);
    let dir = cfg.folder.filter(|f| !f.trim().is_empty()).map(|f| fleet_core::job::expand(&f)).unwrap_or_else(default_folder);
    std::fs::create_dir_all(&dir).map_err(|e| format!("도우미 폴더 {} 를 만들지 못했어요: {e}", dir.display()))?;
    Ok(dir.to_string_lossy().to_string())
}

const OFF: &str = "이 Mac 은 다른 Mac 이 도우미로 쓰기를 허용하지 않았어요 (그 Mac 의 설정 → 다른 컴퓨터에서 켤 수 있어요)";

/// 빌려줄 수 있는 것: 프리셋과 열린 앱 터미널 세션 (Claude Code·Codex·Antigravity)
pub fn offer(st: &AppState) -> Value {
    let cfg = load(&st.data_dir);
    if !cfg.on {
        return json!({ "on": false, "name": super::remote::computer_name(), "error": OFF });
    }
    let presets: Vec<Value> = st
        .presets
        .list()
        .into_iter()
        .map(|p| json!({ "id": p.id, "name": p.name, "agent": p.agent, "model": p.model, "mode": p.mode, "desc": p.desc, "helpers": p.helpers.len() }))
        .collect();
    let sessions: Vec<Value> = st
        .terms
        .list()
        .into_iter()
        .filter(|t| t.alive && matches!(t.agent.as_str(), "claude" | "codex" | "agy"))
        .filter_map(|t| {
            let sid = t.sid.clone()?;
            let title = super::session_title(st, &sid);
            let folder = t.folder.replace(&std::env::var("HOME").unwrap_or_default(), "~");
            Some(json!({ "sid": sid, "agent": t.agent, "title": if title.is_empty() { t.title.clone() } else { title }, "folder": folder }))
        })
        .collect();
    json!({ "on": true, "name": super::remote::computer_name(), "presets": presets, "sessions": sessions })
}

#[derive(Deserialize)]
pub struct LendAsk {
    /// 부탁한 Mac 의 세션 id
    pub owner: String,
    #[serde(default)]
    pub owner_title: String,
    /// 부탁한 Mac 이름
    #[serde(default)]
    pub from: String,
    pub role: String,
    /// 이 Mac 의 열린 세션 (있으면 그 세션에)
    #[serde(default)]
    pub sid: Option<String>,
    /// 이 Mac 의 프리셋 (꺼져 있으면 이걸로 띄움)
    #[serde(default)]
    pub preset: Option<String>,
    pub message: String,
    #[serde(default)]
    pub fresh: bool,
    #[serde(default)]
    pub wait_min: Option<u32>,
}

/// 부탁 받기 → {id}
pub fn ask(st: &AppState, b: LendAsk) -> Result<Value, String> {
    if !load(&st.data_dir).on {
        return Err(OFF.into());
    }
    let message = b.message.trim();
    if message.is_empty() {
        return Err("부탁할 말이 비어 있어요".into());
    }
    if message.chars().count() > MAX_CHARS {
        return Err(format!("부탁 글이 너무 길어요 ({MAX_CHARS}자까지)"));
    }
    let busy = st.helpers.lent_asks().iter().filter(|(a, _)| a.active()).count();
    if busy >= LIMIT {
        return Err(format!("이 Mac 이 이미 다른 Mac 의 부탁을 {LIMIT}개 하고 있어요. 끝난 뒤에 다시 부탁해 주세요"));
    }
    let from: String = b.from.trim().chars().take(40).collect();
    let from = if from.is_empty() { "다른 Mac".to_string() } else { from };
    let sid = b.sid.filter(|s| !s.trim().is_empty());
    let preset = b.preset.filter(|s| !s.trim().is_empty());
    let (sid, preset, spec) = match (sid, preset) {
        (Some(s), _) => {
            // 열린 세션만 빌려준다 (이 Mac 에서 사람이 닫은 세션을 다시 띄우지 않게)
            st.terms.by_sid(&s).filter(|t| t.alive && matches!(t.agent.as_str(), "claude" | "codex" | "agy")).ok_or("그 세션이 이 Mac 에서 열려 있지 않아요")?;
            (Some(s), None, None)
        }
        (None, Some(p)) => {
            let spec = st.presets.list().into_iter().find(|x| x.id == p).ok_or("그 프리셋이 이 Mac 에 없어요")?;
            (None, Some(p), Some(spec))
        }
        (None, None) => return Err("빌릴 세션이나 프리셋을 정해 주세요".into()),
    };
    st.helpers.link_lent(&b.owner, &b.role, &from, sid, preset, spec, b.wait_min)?;
    let title = fleet_core::records::cut(&format!("{from} · {}", b.owner_title.trim()), 60);
    let id = st.helpers.ask(&b.owner, &title, Some(b.role.trim()), message, b.fresh)?;
    st.helper_wake.notify_one();
    // 시험: 도우미를 띄우지 않고 바로 답 (HUDSON_FLEET_LEND_ECHO=그림 파일 경로, 비면 그림 없이)
    if let Ok(img) = std::env::var("HUDSON_FLEET_LEND_ECHO") {
        let images = if img.is_empty() { vec![] } else { vec![img] };
        st.helpers.finish_now(id, &format!("받음: {message}"), images);
    }
    Ok(json!({ "id": id }))
}

/// 부탁 하나의 진행·답 (다른 Mac 이 보낸 부탁만). 그림은 파일 이름만 (내려받기는 /api/helper/image)
pub fn status(st: &AppState, id: u64) -> Option<Value> {
    let (a, _) = st.helpers.lent_asks().into_iter().find(|(a, _)| a.id == id)?;
    let names: Vec<String> = a.images.iter().map(|p| Path::new(p).file_name().and_then(|n| n.to_str()).unwrap_or("image.png").to_string()).collect();
    Some(json!({ "id": a.id, "status": a.status, "answer": a.answer, "error": a.error, "images": names, "sent": a.sent, "done": a.done }))
}

/// 설정 화면: 켜짐·폴더·받은 부탁 (최근 20개)
pub fn settings(st: &AppState) -> Value {
    let cfg = load(&st.data_dir);
    let log: Vec<Value> = st
        .helpers
        .lent_asks()
        .into_iter()
        .take(20)
        .map(|(a, from)| {
            json!({ "id": a.id, "from": from, "role": a.role, "status": a.status, "message": fleet_core::records::cut(&a.message, 120),
                    "created": a.created, "done": a.done, "error": a.error, "images": a.images.len() })
        })
        .collect();
    json!({ "on": cfg.on, "folder": cfg.folder, "default_folder": default_folder(), "limit": LIMIT, "log": log })
}
