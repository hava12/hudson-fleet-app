//! 입구: 이 앱이 직접 띄우는 SSH 서버. macOS 에 들어 있는 /usr/sbin/sshd 를 이 사용자 권한으로, 앱 전용 설정·열쇠로 돌린다.
//! 공유기 포트포워딩이 여기로 오게 하면 밖(카페·핫스팟)에서도 붙는다. 시스템 설정의 원격 로그인은 켜지 않아도 된다.
//! 기기 열쇠로만 들어오고 비밀번호는 없다. 셸·다른 포트·역방향은 막혀 이 앱으로 가는 터널(-L 127.0.0.1:<앱 포트>)만 열린다.
//! 관리자: 공유기에 포트를 자동으로 열어 두고(UPnP, 10분마다 다시 확인) 공인 주소를 살펴 길 목록에 쓴다.

use super::{keygen, local_host_name, lock, now, port_open, write_private};
use igd_next::{AddPortError, PortMappingProtocol};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const SSHD: &str = "/usr/sbin/sshd";
/// 공유기에서 열어 볼 바깥 포트 (앞부터. 443 은 회사·학교 망에서도 대개 나갈 수 있다)
const WAN_PORTS: [u16; 4] = [443, 8443, 18722, 28722];
/// 공유기 자동 열기를 다시 확인하는 주기와 임대 시간 (앱이 꺼지면 임대가 끝나 저절로 닫힌다)
const NAT_EVERY: Duration = Duration::from_secs(600);
const NAT_LEASE: u32 = 3600;
/// 공유기에 남기는 설명
const NAT_DESC: &str = "hudson-fleet";

fn default_port() -> u16 {
    std::env::var("HUDSON_FLEET_GATE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8722)
}

/// 입구 설정 (remote/gate/gate.json)
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct GateConf {
    /// 켜 두기 (앱을 다시 켜도 다시 띄운다)
    #[serde(default)]
    pub on: bool,
    /// 이 Mac 에서 받는 포트
    #[serde(default = "default_port")]
    pub port: u16,
    /// 밖에서 쓸 주소 (공유기 DDNS 이름이나 고정 IP). 없으면 공유기가 알려 준 공인 주소
    #[serde(default)]
    pub wan_host: Option<String>,
    /// 공유기에 직접 넣은 바깥 포트 (자동 열기를 쓰지 않을 때)
    #[serde(default)]
    pub wan_port: Option<u16>,
    /// 공유기에 자동으로 열기 (UPnP)
    #[serde(default)]
    pub upnp: bool,
}

impl Default for GateConf {
    fn default() -> Self {
        Self { on: false, port: default_port(), wan_host: None, wan_port: None, upnp: false }
    }
}

/// 입구 프로세스의 지금 상태
#[derive(Default)]
struct Live {
    /// 지금 도는 감시 스레드의 세대 (끄거나 다시 켜면 올려 옛 스레드를 멈춘다)
    generation: u64,
    /// off · starting · on · retry
    state: &'static str,
    since: Option<u64>,
    error: Option<String>,
    child: Option<Child>,
}

/// 공유기 자동 열기 결과
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Nat {
    /// off · checking · ok · fail
    pub state: String,
    /// 공유기 주소
    pub router: Option<String>,
    /// 공유기가 알려 준 바깥(공인) 주소
    pub ext_ip: Option<String>,
    /// 공유기에 연 바깥 포트
    pub ext_port: Option<u16>,
    /// 이 Mac 의 집 안 주소
    pub lan_ip: Option<String>,
    /// 공인 주소가 없는 회선 (통신사가 여러 집을 주소 하나로 묶음)
    pub cgnat: bool,
    pub error: Option<String>,
    pub checked_at: Option<u64>,
}

pub struct Gate {
    dir: PathBuf,
    app_port: u16,
    conf: Arc<Mutex<GateConf>>,
    live: Arc<Mutex<Live>>,
    nat: Arc<Mutex<Nat>>,
    /// 관리자 깨우기 (설정을 바꾸거나 [다시 확인])
    wake: Arc<(Mutex<u64>, Condvar)>,
    keeper: Mutex<bool>,
    /// 중계가 이 입구를 쓴다 (종단 간 암호화: 중계로 온 SSH 가 여기서 끝난다). 입구를 꺼 두었어도 이 Mac 안(127.0.0.1)에서만 띄운다
    relay: Mutex<bool>,
    /// 기기 열쇠 파일을 읽고 고쳐 쓰는 동안 (동시에 더하고 거두면 거둔 열쇠가 되살아나지 않게)
    keys_lock: Mutex<()>,
}

impl Gate {
    pub fn new(dir: &Path, app_port: u16) -> Self {
        let g = Self {
            dir: dir.to_path_buf(),
            app_port,
            conf: Arc::default(),
            live: Arc::default(),
            nat: Arc::default(),
            wake: Arc::default(),
            keeper: Mutex::new(false),
            relay: Mutex::new(false),
            keys_lock: Mutex::new(()),
        };
        if let Some(c) = std::fs::read_to_string(g.conf_path()).ok().and_then(|t| serde_json::from_str::<GateConf>(&t).ok()) {
            *lock(&g.conf) = c;
        }
        let c = g.conf();
        if c.on {
            if let Err(e) = g.start() {
                let mut l = lock(&g.live);
                l.state = "retry";
                l.error = Some(e);
            }
            if c.upnp {
                g.nat_kick();
            }
        }
        g
    }

    fn conf_path(&self) -> PathBuf {
        self.dir.join("gate.json")
    }
    fn cfg_path(&self) -> PathBuf {
        self.dir.join("sshd_config")
    }
    fn host_path(&self) -> PathBuf {
        self.dir.join("host_ed25519")
    }
    fn keys_path(&self) -> PathBuf {
        self.dir.join("keys")
    }
    fn log_path(&self) -> PathBuf {
        self.dir.join("gate.log")
    }
    fn pid_path(&self) -> PathBuf {
        self.dir.join("sshd.pid")
    }

    pub fn conf(&self) -> GateConf {
        lock(&self.conf).clone()
    }

    fn save(&self, c: &GateConf) -> Result<(), String> {
        write_private(&self.conf_path(), &serde_json::to_string_pretty(c).unwrap_or_default())?;
        *lock(&self.conf) = c.clone();
        Ok(())
    }

    /// 입구의 호스트 열쇠 "ssh-ed25519 AAAA…" (없으면 만든다. 앱을 다시 켜거나 업데이트해도 같다 → 연결 코드에 담아 가짜 입구를 막는다)
    pub fn host_key(&self) -> Result<String, String> {
        let p = self.host_path();
        if !p.exists() {
            keygen(&p, "hudson-fleet-gate")?;
        }
        let t = std::fs::read_to_string(p.with_extension("pub")).map_err(|e| e.to_string())?;
        let mut it = t.split_whitespace();
        match (it.next(), it.next()) {
            (Some(k), Some(b)) => Ok(format!("{k} {b}")),
            _ => Err("입구 열쇠를 읽지 못했어요".into()),
        }
    }

    /// sshd 설정: 열쇠로만, 셸·TTY·역방향·다른 포트 없이 이 앱 포트로 가는 터널만.
    /// 입구를 켰으면 모든 주소에서, 중계만 쓰면 이 Mac 안(127.0.0.1)에서만 받는다
    fn config(&self, c: &GateConf) -> String {
        let user = std::env::var("USER").unwrap_or_default();
        let listen = std::env::var("HUDSON_FLEET_GATE_LISTEN").ok().filter(|s| !s.is_empty());
        let listen = match listen {
            Some(a) => format!("ListenAddress {a}\n"),
            None if c.on => "ListenAddress 0.0.0.0\nListenAddress ::\n".into(),
            None => "ListenAddress 127.0.0.1\n".into(),
        };
        let q = |p: PathBuf| format!("\"{}\"", p.display());
        // 열쇠를 자꾸 틀리는 곳을 잠깐 막기 (OpenSSH 9.8 부터: macOS 14 이하의 sshd 는 이 줄을 몰라 입구가 아예 안 뜬다)
        let penalties = if sshd_knows_penalties() { "PerSourcePenalties authfail:30s noauth:5s\nPerSourcePenaltyExemptList 127.0.0.1/32,::1/128\n" } else { "" };
        format!(
            "# hudson-fleet 입구 (앱이 만든 파일이에요. 앱이 켤 때마다 다시 써요)\n\
             Port {port}\n{listen}HostKey {host}\nPidFile {pid}\nAuthorizedKeysFile {keys}\n\
             AuthenticationMethods publickey\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n\
             UsePAM no\nPermitRootLogin no\nStrictModes no\nAllowUsers {user}\n\
             AllowTcpForwarding local\nAllowStreamLocalForwarding no\nAllowAgentForwarding no\nX11Forwarding no\nPermitTunnel no\n\
             PermitTTY no\nPermitUserRC no\nPermitUserEnvironment no\nGatewayPorts no\nPermitOpen 127.0.0.1:{app}\nForceCommand /usr/bin/false\n\
             MaxAuthTries 3\nMaxStartups 10:30:60\nLoginGraceTime 20\nClientAliveInterval 15\nClientAliveCountMax 3\n\
             {penalties}PrintMotd no\nLogLevel INFO\n",
            port = c.port,
            host = q(self.host_path()),
            pid = q(self.pid_path()),
            keys = q(self.keys_path()),
            app = self.app_port,
        )
    }

    /// 기기 열쇠 한 줄 (끝의 hf-gate:<id> 로 찾아 지운다)
    fn key_line(&self, key: &str, id: &str) -> String {
        format!("restrict,port-forwarding,permitopen=\"127.0.0.1:{}\",command=\"/usr/bin/false\" {key} hf-gate:{id}", self.app_port)
    }

    pub fn add_key(&self, key: &str, id: &str) -> Result<(), String> {
        let _k = lock(&self.keys_lock);
        let mut t = std::fs::read_to_string(self.keys_path()).unwrap_or_default();
        if !t.is_empty() && !t.ends_with('\n') {
            t.push('\n');
        }
        t.push_str(&self.key_line(key, id));
        t.push('\n');
        write_private(&self.keys_path(), &t)
    }

    pub fn remove_key(&self, id: &str) -> Result<(), String> {
        let _k = lock(&self.keys_lock);
        let tag = format!(" hf-gate:{id}");
        let t = std::fs::read_to_string(self.keys_path()).unwrap_or_default();
        let kept: String = t.lines().filter(|l| !l.trim_end().ends_with(&tag)).map(|l| format!("{l}\n")).collect();
        write_private(&self.keys_path(), &kept)
    }

    pub fn clear_keys(&self) -> Result<(), String> {
        let _k = lock(&self.keys_lock);
        write_private(&self.keys_path(), "")
    }

    /// 지금 입구로 붙어 있는 연결을 모두 끊는다 (기기를 거두거나 입구를 끄거나 다시 띄울 때).
    /// sshd 는 연결마다 자식 프로세스를 두어, 열쇠를 지우거나 본 sshd 를 꺼도 이미 붙은 연결은 그대로 남는다.
    /// 거두지 않은 기기는 터널이 끊긴 것을 알아채고 저절로 다시 붙는다
    pub fn drop_sessions(&self) {
        let pid = lock(&self.live).child.as_ref().map(|c| c.id());
        if let Some(p) = pid {
            kill_children(p);
        }
    }

    /// 앱 포트가 바뀌었으면 열쇠 줄의 허용 포트도 맞춘다
    fn refresh_keys(&self) -> Result<(), String> {
        let _k = lock(&self.keys_lock);
        let t = std::fs::read_to_string(self.keys_path()).unwrap_or_default();
        let lines: Vec<String> = t
            .lines()
            .filter_map(|l| {
                let mut parts = l.split_whitespace().rev();
                let tag = parts.next()?.strip_prefix("hf-gate:")?.to_string();
                let b64 = parts.next()?;
                let kind = parts.next()?;
                Some(self.key_line(&format!("{kind} {b64}"), &tag))
            })
            .collect();
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        if text != t {
            write_private(&self.keys_path(), &text)?;
        }
        Ok(())
    }

    /// 지난번 앱이 갑자기 꺼져 남은 입구가 포트를 잡고 있으면 끈다 (이 앱의 설정으로 뜬 sshd 일 때만)
    fn kill_stale(&self) {
        let Some(pid) = std::fs::read_to_string(self.pid_path()).ok().and_then(|t| t.trim().parse::<u32>().ok()) else { return };
        let cmd = Command::new("/bin/ps").args(["-p", &pid.to_string(), "-o", "command="]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        if cmd.contains("sshd") && cmd.contains(&*self.cfg_path().to_string_lossy()) {
            kill_children(pid);
            let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
            std::thread::sleep(Duration::from_millis(300));
        }
        let _ = std::fs::remove_file(self.pid_path());
    }

    /// 입구를 띄운다 (이미 떠 있으면 새 설정으로 다시)
    pub fn start(&self) -> Result<(), String> {
        let c = self.conf();
        self.host_key()?;
        if !self.keys_path().exists() {
            write_private(&self.keys_path(), "")?;
        }
        self.refresh_keys()?;
        write_private(&self.cfg_path(), &self.config(&c))?;
        let t = Command::new(SSHD).arg("-t").arg("-f").arg(self.cfg_path()).output().map_err(|e| format!("sshd 를 실행하지 못했어요: {e}"))?;
        if !t.status.success() {
            return Err(format!("입구 설정이 맞지 않아요: {}", String::from_utf8_lossy(&t.stderr).trim()));
        }
        let generation = {
            let mut l = lock(&self.live);
            l.generation += 1;
            l.state = "starting";
            l.error = None;
            l.since = None;
            if let Some(mut ch) = l.child.take() {
                // 새 설정(열쇠·듣는 주소)으로 다시 띄우면 예전 연결도 끊는다 (남으면 꺼진 같은 망·거둔 기기가 그대로 쓴다)
                kill_children(ch.id());
                let _ = ch.kill();
                let _ = ch.wait();
            }
            l.generation
        };
        self.kill_stale();
        let (live, cfg, log, port) = (self.live.clone(), self.cfg_path(), self.log_path(), c.port);
        std::thread::spawn(move || supervise(live, generation, cfg, log, port));
        Ok(())
    }

    /// 입구를 끈다 (설정은 그대로)
    pub fn stop(&self) {
        let mut l = lock(&self.live);
        l.generation += 1;
        l.state = "off";
        l.since = None;
        l.error = None;
        if let Some(mut ch) = l.child.take() {
            kill_children(ch.id());
            let _ = ch.kill();
            let _ = ch.wait();
        }
    }

    /// 켜기·끄기 (켜 두면 앱을 다시 켜도 다시 띄운다). 끄더라도 중계가 쓰면 이 Mac 안에서만 받게 다시 띄운다
    pub fn set_on(&self, on: bool) -> Result<(), String> {
        let mut c = self.conf();
        c.on = on;
        self.save(&c)?;
        if on || *lock(&self.relay) {
            self.start()?;
        } else {
            self.stop();
        }
        self.nat_kick();
        Ok(())
    }

    /// 중계가 이 입구를 쓰는지 (중계를 켜고 끌 때). 입구가 꺼져 있으면 이 Mac 안에서만 띄우거나 끈다
    pub fn set_relay(&self, need: bool) -> Result<(), String> {
        let was = std::mem::replace(&mut *lock(&self.relay), need);
        if self.conf().on {
            return Ok(());
        }
        let running = matches!(lock(&self.live).state, "starting" | "on" | "retry");
        if need && (!running || !was) {
            self.start()
        } else {
            if !need && was {
                self.stop();
            }
            Ok(())
        }
    }

    /// 입구 sshd 포트 (중계로 온 SSH 를 넘길 곳)
    pub fn port(&self) -> u16 {
        self.conf().port
    }

    /// 꺼져 있으면 켠다 (연결 코드를 만들 때)
    pub fn ensure_on(&self) -> Result<(), String> {
        let running = matches!(lock(&self.live).state, "starting" | "on");
        if self.conf().on && running {
            return Ok(());
        }
        self.set_on(true)
    }

    /// 공유기 자동 열기가 도는 중이면 끝날 때까지 (길어야 8초) 기다린다 (연결 코드에 바깥 주소를 담으려고)
    pub fn settle(&self) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(8) {
            let c = self.conf();
            let st = lock(&self.nat).state.clone();
            if !(c.on && c.upnp) || st == "ok" || st == "fail" {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// 밖에서 붙는 길: 공유기 자동 열기 · 직접 넣은 바깥 주소와 포트
    pub fn save_wan(&self, upnp: bool, wan_host: &str, wan_port: Option<u16>) -> Result<(), String> {
        let host = wan_host.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_ascii_lowercase();
        if !host.is_empty() && !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']')) {
            return Err("바깥 주소는 myhome.iptime.org 나 203.0.113.7 처럼 적어 주세요".into());
        }
        if let Some(m) = outside_host_problem(&host) {
            return Err(m);
        }
        let mut c = self.conf();
        c.upnp = upnp;
        c.wan_host = (!host.is_empty()).then_some(host);
        c.wan_port = wan_port.filter(|p| *p > 0);
        self.save(&c)?;
        self.nat_kick();
        Ok(())
    }

    /// 관리자를 깨운다 (없으면 띄운다)
    pub fn nat_kick(&self) {
        {
            let (m, cv) = &*self.wake;
            *lock(m) += 1;
            cv.notify_all();
        }
        let mut k = lock(&self.keeper);
        if !*k {
            *k = true;
            let (conf, nat, wake) = (self.conf.clone(), self.nat.clone(), self.wake.clone());
            std::thread::spawn(move || keeper(conf, nat, wake));
        }
    }

    /// 길 목록: 집 안(이 Mac 의 Bonjour 이름) · 바깥(DDNS 이름이나 공유기가 알려 준 공인 주소)
    pub fn routes(&self) -> Value {
        let c = self.conf();
        let n = lock(&self.nat).clone();
        let lan = std::env::var("HUDSON_FLEET_GATE_LAN").ok().filter(|s| !s.is_empty()).unwrap_or_else(local_host_name);
        // 적어 둔 바깥 주소가 안쪽 주소(0.0.0.0·192.168.x …)면 쓰지 않는다 (예전에 받아 둔 잘못된 값)
        let written = c.wan_host.clone().filter(|h| outside_host_problem(h).is_none());
        // 바깥 주소를 적지 않았으면: 자동 열기는 공유기가 알려 준 공인 주소, 직접 넣기(바깥 포트를 적음)는 찾아 둔 공인 IP
        let manual = !c.upnp && c.wan_port.is_some();
        let found = ((c.upnp && n.state == "ok") || (manual && n.state == "manual")) && !n.cgnat;
        let wan_host = written.or_else(|| if found { n.ext_ip.clone() } else { None });
        let wan_port = c.wan_port.or(if n.state == "ok" { n.ext_port } else { None }).unwrap_or(c.port);
        json!({
            "user": std::env::var("USER").unwrap_or_default(),
            "lan": (!lan.is_empty()).then(|| host_port(&lan, c.port)),
            "wan": wan_host.map(|h| host_port(&h, wan_port)),
            "port": self.app_port,
            "hk": self.host_key().ok(),
        })
    }

    pub fn view(&self) -> Value {
        let c = self.conf();
        let (state, since, error) = {
            let l = lock(&self.live);
            (if l.state.is_empty() { "off" } else { l.state }, l.since, l.error.clone())
        };
        let n = lock(&self.nat).clone();
        // 입구를 꺼 두고 중계만 쓰면(이 Mac 안에서만 뜸) 입구는 꺼짐으로 보이고, 중계용으로 도는지는 따로
        let relay = *lock(&self.relay);
        let (state, since, error) = if c.on { (state, since, error) } else { ("off", None, None) };
        json!({
            "on": c.on, "port": c.port, "state": state, "since": since, "error": error, "for_relay": relay && !c.on,
            "upnp": c.upnp, "wan_host": c.wan_host, "wan_port": c.wan_port,
            // 적어 둔 바깥 주소가 안쪽 주소면 그 까닭 (예전에 받아 둔 0.0.0.0 등. 길에는 쓰지 않는다)
            "wan_host_problem": c.wan_host.as_deref().and_then(outside_host_problem),
            "nat": n, "lan_ip": n.lan_ip.clone().or_else(|| lan_ip_toward("1.1.1.1".parse().ok()?).map(|ip| ip.to_string())),
            "routes": self.routes(),
        })
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.stop();
    }
}

/// host:port (IPv6 는 [주소]:포트)
fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// 입구 sshd 의 자식(붙어 있는 연결 하나하나)을 끝낸다
fn kill_children(pid: u32) {
    let _ = Command::new("/usr/bin/pkill").args(["-TERM", "-P", &pid.to_string()]).status();
}

/// 이 Mac 의 sshd 가 PerSourcePenalties 를 아는지 (OpenSSH 9.8 부터. 한 번만 물어본다)
fn sshd_knows_penalties() -> bool {
    static KNOWS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWS.get_or_init(|| {
        // 새 sshd 는 -V 에 판 번호를, 옛 sshd 는 모르는 옵션이라며 쓰는 법과 판 번호를 낸다
        let out = Command::new(SSHD).arg("-V").stdin(Stdio::null()).output();
        out.map(|o| openssh_at_least(&format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), (9, 8))).unwrap_or(false)
    })
}

/// "OpenSSH_10.3p1, LibreSSL …" 같은 글에서 판 번호가 want 이상인지 (못 읽으면 아니라고 본다)
fn openssh_at_least(text: &str, want: (u32, u32)) -> bool {
    let Some(i) = text.find("OpenSSH_") else { return false };
    let mut nums = text[i + 8..].split(|c: char| !c.is_ascii_digit()).map(|s| s.parse::<u32>());
    match (nums.next(), nums.next()) {
        (Some(Ok(a)), Some(Ok(b))) => (a, b) >= want,
        _ => false,
    }
}

/// 입구 감시: 띄우고, 죽으면 기다렸다가 다시 띄운다 (2초 → 최대 60초)
fn supervise(live: Arc<Mutex<Live>>, generation: u64, cfg: PathBuf, log: PathBuf, port: u16) {
    let mut wait = 2u64;
    loop {
        if lock(&live).generation != generation {
            return;
        }
        trim_log(&log);
        let start_len = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
        let mut cmd = Command::new(SSHD);
        cmd.arg("-D").arg("-e").arg("-f").arg(&cfg).stdin(Stdio::null()).stdout(Stdio::null());
        match std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            Ok(f) => {
                cmd.stderr(f);
            }
            Err(_) => {
                cmd.stderr(Stdio::null());
            }
        }
        let t0 = Instant::now();
        match cmd.spawn() {
            Ok(mut ch) => {
                {
                    let mut l = lock(&live);
                    if l.generation != generation {
                        let _ = ch.kill();
                        let _ = ch.wait();
                        return;
                    }
                    l.child = Some(ch);
                }
                loop {
                    std::thread::sleep(Duration::from_millis(300));
                    let on = {
                        let mut l = lock(&live);
                        if l.generation != generation {
                            return;
                        }
                        let exited = l.child.as_mut().is_none_or(|ch| !matches!(ch.try_wait(), Ok(None)));
                        if exited {
                            l.child = None;
                            break;
                        }
                        l.state == "on"
                    };
                    if !on && port_open(port) {
                        let mut l = lock(&live);
                        if l.generation == generation {
                            l.state = "on";
                            l.since = Some(now());
                            l.error = None;
                        }
                    }
                }
                let tail = log_tail(&log, start_len);
                let mut l = lock(&live);
                if l.generation != generation {
                    return;
                }
                l.state = "retry";
                l.since = None;
                l.error = Some(gate_error(&tail, port));
            }
            Err(e) => {
                let mut l = lock(&live);
                if l.generation != generation {
                    return;
                }
                l.state = "retry";
                l.error = Some(format!("입구를 켜지 못했어요: {e}"));
            }
        }
        if t0.elapsed() > Duration::from_secs(120) {
            wait = 2;
        }
        for _ in 0..wait {
            std::thread::sleep(Duration::from_secs(1));
            if lock(&live).generation != generation {
                return;
            }
        }
        wait = (wait * 2).min(60);
    }
}

/// 기록이 512KB 를 넘으면 끝의 64KB 만 남긴다
fn trim_log(log: &Path) {
    let Ok(m) = std::fs::metadata(log) else { return };
    if m.len() <= 512 * 1024 {
        return;
    }
    let Ok(mut f) = std::fs::File::open(log) else { return };
    let mut tail = Vec::new();
    if f.seek(SeekFrom::End(-(64 * 1024))).is_ok() && f.read_to_end(&mut tail).is_ok() {
        let _ = std::fs::write(log, tail);
    }
}

/// 이번에 띄운 뒤 기록된 마지막 몇 줄
fn log_tail(log: &Path, from: u64) -> String {
    let Ok(mut f) = std::fs::File::open(log) else { return String::new() };
    let mut s = String::new();
    if f.seek(SeekFrom::Start(from)).is_ok() {
        let _ = f.read_to_string(&mut s);
    }
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

fn gate_error(tail: &str, port: u16) -> String {
    let t = tail.to_lowercase();
    if t.contains("address already in use") || t.contains("cannot bind any address") {
        return format!("입구 포트 {port} 를 다른 프로그램이 쓰고 있어요");
    }
    match tail.lines().last() {
        Some(l) => format!("입구가 꺼졌어요: {l}"),
        None => "입구가 꺼졌어요".into(),
    }
}

/// 공인 주소가 아닌지 (사설·통신사 공유 대역·자기 자신). 이런 주소면 포트를 열어도 밖에서 못 들어온다
pub fn not_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || (o[0] == 100 && (64..128).contains(&o[1])) || o[0] == 0
        }
        IpAddr::V6(v) => v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// 그 주소로 나갈 때 쓰는 이 Mac 의 주소 (UDP 를 이어만 보고 보내지는 않는다)
pub(super) fn lan_ip_toward(ip: IpAddr) -> Option<IpAddr> {
    let bind = if ip.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let s = UdpSocket::bind(bind).ok()?;
    s.connect(SocketAddr::new(ip, 9)).ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

/// 관리자: 켜져 있으면 공유기에 포트를 열어 두고 바깥 주소를 살핀다. 10분마다, 깨우면 바로
fn keeper(conf: Arc<Mutex<GateConf>>, nat: Arc<Mutex<Nat>>, wake: Arc<(Mutex<u64>, Condvar)>) {
    let (m, cv) = &*wake;
    loop {
        let seen = *lock(m);
        let c = lock(&conf).clone();
        if c.on && c.upnp {
            nat_round(&c, &nat);
        } else if c.on && c.wan_port.is_some() {
            // 직접 넣기: 공유기에 연 포트가 있었으면 닫고, 이 집의 공인 IP 만 찾아 둔다 (바깥 주소를 적지 않았을 때 바깥 길로)
            let had = {
                let n = lock(&nat);
                (n.state == "ok").then_some(n.ext_port).flatten()
            };
            if let Some(p) = had {
                nat_remove(p);
            }
            lock(&nat).state = "checking".into();
            // 시험: HUDSON_FLEET_PUBLIC_FAKE=<IP> 면 그 IP, HUDSON_FLEET_NAT_FAKE 가 있으면 그 흉내
            let n = match (std::env::var("HUDSON_FLEET_PUBLIC_FAKE").ok().filter(|s| !s.is_empty()), std::env::var("HUDSON_FLEET_NAT_FAKE").ok().filter(|s| !s.is_empty())) {
                (Some(ip), _) => Nat { state: "manual".into(), ext_ip: Some(ip), checked_at: Some(now()), ..Default::default() },
                (None, Some(f)) => public_fake(&f),
                (None, None) => public_ip(),
            };
            *lock(&nat) = n;
        } else {
            let had = {
                let n = lock(&nat);
                (n.state == "ok").then_some(n.ext_port).flatten()
            };
            if let Some(p) = had {
                nat_remove(p);
            }
            *lock(&nat) = Nat { state: "off".into(), ..Default::default() };
        }
        let g = lock(m);
        let _ = cv.wait_timeout_while(g, NAT_EVERY, |v| *v == seen);
    }
}

fn nat_round(c: &GateConf, nat: &Arc<Mutex<Nat>>) {
    let prev = lock(nat).clone();
    lock(nat).state = "checking".into();
    let n = match std::env::var("HUDSON_FLEET_NAT_FAKE").ok().filter(|s| !s.is_empty()) {
        Some(f) => nat_fake(&f, c),
        None => nat_upnp(c, prev.ext_port),
    };
    *lock(nat) = n;
}

/// 바깥 주소로 쓸 수 없는 이름·주소면 그 까닭 (0.0.0.0·127.x·192.168.x·10.x·.local 같은 안쪽 주소, 통신사 공유 대역)
pub fn outside_host_problem(host: &str) -> Option<String> {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if h.is_empty() {
        return None;
    }
    let inside = h == "localhost" || h.ends_with(".local") || h.ends_with(".lan") || h.parse::<IpAddr>().is_ok_and(not_public);
    inside.then(|| {
        format!(
            "{host} 는 안쪽 주소라 밖(카페 등)에서는 닿지 않아요. 바깥 주소에는 집 공유기의 공인 IP(예: 218.239.0.1)나 DDNS 이름(예: myhome.iptime.org)을 적어요. 비워 두면 앱이 이 집의 공인 IP 를 찾아 써요"
        )
    })
}

/// 직접 넣기일 때 이 집의 공인 IP 찾기: 공유기(UPnP)에 묻고(포트는 열지 않음), 답이 없으면 IP 를 되돌려 주는 곳(api.ipify.org·checkip.amazonaws.com)에 묻는다
fn public_ip() -> Nat {
    let base = Nat { state: "manual".into(), checked_at: Some(now()), ..Default::default() };
    if let Ok(gw) = igd_next::search_gateway(search_opts())
        && let Ok(ext) = gw.get_external_ip()
    {
        let lan_ip = lan_ip_toward(gw.addr.ip()).map(|ip| ip.to_string());
        let n = Nat { router: Some(gw.addr.ip().to_string()), ext_ip: Some(ext.to_string()), lan_ip, ..base.clone() };
        return if not_public(ext) { Nat { cgnat: true, error: Some(cgnat_msg(&ext.to_string())), ..n } } else { n };
    }
    for url in ["https://api.ipify.org", "https://checkip.amazonaws.com"] {
        let Ok(o) = Command::new("/usr/bin/curl").args(["-s", "-m", "8", url]).stdin(Stdio::null()).output() else { continue };
        if let Ok(ip) = String::from_utf8_lossy(&o.stdout).trim().parse::<IpAddr>()
            && !not_public(ip)
        {
            return Nat { ext_ip: Some(ip.to_string()), ..base };
        }
    }
    Nat { error: Some("이 집의 공인 IP 를 찾지 못했어요. 바깥 주소에 공유기 외부 IP 나 DDNS 이름을 적어 주세요".into()), ..base }
}

/// 시험용: 직접 넣기의 공인 IP 찾기 흉내 ("ok:<IP>:<포트>" 면 그 IP, "cgnat", 그 밖은 못 찾음)
fn public_fake(f: &str) -> Nat {
    let base = Nat { state: "manual".into(), checked_at: Some(now()), ..Default::default() };
    match f.split(':').collect::<Vec<_>>().as_slice() {
        ["ok", ip, _] => Nat { ext_ip: Some((*ip).into()), ..base },
        ["cgnat"] => Nat { ext_ip: Some("100.64.3.4".into()), cgnat: true, error: Some(cgnat_msg("100.64.3.4")), ..base },
        _ => Nat { error: Some("이 집의 공인 IP 를 찾지 못했어요".into()), ..base },
    }
}

/// 시험용 공유기 흉내: "fail" · "cgnat" · "ok:<바깥 주소>:<포트>"
fn nat_fake(f: &str, c: &GateConf) -> Nat {
    let base = Nat { router: Some("192.168.0.1".into()), lan_ip: Some("192.168.0.10".into()), checked_at: Some(now()), ..Default::default() };
    match f.split(':').collect::<Vec<_>>().as_slice() {
        ["ok", ip, port] => Nat { state: "ok".into(), ext_ip: Some((*ip).into()), ext_port: port.parse().ok().or(Some(c.port)), ..base },
        ["cgnat"] => Nat { state: "fail".into(), ext_ip: Some("100.64.3.4".into()), cgnat: true, error: Some(cgnat_msg("100.64.3.4")), ..base },
        _ => Nat { state: "fail".into(), router: None, error: Some(NO_UPNP.into()), ..base },
    }
}

/// 공유기 찾기: 4초 안에 (답하는 공유기가 없으면 오래 기다리지 않는다)
fn search_opts() -> igd_next::SearchOptions {
    let mut o = igd_next::SearchOptions::default();
    o.timeout = Some(Duration::from_secs(4));
    o.single_search_timeout = Some(Duration::from_secs(2));
    o
}

const NO_UPNP: &str = "공유기가 자동 열기(UPnP)에 답하지 않아요. 공유기 설정에서 UPnP 를 켜거나, 포트포워딩을 직접 넣어 주세요";

fn cgnat_msg(ip: &str) -> String {
    format!("이 회선은 공인 주소가 없어요 (공유기 바깥 주소 {ip}). 포트를 열어도 밖에서 들어올 수 없어 중계가 필요해요")
}

fn nat_upnp(c: &GateConf, prev_port: Option<u16>) -> Nat {
    let opts = search_opts();
    let fail = |e: String| Nat { state: "fail".into(), error: Some(e), checked_at: Some(now()), ..Default::default() };
    let gw = match igd_next::search_gateway(opts) {
        Ok(g) => g,
        Err(_) => return fail(NO_UPNP.into()),
    };
    let Some(lan_ip) = lan_ip_toward(gw.addr.ip()) else { return fail("이 Mac 의 집 안 주소를 찾지 못했어요".into()) };
    let ext = match gw.get_external_ip() {
        Ok(ip) => ip,
        Err(e) => return fail(format!("공유기에서 바깥 주소를 받지 못했어요: {e}")),
    };
    let mut n = Nat { state: "ok".into(), router: Some(gw.addr.ip().to_string()), ext_ip: Some(ext.to_string()), lan_ip: Some(lan_ip.to_string()), checked_at: Some(now()), ..Default::default() };
    if not_public(ext) {
        n.state = "fail".into();
        n.cgnat = true;
        n.error = Some(cgnat_msg(&ext.to_string()));
        return n;
    }
    let mut order: Vec<u16> = prev_port.into_iter().chain(c.wan_port).chain(WAN_PORTS).collect();
    order.dedup();
    let mut seen = Vec::new();
    order.retain(|p| if seen.contains(p) { false } else { seen.push(*p); true });
    let local = SocketAddr::new(lan_ip, c.port);
    let mut last = String::from("공유기에 포트를 열지 못했어요");
    for p in order {
        let mut r = gw.add_port(PortMappingProtocol::TCP, p, local, NAT_LEASE, NAT_DESC);
        if matches!(r, Err(AddPortError::OnlyPermanentLeasesSupported)) {
            r = gw.add_port(PortMappingProtocol::TCP, p, local, 0, NAT_DESC);
        }
        match r {
            Ok(()) => {
                n.ext_port = Some(p);
                return n;
            }
            Err(AddPortError::PortInUse) => last = format!("바깥 {p} 번은 공유기에서 다른 기기가 쓰고 있어요"),
            Err(AddPortError::SamePortValuesRequired) => {
                if gw.add_port(PortMappingProtocol::TCP, c.port, local, NAT_LEASE, NAT_DESC).is_ok() {
                    n.ext_port = Some(c.port);
                    return n;
                }
                last = "공유기가 같은 번호로만 열 수 있다는데 그것도 거절했어요".into();
                break;
            }
            Err(e) => {
                last = format!("공유기가 포트 열기를 거절했어요: {e}");
                break;
            }
        }
    }
    n.state = "fail".into();
    n.error = Some(last);
    n
}

/// 자동 열기를 끄면 공유기에서 연 포트를 닫는다
fn nat_remove(port: u16) {
    if std::env::var("HUDSON_FLEET_NAT_FAKE").is_ok_and(|s| !s.is_empty()) {
        return;
    }
    let opts = search_opts();
    if let Ok(gw) = igd_next::search_gateway(opts) {
        let _ = gw.remove_port(PortMappingProtocol::TCP, port);
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn reads_openssh_version() {
        use super::openssh_at_least as at;
        assert!(at("OpenSSH_10.3p1, LibreSSL 3.3.6", (9, 8)));
        assert!(at("OpenSSH_9.8p1, LibreSSL 3.3.6", (9, 8)));
        assert!(at("OpenSSH_9.9p1", (9, 8)));
        assert!(!at("OpenSSH_9.6p1, LibreSSL 3.3.6", (9, 8)));
        // macOS 14: 옛 sshd 는 -V 를 몰라 쓰는 법과 함께 판 번호를 낸다
        assert!(!at("unknown option -- V\nOpenSSH_9.4p1, LibreSSL 3.3.6\nusage: sshd [-46DdeGiqTtV]", (9, 8)));
        assert!(!at("", (9, 8)));
        assert!(!at("OpenSSH_x", (9, 8)));
        // 이 Mac 의 sshd 로 만든 설정이 sshd -t 를 지난다 (옛 sshd 면 그 줄이 빠진다)
        let has = super::sshd_knows_penalties();
        let out = std::process::Command::new(super::SSHD).arg("-V").output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(has, at(&text, (9, 8)), "{text}");
    }

    #[test]
    fn rejects_inside_addresses_as_outside() {
        for bad in ["0.0.0.0", "127.0.0.1", "192.168.35.225", "10.0.0.5", "172.16.1.1", "100.64.3.4", "my-mac.local", "localhost", "[::1]", "169.254.1.2"] {
            assert!(outside_host_problem(bad).is_some(), "{bad}");
        }
        for ok in ["", "218.239.226.112", "myhome.iptime.org", "203.0.113.7", "example.com"] {
            assert!(outside_host_problem(ok).is_none(), "{ok}");
        }
        assert!(outside_host_problem("0.0.0.0").unwrap().contains("공인 IP"));
    }

    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hf-gate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_addresses_that_cannot_be_reached_from_outside() {
        for ip in ["10.0.0.1", "172.16.5.4", "192.168.0.1", "100.64.0.1", "100.127.255.1", "127.0.0.1", "169.254.1.1", "fd00::1", "fe80::1"] {
            assert!(not_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["203.0.113.7", "1.1.1.1", "100.128.0.1", "172.32.0.1", "2001:db8::1"] {
            assert!(!not_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn keys_only_open_the_app_port_and_can_be_removed() {
        let d = tmp("keys");
        let g = Gate::new(&d, 8770);
        g.add_key("ssh-ed25519 AAAAone", "g1").unwrap();
        g.add_key("ssh-ed25519 AAAAtwo", "g2").unwrap();
        let t = std::fs::read_to_string(g.keys_path()).unwrap();
        assert_eq!(t.lines().count(), 2);
        assert!(t.lines().all(|l| l.starts_with("restrict,port-forwarding,permitopen=\"127.0.0.1:8770\",command=\"/usr/bin/false\" ssh-ed25519 ")));
        g.remove_key("g1").unwrap();
        let t = std::fs::read_to_string(g.keys_path()).unwrap();
        assert!(!t.contains("AAAAone") && t.contains("AAAAtwo hf-gate:g2"));
        // 앱 포트가 바뀌면 허용 포트도 따라간다
        let g2 = Gate::new(&d, 9999);
        g2.refresh_keys().unwrap();
        assert!(std::fs::read_to_string(g2.keys_path()).unwrap().contains("permitopen=\"127.0.0.1:9999\""));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn config_allows_only_key_logins_and_the_app_tunnel() {
        let d = tmp("cfg");
        let g = Gate::new(&d, 8770);
        let c = g.config(&GateConf { port: 18722, ..GateConf::default() });
        for want in ["Port 18722", "AuthenticationMethods publickey", "PasswordAuthentication no", "KbdInteractiveAuthentication no", "AllowTcpForwarding local", "PermitTTY no", "GatewayPorts no", "PermitOpen 127.0.0.1:8770", "ForceCommand /usr/bin/false", "PermitTunnel no"] {
            assert!(c.contains(want), "{want}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn routes_prefer_the_ddns_name_and_skip_shared_addresses() {
        let d = tmp("routes");
        let g = Gate::new(&d, 8770);
        g.save(&GateConf { upnp: true, ..GateConf::default() }).unwrap();
        *lock(&g.nat) = Nat { state: "ok".into(), ext_ip: Some("203.0.113.7".into()), ext_port: Some(443), ..Default::default() };
        assert_eq!(g.routes()["wan"], "203.0.113.7:443");
        g.save(&GateConf { wan_host: Some("myhome.iptime.org".into()), ..GateConf::default() }).unwrap();
        assert_eq!(g.routes()["wan"], "myhome.iptime.org:443");
        g.save(&GateConf::default()).unwrap();
        *lock(&g.nat) = Nat { state: "fail".into(), ext_ip: Some("100.64.3.4".into()), cgnat: true, ..Default::default() };
        assert!(g.routes()["wan"].is_null());
        assert!(g.save_wan(false, "my home/../x", None).is_err());
        // 직접 넣기(바깥 포트를 적음): 바깥 주소를 비워 두면 찾아 둔 공인 IP, 예전에 받아 둔 0.0.0.0 은 쓰지 않음
        g.save(&GateConf { wan_port: Some(443), wan_host: Some("0.0.0.0".into()), ..GateConf::default() }).unwrap();
        *lock(&g.nat) = Nat { state: "manual".into(), ext_ip: Some("218.239.226.112".into()), ..Default::default() };
        assert_eq!(g.routes()["wan"], "218.239.226.112:443");
        assert!(g.save_wan(false, "0.0.0.0", Some(443)).is_err(), "안쪽 주소는 받지 않는다");
        // 밖에서도를 고르지 않았으면(바깥 포트 없음) 공인 IP 를 알아도 바깥 길을 내지 않는다
        g.save(&GateConf::default()).unwrap();
        assert!(g.routes()["wan"].is_null());
        let _ = std::fs::remove_dir_all(&d);
    }
}
