//! 화면에서 Job·워크플로우를 만들고 고치기.
//!
//! 받은 값을 파일과 같은 규칙(job::parse_job, flow::check_text)으로 검사한 뒤 TOML 파일로 쓴다.
//! 파일 맨 위의 `#` 설명 줄은 남기고(손으로 적은 설명을 지우지 않게), 나머지는 화면 값으로 다시 쓴다.
//! 반쯤 쓴 파일이 남지 않게 임시 파일에 쓰고 바꿔 끼운다.

use crate::{
    flow::{self, Flow},
    job::{self, Job},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Job 파일에 적는 값 (화면의 Job 편집 칸과 같다)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobForm {
    pub name: String,
    /// 부를 세션이 있으면 비워도 된다 (파일에 적지 않음)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<String>,
    /// 부를 Claude Code 세션 id (대화 기록이 있으면 그 대화를 복사해 이어 감)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 새로 시작할 때 쓸 모델·effort
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retry: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
}

/// 워크플로우 파일에 적는 값 (그래프 편집 화면과 같다)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowForm {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "after_any")]
    pub after: Option<AfterForm>,
    #[serde(default)]
    pub steps: Vec<StepForm>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AfterForm {
    pub flow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

/// `after = "id"` 와 `after = { flow, when }` 둘 다 읽는다
fn after_any<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<AfterForm>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Any {
        Name(String),
        Table(AfterForm),
    }
    Ok(Option::<Any>::deserialize(d)?.map(|a| match a {
        Any::Name(flow) => AfterForm { flow, when: None },
        Any::Table(t) => t,
    }))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepForm {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// 이 단계에서만 Job 설정 대신: 부를 세션(세션 id, "none" 이면 부르지 않음)·세션이 없을 때 폴더·모델·effort
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[i32; 2]>,
    /// 승인 칸의 보기 버튼 (적으면 승인·거절 대신)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// 앞 단계 id → 언제 이 단계로 오나 (failure · always · 보기 이름). 표라서 맨 끝에 둔다 (TOML 은 값 다음에 표)
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub when: std::collections::BTreeMap<String, String>,
}

/// 빈 글은 None, 앞뒤 빈칸은 뺀다
fn tidy(v: &mut Option<String>) {
    *v = v.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
}
fn tidy_list(v: &mut Vec<String>) {
    *v = v.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
}

/// 파일 id (jobs/ 나 flows/ 아래 경로에서 .toml 을 뺀 것): 글자·숫자·`- _ .`, 폴더는 `/`
fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 120
        && id.split('/').all(|p| !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    if ok { Ok(()) } else { Err(format!("파일 이름 \"{id}\" 은 쓸 수 없어요. 영문·숫자·- _ . 로, 폴더는 / 로 적어요")) }
}

/// 이름에서 파일 id 를 만든다 (영문·숫자만 남기고, 없으면 기본 이름). 이미 있으면 -2, -3 … 을 붙인다
fn new_id(dir: &Path, name: &str, fallback: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').chars().take(40).collect::<String>();
    let base = if slug.is_empty() { fallback.to_string() } else { slug };
    let mut id = base.clone();
    let mut n = 2;
    while dir.join(format!("{id}.toml")).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// 파일 맨 위의 설명 줄(# 로 시작하는 줄과 그 사이 빈 줄)
fn header(path: &Path, default: &str) -> String {
    let Ok(text) = std::fs::read_to_string(path) else { return format!("# {default}\n") };
    let lines: Vec<&str> = text.lines().take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('#')).collect();
    let kept: Vec<&str> = lines.iter().rev().skip_while(|l| l.trim().is_empty()).collect::<Vec<_>>().into_iter().rev().copied().collect();
    if kept.is_empty() { String::new() } else { format!("{}\n", kept.join("\n")) }
}

/// 줄마다 하나씩 적힌 짧은 목록(글자·숫자만)을 한 줄로 모은다: `pos = [\n    60,\n    60,\n]` → `pos = [60, 60]`
fn compact_arrays(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    // 여러 줄 글(""" … """, \'\'\' … \'\'\') 안은 그대로 둔다 (지시문에 코드가 있어도 바뀌지 않게)
    let mut in_str = false;
    while i < lines.len() {
        let line = lines[i];
        let quotes = line.matches("\"\"\"").count() + line.matches("\'\'\'").count();
        if in_str || quotes % 2 == 1 {
            if quotes % 2 == 1 {
                in_str = !in_str;
            }
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if line.trim_end().ends_with("= [") {
            let mut items = Vec::new();
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim() != "]" {
                items.push(lines[j].trim().trim_end_matches(',').to_string());
                j += 1;
            }
            let simple = j < lines.len() && items.iter().all(|x| !x.is_empty() && !x.contains(['[', '{', '\n']));
            let joined = format!("{} {}]", line.trim_end(), items.join(", ")).replacen("= [ ", "= [", 1);
            if simple && joined.len() <= 110 {
                out.push(joined);
                i = j + 1;
                continue;
            }
        }
        out.push(line.to_string());
        i += 1;
    }
    let mut t = out.join("\n");
    t.push('\n');
    t
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("폴더를 만들지 못했어요: {e}"))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("파일을 쓰지 못했어요: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("파일을 쓰지 못했어요: {e}"))
}

fn job_path(jobs_dir: &Path, id: &str) -> PathBuf {
    jobs_dir.join("jobs").join(format!("{id}.toml"))
}
fn flow_path(jobs_dir: &Path, id: &str) -> PathBuf {
    jobs_dir.join("flows").join(format!("{id}.toml"))
}

/// Job 파일을 편집 칸 값으로 읽는다 (폴더·시간 제한은 적힌 그대로)
pub fn read_job(jobs_dir: &Path, id: &str) -> Result<JobForm, String> {
    check_id(id)?;
    let text = std::fs::read_to_string(job_path(jobs_dir, id)).map_err(|_| format!("Job \"{id}\" 파일이 없어요"))?;
    toml::from_str(&text).map_err(|e| format!("Job \"{id}\" 파일을 읽지 못했어요: {e}"))
}

/// Job 을 검사하고 저장한다. id 가 없으면 새 Job (이름에서 파일 이름을 만든다) → 저장한 id
pub fn save_job(jobs_dir: &Path, id: Option<&str>, mut f: JobForm) -> Result<String, String> {
    f.name = f.name.trim().to_string();
    f.folder = f.folder.trim().to_string();
    f.prompt = f.prompt.trim().to_string();
    for v in [&mut f.check, &mut f.session, &mut f.model, &mut f.effort, &mut f.timeout, &mut f.schedule] {
        tidy(v);
    }
    for v in [&mut f.tools, &mut f.deny, &mut f.artifacts] {
        tidy_list(v);
    }
    if f.name.is_empty() {
        return Err("이름을 적어 주세요".into());
    }
    if f.folder.is_empty() && f.session.is_none() {
        return Err("일할 폴더를 골라 주세요 (부를 세션을 고르면 비워 둬도 돼요)".into());
    }
    if !f.folder.is_empty() && !job::expand(&f.folder).is_dir() {
        return Err(format!("폴더가 없어요: {}", f.folder));
    }
    let id = match id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            check_id(id)?;
            id.to_string()
        }
        None => new_id(&jobs_dir.join("jobs"), &f.name, "job"),
    };
    let path = job_path(jobs_dir, &id);
    let body = compact_arrays(&toml::to_string_pretty(&f).map_err(|e| e.to_string())?);
    let text = format!("{}{body}", header(&path, "hudson-fleet 앱에서 만든 Job"));
    job::parse_job(&text, id.clone(), &path)?;
    write_atomic(&path, &text)?;
    Ok(id)
}

/// Job 을 지운다. 이 Job 을 쓰는 워크플로우가 있으면 지우지 않고 알린다
pub fn delete_job(jobs_dir: &Path, id: &str, flows: &[Flow]) -> Result<(), String> {
    check_id(id)?;
    let users: Vec<&str> = flows.iter().filter(|f| f.steps.iter().any(|s| s.job.as_deref() == Some(id))).map(|f| f.name.as_str()).collect();
    if !users.is_empty() {
        return Err(format!("이 Job 을 쓰는 워크플로우가 있어요: {}. 거기서 먼저 빼 주세요", users.join(", ")));
    }
    std::fs::remove_file(job_path(jobs_dir, id)).map_err(|_| format!("Job \"{id}\" 파일이 없어요"))
}

/// 워크플로우 파일을 편집 값으로 읽는다
pub fn read_flow(jobs_dir: &Path, id: &str) -> Result<FlowForm, String> {
    check_id(id)?;
    let text = std::fs::read_to_string(flow_path(jobs_dir, id)).map_err(|_| format!("워크플로우 \"{id}\" 파일이 없어요"))?;
    toml::from_str(&text).map_err(|e| format!("워크플로우 \"{id}\" 파일을 읽지 못했어요: {e}"))
}

/// 워크플로우를 검사하고 저장한다. id 가 없으면 새 워크플로우 → 저장한 id.
/// jobs: 있는 Job (단계의 Job 이 있는지), flows: 있는 워크플로우 id (after 가 가리키는 것이 있는지)
pub fn save_flow(jobs_dir: &Path, id: Option<&str>, mut f: FlowForm, jobs: &[Job], flows: &[String]) -> Result<String, String> {
    f.name = f.name.trim().to_string();
    tidy(&mut f.schedule);
    if f.name.is_empty() {
        return Err("이름을 적어 주세요".into());
    }
    if f.steps.is_empty() {
        return Err("단계가 없어요. 왼쪽에서 Job 을 끌어다 놓아요".into());
    }
    for s in &mut f.steps {
        tidy(&mut s.id);
        tidy(&mut s.job);
        tidy(&mut s.context);
        for v in [&mut s.session, &mut s.folder, &mut s.model, &mut s.effort] {
            tidy(v);
        }
        if let Some(d) = s.folder.as_deref()
            && !job::expand(d).is_dir()
        {
            return Err(format!("단계 \"{}\" 의 일할 폴더가 없어요: {d}", s.job.as_deref().unwrap_or("?")));
        }
        tidy_list(&mut s.needs);
        tidy_list(&mut s.choices);
        if s.approve.is_none() {
            s.choices.clear();
        }
        // 기본(success)과 앞 단계가 아닌 것은 적지 않는다 (선을 지운 뒤 남은 조건 등)
        let needs = s.needs.clone();
        s.when.retain(|k, v| {
            *v = v.trim().to_string();
            !v.is_empty() && v != "success" && needs.contains(k)
        });
        if let Some(a) = &mut s.approve {
            *a = a.trim().to_string();
            if a.is_empty() {
                *a = "다음으로 넘어가도 될까요?".into();
            }
        }
        // 기본값과 같은 것은 적지 않는다 (job 단계 id = job, 승인 단계 id = approve, 이어받기 = session)
        let default = s.job.clone().or_else(|| s.approve.as_ref().map(|_| "approve".to_string()));
        if s.id == default {
            s.id = None;
        }
        if s.context.as_deref() == Some("session") {
            s.context = None;
        }
    }
    let id = match id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            check_id(id)?;
            id.to_string()
        }
        None => new_id(&jobs_dir.join("flows"), &f.name, "flow"),
    };
    if let Some(a) = &mut f.after {
        a.flow = a.flow.trim().to_string();
        tidy(&mut a.when);
        if a.when.as_deref() == Some("success") {
            a.when = None;
        }
        if a.flow == id {
            return Err("자기 자신 다음에 이을 수는 없어요".into());
        }
        if !flows.contains(&a.flow) {
            return Err(format!("이어서 시작할 앞 워크플로우 \"{}\" 가 없어요", a.flow));
        }
    }
    if f.after.as_ref().is_some_and(|a| a.flow.is_empty()) {
        f.after = None;
    }
    let path = flow_path(jobs_dir, &id);
    let body = compact_arrays(&toml::to_string_pretty(&f).map_err(|e| e.to_string())?);
    let text = format!("{}{body}", header(&path, "hudson-fleet 앱에서 만든 워크플로우"));
    let known: HashSet<&str> = jobs.iter().map(|j| j.id.as_str()).collect();
    flow::check_text(&text, &known)?;
    write_atomic(&path, &text)?;
    Ok(id)
}

/// 워크플로우를 지운다. 이 워크플로우 다음에 이어지는 것이 있으면 지우지 않고 알린다
pub fn delete_flow(jobs_dir: &Path, id: &str, flows: &[Flow]) -> Result<(), String> {
    check_id(id)?;
    let next: Vec<&str> = flows.iter().filter(|f| f.after.as_ref().is_some_and(|a| a.flow == id)).map(|f| f.name.as_str()).collect();
    if !next.is_empty() {
        return Err(format!("이 워크플로우 다음에 이어지는 것이 있어요: {}. 거기서 먼저 연결을 풀어 주세요", next.join(", ")));
    }
    std::fs::remove_file(flow_path(jobs_dir, id)).map_err(|_| format!("워크플로우 \"{id}\" 파일이 없어요"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fleet-edit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("jobs")).unwrap();
        std::fs::create_dir_all(d.join("flows")).unwrap();
        d
    }

    fn job(folder: &str, name: &str) -> JobForm {
        JobForm { name: name.into(), folder: folder.into(), prompt: "README 를 읽고\n한 줄로 요약해 줘".into(), model: Some(" haiku ".into()), tools: vec!["Read".into(), " ".into()], ..Default::default() }
    }

    #[test]
    fn saves_reads_and_deletes_jobs() {
        let d = dir("job");
        let folder = d.to_string_lossy().into_owned();
        // 새 Job: 이름에서 파일 이름, 빈 값은 적지 않음, 여러 줄 지시문
        let id = save_job(&d, None, job(&folder, "README 한 줄 요약")).unwrap();
        assert_eq!(id, "readme");
        let text = std::fs::read_to_string(d.join("jobs/readme.toml")).unwrap();
        assert!(text.starts_with("# hudson-fleet 앱에서 만든 Job\n"), "{text}");
        assert!(!text.contains("check") && !text.contains("retry") && text.contains("model = \"haiku\"") && text.contains("tools = [\"Read\"]"), "{text}");
        // 여러 줄 지시문 안의 "= [" 줄은 합치지 않는다
        let mut code = job(&folder, "코드 지시문");
        code.prompt = "이 코드를 고쳐 줘:\nlet a = [\n    1,\n    2,\n]\n끝".into();
        let cid = save_job(&d, Some("code"), code.clone()).unwrap();
        assert_eq!(read_job(&d, &cid).unwrap().prompt, code.prompt);
        std::fs::remove_file(d.join("jobs/code.toml")).unwrap();
        let f = read_job(&d, "readme").unwrap();
        assert_eq!((f.prompt.as_str(), f.tools.clone()), ("README 를 읽고\n한 줄로 요약해 줘", vec!["Read".to_string()]));
        let (jobs, problems) = job::load_all(&d);
        assert!(problems.is_empty() && jobs.len() == 1);
        // 같은 이름이면 -2, 한글만 있으면 기본 이름
        assert_eq!(save_job(&d, None, job(&folder, "README 한 줄 요약")).unwrap(), "readme-2");
        assert_eq!(save_job(&d, None, job(&folder, "배포 점검")).unwrap(), "job");
        // 고치기: 손으로 적은 위쪽 설명은 남는다
        std::fs::write(d.join("jobs/readme.toml"), format!("# 손으로 적은 설명\n# 둘째 줄\n\n{text}")).unwrap();
        let mut f2 = read_job(&d, "readme").unwrap();
        f2.check = Some("test -f README.md".into());
        f2.retry = 2;
        save_job(&d, Some("readme"), f2).unwrap();
        let text2 = std::fs::read_to_string(d.join("jobs/readme.toml")).unwrap();
        assert!(text2.starts_with("# 손으로 적은 설명\n# 둘째 줄\n"), "{text2}");
        assert!(text2.contains("retry = 2") && text2.contains("check = \"test -f README.md\""), "{text2}");
        // 검사: 빈 이름, 없는 폴더, 잘못된 시간 제한·예약·파일 이름
        assert!(save_job(&d, None, JobForm { name: " ".into(), ..job(&folder, "x") }).unwrap_err().contains("이름"));
        assert!(save_job(&d, None, job("/no/such/folder", "x")).unwrap_err().contains("폴더가 없어요"));
        assert!(save_job(&d, None, JobForm { timeout: Some("1d".into()), ..job(&folder, "x") }).unwrap_err().contains("timeout"));
        assert!(save_job(&d, None, JobForm { schedule: Some("아무 때나".into()), ..job(&folder, "x") }).is_err());
        assert!(save_job(&d, Some("../evil"), job(&folder, "x")).unwrap_err().contains("쓸 수 없어요"));
        assert!(!d.join("jobs/x.toml").exists());
        // 지우기: 워크플로우가 쓰면 막는다
        let fid = save_flow(&d, None, FlowForm { name: "흐름".into(), steps: vec![StepForm { job: Some("readme".into()), ..Default::default() }], ..Default::default() }, &job::load_all(&d).0, &[]).unwrap();
        let (jobs, _) = job::load_all(&d);
        let flows = flow::load_all(&d, &jobs).0;
        assert!(delete_job(&d, "readme", &flows).unwrap_err().contains("흐름"));
        delete_job(&d, "readme-2", &flows).unwrap();
        assert!(!d.join("jobs/readme-2.toml").exists());
        assert_eq!(fid, "flow");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn saves_flows_from_the_graph() {
        let d = dir("flow");
        let folder = d.to_string_lossy().into_owned();
        save_job(&d, Some("a"), job(&folder, "A")).unwrap();
        save_job(&d, Some("b"), job(&folder, "B")).unwrap();
        let jobs = job::load_all(&d).0;
        let step = |id: Option<&str>, job: Option<&str>, approve: Option<&str>, needs: &[&str], pos: [i32; 2]| StepForm {
            id: id.map(String::from),
            job: job.map(String::from),
            approve: approve.map(String::from),
            needs: needs.iter().map(|s| s.to_string()).collect(),
            context: None,
            pos: Some(pos),
            ..StepForm::default()
        };
        // 같은 Job 을 두 번(a, a-2), 승인 칸, 위치
        let form = FlowForm {
            name: "밤마다 점검".into(),
            schedule: Some("매일 02:00".into()),
            after: None,
            steps: vec![
                step(Some("a"), Some("a"), None, &[], [40, 60]),
                step(Some("a-2"), Some("a"), None, &[], [40, 200]),
                step(Some("approve"), None, Some(" "), &["a", "a-2"], [300, 120]),
                StepForm { context: Some("fresh".into()), ..step(Some("b"), Some("b"), None, &["approve"], [560, 120]) },
            ],
        };
        let id = save_flow(&d, Some("nightly"), form.clone(), &jobs, &[]).unwrap();
        let text = std::fs::read_to_string(d.join("flows/nightly.toml")).unwrap();
        assert!(text.contains("id = \"a-2\"") && !text.contains("id = \"a\"\n") && text.contains("pos = [40, 200]") && text.contains("needs = [\"a\", \"a-2\"]") && text.contains("context = \"fresh\""), "{text}");
        assert!(text.contains("approve = \"다음으로 넘어가도 될까요?\""), "{text}");
        let (flows, problems) = flow::load_all(&d, &jobs);
        assert!(problems.is_empty(), "{:?}", problems.iter().map(|p| &p.message).collect::<Vec<_>>());
        let f = &flows[0];
        assert_eq!((f.id.as_str(), f.steps.len(), f.steps[1].pos), (id.as_str(), 4, Some([40, 200])));
        // 다시 읽으면 같은 모양 (기본값은 빠진 채로)
        let back = read_flow(&d, "nightly").unwrap();
        assert_eq!(back.steps[0].id, None);
        assert_eq!(back.steps[1].id.as_deref(), Some("a-2"));
        // 다른 워크플로우 다음에 잇기, 자기 자신·없는 것은 막기
        let mut g = form.clone();
        g.name = "이어서".into();
        g.after = Some(AfterForm { flow: "nightly".into(), when: Some("failure".into()) });
        let gid = save_flow(&d, None, g.clone(), &jobs, &["nightly".to_string()]).unwrap();
        assert!(std::fs::read_to_string(d.join(format!("flows/{gid}.toml"))).unwrap().contains("when = \"failure\""));
        g.after = Some(AfterForm { flow: "nope".into(), when: None });
        assert!(save_flow(&d, None, g, &jobs, &["nightly".to_string()]).unwrap_err().contains("없어요"));
        // 검사: 고리, 없는 Job, 빈 단계
        // 갈림길: 실패 갈래와 승인 칸 보기가 TOML 로 저장되고 다시 읽힌다
        let br = FlowForm {
            name: "갈림길".into(),
            steps: vec![
                step(Some("a"), Some("a"), None, &[], [0, 0]),
                StepForm { when: [("a".to_string(), "failure".to_string())].into_iter().collect(), ..step(Some("b"), Some("b"), None, &["a"], [200, 0]) },
                StepForm { choices: vec!["배포".into(), " 그만 ".into()], when: [("a".to_string(), "success".to_string())].into_iter().collect(), ..step(Some("ok"), None, Some("어떻게?"), &["a"], [200, 100]) },
                StepForm { when: [("ok".to_string(), "배포".to_string()), ("zz".to_string(), "failure".to_string())].into_iter().collect(), ..step(Some("a-2"), Some("a"), None, &["ok"], [400, 100]) },
            ],
            ..Default::default()
        };
        let bid = save_flow(&d, None, br, &jobs, &[]).unwrap();
        let back = read_flow(&d, &bid).unwrap();
        assert_eq!(back.steps[1].when.get("a").map(String::as_str), Some("failure"));
        assert_eq!(back.steps[2].choices, vec!["배포".to_string(), "그만".to_string()]);
        assert!(back.steps[2].when.is_empty(), "success 는 적지 않는다");
        assert_eq!(back.steps[3].when.len(), 1, "앞 단계가 아닌 조건은 뺀다");
        let bad = FlowForm { name: "나쁜 갈림길".into(), steps: vec![step(Some("a"), Some("a"), None, &[], [0, 0]), StepForm { when: [("a".to_string(), "몰라".to_string())].into_iter().collect(), ..step(Some("b"), Some("b"), None, &["a"], [0, 0]) }], ..Default::default() };
        assert!(save_flow(&d, None, bad, &jobs, &[]).unwrap_err().contains("모르는 조건"));

        let cyc = FlowForm { name: "고리".into(), steps: vec![step(Some("a"), Some("a"), None, &["b"], [0, 0]), step(Some("b"), Some("b"), None, &["a"], [0, 0])], ..Default::default() };
        assert!(save_flow(&d, None, cyc, &jobs, &[]).unwrap_err().contains("서로를 기다려"));
        let unknown = FlowForm { name: "없음".into(), steps: vec![step(None, Some("zzz"), None, &[], [0, 0])], ..Default::default() };
        assert!(save_flow(&d, None, unknown, &jobs, &[]).unwrap_err().contains("zzz"));
        assert!(save_flow(&d, None, FlowForm { name: "빈".into(), ..Default::default() }, &jobs, &[]).unwrap_err().contains("단계가 없어요"));
        // 지우기: 뒤에 이어지는 것이 있으면 막는다
        let flows = flow::load_all(&d, &jobs).0;
        assert!(delete_flow(&d, "nightly", &flows).unwrap_err().contains("이어서"));
        delete_flow(&d, &gid, &flows).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
