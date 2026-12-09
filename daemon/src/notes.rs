//! 알림 우체통: 서버가 띄울 알림(세션이 끝남·답을 기다림, 승인 필요, 예약)을 모아 두고, 네이티브 앱이 2초마다 가져가
//! 앱 이름으로 띄운다 — 누르면 그 화면(세션 탭 등)으로 간다.
//! 앱이 최근에 가져가지 않았으면(앱이 꺼져 있거나 브라우저로만 볼 때) 예전처럼 osascript 알림으로 띄운다.
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

/// 기억해 두는 알림 수
const KEEP: usize = 50;
/// 앱이 이만큼 안에 가져갔으면 앱이 띄운다
const APP_ALIVE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Notes {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    last: u64,
    items: VecDeque<Value>,
    polled: Option<Instant>,
}

impl Notes {
    /// 알림 하나를 넣는다. target 은 누르면 갈 곳(웹 주소의 #…, 예: "#session-<id>").
    /// 앱이 가져갈 수 있으면 true — 그러면 osascript 로 따로 띄우지 않는다
    pub fn push(&self, title: &str, body: &str, target: Option<&str>) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.last += 1;
        let id = g.last;
        g.items.push_back(json!({ "id": id, "title": title, "body": body, "target": target, "at": fleet_core::now() }));
        while g.items.len() > KEEP {
            g.items.pop_front();
        }
        g.polled.is_some_and(|t| t.elapsed() < APP_ALIVE)
    }

    /// 앱이 가져간다: after 보다 뒤의 알림. after 가 없으면(앱이 막 켜짐) 지난 알림은 주지 않고 마지막 번호만 준다
    pub fn take(&self, after: Option<u64>) -> Value {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.polled = Some(Instant::now());
        let notes: Vec<Value> = match after {
            Some(a) => g.items.iter().filter(|n| n["id"].as_u64().unwrap_or(0) > a).cloned().collect(),
            None => Vec::new(),
        };
        json!({ "last": g.last, "notes": notes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_notes_to_the_app_only_while_it_polls() {
        let n = Notes::default();
        // 앱이 아직 가져간 적 없으면 osascript 로 (false)
        assert!(!n.push("세션 끝났습니다", "~/a", Some("#session-1")));
        // 앱이 막 켜지면 지난 것은 주지 않고 번호만
        let first = n.take(None);
        assert_eq!(first["last"], 1);
        assert_eq!(first["notes"].as_array().unwrap().len(), 0);
        // 그 뒤의 알림은 앱이 띄운다 (true)
        assert!(n.push("세션 입력을 기다립니다", "~/b", Some("#session-2")));
        let next = n.take(Some(1));
        assert_eq!(next["notes"][0]["target"], "#session-2");
        assert_eq!(next["last"], 2);
        assert_eq!(n.take(Some(2))["notes"].as_array().unwrap().len(), 0);
    }
}
