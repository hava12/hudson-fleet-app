//! 알림 통로 (`GET /api/stream`, 웹소켓): 화면이 자주 묻는 것(세션 목록·대화·바뀐 파일·Tasks 보드…)을 구독하면
//! 서버가 대신 지켜보다가 (그 길을 서버 안에서 불러 답을 견줌) 바뀌었을 때만 답을 통째로 보낸다.
//! 화면은 2초마다 묻지 않아도 바로 바뀌고, 다른 Mac 에서 볼 때도 바뀐 것만 중계를 건넌다 (`/api/peer/<id>/stream`).
//!
//! 화면 → 서버: `{"sub": 길}` · `{"unsub": 길}`. 서버 → 화면: `{"p": 길, "b": 답}` (답은 그 길의 JSON 그대로, 맨 뒤에 둔다)
//! 여러 화면이 같은 길을 구독하면 한 번만 부른다. 부르는 데 오래 걸리는 길은 덜 자주 부르고(CPU 를 길마다 1% 안쪽으로),
//! 큰 답은 덜 자주 보낸다(길마다 초당 200KB 안쪽으로).

use axum::{
    Router,
    body::Body,
    extract::ws::{Message, WebSocket},
    http::{Request, header},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;

/// 구독할 수 있는 길: 화면이 자주 묻고, 아무 일 없으면 답이 그대로인 것만 (시각이 들어 있는 /api/status·/api/remote 는 빼고,
/// 다른 컴퓨터 연결·다른 Mac 으로 가는 길은 넣지 않는다 — 원격으로 붙은 기기가 이 길로 막힌 곳을 보지 못하게)
pub fn allowed(path: &str) -> bool {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let ok = matches!(
        p,
        "/api/sessions"
            | "/api/waiting"
            | "/api/live"
            | "/api/todo"
            | "/api/assignments"
            | "/api/presets"
            | "/api/projects"
            | "/api/board"
            | "/api/session"
            | "/api/session/activity"
            | "/api/session/files"
            | "/api/helpers"
    );
    // 오래 기다리는 물음(wait=)은 빼고
    ok && path.len() <= 400 && !q.split('&').any(|kv| kv.starts_with("wait="))
}

/// 부르는 간격: 0.5초부터, 부르는 데 걸린 시간의 100배 (길마다 CPU 1% 안쪽), 길어야 15초
fn interval(cost: Duration) -> Duration {
    (cost * 100).clamp(Duration::from_millis(500), Duration::from_secs(15))
}

/// 답이 그대로인 채 부른 횟수에 따라 늘리는 간격: 3초 넘게 그대로면 1초, 6초 넘게 그대로면 2초 (바뀌면 다시 0.5초)
fn idle_gap(same: u32) -> Duration {
    match same {
        0..6 => Duration::from_millis(500),
        6..12 => Duration::from_secs(1),
        _ => Duration::from_secs(2),
    }
}

/// 같은 길을 다시 보내기까지: 답 크기를 초당 200KB 로 나눈 만큼 (95KB 대화 → 0.5초, 900KB 보드 → 4.5초)
fn gap(len: usize) -> Duration {
    Duration::from_millis((len / 200) as u64)
}

fn hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

#[derive(Default)]
struct Topic {
    body: Option<Arc<String>>,
    hash: u64,
    /// 마지막으로 부른 때 · 걸린 시간
    at: Option<Instant>,
    cost: Duration,
    /// 마지막으로 보낸 때 (큰 답은 덜 자주)
    sent: Option<Instant>,
    /// 바뀌었지만 아직 보내지 않음
    dirty: bool,
    /// 답이 그대로인 채 부른 횟수 (쉬는 길은 덜 자주)
    same: u32,
    /// 구독하는 화면 수
    subs: usize,
    /// 부르는 중
    busy: bool,
}

/// (길, 답의 해시, 답)
type Push = (String, u64, Arc<String>);

pub struct Hub {
    topics: Mutex<HashMap<String, Topic>>,
    tx: broadcast::Sender<Push>,
    /// 길을 서버 안에서 부를 때 쓰는 이 서버의 Router (서버를 띄울 때 넣는다)
    router: OnceLock<Router>,
}

impl Default for Hub {
    fn default() -> Self {
        Self { topics: Mutex::default(), tx: broadcast::channel(256).0, router: OnceLock::new() }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Hub {
    pub fn set_router(&self, r: Router) {
        let _ = self.router.set(r);
    }

    /// 구독한다 → 지금 가진 답 (아직 없으면 곧 불러 보낸다)
    fn subscribe(&self, path: &str) -> Option<(u64, Arc<String>)> {
        let mut g = lock(&self.topics);
        let t = g.entry(path.to_string()).or_default();
        t.subs += 1;
        t.body.clone().map(|b| (t.hash, b))
    }

    fn unsubscribe(&self, path: &str) {
        if let Some(t) = lock(&self.topics).get_mut(path) {
            t.subs = t.subs.saturating_sub(1);
        }
    }

    /// 무언가 바뀌었을 것 (화면이 쓰기를 보냄): 쉬던 길도 곧바로 다시 부른다
    pub fn kick(&self) {
        for t in lock(&self.topics).values_mut() {
            t.same = 0;
            t.at = None;
        }
    }

    fn current(&self, path: &str) -> Option<(u64, Arc<String>)> {
        let g = lock(&self.topics);
        let t = g.get(path)?;
        t.body.clone().map(|b| (t.hash, b))
    }

    /// 구독하는 화면이 있는 길을 때가 되면 불러 보고, 바뀌었으면 보낸다 (서버가 켜져 있는 동안 돈다)
    pub async fn run(self: Arc<Self>, key: String) {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let mut due = Vec::new();
            let mut flush = Vec::new();
            {
                let mut g = lock(&self.topics);
                g.retain(|_, t| t.subs > 0 || t.busy);
                for (p, t) in g.iter_mut() {
                    if !t.busy && t.at.is_none_or(|a| a.elapsed() >= interval(t.cost).max(idle_gap(t.same))) {
                        t.busy = true;
                        due.push(p.clone());
                    }
                    // 바뀌었지만 큰 답이라 미뤄 둔 것
                    if t.dirty
                        && let Some(b) = &t.body
                        && t.sent.is_none_or(|s| s.elapsed() >= gap(b.len()))
                    {
                        t.dirty = false;
                        t.sent = Some(Instant::now());
                        flush.push((p.clone(), t.hash, b.clone()));
                    }
                }
            }
            for m in flush {
                let _ = self.tx.send(m);
            }
            for p in due {
                let (hub, key) = (self.clone(), key.clone());
                tokio::spawn(async move { hub.refresh(p, &key).await });
            }
        }
    }

    async fn refresh(&self, path: String, key: &str) {
        let t0 = Instant::now();
        let body = self.fetch(&path, key).await;
        let cost = t0.elapsed();
        let mut g = lock(&self.topics);
        let Some(t) = g.get_mut(&path) else { return };
        t.busy = false;
        t.at = Some(Instant::now());
        t.cost = cost;
        let Some(b) = body else { return };
        let h = hash(&b);
        if t.body.is_some() && h == t.hash {
            t.same = t.same.saturating_add(1);
            return;
        }
        t.same = 0;
        let b = Arc::new(b);
        t.hash = h;
        t.body = Some(b.clone());
        if t.sent.is_none_or(|s| s.elapsed() >= gap(b.len())) {
            t.sent = Some(Instant::now());
            t.dirty = false;
            drop(g);
            let _ = self.tx.send((path, h, b));
        } else {
            t.dirty = true;
        }
    }

    /// 그 길을 서버 안에서 부른다 (화면이 부르는 것과 같은 길·같은 검사). 200 이 아니면 None
    async fn fetch(&self, path: &str, key: &str) -> Option<String> {
        use tower::ServiceExt;
        let router = self.router.get()?.clone();
        let req = Request::builder().uri(path).header(header::HOST, "127.0.0.1").header(fleet_core::secret::HEADER, key).body(Body::empty()).ok()?;
        let resp = router.oneshot(req).await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = axum::body::to_bytes(resp.into_body(), 64 << 20).await.ok()?;
        String::from_utf8(bytes.to_vec()).ok()
    }
}

/// 보낼 글: {"p": 길, "b": 답} (답을 맨 뒤에 두어, 받는 쪽이 `,"b":` 뒤를 그대로 잘라 쓸 수 있게)
fn frame(path: &str, body: &str) -> Message {
    Message::Text(format!("{{\"p\":{},\"b\":{}}}", serde_json::to_string(path).unwrap_or_default(), body).into())
}

/// 화면 하나의 통로
pub async fn socket(hub: Arc<Hub>, socket: WebSocket) {
    use futures_util::{SinkExt, StreamExt};
    use tokio::sync::broadcast::error::RecvError;
    let (mut out, mut inp) = socket.split();
    let mut rx = hub.tx.subscribe();
    // 이 화면이 구독한 길 → 마지막으로 보낸 답의 해시
    let mut mine: HashMap<String, u64> = HashMap::new();
    loop {
        tokio::select! {
            m = inp.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                    if let Some(p) = v["sub"].as_str() {
                        if !allowed(p) || mine.contains_key(p) || mine.len() >= 200 {
                            continue;
                        }
                        let cur = hub.subscribe(p);
                        mine.insert(p.to_string(), cur.as_ref().map_or(0, |c| c.0));
                        if let Some((_, b)) = cur
                            && out.send(frame(p, &b)).await.is_err()
                        {
                            break;
                        }
                    } else if let Some(p) = v["unsub"].as_str()
                        && mine.remove(p).is_some()
                    {
                        hub.unsubscribe(p);
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
            m = rx.recv() => match m {
                Ok((p, h, b)) => {
                    if let Some(last) = mine.get_mut(&p)
                        && *last != h
                    {
                        *last = h;
                        if out.send(frame(&p, &b)).await.is_err() {
                            break;
                        }
                    }
                }
                // 늦게 받아 놓친 것이 있으면: 구독한 길마다 지금 답을 (바뀐 것만)
                Err(RecvError::Lagged(_)) => {
                    let mut ok = true;
                    for (p, last) in mine.iter_mut() {
                        if let Some((h, b)) = hub.current(p)
                            && *last != h
                        {
                            *last = h;
                            if out.send(frame(p, &b)).await.is_err() {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            },
        }
    }
    for p in mine.keys() {
        hub.unsubscribe(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_polled_read_paths() {
        assert!(allowed("/api/sessions"));
        assert!(allowed("/api/session/activity?sid=abc&max=200"));
        assert!(allowed("/api/board?days=7"));
        assert!(!allowed("/api/status"));
        assert!(!allowed("/api/remote"));
        assert!(!allowed("/api/peer/x/sessions"));
        assert!(!allowed("/api/%72emote"));
        assert!(!allowed("/api/helper/request?id=1&wait=10"));
        assert!(!allowed(&format!("/api/sessions?x={}", "a".repeat(500))));
    }

    #[test]
    fn paces_by_cost_and_size() {
        assert_eq!(interval(Duration::from_millis(1)), Duration::from_millis(500));
        assert_eq!(interval(Duration::from_millis(20)), Duration::from_secs(2));
        assert_eq!(interval(Duration::from_secs(1)), Duration::from_secs(15));
        assert_eq!(gap(100_000), Duration::from_millis(500));
        assert_eq!(gap(900_000), Duration::from_millis(4500));
        // 답이 그대로면 점점 덜 자주 (바뀌면 0 으로 돌아가 0.5초)
        assert_eq!(idle_gap(0), Duration::from_millis(500));
        assert_eq!(idle_gap(6), Duration::from_secs(1));
        assert_eq!(idle_gap(100), Duration::from_secs(2));
    }

    #[test]
    fn frame_puts_body_last() {
        let Message::Text(t) = frame("/api/session?sid=a\"b", "{\"x\":1}") else { panic!() };
        assert_eq!(t.as_str(), "{\"p\":\"/api/session?sid=a\\\"b\",\"b\":{\"x\":1}}");
        let v: Value = serde_json::from_str(t.as_str()).unwrap();
        assert_eq!(v["b"]["x"], 1);
    }
}
