//! 터미널 지기: 앱 터미널 하나를 앱과 따로 든다. 앱(서버)이 꺼지거나 새로 깔려도 그 안의 프로그램(Claude Code·셸)이 이어 돈다.
//!
//! - 앱 서버가 `<앱> term-hold <spec.json>` 으로 띄운다 (새 세션으로 떼어 내 앱이 꺼져도 남음).
//!   지기는 가상 터미널(PTY)을 열어 프로그램을 띄우고, 유닉스 소켓(`spec.sock`, 나만 읽고 씀)으로 앱 서버를 받는다.
//!   지난 출력(끝의 512KB)을 들고 있다가 서버가 붙으면 먼저 보낸다 (앱을 다시 켜도 화면이 그대로).
//! - 주고받는 틀: `[종류 1바이트][길이 4바이트 BE][내용]`.
//!   지기 → 서버: `H` 처음 인사 `{"v","pid","cols","rows"}` · `R` 지난 출력 · `L` 이제부터 새 출력 · `D` 출력 · `X` 끝 `{"code"}`
//!   서버 → 지기: `I` 키 입력 · `Z` 크기 `{"c","r"}` · `K` 신호 `{"sig"}` (프로그램의 프로세스 묶음에)
//! - 프로그램이 끝나면 끝난 코드를 `<소켓>.exit` 에 적고 소켓을 지운 뒤 끝난다. 그 사이 붙은 서버가 없어도 다음에 켜진 서버가 읽는다.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{Read, Write},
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

/// 틀 하나를 쓴다
pub fn write_frame(w: &mut impl Write, kind: u8, data: &[u8]) -> std::io::Result<()> {
    let mut head = [0u8; 5];
    head[0] = kind;
    head[1..].copy_from_slice(&(data.len() as u32).to_be_bytes());
    w.write_all(&head)?;
    w.write_all(data)?;
    w.flush()
}

/// 틀 하나를 읽는다 (다 올 때까지 기다림). 너무 큰 틀(16MB 넘게)은 깨진 것으로 본다
pub fn read_frame(r: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    let n = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if n > 16 * 1024 * 1024 {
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

/// 붙은 서버 하나: 받은 바이트를 모아 틀로 나눈다
struct Client {
    stream: UnixStream,
    inbuf: Vec<u8>,
}

/// `<앱> term-hold <spec.json>` 의 몸통 → 끝난 코드 (지기 자신의)
pub fn run(spec_path: &str) -> i32 {
    let spec: HoldSpec = match std::fs::read_to_string(spec_path).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(s) => s,
        None => return 2,
    };
    let _ = std::fs::remove_file(spec_path);
    // SAFETY: 이 프로세스의 신호 처리 바꾸기 (끊긴 서버에 쓰다 죽지 않게, 앱이 꺼질 때 따라 끝나지 않게)
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
    }
    hold(&spec)
}

/// 프로그램을 띄우고 서버를 받으며 들고 있는다
pub fn hold(spec: &HoldSpec) -> i32 {
    let fail = |msg: String| {
        let _ = std::fs::write(exit_file(&spec.sock), json!({ "code": null, "error": msg }).to_string());
        1
    };
    let (mut master, mut child, ws) = match crate::term::spawn_in_pty(&spec.folder, &spec.program, &spec.args, spec.cols, spec.rows, &spec.title) {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    let _ = std::fs::remove_file(&spec.sock);
    let _ = std::fs::remove_file(exit_file(&spec.sock));
    let listener = match UnixListener::bind(&spec.sock) {
        Ok(l) => l,
        Err(e) => {
            let _ = child.kill();
            return fail(format!("소켓을 열지 못했어요: {e}"));
        }
    };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&spec.sock, std::fs::Permissions::from_mode(0o600));
    }
    let _ = listener.set_nonblocking(true);
    let pid = child.id() as i32;
    let (mut cols, mut rows) = (ws.ws_col, ws.ws_row);
    let mut ring: Vec<u8> = Vec::new();
    let mut clients: Vec<Client> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut exited_at: Option<Instant> = None;
    let mut master_open = true;
    let mut last_data = Instant::now();
    loop {
        // 기다릴 것: 터미널 출력, 새 서버, 붙은 서버들의 입력
        let mut fds: Vec<libc::pollfd> = Vec::with_capacity(2 + clients.len());
        fds.push(libc::pollfd { fd: if master_open { master.as_raw_fd() } else { -1 }, events: libc::POLLIN, revents: 0 });
        fds.push(libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        for c in &clients {
            fds.push(libc::pollfd { fd: c.stream.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        }
        // SAFETY: fds 는 살아 있는 pollfd 배열
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 250) };
        if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            break;
        }
        // 터미널 출력 → 지난 출력에 더하고 붙은 서버들에
        if master_open && fds[0].revents != 0 {
            match master.read(&mut chunk) {
                Ok(0) => master_open = false,
                Ok(k) => {
                    last_data = Instant::now();
                    ring.extend_from_slice(&chunk[..k]);
                    if ring.len() > crate::term::KEEP {
                        let cut = ring.len() - crate::term::KEEP;
                        ring.drain(..cut);
                    }
                    clients.retain_mut(|c| write_frame(&mut c.stream, DATA, &chunk[..k]).is_ok());
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted || e.kind() == std::io::ErrorKind::WouldBlock => {}
                // 프로그램이 끝나 부 장치가 모두 닫히면 EIO
                Err(_) => master_open = false,
            }
        }
        // 새 서버: 인사, 지난 출력, 이제부터
        if fds[1].revents != 0 {
            while let Ok((stream, _)) = listener.accept() {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                let mut s = stream;
                let hello = json!({ "v": 1, "pid": pid, "cols": cols, "rows": rows }).to_string();
                if write_frame(&mut s, HELLO, hello.as_bytes()).is_ok() && write_frame(&mut s, REPLAY, &ring).is_ok() && write_frame(&mut s, LIVE, &[]).is_ok() {
                    clients.push(Client { stream: s, inbuf: Vec::new() });
                }
            }
        }
        // 붙은 서버의 입력
        let mut gone = vec![false; clients.len()];
        for (i, c) in clients.iter_mut().enumerate() {
            if fds.get(2 + i).is_none_or(|f| f.revents == 0) {
                continue;
            }
            let mut buf = [0u8; 16 * 1024];
            let _ = c.stream.set_nonblocking(true);
            let r = c.stream.read(&mut buf);
            let _ = c.stream.set_nonblocking(false);
            match r {
                Ok(0) => gone[i] = true,
                Ok(k) => c.inbuf.extend_from_slice(&buf[..k]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => gone[i] = true,
            }
            // 다 온 틀만 꺼낸다
            while c.inbuf.len() >= 5 {
                let len = u32::from_be_bytes([c.inbuf[1], c.inbuf[2], c.inbuf[3], c.inbuf[4]]) as usize;
                if c.inbuf.len() < 5 + len {
                    break;
                }
                let kind = c.inbuf[0];
                let data: Vec<u8> = c.inbuf[5..5 + len].to_vec();
                c.inbuf.drain(..5 + len);
                match kind {
                    INPUT => {
                        let _ = master.write_all(&data);
                    }
                    SIZE => {
                        let v: serde_json::Value = serde_json::from_slice(&data).unwrap_or_default();
                        let (c2, r2) = (v["c"].as_u64().unwrap_or(cols as u64) as u16, v["r"].as_u64().unwrap_or(rows as u64) as u16);
                        let ws = crate::term::winsize(c2, r2);
                        // SAFETY: 열린 주 장치에 창 크기를 알린다 (커널이 앞쪽 프로세스 묶음에 SIGWINCH)
                        unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &ws) };
                        cols = ws.ws_col;
                        rows = ws.ws_row;
                    }
                    SIGNAL => {
                        let v: serde_json::Value = serde_json::from_slice(&data).unwrap_or_default();
                        if let Some(sig) = v["sig"].as_i64().filter(|s| [libc::SIGHUP, libc::SIGTERM, libc::SIGKILL, libc::SIGWINCH, libc::SIGINT].contains(&(*s as i32))) {
                            // SAFETY: 이 터미널의 프로세스 묶음(= setsid 한 자식 pid)에 신호
                            unsafe { libc::kill(-pid, sig as i32) };
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut i = 0;
        clients.retain(|_| {
            let keep = !gone[i];
            i += 1;
            keep
        });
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
    for c in clients.iter_mut() {
        let _ = write_frame(&mut c.stream, EXIT, x.as_bytes());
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
