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

use super::{AppState, TermStartBody, busy_on_screen, codex_thread, menu_on_screen, open_term, term_group, which};
use fleet_core::term::TermInfo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// 부탁 하나를 길어야 이만큼 기다린다 (초)
const ASK_TIMEOUT: i64 = 30 * 60;
/// 띄운 도우미가 입력을 받을 때까지 길어야 (초)
const START_TIMEOUT: i64 = 120;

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
    /// 도우미가 꺼져 있을 때 띄울 프리셋 id
    #[serde(default)]
    pub preset: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Ask {
    pub id: u64,
    pub owner: String,
    pub owner_title: String,
    pub link: String,
    pub role: String,
    /// 이 부탁을 맡은 도우미 세션
    pub helper: Option<String>,
    pub message: String,
    pub status: &'static str,
    pub created: i64,
    pub sent: Option<i64>,
    pub done: Option<i64>,
    pub answer: Option<String>,
    /// 도우미가 만든 그림 파일 (Codex 가 저장한 자리)
    pub images: Vec<String>,
    pub error: Option<String>,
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
    asks: Mutex<Vec<Ask>>,
    seq: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    fleet_core::now()
}

/// 연결 값 확인 → (다듬은 역할 이름, 도우미 세션, 프리셋)
fn check_link(owner: &str, role: &str, sid: Option<String>, preset: Option<String>) -> Result<(String, Option<String>, Option<String>), String> {
    let role = role.trim();
    if !fleet_core::records::valid_sid(owner) {
        return Err("부탁할 세션 id 가 올바르지 않아요".into());
    }
    if role.is_empty() || role.chars().count() > 40 {
        return Err("역할 이름을 40자 안으로 적어 주세요 (예: 그림 그리기)".into());
    }
    let sid = sid.filter(|s| !s.trim().is_empty());
    let preset = preset.filter(|s| !s.trim().is_empty());
    if sid.is_none() && preset.is_none() {
        return Err("도우미 세션이나 꺼져 있을 때 띄울 프리셋 중 하나는 골라 주세요".into());
    }
    if sid.as_deref() == Some(owner) {
        return Err("자기 자신을 도우미로 연결할 수는 없어요".into());
    }
    Ok((role.to_string(), sid, preset))
}

impl Helpers {
    pub fn new(data_dir: &std::path::Path) -> Self {
        Self { file: data_dir.join("helpers.json"), asks: Mutex::default(), seq: AtomicU64::new(1) }
    }

    pub fn links(&self) -> Vec<Link> {
        std::fs::read_to_string(&self.file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn write(&self, all: &[Link]) -> Result<(), String> {
        let tmp = self.file.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.file)).map_err(|e| format!("도우미 연결을 적지 못했어요: {e}"))
    }

    /// 연결 (같은 세션에 같은 역할 이름이 있으면 고친다) → id
    pub fn link(&self, owner: &str, role: &str, sid: Option<String>, preset: Option<String>) -> Result<String, String> {
        let (role, sid, preset) = check_link(owner, role, sid, preset)?;
        let role = role.as_str();
        let mut all = self.links();
        let id = match all.iter_mut().find(|l| l.owner == owner && l.role == role) {
            Some(l) => {
                l.sid = sid;
                l.preset = preset;
                l.id.clone()
            }
            None => {
                let id = (1..).map(|n| format!("h{n}")).find(|id| !all.iter().any(|l| &l.id == id)).unwrap_or_default();
                all.push(Link { id: id.clone(), owner: owner.to_string(), role: role.to_string(), sid, preset });
                id
            }
        };
        self.write(&all)?;
        Ok(id)
    }

    /// 만든 연결을 고친다: 역할 이름·도우미 세션·꺼져 있을 때 띄울 프리셋 (도는 부탁은 연결 id 로 이어져 그대로 간다)
    pub fn edit(&self, id: &str, owner: &str, role: &str, sid: Option<String>, preset: Option<String>) -> Result<String, String> {
        let (role, sid, preset) = check_link(owner, role, sid, preset)?;
        let mut all = self.links();
        if all.iter().any(|l| l.owner == owner && l.role == role && l.id != id) {
            return Err(format!("이 세션에 \"{role}\" 역할의 도우미가 이미 있어요. 다른 이름을 적어 주세요"));
        }
        let l = all.iter_mut().find(|l| l.id == id && l.owner == owner).ok_or("그런 도우미 연결이 없어요")?;
        l.role = role;
        l.sid = sid;
        l.preset = preset;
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

    fn set_sid(&self, id: &str, sid: &str) {
        let mut all = self.links();
        if let Some(l) = all.iter_mut().find(|l| l.id == id) {
            l.sid = Some(sid.to_string());
            let _ = self.write(&all);
        }
    }

    /// 부탁을 받는다 → 부탁 번호. role 을 비우면 연결이 하나일 때 그것
    pub fn ask(&self, owner: &str, owner_title: &str, role: Option<&str>, message: &str) -> Result<u64, String> {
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
        let mut asks = lock(&self.asks);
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
            message: message.to_string(),
            status: "queued",
            created: now(),
            sent: None,
            done: None,
            answer: None,
            images: Vec::new(),
            error: None,
            calm: 0,
            launched: None,
        });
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
            error: None,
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
    }

    pub fn cancel(&self, st: &AppState, id: u64) -> Result<(), String> {
        let mut g = lock(&self.asks);
        let a = g.iter_mut().find(|a| a.id == id).ok_or("그런 부탁이 없어요")?;
        if !a.active() {
            return Ok(());
        }
        // 보낸 부탁이면 도우미의 일을 멈춘다 (Esc)
        if a.sent.is_some()
            && let Some(t) = a.helper.as_deref().and_then(|s| st.terms.by_sid(s)).filter(|t| t.alive)
        {
            let _ = st.terms.write(&t.id, b"\x1b");
        }
        a.status = "cancelled";
        a.done = Some(now());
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
pub fn tick(st: &AppState) {
    let active: Vec<Ask> = lock(&st.helpers.asks).iter().filter(|a| a.active()).cloned().collect();
    if active.is_empty() {
        return;
    }
    for a in active {
        let a = step(st, a);
        st.helpers.put(a);
    }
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
    prompt.trim_start().trim_start_matches('❯').trim().is_empty() || lines.iter().rev().take(4).any(|l| l.contains("for shortcuts"))
}

/// 도우미가 일하는 중인가 (Codex 는 화면의 일하는 중 줄, Claude Code 는 그 줄이나 Claude Code 가 알려 준 상태)
fn helper_busy(st: &AppState, t: &TermInfo, screen: &str) -> bool {
    if t.agent == "agy" {
        return fleet_core::agy::busy_on_screen(screen);
    }
    busy_on_screen(screen) || (t.agent != "codex" && term_group(st, t) == "work")
}

fn step(st: &AppState, mut a: Ask) -> Ask {
    if now() - a.created > ASK_TIMEOUT {
        return fail(a, "30분 안에 끝나지 않아 기다리기를 그만뒀어요");
    }
    let Some(link) = st.helpers.links().into_iter().find(|l| l.id == a.link) else {
        return fail(a, "도우미 연결이 없어졌어요");
    };
    // 보내기 전에는 지금 연결된 도우미(사람이 그 사이 다시 연결했을 수 있음), 보낸 뒤에는 보낸 그 도우미
    let pick = if a.sent.is_none() { link.sid.clone().or(a.helper.clone()) } else { a.helper.clone() };
    let term: Option<TermInfo> = pick.and_then(|s| st.terms.by_sid(&s)).filter(|t| t.alive);
    if a.sent.is_none() {
        // 아직 보내기 전: 도우미를 찾거나 띄우고, 쉬는 중일 때 보낸다
        let Some(t) = term else {
            if let Some(at) = a.launched {
                if now() - at > START_TIMEOUT {
                    return fail(a, "도우미를 띄웠지만 입력을 받을 준비가 되지 않았어요");
                }
                return a;
            }
            let Some(pid) = link.preset.clone() else {
                return fail(a, "도우미 세션이 꺼져 있어요. 앱에서 그 세션을 다시 열거나, 도우미 연결에 꺼져 있을 때 띄울 프리셋을 정해 두세요");
            };
            return match launch(st, &link, &pid) {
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
            return a;
        }
        let screen = st.terms.screen_text(&t.id);
        if menu_on_screen(&screen) {
            // 폴더 믿기·허락 메뉴: 사람이 답할 때까지
            a.status = "waiting";
            a.calm = 0;
            return a;
        }
        if !helper_ready(st, &t, &screen) {
            if a.status == "waiting" {
                a.status = if a.launched.is_some() { "starting" } else { "queued" };
            }
            a.calm = 0;
            return a;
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

/// 꺼져 있는 도우미를 프리셋으로 띄운다 (부탁한 세션의 폴더에서) → 도우미 세션 id
fn launch(st: &AppState, link: &Link, preset: &str) -> Result<String, String> {
    let p = st.presets.list().into_iter().find(|p| p.id == preset).ok_or("연결한 프리셋이 없어요")?;
    let folder = st
        .terms
        .by_sid(&link.owner)
        .map(|t| t.folder)
        .or_else(|| st.live.cwd_of(&link.owner))
        .ok_or("부탁한 세션의 폴더를 찾지 못했어요")?;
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
        ..Default::default()
    };
    let r = open_term(st, &body)?;
    r["sid"].as_str().map(String::from).ok_or_else(|| "도우미 세션 id 를 받지 못했어요".into())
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
            json!({
                "id": l.id, "role": l.role, "sid": l.sid, "preset": l.preset,
                "preset_name": l.preset.as_deref().and_then(|p| presets.iter().find(|x| x.id == p)).map(|x| x.name.clone()),
                "alive": t.is_some(), "title": title, "group": group, "agent": t.map(|t| t.agent.clone()),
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
    json!({ "links": links, "asks": asks, "incoming": incoming, "can_call": can_call })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_asks() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let me = "2f5f59f1-1272-471a-8988-e5a07524cc80";
        assert!(h.ask(me, "나", None, "그려 줘").unwrap_err().contains("연결된 도우미가 없어요"));
        assert!(h.link(me, "그림", None, None).is_err());
        assert!(h.link(me, "그림", Some(me.into()), None).is_err());
        let id = h.link(me, " 그림 그리기 ", Some("11111111-1111-4111-8111-111111111111".into()), Some("p1".into())).unwrap();
        // 같은 역할 이름이면 고친다
        assert_eq!(h.link(me, "그림 그리기", None, Some("p2".into())).unwrap(), id);
        assert_eq!(h.links()[0].preset.as_deref(), Some("p2"));
        h.link(me, "코드 리뷰", None, Some("p3".into())).unwrap();
        // 연결이 둘이면 role 을 정해야 하고, 비슷한 이름도 받아 준다
        assert!(h.ask(me, "나", None, "그려 줘").unwrap_err().contains("그림 그리기"));
        let a = h.ask(me, "나", Some("그림"), "고양이 그려 줘").unwrap();
        assert_eq!(h.get(a).unwrap().role, "그림 그리기");
        assert_eq!(h.get(a).unwrap().status, "queued");
        assert!(h.ask(me, "나", Some("그림"), "  ").is_err());
        let (mine, got) = h.asks_of(me);
        assert_eq!((mine.len(), got.len()), (1, 0));
        // 고치기: 역할 이름·세션·프리셋을 바꾸고, 같은 세션의 다른 연결과 이름이 겹치면 안 된다
        assert!(h.edit(&id, me, "코드 리뷰", None, Some("p1".into())).unwrap_err().contains("이미"));
        assert!(h.edit(&id, me, "그림", None, None).is_err());
        assert!(h.edit("h99", me, "그림", None, Some("p1".into())).is_err());
        assert_eq!(h.edit(&id, me, " 그림·로고 ", None, Some("p9".into())).unwrap(), id);
        let l = h.links().into_iter().find(|l| l.id == id).unwrap();
        assert_eq!((l.role.as_str(), l.sid.as_deref(), l.preset.as_deref()), ("그림·로고", None, Some("p9")));
        h.unlink(&id).unwrap();
        assert!(h.unlink(&id).is_err());
    }

    #[test]
    fn refuses_asks_that_would_wait_on_each_other() {
        let dir = std::env::temp_dir().join(format!("fleet-helper-cycle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = Helpers::new(&dir);
        let (a, b, c) = ("aaaaaaaa-1111-4111-8111-111111111111", "bbbbbbbb-2222-4222-8222-222222222222", "cccccccc-3333-4333-8333-333333333333");
        h.link(b, "리뷰", Some(a.into()), None).unwrap(); // B 가 A 를 도우미로
        h.link(c, "그림", Some(b.into()), None).unwrap(); // C 가 B 를 도우미로
        // A 가 B 를 기다리는 중 (A → B 부탁이 도는 중)
        h.push_test(a, b);
        // B 가 A 에게 부탁하면 서로 기다림
        assert!(h.ask(b, "B", Some("리뷰"), "봐 줘").unwrap_err().contains("기다리는 중"));
        // C 가 B 에게 부탁하는 것은 괜찮다 (B 는 C 를 기다리지 않음)
        assert!(h.ask(c, "C", Some("그림"), "그려 줘").is_ok());
        assert!(!waits_on(&lock(&h.asks), b, c));
    }

    #[test]
    fn knows_when_codex_is_ready() {
        assert!(ready("› Ask Codex to do anything\n  ? for shortcuts\n"));
        assert!(!ready("• Working (3s • esc to interrupt)\n› Ask Codex to do anything\n"));
        assert!(!ready("› 1. Yes, proceed (y)\n  2. No\n  Press enter to confirm or esc to cancel\n"));
        assert!(!ready("Booting...\n"));
    }
}
