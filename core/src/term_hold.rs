//! 터미널 지기: 앱 터미널 하나를 앱과 따로 든다. 앱(서버)이 꺼지거나 새로 깔려도 그 안의 프로그램(Claude Code·셸)이 이어 돈다.
//!
//! - 앱 서버가 `<앱> term-hold <spec.json>` 으로 띄운다 (새 세션으로 떼어 내 앱이 꺼져도 남음).
//!   지기는 가상 터미널(PTY)을 열어 프로그램을 띄우고, 유닉스 소켓(`spec.sock`, 나만 읽고 씀)으로 앱 서버를 받는다.
//!   지난 출력(끝의 512KB)을 들고 있다가 서버가 붙으면 먼저 보낸다 (앱을 다시 켜도 화면이 그대로). 잘라 낸 출력의 터미널 모드는 따로 읽어 두었다가
//!   지난 출력 앞에 그 모드를 켜는 신호를 붙인다 (`term_modes`, 인사 v2).
//! - 지기는 어느 쪽도 기다리며 멈추지 않는다: 터미널과 소켓을 모두 막히지 않게(non-blocking) 다루고, 프로그램이 읽지 않는 입력과
//!   서버가 받아 가지 않는 출력은 쌓아 두었다가 받을 수 있을 때 넘긴다 (한 줄기에서 막히는 쓰기를 하면 출력을 못 읽어 프로그램까지 멈춘다).
//! - 주고받는 틀: `[종류 1바이트][길이 4바이트 BE][내용]`.
//!   지기 → 서버: `H` 처음 인사 `{"v","pid","holder","cols","rows"}` · `R` 지난 출력 · `L` 이제부터 새 출력 · `D` 출력 · `X` 끝 `{"code"}`
//!   서버 → 지기: `I` 키 입력 · `Z` 크기 `{"c","r"}` · `K` 신호 `{"sig"}` (프로그램의 프로세스 묶음에)
//! - 프로그램이 끝나면 끝난 코드를 `<소켓>.exit` 에 적고 소켓을 지운 뒤 끝난다. 그 사이 붙은 서버가 없어도 다음에 켜진 서버가 읽는다.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{ErrorKind, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    os::fd::AsRawFd,
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    time::{Duration, Instant},
};

pub const HELLO: u8 = b'H';
pub const REPLAY: u8 = b'R';
pub const LIVE: u8 = b'L';
pub const DATA: u8 = b'D';
pub const EXIT: u8 = b'X';
pub const INPUT: u8 = b'I';
pub const SIZE: u8 = b'Z';
pub const SIGNAL: u8 = b'K';

/// 지기가 띄울 것 (서버가 spec 파일로 넘긴다)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HoldSpec {
    pub sock: PathBuf,
    pub folder: String,
    pub program: String,
    pub args: Vec<String>,
    pub cols: u16,
    pub rows: u16,
    pub title: String,
}

/// 틀 하나를 쓴다 (한 번에 써서 머리만 가고 몸이 못 가는 일을 줄인다)
pub fn write_frame(w: &mut impl Write, kind: u8, data: &[u8]) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(5 + data.len());
    push_frame(&mut buf, kind, data);
    w.write_all(&buf)?;
    w.flush()
}

fn push_frame(buf: &mut Vec<u8>, kind: u8, data: &[u8]) {
    buf.push(kind);
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(data);
}

/// 틀 하나를 읽는다 (다 올 때까지 기다림). 너무 큰 틀(16MB 넘게)은 깨진 것으로 본다
pub fn read_frame(r: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    let n = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if n > FRAME_MAX {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "틀이 너무 커요"));
    }
    let mut data = vec![0u8; n];
    r.read_exact(&mut data)?;
    Ok((head[0], data))
}

/// 끝난 코드를 적는 파일
pub fn exit_file(sock: &std::path::Path) -> PathBuf {
    let mut s = sock.as_os_str().to_owned();
    s.push(".exit");
    PathBuf::from(s)
}

/// 틀 하나의 최대 크기 (넘으면 깨진 것으로 보고 그 연결을 끊는다)
const FRAME_MAX: usize = 16 * 1024 * 1024;
/// 서버가 이만큼 넘게 받아 가지 않으면 그 연결을 끊는다 (서버가 멈춤. 다시 붙으면 지난 출력부터 받는다)
const OUT_MAX: usize = 64 * 1024 * 1024;
/// 프로그램이 읽지 않는 입력은 이만큼까지만 쌓는다
const IN_MAX: usize = 4 * 1024 * 1024;

/// 붙은 서버 하나. 받은 바이트를 모아 틀로 나누고, 보낼 것은 쌓아 두었다가 받을 수 있을 때 보낸다:
/// 지기는 어느 한쪽(서버·프로그램)을 기다리며 멈추지 않는다 (멈추면 출력을 못 읽어 프로그램까지 멈춘다)
struct Client {
    stream: UnixStream,
    inbuf: Vec<u8>,
    out: Vec<u8>,
    sent: usize,
}

impl Client {
    fn new(stream: UnixStream) -> Self {
        Self { stream, inbuf: Vec::new(), out: Vec::new(), sent: 0 }
    }

    fn queue(&mut self, kind: u8, data: &[u8]) {
        if self.sent > 0 && self.sent * 2 >= self.out.len() {
            self.out.drain(..self.sent);
            self.sent = 0;
        }
        push_frame(&mut self.out, kind, data);
    }

    fn pending(&self) -> usize {
        self.out.len() - self.sent
    }

    /// 보낼 수 있는 만큼 보낸다 → 끊겼으면 false
    fn flush(&mut self) -> bool {
        while self.sent < self.out.len() {
            match self.stream.write(&self.out[self.sent..]) {
                Ok(0) => return false,
                Ok(k) => self.sent += k,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        if self.sent == self.out.len() {
            self.out.clear();
            self.sent = 0;
        }
        true
    }
}

/// SIGTERM 을 받음: 프로그램을 끝내고 나도 끝난다 (서버가 지기를 띄우다 실패했을 때)
static TERM_ASKED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_: libc::c_int) {
    TERM_ASKED.store(true, Ordering::SeqCst);
}

/// `<앱> term-hold <spec.json>` 의 몸통 → 끝난 코드 (지기 자신의)
pub fn run(spec_path: &str) -> i32 {
    let spec: HoldSpec = match std::fs::read_to_string(spec_path).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(s) => s,
        None => return 2,
    };
    let _ = std::fs::remove_file(spec_path);
    // SAFETY: 이 프로세스의 신호 처리 바꾸기 (끊긴 서버에 쓰다 죽지 않게, 앱이 꺼질 때 따라 끝나지 않게).
    // 프로그램은 이 무시를 물려받지 않는다 (spawn_in_pty 가 exec 전에 기본으로 되돌림)
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
    }
    hold(&spec)
}

fn set_nonblocking(fd: i32) {
    // SAFETY: 열린 fd 의 상태 플래그만 바꾼다
    unsafe {
        let fl = libc::fcntl(fd, libc::F_GETFL);
        if fl >= 0 {
            libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
        }
    }
}

/// 프로그램에 쌓인 입력을 받을 수 있는 만큼 넣는다
fn pump_input(master: &mut std::fs::File, pending: &mut Vec<u8>) -> bool {
    let mut done = 0;
    let mut open = true;
    while done < pending.len() {
        match master.write(&pending[done..]) {
            Ok(0) => break,
            Ok(k) => done += k,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => {
                open = false;
                break;
            }
        }
    }
    pending.drain(..done);
    open
}

/// 프로그램을 띄우고 서버를 받으며 들고 있는다
pub fn hold(spec: &HoldSpec) -> i32 {
    let fail = |msg: String| {
        let _ = std::fs::write(exit_file(&spec.sock), json!({ "code": null, "error": msg }).to_string());
        let _ = std::fs::remove_file(&spec.sock);
        1
    };
    // 소켓을 먼저 연다: 프로그램을 띄우기 전에 서버가 붙을 수 있게 (띄우다 실패하면 끝난 파일로 까닭을 안다)
    let _ = std::fs::remove_file(&spec.sock);
    let _ = std::fs::remove_file(exit_file(&spec.sock));
    let listener = match UnixListener::bind(&spec.sock) {
        Ok(l) => l,
        Err(e) => return fail(format!("소켓을 열지 못했어요: {e}")),
    };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&spec.sock, std::fs::Permissions::from_mode(0o600));
    }
    let _ = listener.set_nonblocking(true);
    let (mut master, mut child, ws) = match crate::term::spawn_in_pty(&spec.folder, &spec.program, &spec.args, spec.cols, spec.rows, &spec.title) {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    set_nonblocking(master.as_raw_fd());
    let pid = child.id() as i32;
    let me = std::process::id();
    let (mut cols, mut rows) = (ws.ws_col, ws.ws_row);
    let mut ring: Vec<u8> = Vec::new();
    // 지난 출력(ring) 맨 앞의 터미널 모드
    let mut ring_base = crate::term_modes::Modes::default();
    let mut clients: Vec<Client> = Vec::new();
    let mut input: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut exited_at: Option<Instant> = None;
    let mut term_at: Option<Instant> = None;
    let mut master_open = true;
    let mut last_data = Instant::now();
    loop {
        // 기다릴 것: 터미널 출력(과 입력을 받을 자리), 새 서버, 붙은 서버들의 입력(과 보낼 자리)
        let mut fds: Vec<libc::pollfd> = Vec::with_capacity(2 + clients.len());
        let mev = libc::POLLIN | if input.is_empty() { 0 } else { libc::POLLOUT };
        fds.push(libc::pollfd { fd: if master_open { master.as_raw_fd() } else { -1 }, events: mev, revents: 0 });
        fds.push(libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        for c in &clients {
            let ev = libc::POLLIN | if c.pending() > 0 { libc::POLLOUT } else { 0 };
            fds.push(libc::pollfd { fd: c.stream.as_raw_fd(), events: ev, revents: 0 });
        }
        // SAFETY: fds 는 살아 있는 pollfd 배열
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 250) };
        if n < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            break;
        }
        // 끝내 달라는 SIGTERM: 프로그램에 SIGTERM, 3초 뒤에도 남으면 SIGKILL
        if TERM_ASKED.swap(false, Ordering::SeqCst) && term_at.is_none() {
            term_at = Some(Instant::now());
            // SAFETY: 이 터미널의 프로세스 묶음(= setsid 한 자식 pid)에 신호
            unsafe { libc::kill(-pid, libc::SIGTERM) };
        }
        if term_at.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) && exited_at.is_none() {
            // SAFETY: 위와 같음
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            term_at = Some(Instant::now() + Duration::from_secs(3600));
        }
        // 터미널 출력: 읽을 수 있는 만큼 (한 번에 1MB 까지: 다른 일도 하게) → 지난 출력에 더하고 붙은 서버들에 쌓는다
        if master_open && fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            let mut got = 0;
            loop {
                match master.read(&mut chunk) {
                    Ok(0) => {
                        master_open = false;
                        break;
                    }
                    Ok(k) => {
                        last_data = Instant::now();
                        ring.extend_from_slice(&chunk[..k]);
                        // 두 배까지 쌓았다가 한 번에 자른다 (조각마다 512KB 를 당기면 큰 출력에서 느려진다). 잘린 출력의 모드는 읽어 둔다
                        if ring.len() > 2 * crate::term::KEEP {
                            let cut = ring.len() - crate::term::KEEP;
                            ring_base.feed(&ring[..cut]);
                            ring.drain(..cut);
                        }
                        for c in clients.iter_mut() {
                            c.queue(DATA, &chunk[..k]);
                        }
                        got += k;
                        if got > 1024 * 1024 {
                            break;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    // 프로그램이 끝나 부 장치가 모두 닫히면 EIO
                    Err(_) => {
                        master_open = false;
                        break;
                    }
                }
            }
        }
        // 새 서버: 인사, 지난 출력, 이제부터 (보내는 것은 아래에서 받을 수 있는 만큼)
        if fds[1].revents != 0 {
            while let Ok((stream, _)) = listener.accept() {
                let _ = stream.set_nonblocking(true);
                let mut c = Client::new(stream);
                // v2: 지난 출력 앞에 그 시작 때의 터미널 모드를 켜는 신호를 붙인다 (서버는 v1 지기의 Codex 면 모드를 스스로 채움)
                let hello = json!({ "v": 2, "pid": pid, "holder": me, "cols": cols, "rows": rows }).to_string();
                c.queue(HELLO, hello.as_bytes());
                c.queue(REPLAY, &crate::term_modes::replay(&ring_base, &ring, crate::term::KEEP));
                c.queue(LIVE, &[]);
                clients.push(c);
            }
        }
        // 붙은 서버들: 받은 틀을 처리하고, 쌓인 것을 보낸다
        let mut gone = vec![false; clients.len()];
        for (i, c) in clients.iter_mut().enumerate() {
            // 이번에 새로 받은 서버는 fds 에 없다 (보내기만)
            let rev = fds.get(2 + i).map(|f| f.revents).unwrap_or(0);
            if rev & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match c.stream.read(&mut buf) {
                        Ok(0) => {
                            gone[i] = true;
                            break;
                        }
                        Ok(k) => c.inbuf.extend_from_slice(&buf[..k]),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(_) => {
                            gone[i] = true;
                            break;
                        }
                    }
                }
                // 다 온 틀만 꺼낸다
                let mut at = 0;
                while c.inbuf.len() - at >= 5 {
                    let len = u32::from_be_bytes([c.inbuf[at + 1], c.inbuf[at + 2], c.inbuf[at + 3], c.inbuf[at + 4]]) as usize;
                    if len > FRAME_MAX {
                        // 틀이 깨졌다: 이 연결은 버린다 (서버가 다시 붙는다)
                        gone[i] = true;
                        break;
                    }
                    if c.inbuf.len() - at < 5 + len {
                        break;
                    }
                    let kind = c.inbuf[at];
                    let data = &c.inbuf[at + 5..at + 5 + len];
                    match kind {
                        INPUT => {
                            if input.len() + data.len() <= IN_MAX {
                                input.extend_from_slice(data);
                            }
                        }
                        SIZE => {
                            let v: serde_json::Value = serde_json::from_slice(data).unwrap_or_default();
                            let (c2, r2) = (v["c"].as_u64().unwrap_or(cols as u64) as u16, v["r"].as_u64().unwrap_or(rows as u64) as u16);
                            let ws = crate::term::winsize(c2, r2);
                            // SAFETY: 열린 주 장치에 창 크기를 알린다 (커널이 앞쪽 프로세스 묶음에 SIGWINCH)
                            unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &ws) };
                            cols = ws.ws_col;
                            rows = ws.ws_row;
                        }
                        SIGNAL => {
                            let v: serde_json::Value = serde_json::from_slice(data).unwrap_or_default();
                            if let Some(sig) = v["sig"].as_i64().filter(|s| [libc::SIGHUP, libc::SIGTERM, libc::SIGKILL, libc::SIGWINCH, libc::SIGINT].contains(&(*s as i32))) {
                                // SAFETY: 이 터미널의 프로세스 묶음(= setsid 한 자식 pid)에 신호
                                unsafe { libc::kill(-pid, sig as i32) };
                            }
                        }
                        _ => {}
                    }
                    at += 5 + len;
                }
                c.inbuf.drain(..at.min(c.inbuf.len()));
            }
            if !gone[i] && (!c.flush() || c.pending() > OUT_MAX) {
                gone[i] = true;
            }
        }
        let mut i = 0;
        clients.retain(|_| {
            let keep = !gone[i];
            i += 1;
            keep
        });
        // 프로그램에 입력 (받을 수 있는 만큼만: 프로그램이 읽지 않아도 지기는 멈추지 않는다)
        if master_open && !input.is_empty() && !pump_input(&mut master, &mut input) {
            input.clear();
        }
        // 프로그램이 끝났나: 부 장치가 다 닫혔거나(EIO), 끝났는데 출력이 잠잠하면
        if exited_at.is_none() && matches!(child.try_wait(), Ok(Some(_))) {
            exited_at = Some(Instant::now());
        }
        let quiet = last_data.elapsed() > Duration::from_millis(300);
        if !master_open || exited_at.is_some_and(|t| t.elapsed() > Duration::from_millis(300) && quiet) {
            break;
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    let x = json!({ "code": code }).to_string();
    let _ = std::fs::write(exit_file(&spec.sock), &x);
    // 쌓인 출력과 끝을 마저 보낸다 (길어야 2초)
    for c in clients.iter_mut() {
        c.queue(EXIT, x.as_bytes());
        let _ = c.stream.set_nonblocking(false);
        let _ = c.stream.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = c.stream.write_all(&c.out[c.sent..]);
    }
    let _ = std::fs::remove_file(&spec.sock);
    drop(master);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, DATA, b"hello").unwrap();
        write_frame(&mut buf, LIVE, &[]).unwrap();
        let mut r = std::io::Cursor::new(buf);
        assert_eq!(read_frame(&mut r).unwrap(), (DATA, b"hello".to_vec()));
        assert_eq!(read_frame(&mut r).unwrap(), (LIVE, Vec::new()));
        assert!(read_frame(&mut r).is_err());
    }

    /// 프로그램이 출력을 쏟아내며 입력을 읽지 않는데 서버가 입력을 많이 보내도 지기가 멈추지 않는다
    /// (예전: 지기가 막히는 쓰기로 입력을 넣다 멈춰 출력을 못 읽고, 프로그램도 출력에서 멈춰 둘 다 영영 멈춤)
    #[test]
    fn does_not_freeze_when_input_and_output_pile_up() {
        let dir = std::env::temp_dir().join(format!("hfhold2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("t2.sock");
        let line = "x".repeat(1000);
        let spec = HoldSpec {
            sock: sock.clone(),
            folder: dir.to_string_lossy().into_owned(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), format!("i=0; while [ $i -lt 300 ]; do echo {line}; i=$((i+1)); done; n=0; while read l; do n=$((n+1)); [ $n -ge 2000 ] && break; done; echo got-$n; read z")],
            cols: 80,
            rows: 24,
            title: "sh".into(),
        };
        let s2 = spec.clone();
        let h = std::thread::spawn(move || hold(&s2));
        let mut a = None;
        for _ in 0..100 {
            if let Ok(s) = UnixStream::connect(&sock) {
                a = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let mut a = a.expect("지기에 붙지 못함");
        // 출력은 읽지 않고 입력 2000줄(22KB)을 먼저 다 보낸다
        let mut many = Vec::new();
        for _ in 0..2000 {
            many.extend_from_slice(b"abcdefghij\n");
        }
        for part in many.chunks(1000) {
            write_frame(&mut a, INPUT, part).unwrap();
        }
        std::thread::sleep(Duration::from_millis(1500));
        // 이제 읽는다: 프로그램이 2000줄을 다 읽었다는 답이 와야 한다
        a.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut seen = Vec::new();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(20) {
            match read_frame(&mut a) {
                Ok((DATA, d)) | Ok((REPLAY, d)) => {
                    seen.extend_from_slice(&d);
                    if String::from_utf8_lossy(&seen).contains("got-2000") {
                        break;
                    }
                }
                Ok(_) => {}
                Err(e) => panic!("읽기 실패: {e}"),
            }
        }
        let text = String::from_utf8_lossy(&seen);
        assert!(text.contains("got-2000"), "끝: {}", &text[text.len().saturating_sub(300)..]);
        write_frame(&mut a, INPUT, b"q\r").unwrap();
        assert_eq!(h.join().unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 지기는 SIGHUP·SIGINT 를 무시하지만 그 안의 프로그램은 물려받지 않는다 (물려받으면 Ctrl-C·[터미널 닫기]가 안 먹는다)
    #[test]
    fn program_does_not_inherit_ignored_signals() {
        let dir = std::env::temp_dir().join(format!("hfhold3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("t3.sock");
        // SAFETY: 이 시험 동안 지기처럼 SIGHUP·SIGINT 를 무시한다 (끝나면 되돌림)
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            libc::signal(libc::SIGINT, libc::SIG_IGN);
        }
        let spec = HoldSpec {
            sock: sock.clone(),
            folder: dir.to_string_lossy().into_owned(),
            program: "/usr/bin/python3".into(),
            args: vec!["-c".into(), "import signal as s; print('HUP-IGN', s.getsignal(s.SIGHUP) == s.SIG_IGN, 'INT-IGN', s.getsignal(s.SIGINT) == s.SIG_IGN, flush=True); input()".into()],
            cols: 80,
            rows: 24,
            title: "py".into(),
        };
        let s2 = spec.clone();
        let h = std::thread::spawn(move || hold(&s2));
        let mut a = None;
        for _ in 0..100 {
            if let Ok(s) = UnixStream::connect(&sock) {
                a = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let mut a = a.expect("지기에 붙지 못함");
        a.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        // 프로그램은 답을 찍고 입력을 기다린다 (바로 끝나면 붙기 전에 지기가 끝날 수 있다): 답을 본 뒤 Enter
        let mut seen = Vec::new();
        let mut sent = false;
        while let Ok((k, d)) = read_frame(&mut a) {
            if k == DATA || k == REPLAY {
                seen.extend_from_slice(&d);
            }
            if !sent && String::from_utf8_lossy(&seen).contains("INT-IGN") {
                write_frame(&mut a, INPUT, b"\r").unwrap();
                sent = true;
            }
            if k == EXIT {
                break;
            }
        }
        let _ = h.join();
        // SAFETY: 되돌림
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            libc::signal(libc::SIGINT, libc::SIG_DFL);
        }
        let text = String::from_utf8_lossy(&seen);
        assert!(text.contains("HUP-IGN False INT-IGN False"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn holds_a_program_and_lets_servers_come_and_go() {
        let dir = std::env::temp_dir().join(format!("hfhold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("t1.sock");
        let spec = HoldSpec {
            sock: sock.clone(),
            folder: dir.to_string_lossy().into_owned(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "echo first; read a; echo got:$a; read b; exit 7".into()],
            cols: 90,
            rows: 25,
            title: "sh".into(),
        };
        let s2 = spec.clone();
        let h = std::thread::spawn(move || hold(&s2));
        let connect = || {
            for _ in 0..100 {
                if let Ok(s) = UnixStream::connect(&sock) {
                    return s;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            panic!("지기에 붙지 못함");
        };
        // 첫 서버: 인사·지난 출력·이제부터
        let mut a = connect();
        let (k, hello) = read_frame(&mut a).unwrap();
        assert_eq!(k, HELLO);
        let hello: serde_json::Value = serde_json::from_slice(&hello).unwrap();
        assert_eq!((hello["cols"].as_u64(), hello["rows"].as_u64()), (Some(90), Some(25)));
        assert!(hello["pid"].as_i64().unwrap() > 0);
        assert_eq!(hello["holder"].as_u64(), Some(std::process::id() as u64));
        assert_eq!(read_frame(&mut a).unwrap().0, REPLAY);
        assert_eq!(read_frame(&mut a).unwrap().0, LIVE);
        std::thread::sleep(Duration::from_millis(300));
        // 서버가 떠나도(앱이 꺼짐) 프로그램은 그대로
        drop(a);
        std::thread::sleep(Duration::from_millis(200));
        // 다시 켜진 서버: 지난 출력에 첫 줄이 있다
        let mut b = connect();
        assert_eq!(read_frame(&mut b).unwrap().0, HELLO);
        let (k, replay) = read_frame(&mut b).unwrap();
        assert_eq!(k, REPLAY);
        assert!(String::from_utf8_lossy(&replay).contains("first"), "{}", String::from_utf8_lossy(&replay));
        assert_eq!(read_frame(&mut b).unwrap().0, LIVE);
        write_frame(&mut b, SIZE, br#"{"c":120,"r":40}"#).unwrap();
        write_frame(&mut b, INPUT, "안녕\r".as_bytes()).unwrap();
        let mut seen = String::new();
        let mut code = None;
        b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        while let Ok((k, d)) = read_frame(&mut b) {
            match k {
                DATA => {
                    seen.push_str(&String::from_utf8_lossy(&d));
                    if seen.contains("got:안녕") && code.is_none() {
                        write_frame(&mut b, INPUT, b"x\r").unwrap();
                        code = Some(None);
                    }
                }
                EXIT => {
                    code = Some(serde_json::from_slice::<serde_json::Value>(&d).unwrap()["code"].as_i64());
                    break;
                }
                _ => {}
            }
        }
        assert!(seen.contains("got:안녕"), "{seen}");
        assert_eq!(code, Some(Some(7)));
        assert_eq!(h.join().unwrap(), 0);
        assert!(!sock.exists(), "끝나면 소켓을 지운다");
        assert!(std::fs::read_to_string(exit_file(&sock)).unwrap().contains("\"code\":7"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
