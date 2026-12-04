//! Flow(워크플로우) 파일 읽기. `<jobs 폴더>/flows/` 아래 `*.toml` 하나가 DAG 하나다.
//!
//! ```toml
//! name = "배포 전 점검"
//!
//! [[steps]]
//! job = "oksanggo/test-fix"        # id 를 안 적으면 Job id 가 단계 id
//!
//! [[steps]]
//! id = "approve"
//! approve = "배포해도 될까요?"      # 승인 칸: 사람이 승인해야 다음으로
//! needs = ["oksanggo/test-fix"]
//! ```
//!
//! 단계마다 `job` 이나 `approve` 중 하나를 적고, `needs` 에 먼저 끝나야 할 단계 id 를 적는다.
//!
//! 갈림길: `needs` 의 앞 단계마다 언제 이 단계로 올지 `when` 에 적는다 (안 적으면 "success").
//! - `"success"` 앞 단계가 성공하면 · `"failure"` 실패하면(승인 칸이면 거절하면) · `"always"` 끝나면
//! - 승인 칸에 `choices = ["배포", "고쳐 줘", "그만"]` 을 적으면 사람이 그중 하나를 누르고, 그 보기 이름을 `when` 에 적은 단계만 돈다
//!
//! ```toml
//! [[steps]]
//! job = "fix"
//! needs = ["test"]
//! when = { test = "failure" }      # 테스트가 실패하면 고치기
//! ```
//!
//! 고르지 않은 갈래의 단계는 "건너뜀"(실패 아님). 여러 갈래가 다시 만나는 단계는 앞 단계가 모두 끝났고(건너뜀 포함)
//! 하나 이상이 조건에 맞으면 돈다. 실패한 단계에서 나가는 "failure"·"always" 선이 있으면 그 실패는 워크플로우를 멈추지 않는다.
//!
//! Job 단계는 앞 단계의 대화(세션)를 이어서 시작한다. 새 대화로 시작하려면 `context = "fresh"`.
//!
//! 예약과 연계 (파일 맨 위에):
//! - `schedule = "매일 02:00"`: 그 시각에 앱이 돌린다 (schedule.rs 의 적는 법).
//! - `after = "밤마다 점검"`: 그 워크플로우가 성공하면 이어서 시작한다. 실패했을 때는 `after = { flow = "…", when = "failure" }`,
//!   늘 이으려면 `when = "always"`. 이어진 워크플로우의 첫 단계 지시문 앞에는 앞 워크플로우의 마지막 답과 결과물이 붙는다.

use crate::job::{Job, Problem, shown, toml_files};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FlowFile {
    name: String,
    schedule: Option<String>,
    after: Option<AfterFile>,
    #[serde(default)]
    steps: Vec<StepFile>,
}

/// `after = "id"` 또는 `after = { flow = "id", when = "failure" }`
#[derive(Deserialize)]
#[serde(untagged)]
enum AfterFile {
    Name(String),
    Table(AfterTable),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AfterTable {
    flow: String,
    when: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepFile {
    id: Option<String>,
    job: Option<String>,
    approve: Option<String>,
    #[serde(default)]
    needs: Vec<String>,
    context: Option<String>,
    session: Option<String>,
    folder: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    /// 그래프 편집 화면에서 둔 상자 자리 [x, y] (실행과는 상관없음)
    pos: Option<[i32; 2]>,
    /// 앞 단계 id → 언제 이 단계로 오나 (success · failure · always · 승인 칸의 보기 이름)
    #[serde(default)]
    when: std::collections::BTreeMap<String, String>,
    /// 승인 칸의 보기 버튼 (적으면 승인·거절 대신 이것 중 하나를 누른다)
    #[serde(default)]
    choices: Vec<String>,
}

/// 이 단계에서만 Job 설정 대신 쓸 값. 비어 있으면 Job 설정대로
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StepOpts {
    /// 부를 Claude Code 세션 id. "none" 이면 Job 에 적힌 세션도 부르지 않고 새로
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 세션이 없을 때(새로 시작할 때) 일할 폴더·모델·effort
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl StepOpts {
    pub fn is_empty(&self) -> bool {
        self == &StepOpts::default()
    }

    /// Job 설정 위에 이 단계의 값을 얹는다
    pub fn apply(&self, mut job: Job) -> Job {
        match self.session.as_deref() {
            Some("none") => job.session = None,
            Some(s) => job.session = Some(s.to_string()),
            None => {}
        }
        if let Some(d) = &self.folder {
            job.folder = crate::job::expand(d).to_string_lossy().into_owned();
        }
        if let Some(m) = &self.model {
            job.model = Some(m.clone());
        }
        if let Some(e) = &self.effort {
            job.effort = Some(e.clone());
        }
        job
    }
}

#[derive(Clone, Serialize)]
pub struct Flow {
    pub id: String,
    pub file: String,
    pub name: String,
    pub steps: Vec<Step>,
    /// 예약 ("매일 02:00" 처럼)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// 앞 워크플로우가 끝나면 이어서 시작
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<After>,
}

/// 연계: 앞 워크플로우(flow, 파일 id)가 when(success·failure·always)으로 끝나면 시작
#[derive(Clone, Serialize)]
pub struct After {
    pub flow: String,
    pub when: String,
}

impl After {
    /// 앞 워크플로우가 이 상태로 끝났을 때 이어야 하나
    pub fn matches(&self, status: &str) -> bool {
        match self.when.as_str() {
            "always" => true,
            "failure" => status != "success",
            _ => status == "success",
        }
    }
}

/// 파일에서 읽은 것 (이름, 단계, 예약, 연계)
struct Parsed {
    name: String,
    steps: Vec<Step>,
    schedule: Option<String>,
    after: Option<After>,
}

#[derive(Clone, Serialize)]
pub struct Step {
    pub id: String,
    /// job · approve
    pub kind: &'static str,
    pub job: Option<String>,
    /// 승인 칸에 보일 질문
    pub message: Option<String>,
    pub needs: Vec<String>,
    /// None 이면 앞 단계 대화를 이어 감, "fresh" 면 새 대화
    pub context: Option<String>,
    /// 이 단계에서만 Job 설정 대신 쓸 부를 세션·폴더·모델·effort
    #[serde(flatten)]
    pub opts: StepOpts,
    /// 그래프 편집 화면의 상자 자리 [x, y]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<[i32; 2]>,
    /// 앞 단계 id → 언제 이 단계로 오나 (failure · always · 승인 칸의 보기 이름. 적지 않은 앞 단계는 success)
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub when: std::collections::BTreeMap<String, String>,
    /// 승인 칸의 보기 버튼
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

impl Step {
    /// 앞 단계 `need` 에서 이 단계로 오는 조건 (적지 않았으면 success)
    pub fn cond(&self, need: &str) -> &str {
        self.when.get(need).map(String::as_str).unwrap_or("success")
    }
}

/// flows/ 아래 Flow 파일을 모두 읽는다. Job 이름은 jobs 에서 찾는다.
pub fn load_all(jobs_dir: &Path, jobs: &[Job]) -> (Vec<Flow>, Vec<Problem>) {
    let known: HashSet<&str> = jobs.iter().map(|j| j.id.as_str()).collect();
    let mut flows = Vec::new();
    let mut problems = Vec::new();
    for (path, id) in toml_files(&jobs_dir.join("flows")) {
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| format!("읽지 못함: {e}"))
            .and_then(|text| parse(&text, &known));
        match parsed {
            Ok(p) => flows.push(Flow {
                id,
                file: path.to_string_lossy().into_owned(),
                name: p.name,
                steps: p.steps,
                schedule: p.schedule,
                after: p.after,
            }),
            Err(message) => problems.push(Problem { file: shown(jobs_dir, &path), message }),
        }
    }
    check_links(jobs_dir, &mut flows, &mut problems);
    (flows, problems)
}

/// 연계를 확인한다: after 에 적은 워크플로우가 있어야 하고, 서로를 잇는 고리가 없어야 한다. 문제가 있는 것은 목록에서 빼고 이유를 남긴다.
fn check_links(jobs_dir: &Path, flows: &mut Vec<Flow>, problems: &mut Vec<Problem>) {
    let ids: HashSet<String> = flows.iter().map(|f| f.id.clone()).collect();
    let next: HashMap<String, String> =
        flows.iter().filter_map(|f| f.after.as_ref().map(|a| (f.id.clone(), a.flow.clone()))).collect();
    let mut bad: HashMap<String, String> = HashMap::new();
    for f in flows.iter() {
        let Some(a) = &f.after else { continue };
        if a.flow == f.id {
            bad.insert(f.id.clone(), "after 에 자기 자신을 적음".into());
        } else if !ids.contains(&a.flow) {
            bad.insert(f.id.clone(), format!("after 에 적은 워크플로우 \"{}\" 가 flows/ 에 없음 (파일 이름에서 .toml 을 뺀 id 로 적어요)", a.flow));
        } else {
            // 앞으로 따라가다 자기에게 돌아오면 고리
            let mut cur = a.flow.clone();
            for _ in 0..ids.len() {
                if cur == f.id {
                    bad.insert(f.id.clone(), "after 로 이어진 워크플로우들이 서로를 기다려 끝나지 않음".into());
                    break;
                }
                match next.get(&cur) {
                    Some(n) => cur = n.clone(),
                    None => break,
                }
            }
        }
    }
    flows.retain(|f| match bad.get(&f.id) {
        Some(msg) => {
            problems.push(Problem { file: shown(jobs_dir, Path::new(&f.file)), message: msg.clone() });
            false
        }
        None => true,
    });
}

/// Flow 파일 글을 같은 규칙으로 검사한다 (화면에서 저장하기 전에). 단계 수를 돌려준다
pub(crate) fn check_text(text: &str, known: &HashSet<&str>) -> Result<usize, String> {
    parse(text, known).map(|p| p.steps.len())
}

fn parse(text: &str, known: &HashSet<&str>) -> Result<Parsed, String> {
    let f: FlowFile = toml::from_str(text).map_err(|e| e.to_string())?;
    let schedule = f.schedule.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(s) = &schedule {
        crate::schedule::parse(s)?;
    }
    let after = match f.after {
        None => None,
        Some(AfterFile::Name(flow)) => Some(After { flow: flow.trim().to_string(), when: "success".into() }),
        Some(AfterFile::Table(t)) => {
            let when = t.when.unwrap_or_else(|| "success".into());
            if !["success", "failure", "always"].contains(&when.as_str()) {
                return Err(format!("after 의 when \"{when}\" 은 모름. \"success\", \"failure\", \"always\" 중 하나로 적어요"));
            }
            Some(After { flow: t.flow.trim().to_string(), when })
        }
    };
    if f.steps.is_empty() {
        return Err("steps 가 비어 있음. [[steps]] 를 하나 이상 적어요".into());
    }
    let mut steps = Vec::new();
    for (i, s) in f.steps.into_iter().enumerate() {
        let n = i + 1;
        let (kind, default_id) = match (&s.job, &s.approve) {
            (Some(job), None) => ("job", job.clone()),
            (None, Some(_)) => ("approve", "approve".to_string()),
            _ => return Err(format!("{n}번째 단계: job 이나 approve 중 하나만 적어요")),
        };
        if let Some(job) = &s.job {
            if !known.contains(job.as_str()) {
                return Err(format!("{n}번째 단계: Job \"{job}\" 이 jobs/ 에 없음"));
            }
        }
        let context = match s.context.as_deref() {
            None | Some("session") => None,
            Some("fresh") if kind == "job" => Some("fresh".to_string()),
            Some("fresh") => return Err(format!("{n}번째 단계: context 는 Job 단계에만 적어요")),
            Some(other) => return Err(format!("{n}번째 단계: context \"{other}\" 은 모름. \"session\" 이나 \"fresh\" 로 적어요")),
        };
        let clean = |v: Option<String>| v.map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
        let opts = StepOpts { session: clean(s.session), folder: clean(s.folder), model: clean(s.model), effort: clean(s.effort) };
        if !opts.is_empty() && kind != "job" {
            return Err(format!("{n}번째 단계: session·folder·model·effort 는 Job 단계에만 적어요"));
        }
        if let Some(x) = opts.session.as_deref().filter(|x| *x != "none" && !crate::records::valid_sid(x)) {
            return Err(format!("{n}번째 단계: session \"{x}\" 은 Claude Code 세션 id 모양이 아니에요 (부르지 않으려면 \"none\")"));
        }
        if let Some(e) = opts.effort.as_deref().filter(|e| !crate::job::EFFORTS.contains(e)) {
            return Err(format!("{n}번째 단계: effort \"{e}\" 은 없어요. {} 중 하나로 적어요", crate::job::EFFORTS.join(", ")));
        }
        let choices: Vec<String> = s.choices.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        if !choices.is_empty() {
            if kind != "approve" {
                return Err(format!("{n}번째 단계: choices 는 승인 칸에만 적어요"));
            }
            if choices.len() < 2 || choices.len() > 6 {
                return Err(format!("{n}번째 단계: 보기(choices)는 2~6개로 적어요"));
            }
            let uniq: HashSet<&str> = choices.iter().map(String::as_str).collect();
            if uniq.len() != choices.len() {
                return Err(format!("{n}번째 단계: 보기(choices)에 같은 이름이 두 번 있어요"));
            }
            if let Some(c) = choices.iter().find(|c| c.chars().count() > 20 || ["success", "failure", "always"].contains(&c.as_str())) {
                return Err(format!("{n}번째 단계: 보기 \"{c}\" 는 20자 안으로, success·failure·always 가 아닌 이름으로 적어요"));
            }
        }
        // 기본값(success)은 적지 않은 것과 같다
        let when = s.when.into_iter().map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(_, v)| v != "success" && !v.is_empty()).collect();
        steps.push(Step { id: s.id.unwrap_or(default_id), kind, job: s.job, message: s.approve, needs: s.needs, context, opts, pos: s.pos, when, choices });
    }
    let mut seen = HashSet::new();
    for s in &steps {
        if !seen.insert(s.id.as_str()) {
            return Err(format!("단계 id \"{}\" 가 두 번 나옴. id 를 따로 적어 구분해요", s.id));
        }
    }
    for s in &steps {
        for need in &s.needs {
            if need == &s.id {
                return Err(format!("단계 \"{}\" 가 자기 자신을 needs 에 적음", s.id));
            }
            if !seen.contains(need.as_str()) {
                return Err(format!("단계 \"{}\" 의 needs 에 없는 단계 \"{need}\"", s.id));
            }
        }
        // 갈림길 조건: 앞 단계로 적은 것에만, 아는 조건이나 그 승인 칸의 보기 이름으로
        for (need, cond) in &s.when {
            if !s.needs.contains(need) {
                return Err(format!("단계 \"{}\" 의 when 에 적은 \"{need}\" 가 needs 에 없어요", s.id));
            }
            let up = steps.iter().find(|x| &x.id == need).expect("needs 에 있는 단계");
            let ok = match cond.as_str() {
                "always" => true,
                "failure" if !up.choices.is_empty() => {
                    return Err(format!("단계 \"{}\": 보기가 있는 승인 칸 \"{need}\" 에는 실패(거절) 갈래가 없어요. 보기 이름으로 적어요", s.id));
                }
                "failure" => true,
                c => up.choices.iter().any(|x| x == c),
            };
            if !ok {
                let hint = if up.choices.is_empty() { "\"success\", \"failure\", \"always\"".to_string() } else { format!("\"always\" 나 보기 {}", up.choices.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ")) };
                return Err(format!("단계 \"{}\" 의 when 에 적은 \"{cond}\" 은 모르는 조건이에요. {hint} 중 하나로 적어요", s.id));
            }
        }
    }
    check_cycle(&steps)?;
    Ok(Parsed { name: f.name, steps, schedule, after })
}

/// 서로를 기다려 끝나지 않는 단계가 있는지 본다 (앞 단계가 없는 것부터 지워 나가서 남는 것).
fn check_cycle(steps: &[Step]) -> Result<(), String> {
    let mut left: HashMap<&str, HashSet<&str>> =
        steps.iter().map(|s| (s.id.as_str(), s.needs.iter().map(String::as_str).collect())).collect();
    loop {
        let ready: Vec<&str> = left.iter().filter(|(_, needs)| needs.is_empty()).map(|(id, _)| *id).collect();
        if ready.is_empty() {
            break;
        }
        for id in &ready {
            left.remove(id);
        }
        for needs in left.values_mut() {
            for id in &ready {
                needs.remove(id);
            }
        }
    }
    if left.is_empty() {
        return Ok(());
    }
    let mut stuck: Vec<&str> = left.keys().copied().collect();
    stuck.sort();
    Err(format!("단계들이 서로를 기다려 끝나지 않음: {}", stuck.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> HashSet<&'static str> {
        ["a", "b", "c"].into_iter().collect()
    }

    #[test]
    fn reads_step_overrides_and_applies_them_over_the_job() {
        let text = "name = \"f\"\n[[steps]]\njob = \"a\"\nsession = \"2f5f59f1-1272-471a-8988-e5a07524cc80\"\nmodel = \"opus\"\n[[steps]]\njob = \"b\"\nneeds = [\"a\"]\nsession = \"none\"\nfolder = \"/tmp\"\neffort = \"max\"\n";
        let p = parse(text, &known()).unwrap();
        assert_eq!(p.steps[0].opts.session.as_deref(), Some("2f5f59f1-1272-471a-8988-e5a07524cc80"));
        assert_eq!(p.steps[1].opts.session.as_deref(), Some("none"));
        let job = Job {
            id: "a".into(), file: String::new(), name: "a".into(), folder: "/w".into(), prompt: "p".into(), check: None, tools: vec![], deny: vec![],
            model: Some("haiku".into()), effort: Some("low".into()), session: Some("11111111-1111-4111-8111-111111111111".into()),
            timeout_secs: 60, retry: 0, artifacts: vec![], schedule: None,
        };
        let j = p.steps[0].opts.apply(job.clone());
        assert_eq!((j.session.as_deref(), j.model.as_deref(), j.effort.as_deref(), j.folder.as_str()), (Some("2f5f59f1-1272-471a-8988-e5a07524cc80"), Some("opus"), Some("low"), "/w"));
        let j = p.steps[1].opts.apply(job.clone());
        assert_eq!((j.session.as_deref(), j.model.as_deref(), j.effort.as_deref(), j.folder.as_str()), (None, Some("haiku"), Some("max"), "/tmp"));
        assert_eq!(StepOpts::default().apply(job.clone()).session, job.session);
        // 승인 칸에는 못 적고, 세션 id·effort 모양을 본다
        assert!(parse("name = \"f\"\n[[steps]]\napprove = \"ok?\"\nmodel = \"opus\"\n", &known()).is_err());
        assert!(parse("name = \"f\"\n[[steps]]\njob = \"a\"\nsession = \"x/y\"\n", &known()).err().unwrap().contains("session"));
        assert!(parse("name = \"f\"\n[[steps]]\njob = \"a\"\neffort = \"turbo\"\n", &known()).err().unwrap().contains("effort"));
    }

    #[test]
    fn parses_parallel_with_approval() {
        let text = r#"
name = "점검"
[[steps]]
job = "a"
[[steps]]
job = "b"
[[steps]]
approve = "갈까요?"
needs = ["a", "b"]
[[steps]]
id = "deploy"
job = "c"
needs = ["approve"]
"#;
        let p = parse(text, &known()).unwrap();
        let (name, steps) = (p.name, p.steps);
        assert_eq!(name, "점검");
        let ids: Vec<_> = steps.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "approve", "deploy"]);
        assert_eq!(steps[2].kind, "approve");
        assert_eq!(steps[2].message.as_deref(), Some("갈까요?"));
    }

    #[test]
    fn rejects_bad_flows() {
        let bad = [
            ("name = \"x\"\n", "비어 있음"),
            ("name = \"x\"\n[[steps]]\njob = \"zzz\"\n", "jobs/ 에 없음"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\napprove = \"?\"\n", "하나만"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\n[[steps]]\njob = \"a\"\n", "두 번"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\nneeds = [\"nope\"]\n", "없는 단계"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\nneeds = [\"a\"]\n", "자기 자신"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\nneeds = [\"b\"]\n[[steps]]\njob = \"b\"\nneeds = [\"a\"]\n", "서로를 기다려"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\nneed = [\"b\"]\n", "unknown field"),
            ("name = \"x\"\n[[steps]]\njob = \"a\"\ncontext = \"keep\"\n", "모름"),
            ("name = \"x\"\n[[steps]]\napprove = \"?\"\ncontext = \"fresh\"\n", "Job 단계에만"),
            ("name = \"x\"\nschedule = \"아무 때나\"\n[[steps]]\njob = \"a\"\n", "예약"),
            ("name = \"x\"\nafter = { flow = \"y\", when = \"later\" }\n[[steps]]\njob = \"a\"\n", "when"),
        ];
        for (text, want) in bad {
            let err = parse(text, &known()).err().unwrap_or_default();
            assert!(err.contains(want), "{want:?} 를 기대했는데 {err:?}");
        }
    }

    #[test]
    fn reads_schedule_and_links() {
        let dir = std::env::temp_dir().join(format!("fleet-flow-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("flows")).unwrap();
        let w = |n: &str, t: &str| std::fs::write(dir.join(format!("flows/{n}.toml")), t).unwrap();
        w("nightly", "name = \"밤\"\nschedule = \"매일 02:00\"\n[[steps]]\njob = \"a\"\n");
        w("report", "name = \"정리\"\nafter = \"nightly\"\n[[steps]]\njob = \"b\"\n");
        w("onfail", "name = \"실패\"\nafter = { flow = \"nightly\", when = \"failure\" }\n[[steps]]\njob = \"b\"\n");
        w("lost", "name = \"잃음\"\nafter = \"nope\"\n[[steps]]\njob = \"a\"\n");
        w("x1", "name = \"고리1\"\nafter = \"x2\"\n[[steps]]\njob = \"a\"\n");
        w("x2", "name = \"고리2\"\nafter = \"x1\"\n[[steps]]\njob = \"a\"\n");
        let jobs: Vec<Job> = Vec::new();
        let _ = jobs;
        let known = known();
        let (mut flows, mut problems) = (Vec::new(), Vec::new());
        for (path, id) in toml_files(&dir.join("flows")) {
            let p = parse(&std::fs::read_to_string(&path).unwrap(), &known).unwrap();
            flows.push(Flow { id, file: path.to_string_lossy().into_owned(), name: p.name, steps: p.steps, schedule: p.schedule, after: p.after });
        }
        check_links(&dir, &mut flows, &mut problems);
        let ids: Vec<&str> = flows.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["nightly", "onfail", "report"]);
        assert_eq!(flows[0].schedule.as_deref(), Some("매일 02:00"));
        let onfail = flows[1].after.as_ref().unwrap();
        assert!(onfail.matches("failed") && onfail.matches("stopped") && !onfail.matches("success"));
        assert!(flows[2].after.as_ref().unwrap().matches("success"));
        let msgs: Vec<&str> = problems.iter().map(|p| p.message.as_str()).collect();
        assert_eq!(msgs.iter().filter(|m| m.contains("서로를 기다려")).count(), 2, "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("\"nope\" 가 flows/ 에 없음")), "{msgs:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
