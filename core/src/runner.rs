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
    db::{Db, Finish},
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
/// (서버를 Claude Code 터미널에서 켰을 때만 있다. launchd 로 켜면 원래 없다.)
const SESSION_VARS: &[&str] = &[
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
];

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
    logs: PathBuf,
    /// 실행할 claude. launchd 처럼 PATH 가 짧은 곳에서는 CLAUDE_BIN 으로 전체 경로를 준다
    claude: String,
    stops: Mutex<HashMap<i64, Arc<Notify>>>,
    /// 도는 claude 의 pid (실행 번호 → pid). 앱을 끝낼 때 한꺼번에 끈다
    pids: Mutex<HashMap<i64, u32>>,
    /// 실행이 끝날 때마다 그 번호를 알린다 (워크플로우 엔진이 다음 단계로 넘어가려고 듣는다)
    done: broadcast::Sender<i64>,
}

impl Runner {
    pub fn new(db: Arc<Db>, logs: PathBuf) -> Self {
        let claude = std::env::var("CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
        Self::with_claude(db, logs, claude)
    }

    /// 실행할 claude 를 직접 준다 (시험에서 가짜 claude 를 쓸 때).
    pub fn with_claude(db: Arc<Db>, logs: PathBuf, claude: String) -> Self {
        Self {
            db,
            logs,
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
        self.logs.join(format!("{id}.jsonl"))
    }

    /// Job 을 뒤에서 돌리기 시작하고 실행 번호를 돌려준다.
    pub fn start(self: &Arc<Self>, job: Job) -> Result<i64, String> {
        if !Path::new(&job.folder).is_dir() {
            return Err(format!("폴더가 없습니다: {}", job.folder));
        }
        std::fs::create_dir_all(&self.logs).map_err(|e| format!("기록 폴더를 만들지 못함: {e}"))?;
        let id = self.db.start(&job.id, &job.name, &job.folder)?;
        let file = match OpenOptions::new().create(true).append(true).open(self.log_path(id)) {
            Ok(f) => f,
            Err(e) => {
                let msg = format!("기록 파일을 열지 못함: {e}");
                self.db.finish(id, &Finish::failed(&msg));
                return Err(msg);
            }
        };
        let stop = Arc::new(Notify::new());
        self.stops.lock().unwrap_or_else(|e| e.into_inner()).insert(id, stop.clone());
        let me = Arc::clone(self);
        tokio::spawn(async move { me.run(id, job, Arc::new(Mutex::new(file)), stop).await });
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

    async fn run(self: Arc<Self>, id: i64, job: Job, log: Log, stop: Arc<Notify>) {
        let finish = self.attempts(id, &job, &log, &stop).await;
        note(&log, match finish.status {
            "success" => "끝: 성공",
            "stopped" => "끝: 멈춤",
            _ => "끝: 실패",
        });
        self.db.finish(id, &finish);
        self.stops.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        let _ = self.done.send(id);
    }

    async fn attempts(&self, id: i64, job: &Job, log: &Log, stop: &Notify) -> Finish {
        let tries = job.retry + 1;
        let mut last = Finish::failed("시작하지 못함");
        for n in 1..=tries {
            self.db.set_attempt(id, n);
            note(log, format!("시도 {n}/{tries}: {} 에서 claude -p 시작", job.folder));
            last = match self.claude(id, job, log, stop).await {
                Outcome::Stopped => return Finish::stopped(),
                Outcome::Timeout => Finish::failed(format!("시간 제한 {}분을 넘김", job.timeout_secs / 60)),
                Outcome::Exited(e) => Finish::failed(e),
                Outcome::Done { result, is_error: true, cost } => {
                    Finish { result, cost_usd: cost, ..Finish::failed("에이전트가 오류로 끝남") }
                }
                Outcome::Done { result, is_error: false, cost } => {
                    let Some(check) = &job.check else { return Finish::success(result, cost) };
                    note(log, format!("확인 명령: {check}"));
                    let Some((ok, output)) = run_check(check, &job.folder, stop).await else {
                        return Finish::stopped();
                    };
                    note(log, if ok { "확인 명령 통과" } else { "확인 명령 실패" });
                    let checked = Finish { check_ok: Some(ok), check_output: Some(output), ..Finish::success(result, cost) };
                    if ok {
                        return checked;
                    }
                    Finish { status: "failed", error: Some("확인 명령이 실패함".into()), ..checked }
                }
            };
            if n < tries {
                note(log, format!("실패해서 다시 시도: {}", last.error.as_deref().unwrap_or("")));
            }
        }
        last
    }

    async fn claude(&self, id: i64, job: &Job, log: &Log, stop: &Notify) -> Outcome {
        let mut cmd = Command::new(&self.claude);
        cmd.args(["-p", "--output-format", "stream-json", "--verbose"]);
        if let Some(model) = &job.model {
            cmd.args(["--model", model]);
        }
        if !job.tools.is_empty() {
            // 여러 값을 받는 옵션이라 맨 뒤에 둔다
            cmd.arg("--allowedTools").args(&job.tools);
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
        let outcome = self.watch(id, job, log, stop, &mut child).await;
        if let Some(pid) = pid {
            signal_group(pid, libc::SIGTERM); // 에이전트가 뒤에 띄워 두고 간 명령 정리
            self.pids.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        }
        outcome
    }

    /// 띄운 claude 의 출력을 받아 적고, 끝나거나 시간이 넘거나 멈출 때까지 기다린다.
    async fn watch(&self, id: i64, job: &Job, log: &Log, stop: &Notify, child: &mut Child) -> Outcome {
        if let Some(mut stdin) = child.stdin.take() {
            let prompt = job.prompt.clone();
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
        let (db, out_log) = (self.db.clone(), log.clone());
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut done = None;
            while let Ok(Some(line)) = lines.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap_or_else(|_| json!({ "type": "stdout", "text": line }));
                match v["type"].as_str() {
                    Some("system") if v["subtype"] == "init" => {
                        if let Some(sid) = v["session_id"].as_str() {
                            db.set_session(id, sid);
                        }
                    }
                    Some("result") => {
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
                (None, Err(e)) => Outcome::Exited(format!("claude 를 기다리지 못함: {e}")),
            },
        }
    }
}

/// 확인 명령을 Job 폴더에서 돌린다. (통과 여부, 출력 끝부분). 사람이 멈추면 None.
async fn run_check(check: &str, folder: &str, stop: &Notify) -> Option<(bool, String)> {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(check).current_dir(folder).stdin(Stdio::null()).kill_on_drop(true);
    for k in SESSION_VARS {
        cmd.env_remove(k);
    }
    tokio::select! {
        r = tokio::time::timeout(CHECK_TIMEOUT, cmd.output()) => Some(match r {
            Ok(Ok(o)) => {
                let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&o.stderr));
                (o.status.success(), tail(&text, 4000))
            }
            Ok(Err(e)) => (false, format!("실행하지 못함: {e}")),
            Err(_) => (false, "확인 명령이 10분을 넘김".into()),
        }),
        _ = stop.notified() => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_end() {
        assert_eq!(tail("abc", 5), "abc");
        assert_eq!(tail("가나다라마", 2), "…라마");
        assert_eq!(tail("가나", 2), "가나");
    }
}
