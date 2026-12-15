//! 세션이 한 git push 기록과 저장소 나무 그림 → 프로젝트 화면의 "커밋 기록", 기록 도구 project_history 의 pushes.
//!
//! - 대화 기록(`~/.claude/projects/*/<sid>.jsonl`)을 파일마다 읽은 자리부터 이어 읽는다 (자리는 push_scan 표).
//! - Claude 의 Bash 도구: `git push` 가 든 tool_use → 같은 id 의 tool_result 가 오면 그 사이에 push 가 끝난 것.
//!   사용자의 `!` 명령: `<bash-input>` 메시지 → 다음 `<bash-stdout>`/`<bash-stderr>` 메시지.
//! - 무엇이 올라갔는지는 push 출력이 아니라 그 저장소의 reflog(원격 추적 브랜치의 "update by push", 그 사이 시각)에서 읽는다.
//!   그래서 `-q` 로 조용히 올려도 잡히고, 실패한 push 는 reflog 에 없어 남지 않는다.
//! - 커밋은 그 저장소의 `git log old..new` (많아야 100개). GitHub 로그인은 쓰지 않는다.
//! - reflog 이 남는 기간(기본 90일)보다 오래된 대화 기록은 읽지 않고 건너뛴다.
//! - git worktree(Claude Code 의 --worktree·EnterWorktree, 앱의 작업 공간 복사본)에서 한 push 는 cwd 가 그 worktree 라
//!   주 저장소 폴더(repo, `--git-common-dir` 의 위)도 함께 남기고, 프로젝트는 그 값으로도 찾는다.
use crate::{
    db::Db,
    records::{iso_utc, parse_iso, rows_json},
};
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const SCAN_TABLE: &str = "CREATE TABLE IF NOT EXISTS push_scan (path TEXT PRIMARY KEY, offset INT)";
/// reflog 기본 보관 기간. 이보다 오래 손대지 않은 대화 기록은 읽지 않는다
const BACKFILL_SECS: u64 = 90 * 86400;
const MAX_COMMITS: usize = 100;
/// 커밋 하나에 남기는 바꾼 파일 수
const MAX_FILES: usize = 300;
/// 결과를 기다리는 push 명령 (끝나지 않은 채 대화가 끊긴 것이 쌓이지 않게)
const MAX_PENDING: usize = 32;

#[derive(Clone, Debug)]
struct Cmd {
    cmd: String,
    /// 명령을 낸 시각 (초)
    at: i64,
    cwd: String,
    sid: String,
}

#[derive(Default)]
struct FileState {
    offset: u64,
    pending: Vec<(String, Cmd)>,
    bang: Option<Cmd>,
}

/// 대화 기록을 이어 읽는 쪽. 앱이 1분마다 tick 한다
pub struct Scanner {
    dir: PathBuf,
    files: HashMap<PathBuf, FileState>,
    loaded: bool,
}

impl Scanner {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, files: HashMap::new(), loaded: false }
    }

    /// 대화 기록을 읽은 자리부터 이어 읽고 새 push 를 남긴다 → 남긴 줄 수
    pub fn tick(&mut self, db: &Db) -> usize {
        if !self.loaded {
            let c = db.conn();
            let _ = c.execute(SCAN_TABLE, []);
            if let Ok(mut st) = c.prepare("SELECT path, offset FROM push_scan") {
                let rows: Vec<(String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|it| it.flatten().collect()).unwrap_or_default();
                for (p, o) in rows {
                    self.files.entry(PathBuf::from(p)).or_default().offset = o.max(0) as u64;
                }
            }
            self.loaded = true;
            drop(c);
            fill_files(db);
            fill_repo(db);
        }
        let mut found: Vec<(Cmd, i64)> = Vec::new();
        let mut moved: Vec<(PathBuf, u64)> = Vec::new();
        for path in transcripts(&self.dir) {
            let Ok(meta) = fs::metadata(&path) else { continue };
            let size = meta.len();
            let st = self.files.entry(path.clone()).or_default();
            if size < st.offset {
                // 새로 쓴 파일: 처음부터
                *st = FileState::default();
            }
            if size == st.offset {
                continue;
            }
            let stale = meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|e| e.as_secs() > BACKFILL_SECS);
            if stale && st.offset == 0 {
                st.offset = size;
            } else {
                let sid = path.file_stem().and_then(OsStr::to_str).unwrap_or("").to_string();
                read_from(&path, st, &sid, &mut found);
            }
            moved.push((path, st.offset));
        }
        let n: usize = found.iter().map(|(c, until)| record(db, c, *until)).sum();
        let c = db.conn();
        for (p, o) in moved {
            let _ = c.execute(
                "INSERT INTO push_scan (path, offset) VALUES (?1, ?2) ON CONFLICT(path) DO UPDATE SET offset = excluded.offset",
                params![p.to_string_lossy(), o as i64],
            );
        }
        n
    }
}

/// 대화 기록 파일들 (`<dir>/<폴더>/<sid>.jsonl`, 서브에이전트 기록은 빼고)
fn transcripts(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else { return out };
    for d in rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Ok(files) = fs::read_dir(&d) else { continue };
        out.extend(files.flatten().map(|e| e.path()).filter(|p| p.extension() == Some(OsStr::new("jsonl")) && p.is_file()));
    }
    out
}

/// 읽은 자리부터 끝까지 (끝까지 쓰이지 않은 마지막 줄은 다음에)
fn read_from(path: &Path, st: &mut FileState, sid: &str, found: &mut Vec<(Cmd, i64)>) {
    let Ok(mut f) = fs::File::open(path) else { return };
    if f.seek(SeekFrom::Start(st.offset)).is_err() {
        return;
    }
    let mut r = BufReader::new(f);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let Ok(n) = r.read_until(b'\n', &mut buf) else { break };
        if n == 0 || buf.last() != Some(&b'\n') {
            break;
        }
        st.offset += n as u64;
        if let Ok(line) = std::str::from_utf8(&buf) {
            scan_line(line, st, sid, found);
        }
    }
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some(&s[i..j])
}

/// 줄 하나: push 명령이면 기다리는 목록에, 그 결과면 찾은 것으로. 대부분의 줄은 JSON 을 풀지 않고 넘긴다
fn scan_line(line: &str, st: &mut FileState, sid0: &str, found: &mut Vec<(Cmd, i64)>) {
    let has_push = line.contains("git push");
    let result = !st.pending.is_empty() && line.contains("tool_use_id") && st.pending.iter().any(|(id, _)| line.contains(id.as_str()));
    let bang_out = st.bang.is_some() && line.contains("<bash-std");
    if !has_push && !result && !bang_out {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    let at = v["timestamp"].as_str().and_then(parse_iso).unwrap_or(0);
    let cwd = v["cwd"].as_str().unwrap_or("").to_string();
    let sid = v["sessionId"].as_str().filter(|s| !s.is_empty()).unwrap_or(sid0).to_string();
    let content = &v["message"]["content"];
    if let Some(s) = content.as_str() {
        if bang_out && s.contains("<bash-std")
            && let Some(c) = st.bang.take()
        {
            found.push((c, at));
        }
        if has_push && v["type"] == "user"
            && let Some(cmd) = between(s, "<bash-input>", "</bash-input>").filter(|c| c.contains("git push"))
        {
            st.bang = Some(Cmd { cmd: cmd.to_string(), at, cwd, sid });
        }
        return;
    }
    for b in content.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        match b["type"].as_str() {
            Some("tool_use") if has_push && b["name"] == "Bash" => {
                let cmd = b["input"]["command"].as_str().unwrap_or("");
                if let Some(id) = b["id"].as_str().filter(|_| cmd.contains("git push")) {
                    st.pending.push((id.to_string(), Cmd { cmd: cmd.to_string(), at, cwd: cwd.clone(), sid: sid.clone() }));
                    if st.pending.len() > MAX_PENDING {
                        st.pending.remove(0);
                    }
                }
            }
            Some("tool_result") if result => {
                if let Some(i) = b["tool_use_id"].as_str().and_then(|id| st.pending.iter().position(|(p, _)| p == id)) {
                    let (_, c) = st.pending.remove(i);
                    found.push((c, at));
                }
            }
            _ => {}
        }
    }
}

/// push 를 한 폴더: 명령 앞의 `cd <폴더>` 나 `git -C <폴더> push`, 없으면 대화의 폴더
fn push_dir(cmd: &str, cwd: &str) -> PathBuf {
    let upto = &cmd[..cmd.find("git push").map(|i| i + 8).unwrap_or(cmd.len())];
    let words: Vec<String> = upto.split_whitespace().map(|w| w.trim_matches(|c| c == '"' || c == '\'' || c == ';').to_string()).collect();
    let mut dir = PathBuf::from(cwd);
    let resolve = |base: &Path, w: &str| -> PathBuf {
        if let Some(rest) = w.strip_prefix("~/") {
            crate::job::home().join(rest)
        } else if w == "~" {
            crate::job::home()
        } else {
            base.join(w)
        }
    };
    let mut i = 0;
    while i < words.len() {
        match words[i].as_str() {
            "cd" if i + 1 < words.len() => {
                dir = resolve(&dir, &words[i + 1]);
                i += 1;
            }
            "-C" if i > 0 && words[i - 1] == "git" && i + 1 < words.len() => {
                dir = resolve(&dir, &words[i + 1]);
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    dir
}

fn git<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Option<String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// 원격 주소에서 사용자·토큰 부분을 뺀다 (https://user:token@host/… → https://host/…)
pub fn clean_remote(u: &str) -> String {
    let u = u.trim();
    if let Some((scheme, rest)) = u.split_once("://")
        && let Some((cred, host)) = rest.split_once('@')
        && !cred.contains('/')
    {
        return format!("{scheme}://{host}");
    }
    u.to_string()
}

/// 원격 주소 → 웹 주소 (git@github.com:a/b.git → https://github.com/a/b)
pub fn web_url(remote: &str) -> Option<String> {
    let r = remote.trim().trim_end_matches('/');
    let r = r.strip_suffix(".git").unwrap_or(r);
    if let Some(rest) = r.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        return Some(format!("https://{host}/{path}"));
    }
    if let Some(rest) = r.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map(|x| x.1).unwrap_or(rest);
        let (host, path) = rest.split_once('/')?;
        return Some(format!("https://{}/{path}", host.split(':').next()?));
    }
    (r.starts_with("https://") || r.starts_with("http://")).then(|| clean_remote(r))
}

/// reflog 파일 한 줄: (이전 값, 새 값, 시각, 메시지). 이전 값이 0 이면 그때 생긴 것 → 빈 글
type LogLine = (String, String, i64, String);

/// 원격 추적 브랜치의 reflog 파일을 읽는다 (`<git 공용 폴더>/logs/<ref>`, 오래된 것부터). 파일 줄은 "old new 이름 <메일> 시각 시간대\t메시지"
fn reflog_file(common: &Path, refname: &str) -> Option<Vec<LogLine>> {
    let text = fs::read_to_string(common.join("logs").join(refname)).ok()?;
    Some(
        text.lines()
            .filter_map(|l| {
                let (head, msg) = l.split_once('\t')?;
                let mut w = head.split(' ');
                let old = w.next()?.to_string();
                let new = w.next()?.to_string();
                let t: i64 = head.rsplitn(3, ' ').nth(1)?.parse().ok()?;
                let old = if old.chars().all(|c| c == '0') { String::new() } else { old };
                Some((old, new, t, msg.to_string()))
            })
            .collect(),
    )
}

/// 커밋마다 바꾼 파일까지 (`%x1e%H%x1f%s%x1f%an%x1f%at` + `--name-only`) → [{sha, short, subject, author, at, files}]
fn commit_list_files(out: &str) -> Vec<Value> {
    out.split('\x1e')
        .filter_map(|rec| {
            let mut lines = rec.lines();
            let p: Vec<&str> = lines.next()?.split('\x1f').collect();
            if p.len() < 4 {
                return None;
            }
            let files: Vec<&str> = lines.map(str::trim).filter(|l| !l.is_empty()).take(MAX_FILES).collect();
            Some(json!({ "sha": p[0], "short": &p[0][..p[0].len().min(7)], "subject": p[1], "author": p[2], "at": iso_utc(p[3].parse().unwrap_or(0)), "files": files }))
        })
        .collect()
}

/// 예전 기록(바꾼 파일이 없는 커밋)에 바꾼 파일을 채운다 — 한 번만 (settings 의 push_files_v1)
fn fill_files(db: &Db) {
    let done: bool = db.conn().query_row("SELECT 1 FROM settings WHERE name = 'push_files_v1'", [], |_| Ok(true)).unwrap_or(false);
    if done {
        return;
    }
    let rows: Vec<(String, String, String)> = {
        let c = db.conn();
        let Ok(mut q) = c.prepare("SELECT id, cwd, commits FROM pushes") else { return };
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|it| it.flatten().collect()).unwrap_or_default()
    };
    for (id, cwd, commits) in rows {
        let mut list: Vec<Value> = serde_json::from_str(&commits).unwrap_or_default();
        let need: Vec<String> = list.iter().filter(|c| c.get("files").is_none()).filter_map(|c| c["sha"].as_str().map(String::from)).collect();
        if need.is_empty() || !Path::new(&cwd).is_dir() {
            continue;
        }
        let mut args: Vec<String> = vec!["log".into(), "--no-walk=unsorted".into(), "--name-only".into(), "--format=%x1e%H%x1f%s%x1f%an%x1f%at".into()];
        args.extend(need);
        let found: HashMap<String, Value> = commit_list_files(&git(Path::new(&cwd), &args).unwrap_or_default())
            .into_iter()
            .filter_map(|c| Some((c["sha"].as_str()?.to_string(), c["files"].clone())))
            .collect();
        for c in &mut list {
            if c.get("files").is_none()
                && let Some(f) = c["sha"].as_str().and_then(|sha| found.get(sha))
            {
                c["files"] = f.clone();
            }
        }
        let _ = db.conn().execute("UPDATE pushes SET commits = ?1 WHERE id = ?2", params![Value::Array(list).to_string(), id]);
    }
    let _ = db.conn().execute("INSERT OR REPLACE INTO settings (name, value) VALUES ('push_files_v1', '1')", []);
}

/// 예전 기록(주 저장소 칸이 빈 것)에 주 저장소를 채운다 — 한 번만 (settings 의 push_repo_v1).
/// 폴더가 남아 있으면 git 으로, 지운 Claude Code worktree(<저장소>/.claude/worktrees/<이름>)면 경로로
fn fill_repo(db: &Db) {
    let done: bool = db.conn().query_row("SELECT 1 FROM settings WHERE name = 'push_repo_v1'", [], |_| Ok(true)).unwrap_or(false);
    if done {
        return;
    }
    let cwds: Vec<String> = {
        let c = db.conn();
        let Ok(mut q) = c.prepare("SELECT DISTINCT cwd FROM pushes WHERE repo IS NULL AND cwd IS NOT NULL") else { return };
        q.query_map([], |r| r.get(0)).map(|it| it.flatten().collect()).unwrap_or_default()
    };
    for cwd in cwds {
        let main = match repo_of(&cwd) {
            Some((_, main)) => Some(main),
            None => cwd.split_once("/.claude/worktrees/").map(|(r, _)| r.to_string()),
        };
        if let Some(main) = main {
            let _ = db.conn().execute("UPDATE pushes SET repo = ?1 WHERE cwd = ?2 AND repo IS NULL", params![main, cwd]);
        }
    }
    let _ = db.conn().execute("INSERT OR REPLACE INTO settings (name, value) VALUES ('push_repo_v1', '1')", []);
}

/// git 공통 폴더(`--git-common-dir`) → 주 저장소 폴더: 보통 <주 저장소>/.git 의 위. 그 모양이 아니면(bare 저장소 등) None
fn main_of(common: &Path) -> Option<String> {
    let common = fs::canonicalize(common).unwrap_or_else(|_| common.to_path_buf());
    (common.file_name() == Some(OsStr::new(".git"))).then(|| common.parent().map(|p| p.to_string_lossy().into_owned())).flatten()
}

/// push 명령 하나 → 그 저장소 reflog 에서 그 사이(명령 ~ 결과)에 "update by push" 된 원격 브랜치를 남긴다 → 남긴 줄 수
fn record(db: &Db, c: &Cmd, until: i64) -> usize {
    let dir = push_dir(&c.cmd, &c.cwd);
    let Some(top) = git(&dir, &["rev-parse", "--show-toplevel"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else { return 0 };
    let top_p = Path::new(&top);
    let Some(common) = git(top_p, &["rev-parse", "--git-common-dir"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else { return 0 };
    let common = if Path::new(&common).is_absolute() { PathBuf::from(common) } else { top_p.join(common) };
    // worktree 면 cwd(top)는 그 worktree, repo 는 주 저장소 (프로젝트의 코드 폴더는 보통 주 저장소)
    let repo = main_of(&common).unwrap_or_else(|| top.clone());
    // 명령을 낸 뒤부터 결과가 온 때까지 (시계 차이 1~2초만 봐준다)
    let (from, to) = (c.at - 1, until.max(c.at) + 2);
    let list = git(top_p, &["for-each-ref", "--format=%(refname)%1f%(objectname)", "refs/remotes"]).unwrap_or_default();
    let refs: Vec<(String, String, Vec<LogLine>)> = list
        .lines()
        .filter_map(|l| l.split_once('\x1f'))
        .filter(|(r, _)| !r.ends_with("/HEAD"))
        .map(|(r, cur)| (r.to_string(), cur.to_string(), reflog_file(&common, r).unwrap_or_default()))
        .collect();
    // 이 push 직전 그 원격의 브랜치들 값 (새 브랜치의 커밋을 가릴 때): 그 전 마지막 값, 기록이 그 뒤에만 있으면 첫 줄의 이전 값, 기록이 없으면 지금 값
    let before = |remote: &str, skip: &str| -> Vec<String> {
        let pre = format!("refs/remotes/{remote}/");
        refs.iter()
            .filter(|(r, _, _)| r.starts_with(&pre) && r != skip)
            .filter_map(|(_, cur, log)| match log.iter().rev().find(|x| x.2 < from) {
                Some(x) => Some(x.1.clone()),
                None if log.is_empty() => Some(cur.clone()),
                None => Some(log[0].0.clone()).filter(|o| !o.is_empty()),
            })
            .collect()
    };
    let mut n = 0;
    for (r, _, log) in &refs {
        let rest = r.trim_start_matches("refs/remotes/");
        let (remote, branch) = rest.split_once('/').unwrap_or((rest, ""));
        for (old, sha, t, msg) in log {
            if *t < from || *t > to || !msg.starts_with("update by push") {
                continue;
            }
            let fmt = "--format=%x1e%H%x1f%s%x1f%an%x1f%at";
            let max = format!("-n{MAX_COMMITS}");
            let out = if old.is_empty() {
                // 새 브랜치: push 직전 그 원격의 다른 브랜치들에 없던 커밋
                let mut args: Vec<String> = vec!["log".into(), "--name-only".into(), fmt.into(), max.clone(), sha.clone(), "--not".into()];
                args.extend(before(remote, r));
                git(top_p, &args)
            } else {
                git(top_p, &["log", "--name-only", fmt, &max, &format!("{old}..{sha}")])
            };
            let commits = commit_list_files(&out.unwrap_or_default());
            let url = git(top_p, &["remote", "get-url", remote]).map(|u| clean_remote(&u)).unwrap_or_default();
            let id = format!("{top}#{rest}#{sha}");
            n += db
                .conn()
                .execute(
                    "INSERT OR IGNORE INTO pushes (id, ts, sid, cwd, remote, ref, old, new, commits, repo) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![id, iso_utc(*t), c.sid, top, url, branch, old, sha, Value::Array(commits).to_string(), repo],
                )
                .unwrap_or(0);
        }
    }
    n
}

/// 폴더 → 그 폴더가 든 git 저장소의 맨 위
#[cfg(test)]
fn toplevel(folder: &str) -> Option<String> {
    repo_of(folder).map(|(top, _)| top)
}

/// 폴더 → (그 폴더가 든 git 저장소의 맨 위, 주 저장소 폴더). worktree 면 맨 위는 그 worktree, 아니면 둘이 같다 (2분 동안 기억)
fn repo_of(folder: &str) -> Option<(String, String)> {
    type Cache = std::sync::Mutex<HashMap<String, (std::time::Instant, Option<(String, String)>)>>;
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((at, v)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(folder)
        && at.elapsed() < std::time::Duration::from_secs(120)
    {
        return v.clone();
    }
    let v = Path::new(folder)
        .is_dir()
        .then(|| git(Path::new(folder), &["rev-parse", "--show-toplevel", "--git-common-dir"]))
        .flatten()
        .and_then(|out| {
            let mut l = out.lines().map(str::trim);
            let top = l.next().filter(|s| !s.is_empty())?.to_string();
            let common = l.next().filter(|s| !s.is_empty()).map(|c| if Path::new(c).is_absolute() { PathBuf::from(c) } else { Path::new(folder).join(c) });
            let main = common.and_then(|c| main_of(&c)).unwrap_or_else(|| top.clone());
            Some((top, main))
        });
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(folder.to_string(), (std::time::Instant::now(), v.clone()));
    v
}

/// 저장소 맨 위에서 본 폴더의 자리 ("" 면 맨 위)
fn rel_in(repo: &str, folder: &str) -> String {
    let canon = |p: &str| fs::canonicalize(p).map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|_| p.trim_end_matches('/').to_string());
    let (r, f) = (canon(repo), canon(folder));
    f.strip_prefix(&format!("{r}/")).map(String::from).unwrap_or_default()
}

/// 프로젝트가 보는 범위: 저장소(맨 위), 주 저장소(worktree 면 그 원래 저장소, 아니면 맨 위와 같음), 그 안의 하위 폴더,
/// 같은 저장소를 쓰는 다른 프로젝트들 [(id, 이름, 하위 폴더)]
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub repo: Option<String>,
    pub main: Option<String>,
    pub rel: String,
    pub shared: Vec<(i64, String, String)>,
}

pub fn scope(db: &Db, project: i64, folder: Option<&str>) -> Scope {
    let Some(f) = folder.filter(|f| !f.is_empty()) else { return Scope::default() };
    let Some((repo, main)) = repo_of(f) else { return Scope::default() };
    // 같은 저장소: 주 저장소가 같은 것 (한쪽이 worktree 여도)
    let shared = db
        .all_project_folders()
        .into_iter()
        .filter(|(id, _, _)| *id != project)
        .filter_map(|(id, name, pf)| repo_of(&pf).filter(|(_, m)| *m == main).map(|(top, _)| (id, name, rel_in(&top, &pf))))
        .collect();
    Scope { rel: rel_in(&repo, f), repo: Some(repo), main: Some(main), shared }
}

impl Scope {
    pub fn shared_json(&self) -> Value {
        json!(self.shared.iter().map(|(id, name, rel)| json!({ "id": id, "name": name, "rel": rel })).collect::<Vec<_>>())
    }
}

/// push 의 주인 프로젝트: 그 세션의 작업 중 push 할 때 하고 있던 것(시작 ≤ push ≤ 마지막 고침, 1분 여유), 없으면 시각이 가장 가까운 것
fn owner(c: &rusqlite::Connection, sid: &str, ts: &str) -> Option<(i64, String)> {
    c.query_row(
        "SELECT t.project_id, p.name FROM session_tasks t JOIN projects p ON p.id = t.project_id
         WHERE t.sid = ?1 AND t.project_id IS NOT NULL
         ORDER BY CASE WHEN julianday(t.created_at) <= julianday(?2) + 0.0007
                        AND julianday(coalesce(t.updated_at, t.created_at)) >= julianday(?2) - 0.0007 THEN 0 ELSE 1 END,
                  min(abs(julianday(t.created_at) - julianday(?2)), abs(julianday(coalesce(t.updated_at, t.created_at)) - julianday(?2)))
         LIMIT 1",
        params![sid, ts],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

/// 커밋이 그 폴더 안 파일을 바꿨나 (바꾼 파일을 모르면 그렇다고 본다)
fn touches(commit: &Value, rel: &str) -> bool {
    let Some(files) = commit.get("files").and_then(Value::as_array) else { return true };
    let pre = format!("{rel}/");
    files.iter().filter_map(Value::as_str).any(|f| f == rel || f.starts_with(&pre))
}

/// 프로젝트의 push 기록 (최근 것부터). 이 프로젝트 것이 아닌 것도 `mine: false` 로 함께 준다 (화면의 "저장소 전체").
/// 줄마다 세션 이름, 주인 프로젝트(owner), 그 세션이 이 프로젝트에서 한 작업 중 push 시각에 가까운 것 3개.
/// - 코드 폴더가 저장소의 하위 폴더면: 그 폴더 안 파일을 바꾼 커밋만 (없으면 이 프로젝트 것이 아님)
/// - 같은 저장소를 다른 프로젝트도 쓰면: push 할 때 세션이 하던 작업의 프로젝트가 주인. 주인을 모르면 이 프로젝트 것으로도 본다
/// - 코드 폴더가 저장소가 아니면 그 폴더 안 저장소들, 코드 폴더가 없으면 그 프로젝트 작업을 한 세션이 올린 것
pub fn for_project(db: &Db, project: i64, folder: Option<&str>, limit: usize) -> Vec<Value> {
    let sc = scope(db, project, folder);
    for_scope(db, project, &sc, folder, limit)
}

pub fn for_scope(db: &Db, project: i64, sc: &Scope, folder: Option<&str>, limit: usize) -> Vec<Value> {
    let c = db.conn();
    let cols = "p.id, p.ts, date(p.ts, 'localtime') AS date, p.sid, coalesce(nullif(s.my_title, ''), nullif(s.title, ''), s.name, '') AS title,
                p.cwd, p.remote, p.ref, p.old, p.new, p.commits";
    let wide = (limit * 3) as i64;
    let mut rows = match (&sc.repo, folder.filter(|f| !f.is_empty())) {
        // 그 저장소에서 한 push 와, 같은 주 저장소의 worktree 에서 한 push (예전 기록은 repo 가 비어 cwd 로만)
        (Some(repo), _) => rows_json(
            &c,
            &format!(
                "SELECT {cols} FROM pushes p LEFT JOIN sessions s USING (sid) WHERE p.cwd = ?1 OR p.repo = ?2
                 ORDER BY p.ts DESC, p.rowid DESC LIMIT ?3"
            ),
            params![repo, sc.main.as_deref().unwrap_or(repo), wide],
        ),
        (None, Some(f)) => {
            let f = f.trim_end_matches('/');
            rows_json(
                &c,
                &format!(
                    "SELECT {cols} FROM pushes p LEFT JOIN sessions s USING (sid)
                     WHERE p.cwd = ?1 OR substr(p.cwd, 1, length(?1) + 1) = ?1 || '/' OR p.repo = ?1 OR substr(p.repo, 1, length(?1) + 1) = ?1 || '/'
                     ORDER BY p.ts DESC, p.rowid DESC LIMIT ?2"
                ),
                params![f, wide],
            )
        }
        (None, None) => rows_json(
            &c,
            &format!(
                "SELECT {cols} FROM pushes p LEFT JOIN sessions s USING (sid)
                 WHERE p.sid IN (SELECT DISTINCT sid FROM session_tasks WHERE project_id = ?1) ORDER BY p.ts DESC, p.rowid DESC LIMIT ?2"
            ),
            params![project, wide],
        ),
    };
    let partners: std::collections::HashSet<i64> = sc.shared.iter().map(|x| x.0).collect();
    let sibling_rels: Vec<&str> = sc.shared.iter().map(|x| x.2.as_str()).filter(|r| !r.is_empty()).collect();
    for r in &mut rows {
        let mut commits: Vec<Value> = serde_json::from_str(r["commits"].as_str().unwrap_or("[]")).unwrap_or_default();
        let ts = r["ts"].as_str().unwrap_or("").to_string();
        // 주인: 이 프로젝트나 같은 저장소를 쓰는 프로젝트일 때만 (상관없는 프로젝트의 작업이면 모르는 것으로)
        let own = owner(&c, r["sid"].as_str().unwrap_or(""), &ts).filter(|(id, _)| *id == project || partners.contains(id));
        let mine = if !sc.rel.is_empty() {
            // 그 폴더를 바꾼 커밋만 이 프로젝트 것. 하나도 없으면 다른 폴더의 push 라 "저장소 전체" 에서 원래 커밋 그대로 보인다
            let inside: Vec<Value> = commits.iter().filter(|cm| touches(cm, &sc.rel)).cloned().collect();
            let ok = commits.is_empty() || !inside.is_empty();
            if ok {
                commits = inside;
            }
            ok && own.as_ref().is_none_or(|(id, _)| *id == project)
        } else if sc.shared.is_empty() {
            true
        } else {
            // 저장소 맨 위 프로젝트: 다른 프로젝트가 주인인 push, 다른 프로젝트의 하위 폴더 안만 바꾼 push 는 빼고
            let only_siblings = !commits.is_empty()
                && !sibling_rels.is_empty()
                && commits.iter().all(|cm| cm.get("files").and_then(Value::as_array).is_some_and(|fs| {
                    !fs.is_empty() && fs.iter().filter_map(Value::as_str).all(|f| sibling_rels.iter().any(|sr| f.starts_with(&format!("{sr}/"))))
                }));
            match &own {
                Some((id, _)) => *id == project,
                None => !only_siblings,
            }
        };
        for cm in &mut commits {
            if let Some(o) = cm.as_object_mut() {
                o.remove("files");
            }
        }
        r["commits"] = Value::Array(commits);
        r["owner"] = own.map(|(id, name)| json!({ "id": id, "name": name })).unwrap_or(Value::Null);
        r["mine"] = json!(mine);
        r["web"] = json!(web_url(r["remote"].as_str().unwrap_or("")));
        let tasks = rows_json(
            &c,
            "SELECT id, text, status FROM session_tasks WHERE sid = ?1 AND project_id = ?2
             ORDER BY abs(julianday(created_at) - julianday(?3)) LIMIT 3",
            params![r["sid"].as_str().unwrap_or(""), project, ts],
        );
        r["tasks"] = json!(tasks);
    }
    // 이 프로젝트 것을 먼저 limit 개, 나머지는 "저장소 전체" 에서만
    let (mut mine, rest): (Vec<Value>, Vec<Value>) = rows.into_iter().partition(|r| r["mine"] == true);
    mine.truncate(limit);
    let mut out = mine;
    out.extend(rest.into_iter().take(limit));
    out.sort_by(|a, b| b["ts"].as_str().cmp(&a["ts"].as_str()));
    out
}

/// 커밋 끝 trailer 에 Claude 로 만든 표시가 있나 (Co-Authored-By: Claude …, Claude-Session: …)
fn is_claude_trailer(t: &str) -> bool {
    t.split(['\x1d', '\n']).map(str::trim).any(|x| {
        let l = x.to_ascii_lowercase();
        (l.starts_with("co-authored-by:") && l.contains("claude")) || l.starts_with("claude-session:")
    })
}

/// 커밋 하나의 꼬리표 (%D: "HEAD -> main, origin/main, tag: v1") → [{name, kind}] (원격 HEAD 는 뺌)
fn refs_of(d: &str) -> Vec<Value> {
    d.split(", ")
        .map(str::trim)
        .filter(|x| !x.is_empty() && !x.ends_with("/HEAD") && *x != "HEAD")
        .map(|x| {
            if let Some(b) = x.strip_prefix("HEAD -> ") {
                json!({ "name": b, "kind": "head" })
            } else if let Some(t) = x.strip_prefix("tag: ") {
                json!({ "name": t, "kind": "tag" })
            } else if x.contains('/') {
                json!({ "name": x, "kind": "remote" })
            } else {
                json!({ "name": x, "kind": "branch" })
            }
        })
        .collect()
}

/// 저장소 나무 그림: 모든 브랜치의 최근 커밋을 위상 순서로, 커밋마다 줄(lane)과 위·아래로 잇는 줄들.
/// 줄마다 {sha, short, subject, author, at, refs, lane, pass(지나가는 줄), ins(위에서 들어오는 줄), outs(아래로 나가는 줄), push?}.
/// pushed: 세션이 올린 커밋 sha → {sid, title, ts}
pub fn graph(dir: &Path, pushed: &HashMap<String, Value>, limit: usize, rel: &str) -> Value {
    let Some(top) = git(dir, &["rev-parse", "--show-toplevel"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return json!({ "rows": [], "lanes": 0, "more": false, "error": "git 저장소가 아니에요" });
    };
    let top_p = Path::new(&top);
    // 줄마다 %x1e 로 나눈다 (trailer 에 줄바꿈이 없게 %x1d 로 잇지만, 커밋 하나를 한 덩어리로 읽으려고)
    let mut args: Vec<String> = vec![
        "log".into(),
        "--all".into(),
        "--topo-order".into(),
        format!("-n{}", limit + 1),
        "--format=%x1e%H%x1f%P%x1f%s%x1f%an%x1f%at%x1f%D%x1f%(trailers:only,unfold,separator=%x1d)".into(),
    ];
    if !rel.is_empty() {
        args.extend(["--parents".into(), "--".into(), rel.to_string()]);
    }
    let Some(out) = git(top_p, &args) else {
        return json!({ "rows": [], "lanes": 0, "more": false, "repo": top });
    };
    let mut commits: Vec<Vec<String>> =
        out.split('\x1e').map(|rec| rec.trim_end_matches(['\n', '\r']).split('\x1f').map(String::from).collect()).filter(|p: &Vec<String>| p.len() >= 6).collect();
    let more = commits.len() > limit;
    commits.truncate(limit);
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut width = 0;
    let mut rows = Vec::new();
    let free = |lanes: &mut Vec<Option<String>>| match lanes.iter().position(Option::is_none) {
        Some(i) => i,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    };
    for p in &commits {
        let sha = &p[0];
        let parents: Vec<&str> = p[1].split_whitespace().collect();
        let ins: Vec<usize> = lanes.iter().enumerate().filter(|(_, l)| l.as_deref() == Some(sha.as_str())).map(|(i, _)| i).collect();
        let lane = match ins.first() {
            Some(&i) => i,
            None => free(&mut lanes),
        };
        let pass: Vec<usize> = lanes.iter().enumerate().filter(|(i, l)| l.is_some() && !ins.contains(i)).map(|(i, _)| i).collect();
        for &i in &ins {
            lanes[i] = None;
        }
        let mut outs = Vec::new();
        for (k, par) in parents.iter().enumerate() {
            if k == 0 && lanes[lane].is_none() {
                // 첫 부모는 제 줄로 이어 간다 (다른 줄도 그 부모를 기다리면 부모 커밋에서 합쳐진다 → 본줄이 왼쪽에 남음)
                lanes[lane] = Some(par.to_string());
                outs.push(lane);
            } else if let Some(j) = lanes.iter().position(|l| l.as_deref() == Some(*par)) {
                outs.push(j);
            } else {
                let j = free(&mut lanes);
                lanes[j] = Some(par.to_string());
                outs.push(j);
            }
        }
        width = width.max(lanes.len()).max(lane + 1);
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        let mut row = json!({
            "sha": sha, "short": &sha[..sha.len().min(7)], "subject": p[2], "author": p[3], "at": iso_utc(p[4].parse().unwrap_or(0)),
            "refs": refs_of(&p[5]), "lane": lane, "pass": pass, "ins": ins, "outs": outs,
        });
        // 어디서 온 커밋인가: 세션이 올린 것(주인 프로젝트에 따라 this·other·session), Claude 표시만 있는 것(claude), 세션 밖(outside)
        let claude = p.get(6).is_some_and(|t| is_claude_trailer(t));
        let who = match pushed.get(sha) {
            Some(x) => {
                row["push"] = x.clone();
                x["who"].as_str().unwrap_or("session").to_string()
            }
            None if claude => "claude".into(),
            None => "outside".into(),
        };
        row["who"] = json!(who);
        rows.push(row);
    }
    json!({ "rows": rows, "lanes": width, "more": more, "repo": top, "rel": rel })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commit(dir: &Path, name: &str) {
        fs::write(dir.join(name), name).unwrap();
        sh(dir, &["add", name]);
        sh(dir, &["commit", "-qm", &format!("{name} 더함")]);
    }

    fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
    }

    /// 손으로 돌리는 확인: HF_PUSH_SCAN_DIR(대화 기록 폴더)을 읽기만 해서 임시 DB 에 담고 찾은 것을 찍는다
    #[test]
    #[ignore]
    fn scan_real_transcripts() {
        let Ok(dir) = std::env::var("HF_PUSH_SCAN_DIR") else { return };
        let db_path = std::env::temp_dir().join(format!("fleet-pushes-real-{}.db", std::process::id()));
        let db = Db::open(&db_path).unwrap();
        let t = std::time::Instant::now();
        let n = Scanner::new(PathBuf::from(dir)).tick(&db);
        eprintln!("찾은 push {n}개, {:.1}초", t.elapsed().as_secs_f64());
        for r in rows_json(&db.conn(), "SELECT ts, sid, cwd, ref, commits FROM pushes ORDER BY ts DESC LIMIT 8", []) {
            let commits: Vec<Value> = serde_json::from_str(r["commits"].as_str().unwrap_or("[]")).unwrap_or_default();
            eprintln!("{} {} {} {} 커밋 {}개: {}", r["ts"], &r["sid"].as_str().unwrap_or("")[..8], r["cwd"], r["ref"], commits.len(), commits.first().map(|c| c["subject"].to_string()).unwrap_or_default());
        }
        let _ = fs::remove_file(&db_path);
    }

    /// 한 저장소를 여러 프로젝트가 함께 쓸 때: 하위 폴더 프로젝트는 그 폴더를 바꾼 커밋만, 맨 위 프로젝트는 다른 프로젝트가 주인인 push 를 뺀다
    #[test]
    fn splits_shared_repo_by_folder_and_task() {
        let root = std::env::temp_dir().join(format!("fleet-pushes-shared-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let repo = root.join("mono");
        fs::create_dir_all(repo.join("app")).unwrap();
        fs::create_dir_all(repo.join("srv")).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("app/a.txt"), "a").unwrap();
        fs::write(repo.join("srv/s.txt"), "s").unwrap();
        fs::write(repo.join("README"), "r").unwrap();
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-qm", "처음"]);
        fs::write(repo.join("app/a.txt"), "a2").unwrap();
        sh(&repo, &["commit", "-qam", "앱 고침"]);
        fs::write(repo.join("srv/s.txt"), "s2").unwrap();
        sh(&repo, &["commit", "-qam", "서버 고침"]);
        let db = Db::open(&root.join("fleet.db")).unwrap();
        let path = |p: &Path| p.to_string_lossy().into_owned();
        for (name, folder) in [("앱", repo.join("app")), ("서버", repo.join("srv")), ("전체", repo.clone())] {
            db.save_project(&json!({ "name": name, "done_when": "끝", "folder": path(&folder) })).unwrap();
        }
        db.add_task("s-app", "앱 화면 고침", "human", None, None, Some(1)).unwrap();
        db.add_task("s-srv", "서버 고침", "human", None, None, Some(2)).unwrap();
        let top = toplevel(&path(&repo)).unwrap();
        let ts = crate::records::now_iso();
        for (id, sid, file) in [("a", "s-app", "app/a.txt"), ("b", "s-srv", "srv/s.txt"), ("c", "s-none", "README")] {
            let commits = json!([{ "sha": id, "short": id, "subject": file, "author": "t", "at": ts, "files": [file] }]);
            db.conn()
                .execute(
                    "INSERT INTO pushes (id, ts, sid, cwd, remote, ref, old, new, commits) VALUES (?1, ?2, ?3, ?4, '', 'main', 'x', ?1, ?5)",
                    params![id, ts, sid, top, commits.to_string()],
                )
                .unwrap();
        }
        let mine = |pid: i64, folder: &Path| -> Vec<String> {
            let mut v: Vec<String> = for_project(&db, pid, Some(&path(folder)), 10).iter().filter(|r| r["mine"] == true).filter_map(|r| r["id"].as_str().map(String::from)).collect();
            v.sort();
            v
        };
        let sc = scope(&db, 3, Some(&path(&repo)));
        assert_eq!((sc.rel.as_str(), sc.shared.len()), ("", 2), "맨 위 프로젝트, 같은 저장소를 쓰는 프로젝트 둘");
        assert_eq!(scope(&db, 1, Some(&path(&repo.join("app")))).rel, "app");
        assert_eq!(mine(1, &repo.join("app")), vec!["a"], "앱 폴더 프로젝트는 앱 폴더를 바꾼 push 만");
        assert_eq!(mine(2, &repo.join("srv")), vec!["b"]);
        assert_eq!(mine(3, &repo), vec!["c"], "맨 위 프로젝트는 다른 프로젝트가 주인인 push 를 빼고, 주인 모르는 것은 가진다");
        let all = for_project(&db, 3, Some(&path(&repo)), 10);
        assert_eq!(all.len(), 3, "저장소 전체로는 다 보인다");
        assert!(all.iter().any(|r| r["id"] == "a" && r["owner"]["name"] == "앱"), "주인 프로젝트 이름");
        assert!(all.iter().all(|r| r["commits"][0].get("files").is_none()), "바꾼 파일은 화면으로 보내지 않는다");
        // 나무 그림: 하위 폴더면 그 폴더를 바꾼 커밋만, 부모는 그 안에서 다시 이어진다
        let g = graph(&repo, &HashMap::new(), 50, "app");
        let subjects: Vec<&str> = g["rows"].as_array().unwrap().iter().filter_map(|r| r["subject"].as_str()).collect();
        assert_eq!(subjects, vec!["앱 고침", "처음"]);
        assert_eq!(g["rows"][0]["outs"], json!([0]), "건너뛴 커밋 너머 부모로 바로 잇는다");
        let _ = fs::remove_dir_all(&root);
    }

    /// git worktree 에서 한 push: cwd 는 그 worktree, repo 는 주 저장소라 주 저장소를 코드 폴더로 둔 프로젝트에서 보인다
    #[test]
    fn finds_pushes_made_from_a_worktree() {
        let root = std::env::temp_dir().join(format!("fleet-pushes-wt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (bare, work, proj) = (root.join("remote.git"), root.join("work"), root.join("projects/-wt"));
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&proj).unwrap();
        sh(&root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        sh(&work, &["init", "-q", "-b", "main"]);
        sh(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        commit(&work, "a.txt");
        sh(&work, &["push", "-q", "origin", "main"]);
        let wt = work.join(".claude/worktrees/x");
        sh(&work, &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()]);
        commit(&wt, "w.txt");
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let t0 = now();
        sh(&wt, &["push", "-q", "origin", "wt"]);
        let (work_s, wt_s) = (work.canonicalize().unwrap().to_string_lossy().into_owned(), wt.canonicalize().unwrap().to_string_lossy().into_owned());
        let sid = "11111111-2222-3333-4444-555555555555";
        let text = [
            json!({ "type": "assistant", "sessionId": sid, "cwd": wt_s, "timestamp": iso_utc(t0),
                "message": { "content": [{ "type": "tool_use", "id": "toolu_W", "name": "Bash", "input": { "command": "git push -q origin wt" } }] } }),
            json!({ "type": "user", "sessionId": sid, "cwd": wt_s, "timestamp": iso_utc(t0 + 1),
                "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_W", "content": "" }] } }),
        ]
        .iter()
        .map(|v| format!("{v}\n"))
        .collect::<String>();
        fs::write(proj.join(format!("{sid}.jsonl")), text).unwrap();
        let db = Db::open(&root.join("fleet.db")).unwrap();
        // 예전 기록: 주 저장소 칸이 빈 것 (남아 있는 worktree · 지운 Claude Code worktree)
        for (id, cwd) in [("old-wt", wt_s.clone()), ("old-gone", "/gone/app/.claude/worktrees/y".to_string()), ("old-main", work_s.clone())] {
            db.conn()
                .execute("INSERT INTO pushes (id, ts, sid, cwd, remote, ref, old, new, commits) VALUES (?1, '2026-01-01T00:00:00+00:00', 's', ?2, '', 'x', 'a', 'b', '[]')", params![id, cwd])
                .unwrap();
        }
        assert_eq!(Scanner::new(root.join("projects")).tick(&db), 1);
        let row = rows_json(&db.conn(), "SELECT cwd, repo, ref FROM pushes WHERE sid = ?1", params![sid]).pop().unwrap();
        assert_eq!(row, json!({ "cwd": wt_s, "repo": work_s, "ref": "wt" }));
        let repo = |id: &str| rows_json(&db.conn(), "SELECT repo FROM pushes WHERE id = ?1", params![id]).pop().unwrap()["repo"].clone();
        assert_eq!(repo("old-wt"), json!(work_s), "남아 있는 worktree 는 git 으로");
        assert_eq!(repo("old-gone"), json!("/gone/app"), "지운 Claude Code worktree 는 경로로");
        assert_eq!(repo("old-main"), json!(work_s));
        // 코드 폴더가 주 저장소인 프로젝트에서 보인다 (worktree 를 코드 폴더로 둔 프로젝트에서도)
        db.save_project(&json!({ "name": "앱", "done_when": "끝", "folder": work_s })).unwrap();
        let refs = |folder: &str| for_project(&db, 1, Some(folder), 10).iter().filter(|r| r["sid"] == sid).map(|r| r["ref"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(refs(&work_s), ["wt"]);
        assert_eq!(refs(&wt_s), ["wt"]);
        // 주 저장소 프로젝트와 worktree 프로젝트는 같은 저장소를 쓰는 프로젝트다
        db.save_project(&json!({ "name": "앱 복사본", "done_when": "끝", "folder": wt_s })).unwrap();
        let sc = scope(&db, 1, Some(&work_s));
        assert_eq!((sc.repo.as_deref(), sc.main.as_deref(), sc.shared.len()), (Some(work_s.as_str()), Some(work_s.as_str()), 1));
        assert_eq!(scope(&db, 2, Some(&wt_s)).main.as_deref(), Some(work_s.as_str()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_dirs_and_cleans_remotes() {
        let h = crate::job::home();
        assert_eq!(push_dir("cd ~/dev/app && git add . && git push -q origin main", "/x"), h.join("dev/app"));
        assert_eq!(push_dir("git -C /repo push", "/x"), PathBuf::from("/repo"));
        assert_eq!(push_dir("git push", "/work"), PathBuf::from("/work"));
        assert_eq!(push_dir("cd sub; git push", "/work"), PathBuf::from("/work/sub"));
        assert_eq!(clean_remote("https://me:ghp_secret@github.com/a/b.git\n"), "https://github.com/a/b.git");
        assert_eq!(web_url("git@github.com:a/b.git").as_deref(), Some("https://github.com/a/b"));
        assert_eq!(web_url("https://tok@github.com/a/b.git").as_deref(), Some("https://github.com/a/b"));
        assert_eq!(web_url("ssh://git@host:2222/a/b").as_deref(), Some("https://host/a/b"));
        assert_eq!(web_url("/local/bare.git"), None);
        assert_eq!(refs_of("HEAD -> main, origin/main, origin/HEAD, tag: v1")[0]["kind"], "head");
        assert_eq!(refs_of("HEAD -> main, origin/main, origin/HEAD, tag: v1").len(), 3);
    }

    #[test]
    fn records_pushes_from_transcripts_and_draws_tree() {
        let root = std::env::temp_dir().join(format!("fleet-pushes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (bare, work, proj) = (root.join("remote.git"), root.join("work"), root.join("projects/-work"));
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&proj).unwrap();
        sh(&root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        sh(&work, &["init", "-q", "-b", "main"]);
        sh(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        commit(&work, "a.txt");
        sh(&work, &["push", "-q", "origin", "main"]);
        commit(&work, "b.txt");
        commit(&work, "c.txt");
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let t0 = now();
        sh(&work, &["push", "-q", "origin", "main"]);
        let work_s = work.canonicalize().unwrap().to_string_lossy().into_owned();
        let sid = "11111111-2222-3333-4444-555555555555";
        let line = |v: Value| format!("{v}\n");
        let mut text = String::new();
        text += &line(json!({ "type": "assistant", "sessionId": sid, "cwd": "/", "timestamp": iso_utc(t0),
            "message": { "content": [{ "type": "tool_use", "id": "toolu_A", "name": "Bash", "input": { "command": format!("cd {work_s} && git push -q origin main") } }] } }));
        text += &line(json!({ "type": "user", "sessionId": sid, "timestamp": iso_utc(t0 + 1),
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_A", "content": "" }] } }));
        let file = proj.join(format!("{sid}.jsonl"));
        fs::write(&file, &text).unwrap();
        let db = Db::open(&root.join("fleet.db")).unwrap();
        let mut sc = Scanner::new(root.join("projects"));
        assert_eq!(sc.tick(&db), 1, "조용한 push 도 reflog 로 찾는다");
        assert_eq!(sc.tick(&db), 0, "읽은 자리부터 이어 읽어 같은 것을 다시 남기지 않는다");
        let rows = for_project(&db, 1, Some(&work_s), 10);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!((r["sid"].as_str(), r["ref"].as_str()), (Some(sid), Some("main")));
        let subjects: Vec<&str> = r["commits"].as_array().unwrap().iter().filter_map(|c| c["subject"].as_str()).collect();
        assert_eq!(subjects, vec!["c.txt 더함", "b.txt 더함"], "그 push 로 올라간 커밋만");

        // 사용자의 ! 명령으로 새 브랜치 push (다음 tick 에 이어 읽음)
        sh(&work, &["checkout", "-qb", "feat"]);
        commit(&work, "d.txt");
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let t1 = now();
        sh(&work, &["push", "-q", "origin", "feat"]);
        let mut more = String::new();
        more += &line(json!({ "type": "user", "sessionId": sid, "cwd": work_s, "timestamp": iso_utc(t1), "message": { "content": "<bash-input>git push -q origin feat</bash-input>" } }));
        more += &line(json!({ "type": "user", "sessionId": sid, "cwd": work_s, "timestamp": iso_utc(t1 + 1), "message": { "content": "<bash-stdout></bash-stdout><bash-stderr></bash-stderr>" } }));
        // 끝까지 안 쓴 줄은 다음에 읽는다
        more += "{\"type\":\"user\",\"message\":{\"content\":\"git push";
        fs::OpenOptions::new().append(true).open(&file).and_then(|mut f| std::io::Write::write_all(&mut f, more.as_bytes())).unwrap();
        assert_eq!(sc.tick(&db), 1, "! 명령의 새 브랜치 push");
        let rows = for_project(&db, 1, Some(&work_s), 10);
        assert_eq!(rows[0]["ref"], "feat");
        assert_eq!(rows[0]["old"], "", "새 브랜치는 앞 커밋이 없다");
        assert_eq!(rows[0]["commits"][0]["subject"], "d.txt 더함", "다른 원격 브랜치에 없는 커밋만");

        // 다시 켜도(새 Scanner) 읽은 자리를 기억한다
        let mut again = Scanner::new(root.join("projects"));
        assert_eq!(again.tick(&db), 0);

        // 나무 그림: main 으로 합친 뒤 두 줄
        sh(&work, &["checkout", "-q", "main"]);
        commit(&work, "e.txt");
        sh(&work, &["merge", "-q", "--no-ff", "feat", "-m", "feat 합침"]);
        let pushed: HashMap<String, Value> = rows[0]["commits"].as_array().unwrap().iter().map(|c| (c["sha"].as_str().unwrap().to_string(), json!({ "sid": sid }))).collect();
        let g = graph(&work, &pushed, 50, "");
        let rs = g["rows"].as_array().unwrap();
        assert_eq!(rs[0]["subject"], "feat 합침");
        assert_eq!(rs[0]["outs"].as_array().unwrap().len(), 2, "합친 커밋은 아래로 두 줄");
        assert_eq!(g["lanes"], 2);
        assert!(rs.iter().any(|r| r["subject"] == "d.txt 더함" && r["push"]["sid"] == sid && r["who"] == "session"), "세션이 올린 커밋 표시");
        assert!(rs.iter().any(|r| r["subject"] == "e.txt 더함" && r["who"] == "outside"), "세션 push 기록이 없는 커밋은 세션 밖");
        assert!(is_claude_trailer("Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\x1dClaude-Session: https://x"));
        assert!(!is_claude_trailer("Co-Authored-By: Kim <k@k>"));
        assert!(rs.iter().all(|r| r["lane"].as_u64().unwrap() < 2));
        assert!(rs.last().unwrap()["outs"].as_array().unwrap().is_empty(), "첫 커밋은 아래로 잇지 않는다");
        let _ = fs::remove_dir_all(&root);
    }
}
