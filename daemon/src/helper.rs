//! 도우미: 사람이 세션에 다른 에이전트 세션(앱 터미널의 Codex·Claude Code)을 "도우미"로 연결해 두면,
//! Claude 가 작업 기록 도구(MCP)의 helper_ask 로 부탁하고, 앱이 그 도우미 터미널에 입력한 뒤 답과 만든 그림 경로를 돌려준다.
//!
//! - 연결은 기록 폴더의 helpers.json 에 적는다: {id, owner(부탁하는 세션), role(역할 이름), sid(도우미 세션), preset(꺼져 있으면 띄울 프리셋)}
//! - 부탁은 메모리에 둔다 (앱을 다시 켜면 사라짐). 1초마다 한 걸음씩 나아간다:
//!   queued(차례) → starting(도우미 띄우는 중) → sent(보냄) → working(일하는 중) / waiting(도우미가 허락·믿기를 기다림) → done · failed · cancelled
//! - 한 도우미에는 한 번에 부탁 하나. 도우미 화면이 쉬는 중(일하는 중 줄·메뉴가 없고 입력창이 보임)일 때 보낸다.
//! - 끝남: 보낸 뒤 몇 초 동안 쉬는 중이고 답이 있으면 모은다. Codex 도우미는 보낸 뒤에 시작한 Codex 차례의 답과 만든 그림,
//!   Claude Code 도우미는 대화 기록에서 그 부탁 글 뒤의 Claude 답. 쉬는 중은 Codex 는 화면, Claude Code 는 Claude Code 가 알려 준 상태로 본다.
//! - Codex 가 부르는 쪽일 수도 있다: 앱이 띄운 Codex 에는 도우미 도구가 붙는다 (lib.rs codex_mcp_args).
//! - 서로를 기다리게 되는 부탁(A 가 B 를 기다리는데 B 가 A 에게 부탁)은 받지 않는다.
//!
//! 하위 프리셋 계층 (core/src/preset.rs): 하위 프리셋이 있는 프리셋으로 띄운 세션에는 그 하위들이 도우미 연결(auto)로 저절로 붙는다.
//! - 부탁이 오면 그 하위 프리셋으로 세션을 띄운다. 보이는 세션이면 앱 터미널(작업 공간이면 저장소 복사본), 띄운 세션에도 그 프리셋의
//!   하위가 붙는다 (단계 +1, 4단계까지). 뒤에서면 Job 처럼 화면 없이 돌리고(runner) 마지막 답을 돌려준다.
//! - 정리(tree_tick, 5초마다): 부탁한 세션이 끝나면 그 아래 보이는 하위 세션을 닫고(아래로 이어서 닫힘),
//!   하위 세션이 할 일 없이 10분 쉬면 닫는다. 연결은 남아 다음 부탁 때 새로 띄운다.

use super::{AppState, TermStartBody, busy_on_screen, codex_host, codex_thread, menu_on_screen, open_term, term_group, which};
use fleet_core::term::TermInfo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

/// 부탁 하나를 길어야 이만큼 기다린다 (초). 연결에 wait_min 을 적으면 그 값(분)을 쓴다.
/// 차례를 기다리는 시간과 도우미에게 보낸 뒤 일하는 시간을 따로 잰다 (차례를 오래 기다렸다고 일할 시간이 줄지 않게)
const ASK_TIMEOUT: i64 = 30 * 60;
/// 연결에 적을 수 있는 기다리는 시간의 범위 (분)
const WAIT_MIN_MAX: u32 = 24 * 60;
/// 도우미 세션의 이름: "<역할> 도우미" (역할이 이미 "도우미" 로 끝나면 겹치지 않게 그대로)
pub(crate) fn role_title(role: &str) -> String {
    let r = role.trim();
    if r.ends_with("도우미") { r.to_string() } else { format!("{r} 도우미") }
}

/// 정식 통로로 도는 Antigravity 도우미의 권한 모드 (프리셋에서 비워 두었을 때)
const AGY_HELPER_MODE: &str = "auto";

fn wait_secs(l: &Link) -> i64 {
    l.wait_min
        .filter(|m| *m > 0)
        .or_else(|| l.spec.as_ref().and_then(|s| s.wait_min).filter(|m| *m > 0))
        .map(|m| m.min(WAIT_MIN_MAX) as i64 * 60)
        .unwrap_or(ASK_TIMEOUT)
}
/// 띄운 도우미가 입력을 받을 때까지 길어야 (초)
const START_TIMEOUT: i64 = 120;
/// 계층으로 띄운 하위 세션이 할 일 없이 이만큼 쉬면 닫는다 (초). 시험은 HUDSON_FLEET_TREE_IDLE 로 줄인다
/// 지속 하위 세션도 오래 쉬면 닫을지 (HUDSON_FLEET_TREE_IDLE 를 적었을 때만 — 시험·자원을 아끼고 싶을 때)
fn keep_idle() -> bool {
    std::env::var("HUDSON_FLEET_TREE_IDLE").is_ok()
}
fn idle_close() -> i64 {
    std::env::var("HUDSON_FLEET_TREE_IDLE").ok().and_then(|v| v.parse().ok()).unwrap_or(10 * 60)
}
/// 일회성 하위 세션: 부탁을 마치고 이만큼 쉬면 닫는다 (마지막 답을 화면에서 볼 틈). 시험은 HUDSON_FLEET_TREE_ONCE 로 줄인다
fn once_close() -> i64 {
    std::env::var("HUDSON_FLEET_TREE_ONCE").ok().and_then(|v| v.parse().ok()).unwrap_or(20)
}
/// 앱이 켜진 뒤 이만큼은 계층 정리를 하지 않는다 (터미널이 다시 열리는 중). 시험은 HUDSON_FLEET_TREE_GRACE 로 줄인다
fn tree_grace() -> i64 {
    std::env::var("HUDSON_FLEET_TREE_GRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(90)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    /// 부탁하는 세션 (Claude Code 세션 id)
    pub owner: String,
    /// Claude 에게 보이는 역할 이름 (예: 그림 그리기)
    pub role: String,
    /// 도우미 세션 (앱 터미널 세션 id). 없거나 꺼져 있으면 preset 으로 띄운다
    #[serde(default)]
    pub sid: Option<String>,
    /// 도우미가 꺼져 있을 때 띄울 프리셋 id (예전 연결, 또는 spec 을 어느 프리셋에서 가져왔는지)
    #[serde(default)]
    pub preset: Option<String>,
    /// 이 도우미의 일하는 방식과 관계(run·workspace·once)와 그 아래 도우미 트리. 꺼져 있으면 이걸로 띄운다.
    /// 없으면 preset 을 찾아 쓴다 (예전 연결)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<fleet_core::preset::Preset>,
    /// 앱이 띄운 도우미 세션인가 (부탁한 세션이 끝나거나 부탁마다 새로면 앱이 닫는다)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub launched: bool,
    /// 하위 프리셋 계층으로 저절로 붙은 연결 (사람이 이은 것이 아님)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// 부탁하는 세션의 단계 (1 = 사람이 띄운 세션). 사람이 이은 연결은 0
    #[serde(default, skip_serializing_if = "is_zero")]
    pub level: u8,
    /// 부탁 하나를 길어야 이만큼(분) 기다린다. 없으면 30분 (그림을 여러 장 그리는 도우미처럼 오래 걸리면 늘린다)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_min: Option<u32>,
    /// 다른 Mac 의 도우미: 그 Mac 의 기기 id (sid·preset 은 그 Mac 의 것). 부탁은 그 Mac 의 앱으로 보내고 진행·답을 물어 온다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// 다른 Mac 의 도우미 이름 (보이기용: "Mac 이름 · 세션·프리셋 이름")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_label: Option<String>,
    /// 빌려준 쪽: 다른 Mac 이 보낸 부탁으로 생긴 연결이면 그 Mac 이름 (owner 는 그 Mac 의 세션 id)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// 정식 통로로 열었던 도우미 대화 id (Codex 대화 · Claude Code 세션 · Antigravity 대화 — 다시 열거나 터미널로 열 때 이어 쓴다)
    #[serde(default, alias = "codex_thread", skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// [터미널로 열기]: 이 도우미를 지금은 앱 터미널(키 입력 방식)로 다룬다 (터미널을 닫으면 정식 통로로 돌아감)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub terminal: bool,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// 부탁 (기록 폴더 helper-asks.json 에도 적어, 앱을 다시 켜도 이어 간다)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ask {
    pub id: u64,
    pub owner: String,
    pub owner_title: String,
    pub link: String,
    pub role: String,
    /// 이 부탁을 맡은 도우미 세션
    pub helper: Option<String>,
    pub message: String,
    #[serde(deserialize_with = "de_status")]
    pub status: &'static str,
    pub created: i64,
    pub sent: Option<i64>,
    pub done: Option<i64>,
    pub answer: Option<String>,
    /// 도우미가 만든 그림 파일 (Codex 가 저장한 자리)
    #[serde(default)]
    pub images: Vec<String>,
    /// 부탁에 붙인 파일 (이 Mac 의 경로). 같은 Mac 도우미면 부탁 글에 경로를 적고, 다른 Mac 도우미면 그 Mac 으로 보낸다
    #[serde(default)]
    pub files: Vec<String>,
    /// 도우미가 돌려준 파일 (그림 말고): 다른 Mac 도우미가 내보내기 폴더에 둔 것을 이 Mac 에 받아 둔 자리
    #[serde(default)]
    pub outputs: Vec<String>,
    /// 다른 Mac 이 보낸 부탁(이 Mac 이 빌려줌)이면 결과 파일을 둘 내보내기 폴더
    #[serde(default)]
    pub outbox: Option<String>,
    pub error: Option<String>,
    /// 뒤에서 도는 하위면 그 실행 번호 (Job 화면 #run-번호)
    pub run: Option<i64>,
    /// 새로 시작: 보내기 전에 띄워 둔 도우미 세션을 닫고 새로 띄운다 (부탁마다 대화를 새로)
    #[serde(default)]
    pub fresh: bool,
    /// 다른 Mac 의 도우미면 그 Mac 에서의 부탁 번호
    pub remote: Option<u64>,
    /// 빌려준 쪽: 다른 Mac 이 보낸 부탁의 고유 키 (같은 키가 다시 오면 새로 시작하지 않고 이 부탁을 돌려준다)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// 정식 통로로 보낸 차례 id
    #[serde(default)]
    pub turn: Option<String>,
    /// 도우미 대화가 끊겨(앱을 다시 켬 등) 한 번 다시 보냈나
    #[serde(default)]
    pub retried: bool,
    /// 보내지 못하고 기다리는 까닭, 입력창에 남은 글을 지운 일 등 (화면·Claude 에게 보임)
    pub note: Option<String>,
    /// 입력창에 남아 있어 지운 글 (지운 뒤 보냈으면 부탁 카드에 남긴다)
    pub cleared: Option<String>,
    /// 도우미 화면이 그대로인 채 이어진 때와 그 화면 (쉬는데 준비로 안 보이면 입력창을 비울지 볼 때)
    #[serde(skip)]
    screen_sig: u64,
    #[serde(skip)]
    still_since: i64,
    /// 입력창을 비운 횟수 (많아야 STUCK_CLEARS 번)
    #[serde(skip)]
    clears: u32,
    /// 다른 Mac 에 마지막으로 물은 때 · 이어서 닿지 않은 횟수
    #[serde(skip)]
    polled: i64,
    #[serde(skip)]
    misses: u32,
    /// fresh 로 한 번 닫았나
    #[serde(skip)]
    renewed: bool,
    /// 화면이 쉬는 중으로 이어서 본 횟수
    #[serde(skip)]
    calm: u32,
    /// 도우미를 띄운 때
    #[serde(skip)]
    launched: Option<i64>,
}

impl Ask {
    pub fn active(&self) -> bool {
        !matches!(self.status, "done" | "failed" | "cancelled")
    }
}

pub struct Helpers {
    file: PathBuf,
    /// 부탁을 적어 두는 파일 (앱을 다시 켜면 읽어 이어 간다)
    asks_file: PathBuf,
    /// 마지막으로 적은 내용 (같으면 다시 쓰지 않는다)
    saved: Mutex<String>,
    asks: Mutex<Vec<Ask>>,
    seq: AtomicU64,
    /// 계층 하위 세션이 마지막으로 바빴던 때 (쉬면 닫기)
    active_at: Mutex<HashMap<String, i64>>,
    /// 처음 정리한 때 (앱이 켜진 직후에는 터미널이 다시 열리는 중이라 닫지 않는다)
    born: i64,
    /// 다른 Mac 에 묻는 중인 부탁 (부탁마다 따로 도는 스레드에서: 닿지 않는 Mac 이 다른 부탁을 붙잡지 않게)
    remote_busy: Mutex<HashSet<u64>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    fleet_core::now()
}

/// 연결의 설정: 직접 담은 spec, 없으면 그 프리셋 (예전 연결)
/// 이 연결의 일하는 방식·관계·그 아래 트리. 다른 프리셋을 따르는 줄은 지금의 원본 값으로 풀어 쓴다 (원본을 고치면 다음에 띄울 때부터)
pub fn spec_of(presets: &[fleet_core::preset::Preset], l: &Link) -> Option<fleet_core::preset::Preset> {
    l.spec
        .clone()
        .map(|s| fleet_core::preset::resolve(&s, presets))
        .or_else(|| l.preset.as_deref().and_then(|id| presets.iter().find(|p| p.id == id)).map(|p| fleet_core::preset::resolve_tree(p, presets)))
}

/// 연결 값 확인 → (다듬은 역할 이름, 도우미 세션, 프리셋)
fn check_link(owner: &str, role: &str, sid: Option<String>, preset: Option<String>, spec: bool) -> Result<(String, Option<String>, Option<String>), String> {
    let role = role.trim();
    if !fleet_core::records::valid_sid(owner) {
        return Err("부탁할 세션 id 가 올바르지 않아요".into());
    }
    if role.is_empty() || role.chars().count() > 40 {
        return Err("역할 이름을 40자 안으로 적어 주세요 (예: 그림 그리기)".into());
    }
    let sid = sid.filter(|s| !s.trim().is_empty());
    let preset = preset.filter(|s| !s.trim().is_empty());
    if sid.is_none() && preset.is_none() && !spec {
        return Err("도우미 세션을 고르거나, 꺼져 있을 때 띄울 방식(에이전트·모델 또는 프리셋)을 정해 주세요".into());
    }
    if sid.as_deref() == Some(owner) {
        return Err("자기 자신을 도우미로 연결할 수는 없어요".into());
    }
    Ok((role.to_string(), sid, preset))
}

impl Helpers {
    pub fn new(data_dir: &std::path::Path) -> Self {
        let asks_file = data_dir.join("helper-asks.json");
        // 지난번에 적어 둔 부탁: 끝나지 않은 것은 이어서 (도우미 터미널은 터미널 지기가 들고 있어 앱을 다시 켜도 살아 있다)
        // (Ask 의 상태는 고정된 이름(&'static str)이라 읽는 글이 앱이 도는 내내 살아 있어야 한다: 켜질 때 한 번이라 놓아 둔다)
        let text: &'static str = Box::leak(std::fs::read_to_string(&asks_file).unwrap_or_default().into_boxed_str());
        let asks: Vec<Ask> = serde_json::from_str(text).unwrap_or_default();
        let next = asks.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        Self {
            file: data_dir.join("helpers.json"),
            asks_file,
            saved: Mutex::new(text.to_string()),
            asks: Mutex::new(asks),
            seq: AtomicU64::new(next),
            active_at: Mutex::default(),
            born: now(),
            remote_busy: Mutex::default(),
        }
    }

    /// 부탁 목록을 파일에 적는다 (바뀌었을 때만). 부탁 목록을 잡은 채로 부른다
    fn persist(&self, g: &[Ask]) {
        let Ok(text) = serde_json::to_string(g) else { return };
        let mut saved = lock(&self.saved);
        if *saved == text {
            return;
        }
        let tmp = self.asks_file.with_extension("json.tmp");
        if std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &self.asks_file)).is_ok() {
            *saved = text;
        }
    }

    pub fn links(&self) -> Vec<Link> {
        std::fs::read_to_string(&self.file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn write(&self, all: &[Link]) -> Result<(), String> {
        let tmp = self.file.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.file)).map_err(|e| format!("도우미 연결을 적지 못했어요: {e}"))
    }

    /// 연결 (같은 세션에 같은 역할 이름이 있으면 고친다) → id. spec: 꺼져 있을 때 띄울 일하는 방식·관계·그 아래 도우미
    pub fn link(&self, owner: &str, role: &str, sid: Option<String>, preset: Option<String>, spec: Option<fleet_core::preset::Preset>, wait_min: Option<u32>) -> Result<String, String> {
        let (role, sid, preset) = check_link(owner, role, sid, preset, spec.is_some())?;
        let spec = spec.map(|mut p| {
            p.name = role.clone();
            p
        });
        let role = role.as_str();
        let mut all = self.links();
        let id = match all.iter_mut().find(|l| l.owner == owner && l.role == role) {
            Some(l) => {
                if l.spec != spec || l.sid != sid {
                    l.launched = false;
                }
                l.sid = sid;
                l.preset = preset;
                l.spec = spec;
                l.wait_min = wait_min;
                l.peer = None;
                l.peer_label = None;
                l.id.clone()
            }
            None => {
                let id = new_id(&all);
                all.push(Link { id: id.clone(), owner: owner.to_string(), role: role.to_string(), sid, preset, spec, launched: false, auto: false, level: 0, wait_min, peer: None, peer_label: None, from: None, thread: None, terminal: false });
                id
            }
        };
        self.write(&all)?;
        Ok(id)
    }

    /// 다른 Mac 의 도우미를 연결 (같은 세션에 같은 역할 이름이 있으면 고친다) → id.
    /// sid·preset 은 그 Mac 의 세션·프리셋. spec 은 그 Mac 의 일하는 방식 (보이기용: 에이전트·맡는 일 — 이 Mac 에서 띄우지 않는다)
    #[allow(clippy::too_many_arguments)]
    pub fn link_peer(&self, owner: &str, role: &str, peer: &str, label: Option<String>, sid: Option<String>, preset: Option<String>, spec: Option<fleet_core::preset::Preset>, wait_min: Option<u32>) -> Result<String, String> {
        if peer.trim().is_empty() {
            return Err("다른 Mac 을 골라 주세요".into());
        }
        let (role, sid, preset) = check_link(owner, role, sid, preset, false)?;
        let spec = spec.map(|mut p| {
            p.name = role.clone();
            p
        });
        let mut all = self.links();
        let id = match all.iter_mut().find(|l| l.owner == owner && l.role == role) {
            Some(l) => {
                l.sid = sid;
                l.preset = preset;
                l.spec = spec;
                l.wait_min = wait_min;
                l.launched = false;
                l.auto = false;
                l.peer = Some(peer.to_string());
                l.peer_label = label;
                l.id.clone()
            }
            None => {
                let id = new_id(&all);
                all.push(Link { id: id.clone(), owner: owner.to_string(), role, sid, preset, spec, launched: false, auto: false, level: 0, wait_min, peer: Some(peer.to_string()), peer_label: label, from: None, thread: None, terminal: false });
                id
            }
        };
        self.write(&all)?;
        Ok(id)
    }

    /// 빌려준 쪽: 다른 Mac(from)의 세션(owner)이 보낸 부탁의 연결. 같은 세션·역할이면 고친다 → id
    #[allow(clippy::too_many_arguments)]
    pub fn link_lent(&self, owner: &str, role: &str, from: &str, sid: Option<String>, preset: Option<String>, spec: Option<fleet_core::preset::Preset>, wait_min: Option<u32>) -> Result<String, String> {
        let (role, sid, preset) = check_link(owner, role, sid, preset, spec.is_some())?;
        let spec = spec.map(|mut p| {
            p.name = role.clone();
            p
        });
        let mut all = self.links();
        let id = match all.iter_mut().find(|l| l.owner == owner && l.role == role && l.from.is_some()) {
            Some(l) => {
                if l.spec != spec || (sid.is_some() && l.sid != sid) {
                    l.launched = false;
                    l.sid = sid;
                }
                l.preset = preset;
                l.spec = spec;
                l.wait_min = wait_min;
                l.from = Some(from.to_string());
                l.id.clone()
            }
            None => {
                let id = new_id(&all);
                all.push(Link { id: id.clone(), owner: owner.to_string(), role, sid, preset, spec, launched: false, auto: false, level: 0, wait_min, peer: None, peer_label: None, from: Some(from.to_string()), thread: None, terminal: false });
                id
            }
        };
        self.write(&all)?;
        Ok(id)
    }

    /// 도우미가 있는데 stuck_after() 초 넘게 넘어가지 않은 부탁 (나를 기다리는 일에 [화면 보기]·[취소] 로)
    pub fn stuck(&self) -> Vec<Ask> {
        let cut = now() - stuck_after();
        lock(&self.asks).iter().filter(|a| a.active() && a.sent.is_none() && a.remote.is_none() && a.helper.is_some() && a.status == "queued" && a.created < cut).cloned().collect()
    }

    /// 빌려준 쪽: 다른 Mac 이 보낸 부탁들 (연결의 from 과 함께), 최근 것부터
    pub fn lent_asks(&self) -> Vec<(Ask, String)> {
        let from: HashMap<String, String> = self.links().into_iter().filter_map(|l| l.from.map(|f| (l.id, f))).collect();
        let g = lock(&self.asks);
        let mut v: Vec<(Ask, String)> = g.iter().filter_map(|a| from.get(&a.link).map(|f| (a.clone(), f.clone()))).collect();
        v.sort_by_key(|(a, _)| std::cmp::Reverse(a.id));
        v
    }

    /// 시험(HUDSON_FLEET_LEND_ECHO): 빌려준 쪽에서 받은 부탁을 바로 끝낸다 (도우미를 띄우지 않고 답·그림을 넣어 둠)
    pub fn finish_now(&self, id: u64, answer: &str, images: Vec<String>) {
        let mut g = lock(&self.asks);
        if let Some(a) = g.iter_mut().find(|a| a.id == id) {
            a.answer = Some(answer.to_string());
            a.images = images;
            a.status = "done";
            a.sent = Some(now());
            a.done = Some(now());
        }
        self.persist(&g);
    }

    /// 도우미 트리의 연결: owner 세션(단계 level)에 트리의 한 줄(node: 역할 이름·일하는 방식·관계·그 아래)을 붙인다.
    /// 사람이 같은 역할 이름으로 이어 둔 연결은 그대로 둔다 → id
    pub fn link_auto(&self, owner: &str, node: &fleet_core::preset::Preset, level: u8) -> Result<String, String> {
        let role: String = node.name.trim().chars().take(40).collect();
        let (role, _, _) = check_link(owner, &role, None, None, true)?;
        let mut spec = node.clone();
        spec.name = role.clone();
        let mut all = self.links();
        let id = match all.iter_mut().find(|l| l.owner == owner && l.role == role) {
            Some(l) if !l.auto => return Ok(l.id.clone()),
            Some(l) => {
                if l.spec.as_ref() != Some(&spec) {
                    l.sid = None;
                    l.launched = false;
                }
                l.spec = Some(spec);
                l.preset = None;
                l.level = level;
                l.id.clone()
            }
            None => {
                let id = new_id(&all);
                all.push(Link { id: id.clone(), owner: owner.to_string(), role, sid: None, preset: None, spec: Some(spec), launched: false, auto: true, level, wait_min: None, peer: None, peer_label: None, from: None, thread: None, terminal: false });
                id
            }
        };
        self.write(&all)?;
        Ok(id)
    }

    /// 만든 연결을 고친다: 역할 이름·도우미 세션·꺼져 있을 때 띄울 프리셋 (도는 부탁은 연결 id 로 이어져 그대로 간다)
    pub fn edit(&self, id: &str, owner: &str, role: &str, sid: Option<String>, preset: Option<String>, spec: Option<fleet_core::preset::Preset>, wait_min: Option<u32>) -> Result<String, String> {
        let (role, sid, preset) = check_link(owner, role, sid, preset, spec.is_some())?;
        let spec = spec.map(|mut p| {
            p.name = role.clone();
            p
        });
        let mut all = self.links();
        if all.iter().any(|l| l.owner == owner && l.role == role && l.id != id) {
            return Err(format!("이 세션에 \"{role}\" 역할의 도우미가 이미 있어요. 다른 이름을 적어 주세요"));
        }
        let l = all.iter_mut().find(|l| l.id == id && l.owner == owner).ok_or("그런 도우미 연결이 없어요")?;
        if l.spec != spec || l.sid != sid {
            l.launched = false;
        }
        l.role = role;
        l.sid = sid;
        l.preset = preset;
        l.spec = spec;
        l.wait_min = wait_min;
        l.peer = None;
        l.peer_label = None;
        self.write(&all)?;
        Ok(id.to_string())
    }

    pub fn unlink(&self, id: &str) -> Result<(), String> {
        let mut all = self.links();
        let n = all.len();
        all.retain(|l| l.id != id);
        if all.len() == n {
            return Err("그런 도우미 연결이 없어요".into());
        }
        self.write(&all)
    }

    /// 앱이 띄운 도우미 세션을 연결에 적는다
    fn set_sid(&self, id: &str, sid: &str) {
        let mut all = self.links();
        if let Some(l) = all.iter_mut().find(|l| l.id == id) {
            l.sid = Some(sid.to_string());
            l.launched = true;
            let _ = self.write(&all);
        }
    }

    /// 도우미 대화 id 를 연결에 적는다
    fn set_thread(&self, id: &str, thread: Option<String>) {
        let mut all = self.links();
        if let Some(l) = all.iter_mut().find(|l| l.id == id).filter(|l| thread.is_some() && l.thread != thread) {
            l.thread = thread;
            let _ = self.write(&all);
        }
    }

    /// [터미널로 열기]: 이 연결의 도우미를 앱 터미널(sid)로 다룬다. sid 가 없으면 정식 통로로 돌아간다
    /// (세션 번호는 그대로 둔다: 같은 대화를 다시 열 때 같은 번호로 열어, 보던 탭이 그대로 이어진다)
    pub fn set_terminal(&self, id: &str, sid: Option<&str>) {
        let mut all = self.links();
        if let Some(l) = all.iter_mut().find(|l| l.id == id) {
            l.terminal = sid.is_some();
            if let Some(s) = sid {
                l.sid = Some(s.to_string());
                l.launched = true;
            }
            let _ = self.write(&all);
        }
    }

    /// 띄워 둔 도우미 세션을 놓는다 (새로 시작할 때)
    fn clear_sid(&self, id: &str) {
        let mut all = self.links();
        if let Some(l) = all.iter_mut().find(|l| l.id == id) {
            l.sid = None;
            l.launched = false;
            let _ = self.write(&all);
        }
    }

    /// 부탁을 받는다 → 부탁 번호. role 을 비우면 연결이 하나일 때 그것
    #[allow(clippy::too_many_arguments)]
    pub fn ask(&self, owner: &str, owner_title: &str, role: Option<&str>, message: &str, fresh: bool, files: &[String], outbox: Option<String>) -> Result<u64, String> {
        self.ask_keyed(owner, owner_title, role, message, fresh, files, outbox, None)
    }

    /// 빌려준 쪽: 그 키로 이미 받은 부탁의 번호
    pub fn by_key(&self, key: &str) -> Option<u64> {
        lock(&self.asks).iter().find(|a| a.key.as_deref() == Some(key)).map(|a| a.id)
    }

    /// 부탁을 받는다 (key: 다른 Mac 이 보낸 부탁의 고유 키. 같은 키로 이미 받았으면 새로 넣지 않고 그 번호) → 부탁 번호
    #[allow(clippy::too_many_arguments)]
    pub fn ask_keyed(&self, owner: &str, owner_title: &str, role: Option<&str>, message: &str, fresh: bool, files: &[String], outbox: Option<String>, key: Option<&str>) -> Result<u64, String> {
        let message = message.trim();
        if message.is_empty() {
            return Err("부탁할 말이 비어 있어요".into());
        }
        let mine: Vec<Link> = self.links().into_iter().filter(|l| l.owner == owner).collect();
        if mine.is_empty() {
            return Err("이 세션에 연결된 도우미가 없어요. 사용자가 hudson-fleet 앱의 세션 위쪽 [+ 도우미 연결] 로 연결해야 해요".into());
        }
        let role = role.map(str::trim).filter(|r| !r.is_empty());
        let link = match role {
            Some(r) => mine.iter().find(|l| l.role == r).or_else(|| mine.iter().find(|l| l.role.contains(r) || r.contains(l.role.as_str()))),
            None if mine.len() == 1 => mine.first(),
            None => None,
        }
        .ok_or_else(|| format!("어느 도우미에게 맡길지 role 로 정해 주세요: {}", mine.iter().map(|l| l.role.as_str()).collect::<Vec<_>>().join(", ")))?;
        // 붙인 파일: 같은 Mac 도우미면 부탁 글에 경로를 적는다 (다른 Mac 이면 보낼 때 그 Mac 의 경로로 적는다)
        let files = check_files(files)?;
        let message = if !files.is_empty() && link.peer.is_none() { format!("{message}{}", attach_note(&files)) } else { message.to_string() };
        let mut asks = lock(&self.asks);
        // 같은 부탁이 다시 옴 (보낸 Mac 이 답을 받기 전에 연결이 끊겨 다시 보냄): 같은 일을 두 번 시작하지 않는다
        if let Some(k) = key
            && let Some(x) = asks.iter().find(|x| x.key.as_deref() == Some(k))
        {
            return Ok(x.id);
        }
        if let Some(target) = link.sid.as_deref()
            && waits_on(&asks, target, owner)
        {
            return Err(format!("도우미 \"{}\" 는 지금 이 세션의 일을 기다리는 중이라(서로 부탁하면 둘 다 멈춰요) 부탁할 수 없어요. 이 일은 직접 해 주세요", link.role));
        }
        let id = self.seq.fetch_add(1, Ordering::SeqCst);
        asks.push(Ask {
            id,
            owner: owner.to_string(),
            owner_title: owner_title.to_string(),
            link: link.id.clone(),
            role: link.role.clone(),
            helper: None,
            message,
            status: "queued",
            created: now(),
            sent: None,
            done: None,
            answer: None,
            images: Vec::new(),
            files,
            outputs: Vec::new(),
            outbox,
            error: None,
            run: None,
            fresh,
            remote: None,
            key: key.map(String::from),
            turn: None,
            retried: false,
            note: None,
            cleared: None,
            screen_sig: 0,
            still_since: 0,
            clears: 0,
            polled: 0,
            misses: 0,
            renewed: false,
            calm: 0,
            launched: None,
        });
        self.persist(&asks);
        Ok(id)
    }

    /// 시험용: 부탁을 직접 넣는다
    #[cfg(test)]
    fn push_test(&self, owner: &str, helper: &str) {
        let mut a = Ask {
            id: self.seq.fetch_add(1, Ordering::SeqCst),
            owner: owner.into(),
            owner_title: String::new(),
            link: String::new(),
            role: String::new(),
            helper: Some(helper.into()),
            message: "x".into(),
            status: "working",
            created: now(),
            sent: Some(now()),
            done: None,
            answer: None,
            images: Vec::new(),
            files: Vec::new(),
            outputs: Vec::new(),
            outbox: None,
            error: None,
            run: None,
            fresh: false,
            remote: None,
            key: None,
            turn: None,
            retried: false,
            note: None,
            cleared: None,
            screen_sig: 0,
            still_since: 0,
            clears: 0,
            polled: 0,
            misses: 0,
            renewed: false,
            calm: 0,
            launched: None,
        };
        a.calm = 0;
        lock(&self.asks).push(a);
    }

    pub fn get(&self, id: u64) -> Option<Ask> {
        lock(&self.asks).iter().find(|a| a.id == id).cloned()
    }

    /// 이 세션이 한 부탁(owner)과 이 세션이 받은 부탁(helper), 최근 것부터
    pub fn asks_of(&self, sid: &str) -> (Vec<Ask>, Vec<Ask>) {
        let g = lock(&self.asks);
        let mut mine: Vec<Ask> = g.iter().filter(|a| a.owner == sid).cloned().collect();
        let mut got: Vec<Ask> = g.iter().filter(|a| a.helper.as_deref() == Some(sid)).cloned().collect();
        mine.sort_by_key(|a| std::cmp::Reverse(a.id));
        got.sort_by_key(|a| std::cmp::Reverse(a.id));
        mine.truncate(20);
        got.truncate(10);
        (mine, got)
    }

    fn put(&self, a: Ask) {
        let mut g = lock(&self.asks);
        if let Some(x) = g.iter_mut().find(|x| x.id == a.id) {
            // 그 사이 취소됐으면 취소를 둔다
            if x.status == "cancelled" {
                return;
            }
            *x = a;
        }
        // 끝난 지 하루 넘은 것은 지운다
        let cut = now() - 86_400;
        g.retain(|x| x.active() || x.done.unwrap_or(x.created) > cut);
        self.persist(&g);
    }

    pub fn cancel(&self, st: &AppState, id: u64) -> Result<(), String> {
        // 다른 Mac 의 도우미면 그 Mac 의 부탁도 멈춘다 (터널로 보내는 동안 부탁 목록을 잡고 있지 않게 먼저 끝냄)
        let remote = {
            let g = lock(&self.asks);
            let a = g.iter().find(|a| a.id == id).ok_or("그런 부탁이 없어요")?;
            a.remote.filter(|_| a.active()).and_then(|r| self.links().into_iter().find(|l| l.id == a.link).and_then(|l| l.peer).map(|p| (p, r)))
        };
        self.cancel_here(st, id)?;
        if let Some((peer, rid)) = remote {
            let _ = st.remote.peer_post(&peer, "/api/helper/lend/cancel", json!({ "id": rid }).to_string().as_bytes());
        }
        Ok(())
    }

    fn cancel_here(&self, st: &AppState, id: u64) -> Result<(), String> {
        let mut g = lock(&self.asks);
        let a = g.iter_mut().find(|a| a.id == id).ok_or("그런 부탁이 없어요")?;
        if !a.active() {
            return Ok(());
        }
        // 뒤에서 도는 하위면 그 실행을 멈춘다
        if let Some(run) = a.run {
            st.runner.stop(run);
        }
        // 정식 통로 도우미면 그 차례를 멈춘다
        if a.sent.is_some()
            && a.turn.is_some()
            && let Some(h) = a.helper.as_deref()
            && let Some(ch) = chan_of(st, h)
        {
            ch.interrupt(st, h);
        }
        // 보낸 부탁이면 도우미의 일을 멈춘다 (Esc)
        if a.sent.is_some()
            && let Some(t) = a.helper.as_deref().and_then(|s| st.terms.by_sid(s)).filter(|t| t.alive)
        {
            let _ = st.terms.write(&t.id, b"\x1b");
        }
        a.status = "cancelled";
        a.done = Some(now());
        self.persist(&g);
        Ok(())
    }
}

/// from 세션이 (부탁을 따라가) who 세션을 기다리는 중인가: from 이 한 부탁의 도우미, 그 도우미가 한 부탁의 도우미 … 에 who 가 있나
fn waits_on(asks: &[Ask], from: &str, who: &str) -> bool {
    let mut todo = vec![from.to_string()];
    let mut seen = std::collections::HashSet::new();
    while let Some(x) = todo.pop() {
        if x == who {
            return true;
        }
        if !seen.insert(x.clone()) {
            continue;
        }
        todo.extend(asks.iter().filter(|a| a.active() && a.owner == x).filter_map(|a| a.helper.clone()));
    }
    false
}

/// 1초마다: 도는 부탁을 한 걸음씩
/// 부탁마다 한 걸음 → 다음 걸음까지 기다릴 ms. 정식 통로 도우미는 통로가 알려 줄 때 깨므로(helper_wake) 5초에 한 번만 살피고,
/// 화면·기록을 봐야 하는 도우미(터미널·다른 Mac·뒤에서)가 있으면 1초, 막 대화를 연 부탁이 있으면 바로 (50ms)
pub fn tick(st: &Arc<AppState>) -> u64 {
    let active: Vec<Ask> = lock(&st.helpers.asks).iter().filter(|a| a.active()).cloned().collect();
    let remote: HashSet<String> = st.helpers.links().into_iter().filter(|l| l.peer.is_some()).map(|l| l.id).collect();
    let mut pace = 5000;
    for a in active {
        // 다른 Mac 의 도우미: 그 Mac 에 묻는 일은 따로 도는 스레드에서 (닿지 않는 Mac 에 붙어 보는 10~40초 동안 다른 부탁을 붙잡지 않게).
        // 그 스레드가 아직 들고 있는 부탁은 (그 사이 연결이 바뀌었어도) 여기서 건드리지 않는다
        if remote.contains(&a.link) || lock(&st.helpers.remote_busy).contains(&a.id) {
            remote_step(st, a.id);
            pace = pace.min(1000);
            continue;
        }
        let a = step(st, a);
        let chan = a.helper.as_deref().and_then(|s| chan_of(st, s)).is_some();
        if !a.active() {
            st.helpers.put(a);
            st.ask_done.notify_waiters();
            continue;
        }
        {
            pace = pace.min(match a.status {
                "starting" if chan => 50,
                "sent" | "working" | "waiting" if chan && a.turn.is_some() => 5000,
                "queued" if chan => 5000,
                _ => 1000,
            });
        }
        st.helpers.put(a);
    }
    pace
}

/// 다른 Mac 의 도우미 부탁 한 걸음을 따로 도는 스레드에서. 그 부탁을 이미 묻는 중이거나 다시 물을 때가 아니면 넘긴다
fn remote_step(st: &Arc<AppState>, id: u64) {
    if !lock(&st.helpers.remote_busy).insert(id) {
        return;
    }
    // 목록을 읽은 뒤 묻던 스레드가 적은 것까지 보게 지금 값으로 (받은 부탁 번호를 놓쳐 같은 부탁을 다시 보내지 않게)
    let Some(a) = st.helpers.get(id).filter(|a| a.active() && now() - a.polled >= remote_gap(a.misses)) else {
        lock(&st.helpers.remote_busy).remove(&id);
        return;
    };
    let st = st.clone();
    std::thread::spawn(move || {
        let mut a = step(&st, a);
        // 다시 물을 간격은 이번 물음이 끝난 때부터 잰다 (닿지 않는 Mac 에 붙어 보느라 오래 걸렸어도 쉬었다 묻게)
        a.polled = now();
        let done = !a.active();
        st.helpers.put(a);
        lock(&st.helpers.remote_busy).remove(&id);
        if done {
            st.ask_done.notify_waiters();
        }
    });
}

/// 다른 Mac 에 다시 물을 간격 (초): 닿으면 2초, 이어서 닿지 않으면 2·4·8·16·32초로 늘려 60초까지
fn remote_gap(misses: u32) -> i64 {
    (2i64 << misses.saturating_sub(1).min(5)).min(60)
}

/// 정식 통로: 앱이 띄우는 도우미를 화면·키 입력 없이 그 에이전트의 프로그램용 통로로 돌린다
/// (Codex `codex app-server` · Claude Code `claude -p` stream-json · Antigravity `agy acp`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Chan {
    Codex,
    Claude,
    Agy,
}

impl Chan {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Chan::Codex => "Codex",
            Chan::Claude => "Claude Code",
            Chan::Agy => "Antigravity",
        }
    }

    pub(crate) fn agent(self) -> &'static str {
        match self {
            Chan::Codex => "codex",
            Chan::Claude => "claude",
            Chan::Agy => "agy",
        }
    }

    /// 이 세션을 이 통로가 들고 있나
    pub(crate) fn hosted(self, st: &AppState, sid: &str) -> bool {
        match self {
            Chan::Codex => st.codex_host.is_hosted(sid),
            Chan::Claude => st.host.is_hosted(sid),
            Chan::Agy => st.acp_host.is_hosted(sid),
        }
    }

    /// 대화 id (Claude Code 는 세션 번호 그대로)
    pub(crate) fn thread(self, st: &AppState, sid: &str) -> Option<String> {
        match self {
            Chan::Codex => st.codex_host.thread(sid),
            Chan::Claude => st.host.is_hosted(sid).then(|| sid.to_string()),
            Chan::Agy => st.acp_host.thread(sid),
        }
    }

    pub(crate) fn state(self, st: &AppState, sid: &str) -> Option<fleet_core::host::HostState> {
        match self {
            Chan::Codex => st.codex_host.state(sid),
            Chan::Claude => st.host.state(sid).filter(|h| h.alive),
            Chan::Agy => st.acp_host.state(sid),
        }
    }

    pub(crate) fn running(self, st: &AppState, sid: &str) -> bool {
        match self {
            Chan::Codex => st.codex_host.running(sid),
            Chan::Claude => st.host.state(sid).is_some_and(|h| h.alive && h.busy),
            Chan::Agy => st.acp_host.running(sid),
        }
    }

    pub(crate) fn interrupt(self, st: &AppState, sid: &str) {
        let _ = match self {
            Chan::Codex => st.codex_host.interrupt(sid),
            Chan::Claude => st.host.interrupt(sid),
            Chan::Agy => st.acp_host.interrupt(sid),
        };
    }

    pub(crate) fn stop(self, st: &AppState, sid: &str) {
        match self {
            Chan::Codex => st.codex_host.stop(sid),
            Chan::Claude => {
                let _ = st.host.stop(sid);
            }
            Chan::Agy => st.acp_host.stop(sid),
        }
    }

    /// 대화를 연다 (resume 이면 그 대화를 이어서) → 세션 번호 (Claude Code 는 새로 열면 번호를 Claude 쪽에서 정한다)
    fn open(self, st: &AppState, sid: &str, folder: &str, p: &fleet_core::preset::Preset, resume: Option<&str>) -> Result<String, String> {
        match self {
            Chan::Codex => st.codex_host.start(codex_host::Start {
                sid,
                folder,
                model: p.model.as_deref(),
                effort: p.effort.as_deref(),
                approval: p.approval.as_deref(),
                sandbox: p.sandbox.as_deref(),
                resume,
                config: Some(super::codex_mcp_config(st, sid)),
            }),
            Chan::Claude => {
                let mut extra = fleet_core::talk::model_args(p.model.as_deref(), p.effort.as_deref())?;
                extra.extend(fleet_core::preset::perm_args("claude", p.mode.as_deref(), &p.tools, &p.deny, None, None)?);
                st.host.start(fleet_core::host::Start { folder, resume, extra: &extra, text: None })
            }
            // 권한 모드를 비워 두면 auto: Antigravity 기본(default)은 grep 같은 읽기 명령까지 매번 묻고, 부탁마다 새 대화를 여는
            // 도우미는 "항상 허락" 도 다음 부탁에 남지 않는다. auto 는 수정·안전한 명령은 묻지 않고 되돌릴 수 없는 일만 묻는다
            Chan::Agy => {
                let mode = p.mode.as_deref().filter(|m| !m.is_empty()).unwrap_or(AGY_HELPER_MODE);
                st.acp_host.start(super::acp_host::Start { sid, folder, model: p.model.as_deref(), mode: Some(mode), resume, env: super::agy_env(st, sid) })
            }
        }
    }

    /// 보낸다 → 차례 id
    fn send(self, st: &AppState, sid: &str, text: &str) -> Result<String, String> {
        match self {
            Chan::Codex => st.codex_host.send(sid, text),
            Chan::Claude => st.host.send(sid, text).map(|n| n.to_string()),
            Chan::Agy => {
                st.acp_host.reopen(sid, super::agy_env(st, sid))?;
                st.acp_host.send(sid, text).map(|n| n.to_string())
            }
        }
    }

    /// 그 차례가 끝났으면 (completed · interrupted · failed · lost(대화가 끊겨 모름), 오류)
    fn done(self, st: &AppState, sid: &str, turn: &str, sent: i64) -> Option<(String, Option<String>)> {
        match self {
            Chan::Codex => {
                if let Some(d) = st.codex_host.turn_done(sid, turn) {
                    return Some(d);
                }
                if st.codex_host.running(sid) || st.codex_host.knows_turn(sid, turn) || now() - sent < 3 {
                    return None;
                }
                // 이 통로가 보낸 차례가 아니다(앱·통로를 다시 켬): 대화 기록의 그 차례 상태로
                match codex_turn_status(st, sid, turn).as_deref() {
                    Some("completed") => Some(("completed".into(), None)),
                    Some("failed") => Some(("failed".into(), None)),
                    _ => Some(("lost".into(), None)),
                }
            }
            Chan::Claude => match st.host.result_after(sid, turn.parse().unwrap_or(u64::MAX)) {
                Some((text, err, sub)) if !err => Some(("completed".into(), (!text.is_empty()).then_some(sub))),
                Some((_, _, sub)) if sub == "error_during_execution" => Some(("interrupted".into(), None)),
                Some((text, _, _)) => Some(("failed".into(), Some(fleet_core::records::cut(&text, 300)))),
                None if !st.host.is_hosted(sid) => Some(("lost".into(), None)),
                None => None,
            },
            Chan::Agy => match st.acp_host.turn_done(sid, turn.parse().unwrap_or(u64::MAX)) {
                Some((r, _)) if ["end_turn", "max_tokens", "max_turn_requests"].contains(&r.as_str()) => Some(("completed".into(), None)),
                Some((r, _)) if r == "cancelled" => Some(("interrupted".into(), None)),
                Some((r, _)) if r == "refusal" => Some(("failed".into(), Some("Antigravity 가 거절했어요".into()))),
                Some((_, e)) if e.as_deref() == Some("Antigravity 통로가 끊겼어요") => Some(("lost".into(), None)),
                Some((_, e)) => Some(("failed".into(), e)),
                None if !st.acp_host.alive(sid) => Some(("lost".into(), None)),
                None => None,
            },
        }
    }

    /// 끝난 차례의 답과 만든 그림
    fn answer(self, st: &AppState, sid: &str, turn: &str) -> Option<(String, Vec<String>)> {
        let some = |t: String| Some((if t.trim().is_empty() { "(도우미가 글로 답하지 않았어요)".to_string() } else { fleet_core::records::cut(t.trim(), 8000) }, Vec::new()));
        match self {
            Chan::Codex => codex_answer(st, sid, turn),
            Chan::Claude => st.host.result_after(sid, turn.parse().unwrap_or(u64::MAX)).and_then(|(t, _, _)| some(t)),
            Chan::Agy => st.acp_host.answer_of(sid, turn.parse().unwrap_or(u64::MAX)).and_then(some),
        }
    }
}

/// 이 세션을 들고 있는 정식 통로
pub(crate) fn chan_of(st: &AppState, sid: &str) -> Option<Chan> {
    [Chan::Codex, Chan::Claude, Chan::Agy].into_iter().find(|c| c.hosted(st, sid))
}

/// 이 연결의 도우미를 정식 통로로 다루나: 앱이 띄우는 도우미 (보이는 세션, 다른 Mac 아님, 터미널로 연 것 아님). 작업 공간이면 복사본에서 연다.
/// 사람이 고른 열린 세션은 그 사람의 터미널이라 키 입력 방식 그대로. 시험으로 HUDSON_FLEET_HELPER_TERMINAL 이면 예전 방식
fn chan_for(st: &AppState, link: &Link, p: &fleet_core::preset::Preset) -> Option<Chan> {
    let c = match p.agent.as_str() {
        "codex" => Chan::Codex,
        "claude" => Chan::Claude,
        "agy" => Chan::Agy,
        _ => return None,
    };
    let ok = !link.sid.as_deref().is_some_and(|s| st.terms.by_sid(s).is_some_and(|t| t.alive))
        && !p.background()
        && link.peer.is_none()
        && !link.terminal
        && (link.auto || link.launched || link.sid.is_none())
        && std::env::var_os("HUDSON_FLEET_HELPER_TERMINAL").is_none();
    ok.then_some(c)
}

/// Codex 앱 세션의 그 차례에서 답·그림
fn codex_answer(st: &AppState, sid: &str, turn: &str) -> Option<(String, Vec<String>)> {
    let program = which("codex")?;
    let thread = st.codex_host.thread(sid)?;
    let turns = st.codex.turns(&program, &thread, 8).ok()?;
    let t = turns.iter().find(|x| x["id"] == turn)?;
    let items: Vec<&Value> = t["items"].as_array().into_iter().flatten().collect();
    let msgs = |final_only: bool| -> Vec<String> {
        items
            .iter()
            .filter(|i| i["type"] == "agentMessage" && (!final_only || i["phase"] == "final_answer"))
            .filter_map(|i| i["text"].as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect()
    };
    let mut answer = msgs(true);
    if answer.is_empty() {
        answer = msgs(false);
    }
    let images: Vec<String> = items.iter().filter(|i| i["type"] == "imageGeneration").filter_map(|i| i["savedPath"].as_str().map(String::from)).filter(|p| !p.is_empty()).collect();
    if answer.is_empty() && images.is_empty() {
        return None;
    }
    Some((if answer.is_empty() { "(도우미가 글로 답하지 않았어요)".to_string() } else { answer.join("\n\n") }, images))
}

/// Codex 앱 세션의 그 차례 상태 (통로가 다시 켜져 끝남 알림을 놓쳤을 때 대화에서 찾는다)
fn codex_turn_status(st: &AppState, sid: &str, turn: &str) -> Option<String> {
    let program = which("codex")?;
    let thread = st.codex_host.thread(sid)?;
    let turns = st.codex.turns(&program, &thread, 8).ok()?;
    turns.iter().find(|x| x["id"] == turn).and_then(|t| t["status"].as_str().map(String::from))
}

/// 정식 통로 도우미: 대화를 열고(부탁한 세션의 폴더), 보내고, 끝남·허락은 그 에이전트가 알려 준 대로.
/// 화면을 읽거나 키를 치지 않으므로 입력창·메뉴·안내 문구와 상관없다
fn step_chan(st: &AppState, mut a: Ask, link: &Link, p: &fleet_core::preset::Preset, ch: Chan) -> Ask {
    // 다른 통로가 들고 있던 세션(에이전트를 바꾼 연결)은 놓는다
    if let Some(s) = link.sid.as_deref()
        && let Some(other) = chan_of(st, s).filter(|c| *c != ch)
    {
        other.stop(st, s);
        st.helpers.clear_sid(&link.id);
        st.helpers.set_thread(&link.id, None);
        a.helper = None;
        return a;
    }
    let hosted = link.sid.clone().filter(|s| ch.hosted(st, s));
    if a.sent.is_none() {
        // 새로 시작: 앱이 연 대화를 놓고 새 대화로
        if a.fresh && !a.renewed {
            a.renewed = true;
            if let Some(s) = &hosted {
                ch.stop(st, s);
                st.helpers.clear_sid(&link.id);
                st.helpers.set_thread(&link.id, None);
                a.helper = None;
                a.status = "starting";
                return a;
            }
        }
        let Some(sid) = hosted else {
            let origin = match if link.from.is_some() { super::lend::folder(&st.data_dir) } else { owner_folder(st, &link.owner) } {
                Ok(f) => f,
                Err(e) => return fail(a, &e),
            };
            // 대화 이어 가기면 예전 대화를 이어서 연다 (부탁마다 새로·새로 시작은 새 대화)
            let mut resume = if p.once || a.fresh { None } else { link.thread.clone() };
            // 작업 공간 도우미: 이어 열면 그 대화를 하던 복사본에서, 아니면 새 복사본을 만들어 그 안에서 (저장소가 아니면 그냥 폴더에서)
            let prev = link.sid.as_deref().and_then(|s| st.workspaces.get(s)).filter(|w| std::path::Path::new(&w.copy.dir).is_dir());
            let (folder, copy) = match prev.as_ref().filter(|_| p.workspace && resume.is_some()) {
                Some(w) => (w.copy.dir.clone(), None),
                None if p.workspace => match st.workspaces.create(&origin) {
                    // 대화는 그 대화를 만든 폴더에 묶이니 새 복사본이면 새 대화로
                    Ok(c) => {
                        resume = None;
                        (c.dir.clone(), Some(c))
                    }
                    Err(e) if e.contains("git 저장소") => (origin.clone(), None),
                    Err(e) => return fail(a, &format!("작업 공간을 만들지 못했어요: {e}")),
                },
                None => (origin.clone(), None),
            };
            // 같은 대화를 다시 열면 세션 번호도 그대로 (터미널로 열었다 닫은 뒤·앱을 다시 켠 뒤 보던 탭이 이어지게)
            let sid = match (&resume, link.sid.as_deref()) {
                (Some(_), Some(s)) if !st.terms.by_sid(s).is_some_and(|t| t.alive) && chan_of(st, s).is_none() => s.to_string(),
                _ => fleet_core::host::new_sid(),
            };
            let opened = match ch.open(st, &sid, &folder, p, resume.as_deref()) {
                Ok(s) => Ok(s),
                // 예전 대화를 다시 열지 못하면 새 대화로
                Err(_) if resume.is_some() => ch.open(st, &fleet_core::host::new_sid(), &folder, p, None),
                Err(e) => Err(e),
            };
            let sid = match opened {
                Ok(s) => s,
                Err(e) => {
                    if let Some(c) = &copy {
                        st.workspaces.drop_copy(c);
                    }
                    return fail(a, &format!("{} 도우미 대화를 열지 못했어요: {e}", ch.name()));
                }
            };
            match (copy, &prev) {
                (Some(c), _) => {
                    st.workspaces.attach(&sid, &origin, c);
                    st.workspaces.label(&sid, &p.agent, &role_title(&link.role));
                }
                // 이어 연 대화의 세션 번호가 바뀌었으면 복사본 기록도 새 번호로
                (None, Some(w)) if folder == w.copy.dir && w.sid != sid => st.workspaces.rekey(&w.sid, &sid),
                _ => {}
            }
            st.helpers.set_sid(&link.id, &sid);
            st.helpers.set_thread(&link.id, ch.thread(st, &sid));
            // 그 아래 도우미 트리 (사람이 이은 연결은 1단계 아래 2단계부터). 이미 붙어 있으면 그대로
            if !st.helpers.links().iter().any(|l| l.owner == sid) {
                attach_helpers(st, &sid, &p.helpers, link.level.max(1).saturating_add(1));
            }
            a.helper = Some(sid);
            a.status = "starting";
            a.note = Some(format!("{} 도우미 대화를 열었어요", ch.name()));
            return a;
        };
        a.helper = Some(sid.clone());
        let busy_with_other = lock(&st.helpers.asks).iter().any(|x| x.id != a.id && x.active() && x.sent.is_some() && x.helper == a.helper);
        if busy_with_other || ch.running(st, &sid) {
            a.status = "queued";
            a.note = Some(if busy_with_other { "같은 도우미가 앞 부탁을 처리하는 중이에요 (끝나면 보내요)" } else { "도우미가 다른 일을 하는 중이에요 (끝나면 보내요)" }.into());
            return a;
        }
        let text = format!("[{} 세션의 부탁] {}", a.owner_title, a.message);
        return match ch.send(st, &sid, &text) {
            Ok(turn) => {
                a.turn = Some(turn);
                a.sent = Some(now());
                a.status = "sent";
                a.note = None;
                a
            }
            Err(e) => fail(a, &format!("도우미에게 보내지 못했어요: {e}")),
        };
    }
    // 보낸 뒤: 그 에이전트가 알려 준 끝남·허락
    let sid = a.helper.clone().unwrap_or_default();
    let Some(turn) = a.turn.clone() else {
        return fail(a, "보낸 차례를 모르겠어요");
    };
    let done = if ch.hosted(st, &sid) { ch.done(st, &sid, &turn, a.sent.unwrap_or(0)) } else { Some(("lost".to_string(), None)) };
    if let Some((status, err)) = done {
        return match status.as_str() {
            "completed" => match ch.answer(st, &sid, &turn) {
                Some((answer, images)) => {
                    a.answer = Some(answer);
                    a.images = images;
                    a.status = "done";
                    a.done = Some(now());
                    a.note = None;
                    a
                }
                // 대화 기록에 아직 안 적혔을 수 있다: 잠깐 더 본다
                None if now() - a.sent.unwrap_or(0) < 600 && a.calm < 20 => {
                    a.calm += 1;
                    a
                }
                None => {
                    a.answer = Some("(도우미가 글로 답하지 않았어요)".into());
                    a.status = "done";
                    a.done = Some(now());
                    a
                }
            },
            // 도우미 대화가 끊겼다 (앱을 다시 켬·통로가 꺼짐): 한 번은 같은 대화를 다시 열어 다시 보낸다
            "lost" if !a.retried => {
                a.retried = true;
                a.sent = None;
                a.turn = None;
                a.status = "starting";
                a.note = Some("도우미 대화가 끊겨 다시 열고 부탁을 보내요".into());
                a
            }
            "lost" => fail(a, "도우미 대화가 끊겼어요 (다시 부탁해 주세요)"),
            "interrupted" => fail(a, "도우미 차례가 멈췄어요"),
            _ => fail(a, &format!("도우미가 끝내지 못했어요{}", err.map(|e| format!(": {e}")).unwrap_or_default())),
        };
    }
    if let Some(h) = ch.state(st, &sid).filter(|h| !h.asks.is_empty()) {
        a.status = "waiting";
        let what = if h.asks[0].question { "질문했어요".to_string() } else { format!("허락을 기다려요: {}", h.asks[0].description.clone().unwrap_or_else(|| h.asks[0].tool.clone())) };
        a.note = Some(format!("도우미가 {what} — 나를 기다리는 일에서 답해 주세요"));
        return a;
    }
    a.status = if ch.running(st, &sid) { "working" } else { "sent" };
    a.note = None;
    a
}

/// 적어 둔 부탁의 상태 → 고정된 이름 (모르는 것은 실패로)
fn de_status<'de, D: serde::Deserializer<'de>>(d: D) -> Result<&'static str, D::Error> {
    let s = String::deserialize(d)?;
    Ok(["queued", "starting", "sent", "working", "waiting", "offline", "done", "failed", "cancelled"].into_iter().find(|x| *x == s).unwrap_or("failed"))
}

/// 이만큼(초) 넘게 넘어가지 않은 부탁은 나를 기다리는 일에 보인다. 시험은 HUDSON_FLEET_STUCK_AFTER 로 줄인다
fn stuck_after() -> i64 {
    std::env::var("HUDSON_FLEET_STUCK_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(180)
}
/// 도우미 화면이 이만큼(초) 그대로이고 쉬는데 준비로 안 보이면 입력창에 남은 글이 있다고 보고 비운다
const STUCK_STILL: i64 = 5;
/// 입력창을 비우는 것은 부탁 하나에 이만큼까지
const STUCK_CLEARS: u32 = 2;

/// 도우미 입력창에 남은 글 (화면에서 읽을 수 있을 때): Claude Code 는 ❯ 줄, Codex 는 › 줄 (메뉴의 "› 1." 은 뺌)
fn leftover(agent: &str, screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    let mark = if agent == "codex" { '›' } else { '❯' };
    let line = lines.iter().rev().take(10).find(|l| l.trim_start().starts_with(mark))?;
    let typed = line.trim_start().trim_start_matches(mark).trim();
    let menu = typed.split('.').next().is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    (!typed.is_empty() && !typed.starts_with("Try \"") && !typed.starts_with("Ask Codex") && !menu).then(|| typed.to_string())
}

/// 도우미가 입력을 받을 준비로 보이지 않을 때: 까닭을 적고, 쉬는데 화면이 STUCK_STILL 초 넘게 그대로면
/// 입력창에 남은 글(보내지 않은 글)을 지운다 — 줄 끝으로·줄 앞까지 지우기·뒤로 지우기 (비어 있으면 아무 일도 없는 키). 다음 차례에 준비로 보이면 보낸다
fn unready(st: &AppState, mut a: Ask, t: &TermInfo, screen: &str) -> Ask {
    if helper_busy(st, t, screen) {
        a.note = Some("도우미가 다른 일을 하는 중이에요 (끝나면 보내요)".into());
        a.still_since = now();
        return a;
    }
    // 막 띄운 도우미는 아직 켜지는 중
    if a.launched.is_some_and(|at| now() - at < 15) {
        a.note = Some("도우미를 띄우는 중이에요".into());
        return a;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    screen.hash(&mut h);
    let sig = h.finish();
    if sig != a.screen_sig {
        a.screen_sig = sig;
        a.still_since = now();
    }
    let left = leftover(&t.agent, screen);
    if now() - a.still_since < STUCK_STILL {
        if left.is_some() {
            a.note = Some("도우미 입력창에 쓰다 만 글이 있어요 (잠시 그대로면 지우고 보내요)".into());
        }
        return a;
    }
    if a.clears >= STUCK_CLEARS {
        a.note = Some("도우미가 쉬는데 입력을 받을 준비로 보이지 않아요. 그 세션을 열어 화면을 확인해 주세요".into());
        return a;
    }
    let n = left.as_ref().map(|l| l.chars().count()).unwrap_or(0).clamp(48, 2000) + 16;
    let mut keys = Vec::new();
    if t.agent == "codex" {
        for _ in 0..10 {
            keys.extend_from_slice(b"\x05\x15"); // 줄 끝으로 · 줄 앞까지 지우기 (여러 줄이면 줄마다)
        }
    } else {
        keys.extend_from_slice(b"\x1b[F"); // End: 글 끝으로 (Claude Code 의 ctrl 키는 다른 일에 쓰일 수 있어 쓰지 않음)
    }
    keys.extend(std::iter::repeat_n(0x7fu8, n)); // 뒤로 지우기 (줄 사이도)
    if let Err(e) = st.terms.write(&t.id, &keys) {
        a.note = Some(format!("도우미 입력창을 비우지 못했어요: {e}"));
        return a;
    }
    a.clears += 1;
    if left.is_some() {
        a.cleared = left;
    }
    a.note = Some(match &a.cleared {
        Some(c) => format!("도우미 입력창에 쓰다 만 글이 있어 지웠어요: «{}» — 곧 보내요", fleet_core::records::cut(c, 80)),
        None => "도우미 입력창을 비웠어요 — 준비로 보이면 보내요".into(),
    });
    a.still_since = now();
    a
}

/// 빌려준 도우미가 쉬면 닫는 시간 (초): 부탁한 세션이 다른 Mac 에 있어 끝났는지 모르므로
const LENT_IDLE: i64 = 30 * 60;

/// 새 연결 id (h1, h2, …)
fn new_id(all: &[Link]) -> String {
    (1..).map(|n| format!("h{n}")).find(|id| !all.iter().any(|l| &l.id == id)).unwrap_or_default()
}

/// 다른 Mac 이 알려 준 부탁 상태 → 이 Mac 의 상태 이름
fn remote_status(s: &str) -> &'static str {
    match s {
        "queued" => "queued",
        "starting" => "starting",
        "sent" => "sent",
        "working" => "working",
        "waiting" => "waiting",
        _ => "working",
    }
}

/// 다른 Mac 에 닿지 않음: 두 번 이어서 안 닿으면 "offline" 으로 보이고, 기다리는 시간 안에서 간격을 늘려 가며(remote_gap) 다시 묻는다
fn offline(mut a: Ask) -> Ask {
    a.misses += 1;
    if a.misses >= 2 {
        a.status = "offline";
    }
    a
}

/// 다른 Mac 에 보내는 부탁의 고유 키: 부탁한 세션(다른 Mac 과 겹치지 않는 id)·부탁 번호·만든 때
fn remote_key(a: &Ask) -> String {
    format!("{}-{}-{}", a.owner, a.id, a.created)
}

/// 부탁 키 모양 (빌려준 쪽이 받을 때 본다): 영문·숫자·- _ 로 128자까지
pub(crate) fn good_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 128 && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// 다른 Mac 이 돌려준 오류 글
fn remote_error(body: &[u8], code: u16) -> String {
    let e = serde_json::from_slice::<Value>(body).ok().and_then(|v| v["error"].as_str().map(String::from));
    match (code, e) {
        (_, Some(e)) => format!("다른 Mac 에서: {e}"),
        (404, None) => "그 Mac 의 앱이 오래돼 다른 Mac 의 도우미 부탁을 받지 못해요 (그 Mac 을 업데이트해 주세요)".into(),
        (c, None) => format!("다른 Mac 이 부탁을 받지 않았어요 (HTTP {c})"),
    }
}

/// 다른 Mac 의 도우미: 그 Mac 의 앱에 부탁을 넣고(/api/helper/lend/ask), 2초마다(닿지 않으면 늘려 가며) 진행·답을 물어 온다.
/// 그 Mac 이 도우미를 띄우고·보내고·답을 모은다. 끝나면 그림은 받아 이 Mac 의 기록 폴더(helper-files)에 두고 그 경로로 돌려준다
fn step_remote(st: &AppState, mut a: Ask, link: &Link, peer: &str) -> Ask {
    if now() - a.polled < remote_gap(a.misses) {
        return a;
    }
    a.polled = now();
    let Some(rid) = a.remote else {
        // 붙인 파일을 먼저 그 Mac 의 부탁 전용 폴더로 보내고, 부탁 글에는 그 Mac 의 경로로 적는다
        let mut message = a.message.clone();
        if !a.files.is_empty() {
            let token = format!("{}-{}", a.id, a.created);
            let mut there = Vec::new();
            for f in a.files.clone() {
                let name = file_name_of(&f);
                let bytes = match std::fs::read(&f) {
                    Ok(b) => b,
                    Err(e) => return fail(a, &format!("붙인 파일을 읽지 못했어요: {f} ({e})")),
                };
                match st.remote.peer_post(peer, &format!("/api/helper/lend/file?token={token}&name={}", url_enc(&name)), &bytes) {
                    Ok((200, _, b)) => match serde_json::from_slice::<Value>(&b).ok().and_then(|v| v["path"].as_str().map(String::from)) {
                        Some(p) => there.push(p),
                        None => return fail(a, "다른 Mac 이 받은 파일의 경로를 알려 주지 않았어요"),
                    },
                    Ok((code, _, b)) if (400..500).contains(&code) => return fail(a, &remote_error(&b, code)),
                    _ => return offline(a),
                }
            }
            message.push_str(&attach_note(&there));
        }
        // key: 보낸 뒤 답을 받기 전에 끊겨 다시 보내도 그 Mac 이 같은 부탁을 두 번 시작하지 않게 (부탁마다 고정)
        let body = json!({
            "owner": a.owner, "owner_title": a.owner_title, "from": super::remote::computer_name(),
            "role": link.role, "sid": link.sid, "preset": link.preset, "message": message, "fresh": a.fresh, "wait_min": link.wait_min,
            "key": remote_key(&a),
        });
        return match st.remote.peer_post(peer, "/api/helper/lend/ask", body.to_string().as_bytes()) {
            Ok((200, _, b)) => match serde_json::from_slice::<Value>(&b).ok().and_then(|v| v["id"].as_u64()) {
                Some(id) => {
                    a.remote = Some(id);
                    a.misses = 0;
                    a.status = "starting";
                    a
                }
                None => fail(a, "다른 Mac 이 부탁 번호를 주지 않았어요"),
            },
            Ok((code, _, b)) if (400..500).contains(&code) => fail(a, &remote_error(&b, code)),
            _ => offline(a),
        };
    };
    let v = match st.remote.peer_get(peer, &format!("/api/helper/lend/ask?id={rid}")) {
        Ok((200, _, b)) => match serde_json::from_slice::<Value>(&b) {
            Ok(v) => v,
            Err(_) => return offline(a),
        },
        Ok((404, _, _)) => return fail(a, "다른 Mac 에서 이 부탁을 찾지 못했어요 (그 Mac 의 앱이 다시 켜졌을 수 있어요)"),
        Ok((code, _, b)) if (400..500).contains(&code) => return fail(a, &remote_error(&b, code)),
        _ => return offline(a),
    };
    a.misses = 0;
    let s = v["status"].as_str().unwrap_or("");
    match s {
        "done" => {
            // 그림: 그 Mac 의 /api/helper/image 로 받아 이 Mac 에 둔다
            let n = v["images"].as_array().map(|x| x.len()).unwrap_or(0);
            let dir = st.data_dir.join("helper-files");
            let _ = std::fs::create_dir_all(&dir);
            let mut images = Vec::new();
            let mut missed = 0;
            for i in 0..n {
                let name = v["images"][i].as_str().unwrap_or("image.png");
                let name: String = std::path::Path::new(name).file_name().and_then(|x| x.to_str()).unwrap_or("image.png").chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).collect();
                match st.remote.peer_get(peer, &format!("/api/helper/image?id={rid}&i={i}")) {
                    Ok((200, _, bytes)) => {
                        let path = dir.join(format!("{}-{}-{name}", a.id, i + 1));
                        if std::fs::write(&path, &bytes).is_ok() {
                            images.push(path.to_string_lossy().to_string());
                        } else {
                            missed += 1;
                        }
                    }
                    _ => missed += 1,
                }
            }
            // 그림 말고 도우미가 내보내기 폴더에 둔 파일: /api/helper/file 로 받아 이 Mac 에 둔다
            let nf = v["files"].as_array().map(|x| x.len()).unwrap_or(0);
            let mut outputs = Vec::new();
            let mut missed_f = 0;
            for i in 0..nf {
                let name = file_name_of(v["files"][i].as_str().unwrap_or("file"));
                match st.remote.peer_get(peer, &format!("/api/helper/file?id={rid}&i={i}")) {
                    Ok((200, _, bytes)) => {
                        let path = dir.join(format!("{}-f{}-{name}", a.id, i + 1));
                        if std::fs::write(&path, &bytes).is_ok() {
                            outputs.push(path.to_string_lossy().to_string());
                        } else {
                            missed_f += 1;
                        }
                    }
                    _ => missed_f += 1,
                }
            }
            let mut answer = v["answer"].as_str().unwrap_or("").to_string();
            if missed > 0 {
                answer.push_str(&format!("\n\n(다른 Mac 이 만든 그림 {n}개 가운데 {missed}개를 받아 오지 못했어요)"));
            }
            if missed_f > 0 {
                answer.push_str(&format!("\n\n(다른 Mac 도우미가 돌려준 파일 {nf}개 가운데 {missed_f}개를 받아 오지 못했어요)"));
            }
            a.answer = Some(answer);
            a.images = images;
            a.outputs = outputs;
            a.status = "done";
            a.done = Some(now());
            a
        }
        "failed" | "cancelled" => {
            let why = v["error"].as_str().filter(|e| !e.is_empty()).unwrap_or(if s == "cancelled" { "그 Mac 에서 부탁을 취소했어요" } else { "그 Mac 에서 끝내지 못했어요" });
            fail(a, &format!("다른 Mac 에서: {why}"))
        }
        _ => {
            a.status = remote_status(s);
            // 그 Mac 이 도우미에게 보낸 때부터 일하는 시간을 잰다
            if a.sent.is_none() && matches!(s, "sent" | "working") {
                a.sent = Some(now());
            }
            a
        }
    }
}

/// 붙이는 파일 한 개·모두의 크기 한도와 개수
pub(crate) const FILE_MAX: u64 = 50 << 20;
const FILES_MAX: u64 = 100 << 20;
const FILES_COUNT: usize = 20;

/// 붙일 파일 확인: 있는 파일인지, 크기 한도 안인지 → 펼친 경로 (~ 는 홈으로)
fn check_files(files: &[String]) -> Result<Vec<String>, String> {
    let files: Vec<String> = files.iter().map(|f| f.trim()).filter(|f| !f.is_empty()).map(|f| match f.strip_prefix("~/") {
        Some(rest) => fleet_core::job::home().join(rest).to_string_lossy().to_string(),
        None => f.to_string(),
    }).collect();
    if files.len() > FILES_COUNT {
        return Err(format!("파일은 한 부탁에 {FILES_COUNT}개까지 붙일 수 있어요"));
    }
    let mut total = 0u64;
    for f in &files {
        let m = std::fs::metadata(f).map_err(|_| format!("붙일 파일이 없어요: {f}"))?;
        if !m.is_file() {
            return Err(format!("파일만 붙일 수 있어요 (폴더는 안 돼요): {f}"));
        }
        if m.len() > FILE_MAX {
            return Err(format!("파일이 너무 커요 ({}MB 까지): {f}", FILE_MAX >> 20));
        }
        total += m.len();
    }
    if total > FILES_MAX {
        return Err(format!("붙인 파일을 모두 합치면 너무 커요 ({}MB 까지)", FILES_MAX >> 20));
    }
    Ok(files)
}

/// 부탁 글 끝에 붙이는 첨부 파일 안내
pub(crate) fn attach_note(paths: &[String]) -> String {
    format!("\n\n첨부 파일 (이 경로에서 읽어 주세요):\n{}", paths.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n"))
}

/// 경로의 파일 이름 (경로 구분자·NUL 은 빼고, 비면 file)
pub(crate) fn file_name_of(p: &str) -> String {
    let n: String = std::path::Path::new(p).file_name().and_then(|x| x.to_str()).unwrap_or("").chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).take(120).collect();
    if n.is_empty() || n == "." || n == ".." { "file".into() } else { n }
}

/// 주소에 넣을 글 (영문·숫자·- _ ~ 말고는 %XX)
fn url_enc(s: &str) -> String {
    // . 도 %2E 로 (다른 Mac 으로 보내는 주소에 .. 이 있으면 막히므로)
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn fail(mut a: Ask, why: &str) -> Ask {
    a.status = "failed";
    a.error = Some(why.to_string());
    a.done = Some(now());
    a
}

/// Codex 도우미 화면이 입력을 받을 수 있나 (입력창 안내가 보이고, 일하는 중·메뉴가 아님)
fn ready(screen: &str) -> bool {
    !busy_on_screen(screen) && !menu_on_screen(screen) && (screen.contains("for shortcuts") || screen.contains("Ask Codex"))
}

/// 도우미가 입력을 받을 수 있나: Codex 는 화면, Claude Code 는 쉬는 중 상태 + 입력창(❯)이 보이고 메뉴가 아님
fn helper_ready(st: &AppState, t: &TermInfo, screen: &str) -> bool {
    if t.agent == "codex" {
        return ready(screen);
    }
    if t.agent == "agy" {
        // Antigravity: 맨 아래가 "? for shortcuts" (쉬는 중, 빈 입력창), 일하는 중·메뉴가 아님
        return !fleet_core::agy::busy_on_screen(screen) && !menu_on_screen(screen) && screen.lines().rev().filter(|l| !l.trim().is_empty()).take(3).any(|l| l.contains("? for shortcuts"));
    }
    term_group(st, t) == "idle" && !busy_on_screen(screen) && !menu_on_screen(screen) && claude_input_empty(screen)
}

/// Claude Code 의 입력창이 비어 있는가: 맨 아래 ❯ 줄에 글이 없거나, 빈 입력창일 때만 보이는 "? for shortcuts" 안내가 보이면.
/// 사람이 쓰다 만 글이 있으면 부탁을 그 뒤에 붙여 함께 보내 버리므로 기다린다
fn claude_input_empty(screen: &str) -> bool {
    let lines: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(prompt) = lines.iter().rev().take(8).find(|l| l.trim_start().starts_with('❯')) else { return false };
    let typed = prompt.trim_start().trim_start_matches('❯').trim();
    // 빈 입력창에 흐리게 보이는 예시 글 (Try "…"): 권한 모드가 켜져 있으면 아래 안내가 "for shortcuts" 대신 모드 이름이라 이것으로 본다
    typed.is_empty() || typed.starts_with("Try \"") || lines.iter().rev().take(4).any(|l| l.contains("for shortcuts"))
}

/// 도우미가 일하는 중인가 (Codex 는 화면의 일하는 중 줄, Claude Code 는 그 줄이나 Claude Code 가 알려 준 상태)
fn helper_busy(st: &AppState, t: &TermInfo, screen: &str) -> bool {
    if t.agent == "agy" {
        return fleet_core::agy::busy_on_screen(screen);
    }
    busy_on_screen(screen) || (t.agent != "codex" && term_group(st, t) == "work")
}

fn step(st: &AppState, mut a: Ask) -> Ask {
    let Some(link) = st.helpers.links().into_iter().find(|l| l.id == a.link) else {
        return fail(a, "도우미 연결이 없어졌어요");
    };
    // 차례를 기다리는 시간과 보낸 뒤 일하는 시간을 따로 잰다 (연결의 wait_min, 없으면 30분)
    let limit = wait_secs(&link);
    match a.sent {
        Some(sent) if now() - sent > limit => return fail(a, &format!("도우미에게 보낸 뒤 {}분 안에 끝나지 않아 기다리기를 그만뒀어요 (도우미 설정에서 기다리는 시간을 늘릴 수 있어요)", limit / 60)),
        None if now() - a.created > limit => return fail(a, &format!("{}분 동안 도우미가 부탁을 받아 가지 않아 기다리기를 그만뒀어요", limit / 60)),
        _ => {}
    }
    if let Some(peer) = link.peer.clone() {
        return step_remote(st, a, &link, &peer);
    }
    let spec = spec_of(&st.presets.list(), &link);
    // 뒤에서 도는 도우미 (사람이 고른 세션이 따로 없을 때)
    if let Some(p) = spec.as_ref().filter(|p| p.background() && (link.auto || link.sid.is_none() || link.launched)) {
        return step_background(st, a, &link, p);
    }
    // [터미널로 열기] 로 연 터미널이 닫혔으면 정식 통로로 돌아간다 (같은 대화를 이어서)
    if link.terminal && link.sid.as_deref().and_then(|s| st.terms.by_sid(s)).is_none_or(|t| !t.alive) {
        st.helpers.set_terminal(&link.id, None);
        return a;
    }
    // 앱이 띄우는 도우미: 정식 통로로 — 화면을 읽거나 키를 치지 않는다
    if let Some(p) = spec.as_ref()
        && let Some(ch) = chan_for(st, &link, p)
    {
        return step_chan(st, a, &link, p, ch);
    }
    // 보내기 전에는 지금 연결된 도우미(사람이 그 사이 다시 연결했을 수 있음), 보낸 뒤에는 보낸 그 도우미
    let pick = if a.sent.is_none() { link.sid.clone().or(a.helper.clone()) } else { a.helper.clone() };
    let term: Option<TermInfo> = pick.and_then(|s| st.terms.by_sid(&s)).filter(|t| t.alive);
    // 새로 시작: 앱이 띄운 도우미면 보내기 전에 닫고 새로 띄운다 (사람이 고른 세션은 닫지 않고 그대로 보낸다)
    if a.sent.is_none() && a.fresh && !a.renewed {
        a.renewed = true;
        if let Some(t) = term.as_ref().filter(|_| spec.is_some() && (link.auto || link.launched)) {
            let _ = st.terms.close(&t.id);
            st.helpers.clear_sid(&link.id);
            a.helper = None;
            a.status = "starting";
            return a;
        }
    }
    if a.sent.is_none() {
        // 아직 보내기 전: 도우미를 찾거나 띄우고, 쉬는 중일 때 보낸다
        let Some(t) = term else {
            if let Some(at) = a.launched {
                if now() - at > START_TIMEOUT {
                    return fail(a, "도우미를 띄웠지만 입력을 받을 준비가 되지 않았어요");
                }
                return a;
            }
            let Some(p) = spec.clone() else {
                return fail(a, "도우미 세션이 꺼져 있어요. 앱에서 그 세션을 다시 열거나, 도우미 연결에 꺼져 있을 때 띄울 방식을 정해 두세요");
            };
            return match launch(st, &link, &p) {
                Ok(sid) => {
                    st.helpers.set_sid(&link.id, &sid);
                    a.helper = Some(sid);
                    a.launched = Some(now());
                    a.status = "starting";
                    a
                }
                Err(e) => fail(a, &format!("도우미를 띄우지 못했어요: {e}")),
            };
        };
        a.helper = t.sid.clone();
        // 같은 도우미에 먼저 보낸 부탁이 끝날 때까지 기다린다
        let busy_with_other = lock(&st.helpers.asks).iter().any(|x| x.id != a.id && x.active() && x.sent.is_some() && x.helper == a.helper);
        if busy_with_other {
            a.status = "queued";
            a.note = Some("같은 도우미가 앞 부탁을 처리하는 중이에요 (끝나면 보내요)".into());
            return a;
        }
        let screen = st.terms.screen_text(&t.id);
        if menu_on_screen(&screen) {
            // 폴더 믿기·허락 메뉴: 사람이 답할 때까지
            a.status = "waiting";
            a.note = Some("도우미가 메뉴를 띄워 두었어요 — 그 세션에서 답하면 보내요".into());
            a.calm = 0;
            return a;
        }
        if !helper_ready(st, &t, &screen) {
            if a.status == "waiting" {
                a.status = if a.launched.is_some() { "starting" } else { "queued" };
            }
            a.calm = 0;
            return unready(st, a, &t, &screen);
        }
        a.calm += 1;
        if a.calm < 2 {
            return a;
        }
        let text = format!("[{} 세션의 부탁] {}", a.owner_title, a.message);
        if let Err(e) = st.terms.type_text(&t.id, &text) {
            return fail(a, &format!("도우미에게 보내지 못했어요: {e}"));
        }
        a.sent = Some(now());
        a.status = "sent";
        a.calm = 0;
        // 입력창을 비우고 보냈으면 그 일을 남기고, 아니면 기다리던 까닭을 지운다
        a.note = a.cleared.as_ref().map(|c| format!("도우미 입력창에 쓰다 만 글이 있어 지우고 보냈어요: «{}»", fleet_core::records::cut(c, 80)));
        if a.note.is_none() && a.clears > 0 {
            a.note = Some("도우미 입력창에 쓰다 만 글이 있어 지우고 보냈어요".into());
        }
        return a;
    }
    // 보낸 뒤: 일하는 중·메뉴·쉬는 중을 보고, 쉬는 중이 이어지면 답을 모은다
    let Some(t) = term else {
        return fail(a, "도우미 세션이 끝났어요");
    };
    let screen = st.terms.screen_text(&t.id);
    if menu_on_screen(&screen) {
        a.status = "waiting";
        a.calm = 0;
        return a;
    }
    if helper_busy(st, &t, &screen) {
        a.status = "working";
        a.calm = 0;
        return a;
    }
    a.calm += 1;
    let sent = a.sent.unwrap_or(a.created);
    if now() - sent < 4 || a.calm < 3 {
        return a;
    }
    let found = match t.agent.as_str() {
        "codex" => collect(st, &t, sent),
        "agy" => collect_agy(st, &t, &a.owner_title, &a.message),
        _ => collect_claude(st, &t, &a.owner_title, sent),
    };
    match found {
        Some((answer, images)) => {
            a.answer = Some(answer);
            a.images = images;
            a.status = "done";
            a.done = Some(now());
            a
        }
        None if now() - sent > 90 => fail(a, "도우미가 부탁을 받지 못한 것 같아요 (새 차례가 없음). 도우미 터미널을 확인해 주세요"),
        None => a,
    }
}

/// Claude Code 도우미: 대화 기록에서 마지막 "[<부탁한 세션> 세션의 부탁] …" 글 뒤의 Claude 답 → (답, 그림 없음). 아직 없으면 None
fn collect_claude(st: &AppState, t: &TermInfo, owner_title: &str, sent: i64) -> Option<(String, Vec<String>)> {
    let sid = t.sid.as_deref()?;
    let events = st.live.activity(sid, 300);
    let prefix = format!("[{owner_title} 세션의 부탁]");
    // 보낸 뒤에 적힌 그 부탁 줄만 (예전 부탁의 답을 이번 답으로 가져오지 않게). 시각은 UTC 라 초까지 글자로 견준다
    let since = fleet_core::records::iso_utc(sent - 2);
    let after = |e: &fleet_core::events::Event| e.at.as_deref().is_none_or(|at| at.get(..19).unwrap_or(at) >= &since[..19]);
    let at = events.iter().rposition(|e| e.kind == "user" && e.text.contains(&prefix) && after(e))?;
    let texts: Vec<&str> = events[at + 1..].iter().filter(|e| e.kind == "text" || e.kind == "result").map(|e| e.text.trim()).filter(|t| !t.is_empty()).collect();
    if texts.is_empty() {
        return None;
    }
    Some((fleet_core::records::cut(&texts.join("\n\n"), 8000), Vec::new()))
}

/// Antigravity 도우미: 공식 통로(agy acp)로 그 대화를 다시 받아, 마지막 "[<부탁한 세션> 세션의 부탁] <이 부탁>" 말 뒤의 agy 답 → (답, 그림 없음)
fn collect_agy(st: &AppState, t: &TermInfo, owner_title: &str, message: &str) -> Option<(String, Vec<String>)> {
    let program = which("agy")?;
    let conv = super::agy_thread(st, t)?;
    let msgs = fleet_core::agy::read_messages(&program, &conv, &t.folder, std::time::Duration::from_secs(25)).ok()?;
    let prefix = format!("[{owner_title} 세션의 부탁]");
    let head: String = message.trim().chars().take(40).collect();
    let at = msgs.iter().rposition(|(r, x)| r == "user" && x.contains(&prefix) && x.contains(head.trim()))?;
    let texts: Vec<&str> = msgs[at + 1..].iter().filter(|(r, _)| r == "agent").map(|(_, x)| x.trim()).filter(|x| !x.is_empty()).collect();
    if texts.is_empty() {
        return None;
    }
    Some((fleet_core::records::cut(&texts.join("\n\n"), 8000), Vec::new()))
}

/// Codex 도우미: 보낸 뒤에 시작한 차례들 → (답, 만든 그림). 차례가 아직 없으면 None
fn collect(st: &AppState, t: &TermInfo, sent: i64) -> Option<(String, Vec<String>)> {
    let program = which("codex")?;
    let thread = codex_thread(st, t)?;
    let turns = st.codex.turns(&program, &thread, 8).ok()?;
    let new: Vec<&Value> = turns.iter().filter(|x| x["startedAt"].as_i64().unwrap_or(0) >= sent - 2).collect();
    if new.is_empty() {
        return None;
    }
    let items: Vec<&Value> = new.iter().flat_map(|x| x["items"].as_array().into_iter().flatten()).collect();
    let msgs = |final_only: bool| -> Vec<String> {
        items
            .iter()
            .filter(|i| i["type"] == "agentMessage" && (!final_only || i["phase"] == "final_answer"))
            .filter_map(|i| i["text"].as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect()
    };
    let mut answer = msgs(true);
    if answer.is_empty() {
        answer = msgs(false);
    }
    let images: Vec<String> = items
        .iter()
        .filter(|i| i["type"] == "imageGeneration")
        .filter_map(|i| i["savedPath"].as_str().map(String::from))
        .filter(|p| !p.is_empty())
        .collect();
    let answer = if answer.is_empty() { "(도우미가 글로 답하지 않았어요)".to_string() } else { answer.join("\n\n") };
    Some((answer, images))
}

/// 부탁한 세션의 폴더
fn owner_folder(st: &AppState, owner: &str) -> Result<String, String> {
    st.terms
        .by_sid(owner)
        .map(|t| t.folder)
        .or_else(|| st.codex_host.state(owner).map(|h| h.folder))
        .or_else(|| st.host.state(owner).map(|h| h.folder))
        .or_else(|| st.live.cwd_of(owner))
        .ok_or_else(|| "부탁한 세션의 폴더를 찾지 못했어요".to_string())
}

/// 도우미 트리: owner 세션(단계 level)에 트리의 줄들을 도우미로 붙인다 (4단계까지) → 붙인 수
pub fn attach_helpers(st: &AppState, owner: &str, nodes: &[fleet_core::preset::Preset], level: u8) -> usize {
    if level as usize >= fleet_core::preset::MAX_LEVELS {
        return 0;
    }
    nodes.iter().filter(|n| st.helpers.link_auto(owner, n, level).is_ok()).count()
}

/// 프리셋(저장해 둔 구성)으로 띄운 세션에 그 구성의 도우미 트리를 붙인다 → 붙인 수
pub fn attach_subs(st: &AppState, owner: &str, preset: &str, level: u8) -> usize {
    let Some(p) = st.presets.list().into_iter().find(|x| x.id == preset) else { return 0 };
    attach_helpers(st, owner, &p.helpers, level)
}

/// 뒤에서 도는 하위: Job 처럼 화면 없이 돌리고 마지막 답을 돌려준다 (Claude 는 프리셋의 도구로, Codex·Antigravity 는 읽기만)
fn step_background(st: &AppState, mut a: Ask, link: &Link, p: &fleet_core::preset::Preset) -> Ask {
    let Some(id) = a.run else {
        let folder = match owner_folder(st, &link.owner) {
            Ok(f) => f,
            Err(e) => return fail(a, &e),
        };
        let mut tools = p.tools.clone();
        // 권한 모드를 화면 없는 실행의 허용 도구로 옮긴다 (물어볼 사람이 없다)
        let edits = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
        match p.mode.as_deref() {
            Some("acceptEdits") | Some("auto") => tools.extend(edits.iter().map(|s| s.to_string())),
            Some("bypassPermissions") => tools.extend(edits.iter().chain(["Bash"].iter()).map(|s| s.to_string())),
            _ => {}
        }
        let role_line = if p.desc.is_empty() { format!("당신은 \"{}\" 역할이에요.", link.role) } else { format!("당신은 \"{}\" 역할이에요: {}", link.role, p.desc) };
        let job = fleet_core::job::Job {
            id: format!("sub-{}", link.id),
            file: String::new(),
            name: fleet_core::records::cut(&format!("하위 일: {} ← {}", link.role, a.owner_title), 80),
            folder,
            prompt: format!("[{} 세션의 부탁] {}\n\n{role_line} 화면 없이 돌고 있어 사람에게 물을 수 없어요. 일을 마치면 결과를 마지막 답으로 정리해 주세요.", a.owner_title, a.message),
            check: None,
            tools,
            deny: p.deny.clone(),
            model: p.model.clone(),
            effort: if p.agent == "agy" { None } else { p.effort.clone() },
            session: None,
            timeout_secs: wait_secs(&link) as u64,
            retry: 0,
            artifacts: Vec::new(),
            schedule: None,
        };
        let launch = if p.agent == "claude" { fleet_core::runner::Launch::default() } else { fleet_core::runner::Launch { agent: Some(p.agent.clone()), ..Default::default() } };
        return match st.runner.start_with(job, launch) {
            Ok(id) => {
                a.run = Some(id);
                a.sent = Some(now());
                a.status = "working";
                a
            }
            Err(e) => fail(a, &format!("뒤에서 돌리지 못했어요: {e}")),
        };
    };
    let Some(run) = st.db.get(id) else { return fail(a, "실행 기록이 없어졌어요") };
    match run.status.as_str() {
        "running" => {
            a.status = "working";
            a
        }
        "success" => {
            let mut answer = run.result.clone().filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "(하위가 글로 답하지 않았어요)".into());
            if let Some(d) = run.denied.as_deref().filter(|d| !d.trim().is_empty() && d.trim() != "[]") {
                answer.push_str(&format!("\n\n(권한 때문에 막힌 것: {})", fleet_core::records::cut(d, 400)));
            }
            a.answer = Some(fleet_core::records::cut(&answer, 8000));
            a.status = "done";
            a.done = Some(now());
            a
        }
        "stopped" => fail(a, "뒤에서 돌던 하위 일이 멈췄어요"),
        _ => fail(a, &format!("뒤에서 돌던 하위 일이 실패했어요: {}", run.error.clone().unwrap_or_default())),
    }
}

/// 계층 정리 (5초마다): 부탁한 세션이 끝난 하위 세션은 닫고(아래로 이어서), 할 일 없이 10분 쉰 하위 세션도 닫는다
pub fn tree_tick(st: &AppState) {
    // 앱이 켜진 직후에는 터미널이 다시 열리는 중이라 기다린다
    if now() - st.helpers.born < tree_grace() {
        return;
    }
    let links: Vec<Link> = st.helpers.links().into_iter().filter(|l| (l.auto || l.launched) && l.sid.is_some()).collect();
    if links.is_empty() {
        return;
    }
    let asks: Vec<Ask> = lock(&st.helpers.asks).iter().filter(|a| a.active()).cloned().collect();
    let live: Vec<String> = super::live_agents(&st.live).iter().filter_map(|x| x["sessionId"].as_str().map(String::from)).collect();
    let alive = |sid: &str| st.terms.by_sid(sid).is_some_and(|t| t.alive) || live.iter().any(|x| x == sid) || chan_of(st, sid).is_some();
    let presets = st.presets.list();
    let mut seen = lock(&st.helpers.active_at);
    for l in links {
        // 일회성이면 부탁을 마치고 잠깐 뒤 닫고, 지속이면 부탁한 세션이 끝날 때까지 둔다 (예전 프리셋은 10분 쉬면 닫던 그대로 일회성이 아니면 지속)
        let once = spec_of(&presets, &l).is_some_and(|p| p.once);
        let child = l.sid.clone().unwrap_or_default();
        // 정식 통로 도우미: 부탁한 세션이 끝나면 놓고, 부탁마다 새로면 쉬면 놓는다 (대화는 그 에이전트의 기록에 남음).
        // 세션 번호는 남겨 둔다: 다음 부탁 때 같은 대화를 같은 번호로 다시 연다 (부탁마다 새로는 새 번호)
        if let Some(ch) = chan_of(st, &child) {
            let lent = l.from.is_some();
            let busy = asks.iter().any(|a| a.helper.as_deref() == Some(child.as_str()) || a.owner == child) || ch.running(st, &child);
            let at = seen.entry(child.clone()).or_insert_with(now);
            if busy {
                *at = now();
            } else if (!lent && !alive(&l.owner)) || (once && now() - *at > once_close()) || (lent && now() - *at > LENT_IDLE) {
                ch.stop(st, &child);
                if once || !alive(&l.owner) {
                    st.helpers.clear_sid(&l.id);
                }
                // 부탁마다 새로인 worktree 도우미: 바뀐 것 없는 복사본은 지운다 (바뀐 것이 있으면 넣기·남기기·버리기를 사람이 고름)
                if once {
                    st.workspaces.discard_if_clean(&child);
                }
                seen.remove(&child);
            }
            continue;
        }
        let Some(t) = st.terms.by_sid(&child).filter(|t| t.alive) else {
            seen.remove(&child);
            continue;
        };
        // 빌려준 도우미: 부탁한 세션은 다른 Mac 에 있어 여기서 살았는지 모른다 → 쉬는 시간으로만 닫는다
        let lent = l.from.is_some();
        if !lent && !alive(&l.owner) {
            let _ = st.terms.close(&t.id);
            if once {
                st.workspaces.discard_if_clean(&child);
            }
            seen.remove(&child);
            continue;
        }
        let busy = asks.iter().any(|a| a.helper.as_deref() == Some(child.as_str()) || a.owner == child) || term_group(st, &t) != "idle";
        let at = seen.entry(child.clone()).or_insert_with(now);
        if busy {
            *at = now();
        } else if once && now() - *at > once_close() {
            let _ = st.terms.close(&t.id);
            st.workspaces.discard_if_clean(&child);
            seen.remove(&child);
        } else if !once && (keep_idle() || lent) && now() - *at > if lent { LENT_IDLE } else { idle_close() } {
            let _ = st.terms.close(&t.id);
            seen.remove(&child);
        }
    }
}

/// 꺼져 있는 도우미를 그 연결의 설정으로 띄운다 (부탁한 세션의 폴더에서) → 도우미 세션 id.
/// 작업 공간 설정을 따르고(저장소가 아니면 그냥 폴더에서), 띄운 세션에 그 아래 도우미 트리를 붙인다
fn launch(st: &AppState, link: &Link, p: &fleet_core::preset::Preset) -> Result<String, String> {
    let folder = if link.from.is_some() { super::lend::folder(&st.data_dir)? } else { owner_folder(st, &link.owner)? };
    let body = TermStartBody {
        folder: Some(folder),
        agent: Some(p.agent.clone()),
        model: p.model.clone(),
        effort: p.effort.clone(),
        mode: p.mode.clone(),
        tools: p.tools.clone(),
        deny: p.deny.clone(),
        sandbox: p.sandbox.clone(),
        approval: p.approval.clone(),
        workspace: p.workspace,
        ..Default::default()
    };
    let r = match open_term(st, &body) {
        Err(e) if body.workspace && e.contains("git 저장소") => open_term(st, &TermStartBody { workspace: false, ..body.clone() })?,
        r => r?,
    };
    let sid = r["sid"].as_str().map(String::from).ok_or_else(|| "도우미 세션 id 를 받지 못했어요".to_string())?;
    if r.get("workspace").is_some() {
        st.workspaces.label(&sid, &p.agent, &role_title(&link.role));
    }
    // 사람이 이은 연결(단계 0)은 부탁한 세션을 1단계로 보고 그 아래 2단계부터
    attach_helpers(st, &sid, &p.helpers, link.level.max(1).saturating_add(1));
    Ok(sid)
}

/// 터미널을 띄울 때 넘긴 인자(이어 열 인자) → 일하는 방식 (모델·effort·권한)
pub fn cfg_from_keep(agent: &str, extra: &[String]) -> fleet_core::preset::Preset {
    // 셸 터미널처럼 에이전트가 아닌 것은 Claude Code 로 본다 (구성에는 에이전트만 담긴다)
    let agent = if ["claude", "codex", "agy"].contains(&agent) { agent } else { "claude" };
    let mut p = fleet_core::preset::Preset { agent: agent.to_string(), ..Default::default() };
    let val = |i: usize| extra.get(i + 1).cloned();
    for (i, a) in extra.iter().enumerate() {
        match a.as_str() {
            "--model" | "-m" => p.model = val(i),
            "--effort" => p.effort = val(i),
            "--permission-mode" | "--mode" => p.mode = val(i),
            "-s" => p.sandbox = val(i),
            "-a" => p.approval = val(i),
            "-c" => {
                if let Some(e) = val(i).and_then(|v| v.strip_prefix("model_reasoning_effort=").map(|x| x.trim_matches('"').to_string())) {
                    p.effort = Some(e);
                }
            }
            x => {
                if let Some(t) = x.strip_prefix("--allowedTools=") {
                    p.tools = t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
                } else if let Some(t) = x.strip_prefix("--disallowedTools=") {
                    p.deny = t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
                }
            }
        }
    }
    p
}

/// 세션의 구성: 그 세션의 일하는 방식과, 붙은 도우미들(살아 있는 도우미 세션이면 그 세션에 붙은 도우미까지, 4단계까지).
/// 도우미 줄의 관계(run·workspace·once)는 연결에 담긴 것 그대로, 사람이 고른 세션이면 보이는 세션·대화 이어 가기
pub fn structure_of(st: &AppState, sid: &str, name: &str, level: usize, seen: &mut Vec<String>) -> fleet_core::preset::Preset {
    let cfg = |s: &str| st.terms.by_sid(s).and_then(|t| st.terms.keep_of(&t.id)).map(|k| cfg_from_keep(&k.agent, &k.extra));
    let mut p = cfg(sid).unwrap_or_else(|| fleet_core::preset::Preset { agent: "claude".into(), ..Default::default() });
    p.name = name.to_string();
    if level >= fleet_core::preset::MAX_LEVELS {
        return p;
    }
    let presets = st.presets.list();
    for l in st.helpers.links().into_iter().filter(|l| l.owner == sid && l.peer.is_none()) {
        // 다른 프리셋을 따르는 줄은 따르는 채로 담는다 (아래 도우미는 원본에서 온다)
        if let Some(mut node) = l.spec.clone().filter(|s| s.follow.is_some()) {
            node.id.clear();
            node.name = l.role.clone();
            node.helpers.clear();
            if l.wait_min.is_some() {
                node.wait_min = l.wait_min;
            }
            p.helpers.push(node);
            continue;
        }
        let mut node = spec_of(&presets, &l).unwrap_or_else(|| {
            let mut n = l.sid.as_deref().and_then(cfg).unwrap_or_else(|| fleet_core::preset::Preset { agent: "claude".into(), ..Default::default() });
            n.desc = String::new();
            n
        });
        node.id.clear();
        node.name = l.role.clone();
        // 연결에 따로 적은 기다리는 시간이 있으면 그것을 도우미 줄에 담는다
        if l.wait_min.is_some() {
            node.wait_min = l.wait_min;
        }
        // 그 도우미 세션이 살아 있으면 지금 붙은 도우미들로 (직접 더한 것까지), 아니면 담아 둔 트리 그대로
        if let Some(h) = l.sid.as_deref().filter(|h| st.terms.by_sid(h).is_some_and(|t| t.alive) && !seen.iter().any(|x| x == h)) {
            seen.push(h.to_string());
            let below = structure_of(st, h, &l.role, level + 1, seen);
            if !below.helpers.is_empty() {
                node.helpers = below.helpers;
            }
        }
        p.helpers.push(node);
    }
    p
}

/// 화면에 보일 도우미 정보: 이 세션의 연결과 한 부탁, 받은 부탁
pub fn view(st: &AppState, sid: &str) -> Value {
    let terms = st.terms.list();
    let presets = st.presets.list();
    let links: Vec<Value> = st
        .helpers
        .links()
        .into_iter()
        .filter(|l| l.owner == sid)
        .map(|l| {
            let t = l.sid.as_deref().and_then(|s| terms.iter().find(|t| t.alive && t.sid.as_deref() == Some(s)));
            let title = match (t, l.sid.as_deref()) {
                (Some(t), Some(s)) if t.agent == "codex" => super::codex_title(st, s, t),
                (Some(t), Some(s)) if t.agent == "agy" => super::agy_title(st, s, t),
                (_, Some(s)) => st.db.my_title(s).filter(|x| !x.is_empty()).unwrap_or_else(|| st.live.title_of(s)),
                _ => String::new(),
            };
            let group = t.map(|t| term_group(st, t)).unwrap_or("closed");
            // 정식 통로 도우미: 터미널이 아니라 프로그램용 통로로 도는 대화
            let chan = l.sid.as_deref().and_then(|s| chan_of(st, s));
            let hosted = chan.is_some();
            let group = match (chan, l.sid.as_deref()) {
                (Some(ch), Some(s)) => match ch.state(st, s) {
                    Some(h) if !h.asks.is_empty() => "wait",
                    Some(h) if h.busy => "work",
                    _ => "idle",
                },
                _ => group,
            };
            let title = match chan {
                Some(_) if title.is_empty() => role_title(&l.role),
                _ => title,
            };
            // 다른 Mac 의 도우미: 이 Mac 의 터미널이 아니니 이름은 연결할 때 적어 둔 것으로
            let title = match (&l.peer, &l.peer_label) {
                (Some(_), Some(label)) => label.clone(),
                (Some(_), None) => "다른 Mac 의 도우미".into(),
                _ => title,
            };
            let src = l.preset.as_deref().and_then(|p| presets.iter().find(|x| x.id == p));
            let pr = spec_of(&presets, &l);
            let pr = pr.as_ref();
            json!({
                "id": l.id, "role": l.role, "sid": l.sid, "preset": l.preset,
                "preset_name": src.map(|x| x.name.clone()),
                "spec": l.spec, "launched": l.launched, "terminal": l.terminal,
                "alive": t.is_some() || hosted, "title": title, "group": group, "channel": hosted, "agent": t.map(|t| t.agent.clone()).or_else(|| pr.map(|x| x.agent.clone())),
                "auto": l.auto, "level": l.level, "desc": pr.map(|x| x.desc.clone()).unwrap_or_default(),
                "run": pr.map(|x| if x.background() { "background" } else { "session" }), "workspace": pr.is_some_and(|x| x.workspace), "once": pr.is_some_and(|x| x.once),
                "subs": pr.map(|x| x.helpers.len()).unwrap_or(0),
                "wait_min": l.wait_min, "wait": wait_secs(&l) / 60,
                "peer": l.peer, "from": l.from,
            })
        })
        .collect();
    let (asks, incoming) = st.helpers.asks_of(sid);
    // 이 세션이 도우미 도구를 쓸 수 있나: Claude Code 는 작업 기록 도구 연결로, 앱이 띄운 Codex 는 실행 인자로 붙는다
    let me = terms.iter().find(|t| t.alive && t.sid.as_deref() == Some(sid));
    // Codex 는 앱이 MCP 를 붙여 띄웠을 때만, Antigravity 는 앱이 세션 번호를 주고 띄웠을 때만 도우미 도구를 쓴다
    let can_call = me.is_none_or(|t| match t.agent.as_str() {
        "codex" => t.cmd.iter().any(|c| c.starts_with("mcp_servers.hudson-fleet.")),
        "agy" => t.cmd.iter().any(|c| c.starts_with("HUDSON_FLEET_MCP_SID=")),
        _ => true,
    });
    // 이 세션이 계층으로 띄워진 하위면: 부탁한 세션·역할·단계
    let parent = st.helpers.links().into_iter().find(|l| l.auto && l.sid.as_deref() == Some(sid)).map(|l| json!({ "sid": l.owner, "role": l.role, "level": l.level + 1 }));
    json!({ "links": links, "asks": asks, "incoming": incoming, "can_call": can_call, "parent": parent })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_attached_files() {
        let dir = std::env::temp_dir().join(format!("fleet-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("메모 1.txt");
        std::fs::write(&f, "hello").unwrap();
        let p = f.to_string_lossy().to_string();
        assert_eq!(check_files(&[p.clone(), " ".into()]).unwrap(), vec![p.clone()]);
        assert!(check_files(&[dir.join("없음.txt").to_string_lossy().to_string()]).unwrap_err().contains("없어요"));
        assert!(check_files(&[dir.to_string_lossy().to_string()]).unwrap_err().contains("폴더"));
        assert!(attach_note(std::slice::from_ref(&p)).contains(&format!("- {p}")));
        assert_eq!(file_name_of(&p), "메모 1.txt");
        assert_eq!(file_name_of("/x/.."), "file");
        assert_eq!(url_enc("메모 1.txt"), "%EB%A9%94%EB%AA%A8%201%2Etxt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_asks_across_restart() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        h.link("11111111-2222-3333-4444-555555555555", "그림", Some("aaaaaaaa-2222-3333-4444-555555555555".into()), None, None, None).unwrap();
        let id = h.ask("11111111-2222-3333-4444-555555555555", "세션", Some("그림"), "로고", false, &[], None).unwrap();
        // 보낸 뒤 상태로
        let mut a = h.get(id).unwrap();
        a.status = "working";
        a.sent = Some(now());
        a.helper = Some("aaaaaaaa-2222-3333-4444-555555555555".into());
        a.note = Some("까닭".into());
        h.put(a);
        // 앱을 다시 켬
        let h2 = Helpers::new(&dir);
        let b = h2.get(id).expect("이어 받은 부탁");
        assert_eq!((b.status, b.helper.as_deref(), b.note.as_deref(), b.message.as_str()), ("working", Some("aaaaaaaa-2222-3333-4444-555555555555"), Some("까닭"), "로고"));
        assert!(b.sent.is_some());
        let id2 = h2.ask("11111111-2222-3333-4444-555555555555", "세션", Some("그림"), "둘째", false, &[], None).unwrap();
        assert!(id2 > id, "번호는 이어서");
        // 모르는 상태는 실패로
        assert_eq!(serde_json::from_str::<Vec<Ask>>(r#"[{"id":1,"owner":"o","owner_title":"t","link":"h1","role":"r","helper":null,"message":"m","status":"weird","created":1,"sent":null,"done":null,"answer":null,"error":null,"run":null}]"#).unwrap()[0].status, "failed");
    }

    #[test]
    fn lists_stuck_asks() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let mk = |id: u64, status: &'static str, age: i64, helper: Option<&str>, sent: Option<i64>| Ask {
            id, owner: "o".into(), owner_title: "t".into(), link: "h1".into(), role: "그림".into(), helper: helper.map(String::from), message: "m".into(),
            status, created: now() - age, sent, done: None, answer: None, images: vec![], files: vec![], outputs: vec![], outbox: None, error: None, run: None, fresh: false, remote: None, key: None, turn: None, retried: false,
            note: Some("까닭".into()), cleared: None, screen_sig: 0, still_since: 0, clears: 0, polled: 0, misses: 0, renewed: false, calm: 0, launched: None,
        };
        lock(&h.asks).extend([
            mk(1, "queued", 400, Some("s1"), None),          // 멈춤
            mk(2, "queued", 30, Some("s1"), None),           // 아직 짧음
            mk(3, "working", 400, Some("s1"), Some(now())),  // 보냄
            mk(4, "queued", 400, None, None),                // 도우미 아직 없음 (띄우기 전)
            mk(5, "waiting", 400, Some("s1"), None),         // 메뉴: 세션 쪽 알림으로 보임
        ]);
        let ids: Vec<u64> = h.stuck().iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn reads_leftover_input() {
        let codex = "  Some output\n\n› 그림 다시 그려 줘 abc\n\n  100% context left\n";
        assert_eq!(leftover("codex", codex).as_deref(), Some("그림 다시 그려 줘 abc"));
        assert_eq!(leftover("codex", "› Ask Codex to do anything\n  ? for shortcuts\n"), None, "빈 입력창 안내");
        assert_eq!(leftover("codex", "  Update available\n› 1. Update now\n  2. Skip\n"), None, "메뉴의 고른 줄");
        assert_eq!(leftover("claude", "────\n❯ 쓰다 만 글\n────\n  ⏵⏵ accept edits on\n").as_deref(), Some("쓰다 만 글"));
        assert_eq!(leftover("claude", "❯ Try \"fix lint errors\"\n"), None);
        assert_eq!(leftover("claude", "❯ \n  ? for shortcuts\n"), None);
    }

    #[test]
    fn wait_time_per_link() {
        let base = Link { id: "h1".into(), owner: "o".into(), role: "그림".into(), sid: None, preset: None, spec: None, launched: false, auto: false, level: 0, wait_min: None, peer: None, peer_label: None, from: None, thread: None, terminal: false };
        assert_eq!(wait_secs(&base), 30 * 60, "없으면 30분");
        assert_eq!(wait_secs(&Link { wait_min: Some(120), ..base.clone() }), 120 * 60, "연결마다 정한 시간");
        assert_eq!(wait_secs(&Link { wait_min: Some(0), ..base.clone() }), 30 * 60, "0 은 기본값");
        assert_eq!(wait_secs(&Link { wait_min: Some(99_999), ..base.clone() }), 24 * 60 * 60, "길어야 하루");
        // 연결에 없으면 도우미 줄(프리셋에서 온 spec)의 값, 연결에 적은 값이 먼저
        let spec = fleet_core::preset::Preset { name: "그림".into(), agent: "codex".into(), wait_min: Some(90), ..Default::default() };
        assert_eq!(wait_secs(&Link { spec: Some(spec.clone()), ..base.clone() }), 90 * 60, "도우미 줄의 시간");
        assert_eq!(wait_secs(&Link { spec: Some(spec), wait_min: Some(45), ..base }), 45 * 60, "연결에 적은 시간이 먼저");
    }

    #[test]
    fn links_and_asks() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let me = "2f5f59f1-1272-471a-8988-e5a07524cc80";
        assert!(h.ask(me, "나", None, "그려 줘", false, &[], None).unwrap_err().contains("연결된 도우미가 없어요"));
        assert!(h.link(me, "그림", None, None, None, None).is_err());
        assert!(h.link(me, "그림", Some(me.into()), None, None, None).is_err());
        let id = h.link(me, " 그림 그리기 ", Some("11111111-1111-4111-8111-111111111111".into()), Some("p1".into()), None, None).unwrap();
        // 같은 역할 이름이면 고친다
        assert_eq!(h.link(me, "그림 그리기", None, Some("p2".into()), None, None).unwrap(), id);
        assert_eq!(h.links()[0].preset.as_deref(), Some("p2"));
        h.link(me, "코드 리뷰", None, Some("p3".into()), None, None).unwrap();
        // 프리셋 없이 일하는 방식만 담아도 된다 (역할 이름이 그 설정의 이름이 된다)
        let spec = fleet_core::preset::Preset { name: "아무거나".into(), agent: "codex".into(), once: true, ..Default::default() };
        let sid_only = h.link(me, "번역", None, None, Some(spec), None).unwrap();
        let l = h.links().into_iter().find(|l| l.id == sid_only).unwrap();
        assert_eq!((l.spec.as_ref().unwrap().name.as_str(), l.spec.as_ref().unwrap().agent.as_str(), l.spec.as_ref().unwrap().once), ("번역", "codex", true));
        assert_eq!(spec_of(&[], &l).unwrap().agent, "codex");
        h.unlink(&sid_only).unwrap();
        // 연결이 둘이면 role 을 정해야 하고, 비슷한 이름도 받아 준다
        assert!(h.ask(me, "나", None, "그려 줘", false, &[], None).unwrap_err().contains("그림 그리기"));
        let a = h.ask(me, "나", Some("그림"), "고양이 그려 줘", true, &[], None).unwrap();
        assert_eq!(h.get(a).unwrap().role, "그림 그리기");
        assert_eq!(h.get(a).unwrap().status, "queued");
        assert!(h.get(a).unwrap().fresh, "새로 시작");
        assert!(h.ask(me, "나", Some("그림"), "  ", false, &[], None).is_err());
        // 같은 Mac 도우미: 붙인 파일은 옮기지 않고 부탁 글 끝에 경로를 적는다. 없는 파일이면 부탁하지 않는다
        let f = std::env::temp_dir().join(format!("fleet-attach-local-{}.txt", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        let fp = f.to_string_lossy().to_string();
        let b2 = h.ask(me, "나", Some("코드 리뷰"), "이 파일 봐 줘", false, std::slice::from_ref(&fp), None).unwrap();
        let got = h.get(b2).unwrap();
        assert!(got.message.starts_with("이 파일 봐 줘") && got.message.contains(&format!("첨부 파일 (이 경로에서 읽어 주세요):\n- {fp}")), "{}", got.message);
        assert_eq!(got.files, vec![fp.clone()]);
        assert!(h.ask(me, "나", Some("코드 리뷰"), "x", false, &["/없는/파일.txt".into()], None).unwrap_err().contains("없어요"));
        let _ = std::fs::remove_file(&f);
        let (mine, got) = h.asks_of(me);
        assert_eq!((mine.len(), got.len()), (2, 0));
        // 고치기: 역할 이름·세션·프리셋을 바꾸고, 같은 세션의 다른 연결과 이름이 겹치면 안 된다
        assert!(h.edit(&id, me, "코드 리뷰", None, Some("p1".into()), None, None).unwrap_err().contains("이미"));
        assert!(h.edit(&id, me, "그림", None, None, None, None).is_err());
        assert!(h.edit("h99", me, "그림", None, Some("p1".into()), None, None).is_err());
        assert_eq!(h.edit(&id, me, " 그림·로고 ", None, Some("p9".into()), None, None).unwrap(), id);
        let l = h.links().into_iter().find(|l| l.id == id).unwrap();
        assert_eq!((l.role.as_str(), l.sid.as_deref(), l.preset.as_deref()), ("그림·로고", None, Some("p9")));
        h.unlink(&id).unwrap();
        assert!(h.unlink(&id).is_err());
    }

    #[test]
    fn links_sub_presets_without_touching_manual_links() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let me = "2f5f59f1-1272-471a-8988-e5a07524cc80";
        let node = |name: &str, agent: &str| fleet_core::preset::Preset { name: name.into(), agent: agent.into(), ..Default::default() };
        let manual = h.link(me, "리뷰", None, Some("p9".into()), None, None).unwrap();
        let a = h.link_auto(me, &node("개발", "claude"), 1).unwrap();
        assert_eq!(h.link_auto(me, &node("리뷰", "codex"), 1).unwrap(), manual, "사람이 이은 같은 역할은 그대로");
        let l = |id: &str| h.links().into_iter().find(|l| l.id == id).unwrap();
        assert_eq!((l(&a).auto, l(&a).level, l(&a).spec.as_ref().map(|s| s.agent.clone())), (true, 1, Some("claude".to_string())));
        assert_eq!((l(&manual).auto, l(&manual).preset.as_deref()), (false, Some("p9")));
        // 다시 붙이면 같은 연결, 설정이 바뀌면 띄워 둔 세션은 놓는다
        h.set_sid(&a, "11111111-1111-4111-8111-111111111111");
        assert!(l(&a).launched, "앱이 띄운 도우미");
        assert_eq!(h.link_auto(me, &node("개발", "claude"), 1).unwrap(), a);
        assert!(l(&a).sid.is_some());
        h.link_auto(me, &node("개발", "codex"), 1).unwrap();
        assert_eq!((l(&a).spec.as_ref().map(|s| s.agent.clone()), l(&a).sid.as_deref(), l(&a).launched), (Some("codex".to_string()), None, false));
        // 역할 이름은 40자로 자른다
        let long = h.link_auto(me, &node(&"가".repeat(60), "claude"), 2).unwrap();
        assert_eq!(l(&long).role.chars().count(), 40);
        // 새로 시작할 때 놓는다
        h.set_sid(&a, "11111111-1111-4111-8111-111111111111");
        h.clear_sid(&a);
        assert!(l(&a).sid.is_none() && !l(&a).launched);
    }

    #[test]
    fn refuses_asks_that_would_wait_on_each_other() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-cycle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let (a, b, c) = ("aaaaaaaa-1111-4111-8111-111111111111", "bbbbbbbb-2222-4222-8222-222222222222", "cccccccc-3333-4333-8333-333333333333");
        h.link(b, "리뷰", Some(a.into()), None, None, None).unwrap(); // B 가 A 를 도우미로
        h.link(c, "그림", Some(b.into()), None, None, None).unwrap(); // C 가 B 를 도우미로
        // A 가 B 를 기다리는 중 (A → B 부탁이 도는 중)
        h.push_test(a, b);
        // B 가 A 에게 부탁하면 서로 기다림
        assert!(h.ask(b, "B", Some("리뷰"), "봐 줘", false, &[], None).unwrap_err().contains("기다리는 중"));
        // C 가 B 에게 부탁하는 것은 괜찮다 (B 는 C 를 기다리지 않음)
        assert!(h.ask(c, "C", Some("그림"), "그려 줘", false, &[], None).is_ok());
        assert!(!waits_on(&lock(&h.asks), b, c));
    }

    #[test]
    fn reads_launch_args_back_into_a_config() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let c = cfg_from_keep("claude", &s(&["--model", "opus", "--effort", "high", "--permission-mode", "plan", "--allowedTools=Read,Bash(git log:*)", "--disallowedTools=Bash(git push:*)"]));
        assert_eq!((c.model.as_deref(), c.effort.as_deref(), c.mode.as_deref()), (Some("opus"), Some("high"), Some("plan")));
        assert_eq!((c.tools.len(), c.deny.len()), (2, 1));
        let x = cfg_from_keep("codex", &s(&["-m", "gpt-5", "-c", "model_reasoning_effort=\"low\"", "-s", "read-only", "-a", "never"]));
        assert_eq!((x.agent.as_str(), x.model.as_deref(), x.effort.as_deref(), x.sandbox.as_deref(), x.approval.as_deref()), ("codex", Some("gpt-5"), Some("low"), Some("read-only"), Some("never")));
        assert_eq!(cfg_from_keep("", &[]).agent, "claude");
    }

    #[test]
    fn reads_an_empty_claude_input_box() {
        assert!(claude_input_empty("❯ \n  ? for shortcuts\n"));
        assert!(claude_input_empty("─────\n❯ Try \"refactor <filepath>\"\n─────\n  ⏵⏵ accept edits on (shift+tab to cycle)\n"), "권한 모드 + 예시 글");
        assert!(!claude_input_empty("❯ 쓰다 만 글\n  ⏵⏵ accept edits on (shift+tab to cycle)\n"));
        assert!(!claude_input_empty("Booting...\n"));
    }

    #[test]
    fn backs_off_while_the_other_mac_is_unreachable() {
        // 닿으면 2초마다, 이어서 닿지 않으면 늘려 가며 60초까지 (30분 내내 2초마다 붙어 보지 않게)
        let gaps: Vec<i64> = (0..9).map(remote_gap).collect();
        assert_eq!(gaps, vec![2, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(remote_gap(u32::MAX), 60);
        // 30분 동안 닿지 않으면 붙어 보는 횟수 (예전에는 2초마다 → 900번)
        let (mut t, mut n, mut misses) = (0, 0, 0);
        while t < 30 * 60 {
            n += 1;
            misses += 1;
            t += remote_gap(misses);
        }
        assert!(n < 40, "{n}");
    }

    #[test]
    fn starts_a_resent_remote_ask_only_once() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let me = "2f5f59f1-1272-471a-8988-e5a07524cc80";
        h.link_lent(me, "그림", "다른 Mac", None, Some("p1".into()), None, None).unwrap();
        // 보내는 쪽 키: 부탁마다 고정, 받는 쪽이 받는 모양
        let first = h.ask(me, "나", Some("그림"), "고양이", false, &[], None).unwrap();
        let key = remote_key(&h.get(first).unwrap());
        assert!(good_key(&key), "{key}");
        assert_eq!(key, remote_key(&h.get(first).unwrap()));
        assert!(!good_key("") && !good_key("a b") && !good_key(&"a".repeat(129)));
        // 받는 쪽: 같은 키가 다시 오면 같은 부탁 (새로 넣지 않음), 다른 키는 새 부탁
        let a = h.ask_keyed(me, "다른 Mac · 나", Some("그림"), "강아지", false, &[], None, Some(&key)).unwrap();
        assert_eq!(h.ask_keyed(me, "다른 Mac · 나", Some("그림"), "강아지", false, &[], None, Some(&key)).unwrap(), a);
        assert_eq!(h.by_key(&key), Some(a));
        let b = h.ask_keyed(me, "다른 Mac · 나", Some("그림"), "강아지", false, &[], None, Some("other-key")).unwrap();
        assert_ne!(a, b);
        assert_eq!(lock(&h.asks).iter().filter(|x| x.message == "강아지").count(), 2);
        // 앱을 다시 켜도 알아본다
        let h2 = Helpers::new(&dir);
        assert_eq!(h2.by_key(&key), Some(a));
        assert_eq!(h2.ask_keyed(me, "다른 Mac · 나", Some("그림"), "강아지", false, &[], None, Some(&key)).unwrap(), a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn knows_when_codex_is_ready() {
        assert!(ready("› Ask Codex to do anything\n  ? for shortcuts\n"));
        assert!(!ready("• Working (3s • esc to interrupt)\n› Ask Codex to do anything\n"));
        assert!(!ready("› 1. Yes, proceed (y)\n  2. No\n  Press enter to confirm or esc to cancel\n"));
        assert!(!ready("Booting...\n"));
    }
}
