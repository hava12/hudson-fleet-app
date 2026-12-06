//! 다른 컴퓨터 잇기 (SSH).
//!
//! - **허락하기 (이 컴퓨터가 서버)**: 다른 컴퓨터의 hudson-fleet 앱 공개 키를 `~/.ssh/authorized_keys` 에 제한 줄로 더한다:
//!   `command="cat '<기록 폴더>/secret'",restrict,port-forwarding,permitopen="127.0.0.1:<앱 포트>" <키> hudson-fleet-app:<이름>`.
//!   그 키로는 셸이 열리지 않고(무엇을 실행하든 앱 비밀 값만 찍힘), 터널은 이 앱 포트로만 열린다.
//! - **붙기 (다른 컴퓨터에)**: 이 앱 전용 키(`기록 폴더/remote/id_ed25519`)로 SSH 에 붙어 상대 앱의 비밀 값을 받고
//!   (상대 앱을 다시 켜면 비밀 값이 바뀌어 붙을 때마다 새로), `ssh -N -L 127.0.0.1:<빈 포트>:127.0.0.1:<상대 앱 포트>` 터널을 연다.
//!   화면은 `http://127.0.0.1:<빈 포트>/?k=<비밀 값>` 을 새 창으로 연다 (상대 앱 화면 그대로).
//! - 처음 붙는 컴퓨터의 호스트 키는 받아 둔다 (`remote/known_hosts`, accept-new: 다음부터 바뀌면 붙지 않음).
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

/// 허락한 줄에 붙이는 표시 (이 앱이 더한 줄만 보이고 지운다)
const MARK: &str = "hudson-fleet-app:";

/// 붙을 다른 컴퓨터
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    pub name: String,
    /// SSH 주소: user@host 또는 ~/.ssh/config 의 이름
    pub target: String,
    /// SSH 포트 (없으면 22 또는 ~/.ssh/config)
    #[serde(default)]
    pub ssh_port: Option<u16>,
    /// 상대 앱 포트 (기본 8770)
    #[serde(default = "default_app_port")]
    pub app_port: u16,
}

fn default_app_port() -> u16 {
    8770
}

struct Tunnel {
    child: Child,
    local: u16,
}

pub struct Remote {
    data: PathBuf,
    port: u16,
    /// ~/.ssh (시험에서는 바꿀 수 있게)
    ssh_dir: PathBuf,
    tunnels: Mutex<HashMap<String, Tunnel>>,
    last_error: Mutex<HashMap<String, String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

impl Remote {
    pub fn new(data: &Path, port: u16) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        Self { data: data.to_path_buf(), port, ssh_dir: home.join(".ssh"), tunnels: Mutex::default(), last_error: Mutex::default() }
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

    // ── 붙는 쪽: 이 앱 전용 키 ──

    /// 이 앱 전용 공개 키 (없으면 만든다)
    pub fn my_key(&self) -> Result<String, String> {
        let key = self.key_path();
        if !key.exists() {
            std::fs::create_dir_all(self.dir()).map_err(|e| e.to_string())?;
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(self.dir(), std::fs::Permissions::from_mode(0o700));
            }
            let host = Command::new("/bin/hostname").arg("-s").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            let o = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", &format!("hudson-fleet-app@{}", clean_name(&host)), "-f"])
                .arg(&key)
                .output()
                .map_err(|e| format!("ssh-keygen 을 실행하지 못했어요: {e}"))?;
            if !o.status.success() {
                return Err(format!("키를 만들지 못했어요: {}", String::from_utf8_lossy(&o.stderr)));
            }
        }
        std::fs::read_to_string(key.with_extension("pub")).map(|s| s.trim().to_string()).map_err(|e| e.to_string())
    }

    // ── 허락하는 쪽: authorized_keys ──

    fn auth_path(&self) -> PathBuf {
        self.ssh_dir.join("authorized_keys")
    }

    /// 이 Mac 의 원격 로그인(SSH)이 켜져 있는지 (22 번에 붙어 본다)
    pub fn remote_login_on() -> bool {
        TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], 22)), Duration::from_millis(400)).is_ok()
    }

    /// 이 앱이 허락한 키들 [{name, kind, tail}]
    pub fn allowed(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.auth_path()).unwrap_or_default();
        text.lines()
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

    /// 다른 컴퓨터 앱의 공개 키를 허락한다 (제한 줄로 더함, 같은 키가 있으면 바꿈)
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
        let old = std::fs::read_to_string(self.auth_path()).unwrap_or_default();
        // 같은 키의 이 앱 줄은 빼고 새 줄을 더한다 (사람이 직접 적은 다른 줄은 그대로)
        let mut lines: Vec<&str> = old.lines().filter(|l| !(l.contains(MARK) && l.contains(&b64))).collect();
        lines.push(&line);
        let text = format!("{}\n", lines.join("\n"));
        let tmp = self.auth_path().with_extension("hf.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        std::fs::rename(&tmp, self.auth_path()).map_err(|e| e.to_string())
    }

    /// 허락을 거둔다 (이 앱이 더한 그 키의 줄만)
    pub fn disallow(&self, b64: &str) -> Result<(), String> {
        let old = std::fs::read_to_string(self.auth_path()).unwrap_or_default();
        let kept: Vec<&str> = old.lines().filter(|l| !(l.contains(MARK) && l.contains(b64))).collect();
        if kept.len() == old.lines().count() {
            return Ok(());
        }
        let text = if kept.is_empty() { String::new() } else { format!("{}\n", kept.join("\n")) };
        let tmp = self.auth_path().with_extension("hf.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        std::fs::rename(&tmp, self.auth_path()).map_err(|e| e.to_string())
    }

    // ── 붙는 쪽: 다른 컴퓨터 목록과 터널 ──

    pub fn peers(&self) -> Vec<Peer> {
        std::fs::read_to_string(self.peers_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn save_peers(&self, list: &[Peer]) -> Result<(), String> {
        std::fs::create_dir_all(self.dir()).map_err(|e| e.to_string())?;
        std::fs::write(self.peers_path(), serde_json::to_string_pretty(list).unwrap_or_default()).map_err(|e| e.to_string())
    }

    /// 다른 컴퓨터를 더한다. target: user@host[:ssh 포트] 또는 ~/.ssh/config 의 이름
    pub fn add_peer(&self, name: &str, target: &str, app_port: Option<u16>) -> Result<Peer, String> {
        let t = target.trim();
        if t.is_empty() || t.starts_with('-') || t.contains(char::is_whitespace) {
            return Err("SSH 주소는 user@host 처럼 빈칸 없이 적어 주세요".into());
        }
        // user@host:2222 → 포트 따로
        let (host, ssh_port) = match t.rsplit_once(':') {
            Some((h, p)) if !h.contains(']') && p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h.to_string(), p.parse().ok()),
            _ => (t.to_string(), None),
        };
        let mut list = self.peers();
        let id = format!("p{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 0xffff_ffff);
        let peer = Peer { id, name: if name.trim().is_empty() { host.clone() } else { name.trim().chars().take(40).collect() }, target: host, ssh_port, app_port: app_port.unwrap_or(8770) };
        list.push(peer.clone());
        self.save_peers(&list)?;
        Ok(peer)
    }

    pub fn remove_peer(&self, id: &str) -> Result<(), String> {
        self.disconnect(id);
        let list: Vec<Peer> = self.peers().into_iter().filter(|p| p.id != id).collect();
        self.save_peers(&list)
    }

    /// ssh 공통 인자: 이 앱 키만, 묻지 않기, 처음 호스트 키는 받아 두기
    fn ssh_args(&self, p: &Peer) -> Vec<String> {
        let mut a = vec![
            "-i".into(),
            self.key_path().to_string_lossy().into_owned(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
            // 시스템 ssh-agent 를 쓰지 않는다 (물어보기만 해도 에이전트가 깨어나 ~/.ssh/agent 를 만든다)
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
        if let Some(port) = p.ssh_port {
            a.extend(["-p".into(), port.to_string()]);
        }
        a
    }

    /// 상대 앱의 비밀 값 (허락한 줄의 강제 명령이 찍어 준다)
    fn fetch_secret(&self, p: &Peer) -> Result<String, String> {
        let mut c = Command::new("ssh");
        c.args(self.ssh_args(p)).arg(&p.target).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = c.spawn().map_err(|e| format!("ssh 를 실행하지 못했어요: {e}"))?;
        let o = wait_output(child, Duration::from_secs(25))?;
        let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
        if !o.status.success() || out.is_empty() {
            return Err(ssh_error(&err).unwrap_or_else(|| "붙지 못했어요. 그 컴퓨터에서 이 앱의 키를 허락했는지 확인해 주세요".into()));
        }
        let secret = out.lines().last().unwrap_or("").trim().to_string();
        if secret.len() < 16 || !secret.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err("그 컴퓨터가 앱 비밀 값을 주지 않았어요 (허락한 키가 아닌 다른 키로 붙었을 수 있어요)".into());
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
        self.my_key()?;
        let secret = self.fetch_secret(p)?;
        // 살아 있는 터널이 있으면 그대로
        let alive = {
            let mut t = lock(&self.tunnels);
            let ok = t.get_mut(&p.id).map(|tu| matches!(tu.child.try_wait(), Ok(None)) && port_open(tu.local));
            match ok {
                Some(true) => t.get(&p.id).map(|tu| tu.local),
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
            None => {
                let local = free_port().ok_or("빈 포트를 찾지 못했어요")?;
                let mut c = Command::new("ssh");
                c.args(self.ssh_args(p))
                    .args(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-L"])
                    .arg(format!("127.0.0.1:{local}:127.0.0.1:{}", p.app_port))
                    .arg(&p.target)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped());
                let mut child = c.spawn().map_err(|e| format!("ssh 를 실행하지 못했어요: {e}"))?;
                // 터널이 열릴 때까지 (길어야 15초)
                let t0 = Instant::now();
                loop {
                    if port_open(local) {
                        break;
                    }
                    if let Ok(Some(_)) = child.try_wait() {
                        let mut err = String::new();
                        if let Some(mut e) = child.stderr.take() {
                            use std::io::Read;
                            let _ = e.read_to_string(&mut err);
                        }
                        return Err(ssh_error(err.trim()).unwrap_or_else(|| format!("터널을 열지 못했어요: {}", err.trim())));
                    }
                    if t0.elapsed() > Duration::from_secs(15) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("터널이 15초 안에 열리지 않았어요".into());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                lock(&self.tunnels).insert(p.id.clone(), Tunnel { child, local });
                local
            }
        };
        Ok(json!({ "url": format!("http://127.0.0.1:{local}/?k={secret}"), "local": local }))
    }

    pub fn disconnect(&self, id: &str) {
        if let Some(mut t) = lock(&self.tunnels).remove(id) {
            let _ = t.child.kill();
            let _ = t.child.wait();
        }
    }

    /// 모든 터널을 닫는다 (앱이 꺼질 때)
    pub fn close_all(&self) {
        for (_, mut t) in lock(&self.tunnels).drain() {
            let _ = t.child.kill();
            let _ = t.child.wait();
        }
    }

    /// 화면용: 이 컴퓨터의 허락 상태와 다른 컴퓨터 목록·연결 상태
    pub fn view(&self) -> Value {
        let tunnels: HashMap<String, u16> = {
            let mut t = lock(&self.tunnels);
            let dead: Vec<String> = t.iter_mut().filter_map(|(k, tu)| (!matches!(tu.child.try_wait(), Ok(None))).then(|| k.clone())).collect();
            for k in dead {
                t.remove(&k);
            }
            t.iter().map(|(k, tu)| (k.clone(), tu.local)).collect()
        };
        let errors = lock(&self.last_error).clone();
        let peers: Vec<Value> = self
            .peers()
            .into_iter()
            .map(|p| {
                let local = tunnels.get(&p.id).copied();
                json!({ "id": p.id, "name": p.name, "target": p.target, "ssh_port": p.ssh_port, "app_port": p.app_port,
                        "connected": local.is_some_and(port_open), "local": local, "error": errors.get(&p.id) })
            })
            .collect();
        json!({
            "key": self.key_path().with_extension("pub").exists().then(|| self.my_key().ok()).flatten(),
            "remote_login": Self::remote_login_on(),
            "allowed": self.allowed(),
            "app_port": self.port,
            "user": std::env::var("USER").unwrap_or_default(),
            "peers": peers,
        })
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(300)).is_ok()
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
            "그 컴퓨터에 원격 로그인(SSH)이 꺼져 있어요 (시스템 설정 → 일반 → 공유 → 원격 로그인)".to_string()
        } else if e.contains("permission denied") {
            "그 컴퓨터가 이 앱의 키를 받지 않았어요. 그 컴퓨터 앱의 설정 → 다른 컴퓨터에서 이 키를 허락해 주세요".to_string()
        } else if e.contains("could not resolve") || e.contains("no route") || e.contains("timed out") || e.contains("operation timed out") {
            "그 컴퓨터에 닿지 않아요 (주소·네트워크·VPN 을 확인해 주세요)".to_string()
        } else if e.contains("host key verification failed") || e.contains("remote host identification has changed") {
            "그 컴퓨터의 호스트 키가 처음 붙었을 때와 달라요. 다른 컴퓨터일 수 있어 붙지 않았어요".to_string()
        } else if e.contains("administratively prohibited") {
            "그 컴퓨터가 이 포트로 가는 터널을 막았어요 (상대 앱 포트를 확인해 주세요)".to_string()
        } else {
            return None;
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hfremote-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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
        assert_eq!(a[0]["name"], "my-book");
        // 같은 키를 다시 허락하면 한 줄만
        r.allow(key, "book2").unwrap();
        assert_eq!(r.allowed().len(), 1);
        assert!(r.allow("rm -rf /", "x").is_err());
        r.disallow(a[0]["key"].as_str().unwrap()).unwrap();
        assert!(r.allowed().is_empty());
        assert!(std::fs::read_to_string(r.auth_path()).unwrap().contains("me@laptop"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(r.auth_path()).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn makes_a_key_and_keeps_peers() {
        let d = tmp("peers");
        let r = Remote::new(&d, 8770);
        let k = r.my_key().unwrap();
        assert!(k.starts_with("ssh-ed25519 "), "{k}");
        assert_eq!(r.my_key().unwrap(), k, "다시 부르면 같은 키");
        let p = r.add_peer("Studio", "me@studio.local:2222", None).unwrap();
        assert_eq!((p.target.as_str(), p.ssh_port, p.app_port), ("me@studio.local", Some(2222), 8770));
        assert!(r.add_peer("", "-oProxyCommand=x", None).is_err());
        assert!(r.add_peer("", "a b", None).is_err());
        assert_eq!(r.peers().len(), 1);
        r.remove_peer(&p.id).unwrap();
        assert!(r.peers().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
