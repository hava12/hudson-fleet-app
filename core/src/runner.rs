//! 실행기: Job 하나를 `claude -p` 로 돌리고, 확인 명령으로 판정해 기록한다.
//!
//! - 지시문은 표준 입력으로 넘긴다 (명령 줄 길이·따옴표 문제가 없도록).
//! - 출력은 `--output-format stream-json` 으로 받아 한 줄씩 `<data>/logs/<실행 번호>.jsonl` 에 남긴다.
//!   첫 줄에서 세션 id 를, 마지막 줄에서 답·오류 여부·비용을 꺼낸다.
//! - Job 의 `tools` 만 묻지 않고 허용한다. 사람이 없으니 그 밖의 도구는 막힌다.
//! - 시간 제한을 넘기거나 사람이 멈추면 claude 를 끈다. 실패하면 `retry` 만큼 다시 한다.
//! - claude 는 자기만의 프로세스 그룹에서 돈다. 끌 때는 그룹 전체(claude 가 띄운 명령까지)에
//!   먼저 끝내 달라고(SIGTERM) 하고, 5초 안에 안 끝나면 강제로(SIGKILL) 끈다.
//!   claude 가 끝난 뒤 그룹에 남은 것(에이전트가 뒤에 띄워 둔 명령)도 정리한다.

use crate::{
    artifact,
    db::{Artifact, Db, Finish},
    job::Job,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{Notify, broadcast},
};

/// 이 서버를 띄운 Claude Code 세션의 표시. Job 세션에 물려주면 Job 세션이 그 세션의 일부로 여겨지므로 뺀다.
/// (서버를 Claude Code 터미널에서 켰거나, Claude Code 세션이 설치 스크립트로 앱을 다시 켰을 때 있다. launchd·Finder 로 켜면 원래 없다.)
/// 남아 있으면 그 세션의 자식 세션으로 여겨져 Claude Code 의 열린 세션 목록(~/.claude/sessions, claude agents)에 오르지 않는다
pub const SESSION_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS",
    "CLAUDE_PROJECT_DIR",
];

/// 이 앱의 작업 기록 도구(MCP 서버 hudson-fleet). Job·워크플로우 실행에서는 막는다
pub const RECORD_TOOLS: &str = "mcp__hudson-fleet";

/// 확인 명령에 주는 시간
const CHECK_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// 끝내 달라고 한 뒤 강제로 끄기까지 기다리는 시간
const GRACE: Duration = Duration::from_secs(5);

/// 프로세스 그룹 전체에 신호를 보낸다 (그룹 번호 = claude 의 pid).
fn signal_group(pid: u32, sig: i32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), sig);
    }
    #[cfg(not(unix))]
    let _ = (pid, sig);
}

/// claude 와 그 그룹을 끈다: 먼저 SIGTERM, 안 끝나면 SIGKILL.
async fn terminate(child: &mut Child) {
    if let Some(pid) = child.id() {
        signal_group(pid, libc::SIGTERM);
        if tokio::time::timeout(GRACE, child.wait()).await.is_ok() {
            signal_group(pid, libc::SIGKILL); // 그룹에 남은 것까지
            return;
        }
        signal_group(pid, libc::SIGKILL);
    }
    let _ = child.kill().await;
}

type Log = Arc<Mutex<File>>;

fn write(log: &Log, v: &Value) {
    if let Ok(mut f) = log.lock() {
        let _ = writeln!(f, "{v}");
    }
}

/// 실행기 자신이 남기는 줄 (시도 시작, 확인 명령 결과 등)
fn note(log: &Log, text: impl Into<String>) {
    write(log, &json!({ "type": "fleet", "text": text.into() }));
}

/// 뒤쪽 n 글자만 남긴다 (확인 명령 출력은 끝이 중요하다).
fn tail(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        return text.to_string();
    }
    let start = text.char_indices().rev().nth(n.saturating_sub(1)).map_or(0, |(i, _)| i);
    format!("…{}", &text[start..])
}

/// Job 에 적은 "부를 세션"을 시작 방식에 넣는다 → (시작 방식, 실행 기록에 남길 한 줄).
/// 워크플로우가 앞 단계 대화를 이어 가라고 정했으면 그것이 먼저다. 그 세션의 대화 기록이 없으면 새로 (Job 의 모델·effort)
fn call_session(job: &Job, mut launch: Launch) -> (Launch, Option<String>) {
    let Some(sid) = job.session.as_deref() else { return (launch, None) };
    if launch.resume.is_some() {
        return (launch, Some(format!("워크플로우가 앞 단계 대화를 이어 가라고 해서 부를 세션 {sid} 대신 그 대화로 시작")));
    }
    if crate::live::find_transcript(sid).is_none() {
        let how = [job.model.as_deref().map(|m| format!("모델 {m}")), job.effort.as_deref().map(|e| format!("effort {e}"))]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let how = if how.is_empty() { "기본 모델".to_string() } else { how.join(", ") };
        return (launch, Some(format!("부를 세션 {sid} 의 대화 기록이 없어 새로 시작 ({how})")));
    }
    launch.resume = Some(sid.to_string());
    launch.called = true;
    (launch, Some(format!("부를 세션 {sid} 의 대화를 복사해 이어 감 (원래 세션은 그대로)")))
}

/// Job 을 어떻게 시작할지 (워크플로우가 정한다).
#[derive(Clone, Default)]
pub struct Launch {
    /// 이 세션의 대화를 이어서 시작한다 (원래 세션은 그대로 두고 복사해서 이어 감)
    pub resume: Option<String>,
    /// 지시문 앞에 붙일 글 (앞 단계 결과, 사람 메모)
    pub preface: Option<String>,
    /// resume 이 Job 에 적은 "부를 세션"이다 (그 세션이 쓰던 모델·effort 로 이어 간다)
    pub called: bool,
    /// 이 실행에만 줄 Claude Code 설정 (JSON, `--settings`). 맡긴 일·구조도는 샌드박스 울타리(`fence`)를 준다
    pub settings: Option<String>,
    /// 돌릴 에이전트: 없으면 Claude Code(`claude -p`). "codex" 면 `codex exec` (읽기만 샌드박스), "agy" 면 Antigravity `agy -p` (계획 모드, 고치지 않음).
    /// 구조도 그리기처럼 읽기만 하는 일에 쓴다 (허용 도구·결과물·이어 가기는 Claude Code 만)
    pub agent: Option<String>,
}

enum Outcome {
    /// claude 가 마지막 결과를 내고 끝남
    Done { result: Option<String>, is_error: bool, cost: Option<f64> },
    /// 결과 없이 끝나거나 실행하지 못함
    Exited(String),
    Timeout,
    Stopped,
}

pub struct Runner {
    db: Arc<Db>,
    /// 기록 폴더: logs/ (출력) 와 artifacts/ (결과물) 가 이 안에 있다
    data: PathBuf,
    /// 실행할 claude. launchd 처럼 PATH 가 짧은 곳에서는 CLAUDE_BIN 으로 전체 경로를 준다
    claude: String,
    stops: Mutex<HashMap<i64, Arc<Notify>>>,
    /// 도는 claude 의 pid (실행 번호 → pid). 앱을 끝낼 때 한꺼번에 끈다
    pids: Mutex<HashMap<i64, u32>>,
    /// 실행이 끝날 때마다 그 번호를 알린다 (워크플로우 엔진이 다음 단계로 넘어가려고 듣는다)
    done: broadcast::Sender<i64>,
}

impl Runner {
    pub fn new(db: Arc<Db>, data: PathBuf) -> Self {
        let claude = std::env::var("CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
        Self::with_claude(db, data, claude)
    }

    /// 실행할 claude 를 직접 준다 (시험에서 가짜 claude 를 쓸 때).
    /// 실행할 claude 명령 (맡기기의 세션에 요청도 같은 것을 쓴다)
    pub fn claude_bin(&self) -> &str {
        &self.claude
    }

    /// 기록 폴더 (logs/·artifacts/·worktrees/ 가 이 안에 있다)
    pub fn data_dir(&self) -> &std::path::Path {
        &self.data
    }

    pub fn with_claude(db: Arc<Db>, data: PathBuf, claude: String) -> Self {
        Self {
            db,
            data,
            claude,
            stops: Mutex::new(HashMap::new()),
            pids: Mutex::new(HashMap::new()),
            done: broadcast::channel(256).0,
        }
    }

    /// 실행이 끝날 때마다 실행 번호를 받는다.
    pub fn subscribe(&self) -> broadcast::Receiver<i64> {
        self.done.subscribe()
    }

    /// 도는 claude 를 모두 끈다 (앱·서버를 끝낼 때). 기다리지 않고 SIGTERM 만 보낸다.
    pub fn kill_all(&self) {
        for pid in self.pids.lock().unwrap_or_else(|e| e.into_inner()).values() {
            signal_group(*pid, libc::SIGTERM);
        }
    }

    pub fn log_path(&self, id: i64) -> PathBuf {
        self.data.join("logs").join(format!("{id}.jsonl"))
    }

    /// 모아 둔 결과물 파일의 위치: <data>/artifacts/<번호>/<파일 이름>
    pub fn artifact_file(&self, a: &Artifact) -> PathBuf {
        let name = Path::new(&a.path).file_name().map(|n| n.to_os_string()).unwrap_or_else(|| "file".into());
        self.data.join("artifacts").join(a.id.to_string()).join(name)
    }

    /// Job 을 새 대화로 뒤에서 돌리기 시작하고 실행 번호를 돌려준다.
    pub fn start(self: &Arc<Self>, job: Job) -> Result<i64, String> {
        self.start_with(job, Launch::default())
    }

    /// Job 을 정한 방식(앞 대화 이어 가기, 붙일 글)으로 돌리기 시작한다.
    pub fn start_with(self: &Arc<Self>, mut job: Job, launch: Launch) -> Result<i64, String> {
        let (launch, mut said) = call_session(&job, launch);
        // 일할 폴더를 비워 두면 이어 갈 세션(부른 세션·앞 단계)의 폴더에서 일한다
        if job.folder.is_empty() {
            let Some(cwd) = launch.resume.as_deref().and_then(crate::live::session_cwd) else {
                return Err(match &job.session {
                    Some(sid) => format!("일할 폴더를 정해 주세요: 부를 세션 {sid} 의 대화 기록이 없어 그 세션의 폴더를 알 수 없어요"),
                    None => "일할 폴더를 정해 주세요".to_string(),
                });
            };
            said = Some(format!("{}\n일할 폴더: 그 세션의 폴더 {cwd}", said.unwrap_or_default()).trim_start().to_string());
            job.folder = cwd;
        }
        if !Path::new(&job.folder).is_dir() {
            return Err(format!("폴더가 없습니다: {}", job.folder));
        }
        std::fs::create_dir_all(self.data.join("logs")).map_err(|e| format!("기록 폴더를 만들지 못함: {e}"))?;
        let id = self.db.start(&job.id, &job.name, &job.folder, launch.resume.as_deref())?;
        let file = match OpenOptions::new().create(true).append(true).open(self.log_path(id)) {
            Ok(f) => f,
            Err(e) => {
                let msg = format!("기록 파일을 열지 못함: {e}");
                self.db.finish(id, &Finish::failed(&msg));
                return Err(msg);
            }
        };
        let log = Arc::new(Mutex::new(file));
        if let Some(s) = said {
            note(&log, s);
        }
        let stop = Arc::new(Notify::new());
        self.stops.lock().unwrap_or_else(|e| e.into_inner()).insert(id, stop.clone());
        let me = Arc::clone(self);
        tokio::spawn(async move { me.run(id, job, launch, log, stop).await });
        Ok(id)
    }

    /// 도는 중인 실행을 멈춘다. 그런 실행이 없으면 false.
    pub fn stop(&self, id: i64) -> bool {
        match self.stops.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
            Some(n) => {
                n.notify_one();
                true
            }
            None => false,
        }
    }

    async fn run(self: Arc<Self>, id: i64, job: Job, launch: Launch, log: Log, stop: Arc<Notify>) {
        let began = std::time::SystemTime::now();
        let finish = self.attempts(id, &job, &launch, &log, &stop).await;
        if finish.status != "stopped" && !job.artifacts.is_empty() {
            self.collect_artifacts(id, &job, began, &log);
        }
        note(&log, match finish.status {
            "success" => "끝: 성공",
            "stopped" => "끝: 멈춤",
            _ => "끝: 실패",
        });
        self.db.finish(id, &finish);
        self.stops.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        let _ = self.done.send(id);
    }

    /// 이번 실행에서 바뀐 결과물 파일을 모아 복사해 두고 DB 에 적는다.
    fn collect_artifacts(&self, id: i64, job: &Job, began: std::time::SystemTime, log: &Log) {
        let (found, notes) = artifact::collect(Path::new(&job.folder), &job.artifacts, began);
        for n in notes {
            note(log, format!("결과물: {n}"));
        }
        let mut kept = Vec::new();
        for f in found {
            let kind = artifact::kind_of(&f.rel);
            let saved = self.db.add_artifact(id, &job.id, &f.rel, kind, f.size).and_then(|aid| {
                let a = self.db.artifact(aid).ok_or("방금 적은 결과물을 찾지 못함")?;
                let dest = self.artifact_file(&a);
                if let Some(dir) = dest.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                std::fs::copy(&f.abs, &dest).map_err(|e| e.to_string())
            });
            match saved {
                Ok(_) => kept.push(f.rel),
                Err(e) => note(log, format!("결과물을 복사하지 못함: {} ({e})", f.rel)),
            }
        }
        if !kept.is_empty() {
            note(log, format!("결과물 {}개를 모음: {}", kept.len(), kept.join(", ")));
        }
    }

    async fn attempts(&self, id: i64, job: &Job, launch: &Launch, log: &Log, stop: &Notify) -> Finish {
        let tries = job.retry + 1;
        let mut last = Finish::failed("시작하지 못함");
        // 앞 시도들에 든 비용: 다시 시도하면 시도마다 든 비용을 더해 적는다
        let mut spent: Option<f64> = None;
        let with_spent = |f: Finish, spent: Option<f64>| Finish { cost_usd: sum_cost(spent, f.cost_usd), ..f };
        for n in 1..=tries {
            self.db.set_attempt(id, n);
            let how = match launch.agent.as_deref() {
                Some("codex") => "codex exec",
                Some("agy") => "agy -p",
                _ => "claude -p",
            };
            note(log, format!("시도 {n}/{tries}: {} 에서 {how} 시작", job.folder));
            if let Some(sid) = &launch.resume {
                note(log, if launch.called { format!("부른 세션의 대화를 이어서 시작 (세션 {sid})") } else { format!("앞 단계 대화를 이어서 시작 (세션 {sid})") });
            }
            if let Some(preface) = &launch.preface {
                note(log, format!("지시문 앞에 붙인 글:\n{}", preface.trim_end()));
            }
            let this = match self.claude(id, job, launch, log, stop).await {
                Outcome::Stopped => return with_spent(Finish::stopped(), spent),
                Outcome::Timeout => Finish::failed(format!("시간 제한 {}분을 넘김", job.timeout_secs / 60)),
                Outcome::Exited(e) => Finish::failed(e),
                Outcome::Done { result, is_error: true, cost } => {
                    Finish { result, cost_usd: cost, ..Finish::failed("에이전트가 오류로 끝남") }
                }
                Outcome::Done { result, is_error: false, cost } => {
                    let Some(check) = &job.check else { return with_spent(Finish::success(result, cost), spent) };
                    note(log, format!("확인 명령: {check}"));
                    let Some((ok, output)) = run_check(check, &job.folder, stop).await else {
                        return with_spent(Finish { cost_usd: cost, ..Finish::stopped() }, spent);
                    };
                    note(log, if ok { "확인 명령 통과" } else { "확인 명령 실패" });
                    let checked = Finish { check_ok: Some(ok), check_output: Some(output), ..Finish::success(result, cost) };
                    if ok {
                        return with_spent(checked, spent);
                    }
                    Finish { status: "failed", error: Some("확인 명령이 실패함".into()), ..checked }
                }
            };
            spent = sum_cost(spent, this.cost_usd);
            last = Finish { cost_usd: spent, ..this };
            if n < tries {
                note(log, format!("실패해서 다시 시도: {}", last.error.as_deref().unwrap_or("")));
            }
        }
        last
    }

    async fn claude(&self, id: i64, job: &Job, launch: &Launch, log: &Log, stop: &Notify) -> Outcome {
        let agent = launch.agent.as_deref().unwrap_or("claude");
        if agent != "claude" {
            return self.other_agent(agent, id, job, launch, log, stop).await;
        }
        let mut cmd = Command::new(&self.claude);
        cmd.args(["-p", "--output-format", "stream-json", "--verbose"]);
        if let Some(sid) = &launch.resume {
            // 원래 세션은 그대로 두고 복사해서 이어 간다 (갈래가 여럿이어도 서로 섞이지 않도록)
            cmd.args(["--resume", sid, "--fork-session"]);
        }
        // 부른 세션의 복사본은 그 세션이 쓰던 모델·effort 로 (알 수 없으면 Job 에 적은 것)
        let (model, effort) = match launch.resume.as_deref().filter(|_| launch.called).and_then(crate::live::last_model) {
            Some((m, e)) => (Some(m), e),
            None => (job.model.clone(), job.effort.clone()),
        };
        if let Some(model) = &model {
            cmd.args(["--model", model]);
        }
        if let Some(effort) = &effort {
            cmd.args(["--effort", effort]);
        }
        if let Some(settings) = &launch.settings {
            cmd.args(["--settings", settings]);
        }
        // 결과물 경로에는 쓸 수 있게 허락한다 (Edit 규칙은 Write 에도 적용되고, 경로는 Job 폴더 기준)
        let mut allowed = job.tools.clone();
        allowed.extend(job.artifacts.iter().map(|p| format!("Edit({p})")));
        // 작업 기록 도구는 늘 막는다 (맡기기·구조도와 같게): 열어 두면 실행마다 막힌 도구 경고가 뜨거나,
        // 허락돼 있으면 일회용 Job 세션에 작업 줄이 생기고 시간 초과로 끝난 실행의 줄은 남은 일로 영영 남는다
        let mut deny = job.deny.clone();
        if !deny.iter().any(|d| d == RECORD_TOOLS) {
            deny.push(RECORD_TOOLS.to_string());
        }
        cmd.arg("--disallowedTools").args(&deny);
        if !allowed.is_empty() {
            // 여러 값을 받는 옵션이라 맨 뒤에 둔다
            cmd.arg("--allowedTools").args(&allowed);
        }
        cmd.current_dir(&job.folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for k in SESSION_VARS {
            cmd.env_remove(k);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return Outcome::Exited(format!("{} 를 실행하지 못함: {e}", self.claude)),
        };
        let pid = child.id();
        if let Some(pid) = pid {
            self.pids.lock().unwrap_or_else(|e| e.into_inner()).insert(id, pid);
        }
        let mut prompt = format!("{}{}", launch.preface.as_deref().unwrap_or(""), job.prompt);
        if !job.artifacts.is_empty() {
            let list: Vec<String> = job.artifacts.iter().map(|p| format!("- {p}")).collect();
            prompt.push_str(&format!(
                "\n\n[결과물]\n이 일의 결과물은 아래 경로(지금 폴더 기준)에 파일로 저장해 주세요. 앱이 이 파일을 모아 보여 줍니다.\n{}",
                list.join("\n")
            ));
        }
        let outcome = self.watch(id, job, &prompt, log, stop, &mut child, "claude").await;
        if let Some(pid) = pid {
            signal_group(pid, libc::SIGTERM); // 에이전트가 뒤에 띄워 두고 간 명령 정리
            self.pids.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        }
        outcome
    }

    /// Codex·Antigravity 로 한 번 돌린다 (읽기만): 마지막 답을 결과로
    async fn other_agent(&self, agent: &str, id: i64, job: &Job, launch: &Launch, log: &Log, stop: &Notify) -> Outcome {
        let prompt = format!("{}{}", launch.preface.as_deref().unwrap_or(""), job.prompt);
        let some = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let (program, mut cmd) = match agent {
            "codex" => {
                let mut c = Command::new("codex");
                // 지시문은 표준 입력으로 (-), 읽기만 샌드박스, 기록을 남기지 않음
                c.args(["exec", "--json", "--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-C", &job.folder]);
                if let Some(m) = some(&job.model) {
                    c.args(["-m", &m]);
                }
                if let Some(e) = some(&job.effort) {
                    c.args(["-c", &format!("model_reasoning_effort=\"{e}\"")]);
                }
                c.arg("-");
                c.stdin(Stdio::piped());
                ("codex", c)
            }
            "agy" => {
                let mut c = Command::new("agy");
                // 지시문은 인자로만 받는다 (= 로 붙여 '-' 로 시작해도 옵션으로 읽히지 않게). 계획 모드라 고치지 않는다 (고치려 하면 계획만 남김).
                // 묻지 못하는 실행에서 허락 목록에 없는 명령을 쓰면 답이 비어 끝나므로 쓸 명령을 지시문에 적어 준다
                let rule = format!("\n\n[명령]\n터미널 명령은 {} 만 쓴다. 그 밖의 명령은 막혀 답이 비어 버리니 쓰지 말고, 파일을 읽고 찾는 도구로 대신한다.", AGY_READ_COMMANDS.join(", "));
                c.arg(format!("--print={prompt}{rule}"));
                c.args(["--output-format", "stream-json", "--mode", "plan"]);
                if let Some(m) = some(&job.model) {
                    c.args(["--model", &m]);
                }
                // 묻지 못하는 실행이라 읽기 명령만 허락하고(그 밖은 막힘), 비밀 폴더(~/.ssh·앱 기록 폴더 등)는 읽지 못하게
                let home = crate::job::home();
                let deny: Vec<String> = crate::fence::secret_paths(&home, &self.data).into_iter().map(|p| format!("read_file({p})")).collect();
                let allow: Vec<String> = AGY_READ_COMMANDS.iter().map(|c| format!("command({c})")).chain([format!("read_file({})", job.folder)]).collect();
                c.args(["--settings", &json!({ "permissions": { "allow": allow, "deny": deny } }).to_string()]);
                c.stdin(Stdio::null());
                ("agy", c)
            }
            other => return Outcome::Exited(format!("모르는 에이전트예요: {other}")),
        };
        cmd.current_dir(&job.folder).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        for k in SESSION_VARS {
            cmd.env_remove(k);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return Outcome::Exited(format!("{program} 를 실행하지 못함: {e}")),
        };
        let pid = child.id();
        if let Some(pid) = pid {
            self.pids.lock().unwrap_or_else(|e| e.into_inner()).insert(id, pid);
        }
        let outcome = self.watch(id, job, &prompt, log, stop, &mut child, agent).await;
        if let Some(pid) = pid {
            signal_group(pid, libc::SIGTERM);
            self.pids.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        }
        outcome
    }

    /// 띄운 에이전트의 출력을 받아 적고, 끝나거나 시간이 넘거나 멈출 때까지 기다린다.
    /// claude: stream-json 의 result, codex: exec --json 의 마지막 agent_message 와 turn.completed, agy: stream-json 의 result
    #[allow(clippy::too_many_arguments)]
    async fn watch(&self, id: i64, job: &Job, prompt: &str, log: &Log, stop: &Notify, child: &mut Child, agent: &str) -> Outcome {
        if let Some(mut stdin) = child.stdin.take() {
            let prompt = prompt.to_string();
            tokio::spawn(async move {
                let _ = stdin.write_all(prompt.as_bytes()).await;
                // stdin 을 닫아야 claude 가 지시문이 끝난 줄 안다
            });
        }
        let Some(stdout) = child.stdout.take() else {
            return Outcome::Exited("claude 출력을 받지 못함".into());
        };
        if let Some(stderr) = child.stderr.take() {
            let log = log.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    write(&log, &json!({ "type": "stderr", "text": line }));
                }
            });
        }
        let (db, out_log, folder, agent) = (self.db.clone(), log.clone(), job.folder.clone(), agent.to_string());
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut done = None;
            // codex: 마지막 답 (agent_message)
            let mut last_text: Option<String> = None;
            while let Ok(Some(line)) = lines.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap_or_else(|_| json!({ "type": "stdout", "text": line }));
                if agent == "codex" {
                    match v["type"].as_str() {
                        Some("item.completed") if v["item"]["type"] == "agent_message" => last_text = v["item"]["text"].as_str().map(String::from),
                        Some("turn.completed") => done = Some((last_text.clone(), false, None)),
                        Some("turn.failed") | Some("error") => {
                            let msg = v["error"]["message"].as_str().or(v["message"].as_str()).unwrap_or("Codex 가 오류로 끝남").to_string();
                            done = Some((Some(msg), true, None));
                        }
                        _ => {}
                    }
                    write(&out_log, &v);
                    continue;
                }
                if agent == "agy" {
                    if v["event"] == "result" {
                        let r = &v["result"];
                        let text = r["response"].as_str().unwrap_or("").trim().to_string();
                        // 허락 목록에 없는 것을 쓰려다 막혀 답이 비었으면 무엇이 막혔는지 실패 이유로
                        let denied: Vec<String> = r["denied_actions"].as_array().into_iter().flatten().map(|d| d["display_name"].as_str().or(d["target"].as_str()).or(d["action"].as_str()).unwrap_or("?").to_string()).collect();
                        done = Some(if text.is_empty() && !denied.is_empty() {
                            (Some(format!("Antigravity 가 허락 목록에 없는 것을 쓰려다 막혀 답이 비었어요: {}", denied.join(", "))), true, None)
                        } else {
                            (Some(text).filter(|t| !t.is_empty()), r["status"].as_str() != Some("SUCCESS"), None)
                        });
                    }
                    write(&out_log, &v);
                    continue;
                }
                match v["type"].as_str() {
                    Some("system") if v["subtype"] == "init" => {
                        if let Some(sid) = v["session_id"].as_str() {
                            db.set_session(id, sid);
                        }
                    }
                    Some("result") => {
                        // 권한이 없어 막힌 도구: 진행 기록에 한 줄 남기고 실행에도 적는다 (Claude 가 오류 없이 끝나도 화면이 알 수 있게)
                        let items = denial_items(&v["permission_denials"], &folder);
                        if !items.is_empty() {
                            let list = Value::Array(items);
                            db.set_denied(id, &list.to_string());
                            write(&out_log, &json!({ "type": "denied", "items": list }));
                        }
                        done = Some((
                            v["result"].as_str().map(String::from),
                            v["is_error"].as_bool().unwrap_or(false),
                            v["total_cost_usd"].as_f64(),
                        ));
                    }
                    _ => {}
                }
                write(&out_log, &v);
            }
            done
        });

        enum Ended {
            Exit(std::io::Result<std::process::ExitStatus>),
            Timeout,
            Stop,
        }
        let ended = tokio::select! {
            s = child.wait() => Ended::Exit(s),
            _ = tokio::time::sleep(Duration::from_secs(job.timeout_secs)) => Ended::Timeout,
            _ = stop.notified() => Ended::Stop,
        };
        match ended {
            Ended::Timeout => {
                terminate(child).await;
                Outcome::Timeout
            }
            Ended::Stop => {
                terminate(child).await;
                Outcome::Stopped
            }
            Ended::Exit(status) => match (reader.await.ok().flatten(), status) {
                (Some((result, is_error, cost)), _) => Outcome::Done { result, is_error, cost },
                (None, Ok(s)) => Outcome::Exited(format!("결과 없이 끝남 ({s})")),
                (None, Err(e)) => Outcome::Exited(format!("에이전트를 기다리지 못함: {e}")),
            },
        }
    }
}

/// Antigravity 로 읽기만 하는 실행에서 묻지 않고 쓸 명령 (계획 모드라 파일을 바꾸지 않는다)
const AGY_READ_COMMANDS: &[&str] = &[
    "git log", "git ls-files", "git show", "git status", "git diff", "git rev-parse", "git branch",
    "ls", "find", "cat", "head", "tail", "grep", "rg", "wc", "tree", "file", "pwd",
];

/// claude 결과의 permission_denials → [{tool, target, rule}] (rule: Job 의 허용 도구에 넣으면 되는 규칙)
pub fn denial_items(list: &Value, folder: &str) -> Vec<Value> {
    let home = std::env::var("HOME").unwrap_or_default();
    // 경로 규칙: Job 폴더 안이면 폴더 기준, 집 폴더 안이면 ~/, 아니면 // 절대 경로
    let path_rule = |path: &str| -> String {
        let dir = std::path::Path::new(path).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let base = folder.trim_end_matches('/');
        if !base.is_empty() && (dir == base || dir.starts_with(&format!("{base}/"))) {
            let rel = dir[base.len()..].trim_start_matches('/');
            if rel.is_empty() { "**".to_string() } else { format!("{rel}/**") }
        } else if !home.is_empty() && (dir == home || dir.starts_with(&format!("{home}/"))) {
            format!("~{}/**", &dir[home.len()..])
        } else {
            format!("/{dir}/**")
        }
    };
    let mut out: Vec<Value> = Vec::new();
    for d in list.as_array().into_iter().flatten() {
        let tool = d["tool_name"].as_str().unwrap_or("").to_string();
        // 작업 기록 도구는 앱이 일부러 막으므로 허용 도구로 권하지 않는다 (넣어도 막힘)
        if tool.starts_with(&format!("{RECORD_TOOLS}__")) {
            continue;
        }
        let input = &d["tool_input"];
        let s = |k: &str| input[k].as_str().map(String::from);
        let (target, rule) = match tool.as_str() {
            "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
                let p = s("file_path").or_else(|| s("notebook_path")).unwrap_or_default();
                let r = if p.is_empty() { tool.clone() } else { format!("Edit({})", path_rule(&p)) };
                (p, r)
            }
            "Read" => {
                let p = s("file_path").unwrap_or_default();
                let r = if p.is_empty() { tool.clone() } else { format!("Read({})", path_rule(&p)) };
                (p, r)
            }
            "Bash" => {
                let c = s("command").unwrap_or_default();
                let first = c.split_whitespace().next().unwrap_or("").to_string();
                let r = if first.is_empty() { "Bash".to_string() } else { format!("Bash({first}:*)") };
                (c, r)
            }
            "WebFetch" => {
                let u = s("url").unwrap_or_default();
                let host = u.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").to_string();
                let r = if host.is_empty() { "WebFetch".to_string() } else { format!("WebFetch(domain:{host})") };
                (u, r)
            }
            _ => (String::new(), tool.clone()),
        };
        let target: String = target.chars().take(300).collect();
        // 같은 규칙으로 막힌 것은 한 번만
        if out.iter().any(|x| x["rule"] == rule.as_str() && x["target"] == target.as_str()) {
            continue;
        }
        out.push(json!({ "tool": tool, "target": target, "rule": rule }));
    }
    out
}

/// 확인 명령을 Job 폴더에서 돌린다. (통과 여부, 출력 끝부분). 사람이 멈추면 None.
/// 자기 프로세스 그룹으로 띄워, 시간을 넘기거나 멈추거나 끝났을 때 그것이 띄운 것(npm → jest 등)까지 끈다.
/// 결과는 sh 가 끝나는 때로 정한다 (뒤에 띄운 서버가 출력 통로를 쥐고 있어도 기다리지 않게)
async fn run_check(check: &str, folder: &str, stop: &Notify) -> Option<(bool, String)> {
    use tokio::io::AsyncReadExt;
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(check).current_dir(folder).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    for k in SESSION_VARS {
        cmd.env_remove(k);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Some((false, format!("실행하지 못함: {e}"))),
    };
    let pid = child.id();
    let buf: Arc<Mutex<Vec<u8>>> = Arc::default();
    let mut readers = Vec::new();
    let pipes: [Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>; 2] =
        [child.stdout.take().map(|o| Box::new(o) as _), child.stderr.take().map(|e| Box::new(e) as _)];
    for mut pipe in pipes.into_iter().flatten() {
        let buf = buf.clone();
        readers.push(tokio::spawn(async move {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                let mut b = buf.lock().unwrap_or_else(|e| e.into_inner());
                b.extend_from_slice(&chunk[..n]);
                if b.len() > 1 << 20 {
                    let cut = b.len() - (1 << 19);
                    b.drain(..cut);
                }
            }
        }));
    }
    let status = tokio::select! {
        r = tokio::time::timeout(CHECK_TIMEOUT, child.wait()) => match r {
            Ok(Ok(s)) => Ok(s.success()),
            Ok(Err(e)) => Err(format!("확인 명령을 기다리지 못함: {e}")),
            Err(_) => {
                terminate(&mut child).await;
                Err("확인 명령이 10분을 넘김".to_string())
            }
        },
        _ = stop.notified() => {
            terminate(&mut child).await;
            return None;
        }
    };
    // 끝난 뒤 그룹에 남은 것(뒤에 띄운 서버 등)도 끈다
    if let Some(pid) = pid {
        signal_group(pid, libc::SIGTERM);
    }
    for r in readers {
        let _ = tokio::time::timeout(Duration::from_secs(2), r).await;
    }
    let text = String::from_utf8_lossy(&buf.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
    Some(match status {
        Ok(ok) => (ok, tail(&text, 4000)),
        Err(e) => (false, if text.trim().is_empty() { e } else { format!("{e}\n{}", tail(&text, 3800)) }),
    })
}

/// 두 비용을 더한다 (둘 다 모르면 모름)
fn sum_cost(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn denial_items_suggest_rules() {
        let home = std::env::var("HOME").unwrap();
        let list = json!([
            { "tool_name": "Write", "tool_input": { "file_path": format!("{home}/Downloads/명언.txt"), "content": "x" } },
            { "tool_name": "Write", "tool_input": { "file_path": format!("{home}/Downloads/명언.txt"), "content": "y" } },
            { "tool_name": "Edit", "tool_input": { "file_path": "/work/app/src/a.rs" } },
            { "tool_name": "Write", "tool_input": { "file_path": "/work/app/out.txt" } },
            { "tool_name": "Read", "tool_input": { "file_path": "/etc/hosts" } },
            { "tool_name": "Bash", "tool_input": { "command": "npm test -- --watch" } },
            { "tool_name": "WebFetch", "tool_input": { "url": "https://example.com/a/b" } },
            { "tool_name": "mcp__hudson-fleet__task_start", "tool_input": { "text": "t" } },
        ]);
        let items = denial_items(&list, "/work/app");
        let rules: Vec<&str> = items.iter().map(|x| x["rule"].as_str().unwrap()).collect();
        // 작업 기록 도구(mcp__hudson-fleet__*)는 앱이 막으므로 권하지 않는다
        assert_eq!(rules, ["Edit(~/Downloads/**)", "Edit(src/**)", "Edit(**)", "Read(//etc/**)", "Bash(npm:*)", "WebFetch(domain:example.com)"], "같은 것은 한 번만");
        assert_eq!(items[0]["target"], format!("{home}/Downloads/명언.txt"));
        assert!(denial_items(&json!([]), "/x").is_empty() && denial_items(&Value::Null, "/x").is_empty());
    }

    use super::*;

    #[test]
    fn calls_session_only_when_its_conversation_exists() {
        let job = |session: Option<&str>| Job {
            id: "j".into(), file: String::new(), name: "j".into(), folder: "/tmp".into(), prompt: "p".into(), check: None,
            tools: vec![], deny: vec![], model: Some("sonnet".into()), effort: Some("high".into()), session: session.map(String::from),
            timeout_secs: 60, retry: 0, artifacts: vec![], schedule: None,
        };
        // 부를 세션이 없으면 그대로
        let (l, said) = call_session(&job(None), Launch::default());
        assert!(l.resume.is_none() && !l.called && said.is_none());
        // 대화 기록이 없는 세션 → 새로, Job 의 모델·effort
        let (l, said) = call_session(&job(Some("00000000-0000-4000-8000-000000000000")), Launch::default());
        assert!(l.resume.is_none() && !l.called);
        assert!(said.unwrap().contains("새로 시작 (모델 sonnet, effort high)"));
        // 워크플로우가 앞 단계 대화를 정했으면 그것이 먼저
        let (l, said) = call_session(&job(Some("00000000-0000-4000-8000-000000000000")), Launch { resume: Some("prev".into()), ..Launch::default() });
        assert_eq!(l.resume.as_deref(), Some("prev"));
        assert!(!l.called && said.unwrap().contains("앞 단계"));
    }

    #[test]
    fn tail_keeps_end() {
        assert_eq!(tail("abc", 5), "abc");
        assert_eq!(tail("가나다라마", 2), "…라마");
        assert_eq!(tail("가나", 2), "가나");
    }

    /// 가짜 claude: 받은 옵션과 지시문을 call.log 에 적고, out/report.html 을 만든 뒤 성공으로 끝난다.
    const FAKE: &str = r#"#!/bin/sh
p=$(cat)
printf 'ARGS %s\n%s\n' "$*" "$p" > call.log
mkdir -p out && echo '<h1>보고서</h1>' > out/report.html
echo '{"type":"system","subtype":"init","session_id":"s1","model":"fake"}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"만들었어요"}'
"#;

    #[tokio::test]
    async fn collects_artifacts_and_lets_the_agent_write_them() {
        let dir = std::env::temp_dir().join(format!("fleet-runner-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("work");
        std::fs::create_dir_all(work.join("out")).unwrap();
        std::fs::write(work.join("out/stale.html"), "예전").unwrap();
        std::fs::File::options()
            .write(true)
            .open(work.join("out/stale.html"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        let fake = dir.join("fake-claude");
        std::fs::write(&fake, FAKE).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let db = Arc::new(Db::open(&dir.join("fleet.db")).unwrap());
        let runner = Arc::new(Runner::with_claude(db.clone(), dir.clone(), fake.to_string_lossy().into_owned()));
        let job = Job {
            id: "report".into(),
            file: String::new(),
            name: "보고서".into(),
            folder: work.to_string_lossy().into_owned(),
            prompt: "보고서 만들어 줘".into(),
            check: None,
            tools: vec!["Read".into()],
            deny: vec!["Bash(git push:*)".into()],
            model: None,
            effort: None,
            session: None,
            timeout_secs: 60,
            retry: 0,
            artifacts: vec!["out/*.html".into()],
            schedule: None,
        };
        let id = runner.start(job).unwrap();
        for _ in 0..200 {
            if db.get(id).map(|r| r.status != "running").unwrap_or(false) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(db.get(id).unwrap().status, "success");
        // 결과물 경로에 쓸 수 있게 허락하고, 지시문에 저장할 경로를 알린다
        let call = std::fs::read_to_string(work.join("call.log")).unwrap();
        // 작업 기록 도구는 Job 에 적지 않아도 막는다
        assert!(call.contains("--disallowedTools Bash(git push:*) mcp__hudson-fleet --allowedTools Read Edit(out/*.html)"), "{call}");
        assert!(call.contains("[결과물]") && call.contains("- out/*.html"), "{call}");
        // 이번에 만든 파일만 모으고, 예전 파일은 모으지 않는다
        let arts = db.artifacts_for_run(id);
        assert_eq!(arts.len(), 1);
        assert_eq!(arts[0].path, "out/report.html");
        assert_eq!(arts[0].kind, "html");
        let saved = std::fs::read_to_string(runner.artifact_file(&arts[0])).unwrap();
        assert!(saved.contains("보고서"));
        assert_eq!(db.versions("report", "out/report.html").len(), 1);
        let log = std::fs::read_to_string(runner.log_path(id)).unwrap();
        assert!(log.contains("바뀌지 않아 모으지 않음: out/stale.html"), "{log}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
