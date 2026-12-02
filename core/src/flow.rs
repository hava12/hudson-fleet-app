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
//! Job 단계는 앞 단계의 대화(세션)를 이어서 시작한다. 새 대화로 시작하려면 `context = "fresh"`.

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
    #[serde(default)]
    steps: Vec<StepFile>,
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
}

#[derive(Clone, Serialize)]
pub struct Flow {
    pub id: String,
    pub file: String,
    pub name: String,
    pub steps: Vec<Step>,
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
            Ok((name, steps)) => flows.push(Flow { id, file: path.to_string_lossy().into_owned(), name, steps }),
            Err(message) => problems.push(Problem { file: shown(jobs_dir, &path), message }),
        }
    }
    (flows, problems)
}

fn parse(text: &str, known: &HashSet<&str>) -> Result<(String, Vec<Step>), String> {
    let f: FlowFile = toml::from_str(text).map_err(|e| e.to_string())?;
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
        steps.push(Step { id: s.id.unwrap_or(default_id), kind, job: s.job, message: s.approve, needs: s.needs, context });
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
    }
    check_cycle(&steps)?;
    Ok((f.name, steps))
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
        let (name, steps) = parse(text, &known()).unwrap();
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
        ];
        for (text, want) in bad {
            let err = parse(text, &known()).err().unwrap_or_default();
            assert!(err.contains(want), "{want:?} 를 기대했는데 {err:?}");
        }
    }
}
