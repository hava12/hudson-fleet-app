//! 앱 안 터미널: 가상 터미널(PTY)을 열어 그 안에서 claude(나중에 codex 등 다른 터미널 프로그램도)를 화면 그대로 돌린다.
//!
//! - 화면(xterm.js)은 웹소켓으로 붙는다. 서버가 들고 있으니 창을 닫았다 열어도, 여러 창에서 봐도 같은 터미널이다.
//!   붙을 때 지난 출력(끝의 512KB)을 먼저 보내고 화면을 다시 그리게 한다 (tmux 의 attach 처럼).
//! - 대화 입력창의 말은 이 터미널에 사람이 친 것처럼 써 넣는다 (`type_text`).
//! - 앱 서버는 터미널을 터미널 지기(`term_hold`, 터미널마다 따로 도는 작은 프로세스)를 통해 든다 (`Terms::with_holders`).
//!   앱이 꺼지거나 새로 깔려도 지기와 그 안의 프로그램은 이어 돌고, 다시 켜진 서버가 같은 터미널에 다시 붙는다 (`adopt_all`).
//!   지기 없이 직접 드는 길(`Terms::new`·`with_keep_file`)은 시험용: 앱이 꺼지면 터미널도 닫힌다 (SIGHUP).
//! - 다시 켤 때 이어 열 세션(`Keep`)을 파일에 적어 둔다. 사람이 닫거나(/exit, [터미널 닫기]) 하면 빼고,
//!   지기까지 끝나 버린 것(Mac 을 다시 켬 등)은 다음에 켤 때 같은 세션으로 다시 연다.

use crate::runner::SESSION_VARS;
use crate::term_hold::{self, HoldSpec};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    net::Shutdown,
    os::unix::net::UnixStream,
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
#[derive(Clone, Serialize, Deserialize)]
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
    /// 터미널 지기가 드는지 (앱을 다시 켜도 이어 돈다)
    #[serde(default)]
    pub held: bool,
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
pub(crate) const KEEP: usize = 512 * 1024;

/// 터미널에 쓰고 크기를 바꾸고 신호를 보내는 쪽: 직접 든 가상 터미널, 또는 터미널 지기로 가는 소켓
enum Io {
    Local { writer: File, child: Child },
    Held { sock: UnixStream },
}

struct Term {
    io: Mutex<Io>,
    info: Mutex<TermInfo>,
    /// 지난 출력. 출력을 더하고 보내는 일과 붙는 일이 이 잠금 안에서 일어나 빠지거나 겹치지 않는다
    buf: Mutex<Vec<u8>>,
    /// 지난 출력(buf) 맨 앞의 터미널 모드 (앞을 잘라 낼 때 잘린 출력을 읽어 둔다). 다시 틀 때 그 모드를 켜는 신호를 앞에 붙인다
    base: Mutex<crate::term_modes::Modes>,
    tx: broadcast::Sender<Out>,
    /// 터미널 지기의 소켓 (지기가 들 때)
    sock: Option<PathBuf>,
    /// 앱이 다시 켜질 때 이어 열 것 (사람이 닫으면 None)
    keep: Mutex<Option<Keep>>,
    /// 연 순서 (다시 열 때도 이 순서로)
    seq: u64,
    /// 지금 화면 (출력을 해석해 둔 것). 화면에 무엇이 떠 있는지(고르기 메뉴 등) 서버가 알 때 쓴다.
    /// 출력이 올 때마다 해석하지 않고 쌓아 두었다가 화면을 볼 때 몰아서 한다 (큰 출력이 화면으로 가는 길을 막지 않게)
    screen: Mutex<Screen>,
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 서버가 들고 있는 화면 해석기와 아직 해석하지 않은 출력
struct Screen {
    parser: vt100::Parser,
    pending: Vec<u8>,
}

impl Screen {
    fn new(rows: u16, cols: u16) -> Self {
        Self { parser: vt100::Parser::new(nz(rows), nz(cols), 0), pending: Vec::new() }
    }

    /// 쌓인 출력을 해석한다. 너무 많이 쌓였으면(4MB 넘게, 화면을 한동안 안 봄) 앞은 버리고 끝 512KB 만 새 해석기로
    /// (전체 화면 프로그램은 자주 통째로 다시 그려서 끝부분만으로도 지금 화면이 맞는다)
    fn catch_up(&mut self) -> &vt100::Screen {
        if self.pending.len() > 4 * KEEP {
            let (rows, cols) = self.parser.screen().size();
            self.parser = vt100::Parser::new(rows, cols, 0);
            let cut = self.pending.len() - KEEP;
            self.pending.drain(..cut);
        }
        if !self.pending.is_empty() {
            let p = std::mem::take(&mut self.pending);
            self.parser.process(&p);
        }
        self.parser.screen()
    }
}

type Map = Arc<Mutex<HashMap<String, Arc<Term>>>>;

/// 터미널 지기를 쓸 때: 지기 실행 파일, 소켓 폴더, 살아 있는 지기 목록 파일
#[derive(Clone)]
pub struct Holders {
    pub exe: PathBuf,
    pub sock_dir: PathBuf,
    pub live_file: PathBuf,
}

/// 다시 켜진 서버가 다시 붙을 지기 하나
#[derive(Serialize, Deserialize)]
struct LiveEntry {
    sock: PathBuf,
    info: TermInfo,
    keep: Option<Keep>,
    seq: u64,
}

#[derive(Default)]
pub struct Terms {
    map: Map,
    /// 이어 열 세션을 적어 두는 파일 (없으면 적지 않음)
    keep_file: Option<PathBuf>,
    /// 터미널 지기 (없으면 직접 든다)
    holders: Option<Holders>,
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

/// 기록 파일 쓰기는 한 번에 하나만 (여러 줄기가 같은 임시 파일에 쓰면 섞이고, 늦게 찍은 목록이 새 목록을 덮는다)
static SAVING: Mutex<()> = Mutex::new(());

/// 임시 파일에 쓰고 바꿔 끼운다 (반쯤 쓴 파일이 남지 않게)
fn write_replace(path: &Path, text: &str) {
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, text).is_err() || std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// 살아 있는 터미널의 이어 열 세션들(과 지기 목록)을 파일에 적는다
fn save_keeps(map: &Map, pending: &Pending, file: &Option<PathBuf>, live: &Option<PathBuf>) {
    let _g = lock(&SAVING);
    write_live(map, live);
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
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        write_replace(file, &text);
    }
}

/// 살아 있는 지기 목록만 적는다 (다시 켜진 서버가 다시 붙을 것)
fn save_live(map: &Map, live: &Option<PathBuf>) {
    let _g = lock(&SAVING);
    write_live(map, live);
}

fn write_live(map: &Map, live: &Option<PathBuf>) {
    if let Some(live) = live {
        let mut list: Vec<LiveEntry> = lock(map)
            .values()
            .filter_map(|t| {
                let info = lock(&t.info).clone();
                Some(LiveEntry { sock: t.sock.clone()?, info, keep: lock(&t.keep).clone(), seq: t.seq }).filter(|e| e.info.alive)
            })
            .collect();
        list.sort_by_key(|e| e.seq);
        if let Ok(text) = serde_json::to_string_pretty(&list) {
            write_replace(live, &text);
        }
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

pub(crate) fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_row: rows.max(2), ws_col: cols.max(10), ws_xpixel: 0, ws_ypixel: 0 }
}

/// 가상 터미널을 열고 그 안에서 프로그램을 띄운다 → (주 장치, 자식, 크기). 직접 들 때와 터미널 지기가 같이 쓴다
pub(crate) fn spawn_in_pty(folder: &str, program: &str, args: &[String], cols: u16, rows: u16, title: &str) -> Result<(File, Child, libc::winsize), String> {
    if !Path::new(folder).is_dir() {
        return Err(format!("폴더가 없어요: {folder}"));
    }
    let (mut master, mut slave) = (0, 0);
    let mut ws = winsize(cols, rows);
    // SAFETY: openpty 는 두 fd 를 채워 돌려준다. 이름·termios 는 쓰지 않는다
    if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut ws) } != 0 {
        return Err(format!("터미널을 열지 못했어요: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: 방금 받은 fd 를 File 이 맡는다 (닫기 포함)
    let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    // 주 장치가 자식에게 새지 않게
    unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    let io = |f: &File| f.try_clone().map(Stdio::from).map_err(|e| format!("터미널을 열지 못했어요: {e}"));
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(folder).stdin(io(&slave)?).stdout(io(&slave)?).stderr(io(&slave)?);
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
    // SAFETY: fork 뒤 exec 전에 새 세션을 만들고 이 터미널을 제어 터미널로 삼는다 (async-signal-safe 호출만).
    // 무시하던 신호는 exec 뒤에도 무시로 남으니 기본으로 되돌린다 (터미널 지기는 SIGHUP·SIGINT 를 무시한다: 그대로 물려주면 Ctrl-C·[터미널 닫기]가 안 먹는다)
    unsafe {
        cmd.pre_exec(|| {
            for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGPIPE, libc::SIGTERM] {
                libc::signal(sig, libc::SIG_DFL);
            }
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd.spawn().map_err(|e| format!("{title} 를 실행하지 못했어요: {e}"))?;
    drop(slave);
    Ok((master, child, ws))
}

impl Terms {
    pub fn new() -> Self {
        Self::default()
    }

    /// 이어 열 세션을 이 파일에 적어 두는 터미널 모음
    pub fn with_keep_file(file: PathBuf) -> Self {
        Self { keep_file: Some(file), ..Self::default() }
    }

    /// 터미널 지기를 통해 드는 터미널 모음 (앱 서버): 앱을 다시 켜도 터미널이 이어진다
    pub fn with_holders(file: PathBuf, holders: Holders) -> Self {
        let _ = std::fs::create_dir_all(&holders.sock_dir);
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&holders.sock_dir, std::fs::Permissions::from_mode(0o700));
        }
        Self { keep_file: Some(file), holders: Some(holders), ..Self::default() }
    }

    /// 터미널 지기를 쓰는지 (앱을 다시 켜도 터미널이 이어지는지)
    pub fn held(&self) -> bool {
        self.holders.is_some()
    }

    fn live_file(&self) -> Option<PathBuf> {
        self.holders.as_ref().map(|h| h.live_file.clone())
    }

    /// 지난번에 적어 둔 이어 열 세션 (앱이 켜질 때 한 번 읽는다)
    pub fn kept(&self) -> Vec<Keep> {
        let Some(f) = &self.keep_file else { return Vec::new() };
        std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        save_keeps(&self.map, &self.pending, &self.keep_file, &self.live_file());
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
        if self.holders.is_some() {
            return self.start_held(o);
        }
        let (master, child, ws) = spawn_in_pty(o.folder, o.program, o.args, o.cols, o.rows, o.title)?;
        let reader = master.try_clone().map_err(|e| format!("터미널을 열지 못했어요: {e}"))?;
        let id = format!("t{:x}{:x}", now() % 0xff_ffff, child.id() % 0xffff);
        let pid = child.id() as i32;
        let t = self.insert(&id, &o, pid, ws.ws_col, ws.ws_row, Io::Local { writer: master, child }, None, false);
        let (map, pending, file, live, ending) = (self.map.clone(), self.pending.clone(), self.keep_file.clone(), self.live_file(), self.ending.clone());
        std::thread::spawn(move || read_loop(t, reader, map, pending, file, live, ending));
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(&self, id: &str, o: &TermStart, pid: i32, cols: u16, rows: u16, io: Io, sock: Option<PathBuf>, held: bool) -> Arc<Term> {
        let (tx, _) = broadcast::channel(1024);
        let t = Arc::new(Term {
            io: Mutex::new(io),
            info: Mutex::new(TermInfo {
                id: id.to_string(),
                title: o.title.to_string(),
                folder: o.folder.to_string(),
                cmd: std::iter::once(o.program.to_string()).chain(o.args.iter().cloned()).collect(),
                pid,
                alive: true,
                code: None,
                started_at: now(),
                ended_at: None,
                sid: o.sid.map(String::from),
                cols,
                rows,
                agent: o.agent.to_string(),
                thread: o.keep.as_ref().and_then(|k| k.thread.clone()),
                held,
            }),
            buf: Mutex::default(),
            base: Mutex::default(),
            tx,
            sock,
            keep: Mutex::new(o.keep.clone()),
            seq: SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            screen: Mutex::new(Screen::new(rows, cols)),
        });
        lock(&self.map).insert(id.to_string(), t.clone());
        self.save();
        t
    }

    /// 터미널 지기를 띄우고 붙는다 (지기가 가상 터미널과 프로그램을 든다)
    fn start_held(&self, o: TermStart) -> Result<String, String> {
        let h = self.holders.clone().ok_or("터미널 지기가 없어요")?;
        if !Path::new(o.folder).is_dir() {
            return Err(format!("폴더가 없어요: {}", o.folder));
        }
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("t{:x}{:x}{:x}", now() % 0xff_ffff, std::process::id() % 0xfff, n % 0xfff);
        let sock = h.sock_dir.join(format!("{id}.sock"));
        let spec_path = h.sock_dir.join(format!("{id}.spec.json"));
        let spec = HoldSpec { sock: sock.clone(), folder: o.folder.into(), program: o.program.into(), args: o.args.to_vec(), cols: o.cols, rows: o.rows, title: o.title.into() };
        std::fs::write(&spec_path, serde_json::to_string(&spec).map_err(|e| e.to_string())?).map_err(|e| format!("터미널을 열지 못했어요: {e}"))?;
        let mut cmd = Command::new(&h.exe);
        cmd.arg("term-hold").arg(&spec_path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: fork 뒤 exec 전에 새 세션으로 떼어 낸다 (앱이 꺼져도 지기는 남게)
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| format!("터미널 지기를 띄우지 못했어요: {e}"))?;
        let (sock_r, hello) = match connect_holder(&sock, Duration::from_secs(5), true) {
            Ok(x) => x,
            Err(e) => {
                // 지기가 이미 프로그램을 띄웠을 수 있다: SIGTERM 이면 지기가 프로그램까지 끝낸다 (Codex 가 터미널 없이 남지 않게). 5초 안에 안 끝나면 끈다
                // SAFETY: 방금 띄운 지기 하나에
                unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
                let t0 = std::time::Instant::now();
                while t0.elapsed() < Duration::from_secs(5) && matches!(child.try_wait(), Ok(None)) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
                let why = std::fs::read_to_string(term_hold::exit_file(&sock)).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| v["error"].as_str().map(String::from));
                let _ = std::fs::remove_file(term_hold::exit_file(&sock));
                let _ = std::fs::remove_file(&spec_path);
                return Err(why.unwrap_or(e));
            }
        };
        // 지기가 끝나면 거둔다 (좀비가 남지 않게). 앱이 먼저 꺼지면 지기는 launchd 가 맡는다
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        let writer = sock_r.try_clone().map_err(|e| format!("터미널 지기에 붙지 못했어요: {e}"))?;
        let pid = hello["pid"].as_i64().unwrap_or(0) as i32;
        let (cols, rows) = (hello["cols"].as_u64().unwrap_or(o.cols as u64) as u16, hello["rows"].as_u64().unwrap_or(o.rows as u64) as u16);
        let t = self.insert(&id, &o, pid, cols, rows, Io::Held { sock: writer }, Some(sock), true);
        let (map, pending, file, live, ending) = (self.map.clone(), self.pending.clone(), self.keep_file.clone(), self.live_file(), self.ending.clone());
        std::thread::spawn(move || held_loop(t, sock_r, map, pending, file, live, ending));
        Ok(id)
    }

    /// 앱이 다시 켜졌을 때: 지난번 서버가 든 터미널 지기들에 다시 붙는다 → (다시 붙은 터미널 id, 서버가 꺼진 사이 스스로 끝낸 세션 id).
    /// 지기가 죽었으면(Mac 을 다시 켬 등) 건너뛴다: 이어 열 기록대로 다시 열린다. 살아 있는데 끝내 답하지 않으면(멈춤) 지기와 그 프로그램을 끝내고 다시 열게 둔다.
    /// 이어 열 기록 파일은 건드리지 않는다: 부르는 쪽이 먼저 `hold` 로 붙들어 두고 끝난 세션은 `release` 한다
    pub fn adopt_all(&self) -> (Vec<String>, Vec<String>) {
        let Some(h) = self.holders.clone() else { return (Vec::new(), Vec::new()) };
        // 한 줄씩 읽는다: 한 줄이 깨지거나 모양이 달라도 나머지 지기는 다시 붙게
        let raw: Vec<serde_json::Value> = std::fs::read_to_string(&h.live_file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let list: Vec<LiveEntry> = raw.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
        let mut adopted = Vec::new();
        let mut done_sids = Vec::new();
        for e in list {
            let id = e.info.id.clone();
            if lock(&self.map).contains_key(&id) {
                continue;
            }
            let got = connect_holder(&e.sock, Duration::ZERO, false).ok().or_else(|| reattach(&e.sock, e.info.pid, &self.ending));
            match got {
                Some((sock_r, hello)) => {
                    let Ok(writer) = sock_r.try_clone() else { continue };
                    let mut info = e.info.clone();
                    info.pid = hello["pid"].as_i64().unwrap_or(info.pid as i64) as i32;
                    info.cols = hello["cols"].as_u64().unwrap_or(info.cols as u64) as u16;
                    info.rows = hello["rows"].as_u64().unwrap_or(info.rows as u64) as u16;
                    info.alive = true;
                    info.held = true;
                    let (tx, _) = broadcast::channel(1024);
                    let base = held_base(&hello, &info.agent);
                    let t = Arc::new(Term {
                        io: Mutex::new(Io::Held { sock: writer }),
                        screen: Mutex::new(Screen::new(info.rows, info.cols)),
                        info: Mutex::new(info),
                        buf: Mutex::default(),
                        base: Mutex::new(base),
                        tx,
                        sock: Some(e.sock.clone()),
                        keep: Mutex::new(e.keep.clone()),
                        seq: SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    });
                    lock(&self.map).insert(id.clone(), t.clone());
                    let (map, pending, file, live, ending) = (self.map.clone(), self.pending.clone(), self.keep_file.clone(), self.live_file(), self.ending.clone());
                    std::thread::spawn(move || held_loop(t, sock_r, map, pending, file, live, ending));
                    adopted.push(id);
                }
                None => {
                    // 서버가 꺼진 사이에 끝났다: 스스로 끝냈으면(코드가 있고 129 가 아님) 다시 열지 않는다
                    let code = read_exit_code(&e.sock);
                    if let (Some(c), Some(k)) = (code, e.keep.as_ref())
                        && c != 129
                    {
                        done_sids.push(k.sid.clone());
                    }
                    let _ = std::fs::remove_file(term_hold::exit_file(&e.sock));
                    let _ = std::fs::remove_file(&e.sock);
                }
            }
        }
        save_live(&self.map, &self.live_file());
        (adopted, done_sids)
    }

    /// 화면에 붙는다: 지금까지의 출력과, 앞으로 올 출력을 받을 통로
    pub fn attach(&self, id: &str) -> Option<(Vec<u8>, broadcast::Receiver<Out>, TermInfo)> {
        let t = self.get(id)?;
        let buf = lock(&t.buf);
        let rx = t.tx.subscribe();
        let info = lock(&t.info).clone();
        // 끝 512KB 만 주되, 그 시작 때의 터미널 모드(대체 화면·마우스 등)를 켜는 신호를 앞에 (처음 한 번만 켜는 Codex 도 스크롤·붙여넣기가 되게)
        let out = crate::term_modes::replay(&lock(&t.base), &buf, KEEP);
        Some((out, rx, info))
    }

    /// 키 입력을 그대로 쓴다
    pub fn write(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let t = self.get(id).ok_or("터미널이 없어요")?;
        if !lock(&t.info).alive {
            return Err("터미널의 프로그램이 끝났어요".into());
        }
        let r = match &mut *lock(&t.io) {
            Io::Local { writer, .. } => writer.write_all(data).and_then(|_| writer.flush()),
            Io::Held { sock } => held_write(sock, term_hold::INPUT, data),
        };
        r.map_err(|e| format!("터미널에 쓰지 못했어요: {e}"))
    }

    /// 그 안의 프로그램(프로세스 묶음)에 신호를 보낸다
    fn signal(t: &Term, sig: i32) {
        let pid = lock(&t.info).pid;
        match &mut *lock(&t.io) {
            // SAFETY: 이 터미널의 프로세스 묶음(= setsid 한 자식 pid)에 신호
            Io::Local { .. } => unsafe {
                libc::kill(-pid, sig);
            },
            Io::Held { sock } => {
                if held_write(sock, term_hold::SIGNAL, serde_json::json!({ "sig": sig }).to_string().as_bytes()).is_err()
                    && sig != libc::SIGWINCH
                    && t.sock.as_deref().and_then(holder_pid).is_some()
                {
                    // 지기에 닿지 않는다: 지기가 살아 있으면(그 프로그램 pid 가 아직 그 프로그램) 직접 보낸다. [터미널 닫기]가 먹게
                    // SAFETY: 이 터미널의 프로세스 묶음에 신호
                    unsafe { libc::kill(-pid, sig) };
                }
            }
        }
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
        match &mut *lock(&t.io) {
            Io::Local { writer, .. } => {
                // SAFETY: 열린 주 장치에 창 크기를 알린다
                if unsafe { libc::ioctl(writer.as_raw_fd(), libc::TIOCSWINSZ as _, &ws) } == -1 {
                    return Err(format!("터미널 크기를 바꾸지 못했어요: {}", std::io::Error::last_os_error()));
                }
            }
            Io::Held { sock } => {
                let msg = serde_json::json!({ "c": ws.ws_col, "r": ws.ws_row }).to_string();
                held_write(sock, term_hold::SIZE, msg.as_bytes()).map_err(|e| format!("터미널 크기를 바꾸지 못했어요: {e}"))?;
            }
        }
        {
            // 크기를 바꾸기 전까지 온 출력은 그 전 크기로 해석한다
            let mut sc = lock(&t.screen);
            sc.catch_up();
            sc.parser.set_size(nz(ws.ws_row), nz(ws.ws_col));
        }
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
    /// 그 안의 프로그램이 화살표 키를 애플리케이션 모드(ESC O A)로 받는지 (DECCKM)
    pub fn app_cursor(&self, id: &str) -> bool {
        self.get(id).map(|t| lock(&t.screen).catch_up().application_cursor()).unwrap_or(false)
    }

    pub fn screen_text(&self, id: &str) -> String {
        self.get(id).map(|t| lock(&t.screen).catch_up().contents()).unwrap_or_default()
    }

    /// 그 안의 프로그램에게 화면을 다시 그리게 한다 (붙은 뒤 지난 출력이 어긋나 보일 때)
    pub fn redraw(&self, id: &str) {
        if let Some(t) = self.get(id)
            && lock(&t.info).alive
        {
            Self::signal(&t, libc::SIGWINCH);
        }
    }

    /// 터미널을 닫는다: 그 안의 프로그램에 SIGHUP, 5초 안에 끝나지 않으면 끈다
    pub fn close(&self, id: &str) -> Result<(), String> {
        let t = self.get(id).ok_or("터미널이 없어요")?;
        // 사람이 닫은 것: 다시 켤 때 이어 열지 않는다
        lock(&t.keep).take();
        self.save();
        // 이 터미널의 프로세스 묶음에 SIGHUP (터미널 창을 닫을 때와 같다)
        Self::signal(&t, libc::SIGHUP);
        std::thread::spawn(move || {
            for (wait, sig) in [(3000, libc::SIGTERM), (2000, libc::SIGKILL)] {
                let t0 = std::time::Instant::now();
                while t0.elapsed() < Duration::from_millis(wait) && lock(&t.info).alive {
                    std::thread::sleep(Duration::from_millis(50));
                }
                if !lock(&t.info).alive {
                    return;
                }
                Self::signal(&t, sig);
            }
        });
        Ok(())
    }

    /// 앱이 꺼질 때: 모든 터미널에 SIGHUP (Claude Code 는 대화를 저장하고 끝난다).
    /// SIGHUP 을 무시하는 프로그램(Codex)은 SIGTERM, 그래도 남으면 끈다 — 터미널 없이 뒤에 남지 않게.
    /// 다시 켤 때 이어 열 기록은 그대로 둔다. 길어야 6초쯤 걸린다
    pub fn end_all(&self) {
        self.ending.store(true, std::sync::atomic::Ordering::SeqCst);
        // 터미널 지기가 든 것은 그대로 둔다 (다시 켜진 서버가 다시 붙는다). 지기 목록을 마지막으로 적어 둔다
        self.save();
        let terms: Vec<Arc<Term>> = lock(&self.map).values().filter(|t| lock(&t.info).alive && t.sock.is_none()).cloned().collect();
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
fn read_loop(t: Arc<Term>, mut r: File, map: Map, pending: Pending, file: Option<PathBuf>, live: Option<PathBuf>, ending: Arc<std::sync::atomic::AtomicBool>) {
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match r.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => push_output(&t, &chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // 프로그램이 끝나 부 장치가 모두 닫히면 EIO
            Err(_) => break,
        }
    }
    let code = match &mut *lock(&t.io) {
        Io::Local { child, .. } => child.wait().ok().and_then(|s| s.code()),
        Io::Held { .. } => None,
    };
    finish(&t, code, &map, &pending, &file, &live, &ending);
}

/// 출력을 지난 출력에 더하고 화면 해석에 넣고 붙은 화면들에 보낸다
fn push_output(t: &Term, data: &[u8]) {
    let mut buf = lock(&t.buf);
    buf.extend_from_slice(data);
    lock(&t.screen).pending.extend_from_slice(data);
    // 두 배까지 쌓았다가 한 번에 자른다 (조각마다 512KB 를 당기면 큰 출력에서 느려진다). 붙을 때는 끝 512KB 만 준다
    if buf.len() > 2 * KEEP {
        let cut = buf.len() - KEEP;
        lock(&t.base).feed(&buf[..cut]);
        buf.drain(..cut);
    }
    let _ = t.tx.send(Out::Data(Arc::new(data.to_vec())));
}

/// 프로그램이 끝났다: 스스로 끝냈으면(/exit 등) 다시 켤 때 이어 열지 않는다.
/// 터미널이 끊겨 끝난 것(SIGHUP: 코드 129 나 신호)과 앱이 꺼지며 끝낸 것은 남긴다
fn finish(t: &Term, code: Option<i32>, map: &Map, pending: &Pending, file: &Option<PathBuf>, live: &Option<PathBuf>, ending: &Arc<std::sync::atomic::AtomicBool>) {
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
    save_keeps(map, pending, file, live);
    let _ = t.tx.send(Out::Exit(code));
}

/// 지기 소켓에 틀 하나를 쓴다. 실패하면(3초 넘게 받지 않음 등) 연결을 닫는다: 반쪽만 간 틀 뒤에 또 쓰면 지기가 틀을 잘못 읽는다.
/// 닫으면 읽는 줄기(`held_loop`)가 끊김을 보고 다시 붙는다
fn held_write(sock: &mut UnixStream, kind: u8, data: &[u8]) -> std::io::Result<()> {
    let r = term_hold::write_frame(sock, kind, data);
    if r.is_err() {
        let _ = sock.shutdown(Shutdown::Both);
    }
    r
}

/// 지기가 남긴 끝난 코드
fn read_exit_code(sock: &Path) -> Option<i32> {
    std::fs::read_to_string(term_hold::exit_file(sock)).ok().and_then(|x| serde_json::from_str::<serde_json::Value>(&x).ok()).and_then(|v| v["code"].as_i64()).map(|c| c as i32)
}

/// 이 소켓의 지기가 아직 도는지 → 지기 pid (명령 줄의 `term-hold <소켓 폴더>/<터미널 id>.spec.json` 으로 찾는다: pid 를 다시 쓴 다른 프로세스와 헷갈리지 않게)
fn holder_pid(sock: &Path) -> Option<i32> {
    let spec = sock.with_extension("spec.json");
    let spec = spec.to_str()?;
    let out = Command::new("/bin/ps").args(["-axww", "-o", "pid=,command="]).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
        let (pid, cmd) = l.trim_start().split_once(' ')?;
        (cmd.contains(" term-hold ") && cmd.trim_end().ends_with(spec)).then(|| pid.trim().parse().ok())?
    })
}

/// 터미널 지기에 붙는다 → (소켓, 처음 인사).
/// retry: 지기를 막 띄웠으면 소켓이 생길 때까지 wait 동안 다시 해 본다. 아니면(다시 켜진 서버) 소켓이 없거나 받지 않으면 바로 실패
fn connect_holder(sock: &Path, wait: Duration, retry: bool) -> Result<(UnixStream, serde_json::Value), String> {
    let t0 = std::time::Instant::now();
    let mut s = loop {
        match UnixStream::connect(sock) {
            Ok(s) => break s,
            Err(e) => {
                if !retry || t0.elapsed() > wait || term_hold::exit_file(sock).exists() {
                    return Err(format!("터미널 지기에 붙지 못했어요: {e}"));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(if retry { 5 } else { 3 })));
    let (kind, hello) = term_hold::read_frame(&mut s).map_err(|e| format!("터미널 지기가 답하지 않았어요: {e}"))?;
    if kind != term_hold::HELLO {
        return Err("터미널 지기의 답이 이상해요".into());
    }
    let _ = s.set_read_timeout(None);
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    Ok((s, serde_json::from_slice(&hello).unwrap_or_default()))
}

/// 끊긴(또는 답이 늦은) 지기에 다시 붙는다. 지기가 죽었으면 None.
/// 살아 있는데 몇 번 해도 답하지 않으면 멈춘 지기다: 그대로 두면 어디서도 닿지 않는 채로 남으니 그 프로그램과 지기를 끝내고 None
/// (그 세션은 이어 열 기록대로 다시 열린다. 프로그램에 먼저 보낸다: 지기가 살아 있는 동안은 그 pid 가 그 프로그램이다)
/// 지기에 붙을 때 지난 출력 맨 앞의 모드: 모드를 따라가는 지기(v2 부터)는 지난 출력 앞에 모드를 붙여 주므로 비워 두고,
/// 예전 지기가 든 Codex 면 Codex 가 켤 때 늘 정하는 모드로 채운다 (예전 지기는 끝 512KB 만 들고 있어 그 모드가 빠져 있다)
fn held_base(hello: &serde_json::Value, agent: &str) -> crate::term_modes::Modes {
    if hello["v"].as_u64().unwrap_or(1) < 2 && agent == "codex" { crate::term_modes::Modes::codex() } else { crate::term_modes::Modes::default() }
}

fn reattach(sock: &Path, prog_pid: i32, ending: &std::sync::atomic::AtomicBool) -> Option<(UnixStream, serde_json::Value)> {
    for _ in 0..3 {
        if ending.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        holder_pid(sock)?;
        if let Ok(x) = connect_holder(sock, Duration::ZERO, false) {
            return Some(x);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if ending.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    if let Some(h) = holder_pid(sock) {
        // SAFETY: 이 터미널의 프로세스 묶음(SIGHUP 을 무시하는 Codex 까지)과, 답하지 않는 그 지기 하나에
        unsafe {
            if prog_pid > 0 {
                libc::kill(-prog_pid, libc::SIGTERM);
            }
            libc::kill(h, libc::SIGKILL);
        }
        eprintln!("답하지 않는 터미널 지기를 끝냄: pid {h}");
    }
    None
}

/// 터미널 지기에서 오는 것을 읽는다: 지난 출력·출력은 직접 든 것과 같게, 끝나면 끝난 코드.
/// 연결이 끊기면 지기가 살아 있는지 보고 다시 붙는다 (지난 출력부터 다시 받아 화면을 새로 그림).
/// 앱이 꺼지는 중에 끊긴 것은 끝난 것으로 치지 않는다 (지기는 이어 돌고 다음 서버가 다시 붙는다)
fn held_loop(t: Arc<Term>, mut sock: UnixStream, map: Map, pending: Pending, file: Option<PathBuf>, live: Option<PathBuf>, ending: Arc<std::sync::atomic::AtomicBool>) {
    let path = t.sock.clone().unwrap_or_default();
    let code = loop {
        match term_hold::read_frame(&mut sock) {
            Ok((term_hold::REPLAY, d)) | Ok((term_hold::DATA, d)) => push_output(&t, &d),
            Ok((term_hold::EXIT, d)) => break serde_json::from_slice::<serde_json::Value>(&d).ok().and_then(|v| v["code"].as_i64()).map(|c| c as i32),
            Ok(_) => {}
            Err(_) => {
                if ending.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let pid = lock(&t.info).pid;
                match reattach(&path, pid, &ending) {
                    Some((s, hello)) => {
                        let Ok(w) = s.try_clone() else { break None };
                        *lock(&t.io) = Io::Held { sock: w };
                        // 지난 출력을 처음부터 다시 받는다: 붙어 있는 화면은 지우고 다시 그린다
                        {
                            let mut b = lock(&t.buf);
                            b.clear();
                            let agent = lock(&t.info).agent.clone();
                            *lock(&t.base) = held_base(&hello, &agent);
                            let (rows, cols) = {
                                let i = lock(&t.info);
                                (i.rows, i.cols)
                            };
                            *lock(&t.screen) = Screen::new(rows, cols);
                            let _ = t.tx.send(Out::Data(Arc::new(b"\x1bc".to_vec())));
                        }
                        sock = s;
                        continue;
                    }
                    None => {
                        if ending.load(std::sync::atomic::Ordering::SeqCst) {
                            return;
                        }
                        // 지기가 끝났다: 끝을 알리기 전에 끊겼으면 지기가 남긴 끝난 코드로 (지기가 죽었으면 없음: 다음에 켤 때 이어 연다)
                        break read_exit_code(&path);
                    }
                }
            }
        }
    };
    if !path.as_os_str().is_empty() {
        let _ = std::fs::remove_file(term_hold::exit_file(&path));
        // 지기가 죽어 스스로 지우지 못한 소켓도 (아직 돌면 그대로 둔다)
        if holder_pid(&path).is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
    finish(&t, code, &map, &pending, &file, &live, &ending);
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
    #[test]
    fn seeds_codex_modes_only_for_old_holders() {
        use crate::term_modes::Modes;
        assert_eq!(super::held_base(&serde_json::json!({ "v": 1 }), "codex"), Modes::codex());
        assert_eq!(super::held_base(&serde_json::json!({}), "codex"), Modes::codex());
        assert_eq!(super::held_base(&serde_json::json!({ "v": 2 }), "codex"), Modes::default());
        assert_eq!(super::held_base(&serde_json::json!({ "v": 1 }), "claude"), Modes::default());
    }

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
