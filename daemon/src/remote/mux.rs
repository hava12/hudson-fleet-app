//! 중계 받는 곳: 중계 서버에서 거꾸로 타고 들어온 연결(ssh -R 의 이 Mac 쪽 끝)을 받아 앞 몇 바이트로 갈라 넘긴다.
//! - "SSH-" 로 시작하면 입구 sshd 로 (종단 간 암호화: 노트북의 SSH 가 이 Mac 에서 끝나 중계 서버는 암호문만 본다)
//! - HTTP 는 휴대폰·브라우저 주소(중계 도메인)를 쓸 때만 앱으로. 아니면 "암호화된 연결만 받아요" 로 거절
//!   (예전 노트북 앱이 평문으로 붙으면 무엇을 해야 하는지 알려 준다)
//! 중계 너머에서 연결을 몰아넣어도 멈추지 않게: 동시에 붙잡는 연결 수에 상한(MAX_CONN)을 두고 넘으면 바로 닫는다.
//! 일꾼(스레드)을 못 만들면 그 연결만 닫고, 받는 스레드는 어떤 경우에도 그만두지 않는다 (그만두면 포트가 닫혀
//! 앱을 다시 켤 때까지 중계가 안 되는데, 화면은 "켜짐" 으로 남는다).
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::lock;

/// 평문으로 붙은 예전 연결에 돌려주는 말
pub const E2E_ONLY: &str = "이 Mac 은 이제 중계로 암호화된 연결만 받아요. 이 Mac 에서 연결 코드를 새로 만들어 그 기기에 붙여 넣어 주세요";

/// 동시에 붙잡는 연결 수 상한 (정상: 기기마다 SSH 한두 개 · 휴대폰 주소의 브라우저 연결 몇 개. 연결 하나에 일꾼 둘)
pub const MAX_CONN: usize = 64;

/// 첫 바이트를 기다리는 시간 (SSH·HTTP 는 붙자마자 보낸다. 아무것도 안 보내는 연결이 자리를 오래 잡지 않게)
const HEAD_WAIT: Duration = Duration::from_secs(5);

/// 붙잡은 연결 한 자리 (끝나면 — 일꾼을 못 만들어 버려질 때도 — 돌려준다)
struct Slot(Arc<AtomicUsize>);

impl Slot {
    /// 자리가 있으면 하나 잡는다
    fn take(n: &Arc<AtomicUsize>) -> Option<Slot> {
        n.fetch_update(Ordering::AcqRel, Ordering::Acquire, |c| (c < MAX_CONN).then_some(c + 1)).ok().map(|_| Slot(n.clone()))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 넘길 곳
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    /// 입구 sshd 포트
    pub ssh: u16,
    /// 앱 포트 (중계 도메인을 쓸 때만. 없으면 HTTP 는 거절)
    pub http: Option<u16>,
}

#[derive(Debug, PartialEq)]
pub enum Kind {
    Ssh,
    Http,
    Other,
}

/// 앞 바이트로 가른다: SSH 는 붙자마자 "SSH-2.0-…" 를 먼저 보내고, HTTP 는 "GET " 처럼 대문자 메서드로 시작한다
pub fn classify(head: &[u8]) -> Kind {
    if head.starts_with(b"SSH-") {
        Kind::Ssh
    } else if head.len() >= 4 && head.iter().take_while(|b| b.is_ascii_uppercase()).count() >= 3 && head.contains(&b' ') {
        Kind::Http
    } else {
        Kind::Other
    }
}

pub struct Mux {
    pub port: u16,
    targets: Arc<Mutex<Targets>>,
    /// 지금 붙잡고 있는 연결 수
    active: Arc<AtomicUsize>,
}

impl Mux {
    /// 127.0.0.1 의 빈 포트에서 받기 시작한다 (앱이 꺼질 때까지)
    pub fn start(t: Targets) -> Result<Mux, String> {
        let l = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).map_err(|e| format!("중계 받는 곳을 열지 못했어요: {e}"))?;
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let targets = Arc::new(Mutex::new(t));
        let active = Arc::new(AtomicUsize::new(0));
        let (tg, act) = (targets.clone(), active.clone());
        std::thread::Builder::new()
            .name("hf-relay-mux".into())
            .spawn(move || {
                for s in l.incoming() {
                    let s = match s {
                        Ok(s) => s,
                        // 파일을 더 못 여는 때 등: 잠깐 쉬고 계속 (빈 돌기로 CPU 를 태우지 않게, 받는 스레드는 그만두지 않는다)
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                    };
                    // 자리가 없으면 이 연결은 바로 닫는다 (s 가 버려지며 닫힘)
                    let Some(slot) = Slot::take(&act) else { continue };
                    let t = lock(&tg).clone();
                    // 일꾼을 못 만들면 그 연결만 닫는다 (넘긴 것이 버려지며 자리도 돌아온다)
                    let _ = std::thread::Builder::new().name("hf-relay-conn".into()).spawn(move || {
                        let _slot = slot;
                        handle(s, &t);
                    });
                }
            })
            .map_err(|e| format!("중계 받는 곳을 열지 못했어요: {e}"))?;
        Ok(Mux { port, targets, active })
    }

    pub fn set(&self, t: Targets) {
        *lock(&self.targets) = t;
    }

    /// 지금 붙잡고 있는 연결 수
    pub fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }
}

fn handle(s: TcpStream, t: &Targets) {
    let _ = s.set_nodelay(true);
    let head = peek_head(&s);
    match classify(&head) {
        Kind::Ssh if t.ssh > 0 => pipe(s, t.ssh),
        Kind::Http => match t.http {
            Some(p) => pipe(s, p),
            None => refuse(s),
        },
        _ => {}
    }
}

/// 처음 몇 바이트를 (읽지 않고) 본다. HEAD_WAIT 안에 오지 않으면 빈 것
fn peek_head(s: &TcpStream) -> Vec<u8> {
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let t0 = Instant::now();
    let mut buf = [0u8; 8];
    while t0.elapsed() < HEAD_WAIT {
        match s.peek(&mut buf) {
            Ok(0) => return Vec::new(),
            Ok(n) if n >= 4 || buf[..n].contains(&b' ') => return buf[..n].to_vec(),
            Ok(_) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return Vec::new(),
        }
    }
    Vec::new()
}

/// 이 Mac 안의 그 포트와 양쪽으로 잇는다
fn pipe(a: TcpStream, port: u16) {
    let _ = a.set_read_timeout(None);
    let Ok(b) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(3)) else { return };
    let _ = b.set_nodelay(true);
    let (Ok(mut a2), Ok(mut b2)) = (a.try_clone(), b.try_clone()) else { return };
    // 일꾼을 못 만들면 이 연결은 닫는다 (멈추지 않는다)
    let Ok(up) = std::thread::Builder::new().name("hf-relay-up".into()).spawn(move || {
        let _ = std::io::copy(&mut a2, &mut b2);
        let _ = b2.shutdown(Shutdown::Write);
    }) else {
        return;
    };
    let (mut a, mut b) = (a, b);
    let _ = std::io::copy(&mut b, &mut a);
    let _ = a.shutdown(Shutdown::Write);
    let _ = up.join();
}

/// 평문 HTTP 를 거절한다 (요청은 다 읽지 않고 답만)
fn refuse(mut s: TcpStream) {
    let body = serde_json::json!({ "error": E2E_ONLY, "e2e_only": true }).to_string();
    let res = format!(
        "HTTP/1.1 426 Upgrade Required\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(res.as_bytes());
    let _ = s.flush();
    let mut sink = [0u8; 1024];
    let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = s.read(&mut sink);
    let _ = s.shutdown(Shutdown::Both);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_ssh_from_http() {
        assert_eq!(classify(b"SSH-2.0-OpenSSH_9.9"), Kind::Ssh);
        assert_eq!(classify(b"GET /api/status HTTP/1.1"), Kind::Http);
        assert_eq!(classify(b"POST /api"), Kind::Http);
        assert_eq!(classify(b"\x16\x03\x01\x02"), Kind::Other);
        assert_eq!(classify(b""), Kind::Other);
    }

    #[test]
    fn routes_ssh_and_refuses_plain_http() {
        // 가짜 sshd: 받은 것을 그대로 돌려준다
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let ep = echo.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in echo.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut b = [0u8; 64];
                    while let Ok(n) = s.read(&mut b) {
                        if n == 0 || s.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let m = Mux::start(Targets { ssh: ep, http: None }).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", m.port)).unwrap();
        c.write_all(b"SSH-2.0-test\r\n").unwrap();
        let mut got = [0u8; 14];
        c.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"SSH-2.0-test\r\n");

        let mut h = TcpStream::connect(("127.0.0.1", m.port)).unwrap();
        h.write_all(b"GET /api/status HTTP/1.0\r\n\r\n").unwrap();
        let mut res = String::new();
        let _ = h.read_to_string(&mut res);
        assert!(res.starts_with("HTTP/1.1 426"), "{res}");
        assert!(res.contains("e2e_only"), "{res}");

        // 중계 도메인을 쓰면 HTTP 는 앱으로
        m.set(Targets { ssh: ep, http: Some(ep) });
        let mut h2 = TcpStream::connect(("127.0.0.1", m.port)).unwrap();
        h2.write_all(b"GET / HTTP/1.0\r\n").unwrap();
        let mut back = [0u8; 16];
        h2.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"GET / HTTP/1.0\r\n");
    }

    #[test]
    fn floods_are_capped_and_it_keeps_accepting() {
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let ep = echo.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in echo.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut b = [0u8; 64];
                    while let Ok(n) = s.read(&mut b) {
                        if n == 0 || s.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let m = Mux::start(Targets { ssh: ep, http: None }).unwrap();
        // 아무것도 보내지 않는 연결을 상한보다 40 개 더 몰아넣는다
        let idle: Vec<TcpStream> = (0..MAX_CONN + 40).map(|_| TcpStream::connect(("127.0.0.1", m.port)).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(500));
        assert!(m.active() <= MAX_CONN, "{}", m.active());
        // 넘친 연결은 바로 닫힌다 (읽으면 끝)
        let closed = idle
            .iter()
            .filter(|s| {
                let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
                let mut b = [0u8; 1];
                matches!((&**s).read(&mut b), Ok(0))
            })
            .count();
        assert!(closed >= 40, "닫힌 연결 {closed}");
        // 몰아넣던 쪽이 놓으면 자리가 돌아오고, 정상 연결이 다시 된다
        drop(idle);
        let t0 = Instant::now();
        while m.active() > 0 && t0.elapsed() < HEAD_WAIT + Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(m.active(), 0);
        let mut c = TcpStream::connect(("127.0.0.1", m.port)).unwrap();
        c.write_all(b"SSH-2.0-after\r\n").unwrap();
        let mut got = [0u8; 15];
        c.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"SSH-2.0-after\r\n");
    }
}
