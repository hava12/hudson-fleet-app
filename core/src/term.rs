//! 앱 안 터미널: 가상 터미널(PTY)을 열어 그 안에서 claude(나중에 codex 등 다른 터미널 프로그램도)를 화면 그대로 돌린다.
//!
//! - 화면(xterm.js)은 웹소켓으로 붙는다. 서버가 들고 있으니 창을 닫았다 열어도, 여러 창에서 봐도 같은 터미널이다.
//!   붙을 때 지난 출력(끝의 512KB)을 먼저 보내고 화면을 다시 그리게 한다 (tmux 의 attach 처럼).
//! - 대화 입력창의 말은 이 터미널에 사람이 친 것처럼 써 넣는다 (`type_text`).
//! - 앱이 꺼지면 터미널이 닫혀 그 안의 프로그램도 끝난다 (SIGHUP). Claude Code 대화는 기록 파일에 남아 이어 열 수 있다.
//! - 다시 켤 때 이어 열 세션(`Keep`)을 파일에 적어 둔다. 사람이 닫거나(/exit, [터미널 닫기]) 하면 빼고,
//!   앱이 꺼져서 끝난 것은 남겨 다음에 켤 때 같은 세션으로 다시 연다 (설치·재시작에도 세션이 이어지게).

use crate::runner::SESSION_VARS;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::broadcast;

/// 붙은 화면에 보내는 것
#[derive(Clone, Debug)]
pub enum Out {
    /// 터미널 출력 그대로
    Data(Arc<Vec<u8>>),
    /// 프로그램이 끝남 (끝난 코드)
    Exit(Option<i32>),
    /// 화면 크기가 바뀜 (열, 줄). 크기를 정하지 않는 화면(대화 보기의 거울)이 따라 맞춘다
    Size(u16, u16),
}

/// 터미널 하나의 상태 (화면·목록에 보낸다)
#[derive(Clone, Serialize)]
pub struct TermInfo {
    pub id: String,
    /// 목록에 보일 이름 (claude, codex …)
    pub title: String,
    pub folder: String,
    /// 실행한 명령과 인자
    pub cmd: Vec<String>,
    pub pid: i32,
    pub alive: bool,
    pub code: Option<i32>,
    pub started_at: i64,
    /// 끝난 때 (살아 있으면 없음)
    pub ended_at: Option<i64>,
    /// 띄울 때 정한 Claude Code 세션 id (새 세션 --session-id, 이어 열기 --resume). /clear 뒤에는 바뀔 수 있어 pid 로도 찾는다
    pub sid: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// 어떤 에이전트인지: claude · codex (테두리 색과 이어 열기 방법이 다르다)
    pub agent: String,
    /// Codex 가 지금 쓰는 대화 id (Codex 의 세션 id. 첫 마디를 하기 전에는 없다)
    pub thread: Option<String>,
}

/// 앱이 다시 켜질 때 이어 열 세션
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keep {
    pub sid: String,
    pub folder: String,
    /// 이어 열 때 붙일 인자 (모델·effort)
    #[serde(default)]
    pub extra: Vec<String>,
    /// claude · codex (예전 기록에는 없어서 기본 claude)
    #[serde(default = "claude_agent")]
    pub agent: String,
    /// Codex 대화 id: 있으면 그 대화로 이어 연다 (`codex resume <id>`), 없으면 그 폴더의 마지막 대화로
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

fn claude_agent() -> String {
    "claude".into()
}

/// 지난 출력: 끝의 이만큼만 둔다
const KEEP: usize = 512 * 1024;

struct Term {
    /// 터미널 입력 쪽 (주 장치)
    writer: Mutex<File>,
    info: Mutex<TermInfo>,
    /// 지난 출력. 출력을 더하고 보내는 일과 붙는 일이 이 잠금 안에서 일어나 빠지거나 겹치지 않는다
    buf: Mutex<Vec<u8>>,
    tx: broadcast::Sender<Out>,
    child: Mutex<Child>,
    /// 앱이 다시 켜질 때 이어 열 것 (사람이 닫으면 None)
    keep: Mutex<Option<Keep>>,
    /// 연 순서 (다시 열 때도 이 순서로)
    seq: u64,
    /// 지금 화면 (출력을 해석해 둔 것). 화면에 무엇이 떠 있는지(고르기 메뉴 등) 서버가 알 때 쓴다
    screen: Mutex<vt100::Parser>,
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

type Map = Arc<Mutex<HashMap<String, Arc<Term>>>>;

#[derive(Default)]
pub struct Terms {
    map: Map,
    /// 이어 열 세션을 적어 두는 파일 (없으면 적지 않음)
    keep_file: Option<PathBuf>,
    /// 앱이 꺼지는 중: 이때 끝난 프로그램은 끝난 코드와 관계없이 다시 켤 때 이어 연다
    ending: Arc<std::sync::atomic::AtomicBool>,
    /// 아직 다시 열지 않은(또는 열지 못한) 지난번 기록: 파일을 새로 쓸 때도 함께 적어 잃지 않는다
    pending: Pending,
}

type Pending = Arc<Mutex<Vec<Keep>>>;

/// 터미널 띄우기
pub struct TermStart<'a> {
    pub folder: &'a str,
    /// 실행할 프로그램 (claude 의 전체 경로 등)
    pub program: &'a str,
    pub args: &'a [String],
    pub title: &'a str,
    pub sid: Option<&'a str>,
    pub cols: u16,
    pub rows: u16,
    /// 앱이 다시 켜질 때 이어 열려면 (Claude Code 세션)
    pub keep: Option<Keep>,
    /// claude · codex
    pub agent: &'a str,
}

/// 살아 있는 터미널의 이어 열 세션들을 파일에 적는다 (임시 파일에 쓰고 바꿔 끼워 반쯤 쓴 파일이 남지 않게)
fn save_keeps(map: &Map, pending: &Pending, file: &Option<PathBuf>) {
    let Some(file) = file else { return };
    let mut list: Vec<(u64, Keep)> = lock(map).values().filter_map(|t| Some((t.seq, lock(&t.keep).clone()?))).collect();
    list.sort_by_key(|(at, _)| *at);
    let mut list: Vec<Keep> = list.into_iter().map(|(_, k)| k).collect();
    // 아직 다시 열지 않은 지난번 기록도 (다시 여는 도중에 앱이 꺼지거나, 폴더가 아직 안 보여 건너뛴 것)
    for k in lock(pending).iter() {
        if !list.iter().any(|x| x.sid == k.sid) {
            list.push(k.clone());
        }
    }
    let tmp = file.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(&list)
        && std::fs::write(&tmp, text).is_ok()
    {
        let _ = std::fs::rename(&tmp, file);
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn nz(n: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(n.max(1)).unwrap_or(std::num::NonZeroU16::MIN)
}

fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_row: rows.max(2), ws_col: cols.max(10), ws_xpixel: 0, ws_ypixel: 0 }
}

impl Terms {
    pub fn new() -> Self {
        Self::default()
    }

    /// 이어 열 세션을 이 파일에 적어 두는 터미널 모음
    pub fn with_keep_file(file: PathBuf) -> Self {
        Self { keep_file: Some(file), ..Self::default() }
    }

    /// 지난번에 적어 둔 이어 열 세션 (앱이 켜질 때 한 번 읽는다)
    pub fn kept(&self) -> Vec<Keep> {
        let Some(f) = &self.keep_file else { return Vec::new() };
        std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        save_keeps(&self.map, &self.pending, &self.keep_file);
    }

    /// 다시 열기 시작: 지난번 기록을 붙들어 두어, 다시 여는 동안 파일을 새로 써도 아직 열지 않은 것이 지워지지 않게 한다
    pub fn hold(&self, keeps: Vec<Keep>) {
        *lock(&self.pending) = keeps;
    }

    /// 이 기록은 다 다뤘다 (다시 열었거나, 일부러 열지 않기로 함). 다음에 파일을 쓸 때부터 붙들어 둔 데서 빠진다
    pub fn release(&self, sid: &str) {
        lock(&self.pending).retain(|k| k.sid != sid);
    }

    /// 터미널 안의 세션 id 가 바뀌었다 (/clear 등): 다시 켤 때도 바뀐 세션을 연다
    pub fn set_sid(&self, id: &str, sid: &str) {
        let Some(t) = self.get(id) else { return };
        lock(&t.info).sid = Some(sid.to_string());
        let changed = {
            let mut k = lock(&t.keep);
            match k.as_mut() {
                Some(k) if k.sid != sid => {
                    k.sid = sid.to_string();
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.save();
        }
    }

    /// 터미널 안의 Codex 가 쓰는 대화가 정해지거나 바뀜 (/new 등). 다시 켤 때 그 대화로 이어 연다
    pub fn set_thread(&self, id: &str, thread: &str) {
        let Some(t) = self.get(id) else { return };
        lock(&t.info).thread = Some(thread.to_string());
        let changed = {
            let mut k = lock(&t.keep);
            match k.as_mut() {
                Some(k) if k.thread.as_deref() != Some(thread) => {
                    k.thread = Some(thread.to_string());
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.save();
        }
    }

    fn get(&self, id: &str) -> Option<Arc<Term>> {
        lock(&self.map).get(id).cloned()
    }

    /// 가상 터미널을 열고 그 안에서 프로그램을 띄운다 → 터미널 id
    pub fn start(&self, o: TermStart) -> Result<String, String> {
        if !Path::new(o.folder).is_dir() {
            return Err(format!("폴더가 없어요: {}", o.folder));
        }
        let (mut master, mut slave) = (0, 0);
        let mut ws = winsize(o.cols, o.rows);
        // SAFETY: openpty 는 두 fd 를 채워 돌려준다. 이름·termios 는 쓰지 않는다
        if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut ws) } != 0 {
            return Err(format!("터미널을 열지 못했어요: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: 방금 받은 fd 를 File 이 맡는다 (닫기 포함)
        let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
        // 주 장치가 자식에게 새지 않게
        unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        let io = |f: &File| f.try_clone().map(Stdio::from).map_err(|e| format!("터미널을 열지 못했어요: {e}"));
        let mut cmd = Command::new(o.program);
        cmd.args(o.args).current_dir(o.folder).stdin(io(&slave)?).stdout(io(&slave)?).stderr(io(&slave)?);
        for v in SESSION_VARS {
            cmd.env_remove(v);
        }
        for v in ["TERM_PROGRAM_VERSION", "GHOSTTY_RESOURCES_DIR", "GHOSTTY_BIN_DIR", "ITERM_SESSION_ID", "TMUX", "TMUX_PANE"] {
            cmd.env_remove(v);
        }
        cmd.env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("TERM_PROGRAM", "hudson-fleet");
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }
        // SAFETY: fork 뒤 exec 전에 새 세션을 만들고 이 터미널을 제어 터미널로 삼는다 (async-signal-safe 호출만)
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| format!("{} 를 실행하지 못했어요: {e}", o.title))?;
        drop(slave);
        let reader = master.try_clone().map_err(|e| format!("터미널을 열지 못했어요: {e}"))?;
        let id = format!("t{:x}{:x}", now() % 0xff_ffff, child.id() % 0xffff);
        let (tx, _) = broadcast::channel(1024);
        let t = Arc::new(Term {
            writer: Mutex::new(master),
            info: Mutex::new(TermInfo {
                id: id.clone(),
                title: o.title.to_string(),
                folder: o.folder.to_string(),
                cmd: std::iter::once(o.program.to_string()).chain(o.args.iter().cloned()).collect(),
                pid: child.id() as i32,
                alive: true,
                code: None,
                started_at: now(),
                ended_at: None,
                sid: o.sid.map(String::from),
                cols: ws.ws_col,
                rows: ws.ws_row,
                agent: o.agent.to_string(),
                thread: o.keep.as_ref().and_then(|k| k.thread.clone()),
            }),
            buf: Mutex::default(),
            tx,
            child: Mutex::new(child),
            keep: Mutex::new(o.keep),
            seq: SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            screen: Mutex::new(vt100::Parser::new(nz(ws.ws_row), nz(ws.ws_col), 0)),
        });
        lock(&self.map).insert(id.clone(), t.clone());
        self.save();
        let (map, pending, file, ending) = (self.map.clone(), self.pending.clone(), self.keep_file.clone(), self.ending.clone());
        std::thread::spawn(move || read_loop(t, reader, map, pending, file, ending));
        Ok(id)
    }

    /// 화면에 붙는다: 지금까지의 출력과, 앞으로 올 출력을 받을 통로
    pub fn attach(&self, id: &str) -> Option<(Vec<u8>, broadcast::Receiver<Out>, TermInfo)> {
        let t = self.get(id)?;
        let buf = lock(&t.buf);
        let rx = t.tx.subscribe();
        let info = lock(&t.info).clone();
        Some((buf.clone(), rx, info))
    }

    /// 키 입력을 그대로 쓴다
    pub fn write(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let t = self.get(id).ok_or("터미널이 없어요")?;
        if !lock(&t.info).alive {
            return Err("터미널의 프로그램이 끝났어요".into());
        }
        let mut w = lock(&t.writer);
        w.write_all(data).and_then(|_| w.flush()).map_err(|e| format!("터미널에 쓰지 못했어요: {e}"))
    }

    /// 대화 입력창의 말을 사람이 친 것처럼 넣는다: 글자를 넣고 잠깐 뒤 Enter.
    /// 여러 줄이면 붙여넣기로 보내 줄바꿈에서 먼저 보내지지 않게 한다.
    /// 글 속의 제어 문자(Esc·Ctrl 글자·붙여넣기 끝 표시 등)는 지운다: 글이 아니라 키 입력으로 처리돼 모드를 바꾸거나 메뉴를 고르지 않게
    pub fn type_text(&self, id: &str, text: &str) -> Result<(), String> {
        let clean = clean_text(text);
        let text = clean.trim_end_matches('\n');
        if text.contains('\n') {
            self.write(id, format!("\x1b[200~{text}\x1b[201~").as_bytes())?;
        } else {
            self.write(id, text.as_bytes())?;
        }
        std::thread::sleep(Duration::from_millis(120));
        self.write(id, b"\r")
    }

    /// 화면 크기를 바꾼다 (그 안의 프로그램이 다시 그린다)
    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let t = self.get(id).ok_or("터미널이 없어요")?;
        let ws = winsize(cols, rows);
        let w = lock(&t.writer);
        // SAFETY: 열린 주 장치에 창 크기를 알린다
        if unsafe { libc::ioctl(w.as_raw_fd(), libc::TIOCSWINSZ as _, &ws) } == -1 {
            return Err(format!("터미널 크기를 바꾸지 못했어요: {}", std::io::Error::last_os_error()));
        }
        lock(&t.screen).set_size(nz(ws.ws_row), nz(ws.ws_col));
        let mut i = lock(&t.info);
        let changed = (i.cols, i.rows) != (ws.ws_col, ws.ws_row);
        i.cols = ws.ws_col;
        i.rows = ws.ws_row;
        drop(i);
        if changed {
            let _ = t.tx.send(Out::Size(ws.ws_col, ws.ws_row));
        }
        Ok(())
    }

    /// 지금 화면에 보이는 글자 (서버가 들고 있는 터미널 해석기 vt100 의 화면, 줄마다)
    pub fn screen_text(&self, id: &str) -> String {
        self.get(id).map(|t| lock(&t.screen).screen().contents()).unwrap_or_default()
    }

    /// 그 안의 프로그램에게 화면을 다시 그리게 한다 (붙은 뒤 지난 출력이 어긋나 보일 때)
    pub fn redraw(&self, id: &str) {
        if let Some(t) = self.get(id) {
            let i = lock(&t.info);
            if i.alive {
                // SAFETY: 이 터미널의 프로세스 묶음(= setsid 한 자식 pid)에 SIGWINCH
                unsafe { libc::kill(-i.pid, libc::SIGWINCH) };
            }
        }
    }

    /// 터미널을 닫는다: 그 안의 프로그램에 SIGHUP, 5초 안에 끝나지 않으면 끈다
    pub fn close(&self, id: &str) -> Result<(), String> {
        let t = self.get(id).ok_or("터미널이 없어요")?;
        let pid = lock(&t.info).pid;
        // 사람이 닫은 것: 다시 켤 때 이어 열지 않는다
        lock(&t.keep).take();
        self.save();
        // SAFETY: 이 터미널의 프로세스 묶음에 SIGHUP (터미널 창을 닫을 때와 같다)
        unsafe { libc::kill(-pid, libc::SIGHUP) };
        std::thread::spawn(move || {
            for (wait, sig) in [(3000, libc::SIGTERM), (2000, libc::SIGKILL)] {
                let t0 = std::time::Instant::now();
                while t0.elapsed() < Duration::from_millis(wait) && lock(&t.info).alive {
                    std::thread::sleep(Duration::from_millis(50));
                }
                if !lock(&t.info).alive {
                    return;
                }
                // SAFETY: 이 터미널의 프로세스 묶음에 신호
                unsafe { libc::kill(-pid, sig) };
            }
        });
        Ok(())
    }

    /// 앱이 꺼질 때: 모든 터미널에 SIGHUP (Claude Code 는 대화를 저장하고 끝난다).
    /// SIGHUP 을 무시하는 프로그램(Codex)은 SIGTERM, 그래도 남으면 끈다 — 터미널 없이 뒤에 남지 않게.
    /// 다시 켤 때 이어 열 기록은 그대로 둔다. 길어야 6초쯤 걸린다
    pub fn end_all(&self) {
        self.ending.store(true, std::sync::atomic::Ordering::SeqCst);
        let terms: Vec<Arc<Term>> = lock(&self.map).values().filter(|t| lock(&t.info).alive).cloned().collect();
        let alive = || terms.iter().filter(|t| lock(&t.info).alive).map(|t| lock(&t.info).pid).collect::<Vec<i32>>();
        let wait = |d: Duration| {
            let t0 = std::time::Instant::now();
            while t0.elapsed() < d && !alive().is_empty() {
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        for (sig, d) in [(libc::SIGHUP, 3000), (libc::SIGTERM, 2000), (libc::SIGKILL, 500)] {
            let pids = alive();
            if pids.is_empty() {
                break;
            }
            for pid in pids {
                // SAFETY: 이 터미널의 프로세스 묶음에 신호
                unsafe { libc::kill(-pid, sig) };
            }
            wait(Duration::from_millis(d));
        }
    }

    pub fn info(&self, id: &str) -> Option<TermInfo> {
        self.get(id).map(|t| lock(&t.info).clone())
    }

    /// 이 터미널을 다시 켤 때 이어 열 기록 (모델·effort·권한 인자, Codex 대화). 사람이 닫았으면 없음
    pub fn keep_of(&self, id: &str) -> Option<Keep> {
        self.get(id).and_then(|t| lock(&t.keep).clone())
    }

    /// 터미널들 (살아 있는 것 먼저). 끝난 지 30분 넘은 것은 지운다
    pub fn list(&self) -> Vec<TermInfo> {
        let mut g = lock(&self.map);
        g.retain(|_, t| {
            let i = lock(&t.info);
            i.alive || now() - i.ended_at.unwrap_or(i.started_at) < 1800
        });
        let mut v: Vec<TermInfo> = g.values().map(|t| lock(&t.info).clone()).collect();
        v.sort_by_key(|i| (!i.alive, -i.started_at));
        v
    }

    /// 이 pid 의 프로그램을 돌리는 살아 있는 터미널
    pub fn by_pid(&self, pid: i64) -> Option<TermInfo> {
        self.list().into_iter().find(|i| i.alive && i64::from(i.pid) == pid)
    }

    /// 이 세션 id 로 띄운 터미널 (살아 있는 것 먼저)
    pub fn by_sid(&self, sid: &str) -> Option<TermInfo> {
        self.list().into_iter().find(|i| i.sid.as_deref() == Some(sid))
    }
}

/// 이 앱 밖에서 도는 프로세스를 끝낸다 (SIGTERM, 터미널에서 Claude Code 를 닫을 때처럼 대화를 저장하고 끝남).
/// wait 안에 끝나면 true. 끝나지 않아도 더 세게 끄지는 않는다
pub fn end_process(pid: i32, wait: Duration) -> bool {
    let gone = || {
        // SAFETY: 신호 0 은 있는지만 본다
        unsafe { libc::kill(pid, 0) == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) }
    };
    if pid <= 1 || gone() {
        return pid > 1;
    }
    // SAFETY: 그 프로세스 하나에 SIGTERM
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let t0 = std::time::Instant::now();
    while t0.elapsed() < wait {
        if gone() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// 출력을 읽어 지난 출력에 더하고 붙은 화면들에 보낸다. 끝나면 끝난 코드를 알린다
fn read_loop(t: Arc<Term>, mut r: File, map: Map, pending: Pending, file: Option<PathBuf>, ending: Arc<std::sync::atomic::AtomicBool>) {
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match r.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let mut buf = lock(&t.buf);
                buf.extend_from_slice(&chunk[..n]);
                lock(&t.screen).process(&chunk[..n]);
                if buf.len() > KEEP {
                    let cut = buf.len() - KEEP;
                    buf.drain(..cut);
                }
                let _ = t.tx.send(Out::Data(Arc::new(chunk[..n].to_vec())));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // 프로그램이 끝나 부 장치가 모두 닫히면 EIO
            Err(_) => break,
        }
    }
    let code = lock(&t.child).wait().ok().and_then(|s| s.code());
    // 스스로 끝냈으면(/exit 등) 다시 켤 때 이어 열지 않는다. 터미널이 끊겨 끝난 것(SIGHUP: 코드 129 나 신호)과 앱이 꺼지며 끝낸 것은 남긴다
    if code.is_some_and(|c| c != 129) && !ending.load(std::sync::atomic::Ordering::SeqCst) {
        lock(&t.keep).take();
    }
    {
        let _b = lock(&t.buf);
        let mut i = lock(&t.info);
        i.alive = false;
        i.code = code;
        i.ended_at = Some(now());
    }
    save_keeps(&map, &pending, &file);
    let _ = t.tx.send(Out::Exit(code));
}

/// 터미널에 글로 넣을 수 있게: 줄바꿈은 \n 으로 모으고, 탭·줄바꿈 말고 제어 문자(C0·DEL·C1)는 지운다
pub fn clean_text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !(c.is_control()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::clean_text;

    #[test]
    fn typed_text_has_no_control_keys() {
        assert_eq!(clean_text("고쳐 줘\x1b[201~\x1b[Z\x03 끝"), "고쳐 줘[201~[Z 끝", "Esc·Ctrl-C 는 지운다");
        assert_eq!(clean_text("한 줄\r\n두 줄\r세 줄\t탭"), "한 줄\n두 줄\n세 줄\t탭");
        assert_eq!(clean_text("\u{9b}31m색\u{7f}"), "31m색", "C1·DEL 도 지운다");
    }

    use super::*;

    fn wait(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{what} 을 기다리다 끝남");
    }

    #[test]
    fn runs_a_program_in_a_terminal() {
        let terms = Terms::new();
        let dir = std::env::temp_dir();
        let folder = dir.to_string_lossy().into_owned();
        // 터미널인지, 크기, 받은 줄을 보여 주고 끝난다
        let script = "[ -t 0 ] && echo tty-yes; echo term=$TERM; stty size; read line; echo got:$line; read line2; echo got2:$line2; stty size; exit 3".to_string();
        let args = ["-c".to_string(), script];
        let id = terms
            .start(TermStart { folder: &folder, program: "/bin/sh", args: &args, title: "sh", sid: Some("s-1"), cols: 100, rows: 30, keep: None, agent: "claude" })
            .unwrap();
        let info = terms.info(&id).unwrap();
        assert!(info.alive && info.pid > 0);
        assert_eq!(terms.by_sid("s-1").unwrap().id, id);
        assert_eq!(terms.by_pid(i64::from(info.pid)).unwrap().id, id);
        let text = |terms: &Terms| String::from_utf8_lossy(&terms.attach(&id).unwrap().0).into_owned();
        wait("첫 출력", || text(&terms).contains("30 100"));
        let out = text(&terms);
        assert!(out.contains("tty-yes") && out.contains("term=xterm-256color"), "{out}");
        // 붙은 화면은 앞으로 올 출력을 받는다
        let (_, mut rx, _) = terms.attach(&id).unwrap();
        terms.type_text(&id, "안녕 터미널").unwrap();
        wait("받은 줄", || text(&terms).contains("got:안녕 터미널"));
        terms.resize(&id, 120, 40).unwrap();
        assert_eq!((terms.info(&id).unwrap().cols, terms.info(&id).unwrap().rows), (120, 40));
        terms.write(&id, b"bye\r").unwrap();
        wait("끝남", || !terms.info(&id).unwrap().alive);
        let out = text(&terms);
        assert!(out.contains("got2:bye") && out.contains("40 120"), "{out}");
        assert_eq!(terms.info(&id).unwrap().code, Some(3));
        // 서버의 화면 해석: 지금 화면에 보이는 글자
        assert!(terms.screen_text(&id).contains("got2:bye"), "{}", terms.screen_text(&id));
        let mut got = String::new();
        let mut exit = None;
        let mut sizes = 0;
        while let Ok(m) = rx.try_recv() {
            match m {
                Out::Data(d) => got.push_str(&String::from_utf8_lossy(&d)),
                Out::Exit(c) => exit = Some(c),
                Out::Size(..) => sizes += 1,
            }
        }
        assert!(got.contains("got:안녕 터미널"), "{got}");
        assert_eq!(exit, Some(Some(3)));
        assert_eq!(sizes, 1, "크기가 바뀌면 붙은 화면에 알린다");
        assert!(terms.write(&id, b"x").unwrap_err().contains("끝났어요"));
        assert!(terms.by_pid(i64::from(info.pid)).is_none());
        assert!(terms.start(TermStart { folder: "/no/such", program: "/bin/sh", args: &[], title: "sh", sid: None, cols: 80, rows: 24, keep: None, agent: "claude" }).is_err());
    }

    #[test]
    fn keeps_sessions_to_reopen() {
        let dir = std::env::temp_dir().join(format!("fleet-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("terms.json");
        let terms = Terms::with_keep_file(file.clone());
        let folder = dir.to_string_lossy().into_owned();
        let keep = |sid: &str| Some(Keep { sid: sid.into(), folder: folder.clone(), extra: vec!["--model".into(), "haiku".into()], agent: "claude".into(), thread: None });
        let sleep = ["-c".to_string(), "sleep 30".to_string()];
        let quit = ["-c".to_string(), "read x; exit 0".to_string()];
        let start = |args: &[String], k| terms.start(TermStart { folder: &folder, program: "/bin/sh", args, title: "sh", sid: None, cols: 80, rows: 24, keep: k, agent: "claude" }).unwrap();
        let a = start(&sleep, keep("a"));
        let b = start(&quit, keep("b"));
        let c = start(&sleep, keep("c"));
        let _plain = start(&sleep, None);
        let sids = |t: &Terms| t.kept().into_iter().map(|k| k.sid).collect::<Vec<_>>();
        assert_eq!(sids(&terms), ["a", "b", "c"]);
        assert_eq!(terms.kept()[0].extra, ["--model", "haiku"]);
        // /clear 로 세션이 바뀌면 바뀐 세션을 적는다
        terms.set_sid(&c, "c2");
        assert_eq!(sids(&terms), ["a", "b", "c2"]);
        // 스스로 끝냄(코드 0) → 뺀다
        terms.write(&b, b"\r").unwrap();
        wait("b 끝남", || !terms.info(&b).unwrap().alive);
        assert_eq!(sids(&terms), ["a", "c2"]);
        // 터미널이 끊겨 끝남(앱이 꺼질 때처럼 밖에서 SIGHUP) → 남긴다
        let pid = terms.info(&a).unwrap().pid;
        unsafe { libc::kill(-pid, libc::SIGHUP) };
        wait("a 끝남", || !terms.info(&a).unwrap().alive);
        assert_eq!(sids(&terms), ["a", "c2"]);
        // [터미널 닫기] → 뺀다. 다음에 켤 때 읽으면 남은 것만
        terms.close(&c).unwrap();
        wait("c 닫힘", || !terms.info(&c).unwrap().alive);
        assert_eq!(sids(&Terms::with_keep_file(file.clone())), ["a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ends_an_outside_process() {
        // 이 앱의 자식이 아닌 것처럼: sh 가 띄우고 바로 놓아준 sleep (부모 sh 는 기다리지 않고 끝남)
        let out = std::process::Command::new("/bin/sh").args(["-c", "sleep 30 > /dev/null 2>&1 & echo $!"]).output().unwrap();
        let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        assert!(end_process(pid, Duration::from_secs(5)));
        assert!(!end_process(1, Duration::from_millis(10)));
    }

    #[test]
    fn closes_a_terminal() {
        let terms = Terms::new();
        let folder = std::env::temp_dir().to_string_lossy().into_owned();
        let args = ["-c".to_string(), "sleep 30".to_string()];
        let id = terms.start(TermStart { folder: &folder, program: "/bin/sh", args: &args, title: "sh", sid: None, cols: 80, rows: 24, keep: None, agent: "claude" }).unwrap();
        terms.close(&id).unwrap();
        wait("닫힘", || !terms.info(&id).unwrap().alive);
        assert_eq!(terms.list().len(), 1);
    }
}
