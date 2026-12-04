//! 워크플로우 엔진: Flow 하나를 DAG 순서대로 돌린다.
//!
//! - `needs` 가 모두 성공한 단계부터 시작한다. 그런 단계가 여럿이면 동시에 돈다.
//! - Job 단계는 실행기(runner)에 맡기고, 승인 단계는 '사람을 기다림'으로 두고 알린다.
//! - 한 단계라도 실패하거나 멈추면 더 시작하지 않는다. 도는 단계가 끝나길 기다린 뒤 실패로 끝낸다.
//! - 상태의 원본은 DB 다. 실행이 끝나거나 사람이 결정할 때마다 DB 를 다시 읽어 다음 할 일을 정한다.
//!
//! 대화 이어 가기: Job 단계는 앞 Job 단계의 세션을 복사해 이어서 시작한다 (승인 칸은 건너서 그 앞을 본다).
//! 앞 단계가 여럿이면 첫 번째 것의 세션을 잇고, 나머지의 마지막 답과 승인 메모는 지시문 앞에 붙인다.
//! 폴더가 다르면 세션을 이을 수 없어(세션은 폴더별로 저장됨) 새 대화로 시작하고 앞 단계의 답만 붙인다.
//! `context = "fresh"` 인 단계는 늘 새 대화로 시작한다.
//!
//! 연계: 워크플로우가 끝나면 `after` 로 이 워크플로우를 적은 워크플로우들을 시작한다 (when 이 맞을 때).
//! 이어진 워크플로우의 첫 단계(needs 가 없는 단계) 지시문 앞에는 앞 워크플로우의 마지막 답과 결과물이 붙는다.
//! 예약·연계로 시작한 워크플로우가 실패하면 알리고, 나를 기다리는 일에 올린다 (실행 화면을 열면 내려감).

use crate::{
    db::{Db, FlowStep},
    flow::Flow,
    job::{self, Job},
    runner::{Launch, Runner},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::{Notify, broadcast::error::RecvError};

/// 승인을 기다리기 시작할 때 (제목, 내용). 앱은 macOS 알림을 띄운다.
pub type ApprovalHook = Arc<dyn Fn(&str, &str) + Send + Sync>;
/// 기다리는 승인 수가 바뀔 수 있을 때 (지금 수). 앱은 Dock 배지와 메뉴 막대에 보인다.
pub type CountHook = Arc<dyn Fn(usize) + Send + Sync>;

#[derive(Clone, Default)]
pub struct Hooks {
    pub on_approval: Option<ApprovalHook>,
    pub on_waiting_count: Option<CountHook>,
    /// Claude Code 세션이 입력을 기다리거나 끝났을 때 (제목, 내용)
    pub on_session: Option<ApprovalHook>,
}

pub struct Engine {
    db: Arc<Db>,
    runner: Arc<Runner>,
    jobs_dir: PathBuf,
    hooks: Hooks,
    /// 도는 워크플로우마다 깨우는 신호 (사람의 결정, 멈추기)
    wakes: Mutex<HashMap<i64, Arc<Notify>>>,
    stopping: Mutex<HashSet<i64>>,
}

enum Advance {
    /// 끝: (상태, 이유)
    Done(&'static str, Option<String>),
    /// 방금 단계를 시작했으니 한 번 더 본다
    Again,
    /// 실행이 끝나거나 사람이 결정할 때까지 기다린다
    Wait,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    pub fn new(db: Arc<Db>, runner: Arc<Runner>, jobs_dir: PathBuf, hooks: Hooks) -> Self {
        Self { db, runner, jobs_dir, hooks, wakes: Mutex::new(HashMap::new()), stopping: Mutex::new(HashSet::new()) }
    }

    /// 워크플로우를 뒤에서 돌리기 시작하고 실행 번호를 돌려준다.
    pub fn start(self: &Arc<Self>, flow: Flow) -> Result<i64, String> {
        self.start_as(flow, None, None)
    }

    /// trigger: None 사람 · "schedule" 예약 · "after:<실행 번호>" 연계. upstream: 첫 단계에 붙일 앞 워크플로우의 결과
    pub fn start_as(self: &Arc<Self>, flow: Flow, trigger: Option<&str>, upstream: Option<String>) -> Result<i64, String> {
        let id = self.db.start_flow(&flow, trigger, upstream.as_deref())?;
        let wake = Arc::new(Notify::new());
        lock(&self.wakes).insert(id, wake.clone());
        let me = Arc::clone(self);
        tokio::spawn(async move { me.drive(id, wake).await });
        Ok(id)
    }

    /// 앱을 다시 켰을 때: 도는 중으로 남은 워크플로우를 이어서 몬다. 서버와 함께 꺼진 Job 단계는 멈춤으로 끝나
    /// 그 워크플로우는 끝나고(알림·연계가 돈다), 승인을 기다리던 워크플로우는 그대로 기다린다
    pub fn resume(self: &Arc<Self>) {
        for id in self.db.running_flow_ids() {
            let wake = Arc::new(Notify::new());
            lock(&self.wakes).insert(id, wake.clone());
            let me = Arc::clone(self);
            tokio::spawn(async move { me.drive(id, wake).await });
        }
    }

    /// 승인 칸에 결정을 적고 그 워크플로우를 깨운다. 보기가 있는 승인 칸은 choice 로 고른다
    pub fn decide(&self, id: i64, step: &str, ok: bool, note: Option<String>, choice: Option<String>) -> Result<(), String> {
        self.db.decide(id, step, ok, note.as_deref(), choice.as_deref())?;
        self.wake(id);
        self.count_changed();
        Ok(())
    }

    /// 워크플로우를 멈춘다. 도는 Job 은 끄고, 기다리던 승인은 멈춤, 남은 단계는 건너뜀.
    pub fn stop(&self, id: i64) -> bool {
        if !lock(&self.wakes).contains_key(&id) {
            return false;
        }
        lock(&self.stopping).insert(id);
        self.wake(id);
        true
    }

    fn wake(&self, id: i64) {
        if let Some(w) = lock(&self.wakes).get(&id) {
            w.notify_one();
        }
    }

    fn count_changed(&self) {
        if let Some(hook) = &self.hooks.on_waiting_count {
            hook(self.db.waiting_count());
        }
    }

    async fn drive(self: Arc<Self>, id: i64, wake: Arc<Notify>) {
        // 단계를 시작하기 전에 먼저 듣기 시작해야 끝남 알림을 놓치지 않는다
        let mut done = self.runner.subscribe();
        loop {
            match self.advance(id) {
                Advance::Again => continue,
                Advance::Done(status, reason) => {
                    self.db.finish_flow(id, status, reason.as_deref());
                    self.after_done(id, status, reason.as_deref());
                    break;
                }
                Advance::Wait => tokio::select! {
                    r = done.recv() => if matches!(r, Err(RecvError::Closed)) { break },
                    _ = wake.notified() => {}
                },
            }
        }
        lock(&self.wakes).remove(&id);
        lock(&self.stopping).remove(&id);
        self.count_changed();
    }

    /// 워크플로우가 끝난 뒤: 예약·연계로 시작한 것이 실패했으면 알리고, 이 워크플로우를 after 로 적은 워크플로우들을 시작한다.
    fn after_done(self: &Arc<Self>, id: i64, status: &str, reason: Option<&str>) {
        let Some(fr) = self.db.flow_run(id) else { return };
        let notify = |title: &str, body: &str| {
            if let Some(h) = &self.hooks.on_approval {
                h(title, body);
            }
        };
        if status != "success" && fr.trigger.is_some() {
            let how = if fr.trigger.as_deref() == Some("schedule") { "예약" } else { "연계" };
            notify(&format!("{how}으로 시작한 워크플로우가 {}", if status == "stopped" { "멈췄어요" } else { "실패했어요" }), &format!("{}: {}", fr.flow_name, reason.unwrap_or("")));
            self.count_changed();
        }
        let jobs = job::load_all(&self.jobs_dir).0;
        let (flows, _) = crate::flow::load_all(&self.jobs_dir, &jobs);
        let next: Vec<Flow> =
            flows.into_iter().filter(|f| f.after.as_ref().is_some_and(|a| a.flow == fr.flow_id && a.matches(status))).collect();
        if next.is_empty() {
            return;
        }
        let upstream = self.upstream_summary(id, &fr.flow_name, status, reason);
        for f in next {
            let name = f.name.clone();
            if let Err(e) = self.start_as(f, Some(&format!("after:{id}")), Some(upstream.clone())) {
                notify("이어지는 워크플로우를 시작하지 못했어요", &format!("{name}: {e}"));
            }
        }
    }

    /// 앞 워크플로우의 결과 요약: 끝 단계(다른 단계가 기다리지 않는 Job 단계)들의 마지막 답과 결과물
    fn upstream_summary(&self, id: i64, name: &str, status: &str, reason: Option<&str>) -> String {
        let steps = self.db.flow_steps(id);
        let needed: HashSet<&str> = steps.iter().flat_map(|s| s.needs.iter().map(String::as_str)).collect();
        let st = match status {
            "success" => "성공".to_string(),
            "stopped" => "멈춤".to_string(),
            _ => format!("실패{}", reason.map(|r| format!(": {r}")).unwrap_or_default()),
        };
        let mut lines = vec![format!("[앞 워크플로우 \"{name}\" (실행 #{id}, {st}) 에서 넘어온 것]")];
        for s in steps.iter().filter(|s| s.kind == "job" && !needed.contains(s.step_id.as_str())) {
            let Some(run) = s.run_id.and_then(|r| self.db.get(r)) else { continue };
            if let Some(r) = run.result.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                lines.push(format!("- {}: {}", run.job_name, crate::records::cut(r, 2000)));
            }
            let arts = self.db.artifacts_for_run(run.id);
            if !arts.is_empty() {
                let paths: Vec<String> = arts.iter().map(|a| format!("{}/{}", run.folder, a.path)).collect();
                lines.push(format!("- {} 결과물: {}", run.job_name, paths.join(", ")));
            }
        }
        lines.join("\n")
    }

    fn advance(&self, id: i64) -> Advance {
        let mut steps = self.db.flow_steps(id);

        // 1. 도는 Job 단계: 그 실행이 끝났으면 단계에도 결과를 옮긴다
        let mut synced = false;
        for s in steps.iter().filter(|s| s.status == "running") {
            if let Some(run) = s.run_id.and_then(|r| self.db.get(r)) {
                if run.status != "running" {
                    self.db.set_step(id, &s.step_id, &run.status, None, run.error.as_deref());
                    synced = true;
                }
            }
        }
        if synced {
            steps = self.db.flow_steps(id);
        }
        let running = steps.iter().filter(|s| s.status == "running").count();

        // 2. 멈추라고 했거나 실패한 단계가 있으면 더 시작하지 않고 정리한다
        let stopping = lock(&self.stopping).contains(&id);
        // 실패 갈래(failure·always 선)가 있는 단계의 실패는 그 갈래로 처리되므로 멈추지 않는다
        let handled = |s: &FlowStep| steps.iter().any(|x| x.needs.contains(&s.step_id) && matches!(x.cond(&s.step_id), "failure" | "always"));
        let broken = steps.iter().find(|s| s.status == "stopped" || (s.status == "failed" && !handled(s))).cloned();
        if stopping || broken.is_some() {
            let mut was_waiting = false;
            for s in &steps {
                match s.status.as_str() {
                    "pending" => self.db.set_step(id, &s.step_id, "skipped", None, None),
                    "waiting" => {
                        was_waiting = true;
                        self.db.set_step(id, &s.step_id, if stopping { "stopped" } else { "skipped" }, None, None);
                    }
                    "running" if stopping => {
                        if let Some(r) = s.run_id {
                            self.runner.stop(r);
                        }
                    }
                    _ => {}
                }
            }
            if was_waiting {
                self.count_changed();
            }
            if running > 0 {
                return Advance::Wait; // 도는 Job 이 끝나길 기다린다
            }
            return match broken {
                _ if stopping => Advance::Done("stopped", Some("사람이 멈춤".into())),
                Some(b) => Advance::Done("failed", Some(why(&b))),
                None => Advance::Done("failed", None),
            };
        }

        // 3. 앞 단계들이 다 끝난 단계를 본다: 조건에 맞는 선이 있으면 시작, 고르지 않은 갈래면 건너뜀 (건너뜀은 뒤로 이어서 번진다)
        let mut blocked = false;
        loop {
            let mut skipped = false;
            for s in steps.iter().filter(|s| s.status == "pending" && !s.needs.is_empty()) {
                if edges_of(s, &steps) == Gate::Skip {
                    self.db.set_step(id, &s.step_id, "skipped", None, Some("고르지 않은 갈래"));
                    skipped = true;
                }
            }
            if !skipped {
                break;
            }
            steps = self.db.flow_steps(id);
        }
        let ready: Vec<&FlowStep> = steps.iter().filter(|s| s.status == "pending" && (s.needs.is_empty() || edges_of(s, &steps) == Gate::Go)).collect();
        if !ready.is_empty() {
            let jobs = job::load_all(&self.jobs_dir).0; // 실행할 때마다 파일을 새로 읽는다
            let upstream = self.db.flow_upstream(id);
            let mut progressed = false;
            for s in ready {
                // 같은 Job 이 이미 도는 중(같은 워크플로우의 다른 단계·사람이 돌린 것): 실패시키지 않고 그것이 끝나면 시작한다
                if s.kind != "approve" && s.job_id.as_deref().is_some_and(|j| self.db.job_busy(j)) {
                    blocked = true;
                    continue;
                }
                progressed = true;
                if s.kind == "approve" {
                    self.db.set_step(id, &s.step_id, "waiting", None, None);
                    if let Some(hook) = &self.hooks.on_approval {
                        let name = self.db.flow_run(id).map(|f| f.flow_name).unwrap_or_default();
                        hook("승인을 기다려요", &format!("{name}: {}", s.message.as_deref().unwrap_or("다음으로 넘어갈까요?")));
                    }
                    self.count_changed();
                    continue;
                }
                let job = jobs.iter().find(|j| Some(&j.id) == s.job_id.as_ref()).cloned().map(|j| s.opts.apply(j));
                let started = job.ok_or_else(|| "Job 파일이 없음".to_string()).and_then(|j| {
                    let launch = self.launch_for(s, &steps, &j, upstream.as_deref());
                    self.runner.start_with(j, launch)
                });
                match started {
                    Ok(run_id) => self.db.set_step(id, &s.step_id, "running", Some(run_id), None),
                    Err(e) => self.db.set_step(id, &s.step_id, "failed", None, Some(&e)),
                }
            }
            if progressed {
                return Advance::Again;
            }
        }

        // 4. 다 끝났는지 본다 (건너뛴 갈래·처리된 실패는 끝난 것)
        if steps.iter().all(|s| matches!(s.status.as_str(), "success" | "skipped" | "failed")) {
            return Advance::Done("success", None);
        }
        if blocked {
            return Advance::Wait; // 같은 Job 이 끝나면 (끝남 알림에) 다시 본다
        }
        if running == 0 && !steps.iter().any(|s| s.status == "waiting") {
            return Advance::Done("failed", Some("더 진행할 단계가 없음".into()));
        }
        Advance::Wait
    }

    /// 이 단계를 어떻게 시작할지: 어느 세션을 이을지, 지시문 앞에 무엇을 붙일지.
    fn launch_for(&self, step: &FlowStep, steps: &[FlowStep], job: &Job, upstream: Option<&str>) -> Launch {
        let by_id: HashMap<&str, &FlowStep> = steps.iter().map(|s| (s.step_id.as_str(), s)).collect();
        // 앞 Job 단계들 (needs 순서대로, 승인 칸은 건너서 그 앞으로) 과 지나온 승인 메모
        let mut parents: Vec<&FlowStep> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut queue: Vec<&str> = step.needs.iter().map(String::as_str).collect();
        while !queue.is_empty() {
            let id = queue.remove(0);
            let Some(s) = by_id.get(id).copied() else { continue };
            if !seen.insert(id) {
                continue;
            }
            if s.kind == "approve" {
                if let Some(c) = &s.choice {
                    notes.push(format!("고른 것: {c}"));
                }
                if let Some(n) = &s.note {
                    notes.push(n.clone());
                }
                queue.extend(s.needs.iter().map(String::as_str));
            } else {
                parents.push(s);
            }
        }
        let runs: Vec<_> = parents.iter().filter_map(|p| p.run_id.and_then(|r| self.db.get(r))).collect();
        // 새 대화로 정했거나 이 단계에서 부를 세션을 정했으면 앞 단계 대화를 잇지 않는다 (앞 단계 결과는 지시문 앞에 붙임)
        let fresh = step.context.as_deref() == Some("fresh") || step.opts.session.is_some();
        let pick = if fresh { None } else { runs.iter().position(|r| r.session_id.is_some() && (job.folder.is_empty() || r.folder == job.folder)) };
        let mut lines: Vec<String> = Vec::new();
        for (i, r) in runs.iter().enumerate() {
            if Some(i) != pick {
                if let Some(result) = &r.result {
                    lines.push(format!("- {}: {}", r.job_name, result.trim()));
                }
            }
        }
        for n in notes {
            lines.push(format!("- 사람 메모: {}", n.trim()));
        }
        // 연계로 시작한 워크플로우의 첫 단계: 앞 워크플로우의 결과를 붙인다
        let up = upstream.filter(|_| step.needs.is_empty());
        let mut preface = String::new();
        if let Some(u) = up {
            preface.push_str(u);
            preface.push_str("\n\n");
        }
        if !lines.is_empty() {
            preface.push_str(&format!("[앞 단계에서 넘어온 것]\n{}\n\n", lines.join("\n")));
        }
        Launch {
            resume: pick.and_then(|i| runs[i].session_id.clone()),
            preface: (!preface.is_empty()).then(|| format!("{preface}[이번 일]\n")),
            ..Launch::default()
        }
    }
}

/// 워크플로우가 실패로 끝난 이유 한 줄.
/// 단계 하나로 들어오는 선들을 보고: 아직 기다림 · 시작 · 건너뜀
#[derive(PartialEq)]
enum Gate {
    Wait,
    Go,
    Skip,
}

/// 앞 단계가 모두 끝났을 때(건너뜀 포함) 조건에 안 맞는 선이 하나라도 있거나 맞는 선이 없으면 건너뜀, 맞는 선만 있으면(건너뛴 앞 단계는 빼고) 시작
fn edges_of(s: &FlowStep, steps: &[FlowStep]) -> Gate {
    let mut met = false;
    for need in &s.needs {
        let Some(up) = steps.iter().find(|x| &x.step_id == need) else { return Gate::Skip };
        let cond = s.cond(need);
        let ok = match up.status.as_str() {
            "skipped" => continue,
            "success" => match cond {
                "success" | "always" => true,
                "failure" => false,
                c => up.choice.as_deref() == Some(c),
            },
            "failed" => matches!(cond, "failure" | "always"),
            _ => return Gate::Wait,
        };
        if !ok {
            return Gate::Skip;
        }
        met = true;
    }
    if met { Gate::Go } else { Gate::Skip }
}

fn why(s: &FlowStep) -> String {
    let note = s.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default();
    match (s.kind.as_str(), s.status.as_str()) {
        ("approve", "failed") => format!("승인하지 않음{note}"),
        (_, "stopped") => format!("\"{}\" 단계가 멈춤{note}", s.step_id),
        _ => format!("\"{}\" 단계가 실패함{note}", s.step_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow;
    use std::{sync::atomic::{AtomicUsize, Ordering}, time::Duration};

    /// 가짜 claude: 지시문을 읽고, 진짜처럼 stream-json 첫 줄과 마지막 줄을 낸다. 지시문에 FAIL 이 있으면 오류로 끝난다.
    /// 부를 때마다 받은 옵션과 지시문을 calls/<pid>.log 에 적고, 세션 id 는 부를 때마다 다르다 (s<pid>).
    const FAKE: &str = r#"#!/bin/sh
p=$(cat)
mkdir -p "$(dirname "$0")/calls"
printf 'ARGS %s\nSID s%s\n%s\n' "$*" "$$" "$p" > "$(dirname "$0")/calls/$$.log"
echo '{"type":"system","subtype":"init","session_id":"s'$$'","model":"fake"}'
case "$p" in
  *FAIL*) echo '{"type":"result","subtype":"error","is_error":true,"result":"실패함"}' ;;
  *) echo '{"type":"result","subtype":"success","is_error":false,"result":"했어요","total_cost_usd":0}' ;;
esac
"#;

    struct Bench {
        dir: PathBuf,
        db: Arc<Db>,
        engine: Arc<Engine>,
        approvals: Arc<AtomicUsize>,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn bench(name: &str, flow_toml: &str, fail_job: Option<&str>) -> (Bench, Flow) {
        let dir = std::env::temp_dir().join(format!("fleet-engine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("jobs")).unwrap();
        std::fs::create_dir_all(dir.join("flows")).unwrap();
        let fake = dir.join("fake-claude");
        std::fs::write(&fake, FAKE).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for j in ["a", "b", "c"] {
            let prompt = if Some(j) == fail_job { "FAIL".to_string() } else { format!("{j} 해 줘") };
            std::fs::write(
                dir.join(format!("jobs/{j}.toml")),
                format!("name = \"{j} 일\"\nfolder = \"{}\"\nprompt = \"{prompt}\"\ncheck = \"true\"\n", dir.display()),
            )
            .unwrap();
        }
        std::fs::write(dir.join("flows/f.toml"), flow_toml).unwrap();
        let db = Arc::new(Db::open(&dir.join("fleet.db")).unwrap());
        let runner = Arc::new(Runner::with_claude(db.clone(), dir.clone(), fake.to_string_lossy().into_owned()));
        let approvals = Arc::new(AtomicUsize::new(0));
        let seen = approvals.clone();
        let hooks = Hooks {
            on_approval: Some(Arc::new(move |_, _| {
                seen.fetch_add(1, Ordering::SeqCst);
            })),
            on_waiting_count: None,
            on_session: None,
        };
        let engine = Arc::new(Engine::new(db.clone(), runner, dir.clone(), hooks));
        let (jobs, _) = job::load_all(&dir);
        let (mut flows, problems) = flow::load_all(&dir, &jobs);
        assert!(problems.is_empty(), "{}", problems.iter().map(|p| p.message.as_str()).collect::<Vec<_>>().join(", "));
        let flow = flows.remove(0);
        (Bench { dir, db, engine, approvals }, flow)
    }

    /// 조건이 맞을 때까지 기다린다 (최대 10초).
    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("기다려도 안 됨: {what}");
    }

    fn statuses(db: &Db, id: i64) -> Vec<(String, String)> {
        db.flow_steps(id).into_iter().map(|s| (s.step_id, s.status)).collect()
    }

    const FLOW: &str = r#"
name = "점검"
[[steps]]
job = "a"
[[steps]]
job = "b"
[[steps]]
approve = "갈까요?"
needs = ["a", "b"]
[[steps]]
job = "c"
needs = ["approve"]
"#;

    #[tokio::test]
    async fn chains_the_next_flow_and_passes_results() {
        let (b, flow) = bench("chain", "name = \"앞\"\n[[steps]]\njob = \"a\"\n", None);
        // g: f 가 성공하면, h: f 가 실패하면 (이번에는 안 돎)
        std::fs::write(b.dir.join("flows/g.toml"), "name = \"뒤\"\nafter = \"f\"\n[[steps]]\njob = \"c\"\n").unwrap();
        std::fs::write(b.dir.join("flows/h.toml"), "name = \"실패하면\"\nafter = { flow = \"f\", when = \"failure\" }\n[[steps]]\njob = \"b\"\n").unwrap();
        let id = b.engine.start(flow).unwrap();
        until("뒤 워크플로우가 이어서 돌고 끝남", || b.db.recent_flow_runs(10).iter().any(|r| r.flow_id == "g" && r.status == "success")).await;
        let runs = b.db.recent_flow_runs(10);
        let g = runs.iter().find(|r| r.flow_id == "g").unwrap();
        assert_eq!(g.trigger.as_deref(), Some(format!("after:{id}").as_str()));
        assert!(!runs.iter().any(|r| r.flow_id == "h"), "실패할 때만 잇는 것은 돌지 않는다");
        // 뒤 워크플로우의 첫 단계 지시문 앞에 앞 워크플로우의 결과가 붙는다
        let logs: Vec<String> =
            std::fs::read_dir(b.dir.join("calls")).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        let c = logs.iter().find(|l| l.contains("c 해 줘")).expect("c 단계 호출");
        assert!(c.contains(&format!("[앞 워크플로우 \"앞\" (실행 #{id}, 성공) 에서 넘어온 것]")), "{c}");
        assert!(c.contains("- a 일: 했어요"), "{c}");
        assert!(c.contains("[이번 일]\nc 해 줘"), "{c}");
    }

    #[tokio::test]
    async fn a_scheduled_flow_that_fails_waits_for_me() {
        let (b, flow) = bench("sched-fail", "name = \"밤 점검\"\n[[steps]]\njob = \"a\"\n", Some("a"));
        std::fs::write(b.dir.join("flows/g.toml"), "name = \"실패 정리\"\nafter = { flow = \"f\", when = \"failure\" }\n[[steps]]\njob = \"b\"\n").unwrap();
        let id = b.engine.start_as(flow, Some("schedule"), None).unwrap();
        until("실패 정리가 이어서 끝남", || b.db.recent_flow_runs(10).iter().any(|r| r.flow_id == "g" && r.status != "running")).await;
        assert_eq!(b.db.flow_run(id).unwrap().status, "failed");
        assert_eq!(b.db.failures().len(), 1);
        assert_eq!(b.db.waiting_count(), 1);
        assert_eq!(b.approvals.load(Ordering::SeqCst), 1, "실패 알림");
        assert!(b.db.ack_flow(id));
        assert!(b.db.failures().is_empty());
    }

    #[tokio::test]
    async fn runs_parallel_then_waits_for_approval_then_finishes() {
        let (b, flow) = bench("ok", FLOW, None);
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        let st = statuses(&b.db, id);
        assert_eq!(st[0].1, "success");
        assert_eq!(st[1].1, "success");
        assert_eq!(st[2].1, "waiting");
        assert_eq!(st[3].1, "pending");
        assert_eq!(b.approvals.load(Ordering::SeqCst), 1);
        assert!(b.engine.decide(id, "approve", true, None, None).is_ok());
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        assert_eq!(b.db.flow_run(id).unwrap().status, "success");
        assert!(statuses(&b.db, id).iter().all(|(_, s)| s == "success"));
        // 끝난 뒤에는 결정할 수 없다
        assert!(b.engine.decide(id, "approve", true, None, None).is_err());
    }

    #[tokio::test]
    async fn rejecting_fails_the_flow_and_skips_the_rest() {
        let (b, flow) = bench("reject", FLOW, None);
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        b.engine.decide(id, "approve", false, Some("아직 아님".into()), None).unwrap();
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        let run = b.db.flow_run(id).unwrap();
        assert_eq!(run.status, "failed");
        assert_eq!(run.error.as_deref(), Some("승인하지 않음: 아직 아님"));
        assert_eq!(statuses(&b.db, id)[3].1, "skipped");
    }

    #[tokio::test]
    async fn a_failed_job_stops_the_flow() {
        let (b, flow) = bench("fail", FLOW, Some("a"));
        let id = b.engine.start(flow).unwrap();
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        let run = b.db.flow_run(id).unwrap();
        assert_eq!(run.status, "failed");
        assert!(run.error.unwrap().contains("\"a\" 단계가 실패함"));
        let st = statuses(&b.db, id);
        assert_eq!(st[0].1, "failed");
        assert_eq!(st[1].1, "success"); // 동시에 돌던 b 는 끝까지 돈다
        assert_eq!(st[2].1, "skipped");
        assert_eq!(st[3].1, "skipped");
        assert_eq!(b.approvals.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_failure_branch_handles_the_failure() {
        // a 가 실패하면 b(실패 갈래)만 돌고, c(성공 갈래)는 건너뜀. 둘이 만나는 approve 는 돈다 → 워크플로우는 성공
        const BRANCH: &str = r#"
name = "갈림길"
[[steps]]
job = "a"
[[steps]]
job = "b"
needs = ["a"]
when = { a = "failure" }
[[steps]]
job = "c"
needs = ["a"]
[[steps]]
approve = "어땠나요?"
needs = ["b", "c"]
"#;
        let (b, flow) = bench("branch-fail", BRANCH, Some("a"));
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        let st = statuses(&b.db, id);
        assert_eq!(st[0].1, "failed");
        assert_eq!(st[1].1, "success", "실패 갈래가 돈다");
        assert_eq!(st[2].1, "skipped", "성공 갈래는 건너뜀");
        b.engine.decide(id, "approve", true, None, None).unwrap();
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        assert_eq!(b.db.flow_run(id).unwrap().status, "success");

        // 실패하지 않으면 반대로: b 건너뜀, c 돔
        let (b2, flow2) = bench("branch-ok", BRANCH, None);
        let id2 = b2.engine.start(flow2).unwrap();
        until("승인 대기", || b2.db.waiting().len() == 1).await;
        let st2 = statuses(&b2.db, id2);
        assert_eq!((st2[1].1.as_str(), st2[2].1.as_str()), ("skipped", "success"));
    }

    #[tokio::test]
    async fn approval_choices_pick_a_branch() {
        const CHOICE: &str = r#"
name = "고르기"
[[steps]]
job = "a"
[[steps]]
approve = "어떻게 할까요?"
needs = ["a"]
choices = ["배포", "고쳐 줘", "그만"]
[[steps]]
job = "b"
needs = ["approve"]
when = { approve = "배포" }
[[steps]]
job = "c"
needs = ["approve"]
when = { approve = "고쳐 줘" }
"#;
        let (b, flow) = bench("choice", CHOICE, None);
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        assert!(b.engine.decide(id, "approve", true, None, None).unwrap_err().contains("보기 중 하나"));
        assert!(b.engine.decide(id, "approve", true, None, Some("없는 것".into())).is_err());
        b.engine.decide(id, "approve", true, Some("이걸로".into()), Some("고쳐 줘".into())).unwrap();
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        let st = statuses(&b.db, id);
        assert_eq!((st[2].1.as_str(), st[3].1.as_str()), ("skipped", "success"));
        assert_eq!(b.db.flow_run(id).unwrap().status, "success");
        assert_eq!(b.db.flow_steps(id)[1].choice.as_deref(), Some("고쳐 줘"));
        // 고친 단계 지시문에 고른 보기와 메모가 붙는다
        let (_, _, prompt) = call(&b.dir, "c 해 줘");
        assert!(prompt.contains("고른 것: 고쳐 줘") && prompt.contains("이걸로"), "{prompt}");

        // "그만": 이어지는 단계가 없으면 모두 건너뛰고 성공으로 끝난다
        let (b2, flow2) = bench("choice-stop", CHOICE, None);
        let id2 = b2.engine.start(flow2).unwrap();
        until("승인 대기", || b2.db.waiting().len() == 1).await;
        b2.engine.decide(id2, "approve", true, None, Some("그만".into())).unwrap();
        until("끝", || b2.db.flow_run(id2).unwrap().status != "running").await;
        assert_eq!(b2.db.flow_run(id2).unwrap().status, "success");
        assert_eq!(statuses(&b2.db, id2).iter().filter(|(_, s)| s == "skipped").count(), 2);
    }

    /// 지시문에 `marker` 가 든 호출 하나: (옵션, 그 호출의 세션 id, 지시문).
    /// 동시에 도는 단계끼리 줄이 섞이지 않게 호출마다 calls/<pid>.log 파일 하나다.
    fn call(dir: &std::path::Path, marker: &str) -> (String, String, String) {
        for entry in std::fs::read_dir(dir.join("calls")).unwrap().flatten() {
            let text = std::fs::read_to_string(entry.path()).unwrap();
            if text.contains(marker) {
                let mut lines = text.lines();
                let args = lines.next().unwrap_or("").trim_start_matches("ARGS ").to_string();
                let sid = lines.next().unwrap_or("").trim_start_matches("SID ").to_string();
                return (args, sid, lines.collect::<Vec<_>>().join("\n"));
            }
        }
        panic!("{marker} 호출이 없음");
    }

    #[tokio::test]
    async fn continues_the_first_parent_session_and_passes_the_rest() {
        let (b, flow) = bench("session", FLOW, None);
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        b.engine.decide(id, "approve", true, Some("좋아요".into()), None).unwrap();
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        assert_eq!(b.db.flow_run(id).unwrap().status, "success");
        let (a_args, a_sid, _) = call(&b.dir, "a 해 줘");
        assert!(!a_args.contains("--resume"), "첫 단계는 새 대화: {a_args}");
        let (c_args, _, c_prompt) = call(&b.dir, "c 해 줘");
        // c 는 승인 칸을 건너 첫 번째 앞 단계 a 의 대화를 복사해 잇는다
        assert!(c_args.contains(&format!("--resume {a_sid} --fork-session")), "{c_args}");
        // b 의 답과 승인 메모는 지시문 앞에 붙는다
        assert!(c_prompt.starts_with("[앞 단계에서 넘어온 것]"), "{c_prompt}");
        assert!(c_prompt.contains("- b 일: 했어요"), "{c_prompt}");
        assert!(c_prompt.contains("- 사람 메모: 좋아요"), "{c_prompt}");
        assert!(!c_prompt.contains("- a 일:"), "이어 간 대화의 답은 다시 붙이지 않음: {c_prompt}");
        assert!(c_prompt.ends_with("c 해 줘"), "{c_prompt}");
        let steps = b.db.flow_steps(id);
        let c_run = b.db.get(steps[3].run_id.unwrap()).unwrap();
        assert_eq!(c_run.resumed_from.as_deref(), Some(a_sid.as_str()));
    }

    #[tokio::test]
    async fn fresh_context_starts_a_new_conversation() {
        let flow = FLOW.replace("job = \"c\"", "job = \"c\"\ncontext = \"fresh\"");
        let (b, flow) = bench("fresh", &flow, None);
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        b.engine.decide(id, "approve", true, None, None).unwrap();
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        let (c_args, _, c_prompt) = call(&b.dir, "c 해 줘");
        assert!(!c_args.contains("--resume"), "{c_args}");
        assert!(c_prompt.contains("- a 일: 했어요") && c_prompt.contains("- b 일: 했어요"), "{c_prompt}");
    }

    #[tokio::test]
    async fn stopping_while_waiting() {
        let (b, flow) = bench("stop", FLOW, None);
        let id = b.engine.start(flow).unwrap();
        until("승인 대기", || b.db.waiting().len() == 1).await;
        assert!(b.engine.stop(id));
        until("끝", || b.db.flow_run(id).unwrap().status != "running").await;
        assert_eq!(b.db.flow_run(id).unwrap().status, "stopped");
        let st = statuses(&b.db, id);
        assert_eq!(st[2].1, "stopped");
        assert_eq!(st[3].1, "skipped");
        assert!(b.db.waiting().is_empty());
        assert!(!b.engine.stop(id));
    }
}
