//! 맡긴 일(고치기)의 프로젝트 복사본: git worktree 로 원래 폴더와 따로 일하고, 승인하면 바뀐 내용을 원래 폴더에 넣는다.
//!
//! - 만들기: 맡길 때의 모습(커밋 안 한 변경까지 담은 `git stash create`, 없으면 HEAD)으로 `git worktree add --detach`.
//!   원래 폴더의 추적 안 되는 새 파일(무시 목록 밖)도 넣고, 무시 목록 안의 `.env` 류 파일과 `node_modules` 는
//!   APFS 복제로 넣는다 (내용을 복사하지 않아 공간을 거의 쓰지 않음). 빌드 결과(target, dist …)는 넣지 않는다.
//! - 처음 모습(start): 다 만든 뒤의 상태를 커밋 객체로 적고 복사본의 HEAD·index 로 삼는다.
//!   바뀐 내용은 늘 start 와 지금 복사본의 차이라, 원래 폴더에서 다른 세션이 고친 것은 섞이지 않는다.
//! - 넣기: 그 차이를 원래 폴더에 `git apply` (커밋은 하지 않음). 그사이 같은 곳이 바뀌어 안 들어가면 아무것도 넣지 않고 알린다.
//! - 브랜치로 남기기: 맡길 때의 HEAD 위에 지금 복사본 모습을 커밋해 `hudson/task-<번호>` 브랜치로 둔다 (원래 폴더는 그대로).
//! - 지우기: 복사본 폴더를 지우고 `git worktree prune`.
//!
//! 복사본 안에서 도는 git 은 저장소 훅을 돌리지 않는다 (`core.hooksPath=/dev/null`).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// 복사본에 넣는 추적 안 되는 새 파일은 이만큼까지
const MAX_UNTRACKED: usize = 5_000;

/// 복사본 하나 (맡긴 일 줄의 wt 칸에 JSON 으로 적는다)
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Copy {
    /// 복사본 맨 위 (원래 저장소 맨 위에 해당)
    pub root: String,
    /// 원래 저장소 맨 위
    pub top: String,
    /// 복사본 안에서 일할 폴더 (원래 폴더가 저장소 안쪽 폴더면 그 자리)
    pub dir: String,
    /// 다 만든 뒤의 모습 (커밋). 바뀐 내용은 이것과 비교한다
    pub start: String,
    /// 맡길 때 원래 저장소의 HEAD (브랜치로 남길 때 그 위에 얹는다)
    pub head: Option<String>,
}

/// 원래 폴더에 넣지 못한 까닭
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// 그사이 원래 폴더에서 같은 곳이 바뀜 (걸린 파일들)
    Conflict(Vec<String>),
    Failed(String),
}

type Env<'a> = [(&'a str, &'a OsStr)];

fn run(dir: &Path, args: &[&str], env: &Env) -> Result<Vec<u8>, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(["-c", "core.hooksPath=/dev/null", "-c", "core.quotePath=false"]).args(args);
    for (k, v) in env {
        c.env(k, v);
    }
    let o = c.output().map_err(|e| format!("git 을 실행하지 못했어요: {e}"))?;
    if o.status.success() {
        Ok(o.stdout)
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    run(dir, args, &[]).map(|o| String::from_utf8_lossy(&o).trim_end().to_string())
}

fn lines0(out: &[u8]) -> impl Iterator<Item = String> + '_ {
    out.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned())
}

/// 그 폴더가 커밋이 하나라도 있는 git 저장소 안인가 (복사본을 만들 수 있나)
pub fn can_copy(folder: &Path) -> bool {
    git(folder, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok_and(|h| !h.is_empty())
}

/// 복사본을 만든다. base 는 맡길 때의 모습 (커밋 id). 실패하면 만들다 만 것은 지운다
pub fn create(origin: &Path, root: &Path, base: &str) -> Result<Copy, String> {
    let origin = origin.canonicalize().map_err(|e| format!("폴더를 찾지 못했어요: {e}"))?;
    let top = PathBuf::from(git(&origin, &["rev-parse", "--show-toplevel"])?);
    let rel = origin.strip_prefix(&top).map(Path::to_path_buf).unwrap_or_default();
    let head = git(&top, &["rev-parse", "--verify", "-q", "HEAD"]).ok().filter(|h| !h.is_empty());
    discard(root);
    let parent = root.parent().ok_or("복사본 자리가 올바르지 않아요")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("복사본 폴더를 만들지 못했어요: {e}"))?;
    let root = parent.canonicalize().map_err(|e| e.to_string())?.join(root.file_name().unwrap_or_default());
    git(&top, &["worktree", "add", "--detach", "-q", &root.to_string_lossy(), base])?;
    let made = (|| -> Result<Copy, String> {
        bring_untracked(&top, &root);
        bring_extras(&top, &root);
        let tree = with_index(&root, |env| run(&root, &["write-tree"], env))?;
        let tree = String::from_utf8_lossy(&tree).trim().to_string();
        let start = commit_tree(&root, &tree, "HEAD", "hudson-fleet: 맡긴 일 복사본의 처음 모습")?;
        // 복사본의 HEAD·index 를 처음 모습으로: 그 안에서 git status·diff 를 보면 맡긴 일이 바꾼 것만 보인다
        git(&root, &["update-ref", "--no-deref", "HEAD", &start])?;
        git(&root, &["read-tree", &start])?;
        let _ = git(&root, &["update-index", "-q", "--refresh"]);
        Ok(Copy {
            root: root.to_string_lossy().into_owned(),
            top: top.to_string_lossy().into_owned(),
            // 빈 경로를 붙이면 끝에 / 가 붙는다
            dir: if rel.as_os_str().is_empty() { root.clone() } else { root.join(&rel) }.to_string_lossy().into_owned(),
            start,
            head,
        })
    })();
    if made.is_err() {
        discard(&root);
    }
    made
}

/// 원래 폴더의 추적 안 되는 새 파일(무시 목록 밖)을 복사본에 넣는다 (그 일을 남긴 세션이 막 만든 파일)
fn bring_untracked(top: &Path, root: &Path) {
    let Ok(out) = run(top, &["ls-files", "--others", "--exclude-standard", "-z"], &[]) else { return };
    for f in lines0(&out).take(MAX_UNTRACKED) {
        copy_entry(&top.join(&f), &root.join(&f));
    }
}

/// 무시 목록 안의 것 중 일하는 데 필요한 것: `.env` 류 설정 파일, `node_modules` (APFS 복제)
fn bring_extras(top: &Path, root: &Path) {
    let Ok(out) = run(top, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"], &[]) else { return };
    for e in lines0(&out) {
        let is_dir = e.ends_with('/');
        let rel = Path::new(e.trim_end_matches('/'));
        let Some(name) = rel.file_name().and_then(OsStr::to_str) else { continue };
        if is_dir && name == "node_modules" {
            clone_dir(&top.join(rel), &root.join(rel));
        } else if !is_dir && name.starts_with(".env") {
            copy_entry(&top.join(rel), &root.join(rel));
        }
    }
}

/// 파일 하나를 옮겨 적는다 (macOS 에서 std::fs::copy 는 같은 디스크면 APFS 복제). 링크는 링크로
fn copy_entry(src: &Path, dst: &Path) {
    let Ok(m) = std::fs::symlink_metadata(src) else { return };
    if let Some(p) = dst.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if m.file_type().is_symlink() {
        #[cfg(unix)]
        if let Ok(to) = std::fs::read_link(src) {
            let _ = std::os::unix::fs::symlink(to, dst);
        }
    } else if m.is_file() {
        let _ = std::fs::copy(src, dst);
    }
}

/// 폴더를 통째로 APFS 복제한다 (내용을 복사하지 않고, 바뀐 곳만 따로 적힌다). 다른 디스크라 안 되면 넣지 않는다
#[cfg(target_os = "macos")]
fn clone_dir(src: &Path, dst: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(s), Ok(d)) = (std::ffi::CString::new(src.as_os_str().as_bytes()), std::ffi::CString::new(dst.as_os_str().as_bytes())) else {
        return;
    };
    if let Some(p) = dst.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    // SAFETY: 두 경로 모두 NUL 로 끝나는 C 문자열이고, clonefile 은 그 경로만 읽는다
    unsafe {
        libc::clonefile(s.as_ptr(), d.as_ptr(), 0);
    }
}

#[cfg(not(target_os = "macos"))]
fn clone_dir(_: &Path, _: &Path) {}

static NEXT_INDEX: AtomicUsize = AtomicUsize::new(0);

/// 복사본의 지금 모습을 임시 index 에 담고(`git add -A`) f 를 부른다. 복사본의 진짜 index 는 건드리지 않는다
fn with_index<T>(root: &Path, f: impl FnOnce(&Env) -> Result<T, String>) -> Result<T, String> {
    let idx = std::env::temp_dir().join(format!("hf-index-{}-{}", std::process::id(), NEXT_INDEX.fetch_add(1, Ordering::Relaxed)));
    // 복사본의 index 를 바탕으로 하면 파일 정보가 있어 빠르다
    if let Ok(real) = git(root, &["rev-parse", "--git-path", "index"]) {
        let real = if Path::new(&real).is_absolute() { PathBuf::from(real) } else { root.join(real) };
        let _ = std::fs::copy(real, &idx);
    }
    let env = [("GIT_INDEX_FILE", idx.as_os_str())];
    let r = run(root, &["add", "-A"], &env).and_then(|_| f(&env));
    let _ = std::fs::remove_file(&idx);
    r
}

/// 커밋 객체를 만든다 (브랜치는 움직이지 않음). 이름·메일이 설정되지 않은 저장소면 hudson-fleet 이름으로
fn commit_tree(root: &Path, tree: &str, parent: &str, msg: &str) -> Result<String, String> {
    let args = ["commit-tree", tree, "-p", parent, "-m", msg];
    if let Ok(c) = git(root, &args) {
        return Ok(c.trim().to_string());
    }
    let (name, mail) = (OsStr::new("hudson-fleet"), OsStr::new("hudson-fleet@localhost"));
    let env = [("GIT_AUTHOR_NAME", name), ("GIT_AUTHOR_EMAIL", mail), ("GIT_COMMITTER_NAME", name), ("GIT_COMMITTER_EMAIL", mail)];
    run(root, &args, &env).map(|o| String::from_utf8_lossy(&o).trim().to_string())
}

/// 넣을 바뀐 내용: (원래 폴더에 적용할 patch, 바뀐 파일들)
fn staged(c: &Copy) -> Result<(Vec<u8>, Vec<String>), String> {
    let root = Path::new(&c.root);
    with_index(root, |env| {
        let patch = run(
            root,
            &["diff", "--cached", "--binary", "--no-ext-diff", "--no-textconv", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", &c.start],
            env,
        )?;
        let files = run(root, &["diff", "--cached", "--name-only", "-z", &c.start], env)?;
        Ok((patch, lines0(&files).collect()))
    })
}

/// 맡긴 일이 복사본에서 바꾼 것 (화면용). max 를 넘는 diff 는 자른다
pub fn changes(c: &Copy, max: usize) -> Value {
    let root = Path::new(&c.root);
    if !root.is_dir() {
        return json!({ "git": true, "copy": true, "gone": true });
    }
    let r = with_index(root, |env| {
        let stat = run(root, &["diff", "--cached", "--stat", "--no-color", &c.start], env)?;
        let diff = run(root, &["diff", "--cached", "--no-ext-diff", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", &c.start], env)?;
        let added = run(root, &["diff", "--cached", "--name-only", "--diff-filter=A", "-z", &c.start], env)?;
        Ok((stat, diff, added))
    });
    match r {
        Ok((stat, diff, added)) => {
            let mut diff = String::from_utf8_lossy(&diff).into_owned();
            let truncated = diff.len() > max;
            if truncated {
                let mut end = max;
                while !diff.is_char_boundary(end) {
                    end -= 1;
                }
                diff.truncate(end);
            }
            let new_files: Vec<String> = lines0(&added).take(50).collect();
            json!({
                "git": true, "copy": true, "stat": String::from_utf8_lossy(&stat).trim_end(), "diff": diff,
                "truncated": truncated, "new_files": new_files,
            })
        }
        Err(e) => json!({ "git": true, "copy": true, "error": e }),
    }
}

/// 폴더의 git 정보 (새 세션 창에 보이려고): {git, top, branch, head, dirty(바뀐 파일 수, 200 까지), commits(커밋이 있나)}
pub fn info(folder: &Path) -> Value {
    if !folder.is_dir() {
        return json!({ "git": false, "exists": false });
    }
    let Ok(top) = git(folder, &["rev-parse", "--show-toplevel"]) else {
        return json!({ "git": false, "exists": true });
    };
    let top = PathBuf::from(top);
    let branch = git(&top, &["branch", "--show-current"]).ok().filter(|b| !b.is_empty());
    let head = git(&top, &["rev-parse", "--short", "HEAD"]).ok().filter(|h| !h.is_empty());
    let dirty = run(&top, &["status", "--porcelain", "-uall"], &[]).map(|o| String::from_utf8_lossy(&o).lines().take(200).count()).unwrap_or(0);
    json!({ "git": true, "exists": true, "top": top, "branch": branch, "head": head, "dirty": dirty, "commits": head.is_some() })
}

/// 복사본이 아닌 폴더에서 바뀐 것: 마지막 커밋(HEAD)과 지금 작업 폴더의 차이 (새 파일 포함, 실제 index 는 건드리지 않음). 모양은 changes 와 같다
pub fn folder_changes(folder: &Path, max: usize) -> Value {
    let Ok(top) = git(folder, &["rev-parse", "--show-toplevel"]) else {
        return json!({ "git": false });
    };
    let top = PathBuf::from(top);
    if !can_copy(&top) {
        return json!({ "git": true, "copy": false, "error": "아직 커밋이 없는 저장소예요" });
    }
    let r = with_index(&top, |env| {
        let stat = run(&top, &["diff", "--cached", "--stat", "--no-color", "HEAD"], env)?;
        let diff = run(&top, &["diff", "--cached", "--no-ext-diff", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", "HEAD"], env)?;
        let added = run(&top, &["diff", "--cached", "--name-only", "--diff-filter=A", "-z", "HEAD"], env)?;
        Ok((stat, diff, added))
    });
    match r {
        Ok((stat, diff, added)) => {
            let mut diff = String::from_utf8_lossy(&diff).into_owned();
            let truncated = diff.len() > max;
            if truncated {
                let mut end = max;
                while !diff.is_char_boundary(end) {
                    end -= 1;
                }
                diff.truncate(end);
            }
            let new_files: Vec<String> = lines0(&added).take(50).collect();
            json!({ "git": true, "copy": false, "top": top, "stat": String::from_utf8_lossy(&stat).trim_end(), "diff": diff, "truncated": truncated, "new_files": new_files })
        }
        Err(e) => json!({ "git": true, "copy": false, "error": e }),
    }
}

/// 바뀐 내용을 원래 폴더에 넣는다 (커밋은 하지 않음) → 넣은 파일들. 하나라도 안 들어가면 아무것도 넣지 않는다
pub fn bring_back(c: &Copy) -> Result<Vec<String>, Refused> {
    if !Path::new(&c.root).is_dir() {
        return Err(Refused::Failed("복사본이 없어요 (이미 정리됐어요)".into()));
    }
    let (patch, files) = staged(c).map_err(Refused::Failed)?;
    if patch.is_empty() {
        return Ok(Vec::new());
    }
    let tmp = std::env::temp_dir().join(format!("hf-patch-{}-{}", std::process::id(), NEXT_INDEX.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&tmp, &patch).map_err(|e| Refused::Failed(e.to_string()))?;
    let top = Path::new(&c.top);
    let file = tmp.to_string_lossy().into_owned();
    let r = match run(top, &["apply", "--check", "--whitespace=nowarn", &file], &[]) {
        Err(e) => Err(Refused::Conflict(conflicts(&e, &files))),
        Ok(_) => run(top, &["apply", "--whitespace=nowarn", &file], &[]).map(|_| files).map_err(Refused::Failed),
    };
    let _ = std::fs::remove_file(&tmp);
    r
}

/// git apply 의 오류에서 걸린 파일을 고른다 ("error: patch failed: a.rs:3", "error: b.txt: already exists in working directory")
fn conflicts(err: &str, files: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in err.lines() {
        let Some(rest) = line.strip_prefix("error: ") else { continue };
        let path = match rest.strip_prefix("patch failed: ") {
            Some(p) => p.rsplit_once(':').map_or(p, |(f, _)| f),
            None => rest.split(": ").next().unwrap_or(""),
        };
        if files.iter().any(|f| f == path) && !out.iter().any(|o| o == path) {
            out.push(path.to_string());
        }
    }
    out
}

/// 지금 복사본 모습을 맡길 때의 HEAD 위에 커밋해 `hudson/task-<번호>` 브랜치로 남긴다 → 브랜치 이름
pub fn keep_branch(c: &Copy, task: i64, msg: &str) -> Result<String, String> {
    keep_branch_as(c, &format!("hudson/task-{task}"), msg)
}

/// 지금 복사본 모습을 맡길 때의 HEAD 위에 커밋해 `<이름>` 브랜치로 남긴다 (있으면 -2, -3 …) → 브랜치 이름
pub fn keep_branch_as(c: &Copy, base_name: &str, msg: &str) -> Result<String, String> {
    let root = Path::new(&c.root);
    if !root.is_dir() {
        return Err("복사본이 없어요 (이미 정리됐어요)".into());
    }
    let tree = with_index(root, |env| run(root, &["write-tree"], env))?;
    let tree = String::from_utf8_lossy(&tree).trim().to_string();
    let parent = c.head.clone().unwrap_or_else(|| c.start.clone());
    let commit = commit_tree(root, &tree, &parent, msg)?;
    let top = Path::new(&c.top);
    let mut name = base_name.to_string();
    let mut n = 2;
    while git(top, &["rev-parse", "--verify", "-q", &format!("refs/heads/{name}")]).is_ok() {
        if n > 99 {
            return Err("남길 브랜치 이름을 정하지 못했어요".into());
        }
        name = format!("{base_name}-{n}");
        n += 1;
    }
    git(top, &["branch", &name, &commit])?;
    Ok(name)
}

/// 복사본을 지운다 (git 의 복사본 목록도 정리). 없으면 아무것도 안 한다
pub fn discard(root: &Path) {
    if std::fs::symlink_metadata(root).is_err() {
        return;
    }
    // 원래 저장소: 복사본의 .git 파일에 적힌 "gitdir: <저장소>/.git/worktrees/<이름>"
    let common = std::fs::read_to_string(root.join(".git"))
        .ok()
        .and_then(|s| s.trim().strip_prefix("gitdir:").map(|g| PathBuf::from(g.trim())))
        .and_then(|g| g.parent()?.parent().map(Path::to_path_buf));
    let _ = std::fs::remove_dir_all(root);
    if let Some(common) = common {
        let _ = Command::new("git").arg("--git-dir").arg(&common).args(["worktree", "prune"]).output();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    #[test]
    fn copies_works_apart_and_brings_back() {
        let dir = std::env::temp_dir().join(format!("fleet-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        write(&repo.join(".gitignore"), ".env\nnode_modules/\ntarget/\n");
        write(&repo.join("a.txt"), "하나\n둘\n셋\n");
        write(&repo.join("web/b.txt"), "b\n");
        sh(&repo, &["init", "-q"]);
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-q", "-m", "처음"]);
        // 맡길 때: 커밋 안 한 변경, 새 파일, 무시 목록의 .env·node_modules·target
        write(&repo.join("a.txt"), "하나\n둘\n셋\n넷\n");
        write(&repo.join("new.txt"), "세션이 막 만든 것\n");
        write(&repo.join(".env"), "KEY=1\n");
        write(&repo.join("web/node_modules/m/index.js"), "x\n");
        write(&repo.join("target/big.bin"), "build\n");
        assert!(can_copy(&repo) && !can_copy(&dir));

        let base = sh(&repo, &["stash", "create"]).trim().to_string();
        let root = dir.join("wt/t1");
        // 저장소 안쪽 폴더(web)에서 맡겨도 복사본은 저장소 전체, 일할 폴더는 그 안쪽
        let c = create(&repo.join("web"), &root, &base).unwrap();
        let root = PathBuf::from(&c.root);
        assert_eq!(PathBuf::from(&c.dir), root.join("web"));
        assert_eq!(read(&root.join("a.txt")), "하나\n둘\n셋\n넷\n");
        assert_eq!(read(&root.join("new.txt")), "세션이 막 만든 것\n");
        assert_eq!(read(&root.join(".env")), "KEY=1\n");
        #[cfg(target_os = "macos")]
        assert_eq!(read(&root.join("web/node_modules/m/index.js")), "x\n");
        assert!(!root.join("target").exists(), "빌드 결과는 넣지 않는다");
        assert_eq!(changes(&c, 10_000)["stat"], "", "처음에는 바뀐 것이 없다");
        assert_eq!(sh(&root, &["status", "--porcelain"]), "", "복사본 안의 git status 도 깨끗하다");

        // 맡긴 일이 복사본에서 고치고, 그사이 원래 폴더에서 다른 세션이 다른 파일을 고친다
        write(&root.join("a.txt"), "하나\n둘(고침)\n셋\n넷\n");
        write(&root.join("web/c.txt"), "맡긴 일이 만든 것\n");
        write(&root.join("web/node_modules/m/index.js"), "복사본에서만\n");
        write(&repo.join("web/b.txt"), "다른 세션\n");
        let ch = changes(&c, 10_000);
        let stat = ch["stat"].as_str().unwrap();
        assert!(stat.contains("a.txt") && stat.contains("web/c.txt") && !stat.contains("b.txt"), "{stat}");
        assert_eq!(ch["new_files"], json!(["web/c.txt"]));
        assert_eq!(read(&repo.join("a.txt")), "하나\n둘\n셋\n넷\n", "원래 폴더는 그대로");
        #[cfg(target_os = "macos")]
        assert_eq!(read(&repo.join("web/node_modules/m/index.js")), "x\n", "복제본을 고쳐도 원래 것은 그대로");

        // 넣기: 원래 폴더에 들어가고, 다른 세션이 고친 것도 그대로
        let files = bring_back(&c).unwrap();
        assert_eq!(files, vec!["a.txt", "web/c.txt"]);
        assert_eq!(read(&repo.join("a.txt")), "하나\n둘(고침)\n셋\n넷\n");
        assert_eq!(read(&repo.join("web/c.txt")), "맡긴 일이 만든 것\n");
        assert_eq!(read(&repo.join("web/b.txt")), "다른 세션\n");
        discard(&root);
        assert!(!root.exists());
        assert_eq!(sh(&repo, &["worktree", "list", "--porcelain"]).matches("worktree ").count(), 1, "git 의 복사본 목록도 정리");

        // 같은 줄을 양쪽에서 고치면 넣지 않고 알린다 → 브랜치로 남길 수 있다
        let base = sh(&repo, &["stash", "create"]).trim().to_string();
        let c = create(&repo, &dir.join("wt/t2"), &base).unwrap();
        let root = PathBuf::from(&c.root);
        write(&root.join("a.txt"), "하나\n둘(복사본)\n셋\n넷\n");
        write(&repo.join("a.txt"), "하나\n둘(원래)\n셋\n넷\n");
        assert_eq!(bring_back(&c), Err(Refused::Conflict(vec!["a.txt".into()])));
        assert_eq!(read(&repo.join("a.txt")), "하나\n둘(원래)\n셋\n넷\n", "아무것도 넣지 않는다");
        let branch = sh(&repo, &["symbolic-ref", "--short", "HEAD"]);
        let name = keep_branch(&c, 7, "맡긴 일 #7").unwrap();
        assert_eq!(name, "hudson/task-7");
        assert_eq!(sh(&repo, &["show", "hudson/task-7:a.txt"]), "하나\n둘(복사본)\n셋\n넷\n");
        assert_eq!(sh(&repo, &["rev-parse", "hudson/task-7^"]).trim(), c.head.as_deref().unwrap(), "맡길 때의 HEAD 위에");
        assert_eq!(keep_branch(&c, 7, "다시").unwrap(), "hudson/task-7-2");
        assert_eq!(sh(&repo, &["symbolic-ref", "--short", "HEAD"]), branch, "지금 브랜치는 그대로");
        discard(&root);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_conflicting_files() {
        let files = vec!["a.rs".to_string(), "b.txt".to_string()];
        let err = "error: patch failed: a.rs:3\nerror: a.rs: patch does not apply\nerror: b.txt: already exists in working directory";
        assert_eq!(conflicts(err, &files), files);
        assert!(conflicts("fatal: something", &files).is_empty());
    }
}
