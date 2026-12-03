//! Job 파일 읽기. `<jobs 폴더>/jobs/` 아래 `*.toml` 하나가 Job 하나다.
//! Job id 는 jobs/ 아래 경로에서 .toml 을 뺀 것이다 (jobs/oksanggo/measure.toml → oksanggo/measure).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 파일에 적는 모양. 모르는 이름이 있으면 오타일 수 있으니 오류로 알린다.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobFile {
    name: String,
    /// 부를 세션이 있으면 비워도 된다 (그 세션의 폴더에서 일함)
    #[serde(default)]
    folder: String,
    prompt: String,
    check: Option<String>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    deny: Vec<String>,
    model: Option<String>,
    /// 생각 깊이: low · medium · high · xhigh · max
    effort: Option<String>,
    /// 부를 Claude Code 세션 id: 그 세션 대화를 복사해 이어 간다. 대화 기록이 없으면 model·effort 로 새로
    session: Option<String>,
    timeout: Option<String>,
    #[serde(default)]
    retry: u32,
    #[serde(default)]
    artifacts: Vec<String>,
    /// 예약: "매일 09:00" 같은 글 (schedule.rs)
    schedule: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Job {
    pub id: String,
    pub file: String,
    pub name: String,
    /// `~` 를 풀어 쓴 절대 경로. 비어 있으면 부를 세션의 폴더에서 일한다 (실행할 때 정함)
    pub folder: String,
    pub prompt: String,
    /// 에이전트가 끝난 뒤 이 명령이 0 으로 끝나야 성공
    pub check: Option<String>,
    /// 묻지 않고 쓸 수 있는 도구. 여기에 없는 도구는 막힌다
    pub tools: Vec<String>,
    /// tools 에 있어도 막을 것 (예: "Bash(git push:*)")
    pub deny: Vec<String>,
    /// 새로 시작할 때(부를 세션이 없거나 대화 기록이 없을 때) 쓸 모델·effort
    pub model: Option<String>,
    pub effort: Option<String>,
    /// 부를 Claude Code 세션: 대화 기록이 있으면 그 대화를 복사해 그 세션의 모델로 이어 간다 (원래 세션은 그대로)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub timeout_secs: u64,
    /// 실패하면 다시 해 볼 횟수
    pub retry: u32,
    /// 결과물로 모을 파일 (Job 폴더 기준 경로, * ** 사용)
    pub artifacts: Vec<String>,
    /// 예약 ("매일 09:00" 처럼). 적으면 앱이 그 시각에 돌린다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
}

/// 읽지 못한 Job 파일. 화면에 이유와 함께 보인다.
#[derive(Serialize)]
pub struct Problem {
    pub file: String,
    pub message: String,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// `~/x` 를 홈 폴더 기준 경로로 바꾼다.
pub fn expand(p: &str) -> PathBuf {
    if p == "~" {
        return home();
    }
    match p.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(p),
    }
}

/// "90s", "20m", "1h" → 초. 숫자만 적으면 분으로 본다.
pub fn parse_duration(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: u64 = num.parse().ok()?;
    match unit.trim() {
        "s" => Some(n),
        "" | "m" => Some(n * 60),
        "h" => Some(n * 3600),
        _ => None,
    }
}

/// jobs/ 아래 Job 파일을 모두 읽는다. 폴더가 없으면 빈 목록.
pub fn load_all(jobs_dir: &Path) -> (Vec<Job>, Vec<Problem>) {
    let mut jobs = Vec::new();
    let mut problems = Vec::new();
    for (path, id) in toml_files(&jobs_dir.join("jobs")) {
        match load_one(&path, id) {
            Ok(job) => jobs.push(job),
            Err(message) => problems.push(Problem { file: shown(jobs_dir, &path), message }),
        }
    }
    (jobs, problems)
}

/// root 아래 *.toml 을 (경로, id) 로 이름순으로. id 는 root 아래 경로에서 .toml 을 뺀 것.
/// 그 폴더 아래 TOML 파일 id 들 (경로에서 .toml 을 뺀 것)
pub fn toml_ids(root: &Path) -> Vec<String> {
    toml_files(root).into_iter().map(|(_, id)| id).collect()
}

pub(crate) fn toml_files(root: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    collect(root, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let id = path.strip_prefix(root).unwrap_or(&path).with_extension("").to_string_lossy().replace('\\', "/");
            (path, id)
        })
        .collect()
}

/// 화면에 보일 파일 경로 (jobs 폴더 기준)
pub(crate) fn shown(jobs_dir: &Path, path: &Path) -> String {
    path.strip_prefix(jobs_dir).unwrap_or(path).to_string_lossy().into_owned()
}

/// 하위 폴더까지 *.toml 을 모은다. 바로가기(심볼릭 링크)는 따라가지 않는다 (서로 가리키면 끝나지 않으므로).
fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            collect(&path, out);
        } else if kind.is_file() && path.extension().is_some_and(|x| x == "toml") {
            out.push(path);
        }
    }
}

fn load_one(path: &Path, id: String) -> Result<Job, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("읽지 못함: {e}"))?;
    parse_job(&text, id, path)
}

/// Job 파일 글을 읽어 검사한다 (화면에서 저장하기 전에도 같은 규칙으로 본다)
/// Claude Code 의 생각 깊이 (--effort)
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub(crate) fn parse_job(text: &str, id: String, path: &Path) -> Result<Job, String> {
    let f: JobFile = toml::from_str(text).map_err(|e| e.to_string())?;
    let timeout_secs = match &f.timeout {
        None => 20 * 60,
        Some(t) => parse_duration(t)
            .ok_or_else(|| format!("timeout \"{t}\" 을 읽지 못함. 90s, 20m, 1h 처럼 적어요"))?,
    };
    if f.prompt.trim().is_empty() {
        return Err("prompt 가 비어 있음".into());
    }
    for p in &f.artifacts {
        crate::artifact::check_pattern(p)?;
    }
    let effort = f.effort.map(|e| e.trim().to_string()).filter(|e| !e.is_empty());
    if let Some(e) = &effort
        && !EFFORTS.contains(&e.as_str())
    {
        return Err(format!("effort \"{e}\" 은 없어요. {} 중 하나로 적어요", EFFORTS.join(", ")));
    }
    let session = f.session.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(s) = &session
        && !crate::records::valid_sid(s)
    {
        return Err(format!("session \"{s}\" 은 Claude Code 세션 id 모양이 아니에요"));
    }
    let folder = f.folder.trim();
    if folder.is_empty() && session.is_none() {
        return Err("folder 가 비어 있음. 일할 폴더를 적거나 부를 세션(session)을 적어요".into());
    }
    let schedule = f.schedule.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(s) = &schedule {
        crate::schedule::parse(s)?;
    }
    Ok(Job {
        id,
        file: path.to_string_lossy().into_owned(),
        name: f.name,
        folder: if folder.is_empty() { String::new() } else { expand(folder).to_string_lossy().into_owned() },
        prompt: f.prompt,
        check: f.check.filter(|c| !c.trim().is_empty()),
        tools: f.tools,
        deny: f.deny,
        model: f.model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()),
        effort,
        session,
        timeout_secs,
        retry: f.retry,
        artifacts: f.artifacts.into_iter().map(|a| a.trim().to_string()).collect(),
        schedule,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90s"), Some(90));
        assert_eq!(parse_duration("20m"), Some(1200));
        assert_eq!(parse_duration("1h"), Some(3600));
        assert_eq!(parse_duration("5"), Some(300));
        assert_eq!(parse_duration("1d"), None);
        assert_eq!(parse_duration("m"), None);
    }

    #[test]
    fn reads_session_and_effort() {
        let p = Path::new("jobs/x.toml");
        let base = "name = \"x\"\nfolder = \"/tmp\"\nprompt = \"hi\"\n";
        let j = parse_job(&format!("{base}session = \"2f5f59f1-1272-471a-8988-e5a07524cc80\"\nmodel = \"sonnet\"\neffort = \"high\"\n"), "x".into(), p).unwrap();
        assert_eq!(j.session.as_deref(), Some("2f5f59f1-1272-471a-8988-e5a07524cc80"));
        assert_eq!((j.model.as_deref(), j.effort.as_deref()), (Some("sonnet"), Some("high")));
        // 빈 값은 없는 것으로
        let j = parse_job(&format!("{base}session = \"\"\neffort = \"\"\nmodel = \"\"\n"), "x".into(), p).unwrap();
        assert!(j.session.is_none() && j.effort.is_none() && j.model.is_none());
        assert!(parse_job(&format!("{base}effort = \"turbo\"\n"), "x".into(), p).err().unwrap().contains("effort"));
        // 부를 세션이 있으면 폴더를 비워도 되고, 없으면 안 된다
        let j = parse_job("name = \"x\"\nprompt = \"hi\"\nsession = \"2f5f59f1-1272-471a-8988-e5a07524cc80\"\n", "x".into(), p).unwrap();
        assert!(j.folder.is_empty());
        assert!(parse_job("name = \"x\"\nfolder = \"\"\nprompt = \"hi\"\n", "x".into(), p).err().unwrap().contains("folder"));
        assert!(parse_job(&format!("{base}session = \"../etc\"\n"), "x".into(), p).err().unwrap().contains("session"));
    }

    #[test]
    fn loads_nested_and_reports_problems() {
        let dir = std::env::temp_dir().join(format!("fleet-job-test-{}", std::process::id()));
        let jobs = dir.join("jobs/oksanggo");
        std::fs::create_dir_all(&jobs).unwrap();
        std::fs::write(
            jobs.join("measure.toml"),
            "name = \"성능 측정\"\nfolder = \"~/dev/oksanggo\"\nprompt = \"재 줘\"\ntools = [\"Read\"]\ntimeout = \"5m\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("jobs/bad.toml"), "name = \"오타\"\nfolde = \"x\"\n").unwrap();
        let (ok, bad) = load_all(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].id, "oksanggo/measure");
        assert_eq!(ok[0].timeout_secs, 300);
        assert!(ok[0].folder.ends_with("/dev/oksanggo") && !ok[0].folder.starts_with('~'));
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].file, "jobs/bad.toml");
    }
}
