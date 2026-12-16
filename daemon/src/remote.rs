//! 다른 컴퓨터 잇기 (SSH). 붙는 쪽은 그 Mac 이 만든 **연결 코드** 하나만 붙여 넣으면 된다.
//!
//! - **직접 SSH (이 Mac 이 받는 쪽)**: [연결 코드 만들기] 때 그 기기 전용 키 쌍을 만들어, 공개 키는 `~/.ssh/authorized_keys` 에 제한 줄로 더한다:
//!   `command="cat '<기록 폴더>/secret'",restrict,port-forwarding,permitopen="127.0.0.1:<앱 포트>" <키> hudson-fleet-app:<기기 이름>`.
//!   그 키로는 셸이 열리지 않고(무엇을 실행하든 앱 비밀 값만 찍힘), 터널은 이 앱 포트로만 열린다. 개인 키는 연결 코드에만 담는다 (이 Mac 에 남기지 않음).
//!   [거두기] 는 그 기기의 줄만 지운다.
//! - **중계 서버 (안쪽 네트워크를 열 수 없을 때)**: 이 Mac 이 밖의 중계 서버로 `ssh -N -R 127.0.0.1:<중계 포트>:127.0.0.1:<앱 포트>`
//!   연결을 늘 열어 두고 끊기면 다시 잇는다 (원격 로그인 필요 없음). 중계 서버에는 명령 하나로 두 줄을 넣는다: 이 Mac 의 키(중계 포트로만 -R)와
//!   공용 방문 키(중계 포트로만 -L). 연결 코드마다 그 기기의 원격용 값(`remote/visits.json`)을 따로 만들어, [거두기] 하면 그 값만 지운다.
//!   휴대폰·브라우저는 중계 서버의 Caddy(https 도메인)로 `?k=<원격용 값>` 주소를 연다.
//! - **붙기 (이 Mac 이 붙는 쪽)**: 연결 코드(`hudson-fleet://pair?…`)를 붙여 넣으면 그 안의 키를 `remote/peers/<id>.key` 에 두고,
//!   직접이면 그 키로 상대 앱의 비밀 값을 받아(상대 앱을 다시 켜면 바뀌어 붙을 때마다 새로) `ssh -N -L` 터널을, 중계면 원격용 값으로 중계 서버에 터널을 연다.
//!   화면은 `http://127.0.0.1:<빈 포트>/?k=<값>&hfr=1` 을 새 창으로 연다 (상대 앱 화면 그대로).
//! - **입구 (공유기 포트포워딩 → 이 앱, `remote/gate.rs`)**: 이 앱이 직접 띄우는 SSH 서버(macOS 의 sshd 를 이 사용자 권한으로).
//!   원격 로그인 없이, 기기 열쇠로만, 이 앱 포트로 가는 터널만. 연결 코드에는 열쇠와 입구 지문, 길 목록(집 안 이름.local · 바깥 주소)을 담고,
//!   붙는 쪽은 길들을 동시에 시도해 먼저 닿는 길로(둘 다면 집 안) 붙는다. 붙으면 그 Mac 이 지금 길 목록을 알려 줘 바뀐 주소가 저절로 고쳐진다.
//! - 처음 붙는 컴퓨터의 호스트 키는 받아 둔다 (`remote/known_hosts`, accept-new: 다음부터 바뀌면 붙지 않음).
//! - 시스템 ssh-agent 는 쓰지 않는다 (`IdentityAgent=none`: 물어보기만 해도 에이전트가 깨어나 ~/.ssh/agent 를 만든다).
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant, SystemTime},
};

mod awake;
mod gate;
mod mux;

/// 허락한 줄에 붙이는 표시 (이 앱이 더한 줄만 보이고 지운다)
const MARK: &str = "hudson-fleet-app:";
/// 연결 코드의 머리
const PAIR: &str = "hudson-fleet://pair?";

/// 키 교환 선호 순서: 양자 내성 혼합(ML-KEM·NTRU Prime + X25519)을 앞에, 그 뒤는 OpenSSH 기본 목록 그대로.
/// macOS 의 ssh 설정(/etc/ssh/crypto/apple.conf)은 ECDH P-256 을 맨 앞에 둬서, 지금 녹화한 것을 나중에 양자 컴퓨터로
/// 푸는 경우를 막으려고 앱이 띄우는 ssh 마다 이 순서를 준다. 상대가 모르는 것은 건너뛰고 아는 것 중 앞의 것이 골라진다
const KEX_PREFER: &[&str] = &[
    "mlkem768x25519-sha256",
    "sntrup761x25519-sha512",
    "sntrup761x25519-sha512@openssh.com",
    "curve25519-sha256",
    "curve25519-sha256@libssh.org",
    "ecdh-sha2-nistp256",
    "ecdh-sha2-nistp384",
    "ecdh-sha2-nistp521",
    "diffie-hellman-group-exchange-sha256",
    "diffie-hellman-group16-sha512",
    "diffie-hellman-group18-sha512",
    "diffie-hellman-group14-sha256",
];

/// `ssh -Q kex` 결과들(쓰는 ssh 마다 하나)에서 모두 아는 것만 선호 순서로 → "KexAlgorithms=…".
/// 모르는 이름을 주면 ssh 가 아예 안 뜨므로 거른다. 양자 내성이 하나도 없으면(옛 ssh) None — 손대지 않는다
fn kex_option(supported: &[String]) -> Option<String> {
    let known = |k: &str| !supported.is_empty() && supported.iter().all(|out| out.lines().any(|l| l.trim() == k));
    let list: Vec<&str> = KEX_PREFER.iter().copied().filter(|k| known(k)).collect();
    if !list.iter().any(|k| k.starts_with("mlkem") || k.starts_with("sntrup")) {
        return None;
    }
    Some(format!("KexAlgorithms={}", list.join(",")))
}

/// 이 Mac 의 ssh 두 개(PATH 의 ssh, 종단 간 암호화 바깥 겹의 /usr/bin/ssh)가 모두 아는 키 교환으로 만든 옵션 (한 번만 묻는다)
fn kex_opt() -> Option<&'static str> {
    static OPT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    OPT.get_or_init(|| {
        let mut outs = Vec::new();
        for bin in ["ssh", "/usr/bin/ssh"] {
            match Command::new(bin).args(["-Q", "kex"]).stdin(Stdio::null()).stderr(Stdio::null()).output() {
                Ok(o) if o.status.success() => outs.push(String::from_utf8_lossy(&o.stdout).into_owned()),
                _ => return None,
            }
        }
        kex_option(&outs)
    })
    .as_deref()
}

/// 붙을 다른 컴퓨터
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    pub name: String,
    /// SSH 주소: user@host (중계면 중계 서버, 주소로 붙기면 비움)
    pub target: String,
    /// SSH 포트 (없으면 22)
    #[serde(default)]
    pub ssh_port: Option<u16>,
    /// 상대 앱 포트 (기본 8770). 중계면 중계 서버의 127.0.0.1 에서 열린 중계 포트
    #[serde(default = "default_app_port")]
    pub app_port: u16,
    /// 붙는 길: 없으면 직접 SSH · "relay" 중계 서버를 거쳐 · "url" https 주소로
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// 중계·주소로 붙기의 원격용 값
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// 주소로 붙기: https://도메인
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// 연결 코드에 담겨 온 그 기기 전용 키 (remote/peers/ 안의 파일 이름). 없으면 이 앱 키
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ident: Option<String>,
    /// 입구로 붙기: 길 목록 (집 안 · 바깥). 붙을 때마다 그 Mac 이 알려 준 것으로 고친다
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,
    /// 입구로 붙기: 그 Mac 입구의 호스트 열쇠 ("ssh-ed25519 AAAA…"). 이 열쇠가 아니면 붙지 않는다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostkey: Option<String>,
    /// 중계 종단 간 암호화: 중계 서버를 지나 그 Mac 의 입구 sshd 까지 SSH 를 하나 더 잇는다 (hostkey 가 그 입구의 열쇠)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e2e: Option<E2e>,
}

/// 중계를 지나 그 Mac 의 입구까지 가는 안쪽 SSH
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct E2e {
    /// 그 Mac 의 사용자 이름 (입구 sshd 의 AllowUsers)
    pub user: String,
    /// 그 Mac 의 앱 포트 (입구 안에서 갈 곳)
    pub port: u16,
    /// 이 기기 전용 입구 키 (remote/peers/ 안의 파일 이름)
    pub ident: String,
}

/// 입구로 가는 길 하나
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Route {
    /// lan (집 안) · wan (바깥)
    pub kind: String,
    pub host: String,
    pub port: u16,
}

/// "host:port" · "[v6]:port" → 길
fn parse_route(kind: &str, s: &str) -> Option<Route> {
    let s = s.trim();
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (h, p) = rest.split_once("]:")?;
        (h.to_string(), p)
    } else {
        let (h, p) = s.rsplit_once(':')?;
        (h.to_string(), p)
    };
    let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
    let ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    ok.then(|| Route { kind: kind.into(), host, port })
}

fn route_text(r: &Route) -> String {
    if r.host.contains(':') { format!("[{}]:{}", r.host, r.port) } else { format!("{}:{}", r.host, r.port) }
}

fn default_app_port() -> u16 {
    8770
}

struct Tunnel {
    child: Child,
    local: u16,
    /// 그 기기에 보낼 값 (직접이면 그 앱의 비밀 값, 중계면 원격용 값). 워크스페이스에서 읽을 때 다시 받지 않게
    secret: String,
    /// 입구로 붙었으면 어느 길로 (lan · wan)
    route: Option<String>,
}

/// 중계 서버 설정 (remote/relay.json)
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RelayConf {
    /// 중계 서버 SSH 주소 user@host
    pub target: String,
    #[serde(default)]
    pub ssh_port: Option<u16>,
    /// 중계 서버의 127.0.0.1 에서 열 포트 (그 서버 안에서만 열림)
    pub relay_port: u16,
    /// 휴대폰·브라우저로 열 주소 (중계 서버의 Caddy 가 받는 도메인). 없으면 노트북 앱으로만
    #[serde(default)]
    pub domain: Option<String>,
    /// 켜 두기 (앱을 다시 켜도 이어 붙음)
    #[serde(default)]
    pub on: bool,
}

/// 중계로 들어오는 기기 하나의 원격용 값 (remote/visits.json)
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Visit {
    id: String,
    name: String,
    key: String,
    created: u64,
}

/// 중계 연결의 지금 상태
struct RelayLive {
    /// 지금 도는 연결의 세대 (끄거나 설정을 바꾸면 올려 옛 연결 스레드를 멈춘다)
    generation: u64,
    /// off · connecting · on · retry
    state: &'static str,
    /// 붙은 시각 (unix 초)
    since: Option<u64>,
    error: Option<String>,
    /// 다시 붙을 시각 (unix 초)
    retry_at: Option<u64>,
    child: Option<Child>,
    /// 잠들었다 깼거나 네트워크가 바뀌어 일부러 끊었음: 기다리지 않고 바로 다시 잇는다
    quick: bool,
}

impl Default for RelayLive {
    fn default() -> Self {
        Self { generation: 0, state: "off", since: None, error: None, retry_at: None, child: None, quick: false }
    }
}

/// 그 기기의 터널 열기 잠금. 안에는 마지막으로 열지 못한 때와 그 까닭
type LinkGate = Arc<Mutex<Option<(Instant, String)>>>;

pub struct Remote {
    data: PathBuf,
    port: u16,
    /// ~/.ssh (시험에서는 바꿀 수 있게)
    ssh_dir: PathBuf,
    /// 다른 Mac 으로 가는 터널 (잠들었다 깨면 지키미 스레드가 닫는다)
    tunnels: Arc<Mutex<HashMap<String, Tunnel>>>,
    /// 기기마다 하나: 그 기기로 터널을 여는 동안 잡는다 (워크스페이스 읽기가 한꺼번에 와도 터널을 하나만 열게).
    /// 닿지 않는 기기에 붙어 보는 동안 다른 기기로 가는 요청은 막지 않는다
    linking: Mutex<HashMap<String, LinkGate>>,
    last_error: Mutex<HashMap<String, String>>,
    /// 중계 설정 (요청마다 guard 가 도메인을 보므로 메모리에)
    relay: Mutex<Option<RelayConf>>,
    relay_live: Arc<Mutex<RelayLive>>,
    /// 중계로 들어오는 기기들의 원격용 값 (guard 가 요청마다 본다)
    visits: Mutex<Vec<Visit>>,
    /// 입구: 공유기 포트포워딩이 오는 이 앱의 SSH 서버
    pub gate: gate::Gate,
    /// 중계 받는 곳: 중계에서 들어온 연결을 SSH(입구로)·HTTP(도메인 쓸 때만 앱으로)로 가른다
    mux: Mutex<Option<mux::Mux>>,
    /// 원격(중계·입구)을 켜 둔 동안 잠자기 막기 (remote/awake.json, 처음은 켬)
    awake_on: Mutex<bool>,
    /// 지금 든 잠자기 막기 (macOS 전원 약속 번호)
    awake_id: Mutex<Option<u32>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 공개 키 한 줄 → (종류, base64). 허락할 수 있는 키만
fn parse_key(line: &str) -> Option<(String, String)> {
    let mut it = line.split_whitespace();
    let kind = it.next()?;
    if !["ssh-ed25519", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521", "ssh-rsa", "sk-ssh-ed25519@openssh.com"].contains(&kind) {
        return None;
    }
    let b64 = it.next()?;
    if b64.len() < 40 || !b64.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')) {
        return None;
    }
    Some((kind.to_string(), b64.to_string()))
}

/// 이름: 줄에 넣을 수 있는 글자만 (빈칸·따옴표 없이)
fn clean_name(s: &str) -> String {
    let n: String = s.trim().chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).take(40).collect();
    if n.is_empty() { "computer".into() } else { n }
}

/// 사람이 붙인 이름 (빈칸 정리, 40자)
fn label(s: &str, fallback: &str) -> String {
    let n: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
    if n.is_empty() { fallback.to_string() } else { n }
}

/// SSH 주소 user@host[:포트] → (주소, 포트). ssh 옵션으로 읽힐 수 있는 것은 거절
fn split_target(target: &str) -> Result<(String, Option<u16>), String> {
    let t = target.trim();
    if t.is_empty() || t.starts_with('-') || t.contains(char::is_whitespace) || t.contains(['\'', '"', '\\', '\n']) {
        return Err("SSH 주소는 user@host 처럼 빈칸 없이 적어 주세요".into());
    }
    Ok(match t.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), Some(p.parse().map_err(|_| "SSH 포트가 너무 커요".to_string())?))
        }
        _ => (t.to_string(), None),
    })
}

/// 원격용 값 모양 (64자 16진수)
fn good_key(k: &str) -> bool {
    k.len() >= 32 && k.len() <= 128 && k.chars().all(|c| c.is_ascii_hexdigit())
}

fn pct_encode(s: &str) -> String {
    // 연결 코드는 사람이 보고 붙여 넣으므로 읽히게: 한글 등은 그대로, 빈칸은 +, & = % + 같은 것만 %XX
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '@' | ':' | '/') {
            out.push(c);
        } else if c.is_whitespace() {
            out.push('+');
        } else if !c.is_ascii() {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", c as u32));
        }
    }
    out
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// OpenSSH 개인 키 파일 → 연결 코드에 넣을 한 줄 (안쪽 base64 를 URL 에 안전한 글자로)
fn pack_private(file: &str) -> Option<String> {
    let inner: String = file.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("-----")).collect();
    if inner.len() < 100 || !inner.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')) {
        return None;
    }
    Some(inner.trim_end_matches('=').replace('+', "-").replace('/', "_"))
}

/// 연결 코드의 한 줄 → OpenSSH 개인 키 파일
fn unpack_private(s: &str) -> Option<String> {
    if s.len() < 100 || !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        return None;
    }
    let mut b = s.replace('-', "+").replace('_', "/");
    while !b.len().is_multiple_of(4) {
        b.push('=');
    }
    let lines: Vec<String> = b.as_bytes().chunks(70).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
    Some(format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", lines.join("\n")))
}

/// 연결 코드 hudson-fleet://pair?via=direct|relay&ssh=user@host[:22]&port=…&id=<키>&k=<원격용 값(중계)>&name=…
/// 입구: via=gate&user=…&lan=<이름.local:포트>&wan=<바깥 주소:포트>&hk=<입구 열쇠>&port=…&id=…&k=…&name=…
struct Pairing {
    relay: bool,
    gate: bool,
    routes: Vec<Route>,
    hostkey: Option<String>,
    target: String,
    ssh_port: Option<u16>,
    port: u16,
    ident: String,
    key: Option<String>,
    name: String,
    /// 중계 종단 간 암호화: (그 Mac 사용자, 그 Mac 앱 포트, 이 기기 전용 입구 키(담은 것))
    e2e: Option<(String, u16, String)>,
}

fn good_user(u: &str) -> bool {
    // 앞이 - 이면 ssh 가 "<user>@host" 를 옵션으로 읽는다
    !u.is_empty() && !u.starts_with('-') && u.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn good_hostkey(h: &str) -> bool {
    h.starts_with("ssh-") && h.split_whitespace().count() == 2
}

fn parse_pairing(s: &str) -> Result<Pairing, String> {
    let q: String = s.split_whitespace().collect();
    let q = q.strip_prefix(PAIR).ok_or("연결 코드 모양이 아니에요. 그 Mac 의 [연결 코드 만들기] 에서 복사한 글을 붙여 넣어 주세요")?;
    let mut m: HashMap<&str, String> = HashMap::new();
    for kv in q.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            m.insert(k, pct_decode(v));
        }
    }
    let (relay, gate) = match m.get("via").map(String::as_str) {
        Some("relay") => (true, false),
        Some("direct") => (false, false),
        Some("gate") => (false, true),
        _ => return Err("연결 코드 모양이 아니에요 (via)".into()),
    };
    let port: u16 = m.get("port").and_then(|p| p.parse().ok()).filter(|p| *p > 0).ok_or("연결 코드의 포트가 맞지 않아요")?;
    let ident = m.get("id").cloned().filter(|i| unpack_private(i).is_some()).ok_or("연결 코드가 잘렸어요. 끝까지 복사해 붙여 넣어 주세요")?;
    let key = if relay || gate { Some(m.get("k").cloned().filter(|k| good_key(k)).ok_or("연결 코드의 원격용 값이 맞지 않아요")?) } else { None };
    let name = m.get("name").cloned().unwrap_or_default();
    if gate {
        let user = m.get("user").cloned().filter(|u| good_user(u)).ok_or("연결 코드의 사용자 이름이 맞지 않아요")?;
        let routes: Vec<Route> = [("lan", m.get("lan")), ("wan", m.get("wan"))].into_iter().filter_map(|(k, v)| parse_route(k, v?)).collect();
        let first = routes.first().cloned().ok_or("연결 코드에 그 Mac 의 주소가 없어요")?;
        let hostkey = m.get("hk").cloned().filter(|h| good_hostkey(h)).ok_or("연결 코드의 입구 열쇠가 맞지 않아요")?;
        return Ok(Pairing { relay, gate, routes, hostkey: Some(hostkey), target: format!("{user}@{}", first.host), ssh_port: Some(first.port), port, ident, key, name, e2e: None });
    }
    let (target, ssh_port) = split_target(m.get("ssh").map(String::as_str).unwrap_or(""))?;
    // 중계 종단 간 암호화 (0.5.31~): 그 Mac 입구의 열쇠·사용자·앱 포트와 이 기기 전용 입구 키. 없으면 예전 코드(중계 서버에서 평문)
    let (mut hostkey, mut e2e) = (None, None);
    if relay && m.contains_key("gid") {
        let user = m.get("user").cloned().filter(|u| good_user(u)).ok_or("연결 코드의 사용자 이름이 맞지 않아요")?;
        let hk = m.get("hk").cloned().filter(|h| good_hostkey(h)).ok_or("연결 코드의 그 Mac 열쇠가 맞지 않아요")?;
        let ap: u16 = m.get("ap").and_then(|p| p.parse().ok()).filter(|p| *p > 0).ok_or("연결 코드의 앱 포트가 맞지 않아요")?;
        let gid = m.get("gid").cloned().filter(|i| unpack_private(i).is_some()).ok_or("연결 코드가 잘렸어요. 끝까지 복사해 붙여 넣어 주세요")?;
        hostkey = Some(hk);
        e2e = Some((user, ap, gid));
    }
    Ok(Pairing { relay, gate, routes: Vec::new(), hostkey, target, ssh_port, port, ident, key, name, e2e })
}

/// https://도메인/?k=… (주소로 붙기) → (https://도메인, 값)
fn parse_visit_url(s: &str) -> Result<(String, String), String> {
    let s = s.trim();
    let (scheme, rest) = s.split_once("://").ok_or("주소 모양이 아니에요")?;
    let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let local = host.starts_with("127.0.0.1:") || host.starts_with("localhost:") || host == "localhost";
    if !(scheme == "https" || (scheme == "http" && local)) {
        return Err("https 주소만 열어요 (원격용 값이 그대로 보이지 않게)".into());
    }
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')) {
        return Err("주소의 이름이 맞지 않아요".into());
    }
    let query = tail.split_once('?').map(|(_, q)| q).unwrap_or("");
    let key = query.split('&').find_map(|kv| kv.strip_prefix("k=")).map(pct_decode).filter(|k| good_key(k)).ok_or("주소에 원격용 값(?k=…)이 없어요. 그 Mac 의 휴대폰용 주소를 붙여 넣어 주세요")?;
    Ok((format!("{scheme}://{host}"), key))
}

/// 도메인 다듬기: https:// 와 끝의 / 를 빼고 소문자로. 이름에 쓸 수 있는 글자만
fn clean_domain(s: &str) -> Result<Option<String>, String> {
    let d = s.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_ascii_lowercase();
    if d.is_empty() {
        return Ok(None);
    }
    let (name, port) = d.rsplit_once(':').map_or((d.as_str(), None), |(n, p)| (n, Some(p)));
    let ok = name.contains('.') && name.split('.').all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) && port.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    if !ok {
        return Err("도메인은 studio.example.com 처럼 적어 주세요".into());
    }
    Ok(Some(d))
}

/// 중계 서버에 넣을 방문 줄: 중계 포트로만 터널(-L). 역방향(-R)은 막는다
/// (그 Mac 이 끊긴 사이 중계 포트를 가로채 흉내 내지 못하게. 1번은 아무도 못 여는 포트)
fn visitor_line(relay_port: u16, key: &str) -> String {
    format!("restrict,port-forwarding,permitopen=\"127.0.0.1:{relay_port}\",permitlisten=\"127.0.0.1:1\",command=\"/bin/false\" {key}")
}

/// Bonjour 이름 (같은 네트워크에서 이 Mac 에 닿는 주소: 이름.local)
fn local_host_name() -> String {
    // 시험: HUDSON_FLEET_HOST_NAME 이면 그 이름 (화면을 찍을 때 실제 이름이 보이지 않게)
    if let Ok(n) = std::env::var("HUDSON_FLEET_HOST_NAME").map(|n| n.trim().to_string()).and_then(|n| if n.is_empty() { Err(std::env::VarError::NotPresent) } else { Ok(n) }) {
        return n;
    }
    let o = Command::new("/usr/sbin/scutil").args(["--get", "LocalHostName"]).output();
    let n = o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if n.is_empty() { String::new() } else { format!("{n}.local") }
}

/// 이 Mac 의 이름 (연결 코드에 넣는다)
pub(crate) fn computer_name() -> String {
    // 시험: HUDSON_FLEET_COMPUTER_NAME 이면 그 이름 (화면을 찍을 때 실제 이름이 보이지 않게)
    if let Ok(n) = std::env::var("HUDSON_FLEET_COMPUTER_NAME") {
        if !n.trim().is_empty() {
            return n.trim().to_string();
        }
    }
    let o = Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output();
    let n = o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if !n.is_empty() {
        return n.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    Command::new("/bin/hostname").arg("-s").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// 16진수 원격용 값 (32 바이트)
fn random_key() -> Result<String, String> {
    let mut raw = [0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut raw)).map_err(|e| e.to_string())?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// 0600 으로 바꿔 끼워 쓴다
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// 키 쌍을 만든다 (암호 없음)
fn keygen(path: &Path, comment: &str) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
    }
    let o = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"]).arg(path).output().map_err(|e| format!("ssh-keygen 을 실행하지 못했어요: {e}"))?;
    if !o.status.success() {
        return Err(format!("키를 만들지 못했어요: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(())
}

/// 공개 키 파일 → "종류 base64"
fn pub_of(path: &Path) -> Option<String> {
    std::fs::read_to_string(path.with_extension("pub")).ok().and_then(|l| parse_key(&l)).map(|(k, b)| format!("{k} {b}"))
}

/// authorized_keys 를 바이트로 읽는다. 없으면 빈 것, 그 밖의 읽기 실패는 오류
/// (빈 것으로 보고 덮어쓰면 사람이 등록해 둔 다른 SSH 키가 모두 지워진다)
fn read_auth(path: &Path) -> Result<Vec<u8>, String> {
    match std::fs::read(path) {
        Ok(b) => Ok(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("~/.ssh/authorized_keys 를 읽지 못해 손대지 않았어요: {e}")),
    }
}

/// 줄들 (줄바꿈은 빼고 나머지는 바이트 그대로: UTF-8 이 아닌 줄·CRLF 도 그대로 남긴다. 끝의 줄바꿈 하나는 빈 줄로 치지 않음)
fn auth_lines(b: &[u8]) -> Vec<&[u8]> {
    let b = b.strip_suffix(b"\n").unwrap_or(b);
    if b.is_empty() { Vec::new() } else { b.split(|c| *c == b'\n').collect() }
}

/// 이 앱이 더한 그 키의 줄인지
fn our_line(l: &[u8], b64: &str) -> bool {
    let has = |n: &[u8]| n.is_empty() || l.windows(n.len()).any(|w| w == n);
    has(MARK.as_bytes()) && has(b64.as_bytes())
}

impl Remote {
    pub fn new(data: &Path, port: u16) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let r = Self {
            data: data.to_path_buf(),
            port,
            ssh_dir: home.join(".ssh"),
            tunnels: Arc::default(),
            linking: Mutex::default(),
            last_error: Mutex::default(),
            relay: Mutex::default(),
            relay_live: Arc::default(),
            visits: Mutex::default(),
            gate: gate::Gate::new(&data.join("remote").join("gate"), port),
            mux: Mutex::default(),
            awake_on: Mutex::new(true),
            awake_id: Mutex::default(),
        };
        *lock(&r.relay) = std::fs::read_to_string(r.relay_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
        *lock(&r.visits) = std::fs::read_to_string(r.visits_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if let Some(on) = std::fs::read_to_string(r.awake_path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["on"].as_bool()) {
            *lock(&r.awake_on) = on;
        }
        // 켜 두었던 중계는 앱이 켜지면 다시 잇는다
        if let Some(c) = lock(&r.relay).clone().filter(|c| c.on) {
            r.relay_start(&c);
        }
        r.awake_sync();
        // 잠들었다 깨거나 네트워크가 바뀌면 터널·중계 연결을 바로 새로 (그냥 두면 죽은 연결을 한참 쓴다)
        let (t, l) = (Arc::downgrade(&r.tunnels), Arc::downgrade(&r.relay_live));
        std::thread::spawn(move || link_watch(t, l));
        r
    }

    fn awake_path(&self) -> PathBuf {
        self.dir().join("awake.json")
    }

    /// 중계나 입구가 켜져 있나 (밖에서 이 Mac 에 들어올 수 있게 열어 둔 상태)
    fn hosting(&self) -> bool {
        lock(&self.relay).as_ref().is_some_and(|c| c.on) || self.gate.conf().on
    }

    /// 잠자기 막기 켜기·끄기 (켜 두면 원격을 켜 둔 동안만 막는다)
    pub fn awake_set(&self, on: bool) -> Result<(), String> {
        std::fs::create_dir_all(self.dir()).map_err(|e| e.to_string())?;
        write_private(&self.awake_path(), &json!({ "on": on }).to_string())?;
        *lock(&self.awake_on) = on;
        self.awake_sync();
        Ok(())
    }

    /// 원격을 켜 둔 동안만 잠자기를 막는다 (원격 설정이 바뀔 때마다 부른다). 화면은 꺼져도 되고, 앱이 꺼지면 저절로 풀린다
    pub fn awake_sync(&self) {
        // 잠근 채로 필요 여부를 본다 (동시에 켜고 끄면 늦게 본 쪽이 먼저 끝나 막기가 남지 않게). 잠금 순서는 view 와 같게 awake_on → awake_id
        let on = lock(&self.awake_on);
        let mut id = lock(&self.awake_id);
        let need = *on && self.hosting();
        match (need, *id) {
            (true, None) => *id = awake::hold("hudson-fleet: remote access (relay / LAN gate) is on"),
            (false, Some(x)) => {
                awake::release(x);
                *id = None;
            }
            _ => {}
        }
    }

    /// 잠들었다 깼을 때처럼 다른 Mac 으로 가는 터널과 중계 연결을 모두 새로 잇게 한다
    pub fn relink(&self) {
        relink(&self.tunnels, &self.relay_live);
    }

    fn dir(&self) -> PathBuf {
        self.data.join("remote")
    }

    fn key_path(&self) -> PathBuf {
        self.dir().join("id_ed25519")
    }

    fn peers_path(&self) -> PathBuf {
        self.dir().join("peers.json")
    }

    fn relay_path(&self) -> PathBuf {
        self.dir().join("relay.json")
    }

    fn visits_path(&self) -> PathBuf {
        self.dir().join("visits.json")
    }

    /// 중계 서버의 공용 방문 키 (연결 코드에 담아 준다)
    fn visitor_path(&self) -> PathBuf {
        self.dir().join("relay_visitor")
    }

    fn ident_path(&self, name: &str) -> PathBuf {
        self.dir().join("peers").join(name)
    }

    /// 이 앱 전용 키 (중계 서버로 나가는 연결에 쓴다). 없으면 만든다
    pub fn my_key(&self) -> Result<String, String> {
        let key = self.key_path();
        if !key.exists() {
            let host = Command::new("/bin/hostname").arg("-s").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            keygen(&key, &format!("hudson-fleet-app@{}", clean_name(&host)))?;
        }
        std::fs::read_to_string(key.with_extension("pub")).map(|s| s.trim().to_string()).map_err(|e| e.to_string())
    }

    // ── 직접 SSH: 이 Mac 이 받는 쪽 ──

    fn auth_path(&self) -> PathBuf {
        self.ssh_dir.join("authorized_keys")
    }

    /// 이 Mac 의 원격 로그인(SSH)이 켜져 있는지 (22 번에 붙어 본다)
    pub fn remote_login_on() -> bool {
        TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], 22)), Duration::from_millis(400)).is_ok()
    }

    /// 직접 SSH 로 연결한 기기들 [{name, kind, key, tail}] (이 앱이 더한 줄만)
    pub fn allowed(&self) -> Vec<Value> {
        let raw = read_auth(&self.auth_path()).unwrap_or_default();
        auth_lines(&raw)
            .into_iter()
            .map(String::from_utf8_lossy)
            .filter(|l| l.contains(MARK))
            .filter_map(|l| {
                let name = l.rsplit(MARK).next()?.trim().to_string();
                // 옵션 뒤의 키: 옵션 묶음은 따옴표 안에 빈칸이 있을 수 있어 키 종류부터 찾는다
                let at = ["ssh-ed25519 ", "ecdsa-sha2-", "ssh-rsa ", "sk-ssh-ed25519@openssh.com "].iter().filter_map(|k| l.find(k)).min()?;
                let (kind, b64) = parse_key(&l[at..])?;
                Some(json!({ "name": name, "kind": kind, "key": b64, "tail": &b64[b64.len().saturating_sub(12)..] }))
            })
            .collect()
    }

    /// 공개 키를 허락한다 (제한 줄로 더함, 같은 키가 있으면 바꿈)
    pub fn allow(&self, key_line: &str, name: &str) -> Result<(), String> {
        let (kind, b64) = parse_key(key_line).ok_or("공개 키 모양이 아니에요 (ssh-ed25519 AAAA… 한 줄)")?;
        let secret = self.data.join("secret");
        let s = secret.to_string_lossy();
        if s.contains(['"', '\'', '\\', '\n']) {
            return Err("기록 폴더 경로에 따옴표가 있어 허락할 수 없어요".into());
        }
        let line = format!("command=\"cat '{s}'\",restrict,port-forwarding,permitopen=\"127.0.0.1:{}\" {kind} {b64} {MARK}{}", self.port, clean_name(name));
        std::fs::create_dir_all(&self.ssh_dir).map_err(|e| format!("~/.ssh 를 만들지 못했어요: {e}"))?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.ssh_dir, std::fs::Permissions::from_mode(0o700));
        let old = read_auth(&self.auth_path())?;
        // 같은 키의 이 앱 줄은 빼고 새 줄을 더한다 (사람이 직접 적은 다른 줄은 바이트 그대로)
        let mut lines: Vec<&[u8]> = auth_lines(&old).into_iter().filter(|l| !our_line(l, &b64)).collect();
        lines.push(line.as_bytes());
        self.write_auth(&lines)
    }

    /// 허락을 거둔다 (이 앱이 더한 그 키의 줄만)
    pub fn disallow(&self, b64: &str) -> Result<(), String> {
        let old = read_auth(&self.auth_path())?;
        let all = auth_lines(&old);
        let kept: Vec<&[u8]> = all.iter().copied().filter(|l| !our_line(l, b64)).collect();
        if kept.len() == all.len() {
            return Ok(());
        }
        self.write_auth(&kept)
    }

    /// authorized_keys 를 줄들로 바꿔 끼운다 (줄마다 줄바꿈, 나만 읽기)
    fn write_auth(&self, lines: &[&[u8]]) -> Result<(), String> {
        let mut text = Vec::new();
        for l in lines {
            text.extend_from_slice(l);
            text.push(b'\n');
        }
        let tmp = self.auth_path().with_extension("hf.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        std::fs::rename(&tmp, self.auth_path()).map_err(|e| e.to_string())
    }

    /// 같은 네트워크에서 이 Mac 에 닿는 주소 (user@이름.local)
    pub fn default_addr(&self) -> String {
        format!("{}@{}", std::env::var("USER").unwrap_or_default(), local_host_name())
    }

    /// 직접 SSH 연결 코드: 그 기기 전용 키 쌍을 만들어 공개 키는 허락 줄로, 개인 키는 코드에만 (이 Mac 에 남기지 않음)
    pub fn pair_direct(&self, name: &str, addr: &str) -> Result<Value, String> {
        let name = label(name, "기기");
        let addr = if addr.trim().is_empty() { self.default_addr() } else { addr.trim().to_string() };
        let (target, ssh_port) = split_target(&addr)?;
        let tmp = self.dir().join(format!("pair-{}", &random_key()?[..12]));
        let made = (|| {
            let kp = tmp.join("k");
            keygen(&kp, "hf")?;
            let pubk = pub_of(&kp).ok_or("키를 읽지 못했어요")?;
            let packed = pack_private(&std::fs::read_to_string(&kp).map_err(|e| e.to_string())?).ok_or("키를 담지 못했어요")?;
            self.allow(&pubk, &name)?;
            Ok::<_, String>(packed)
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        let packed = made?;
        let ssh = match ssh_port {
            Some(p) => format!("{target}:{p}"),
            None => target,
        };
        let text = format!("{PAIR}via=direct&ssh={}&port={}&id={packed}&name={}", pct_encode(&ssh), self.port, pct_encode(&computer_name()));
        Ok(json!({ "text": text, "name": name }))
    }

    // ── 중계 서버: 이 Mac 이 밖으로 연결을 열어 둔다 ──

    /// 원격용 값이 중계로 연결한 기기의 것인지 (guard 가 요청마다 본다)
    pub fn visit_ok(&self, k: &str) -> bool {
        lock(&self.visits).iter().any(|v| fleet_core::secret::same(k, &v.key))
    }

    /// 중계 도메인 (guard 가 이 Host 로 온 요청을 받는다)
    pub fn relay_domain(&self) -> Option<String> {
        lock(&self.relay).as_ref().and_then(|c| c.domain.clone())
    }

    fn save_visits(&self, list: &[Visit]) -> Result<(), String> {
        write_private(&self.visits_path(), &serde_json::to_string_pretty(list).unwrap_or_default())
    }

    /// 중계로 연결한 기기 하나를 끊는다 (그 원격용 값만 지움)
    pub fn visit_revoke(&self, id: &str) -> Result<(), String> {
        // 입구 기기(g…)도, 종단 간 암호화로 중계를 지나 입구까지 오는 기기(v…)도 입구 열쇠가 있다
        self.gate.remove_key(id)?;
        {
            let mut v = lock(&self.visits);
            v.retain(|x| x.id != id);
            self.save_visits(&v)?;
        }
        // 이미 붙어 있는 연결도 끊는다 (열쇠만 지우면 지금 연결은 그대로 남는다). 다른 기기는 저절로 다시 붙는다
        self.gate.drop_sessions();
        Ok(())
    }

    /// 중계로 연결한 기기를 모두 끊는다
    pub fn visits_clear(&self) -> Result<(), String> {
        self.gate.clear_keys()?;
        {
            let mut v = lock(&self.visits);
            v.clear();
            self.save_visits(&v)?;
        }
        self.gate.drop_sessions();
        Ok(())
    }

    /// 중계 설정을 저장한다 (켜져 있으면 새 설정으로 다시 잇는다)
    pub fn relay_save(&self, target: &str, relay_port: u16, domain: &str) -> Result<RelayConf, String> {
        let (target, ssh_port) = split_target(target)?;
        if relay_port < 1024 {
            return Err("중계 포트는 1024~65535 사이로 적어 주세요".into());
        }
        let domain = clean_domain(domain)?;
        self.my_key()?;
        if !self.visitor_path().exists() {
            keygen(&self.visitor_path(), "hf-visitor")?;
        }
        let on = lock(&self.relay).as_ref().is_some_and(|c| c.on);
        let conf = RelayConf { target, ssh_port, relay_port, domain, on };
        write_private(&self.relay_path(), &serde_json::to_string_pretty(&conf).unwrap_or_default())?;
        *lock(&self.relay) = Some(conf.clone());
        if on {
            self.relay_start(&conf);
        }
        Ok(conf)
    }

    /// 중계 연결 켜기·끄기 (켜면 지금 바로 다시 붙어 본다. 켜 두면 앱을 다시 켜도 이어 붙음)
    pub fn relay_set(&self, on: bool) -> Result<(), String> {
        let mut conf = lock(&self.relay).clone().ok_or("중계 서버를 먼저 저장해 주세요")?;
        conf.on = on;
        write_private(&self.relay_path(), &serde_json::to_string_pretty(&conf).unwrap_or_default())?;
        *lock(&self.relay) = Some(conf.clone());
        if on {
            self.relay_start(&conf);
        } else {
            self.relay_stop();
        }
        Ok(())
    }

    /// 중계를 그만 쓴다: 연결을 끊고 설정·방문 키·연결한 기기를 지운다
    pub fn relay_clear(&self) -> Result<(), String> {
        self.relay_stop();
        *lock(&self.relay) = None;
        // 중계로 붙던 기기(v…)만 지운다: 그 입구 키도 (종단 간 암호화용). 같은 망으로 연결한 기기(g…)는 그대로 둔다
        {
            let mut list = lock(&self.visits);
            for v in list.iter().filter(|v| v.id.starts_with('v')) {
                self.gate.remove_key(&v.id)?;
            }
            list.retain(|v| !v.id.starts_with('v'));
            self.save_visits(&list)?;
        }
        self.gate.drop_sessions();
        let v = self.visitor_path();
        for p in [self.relay_path(), v.clone(), v.with_extension("pub")] {
            if p.exists() {
                std::fs::remove_file(&p).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// 중계 연결 인자: 중계 서버의 중계 포트로 온 것을 이 Mac 의 중계 받는 곳(local)으로 (ssh -R)
    fn relay_args(&self, c: &RelayConf, local: u16) -> Vec<String> {
        let mut a = self.ssh_base(c.ssh_port, &self.key_path());
        a.extend(
            ["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=10", "-o", "ServerAliveCountMax=3", "-o", "LogLevel=ERROR", "-R"]
                .map(String::from),
        );
        a.push(format!("127.0.0.1:{}:127.0.0.1:{local}", c.relay_port));
        a.push(c.target.clone());
        a
    }

    /// 중계 받는 곳을 띄우고(이미 있으면 넘길 곳만 고침) 그 포트. SSH 는 입구로, HTTP 는 중계 도메인을 쓸 때만 앱으로
    fn relay_mux(&self, c: &RelayConf) -> Result<u16, String> {
        let t = mux::Targets { ssh: self.gate.port(), http: c.domain.as_ref().map(|_| self.port) };
        let mut m = lock(&self.mux);
        if let Some(m) = m.as_ref() {
            m.set(t);
            return Ok(m.port);
        }
        let started = mux::Mux::start(t)?;
        let port = started.port;
        *m = Some(started);
        Ok(port)
    }

    fn relay_start(&self, c: &RelayConf) {
        // 종단 간 암호화: 중계로 온 SSH 가 끝날 입구 sshd 를 띄운다 (입구를 꺼 두었으면 이 Mac 안에서만)
        let ready = self.gate.set_relay(true).and_then(|_| self.relay_mux(c));
        let local = match ready {
            Ok(p) => p,
            Err(e) => {
                let mut l = lock(&self.relay_live);
                l.generation += 1;
                // 예전 연결(ssh -R)도 닫는다 (지켜보던 반복이 세대가 바뀌어 그냥 끝나므로, 남기면 아무도 보지 않는 연결이 된다)
                if let Some(mut ch) = l.child.take() {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                l.state = "retry";
                l.since = None;
                l.retry_at = None;
                l.error = Some(e);
                return;
            }
        };
        let args = self.relay_args(c, local);
        let relay_port = c.relay_port;
        let generation = {
            let mut l = lock(&self.relay_live);
            l.generation += 1;
            if let Some(mut ch) = l.child.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
            l.state = "connecting";
            l.since = None;
            l.error = None;
            l.retry_at = None;
            l.generation
        };
        let live = self.relay_live.clone();
        std::thread::spawn(move || relay_loop(live, generation, args, relay_port));
    }

    fn relay_stop(&self) {
        {
            let mut l = lock(&self.relay_live);
            l.generation += 1;
            if let Some(mut ch) = l.child.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
            l.state = "off";
            l.since = None;
            l.error = None;
            l.retry_at = None;
        }
        let _ = self.gate.set_relay(false);
    }

    /// 중계 서버에 넣을 것: 서버 터미널에 한 번 붙여 넣는 명령(이 Mac 줄 + 방문 줄) · Caddy · sshd 설정
    fn relay_lines(&self, c: &RelayConf) -> Value {
        let rp = c.relay_port;
        let name = clean_name(&computer_name());
        // 이 Mac: 중계 포트로만 내보내기(-R), 다른 곳으로 터널(-L)·셸 막기 (permitopen 1번: 아무것도 없는 포트라 -L 이 쓸모없음)
        let mac = pub_of(&self.key_path()).map(|k| format!("restrict,port-forwarding,permitlisten=\"127.0.0.1:{rp}\",permitopen=\"127.0.0.1:1\",command=\"/bin/false\" {k} {MARK}{name}"));
        // 연결한 기기들이 함께 쓰는 방문 키: 중계 포트로만 터널(-L)
        let visitor = pub_of(&self.visitor_path()).map(|k| visitor_line(rp, &format!("{k} {MARK}{name}-visit")));
        let setup = match (&mac, &visitor) {
            (Some(m), Some(v)) => Some(format!("mkdir -p ~/.ssh && chmod 700 ~/.ssh && cat >> ~/.ssh/authorized_keys <<'EOF'\n{m}\n{v}\nEOF\nchmod 600 ~/.ssh/authorized_keys")),
            _ => None,
        };
        json!({
            "setup": setup,
            "caddy": c.domain.as_ref().map(|d| format!("{d} {{\n\treverse_proxy 127.0.0.1:{rp}\n}}")),
            "sshd": "ClientAliveInterval 15\nClientAliveCountMax 3",
        })
    }

    /// 중계 연결 코드: 그 기기의 원격용 값을 새로 만들고, 공용 방문 키와 함께 담는다. 도메인이 있으면 휴대폰용 주소와 QR(SVG)도.
    /// 종단 간 암호화: 그 기기 전용 입구 키 쌍(공개 키는 입구에, 개인 키는 코드에만)과 이 Mac 입구의 열쇠도 담는다
    /// → 그 기기는 중계 서버를 지나 이 Mac 의 입구 sshd 까지 SSH 를 잇고, 중계 서버는 암호문만 넘긴다
    pub fn pair_relay(&self, name: &str) -> Result<Value, String> {
        let c = lock(&self.relay).clone().ok_or("중계 서버를 먼저 저장해 주세요")?;
        let visitor = std::fs::read_to_string(self.visitor_path()).map_err(|_| "중계 방문 키가 없어요. 중계 서버를 다시 저장해 주세요")?;
        let packed = pack_private(&visitor).ok_or("중계 방문 키를 담지 못했어요")?;
        let name = label(name, "기기");
        let k = random_key()?;
        let id = format!("v{}", &k[..10]);
        let tmp = self.dir().join(format!("pair-{}", &random_key()?[..12]));
        let made = (|| {
            let kp = tmp.join("k");
            keygen(&kp, "hf")?;
            let pubk = pub_of(&kp).ok_or("키를 읽지 못했어요")?;
            let gid = pack_private(&std::fs::read_to_string(&kp).map_err(|e| e.to_string())?).ok_or("키를 담지 못했어요")?;
            Ok::<_, String>((pubk, gid))
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        let (pubk, gid) = made?;
        let hk = self.gate.host_key()?;
        let user = std::env::var("USER").unwrap_or_default();
        if !good_user(&user) {
            return Err("이 Mac 의 사용자 이름을 읽지 못했어요".into());
        }
        self.gate.add_key(&pubk, &id)?;
        {
            let mut v = lock(&self.visits);
            v.push(Visit { id, name: name.clone(), key: k.clone(), created: now() });
            self.save_visits(&v)?;
        }
        let ssh = match c.ssh_port {
            Some(p) => format!("{}:{p}", c.target),
            None => c.target.clone(),
        };
        let text = format!(
            "{PAIR}via=relay&ssh={}&port={}&id={packed}&k={k}&name={}&user={}&hk={}&ap={}&gid={gid}",
            pct_encode(&ssh),
            c.relay_port,
            pct_encode(&computer_name()),
            pct_encode(&user),
            pct_encode(&hk),
            self.port
        );
        let url = c.domain.as_ref().map(|d| format!("https://{d}/?k={k}&hfr=1"));
        let qr = url.as_ref().and_then(|u| {
            let code = qrcode::QrCode::with_error_correction_level(u.as_bytes(), qrcode::EcLevel::M).ok()?;
            Some(code.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build())
        });
        Ok(json!({ "text": text, "url": url, "qr": qr, "name": name }))
    }

    /// 입구 연결 코드: 그 기기 전용 열쇠 쌍(공개 키는 입구에, 개인 키는 코드에만)과 원격용 값, 입구 지문, 지금 길 목록을 담는다.
    /// 입구가 꺼져 있으면 켠다
    pub fn pair_gate(&self, name: &str) -> Result<Value, String> {
        let name = label(name, "기기");
        let k = random_key()?;
        let id = format!("g{}", &k[..10]);
        let tmp = self.dir().join(format!("pair-{}", &random_key()?[..12]));
        let made = (|| {
            let kp = tmp.join("k");
            keygen(&kp, "hf")?;
            let pubk = pub_of(&kp).ok_or("키를 읽지 못했어요")?;
            let packed = pack_private(&std::fs::read_to_string(&kp).map_err(|e| e.to_string())?).ok_or("키를 담지 못했어요")?;
            Ok::<_, String>((pubk, packed))
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        let (pubk, packed) = made?;
        self.gate.add_key(&pubk, &id)?;
        {
            let mut v = lock(&self.visits);
            v.push(Visit { id: id.clone(), name: name.clone(), key: k.clone(), created: now() });
            self.save_visits(&v)?;
        }
        self.gate.ensure_on()?;
        self.gate.settle();
        let r = self.gate.routes();
        let s = |key: &str| r[key].as_str().unwrap_or("").to_string();
        if s("lan").is_empty() && s("wan").is_empty() {
            return Err("이 Mac 의 주소를 찾지 못했어요".into());
        }
        let text = format!(
            "{PAIR}via=gate&user={}&lan={}&wan={}&port={}&hk={}&id={packed}&k={k}&name={}",
            pct_encode(&s("user")),
            pct_encode(&s("lan")),
            pct_encode(&s("wan")),
            self.port,
            pct_encode(&s("hk")),
            pct_encode(&computer_name())
        );
        Ok(json!({ "text": text, "name": name, "lan": r["lan"], "wan": r["wan"] }))
    }

    /// 시스템 설정의 공유(원격 로그인) 창을 연다 (켜는 것은 사람이)
    pub fn open_sharing() -> Result<(), String> {
        Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.Sharing-Settings.extension").status().map_err(|e| e.to_string())?;
        Ok(())
    }

    // ── 붙기: 이 Mac 이 붙는 쪽 ──

    pub fn peers(&self) -> Vec<Peer> {
        std::fs::read_to_string(self.peers_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn save_peers(&self, list: &[Peer]) -> Result<(), String> {
        // 원격용 값이 들어 있어 나만 읽기
        write_private(&self.peers_path(), &serde_json::to_string_pretty(list).unwrap_or_default())
    }

    /// 다른 컴퓨터를 더한다. target: 연결 코드 · https 휴대폰용 주소 · user@host[:포트](이 앱 키로)
    pub fn add_peer(&self, name: &str, target: &str, app_port: Option<u16>) -> Result<Peer, String> {
        // 같은 밀리초에 둘을 더해도 겹치지 않게
        let taken: Vec<String> = self.peers().into_iter().map(|p| p.id).collect();
        let base = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 0xffff_ffff;
        let id = (0..).map(|n| format!("p{:x}", base + n)).find(|id| !taken.contains(id)).unwrap_or_default();
        let t = target.trim();
        let peer = if t.starts_with("hudson-fleet://") {
            let p = parse_pairing(t)?;
            let file = unpack_private(&p.ident).ok_or("연결 코드가 잘렸어요. 끝까지 복사해 붙여 넣어 주세요")?;
            let ident = format!("{id}.key");
            let path = self.ident_path(&ident);
            write_private(&path, &file)?;
            // 키가 온전한지 (공개 키를 뽑아 본다)
            let ok = Command::new("ssh-keygen").arg("-y").arg("-f").arg(&path).stdin(Stdio::null()).output().map(|o| o.status.success()).unwrap_or(false);
            if !ok {
                let _ = std::fs::remove_file(&path);
                return Err("연결 코드가 잘렸거나 깨졌어요. 그 Mac 에서 연결 코드를 다시 복사해 주세요".into());
            }
            let fallback = if p.name.is_empty() { p.target.clone() } else { p.name.clone() };
            let via = if p.gate { Some("gate".to_string()) } else { p.relay.then(|| "relay".to_string()) };
            // 종단 간 암호화: 이 기기 전용 입구 키
            let e2e = match &p.e2e {
                Some((user, port, gid)) => {
                    let file = unpack_private(gid).ok_or("연결 코드가 잘렸어요. 끝까지 복사해 붙여 넣어 주세요")?;
                    let inner = format!("{id}.inner.key");
                    let ipath = self.ident_path(&inner);
                    write_private(&ipath, &file)?;
                    let ok = Command::new("ssh-keygen").arg("-y").arg("-f").arg(&ipath).stdin(Stdio::null()).output().map(|o| o.status.success()).unwrap_or(false);
                    if !ok {
                        let _ = std::fs::remove_file(&ipath);
                        let _ = std::fs::remove_file(&path);
                        return Err("연결 코드가 잘렸거나 깨졌어요. 그 Mac 에서 연결 코드를 다시 복사해 주세요".into());
                    }
                    Some(E2e { user: user.clone(), port: *port, ident: inner })
                }
                None => None,
            };
            if let Some(hk) = &p.hostkey {
                write_private(&self.known_path(&id), &format!("hf-gate-{id} {hk}\n"))?;
            }
            Peer { id, name: label(name, &fallback), target: p.target, ssh_port: p.ssh_port, app_port: p.port, via, key: p.key, url: None, ident: Some(ident), routes: p.routes, hostkey: p.hostkey, e2e }
        } else if t.contains("://") {
            let (url, key) = parse_visit_url(t)?;
            let host = url.split_once("://").map(|(_, h)| h.to_string()).unwrap_or_default();
            Peer { id, name: label(name, &host), target: String::new(), ssh_port: None, app_port: 0, via: Some("url".into()), key: Some(key), url: Some(url), ident: None, routes: Vec::new(), hostkey: None, e2e: None }
        } else {
            let (host, ssh_port) = split_target(t)?;
            Peer { id, name: label(name, &host), target: host, ssh_port, app_port: app_port.unwrap_or(8770), via: None, key: None, url: None, ident: None, routes: Vec::new(), hostkey: None, e2e: None }
        };
        let mut list = self.peers();
        list.push(peer.clone());
        self.save_peers(&list)?;
        Ok(peer)
    }

    /// 붙을 주소를 바꾼다 (같은 네트워크 이름이 밖에서 안 닿을 때 등)
    pub fn peer_update(&self, id: &str, target: &str) -> Result<Peer, String> {
        if self.peers().iter().any(|p| p.id == id && p.via.as_deref() == Some("gate")) {
            // 입구로 붙는 컴퓨터: 바깥 주소(host:포트)를 적는다
            let t = target.trim();
            let t = t.rsplit_once('@').map_or(t, |(_, h)| h);
            let r = parse_route("wan", t).or_else(|| parse_route("wan", &format!("{t}:443"))).ok_or("바깥 주소는 myhome.iptime.org:443 처럼 적어 주세요")?;
            if let Some(m) = gate::outside_host_problem(&r.host) {
                return Err(m);
            }
            self.disconnect(id);
            let mut list = self.peers();
            let p = list.iter_mut().find(|p| p.id == id).ok_or("없는 컴퓨터예요")?;
            p.routes.retain(|x| x.kind != "wan");
            p.routes.push(r);
            let out = p.clone();
            self.save_peers(&list)?;
            lock(&self.last_error).remove(id);
            return Ok(out);
        }
        let (host, ssh_port) = split_target(target)?;
        self.disconnect(id);
        let mut list = self.peers();
        let p = list.iter_mut().find(|p| p.id == id).ok_or("없는 컴퓨터예요")?;
        if p.via.as_deref() == Some("url") {
            return Err("주소로 붙는 컴퓨터는 주소를 바꿀 수 없어요".into());
        }
        p.target = host;
        p.ssh_port = ssh_port;
        let out = p.clone();
        self.save_peers(&list)?;
        lock(&self.last_error).remove(id);
        Ok(out)
    }

    pub fn remove_peer(&self, id: &str) -> Result<(), String> {
        self.disconnect(id);
        let all = self.peers();
        if let Some(p) = all.iter().find(|p| p.id == id) {
            for f in p.ident.iter().chain(p.e2e.as_ref().map(|e| &e.ident)) {
                let _ = std::fs::remove_file(self.ident_path(f));
            }
        }
        let _ = std::fs::remove_file(self.known_path(id));
        let list: Vec<Peer> = all.into_iter().filter(|p| p.id != id).collect();
        self.save_peers(&list)
    }

    /// 입구로 붙는 컴퓨터의 호스트 열쇠 파일 (그 열쇠만 믿는다)
    fn known_path(&self, id: &str) -> PathBuf {
        self.ident_path(&format!("{id}.known"))
    }

    /// 입구로 가는 ssh: 그 열쇠만, 입구 지문만 믿고(처음 보는 열쇠도 받지 않음), 빨리 끊김을 알아챈다
    fn gate_args(&self, p: &Peer, r: &Route, local: u16) -> Vec<String> {
        let user = p.target.split_once('@').map(|(u, _)| u).unwrap_or("");
        let o = |s: String| ["-o".to_string(), s];
        let mut a = vec!["-i".to_string(), self.ident_of(p).to_string_lossy().into_owned()];
        for opt in [
            "IdentitiesOnly=yes".to_string(),
            "IdentityAgent=none".into(),
            "BatchMode=yes".into(),
            format!("HostKeyAlias=hf-gate-{}", p.id),
            "StrictHostKeyChecking=yes".into(),
            "CheckHostIP=no".into(),
            format!("UserKnownHostsFile={}", self.known_path(&p.id).display()),
            format!("ConnectTimeout={}", if r.kind == "lan" { 4 } else { 8 }),
            "ServerAliveInterval=5".into(),
            "ServerAliveCountMax=3".into(),
            "ExitOnForwardFailure=yes".into(),
        ] {
            a.extend(o(opt));
        }
        if let Some(k) = kex_opt() {
            a.extend(o(k.to_string()));
        }
        a.extend(["-N".into(), "-p".into(), r.port.to_string(), "-L".into(), format!("127.0.0.1:{local}:127.0.0.1:{}", p.app_port), format!("{user}@{}", r.host)]);
        a
    }

    /// 중계 종단 간 암호화 ssh: 바깥 SSH(중계 서버까지, -W 로 중계 포트에 잇기)를 ProxyCommand 로 두고,
    /// 그 안에서 그 Mac 의 입구 sshd 까지 안쪽 SSH 를 잇는다. 안쪽은 연결 코드에 담겨 온 그 Mac 입구의 열쇠만 믿는다
    fn relay_e2e_args(&self, p: &Peer, e: &E2e, local: u16) -> Vec<String> {
        let mut outer = vec!["/usr/bin/ssh".to_string()];
        outer.extend(self.ssh_base(p.ssh_port, &self.ident_of(p)));
        outer.extend(["-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3", "-o", "LogLevel=ERROR", "-W"].map(String::from));
        outer.push(format!("127.0.0.1:{}", p.app_port));
        outer.push(p.target.clone());
        // ProxyCommand 는 셸이 실행하고 %h 같은 것을 바꾼다 → 낱낱이 따옴표로 묶고 % 는 %% 로
        let proxy = outer.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ").replace('%', "%%");
        let o = |s: String| ["-o".to_string(), s];
        let mut a = vec!["-i".to_string(), self.ident_path(&e.ident).to_string_lossy().into_owned()];
        for opt in [
            "IdentitiesOnly=yes".to_string(),
            "IdentityAgent=none".into(),
            "BatchMode=yes".into(),
            format!("HostKeyAlias=hf-gate-{}", p.id),
            "StrictHostKeyChecking=yes".into(),
            "CheckHostIP=no".into(),
            format!("UserKnownHostsFile={}", self.known_path(&p.id).display()),
            "ConnectTimeout=20".into(),
            "ServerAliveInterval=5".into(),
            "ServerAliveCountMax=3".into(),
            "ExitOnForwardFailure=yes".into(),
            format!("ProxyCommand={proxy}"),
        ] {
            a.extend(o(opt));
        }
        if let Some(k) = kex_opt() {
            a.extend(o(k.to_string()));
        }
        a.extend(["-N".into(), "-L".into(), format!("127.0.0.1:{local}:127.0.0.1:{}", e.port), format!("{}@127.0.0.1", e.user)]);
        a
    }

    /// 입구의 길들을 동시에 시도해 먼저 닿는 길로 (집 안이 곧 닿으면 집 안). → (ssh, 터널 포트, 길)
    fn open_gate(&self, p: &Peer) -> Result<(Child, u16, String), String> {
        struct Try {
            kind: String,
            child: Child,
            local: u16,
            done: bool,
            err: String,
        }
        let routes = if p.routes.is_empty() {
            vec![Route { kind: "lan".into(), host: p.target.split_once('@').map_or(p.target.as_str(), |(_, h)| h).to_string(), port: p.ssh_port.unwrap_or(22) }]
        } else {
            p.routes.clone()
        };
        let mut tries: Vec<Try> = Vec::new();
        for r in &routes {
            let local = free_port().ok_or("빈 포트를 찾지 못했어요")?;
            let child = Command::new("ssh").args(self.gate_args(p, r, local)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("ssh 를 실행하지 못했어요: {e}"))?;
            tries.push(Try { kind: r.kind.clone(), child, local, done: false, err: String::new() });
        }
        let t0 = Instant::now();
        let mut won: Option<usize> = None;
        let mut won_at: Option<Instant> = None;
        while t0.elapsed() < Duration::from_secs(15) {
            for (i, t) in tries.iter_mut().enumerate() {
                if t.done || won == Some(i) {
                    continue;
                }
                if let Ok(Some(_)) = t.child.try_wait() {
                    t.done = true;
                    if let Some(mut e) = t.child.stderr.take() {
                        let _ = e.read_to_string(&mut t.err);
                    }
                    continue;
                }
                if port_open(t.local) {
                    if reaches_app(t.local) {
                        // 집 안이 이기면 바로, 바깥이 먼저면 집 안을 1초 더 기다린다
                        if t.kind == "lan" || won.is_none() {
                            won = Some(i);
                            won_at.get_or_insert_with(Instant::now);
                        }
                    } else {
                        t.done = true;
                        let _ = t.child.kill();
                        let _ = t.child.wait();
                        t.err = "그 Mac 의 hudson-fleet 앱에 닿지 않아요 (앱이 켜져 있는지 확인해 주세요)".into();
                    }
                }
            }
            let lan_pending = tries.iter().enumerate().any(|(i, t)| t.kind == "lan" && !t.done && won != Some(i));
            match won {
                Some(i) if tries[i].kind == "lan" || !lan_pending || won_at.is_some_and(|w| w.elapsed() > Duration::from_secs(1)) => break,
                None if tries.iter().all(|t| t.done) => break,
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut out = None;
        for (i, mut t) in tries.into_iter().enumerate() {
            if won == Some(i) {
                out = Some((t.child, t.local, t.kind));
                continue;
            }
            let _ = t.child.kill();
            let _ = t.child.wait();
            if let (true, Some(mut e)) = (t.err.is_empty(), t.child.stderr.take()) {
                let _ = e.read_to_string(&mut t.err);
            }
            if out.is_none() && won.is_none() {
                lock(&self.last_error).insert(format!("{}:{}", p.id, t.kind), t.err.trim().to_string());
            }
        }
        if let Some(o) = out {
            return Ok(o);
        }
        let say = |kind: &str| {
            let raw = lock(&self.last_error).remove(&format!("{}:{kind}", p.id)).unwrap_or_default();
            let low = raw.to_lowercase();
            if raw.is_empty() {
                "15초 안에 닿지 않았어요".to_string()
            } else if kind == "lan" && (low.contains("could not resolve") || low.contains("timed out") || low.contains("no route")) {
                "집 밖이라 닿지 않아요".to_string()
            } else if low.contains("connection refused") {
                "그 Mac 의 입구가 꺼져 있거나 공유기 포트포워딩이 없어요".to_string()
            } else if low.contains("host key verification failed") || low.contains("remote host identification has changed") {
                "입구 열쇠가 연결 코드와 달라요. 다른 컴퓨터일 수 있어 붙지 않았어요".to_string()
            } else {
                ssh_error(&raw).unwrap_or(raw)
            }
        };
        let mut parts: Vec<String> = Vec::new();
        if routes.iter().any(|r| r.kind == "lan") {
            parts.push(format!("집 안: {}", say("lan")));
        }
        if routes.iter().any(|r| r.kind == "wan") {
            parts.push(format!("바깥: {}", say("wan")));
        } else {
            parts.push("바깥 주소가 없어요 (밖에서 붙으려면 그 Mac 의 설정 → 다른 컴퓨터에서 공유기 포트 열기를 켜 주세요)".into());
        }
        Err(parts.join(" · "))
    }

    /// 붙은 뒤 그 Mac 이 알려 주는 지금 길 목록으로 고친다 (바뀐 바깥 주소·이름이 저절로 퍼진다)
    fn refresh_routes(&self, id: &str, local: u16, key: &str) {
        let Ok((200, _, body)) = http_get(local, "/api/remote/routes", key) else { return };
        let Ok(v) = serde_json::from_slice::<Value>(&body) else { return };
        let mut list = self.peers();
        let Some(p) = list.iter_mut().find(|p| p.id == id) else { return };
        let mut routes: Vec<Route> = ["lan", "wan"].iter().filter_map(|k| parse_route(k, v[*k].as_str()?)).collect();
        // 그 Mac 이 바깥 주소를 모르면 여기서 적어 둔 바깥 주소는 남긴다
        if !routes.iter().any(|r| r.kind == "wan")
            && let Some(w) = p.routes.iter().find(|r| r.kind == "wan")
        {
            routes.push(w.clone());
        }
        let hk = v["hk"].as_str().filter(|h| h.starts_with("ssh-") && h.split_whitespace().count() == 2).map(String::from);
        let user = v["user"].as_str().filter(|u| !u.is_empty()).map(String::from).or_else(|| p.target.split_once('@').map(|(u, _)| u.to_string())).unwrap_or_default();
        let app_port = v["port"].as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0).unwrap_or(p.app_port);
        if routes.is_empty() || (routes == p.routes && (hk.is_none() || hk == p.hostkey) && app_port == p.app_port) {
            return;
        }
        if let Some(lan) = routes.iter().find(|r| r.kind == "lan").or(routes.first()) {
            p.target = format!("{user}@{}", lan.host);
            p.ssh_port = Some(lan.port);
        }
        p.routes = routes;
        p.app_port = app_port;
        if let Some(h) = hk
            && p.hostkey.as_ref() != Some(&h)
        {
            if write_private(&self.known_path(id), &format!("hf-gate-{id} {h}\n")).is_err() {
                return;
            }
            p.hostkey = Some(h);
        }
        let _ = self.save_peers(&list);
    }

    fn ident_of(&self, p: &Peer) -> PathBuf {
        p.ident.as_deref().map(|i| self.ident_path(i)).unwrap_or_else(|| self.key_path())
    }

    /// ssh 공통 인자: 그 키만, 에이전트 안 씀, 묻지 않기, 처음 호스트 키는 받아 두기
    fn ssh_base(&self, ssh_port: Option<u16>, identity: &Path) -> Vec<String> {
        let mut a: Vec<String> = vec![
            "-i".into(),
            identity.to_string_lossy().into_owned(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
            "-o".into(),
            "IdentityAgent=none".into(),
            "-o".into(),
            "BatchMode=yes".into(),
            "-o".into(),
            "StrictHostKeyChecking=accept-new".into(),
            "-o".into(),
            format!("UserKnownHostsFile={}", self.dir().join("known_hosts").display()),
            "-o".into(),
            "ConnectTimeout=10".into(),
        ];
        if let Some(k) = kex_opt() {
            a.extend(["-o".into(), k.to_string()]);
        }
        if let Some(port) = ssh_port {
            a.extend(["-p".into(), port.to_string()]);
        }
        a
    }

    /// 상대 앱의 비밀 값 (허락한 줄의 강제 명령이 찍어 준다)
    fn fetch_secret(&self, p: &Peer) -> Result<String, String> {
        let mut c = Command::new("ssh");
        c.args(self.ssh_base(p.ssh_port, &self.ident_of(p))).arg(&p.target).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = c.spawn().map_err(|e| format!("ssh 를 실행하지 못했어요: {e}"))?;
        let o = wait_output(child, Duration::from_secs(25))?;
        let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
        if !o.status.success() || out.is_empty() {
            return Err(ssh_error(&err).unwrap_or_else(|| "붙지 못했어요. 그 Mac 에서 연결 코드를 새로 만들어 붙여 넣어 주세요".into()));
        }
        let secret = out.lines().last().unwrap_or("").trim().to_string();
        if secret.len() < 16 || !secret.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err("그 Mac 이 앱 비밀 값을 주지 않았어요 (연결 코드가 다른 Mac 의 것일 수 있어요)".into());
        }
        Ok(secret)
    }

    /// 붙는다 → 새 창으로 열 주소. 이미 붙어 있으면 그 터널을 쓴다
    pub fn connect(&self, id: &str) -> Result<Value, String> {
        let p = self.peers().into_iter().find(|p| p.id == id).ok_or("없는 컴퓨터예요")?;
        let r = self.connect_inner(&p);
        match &r {
            Ok(_) => {
                lock(&self.last_error).remove(id);
            }
            Err(e) => {
                lock(&self.last_error).insert(id.to_string(), e.clone());
            }
        }
        r
    }

    fn connect_inner(&self, p: &Peer) -> Result<Value, String> {
        let relay = p.via.as_deref() == Some("relay");
        let gate = p.via.as_deref() == Some("gate");
        // 주소로 붙기: 터널 없이 그 주소를 연다
        if p.via.as_deref() == Some("url") {
            let (url, key) = (p.url.as_deref().ok_or("주소가 없어요")?, p.key.as_deref().ok_or("원격용 값이 없어요")?);
            return Ok(json!({ "url": format!("{url}/?k={key}&hfr=1") }));
        }
        if p.ident.is_none() {
            self.my_key()?;
        }
        let secret = if relay || gate { p.key.clone().ok_or("원격용 값이 없어요. 연결 코드를 다시 붙여 넣어 주세요")? } else { self.fetch_secret(p)? };
        // 살아 있는 터널이 있으면 그대로
        let alive = {
            let mut t = lock(&self.tunnels);
            let ok = t.get_mut(&p.id).map(|tu| matches!(tu.child.try_wait(), Ok(None)) && port_open(tu.local));
            match ok {
                Some(true) => t.get_mut(&p.id).map(|tu| {
                    tu.secret = secret.clone();
                    tu.local
                }),
                Some(false) => {
                    if let Some(mut old) = t.remove(&p.id) {
                        let _ = old.child.kill();
                        let _ = old.child.wait();
                    }
                    None
                }
                None => None,
            }
        };
        let local = match alive {
            Some(l) => l,
            None if gate => {
                let (child, local, kind) = self.open_gate(p)?;
                lock(&self.tunnels).insert(p.id.clone(), Tunnel { child, local, secret: secret.clone(), route: Some(kind) });
                self.refresh_routes(&p.id, local, &secret);
                local
            }
            None => {
                let local = free_port().ok_or("빈 포트를 찾지 못했어요")?;
                let e2e = p.e2e.as_ref().filter(|_| relay);
                let mut c = Command::new("ssh");
                match e2e {
                    // 중계 종단 간 암호화: 중계 서버를 지나 그 Mac 의 입구까지 SSH 를 하나 더
                    Some(e) => {
                        c.args(self.relay_e2e_args(p, e, local));
                    }
                    None => {
                        c.args(self.ssh_base(p.ssh_port, &self.ident_of(p)))
                            .args(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3", "-L"])
                            .arg(format!("127.0.0.1:{local}:127.0.0.1:{}", p.app_port))
                            .arg(&p.target);
                    }
                }
                c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
                let mut child = c.spawn().map_err(|e| format!("ssh 를 실행하지 못했어요: {e}"))?;
                // 터널이 열릴 때까지 (길어야 15초, 안쪽 SSH 를 더 잇는 종단 간 암호화는 25초)
                let limit = Duration::from_secs(if e2e.is_some() { 25 } else { 15 });
                let t0 = Instant::now();
                loop {
                    if port_open(local) {
                        break;
                    }
                    if let Ok(Some(_)) = child.try_wait() {
                        let mut err = String::new();
                        if let Some(mut e) = child.stderr.take() {
                            let _ = e.read_to_string(&mut err);
                        }
                        let nice = if e2e.is_some() {
                            relay_e2e_error(err.trim())
                        } else if relay {
                            relay_visit_error(err.trim())
                        } else {
                            ssh_error(err.trim())
                        };
                        return Err(nice.unwrap_or_else(|| format!("터널을 열지 못했어요: {}", err.trim())));
                    }
                    if t0.elapsed() > limit {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!("터널이 {}초 안에 열리지 않았어요", limit.as_secs()));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                // 터널 끝에 그 Mac 의 앱이 있는지 (터널은 열려도 앱이 꺼졌거나 중계가 끊겼을 수 있다)
                let status = app_status(local);
                if status != Some(200) {
                    let _ = child.kill();
                    let _ = child.wait();
                    // 그 Mac 이 평문 중계를 거절함 (예전 연결 코드): 새 코드를 받아야 한다
                    if relay && status == Some(426) {
                        return Err("그 Mac 이 이제 암호화된 연결만 받아요. 그 Mac 에서 연결 코드를 새로 만들어 이 기기에 다시 붙여 넣어 주세요".into());
                    }
                    return Err(if relay {
                        "그 Mac 이 중계 서버에 붙어 있지 않아요 (그 Mac 앱의 설정 → 다른 컴퓨터에서 중계 연결을 확인해 주세요)".into()
                    } else {
                        "그 Mac 의 hudson-fleet 앱에 닿지 않아요 (앱이 켜져 있는지 확인해 주세요)".into()
                    });
                }
                lock(&self.tunnels).insert(p.id.clone(), Tunnel { child, local, secret: secret.clone(), route: None });
                local
            }
        };
        Ok(json!({ "url": format!("http://127.0.0.1:{local}/?k={secret}&hfr=1"), "local": local }))
    }

    /// 살아 있는 터널이 있으면 그 포트와 보낼 값
    fn live_tunnel(&self, id: &str) -> Option<(u16, String)> {
        let mut t = lock(&self.tunnels);
        let tu = t.get_mut(id)?;
        matches!(tu.child.try_wait(), Ok(None)).then(|| (tu.local, tu.secret.clone()))
    }

    /// 그 기기의 터널 열기 잠금 (기기마다 따로)
    fn link_gate(&self, id: &str) -> LinkGate {
        lock(&self.linking).entry(id.to_string()).or_default().clone()
    }

    /// 워크스페이스: 그 기기로 가는 터널(없으면 연다)과 보낼 값
    pub fn peer_link(&self, id: &str) -> Result<(u16, String), String> {
        // 살아 있는 터널은 잠그지 않고 바로 쓴다 (다른 요청이 이 기기나 다른 기기에 붙어 보는 중이어도 기다리지 않게)
        if let Some(l) = self.live_tunnel(id) {
            return Ok(l);
        }
        if self.peers().iter().any(|p| p.id == id && p.via.as_deref() == Some("url")) {
            return Err("휴대폰용 주소로 더한 기기는 여기서 볼 수 없어요 (연결 코드로 더해 주세요)".into());
        }
        let gate = self.link_gate(id);
        let asked = Instant::now();
        let mut failed = lock(&gate);
        // 기다리는 사이 다른 요청이 터널을 열었으면 그것을 쓴다
        if let Some(l) = self.live_tunnel(id) {
            return Ok(l);
        }
        // 기다리는 사이 다른 요청이 붙어 보다 실패했으면 다시 해 보지 않고 그 까닭을 (닿지 않는 Mac 에 줄줄이 10~40초씩 붙어 보지 않게)
        if let Some((at, e)) = failed.as_ref()
            && *at > asked
        {
            return Err(e.clone());
        }
        if let Err(e) = self.connect(id) {
            *failed = Some((Instant::now(), e.clone()));
            return Err(e);
        }
        *failed = None;
        let t = lock(&self.tunnels);
        let tu = t.get(id).ok_or("터널을 열지 못했어요")?;
        Ok((tu.local, tu.secret.clone()))
    }

    /// 워크스페이스: 그 기기의 API 를 터널로 읽는다 (GET 만). → (상태, 내용 종류, 내용)
    pub fn peer_get(&self, id: &str, path: &str) -> Result<(u16, String, Vec<u8>), String> {
        if !peer_path_ok(path) {
            return Err("다른 기기에서 읽을 수 없는 주소예요".into());
        }
        let (local, secret) = self.peer_link(id)?;
        match http_get(local, path, &secret) {
            // 그 기기 앱이 다시 켜져 비밀 값이 바뀌었으면 한 번 다시 잇는다
            Ok((401, _, _)) => {
                self.disconnect(id);
                let (local, secret) = self.peer_link(id)?;
                http_get(local, path, &secret)
            }
            // 실패: 터널이 정말 죽었을 때만 다시 잇는다. 살아 있으면(그 요청만 느렸음) 터널을 그대로 둔다
            // (터널을 닫으면 같은 터널로 붙어 있던 터미널까지 끊긴다)
            Err(e) => {
                if !self.tunnel_broken(id) {
                    return Err(e);
                }
                let (local, secret) = self.peer_link(id)?;
                http_get(local, path, &secret)
            }
            Ok(r) => Ok(r),
        }
    }

    /// 그 기기로 가는 터널로 보낸 것이 실패했을 때: 터널이 죽었으면(ssh 가 끝났거나 끝의 앱이 답하지 않음) 닫고 true.
    /// 살아 있으면 그대로 두고 false
    pub fn tunnel_broken(&self, id: &str) -> bool {
        let local = {
            let mut t = lock(&self.tunnels);
            let Some(tu) = t.get_mut(id) else { return true };
            if !matches!(tu.child.try_wait(), Ok(None)) {
                if let Some(mut tu) = t.remove(id) {
                    let _ = tu.child.wait();
                }
                return true;
            }
            tu.local
        };
        if app_status(local).is_some() {
            return false;
        }
        let mut t = lock(&self.tunnels);
        // 그새 다른 요청이 새 터널을 열었으면 그것은 두고
        if t.get(id).is_some_and(|tu| tu.local == local)
            && let Some(mut tu) = t.remove(id)
        {
            let _ = tu.child.kill();
            let _ = tu.child.wait();
        }
        true
    }

    /// 기기 고르기: 그 기기에 보내는 것 (만들기·고치기·지우기·실행·터미널 열기 … 이 Mac 에서처럼). 설정·연결 관리·업데이트·폴더 고르기 창은 안 넘김
    pub fn peer_post(&self, id: &str, path: &str, body: &[u8]) -> Result<(u16, String, Vec<u8>), String> {
        if !peer_path_ok(path) {
            return Err("다른 기기에는 보낼 수 없는 것이에요 (설정·다른 컴퓨터·업데이트는 그 Mac 에서)".into());
        }
        if peer_closes(path) {
            return Err(PEER_NO_CLOSE.into());
        }
        let (local, secret) = self.peer_link(id)?;
        match http_req(local, "POST", path, &secret, Some(body)) {
            Ok((401, _, _)) | Err((true, _)) => {
                // 비밀 값이 바뀌었거나 보내기 전에 끊겼으면 다시 잇고 한 번 더 (보낸 뒤 끊긴 것은 다시 보내지 않음)
                self.disconnect(id);
                let (local, secret) = self.peer_link(id)?;
                http_req(local, "POST", path, &secret, Some(body)).map_err(|e| e.1)
            }
            Ok(r) => Ok(r),
            Err((false, e)) => Err(e),
        }
    }

    pub fn disconnect(&self, id: &str) {
        if let Some(mut t) = lock(&self.tunnels).remove(id) {
            let _ = t.child.kill();
            let _ = t.child.wait();
        }
    }

    /// 모든 터널과 중계 연결을 닫는다 (서버가 꺼질 때. 켜 둔 중계는 다음에 켜지면 다시 잇는다)
    pub fn close_all(&self) {
        for (_, mut t) in lock(&self.tunnels).drain() {
            let _ = t.child.kill();
            let _ = t.child.wait();
        }
        self.relay_stop();
        self.gate.stop();
        if let Some(x) = lock(&self.awake_id).take() {
            awake::release(x);
        }
    }

    /// 화면용: 이 Mac 에 연결한 기기·중계 상태와 붙는 컴퓨터 목록·연결 상태
    pub fn view(&self) -> Value {
        let tunnels: HashMap<String, (u16, Option<String>)> = {
            let mut t = lock(&self.tunnels);
            let dead: Vec<String> = t.iter_mut().filter_map(|(k, tu)| (!matches!(tu.child.try_wait(), Ok(None))).then(|| k.clone())).collect();
            for k in dead {
                t.remove(&k);
            }
            t.iter().map(|(k, tu)| (k.clone(), (tu.local, tu.route.clone()))).collect()
        };
        let errors = lock(&self.last_error).clone();
        let peers: Vec<Value> = self
            .peers()
            .into_iter()
            .map(|p| {
                let (local, route) = tunnels.get(&p.id).cloned().map_or((None, None), |(l, r)| (Some(l), r));
                let addr = match p.ssh_port {
                    Some(port) => format!("{}:{port}", p.target),
                    None => p.target.clone(),
                };
                let routes: Vec<Value> = p.routes.iter().map(|r| json!({ "kind": r.kind, "addr": route_text(r) })).collect();
                // 종단 간 암호화: 입구·직접 SSH 는 원래 그 Mac 에서 SSH 가 끝나고, 중계는 새 연결 코드(안쪽 SSH)일 때만
                let e2e = match p.via.as_deref() {
                    Some("relay") => p.e2e.is_some(),
                    Some("url") => false,
                    _ => true,
                };
                json!({ "id": p.id, "name": p.name, "addr": addr, "via": p.via, "url": p.url, "route": route, "routes": routes, "e2e": e2e,
                        "connected": local.is_some_and(port_open), "local": local, "error": errors.get(&p.id) })
            })
            .collect();
        let relay = lock(&self.relay).clone().map(|c| {
            let l = lock(&self.relay_live);
            // e2e_only: 중계로는 암호화된 연결(SSH)만 받음. 도메인(휴대폰·브라우저 주소)을 쓰면 평문 HTTP 도 받는다
            json!({ "target": c.target, "ssh_port": c.ssh_port, "relay_port": c.relay_port, "domain": c.domain, "on": c.on, "e2e_only": c.domain.is_none(),
                    "state": l.state, "since": l.since, "error": l.error, "retry_at": l.retry_at, "lines": self.relay_lines(&c) })
        });
        let visits: Vec<Value> = lock(&self.visits).iter().map(|v| json!({ "id": v.id, "name": v.name, "created": v.created, "kind": if v.id.starts_with('g') { "gate" } else { "relay" } })).collect();
        json!({
            "remote_login": Self::remote_login_on(),
            "allowed": self.allowed(),
            "visits": visits,
            "app_port": self.port,
            "addr": self.default_addr(),
            "peers": peers,
            "relay": relay,
            "gate": self.gate.view(),
            // 잠자기 막기: on 설정 · need 원격을 켜 둠 · held 지금 막는 중
            "awake": { "on": *lock(&self.awake_on), "need": self.hosting(), "held": lock(&self.awake_id).is_some() },
            "now": now(),
        })
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.close_all();
    }
}

/// 중계 연결 스레드: 연결을 열어 두고, 끊기면 2초부터 60초까지 늘려 가며 다시 잇는다. 세대가 바뀌면 멈춘다
fn relay_loop(live: Arc<Mutex<RelayLive>>, generation: u64, args: Vec<String>, relay_port: u16) {
    let mut wait = 2u64;
    loop {
        {
            let mut l = lock(&live);
            if l.generation != generation {
                return;
            }
            l.state = "connecting";
            l.retry_at = None;
        }
        let t0 = Instant::now();
        let errbuf: Arc<Mutex<String>> = Arc::default();
        let spawned = Command::new("ssh").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
        match spawned {
            Err(e) => *lock(&errbuf) = format!("ssh 를 실행하지 못했어요: {e}"),
            Ok(mut child) => {
                let reader = child.stderr.take().map(|mut e| {
                    let eb = errbuf.clone();
                    std::thread::spawn(move || {
                        let mut s = String::new();
                        let _ = e.read_to_string(&mut s);
                        *lock(&eb) = s;
                    })
                });
                {
                    let mut l = lock(&live);
                    if l.generation != generation {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                    l.child = Some(child);
                }
                let mut up = false;
                loop {
                    std::thread::sleep(Duration::from_millis(250));
                    let mut l = lock(&live);
                    if l.generation != generation {
                        return;
                    }
                    let Some(c) = l.child.as_mut() else { return };
                    match c.try_wait() {
                        Ok(None) => {
                            // 3초 넘게 살아 있으면 붙은 것 (포트를 못 열면 ExitOnForwardFailure 로 바로 끝난다)
                            if !up && t0.elapsed() > Duration::from_secs(3) {
                                up = true;
                                l.state = "on";
                                l.since = Some(now());
                                l.error = None;
                            }
                        }
                        _ => {
                            l.child = None;
                            break;
                        }
                    }
                }
                if let Some(r) = reader {
                    let _ = r.join();
                }
            }
        }
        // 오래 붙어 있다 끊겼으면 처음부터 짧게 기다린다. 잠들었다 깨서 일부러 끊었으면 바로
        if t0.elapsed() > Duration::from_secs(60) {
            wait = 2;
        }
        if std::mem::take(&mut lock(&live).quick) {
            wait = 1;
        }
        let err = lock(&errbuf).trim().to_string();
        let msg = relay_error(&err, relay_port).unwrap_or_else(|| match err.lines().last() {
            Some(last) if !last.is_empty() => format!("중계 서버와 연결이 끊겼어요: {last}"),
            _ => "중계 서버와 연결이 끊겼어요".into(),
        });
        {
            let mut l = lock(&live);
            if l.generation != generation {
                return;
            }
            l.state = "retry";
            l.since = None;
            l.error = Some(msg);
            l.retry_at = Some(now() + wait);
        }
        let until = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(250));
            let mut l = lock(&live);
            if l.generation != generation {
                return;
            }
            // 기다리는 중에 깨어났거나 망이 바뀌었으면(relink) 남은 시간을 버리고 바로, 기다림도 처음부터
            if std::mem::take(&mut l.quick) {
                wait = 1;
                break;
            }
        }
        wait = (wait * 2).min(60);
    }
}

/// 잠들었다 깬 것으로 보나: 벽시계는 잠든 동안에도 가고 Instant(macOS 의 깨어 있는 시간)는 멈춘다
fn slept(wall: Duration, awake: Duration) -> bool {
    wall.saturating_sub(awake) > Duration::from_secs(20)
}

/// 지금 바깥으로 나갈 때 쓰는 이 Mac 의 주소 (와이파이·테더링이 바뀌면 달라진다. 망이 없으면 None)
fn net_sig() -> Option<std::net::IpAddr> {
    gate::lan_ip_toward(std::net::IpAddr::from([1, 1, 1, 1]))
}

/// 터널·중계 지키미: 5초마다 잠들었다 깼는지, 나가는 주소가 바뀌었는지 본다. 그랬으면 새로 잇게 한다.
/// (그냥 두면 ssh 가 죽은 연결을 알아챌 때까지 멈춘 터널을 계속 쓰고, 그동안 세션 목록·터미널이 멈춘다)
fn link_watch(tunnels: Weak<Mutex<HashMap<String, Tunnel>>>, live: Weak<Mutex<RelayLive>>) {
    let (mut wall, mut mono, mut net) = (SystemTime::now(), Instant::now(), net_sig());
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let (Some(t), Some(l)) = (tunnels.upgrade(), live.upgrade()) else { return };
        let (w, m, n) = (SystemTime::now(), Instant::now(), net_sig());
        let woke = slept(w.duration_since(wall).unwrap_or_default(), m.duration_since(mono));
        // 망이 없어진 것은 그대로 (다시 생기면 그때 새로)
        let moved = n.is_some() && n != net;
        (wall, mono, net) = (w, m, n);
        if woke || moved {
            relink(&t, &l);
        }
    }
}

/// 다른 Mac 으로 가는 터널을 모두 닫고(다음 요청·터미널이 새 터널을 연다), 중계 연결은 끊어 바로 다시 잇게 한다
fn relink(tunnels: &Mutex<HashMap<String, Tunnel>>, live: &Mutex<RelayLive>) {
    for (_, mut tu) in lock(tunnels).drain() {
        let _ = tu.child.kill();
        let _ = tu.child.wait();
    }
    let mut l = lock(live);
    if let Some(c) = l.child.as_mut() {
        let _ = c.kill();
    }
    // 붙어 있었으면 끊고 바로, 다시 잇기를 기다리던 중이면(망이 없다 돌아왔을 때) 기다림을 끝내고 바로 다시 잇는다
    if l.state != "off" {
        l.quick = true;
    }
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(300)).is_ok()
}

/// 터널 끝에 hudson-fleet 앱이 답하는지 (GET /api/status → 200)
fn reaches_app(port: u16) -> bool {
    app_status(port) == Some(200)
}

/// 터널 끝의 GET /api/status 응답 코드 (200: 앱 · 426: 그 Mac 이 평문 중계를 거절 · None: 답 없음)
fn app_status(port: u16) -> Option<u16> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(3)).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    s.write_all(format!("GET /api/status HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut buf = [0u8; 32];
    let n = s.read(&mut buf).unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]);
    if !head.starts_with("HTTP/1.") {
        return None;
    }
    head.split_whitespace().nth(1).and_then(|c| c.parse().ok())
}

/// 셸 낱말 하나로 (작은따옴표)
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 기기 고르기에서 그 기기로 넘기는 주소: 그 기기의 설정·다른 컴퓨터 연결·업데이트·폴더 고르기 창(그 Mac 화면에 뜸)·터미널 웹소켓(따로 넘김)은 빼고 다
fn peer_path_ok(path: &str) -> bool {
    let bad = ["/api/peer/", "/api/remote", "/api/update", "/api/settings", "/api/mcp", "/api/hook", "/api/pick-folder", "/api/term/ws"];
    path.starts_with("/api/") && !path.contains("..") && !path.contains(['\r', '\n', ' ']) && !bad.iter().any(|b| path.starts_with(b))
}

/// 다른 Mac 의 세션·터미널을 끝내는 요청 (원격에서는 막는다: 그 Mac 에서 하던 일을 실수로 끝내지 않게, 그 Mac 에서만)
/// 앱 세션 닫기 · 앱 터미널 닫기 · 밖의 터미널 세션 닫기 · 앱 터미널을 그 Mac 의 밖의 터미널로 옮기기(앱 터미널이 닫힘)
pub fn peer_closes(path: &str) -> bool {
    let p = norm_path(path);
    ["/api/host/stop", "/api/term/close", "/api/stop", "/api/session/to-terminal"].contains(&p.as_str())
}

pub const PEER_NO_CLOSE: &str = "다른 Mac 의 세션과 터미널은 원격에서 닫을 수 없어요 (그 Mac 에서 닫아 주세요)";

/// 원격용 값(연결 코드로 붙은 다른 기기·휴대폰 주소)으로는 못 하는 것 — 이 Mac 에서만:
/// 이 Mac 의 다른 컴퓨터 연결 (보기도: 연결한 기기·중계 설정·길이 보인다) · 이 Mac 을 거쳐 이 Mac 이 연결한 다른 Mac 으로 가기 ·
/// 업데이트 · 설정 · Claude Code 훅·MCP 설치 바꾸기 · GitHub 로그인·로그아웃 · 이 Mac 화면에 폴더 고르는 창 띄우기.
/// (원격 기기가 버튼 몇 번으로 새 연결 코드·SSH 키를 만들어 계속 들어오거나, 공유기 포트를 열거나, 다른 기기를 끊거나 거두지 못하게)
pub fn host_only(post: bool, path: &str) -> bool {
    let p = norm_path(path);
    if p == "/api/remote" || p.starts_with("/api/remote/") || p.starts_with("/api/peer/") {
        return true;
    }
    post && (["/api/update", "/api/settings", "/api/mcp", "/api/hook", "/api/github/login", "/api/github/logout", "/api/pick-folder", "/api/helper/lend/settings"].contains(&p.as_str())
        || p.starts_with("/api/github/login/"))
}

pub const HOST_ONLY: &str = "이 Mac 의 다른 컴퓨터 연결·업데이트·설정은 이 Mac 에서만 바꿀 수 있어요 (원격으로 붙은 기기에서는 못 해요)";

/// 길 비교용: ? 뒤를 빼고, %XX 를 풀고, // 를 하나로, 끝의 / 를 뺀다 (모양만 바꿔 막힘을 피하지 못하게)
fn norm_path(path: &str) -> String {
    let raw = path.split('?').next().unwrap_or(path);
    let b = raw.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    let mut s = String::from_utf8_lossy(&out).to_string();
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    if s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    s
}

/// 터널 끝 앱에 GET (HTTP/1.0 이라 내용은 끝까지 읽으면 됨). → (상태, 내용 종류, 내용)
fn http_get(port: u16, path: &str, key: &str) -> Result<(u16, String, Vec<u8>), String> {
    http_req(port, "GET", path, key, None).map_err(|e| e.1)
}

/// 터널 끝 앱에 요청. 실패하면 (보내기 전에 실패했는지, 까닭) — 보낸 뒤의 실패는 다시 보내지 않으려고 (말이 두 번 가지 않게)
fn http_req(port: u16, method: &str, path: &str, key: &str, body: Option<&[u8]>) -> Result<(u16, String, Vec<u8>), (bool, String)> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(3)).map_err(|e| (true, format!("그 기기에 닿지 않아요: {e}")))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(25)));
    // 큰 몸(붙인 파일)은 느린 중계로 몇십 초 걸릴 수 있다
    let _ = s.set_write_timeout(Some(Duration::from_secs(if body.is_some_and(|b| b.len() > 1 << 20) { 120 } else { 5 })));
    let mut head = format!("{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nX-HF-Key: {key}\r\nConnection: close\r\n");
    if let Some(b) = body {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    let mut req = head.into_bytes();
    if let Some(b) = body {
        req.extend_from_slice(b);
    }
    s.write_all(&req).map_err(|e| (true, e.to_string()))?;
    let mut raw = Vec::new();
    s.take(64 << 20).read_to_end(&mut raw).map_err(|e| (false, format!("그 기기의 답을 다 받지 못했어요: {e}")))?;
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or((false, "그 기기의 답 모양이 이상해요".to_string()))?;
    let head = String::from_utf8_lossy(&raw[..at]).into_owned();
    let mut body = raw[at + 4..].to_vec();
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or((false, "그 기기의 답 모양이 이상해요".to_string()))?;
    let header = |name: &str| {
        head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    };
    if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        body = unchunk(&body);
    }
    Ok((status, header("content-type").unwrap_or_else(|| "application/octet-stream".into()), body))
}

/// chunked 내용 풀기
fn unchunk(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(nl) = b[i..].windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[i..i + nl]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        i += nl + 2;
        if size == 0 || i + size > b.len() {
            break;
        }
        out.extend_from_slice(&b[i..i + size]);
        i += size + 2;
        if i >= b.len() {
            break;
        }
    }
    out
}

fn free_port() -> Option<u16> {
    TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok().map(|a| a.port())
}

/// 자식이 끝날 때까지 (넘으면 끈다)
fn wait_output(mut child: Child, limit: Duration) -> Result<std::process::Output, String> {
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().map_err(|e| e.to_string()),
            Ok(None) if t0.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{}초 안에 답이 없어요 (주소·네트워크를 확인해 주세요)", limit.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// ssh 오류 → 알아듣기 쉬운 말
fn ssh_error(err: &str) -> Option<String> {
    let e = err.to_lowercase();
    Some(
        if e.contains("connection refused") {
            "그 Mac 에 원격 로그인(SSH)이 꺼져 있어요 (시스템 설정 → 일반 → 공유 → 원격 로그인)".to_string()
        } else if e.contains("permission denied") {
            "그 Mac 이 이 연결 코드를 받지 않았어요. 거둬졌거나 다른 Mac 의 코드일 수 있어요. 그 Mac 에서 연결 코드를 새로 만들어 주세요".to_string()
        } else if e.contains("could not resolve") || e.contains("no route") || e.contains("timed out") || e.contains("operation timed out") {
            "그 Mac 에 닿지 않아요 (주소·네트워크를 확인해 주세요. 밖에서는 같은 네트워크 이름(.local)이 안 닿아요)".to_string()
        } else if e.contains("host key verification failed") || e.contains("remote host identification has changed") {
            "그 Mac 의 호스트 키가 처음 붙었을 때와 달라요. 다른 컴퓨터일 수 있어 붙지 않았어요".to_string()
        } else if e.contains("administratively prohibited") {
            "그 Mac 이 이 포트로 가는 터널을 막았어요 (연결 코드를 새로 만들어 주세요)".to_string()
        } else {
            return None;
        },
    )
}

/// 중계 연결(이 Mac → 중계 서버) 오류 → 쉬운 말
fn relay_error(err: &str, relay_port: u16) -> Option<String> {
    let e = err.to_lowercase();
    Some(if e.contains("forwarding failed") || e.contains("remote port forwarding") {
        format!("중계 서버의 {relay_port} 포트를 열지 못했어요. 예전 연결이 아직 남아 있으면 잠시 뒤 저절로 다시 붙어요 (계속되면 다른 포트로)")
    } else if e.contains("permission denied") {
        "중계 서버가 이 Mac 의 키를 받지 않았어요. [기기 연결하기] → 중계 서버 → '서버 설정' 의 명령을 중계 서버에 붙여 넣었는지 확인해 주세요".into()
    } else if e.contains("connection refused") {
        "중계 서버의 SSH 에 닿지 않아요 (주소·포트를 확인해 주세요)".into()
    } else if e.contains("could not resolve") || e.contains("no route") || e.contains("timed out") || e.contains("network is unreachable") {
        "중계 서버에 닿지 않아요 (주소·이 Mac 의 인터넷을 확인해 주세요)".into()
    } else if e.contains("host key verification failed") || e.contains("remote host identification has changed") {
        "중계 서버의 호스트 키가 처음 붙었을 때와 달라요. 다른 서버일 수 있어 붙지 않았어요".into()
    } else {
        return None;
    })
}

/// 중계를 거쳐 붙을 때(노트북 → 중계 서버) 오류 → 쉬운 말
fn relay_visit_error(err: &str) -> Option<String> {
    let e = err.to_lowercase();
    if e.contains("permission denied") {
        return Some("중계 서버가 이 연결 코드의 키를 받지 않았어요. 그 Mac 의 중계 설정 명령이 아직 서버에 들어가지 않았을 수 있어요".into());
    }
    if e.contains("connection refused") {
        return Some("중계 서버의 SSH 에 닿지 않아요 (연결 코드의 주소·포트를 확인해 주세요)".into());
    }
    ssh_error(err).map(|m| m.replace("그 Mac", "중계 서버"))
}

/// 중계 종단 간 암호화로 붙을 때(노트북 → 중계 서버 → 그 Mac 입구) 오류 → 쉬운 말.
/// 바깥 겹(ProxyCommand 의 ssh)이 중계 서버에 못 닿으면 안쪽 ssh 는 "kex_exchange_identification" 만 보므로
/// 바깥 오류를 먼저 가린다. 그다음 안쪽(그 Mac 입구, user@127.0.0.1), 나머지는 바깥(중계 서버)의 것으로
fn relay_e2e_error(err: &str) -> Option<String> {
    let e = err.to_lowercase();
    // 바깥 겹이 중계 서버에 닿지 못함 (안쪽은 ProxyCommand 로 붙어 "connect to host" 를 쓰지 않는다)
    if let Some(i) = e.find("ssh: connect to host") {
        let port: String = e[i..].split(" port ").nth(1).unwrap_or("").chars().take_while(|c| c.is_ascii_digit()).collect();
        let port = if port.is_empty() { "22".to_string() } else { port };
        if e.contains("timed out") {
            return Some(format!(
                "중계 서버가 답하지 않아요. 이 기기가 붙은 망이 SSH({port}번)를 막고 있을 수 있어요. 다른 망(휴대폰 핫스팟 등)으로 해 보거나, 그 Mac 과 같은 망이면 같은 망 연결 코드를 써 주세요"
            ));
        }
        if e.contains("connection refused") {
            return Some("중계 서버가 연결을 거절했어요 (중계 서버의 SSH 가 꺼졌거나 연결 코드의 주소·포트가 달라요)".into());
        }
        return Some("중계 서버에 닿지 않아요. 이 기기가 인터넷에 붙어 있는지 확인해 주세요".into());
    }
    if e.contains("could not resolve hostname") || e.contains("network is unreachable") {
        return Some("중계 서버에 닿지 않아요. 이 기기가 인터넷에 붙어 있는지 확인해 주세요".into());
    }
    if e.contains("stdio forwarding failed") || e.contains("open failed") || e.contains("connect failed") {
        return Some("그 Mac 이 중계 서버에 붙어 있지 않아요 (그 Mac 앱의 설정 → 다른 컴퓨터에서 중계 연결을 확인해 주세요)".into());
    }
    let host_key = e.contains("host key verification failed") || e.contains("remote host identification has changed");
    // 안쪽은 HostKeyAlias(hf-gate-…) 로 확인하므로 그 이름이 보인다. 없으면 바깥(중계 서버)의 열쇠
    if e.contains("hf-gate-") && (host_key || e.contains("host key for hf-gate-")) {
        return Some("그 Mac 의 열쇠가 연결 코드와 달라요. 중간에서 가로채려는 것일 수 있어 붙지 않았어요".into());
    }
    if host_key {
        return Some("중계 서버의 열쇠가 처음 붙었을 때와 달라요. 중계 서버를 새로 만들었다면 그 Mac 에서 연결 코드를 새로 만들어 붙여 넣어 주세요 (아니면 중간에서 가로채려는 것일 수 있어 붙지 않았어요)".into());
    }
    if e.contains("@127.0.0.1: permission denied") {
        return Some("그 Mac 이 이 기기의 연결을 받지 않았어요. 거둬졌을 수 있어요. 그 Mac 에서 연결 코드를 새로 만들어 붙여 넣어 주세요".into());
    }
    // 바깥 겹(중계 서버)이 방문 키를 받지 않음
    if e.contains("permission denied") {
        return relay_visit_error(err);
    }
    // 중계 포트 끝이 SSH 가 아님: 그 Mac 이 예전 버전(중계 포트가 앱으로 바로 감)이거나 그 Mac 의 입구 sshd 가 떠 있지 않음
    if e.contains("banner") || e.contains("protocol version") || e.contains("invalid ssh identification") || e.contains("kex_exchange_identification") || e.contains("connection closed by unknown port") {
        return Some("그 Mac 이 암호화 연결을 받지 못했어요. 그 Mac 의 hudson-fleet 이 예전 버전이면 업데이트해 주세요 (업데이트했다면 그 Mac 에서 중계를 껐다 켜 보세요)".into());
    }
    relay_visit_error(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_e2e_error_blames_the_right_leg() {
        let kex = "kex_exchange_identification: Connection closed by remote host\r\nConnection closed by UNKNOWN port 65535";
        // 이 기기의 망이 22번을 막음 (2026-12-16 맥미니): 바깥 겹이 시간 초과 → "예전 버전" 이 아니라 망 안내
        let m = relay_e2e_error(&format!("ssh: connect to host 203.0.113.5 port 22: Operation timed out\r\n{kex}")).unwrap();
        assert!(m.contains("SSH(22번)") && m.contains("핫스팟"), "{m}");
        let m = relay_e2e_error(&format!("ssh: connect to host 203.0.113.5 port 2200: Connection timed out\r\n{kex}")).unwrap();
        assert!(m.contains("SSH(2200번)"), "{m}");
        assert!(relay_e2e_error(&format!("ssh: connect to host 203.0.113.5 port 22: Connection refused\r\n{kex}")).unwrap().contains("거절"));
        assert!(relay_e2e_error(&format!("ssh: Could not resolve hostname relay.example.com: nodename nor servname provided\r\n{kex}")).unwrap().contains("인터넷"));
        assert!(relay_e2e_error(&format!("ssh: connect to host 203.0.113.5 port 22: Network is unreachable\r\n{kex}")).unwrap().contains("인터넷"));
        // 중계 서버가 방문 키를 받지 않음
        assert!(relay_e2e_error(&format!("ubuntu@203.0.113.5: Permission denied (publickey).\r\n{kex}")).unwrap().contains("중계 서버가 이 연결 코드의 키"));
        // 열쇠가 다름: 안쪽(그 Mac 입구) / 바깥(중계 서버)
        let inner = "Host key for hf-gate-p1 has changed and you have requested strict checking.\r\nHost key verification failed.";
        assert!(relay_e2e_error(inner).unwrap().starts_with("그 Mac 의 열쇠"));
        let outer = format!("@@@@\r\nWARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\r\nHost key verification failed.\r\n{kex}");
        assert!(relay_e2e_error(&outer).unwrap().starts_with("중계 서버의 열쇠"));
        // 안쪽이 거절 · 그 Mac 이 중계에 없음 · 중계 끝이 SSH 가 아님 (예전 그대로)
        assert!(relay_e2e_error("dongyeop@127.0.0.1: Permission denied (publickey).").unwrap().contains("거둬졌을"));
        assert!(relay_e2e_error("channel 0: open failed: connect failed: Connection refused\r\nstdio forwarding failed").unwrap().contains("중계 서버에 붙어 있지 않아요"));
        assert!(relay_e2e_error(kex).unwrap().contains("예전 버전"));
    }
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn prefers_post_quantum_key_exchange_the_local_ssh_knows() {
        // OpenSSH 10.x: ML-KEM 혼합이 맨 앞, P-256 은 뒤에 남는다
        let new = "sntrup761x25519-sha512\nsntrup761x25519-sha512@openssh.com\nmlkem768x25519-sha256\ncurve25519-sha256\ncurve25519-sha256@libssh.org\necdh-sha2-nistp256\necdh-sha2-nistp384\necdh-sha2-nistp521\ndiffie-hellman-group14-sha256\n".to_string();
        let opt = kex_option(&[new.clone(), new.clone()]).unwrap();
        assert!(opt.starts_with("KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512,"), "{opt}");
        assert!(opt.contains(",ecdh-sha2-nistp256,") && !opt.contains("group16"), "{opt}");
        // 두 ssh 중 하나가 9.6 이면 둘 다 아는 것만 (모르는 이름을 주면 ssh 가 안 뜬다)
        let old96 = "sntrup761x25519-sha512@openssh.com\ncurve25519-sha256\necdh-sha2-nistp256\n".to_string();
        let opt = kex_option(&[new, old96]).unwrap();
        assert_eq!(opt, "KexAlgorithms=sntrup761x25519-sha512@openssh.com,curve25519-sha256,ecdh-sha2-nistp256");
        // 양자 내성이 없는 옛 ssh·물어보지 못함 → 손대지 않음
        assert_eq!(kex_option(&["curve25519-sha256\necdh-sha2-nistp256\n".to_string()]), None);
        assert_eq!(kex_option(&[]), None);
    }

    #[test]
    fn visitors_cannot_touch_host_only_paths() {
        // 보기도 막힘: 다른 컴퓨터 연결 · 다른 Mac 으로 건너가기 (GET·POST 모두)
        for p in ["/api/remote", "/api/remote/op", "/api/remote/routes", "/api/peer/p1/status", "/api/peer/p1/term/ws?id=t", "/api/remote?x=1"] {
            assert!(host_only(false, p) && host_only(true, p), "{p}");
        }
        // 바꾸기만 막힘: 업데이트 · 설정 · 훅·MCP · GitHub 로그인 · 폴더 고르기
        for p in ["/api/update", "/api/settings", "/api/mcp", "/api/hook", "/api/github/login", "/api/github/login/cancel", "/api/github/logout", "/api/pick-folder"] {
            assert!(host_only(true, p) && !host_only(false, p), "{p}");
        }
        // 모양만 바꾼 길도 막힘 (%XX · // · 끝의 /)
        for p in ["/api/%72emote/op", "/api//remote/op", "/api/remote/op/", "/api/peer%2Fp1/status", "/api/%75pdate"] {
            assert!(host_only(true, p), "{p}");
        }
        // 세션 보기·입력·Tasks·터미널은 그대로
        for p in ["/api/sessions", "/api/session/say", "/api/term/start", "/api/term/ws", "/api/task", "/api/host/answer", "/api/github", "/api/remotes", "/api/status"] {
            assert!(!host_only(true, p) && !host_only(false, p), "{p}");
        }
        assert!(peer_closes("/api/%74erm/close") && peer_closes("/api/stop/"));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hfremote-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn allows_and_disallows_keys_with_restrictions() {
        let d = tmp("allow");
        let mut r = Remote::new(&d.join("data"), 8770);
        r.ssh_dir = d.join("ssh");
        std::fs::create_dir_all(&r.ssh_dir).unwrap();
        // 사람이 직접 적은 줄은 그대로 둔다
        std::fs::write(r.auth_path(), "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHUMANxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx me@laptop\n").unwrap();
        let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAPPxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx hudson-fleet-app@book";
        r.allow(key, "my book").unwrap();
        let text = std::fs::read_to_string(r.auth_path()).unwrap();
        assert!(text.contains("me@laptop"));
        let line = text.lines().find(|l| l.contains(MARK)).unwrap();
        assert!(line.starts_with("command=\"cat '"), "{line}");
        assert!(line.contains("restrict,port-forwarding,permitopen=\"127.0.0.1:8770\""), "{line}");
        assert!(line.ends_with("hudson-fleet-app:my-book"), "{line}");
        let a = r.allowed();
        assert_eq!(a.len(), 1);
        r.allow(key, "book2").unwrap();
        assert_eq!(r.allowed().len(), 1, "같은 키를 다시 허락하면 한 줄만");
        assert!(r.allow("rm -rf /", "x").is_err());
        r.disallow(a[0]["key"].as_str().unwrap()).unwrap();
        assert!(r.allowed().is_empty());
        assert!(std::fs::read_to_string(r.auth_path()).unwrap().contains("me@laptop"));
        assert_eq!(mode(&r.auth_path()), 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn never_wipes_authorized_keys_it_cannot_read() {
        let d = tmp("authkeys");
        let mut r = Remote::new(&d.join("data"), 8770);
        r.ssh_dir = d.join("ssh");
        std::fs::create_dir_all(&r.ssh_dir).unwrap();
        // 사람이 적은 줄: CP949 로 저장된 이름(UTF-8 아님), CRLF 줄, 빈 줄, 끝 줄바꿈 없음
        let mine: &[u8] = b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHUMANxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx \xb1\xe8\xb5\xbf\xbf\xb1@pc\r\n\nssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx other";
        std::fs::write(r.auth_path(), mine).unwrap();
        let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAPPxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx hudson-fleet-app@book";
        r.allow(key, "book").unwrap();
        let after = std::fs::read(r.auth_path()).unwrap();
        assert!(after.starts_with(mine), "사람이 적은 줄은 바이트 그대로");
        assert!(after[mine.len()..].starts_with(b"\ncommand=\"cat '") && after.ends_with(b"hudson-fleet-app:book\n"));
        assert_eq!(r.allowed().len(), 1, "UTF-8 아닌 줄이 있어도 연결한 기기 목록은 보인다");
        // 거두면 원래 바이트로 (끝 줄바꿈만 더해짐)
        r.disallow(r.allowed()[0]["key"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read(r.auth_path()).unwrap(), [mine, b"\n"].concat());
        // 읽을 수 없는 파일(권한 없음): 덮어쓰지 않고 멈춘다
        std::fs::set_permissions(r.auth_path(), std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(r.auth_path()).is_err() {
            assert!(r.allow(key, "book").unwrap_err().contains("읽지 못해"));
            assert!(r.disallow("AAAAC3NzaC1lZDI1NTE5AAAAIHUMAN").unwrap_err().contains("읽지 못해"));
            std::fs::set_permissions(r.auth_path(), std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(std::fs::read(r.auth_path()).unwrap(), [mine, b"\n"].concat(), "그대로");
        }
        std::fs::set_permissions(r.auth_path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        // 파일이 없으면 새로 만든다
        std::fs::remove_file(r.auth_path()).unwrap();
        r.allow(key, "book").unwrap();
        assert_eq!(r.allowed().len(), 1);
        assert_eq!(auth_lines(&std::fs::read(r.auth_path()).unwrap()).len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn direct_code_carries_a_device_key() {
        let d = tmp("direct");
        let mut a = Remote::new(&d.join("a"), 8770);
        a.ssh_dir = d.join("a-ssh");
        let code = a.pair_direct("노트북", "me@studio.local").unwrap();
        let text = code["text"].as_str().unwrap();
        assert!(text.starts_with("hudson-fleet://pair?via=direct&ssh=me@studio.local&port=8770&id="), "{text}");
        // 받는 쪽: 그 기기 이름으로 제한 줄 하나, 개인 키는 남기지 않음
        let allowed = a.allowed();
        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0]["name"], "노트북");
        assert!(std::fs::read_dir(a.dir()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with("pair-")), "임시 키를 지움");
        // 붙는 쪽: 코드를 붙여 넣으면 그 키로
        let b = Remote::new(&d.join("b"), 8770);
        let p = b.add_peer("", text, None).unwrap();
        assert_eq!((p.via.as_deref(), p.target.as_str(), p.ssh_port, p.app_port), (None, "me@studio.local", None, 8770));
        let path = b.ident_of(&p);
        assert_eq!(mode(&path), 0o600);
        let derived = Command::new("ssh-keygen").arg("-y").arg("-f").arg(&path).output().unwrap();
        let derived = String::from_utf8_lossy(&derived.stdout);
        let (_, b64) = parse_key(&derived).unwrap();
        assert_eq!(allowed[0]["key"].as_str().unwrap(), b64, "붙는 쪽 키 = 받는 쪽이 허락한 키");
        // 주소 바꾸기, 빼면 키 파일도 지움
        let p2 = b.peer_update(&p.id, "me@203.0.113.5:2222").unwrap();
        assert_eq!((p2.target.as_str(), p2.ssh_port), ("me@203.0.113.5", Some(2222)));
        b.remove_peer(&p.id).unwrap();
        assert!(!path.exists());
        // 잘린 코드는 거절
        assert!(b.add_peer("", &text[..text.len() / 2], None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn relay_codes_one_visit_key_per_device() {
        let d = tmp("relay");
        let r = Remote::new(&d.join("a"), 8770);
        assert!(r.relay_save("-oProxyCommand=x", 18770, "").is_err());
        assert!(r.relay_save("me@relay.example.com", 80, "").is_err(), "1024 아래 포트는 안 됨");
        assert!(r.relay_save("me@relay.example.com", 18770, "not a domain").is_err());
        let c = r.relay_save("me@relay.example.com:2200", 18770, "https://Studio.Example.com/").unwrap();
        assert_eq!((c.target.as_str(), c.ssh_port, c.domain.as_deref(), c.on), ("me@relay.example.com", Some(2200), Some("studio.example.com"), false));
        assert_eq!(mode(&r.visitor_path()), 0o600);
        // 서버에 붙여 넣을 명령: 이 Mac 줄 + 방문 줄
        let lines = r.relay_lines(&lock(&r.relay).clone().unwrap());
        let setup = lines["setup"].as_str().unwrap();
        assert!(setup.starts_with("mkdir -p ~/.ssh && chmod 700 ~/.ssh && cat >> ~/.ssh/authorized_keys <<'EOF'\n"), "{setup}");
        assert!(setup.contains("restrict,port-forwarding,permitlisten=\"127.0.0.1:18770\",permitopen=\"127.0.0.1:1\",command=\"/bin/false\" ssh-ed25519 "), "{setup}");
        assert!(setup.contains("restrict,port-forwarding,permitopen=\"127.0.0.1:18770\",permitlisten=\"127.0.0.1:1\",command=\"/bin/false\" ssh-ed25519 "), "{setup}");
        assert_eq!(lines["caddy"].as_str().unwrap(), "studio.example.com {\n\treverse_proxy 127.0.0.1:18770\n}");
        // 기기마다 원격용 값
        let c1 = r.pair_relay("노트북").unwrap();
        let c2 = r.pair_relay("휴대폰").unwrap();
        let k1 = c1["url"].as_str().unwrap().split("k=").nth(1).unwrap().split('&').next().unwrap().to_string();
        let k2 = c2["url"].as_str().unwrap().split("k=").nth(1).unwrap().split('&').next().unwrap().to_string();
        assert!(k1 != k2 && r.visit_ok(&k1) && r.visit_ok(&k2) && !r.visit_ok(&"0".repeat(64)));
        assert!(c1["qr"].as_str().unwrap().contains("<svg"));
        assert_eq!(mode(&r.visits_path()), 0o600);
        // 다시 켜도 그대로
        drop(r);
        let r = Remote::new(&d.join("a"), 8770);
        assert!(r.visit_ok(&k1) && r.relay_domain().as_deref() == Some("studio.example.com"));
        // 붙는 쪽: 중계 코드 → 중계 서버로, 그 기기의 값으로
        let b = Remote::new(&d.join("b"), 8770);
        let p = b.add_peer("", c1["text"].as_str().unwrap(), None).unwrap();
        assert_eq!((p.via.as_deref(), p.target.as_str(), p.ssh_port, p.app_port, p.key.as_deref()), (Some("relay"), "me@relay.example.com", Some(2200), 18770, Some(k1.as_str())));
        assert!(b.ident_of(&p).exists());
        // 종단 간 암호화: 그 Mac 입구의 열쇠만 믿고, 이 기기 전용 입구 키로 그 Mac 앱 포트까지
        let e = p.e2e.clone().expect("새 중계 코드는 종단 간 암호화");
        assert_eq!((e.user.as_str(), e.port), (std::env::var("USER").unwrap().as_str(), 8770));
        assert_eq!(mode(&b.ident_path(&e.ident)), 0o600);
        let hk = r.gate.host_key().unwrap();
        assert_eq!(p.hostkey.as_deref(), Some(hk.as_str()));
        assert_eq!(std::fs::read_to_string(b.known_path(&p.id)).unwrap(), format!("hf-gate-{} {hk}\n", p.id));
        let gate_keys = std::fs::read_to_string(d.join("a/remote/gate/keys")).unwrap();
        let id1 = lock(&r.visits).iter().find(|v| v.name == "노트북").unwrap().id.clone();
        assert!(gate_keys.lines().any(|l| l.ends_with(&format!(" hf-gate:{id1}")) && l.starts_with("restrict,port-forwarding,permitopen=\"127.0.0.1:8770\"")), "{gate_keys}");
        let args = b.relay_e2e_args(&p, &e, 40001).join(" ");
        assert!(args.contains("StrictHostKeyChecking=yes") && args.contains(&format!("HostKeyAlias=hf-gate-{}", p.id)), "{args}");
        assert!(args.contains("-W' '127.0.0.1:18770' 'me@relay.example.com'") && args.contains("'-p' '2200'"), "{args}");
        assert!(args.ends_with(&format!("-N -L 127.0.0.1:40001:127.0.0.1:8770 {}@127.0.0.1", e.user)), "{args}");
        // 예전 중계 코드(안쪽 SSH 없음)도 받는다 (예전 Mac · 도메인을 쓰는 Mac)
        let old = c1["text"].as_str().unwrap().split("&user=").next().unwrap().to_string();
        let po = b.add_peer("예전", &old, None).unwrap();
        assert!(po.e2e.is_none() && po.hostkey.is_none());
        let u = b.add_peer("폰", c2["url"].as_str().unwrap(), None).unwrap();
        assert_eq!((u.via.as_deref(), u.url.as_deref(), u.key.as_deref()), (Some("url"), Some("https://studio.example.com"), Some(k2.as_str())));
        assert_eq!(b.connect(&u.id).unwrap()["url"].as_str().unwrap(), format!("https://studio.example.com/?k={k2}&hfr=1"));
        assert!(b.add_peer("", "http://evil.example.com/?k=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", None).is_err(), "http 는 이 컴퓨터 주소만");
        assert_eq!(mode(&b.peers_path()), 0o600, "원격용 값이 든 목록은 나만 읽기");
        // 한 기기만 끊기 (그 기기의 입구 키도)
        r.visit_revoke(&id1).unwrap();
        assert!(!r.visit_ok(&k1) && r.visit_ok(&k2));
        assert!(!std::fs::read_to_string(d.join("a/remote/gate/keys")).unwrap().contains(&format!("hf-gate:{id1}")));
        r.relay_clear().unwrap();
        assert!(!r.visit_ok(&k2) && r.relay_domain().is_none() && !r.relay_path().exists() && !r.visitor_path().exists());
        assert!(!std::fs::read_to_string(d.join("a/remote/gate/keys")).unwrap().contains("hf-gate:v"), "중계 기기의 입구 키도 지움");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn packs_keys_and_text() {
        let d = tmp("pack");
        let k = d.join("k");
        keygen(&k, "hf").unwrap();
        let file = std::fs::read_to_string(&k).unwrap();
        let packed = pack_private(&file).unwrap();
        assert!(packed.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        let back = unpack_private(&packed).unwrap();
        let k2 = d.join("k2");
        write_private(&k2, &back).unwrap();
        let o = Command::new("ssh-keygen").arg("-y").arg("-f").arg(&k2).output().unwrap();
        assert!(o.status.success(), "되살린 키가 쓸 수 있는 키");
        for s in ["Mac Studio", "동엽의 Mac", "a&b=c", "me@host:22", "1+1%"] {
            assert_eq!(pct_decode(&pct_encode(s)), s);
        }
        assert_eq!(pct_encode("동엽의\u{a0}Mac Studio"), "동엽의+Mac+Studio", "빈칸(줄바꿈 없는 빈칸 포함)은 +");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 가짜 터널: 오래 도는 프로세스 + 그 로컬 포트 (answer 면 HTTP 로 답하는 가짜 앱)
    fn fake_tunnel(answer: bool) -> Tunnel {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let local = l.local_addr().unwrap().port();
        if answer {
            std::thread::spawn(move || {
                for mut s in l.incoming().flatten() {
                    let mut b = [0u8; 512];
                    let _ = s.read(&mut b);
                    let _ = s.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok");
                }
            });
        } else {
            drop(l);
        }
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        Tunnel { child, local, secret: "s".into(), route: None }
    }

    #[test]
    fn keeps_live_tunnels_and_drops_dead_ones() {
        assert!(slept(Duration::from_secs(600), Duration::from_secs(5)), "10분 잠듦");
        assert!(!slept(Duration::from_secs(6), Duration::from_secs(5)), "그냥 5초");
        assert!(!slept(Duration::from_secs(0), Duration::from_secs(5)), "시계를 뒤로 돌려도 잠든 것 아님");

        let d = tmp("tunnels");
        let r = Remote::new(&d.join("a"), 8770);
        // 살아 있고 끝의 앱이 답함 → 그대로 (느린 요청 하나로 같은 터널의 터미널까지 끊지 않음)
        lock(&r.tunnels).insert("live".into(), fake_tunnel(true));
        assert!(!r.tunnel_broken("live"));
        assert!(lock(&r.tunnels).contains_key("live"));
        // ssh 는 돌지만 끝이 답하지 않음 → 닫음
        lock(&r.tunnels).insert("mute".into(), fake_tunnel(false));
        assert!(r.tunnel_broken("mute"));
        assert!(!lock(&r.tunnels).contains_key("mute"));
        // ssh 가 끝남 → 닫음
        let mut t = fake_tunnel(true);
        let _ = t.child.kill();
        let _ = t.child.wait();
        lock(&r.tunnels).insert("dead".into(), t);
        assert!(r.tunnel_broken("dead"));
        assert!(r.tunnel_broken("none"), "없는 터널");

        // 깨어남: 터널을 모두 닫는다
        lock(&r.tunnels).insert("x".into(), fake_tunnel(true));
        r.relink();
        assert!(lock(&r.tunnels).is_empty());

        // 잠자기 막기: 원격을 켜 두지 않았으면 들지 않고, 설정은 남는다
        assert_eq!(r.view()["awake"], json!({ "on": true, "need": false, "held": false }));
        r.awake_set(false).unwrap();
        assert_eq!(Remote::new(&d.join("a"), 8770).view()["awake"]["on"], false);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_unreachable_mac_does_not_block_the_others() {
        let d = tmp("linking");
        let r = Arc::new(Remote::new(&d.join("a"), 8770));
        let live = fake_tunnel(true);
        let port = live.local;
        lock(&r.tunnels).insert("b".into(), live);
        // C 에 붙어 보는 중 (C 의 잠금을 쥠): 살아 있는 B 의 터널은 기다리지 않고 바로
        let c_gate = r.link_gate("c");
        let mut c_busy = lock(&c_gate);
        let t0 = Instant::now();
        assert_eq!(r.peer_link("b").unwrap().0, port);
        // B 자신의 잠금을 쥐고 있어도 살아 있는 터널은 바로 (잠그기 전에 본다)
        let b_gate = r.link_gate("b");
        let b_busy = lock(&b_gate);
        assert_eq!(r.peer_link("b").unwrap().0, port);
        drop(b_busy);
        // 터널이 없는 다른 기기도 C 를 기다리지 않는다 (없는 기기라 바로 실패)
        assert_eq!(r.peer_link("x").unwrap_err(), "없는 컴퓨터예요");
        assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
        // C 를 기다리던 요청: 앞 요청이 붙지 못했으면 다시 붙어 보지 않고 그 까닭을 받는다
        let r2 = r.clone();
        let waiting = std::thread::spawn(move || r2.peer_link("c"));
        std::thread::sleep(Duration::from_millis(200));
        *c_busy = Some((Instant::now(), "15초 안에 닿지 않았어요".into()));
        drop(c_busy);
        assert_eq!(waiting.join().unwrap().unwrap_err(), "15초 안에 닿지 않았어요");
        // 그 뒤에 온 요청은 스스로 다시 붙어 본다 (없는 기기라 그 까닭)
        assert_eq!(r.peer_link("c").unwrap_err(), "없는 컴퓨터예요");
        let _ = std::fs::remove_dir_all(&d);
    }
}
