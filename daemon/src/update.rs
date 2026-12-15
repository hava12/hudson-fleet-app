//! 앱 업데이트 (설정 → 업데이트).
//!
//! GitHub 의 최신 릴리스(`api.github.com/repos/<저장소>/releases/latest`)를 6시간마다(실패하면 5분 뒤, 그리고 [다시 확인] 때) 보고,
//! 지금보다 새 버전이면 [업데이트] 로:
//! 1. zip(`hudson-fleet-<버전>-mac-arm64.zip`)과 `SHA256SUMS` 를 받는다 (curl)
//! 2. zip 의 SHA-256 이 SHA256SUMS 의 값과 같은지, 풀어 낸 앱의 서명이 온전한지(`codesign --verify --deep --strict`),
//!    번들 ID 가 지금 앱과 같고 버전이 그 릴리스인지 본다. 하나라도 어긋나면 설치하지 않는다
//! 3. 새 앱을 지금 앱 옆(`.hudson-fleet.app.new`)에 놓고, 따로 도는 도우미가 앱을 정상 종료(`quit`)로 끈 뒤 바꿔 끼우고 다시 켠다.
//!    앱 터미널은 터미널 지기가 들고 있어 끊기지 않는다. 앱이 꺼지지 않으면 바꾸지 않고 `update/state.json` 에 까닭을 남긴다
//!
//! 맥 네이티브 앱(mac/, 번들 ID app.hudson-fleet.native)이 띄운 서버면 바꿀 앱은 네이티브 앱이다:
//! 같은 릴리스의 `hudson-fleet-native-<버전>-mac-arm64.zip` 을 받아 같은 확인을 거쳐 바꿔 끼운다.
//! 네이티브 앱은 업데이트 상태가 restarting 이 되면 스스로 꺼지고(그때 자기 서버도 끈다), 도우미가 바꿔 끼운 뒤 다시 켠다
//!
//! 시험용 환경 변수: `HUDSON_FLEET_UPDATE_API`(릴리스 주소) · `HUDSON_FLEET_UPDATE_CURRENT`(지금 버전) ·
//! `HUDSON_FLEET_UPDATE_TARGET`(바꿀 앱 묶음) · `HUDSON_FLEET_UPDATE_NO_RESTART`(끄고 다시 켜지 않고 바로 바꿔 끼움)
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REPO: &str = "hava12/hudson-fleet-app";
/// 저절로 확인하는 간격 (초, 벽시계: 잠든 시간도 친다)
const EVERY: u64 = 6 * 3600;
/// 확인이 실패하면 이만큼 뒤에 다시 (초). 망이 붙기 전에 켜졌다고 6시간을 기다리지 않게
const RETRY: u64 = 5 * 60;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// "v0.5.1" · "0.5.1" → (0, 5, 1)
fn ver(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.trim().trim_start_matches('v').split(['.', '-', '+']).map(|p| p.parse::<u64>().ok());
    Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)))
}

#[derive(Clone, Default)]
struct Release {
    version: String,
    notes: String,
    published: String,
    page: String,
    zip: Option<(String, String)>,
    /// 맥 네이티브 앱 zip (이름, 주소)
    native_zip: Option<(String, String)>,
    sums: Option<String>,
}

struct State {
    /// 다음에 저절로 확인할 때 (unix 초, 0 이면 바로)
    next_at: u64,
    /// 저절로 하는 확인이 도는 중 (화면이 물을 때마다 curl 을 겹쳐 띄우지 않게)
    checking: bool,
    /// 마지막으로 확인한 때 (unix 초)
    checked_at: Option<u64>,
    latest: Option<Release>,
    check_error: Option<String>,
    /// idle · downloading · verifying · installing · restarting · done · error
    phase: &'static str,
    error: Option<String>,
}

/// 다시 켜는 중(restarting)이 된 뒤 이만큼 지나고 업데이트 도우미도 끝났는데 이 서버가 살아 있으면 업데이트가 안 된 것으로 본다
const RESTART_GIVE_UP: Duration = Duration::from_secs(45);

/// 다시 켜기를 못 했다 (업데이트 도우미가 앱을 끄지 못해 그만둠): 도우미가 남긴 까닭(state.json)을 읽어 오류로 바꾼다.
/// restarting 에 머물면 화면이 "다시 켜는 중" 에서 풀리지 않고 [업데이트] 도 "이미 업데이트하는 중" 으로 막힌다
fn restart_gave_up(state: &Mutex<State>, file: &Path) {
    let mut s = lock(state);
    if s.phase != "restarting" {
        return;
    }
    let why = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["error"].as_str().map(String::from));
    // 읽은 까닭은 지금 보이므로 지운다 (남겨 두면 다음에 켤 때 지난 오류가 다시 보인다)
    let _ = std::fs::remove_file(file);
    s.phase = "error";
    s.error = Some(why.unwrap_or_else(|| "앱이 꺼지지 않아 업데이트하지 못했어요. 앱을 끄고 다시 켠 뒤 다시 해 주세요".into()));
}

/// 앱을 정상 종료로 끄는 것 (Mac 앱이 넣어 준다: app.exit)
pub type QuitHook = Arc<dyn Fn() + Send + Sync>;

pub struct Updater {
    data: PathBuf,
    state: Arc<Mutex<State>>,
    quit: Mutex<Option<QuitHook>>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 지금 앱 버전
fn current() -> String {
    env("HUDSON_FLEET_UPDATE_CURRENT").unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// 바꿔 끼울 앱 묶음 (지금 돌고 있는 .app). 앱이 아니라 `hudson-fleet serve` 로 돌면 None
/// 맥 네이티브 앱(mac/)의 번들 ID
const NATIVE_ID: &str = "app.hudson-fleet.native";
/// 그 앱의 묶음 이름 (릴리스 zip 안)
const NATIVE_APP: &str = "hudson-fleet.app";

/// 바꿀 앱이 맥 네이티브 앱인지 (번들 ID 로, 한 번 보고 기억)
fn is_native_app(target: &Path) -> bool {
    static SEEN: std::sync::OnceLock<Mutex<Option<(PathBuf, bool)>>> = std::sync::OnceLock::new();
    let m = SEEN.get_or_init(|| Mutex::new(None));
    let mut g = lock(m);
    if let Some((p, v)) = g.as_ref()
        && p == target
    {
        return *v;
    }
    // 시험용 묶음(app.hudson-fleet.native.test 등)도 네이티브 앱으로 친다
    let v = plist(target, "CFBundleIdentifier").is_some_and(|id| id == NATIVE_ID || id.starts_with(&format!("{NATIVE_ID}.")));
    *g = Some((target.to_path_buf(), v));
    v
}

fn target_bundle() -> Option<PathBuf> {
    if let Some(t) = env("HUDSON_FLEET_UPDATE_TARGET") {
        return Some(PathBuf::from(t));
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let running = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)?;
    if translocated(&running) { original_of(&running) } else { Some(running) }
}

/// macOS 가 받은 앱을 Finder 로 옮기지 않고 열면 숨은 읽기 전용 자리(App Translocation)에서 돌린다.
/// 그 자리에는 새 앱을 놓을 수 없어 원래 앱을 찾아 바꾼다
fn translocated(app: &Path) -> bool {
    app.to_string_lossy().contains("/AppTranslocation/")
}

/// 격리 실행 중인 앱의 원래 자리: 응용 프로그램 폴더 → ~/Applications → Spotlight 로 같은 번들 ID 의 앱
fn original_of(running: &Path) -> Option<PathBuf> {
    let id = plist(running, "CFBundleIdentifier")?;
    let name = running.file_name()?.to_owned();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut cands = vec![PathBuf::from("/Applications").join(&name), home.join("Applications").join(&name)];
    if let Ok(o) = Command::new("/usr/bin/mdfind").arg(format!("kMDItemCFBundleIdentifier == '{id}'")).stdin(Stdio::null()).output() {
        cands.extend(String::from_utf8_lossy(&o.stdout).lines().map(PathBuf::from));
    }
    cands.into_iter().find(|c| c.is_dir() && !translocated(c) && plist(c, "CFBundleIdentifier").as_deref() == Some(id.as_str()))
}

/// 그 폴더에 이 사용자가 쓸 수 있는지 (해 본다)
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".hf-write-{}", std::process::id()));
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// 관리자 암호를 물어 새 앱으로 바꿔 끼운다 (응용 프로그램 폴더에 쓸 수 없는 사용자). 앱이 도는 중에 바꿔도 도는 앱은 그대로이고, 다시 켜면 새 앱
fn swap_as_admin(new_app: &Path, target: &Path) -> Result<(), String> {
    let parent = target.parent().ok_or("앱 폴더를 찾지 못했어요")?;
    let (stage, old) = (parent.join(".hudson-fleet.app.new"), parent.join(".hudson-fleet.app.old"));
    let script = [
        "on run argv",
        "set {src, stg, dst, old} to argv",
        "do shell script \"/bin/rm -rf \" & quoted form of stg & \" \" & quoted form of old & \" && /usr/bin/ditto \" & quoted form of src & \" \" & quoted form of stg & \" && /bin/mv \" & quoted form of dst & \" \" & quoted form of old & \" && /bin/mv \" & quoted form of stg & \" \" & quoted form of dst & \" && /bin/rm -rf \" & quoted form of old with prompt \"hudson-fleet 을 새 버전으로 바꾸려면 관리자 암호가 필요해요.\" with administrator privileges",
        "end run",
    ];
    let mut c = Command::new("/usr/bin/osascript");
    for l in script {
        c.arg("-e").arg(l);
    }
    c.arg(new_app).arg(&stage).arg(target).arg(&old);
    match run(&mut c) {
        Ok(_) => Ok(()),
        Err(e) if e.contains("-128") => Err("관리자 암호를 넣지 않아 업데이트하지 않았어요".into()),
        Err(e) => Err(format!("관리자 권한으로도 바꿔 끼우지 못했어요: {e}")),
    }
}

/// Info.plist 의 값
fn plist(app: &Path, key: &str) -> Option<String> {
    let o = Command::new("/usr/bin/defaults").arg("read").arg(app.join("Contents/Info.plist")).arg(key).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// 실행해서 성공했는지와 오류 말
/// 앱의 지정 요구 사항 (codesign -d -r-): 고정 서명이면 `identifier "…" and certificate leaf = H"…"`
fn designated(app: &std::path::Path) -> Option<String> {
    let o = Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(app).stdin(Stdio::null()).output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    text.lines().find_map(|l| l.trim().strip_prefix("designated => ").map(|r| r.trim().to_string()))
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let o = cmd.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

fn curl_json(url: &str) -> Result<Value, String> {
    let out = run(Command::new("/usr/bin/curl").args(["-fsSL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", url]))
        .map_err(|e| format!("GitHub 에서 새 버전을 확인하지 못했어요 ({})", if e.is_empty() { "네트워크" } else { e.as_str() }))?;
    serde_json::from_str(&out).map_err(|_| "GitHub 의 답을 읽지 못했어요".to_string())
}

fn download(url: &str, to: &Path) -> Result<(), String> {
    run(Command::new("/usr/bin/curl").args(["-fsSL", "--max-time", "900", "-o"]).arg(to).arg(url)).map(|_| ()).map_err(|e| format!("받지 못했어요: {e}"))
}

impl Updater {
    pub fn new(data: &Path) -> Arc<Self> {
        let u = Arc::new(Self {
            data: data.to_path_buf(),
            state: Arc::new(Mutex::new(State { next_at: 0, checking: false, checked_at: None, latest: None, check_error: None, phase: "idle", error: None })),
            quit: Mutex::new(None),
        });
        // 지난 업데이트가 남긴 까닭 (도우미가 앱을 끄지 못했을 때 등)
        if let Ok(t) = std::fs::read_to_string(u.dir().join("state.json")) {
            if let Ok(v) = serde_json::from_str::<Value>(&t)
                && let Some(e) = v["error"].as_str()
            {
                let mut s = lock(&u.state);
                s.phase = "error";
                s.error = Some(e.to_string());
            }
            let _ = std::fs::remove_file(u.dir().join("state.json"));
        }
        // 켜지고 조금 뒤, 그리고 6시간마다 저절로 확인 (실패했으면 5분 뒤 다시). 1분마다 때가 됐는지 본다 (시험 서버는 끄기)
        if env("HUDSON_FLEET_UPDATE_NO_AUTO").is_none() {
            let me = u.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(20));
                loop {
                    if me.claim(now_secs()) {
                        let _ = me.check();
                    }
                    std::thread::sleep(Duration::from_secs(60));
                }
            });
        }
        u
    }

    fn dir(&self) -> PathBuf {
        self.data.join("update")
    }

    /// Mac 앱이 넣어 주는 정상 종료 (없으면 도우미가 osascript 로 끈다)
    pub fn set_quit(&self, f: QuitHook) {
        *lock(&self.quit) = Some(f);
    }

    /// GitHub 의 최신 릴리스를 읽는다
    pub fn check(&self) -> Result<(), String> {
        let api = env("HUDSON_FLEET_UPDATE_API").unwrap_or_else(|| format!("https://api.github.com/repos/{REPO}/releases/latest"));
        let r = curl_json(&api).and_then(|v| {
            let tag = v["tag_name"].as_str().ok_or("릴리스 버전을 찾지 못했어요")?.to_string();
            let version = tag.trim_start_matches('v').to_string();
            ver(&version).ok_or("릴리스 버전 모양이 이상해요")?;
            let assets = v["assets"].as_array().cloned().unwrap_or_default();
            let url_of = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
            let zip_name = format!("hudson-fleet-{version}-mac-arm64.zip");
            let native_name = format!("hudson-fleet-native-{version}-mac-arm64.zip");
            Ok(Release {
                zip: url_of(&zip_name).map(|u| (zip_name, u)),
                native_zip: url_of(&native_name).map(|u| (native_name, u)),
                sums: url_of("SHA256SUMS"),
                notes: v["body"].as_str().unwrap_or("").to_string(),
                published: v["published_at"].as_str().unwrap_or("").to_string(),
                page: v["html_url"].as_str().unwrap_or("").to_string(),
                version,
            })
        });
        self.record(r, now_secs())
    }

    /// 저절로 확인할 때가 됐으면 확인하는 중으로 적고 true. 확인하는 중이거나 아직 때가 아니면 false
    fn claim(&self, now: u64) -> bool {
        let mut s = lock(&self.state);
        if s.checking || now < s.next_at {
            return false;
        }
        s.checking = true;
        true
    }

    /// 확인 결과를 적고 다음에 저절로 확인할 때를 정한다 (된 뒤 6시간, 실패하면 5분)
    fn record(&self, r: Result<Release, String>, now: u64) -> Result<(), String> {
        let mut s = lock(&self.state);
        s.checking = false;
        s.checked_at = Some(now);
        s.next_at = now + if r.is_ok() { EVERY } else { RETRY };
        match r {
            Ok(rel) => {
                s.latest = Some(rel);
                s.check_error = None;
                Ok(())
            }
            Err(e) => {
                s.check_error = Some(e.clone());
                Err(e)
            }
        }
    }

    /// 화면용 상태. 확인할 때가 됐으면 뒤에서 다시 확인한다 (이미 확인하는 중이면 겹쳐 띄우지 않음)
    pub fn view(self: &Arc<Self>) -> Value {
        if env("HUDSON_FLEET_UPDATE_NO_AUTO").is_none() && self.claim(now_secs()) {
            let me = self.clone();
            std::thread::spawn(move || {
                let _ = me.check();
            });
        }
        let s = lock(&self.state);
        let cur = current();
        let newer = s.latest.as_ref().is_some_and(|r| ver(&r.version) > ver(&cur));
        let target = target_bundle();
        let lost = env("HUDSON_FLEET_UPDATE_TARGET").is_none()
            && std::env::current_exe().ok().and_then(|e| e.canonicalize().ok()).is_some_and(|e| translocated(&e))
            && target.is_none();
        let native_app = target.as_ref().is_some_and(|t| is_native_app(t));
        let blocked = if native_app && s.latest.as_ref().is_some_and(|r| r.native_zip.is_none() || r.sums.is_none()) {
            Some("이 릴리스에는 맥 네이티브 앱 파일이 없어 이 화면에서 업데이트할 수 없어요")
        } else if lost {
            Some("받은 자리에서 그대로 연 앱이라 바꿀 곳을 찾지 못했어요. Finder 에서 hudson-fleet 을 응용 프로그램 폴더로 옮긴 뒤 다시 켜 주세요")
        } else if target.is_none() {
            Some("앱으로 실행할 때만 이 화면에서 업데이트할 수 있어요")
        } else if !native_app && s.latest.as_ref().is_some_and(|r| r.zip.is_none() || r.sums.is_none()) {
            Some("이 릴리스에는 확인 값(SHA256SUMS)이 없어 이 화면에서 업데이트할 수 없어요. 릴리스 페이지에서 받아 주세요")
        } else {
            None
        };
        json!({
            "current": cur,
            "latest": s.latest.as_ref().map(|r| r.version.clone()),
            "newer": newer,
            "notes": s.latest.as_ref().map(|r| r.notes.clone()),
            "published": s.latest.as_ref().map(|r| r.published.clone()),
            "page": s.latest.as_ref().map(|r| r.page.clone()),
            "checked_at": s.checked_at,
            "check_error": s.check_error,
            "phase": s.phase,
            "error": s.error,
            "blocked": blocked,
        })
    }

    fn set(&self, phase: &'static str, error: Option<String>) {
        let mut s = lock(&self.state);
        s.phase = phase;
        s.error = error;
    }

    /// [업데이트]: 뒤에서 받고 확인하고 바꿔 끼운다
    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        {
            let s = lock(&self.state);
            if matches!(s.phase, "downloading" | "verifying" | "installing" | "restarting") {
                return Err("이미 업데이트하는 중이에요".into());
            }
            let rel = s.latest.as_ref().ok_or("먼저 새 버전을 확인해 주세요")?;
            if ver(&rel.version) <= ver(&current()) {
                return Err("이미 최신 버전이에요".into());
            }
        }
        if target_bundle().is_none() {
            return Err("앱으로 실행할 때만 이 화면에서 업데이트할 수 있어요".into());
        }
        self.set("downloading", None);
        let me = self.clone();
        std::thread::spawn(move || {
            if let Err(e) = me.install() {
                me.set("error", Some(e));
            }
        });
        Ok(())
    }

    fn install(&self) -> Result<(), String> {
        let rel = lock(&self.state).latest.clone().ok_or("새 버전 정보가 없어요")?;
        let target = target_bundle().ok_or("바꿀 앱을 찾지 못했어요")?;
        let native_app = is_native_app(&target);
        let (zip_name, zip_url) = if native_app { rel.native_zip.clone().ok_or("이 릴리스에 맥 네이티브 앱 zip 이 없어요")? } else { rel.zip.clone().ok_or("이 릴리스에 앱 zip 이 없어요")? };
        let sums_url = rel.sums.clone().ok_or("이 릴리스에 확인 값(SHA256SUMS)이 없어요")?;
        let app_name = if native_app { NATIVE_APP } else { "hudson-fleet.app" };
        let work = self.dir().join(&rel.version);
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        // 1. 받기
        let zip = work.join(&zip_name);
        let sums = work.join("SHA256SUMS");
        download(&zip_url, &zip)?;
        download(&sums_url, &sums)?;
        // 2. 확인: 값 → 풀기 → 서명 → 번들 ID·버전
        self.set("verifying", None);
        let want = std::fs::read_to_string(&sums)
            .map_err(|e| e.to_string())?
            .lines()
            .find_map(|l| {
                let mut it = l.split_whitespace();
                let (h, name) = (it.next()?, it.next()?);
                (name.trim_start_matches('*') == zip_name).then(|| h.to_ascii_lowercase())
            })
            .ok_or("확인 값(SHA256SUMS)에 이 zip 이 없어요")?;
        let got = run(Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&zip))?.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if got.is_empty() || got != want {
            return Err("받은 zip 의 확인 값이 맞지 않아 설치하지 않았어요 (받다가 깨졌거나 바뀐 파일일 수 있어요)".into());
        }
        let x = work.join("x");
        run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&x)).map_err(|e| format!("zip 을 풀지 못했어요: {e}"))?;
        let new_app = x.join(app_name);
        if !new_app.is_dir() {
            return Err(format!("zip 안에 {app_name} 이 없어요"));
        }
        run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new_app)).map_err(|e| format!("새 앱의 서명이 온전하지 않아 설치하지 않았어요: {e}"))?;
        // 지금 앱이 고정 서명(인증서)이면 새 앱도 같은 인증서로 서명돼 있어야 깐다 — 릴리스 파일이 바꿔치기돼도 깔지 않게.
        // 임시 서명 앱(0.5.24 까지)은 확인할 인증서가 없어 처음 한 번은 넘어간다
        if let Some(req) = designated(&target).filter(|r| r.contains("certificate leaf")) {
            run(Command::new("/usr/bin/codesign").args(["--verify", "-R"]).arg(format!("={req}")).arg(&new_app))
                .map_err(|_| "새 앱의 서명이 지금 앱과 달라 설치하지 않았어요 (릴리스 파일이 바뀌었을 수 있어요)".to_string())?;
        }
        let (want_id, got_id) = (plist(&target, "CFBundleIdentifier"), plist(&new_app, "CFBundleIdentifier"));
        if want_id.is_none() || want_id != got_id {
            return Err("새 앱이 이 앱과 다른 앱이라 설치하지 않았어요".into());
        }
        if plist(&new_app, "CFBundleShortVersionString").as_deref() != Some(rel.version.as_str()) {
            return Err("새 앱의 버전이 릴리스와 달라 설치하지 않았어요".into());
        }
        // 3. 지금 앱 옆에 놓기 (같은 폴더라 바꿔 끼우기가 한 번에 됨). 쓸 수 없는 폴더면 관리자 암호를 물어 지금 바꿔 끼운다
        self.set("installing", None);
        let parent = target.parent().ok_or("앱 폴더를 찾지 못했어요")?;
        let stage = parent.join(format!(".{}.new", target.file_name().and_then(|n| n.to_str()).unwrap_or("hudson-fleet.app")));
        let swapped = if writable(parent) {
            let _ = std::fs::remove_dir_all(&stage);
            run(Command::new("/usr/bin/ditto").arg(&new_app).arg(&stage)).map_err(|e| format!("{} 에 새 앱을 놓지 못했어요: {e}", parent.display()))?;
            false
        } else {
            swap_as_admin(&new_app, &target)?;
            true
        };
        let _ = std::fs::remove_dir_all(&x);
        if env("HUDSON_FLEET_UPDATE_NO_RESTART").is_some() && swapped {
            self.set("done", None);
            return Ok(());
        }
        if env("HUDSON_FLEET_UPDATE_NO_RESTART").is_some() {
            // 시험: 끄고 다시 켜지 않고 바로 바꿔 끼운다
            let old = parent.join(format!(".{}.old", target.file_name().and_then(|n| n.to_str()).unwrap_or("hudson-fleet.app")));
            let _ = std::fs::remove_dir_all(&old);
            std::fs::rename(&target, &old).map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::rename(&stage, &target) {
                let _ = std::fs::rename(&old, &target);
                return Err(e.to_string());
            }
            let _ = std::fs::remove_dir_all(&old);
            self.set("done", None);
            return Ok(());
        }
        // 4. 따로 도는 도우미: 이 앱이 정상 종료로 꺼지면(중계 연결·터널을 닫고) 바꿔 끼운 뒤 다시 켠다.
        //    앱이 넣어 준 종료가 있으면 이 프로세스만 끈다 (같은 번들 ID 의 다른 앱을 끄지 않게). 없으면 osascript 로
        self.set("restarting", None);
        let quit = lock(&self.quit).clone();
        // 네이티브 앱은 restarting 을 보고 스스로 꺼진다 (osascript 로 끄면 자동 제어 권한을 물을 수 있어서)
        let id = if quit.is_some() || native_app { String::new() } else { plist(&target, "CFBundleIdentifier").unwrap_or_default() };
        let script = r#"pid="$1"; app="$2"; stage="$3"; id="$4"; state="$5"
sleep 1
[ -n "$id" ] && osascript -e "tell application id \"$id\" to quit" >/dev/null 2>&1
i=0
while kill -0 "$pid" 2>/dev/null && [ $i -lt 60 ]; do sleep 0.5; i=$((i+1)); done
if kill -0 "$pid" 2>/dev/null; then
  rm -rf "$stage"
  printf '{"error":"앱이 꺼지지 않아 업데이트하지 못했어요. 앱을 끄고 다시 켠 뒤 다시 해 주세요"}' > "$state"
  exit 1
fi
# 이미 바꿔 끼웠으면(관리자 암호로) 다시 켜기만
if [ -n "$stage" ]; then
  old="$(dirname "$app")/.$(basename "$app").old"
  rm -rf "$old"
  if mv "$app" "$old" && mv "$stage" "$app"; then rm -rf "$old"; else
    [ -d "$app" ] || mv "$old" "$app"
    printf '{"error":"새 앱으로 바꿔 끼우지 못해 예전 앱으로 다시 켰어요"}' > "$state"
  fi
fi
open "$app"
"#;
        let mut c = Command::new("/bin/sh");
        c.arg("-c")
            .arg(script)
            .arg("hf-update")
            .arg(std::process::id().to_string())
            .arg(&target)
            .arg(if swapped { PathBuf::new() } else { stage.clone() })
            .arg(&id)
            .arg(self.dir().join("state.json"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::unix::process::CommandExt;
            // 앱이 꺼져도 도우미는 남게 (새 프로세스 묶음)
            c.process_group(0);
        }
        let mut helper = c.spawn().map_err(|e| format!("업데이트 도우미를 띄우지 못했어요: {e}"))?;
        // 도우미가 끝났는데(앱이 31초 안에 꺼지지 않으면 그만두고 까닭을 적는다) 이 서버가 아직 살아 있으면 업데이트는 안 된 것:
        // restarting 에 머물지 않고 까닭을 오류로 보인다 (다시 해 볼 수 있게). 막 꺼지는 중일 수 있어 restarting 부터 45초는 기다린다
        let (state, file, t0) = (self.state.clone(), self.dir().join("state.json"), Instant::now());
        std::thread::spawn(move || {
            let _ = helper.wait();
            if let Some(left) = RESTART_GIVE_UP.checked_sub(t0.elapsed()) {
                std::thread::sleep(left);
            }
            restart_gave_up(&state, &file);
        });
        if let Some(q) = quit {
            std::thread::sleep(Duration::from_millis(400));
            q();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_writable_and_translocated() {
        assert!(translocated(Path::new("/private/var/folders/x/T/AppTranslocation/ABC/d/hudson-fleet.app")));
        assert!(!translocated(Path::new("/Applications/hudson-fleet.app")));
        let d = std::env::temp_dir().join(format!("hfupd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(writable(&d));
        assert!(!writable(Path::new("/System")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_the_original_of_a_translocated_app() {
        let d = std::env::temp_dir().join(format!("hfupd-tl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let id = format!("dev.hf.test{}", std::process::id());
        let mk = |app: &Path| {
            std::fs::create_dir_all(app.join("Contents")).unwrap();
            std::fs::write(app.join("Contents/Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string></dict></plist>")).unwrap();
        };
        let running = d.join("AppTranslocation/ABC/d/hudson-fleet.app");
        let original = d.join("home/Applications/hudson-fleet.app");
        mk(&running);
        mk(&original);
        // SAFETY: 이 시험만 HOME 을 바꾼다
        let old = std::env::var_os("HOME");
        unsafe { std::env::set_var("HOME", d.join("home")) };
        let found = original_of(&running);
        if let Some(h) = old {
            unsafe { std::env::set_var("HOME", h) };
        }
        assert_eq!(found.as_deref(), Some(original.as_path()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 저절로 확인하는 스레드 없이 (시험이 GitHub 에 묻지 않게)
    fn bare(data: &Path) -> Updater {
        Updater {
            data: data.to_path_buf(),
            state: Arc::new(Mutex::new(State { next_at: 0, checking: false, checked_at: None, latest: None, check_error: None, phase: "idle", error: None })),
            quit: Mutex::new(None),
        }
    }

    #[test]
    fn retries_a_failed_check_soon_and_never_overlaps() {
        let u = bare(Path::new("/nonexistent"));
        let t = 1_000_000;
        assert!(u.claim(t), "처음은 바로");
        assert!(!u.claim(t + 1), "확인하는 중이면 겹쳐 띄우지 않음");
        // 실패: 6시간이 아니라 5분 뒤 다시
        assert!(u.record(Err("망 없음".into()), t + 20).is_err());
        assert_eq!(lock(&u.state).check_error.as_deref(), Some("망 없음"));
        assert!(!u.claim(t + 20 + 60));
        assert!(u.claim(t + 20 + RETRY));
        assert!(!u.claim(t + 20 + RETRY), "다시 확인하는 중");
        // 성공: 6시간 뒤
        let t2 = t + 20 + RETRY + 5;
        assert!(u.record(Ok(Release { version: "9.9.9".into(), ..Default::default() }), t2).is_ok());
        assert!(lock(&u.state).check_error.is_none());
        assert!(!u.claim(t2 + RETRY));
        assert!(u.claim(t2 + EVERY));
    }

    #[test]
    fn leaves_restarting_when_the_swap_helper_gave_up() {
        let d = std::env::temp_dir().join(format!("hfupd-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("update")).unwrap();
        let u = bare(&d);
        let file = u.dir().join("state.json");
        // 도우미가 남긴 까닭을 보이고 다시 [업데이트] 할 수 있는 상태로 (다음에 켤 때 지난 오류가 다시 보이지 않게 파일은 지움)
        u.set("restarting", None);
        std::fs::write(&file, r#"{"error":"앱이 꺼지지 않아 업데이트하지 못했어요"}"#).unwrap();
        restart_gave_up(&u.state, &file);
        {
            let s = lock(&u.state);
            assert_eq!((s.phase, s.error.as_deref()), ("error", Some("앱이 꺼지지 않아 업데이트하지 못했어요")));
        }
        assert!(!file.exists());
        // 까닭을 못 남겼어도 오류로
        u.set("restarting", None);
        restart_gave_up(&u.state, &file);
        assert_eq!(lock(&u.state).phase, "error");
        assert!(lock(&u.state).error.as_deref().is_some_and(|e| e.contains("꺼지지 않아")));
        // 이미 다른 상태면 그대로
        u.set("idle", None);
        std::fs::write(&file, r#"{"error":"x"}"#).unwrap();
        restart_gave_up(&u.state, &file);
        assert_eq!(lock(&u.state).phase, "idle");
        assert!(file.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn compares_versions() {
        assert!(ver("v0.5.1") > ver("0.5.0"));
        assert!(ver("0.10.0") > ver("0.9.9"));
        assert_eq!(ver("1.2"), Some((1, 2, 0)));
        assert_eq!(ver("v1.2.3-beta"), Some((1, 2, 3)));
        assert!(ver("abc").is_none());
    }
}
