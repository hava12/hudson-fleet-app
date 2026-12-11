//! 세션 작업 공간: 새 세션을 그 저장소의 복사본(git worktree, 커밋 안 한 변경까지 담음)에서 띄운다.
//! 원래 폴더는 그대로 두고, 끝나면 바뀐 내용을 원래 폴더에 넣거나(커밋은 안 함) 브랜치로 남기거나 버린다.
//! GitHub 는 필요 없다 (이 Mac 의 git 만). 복사본 만들기·넣기·브랜치는 맡긴 일과 같은 worktree.rs 를 쓴다.
//! 기록 폴더의 workspaces.json 에 세션 번호 → 원래 폴더·복사본을 적는다 (앱을 다시 켜도 그 세션은 복사본에서 다시 열린다)

use crate::worktree::{self, Copy, Refused};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ws {
    pub sid: String,
    /// 원래 폴더 (세션을 만들 때 고른 폴더)
    pub origin: String,
    pub copy: Copy,
    pub created: i64,
    /// 이 세션의 에이전트·이름 (도우미면 "<역할> 도우미"). 세션이 닫혀 목록에서 빠져도 복사본이 남으면 이것으로 보인다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

pub struct Workspaces {
    file: PathBuf,
    dir: PathBuf,
    list: Mutex<Vec<Ws>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Workspaces {
    pub fn open(data: &Path) -> Self {
        let file = data.join("workspaces.json");
        let list = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { file, dir: data.join("workspaces"), list: Mutex::new(list) }
    }

    fn save(&self, list: &[Ws]) {
        let tmp = self.file.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_string_pretty(list).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }

    /// 원래 폴더의 지금 모습으로 복사본을 만든다 (git 저장소여야 함)
    pub fn create(&self, origin: &str) -> Result<Copy, String> {
        let base = crate::assign::git_base(origin).ok_or("git 저장소(커밋이 있는)에서만 새 작업 공간을 만들 수 있어요")?;
        let name = Path::new(origin).file_name().and_then(|n| n.to_str()).unwrap_or("repo").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect::<String>();
        let root = self.dir.join(format!("{}-{}", if name.is_empty() { "repo" } else { &name }, crate::now()));
        worktree::create(Path::new(origin), &root, &base)
    }

    pub fn attach(&self, sid: &str, origin: &str, copy: Copy) {
        let mut l = lock(&self.list);
        l.retain(|w| w.sid != sid);
        l.push(Ws { sid: sid.to_string(), origin: origin.to_string(), copy, created: crate::now(), agent: None, title: None });
        self.save(&l);
    }

    /// 에이전트·이름을 적는다 (닫힌 뒤에도 목록에 그 이름으로)
    pub fn label(&self, sid: &str, agent: &str, title: &str) {
        let mut l = lock(&self.list);
        let Some(w) = l.iter_mut().find(|w| w.sid == sid) else { return };
        w.agent = Some(agent.to_string());
        w.title = Some(title.to_string());
        self.save(&l);
    }

    pub fn all(&self) -> Vec<Ws> {
        lock(&self.list).clone()
    }

    pub fn get(&self, sid: &str) -> Option<Ws> {
        lock(&self.list).iter().find(|w| w.sid == sid).cloned()
    }

    /// 같은 복사본을 다른 세션 번호로 (이어 연 대화의 번호가 바뀌었을 때). 복사본은 그대로
    pub fn rekey(&self, from: &str, to: &str) {
        let mut l = lock(&self.list);
        if !l.iter().any(|w| w.sid == from) {
            return;
        }
        l.retain(|w| w.sid != to);
        for w in l.iter_mut().filter(|w| w.sid == from) {
            w.sid = to.to_string();
        }
        self.save(&l);
    }

    /// 바뀐 내용을 원래 폴더에 넣는다 (커밋은 안 함) → 넣은 파일들
    pub fn merge(&self, sid: &str) -> Result<Vec<String>, String> {
        let w = self.get(sid).ok_or("작업 공간이 아니에요")?;
        worktree::bring_back(&w.copy).map_err(|e| match e {
            Refused::Conflict(files) => format!(
                "원래 폴더에서 같은 곳이 그새 바뀌어 넣지 못했어요{}. 세션에게 원래 폴더의 최신 내용에 맞춰 달라고 하거나, 브랜치로 남겨 직접 합쳐 주세요",
                if files.is_empty() { String::new() } else { format!(" ({})", files.join(", ")) }
            ),
            Refused::Failed(e) => e,
        })
    }

    /// 지금 모습을 `hudson/session-<짧은 번호>` 브랜치로 남긴다 → 브랜치 이름
    pub fn keep(&self, sid: &str, msg: &str) -> Result<String, String> {
        let w = self.get(sid).ok_or("작업 공간이 아니에요")?;
        worktree::keep_branch_as(&w.copy, &format!("hudson/session-{}", &sid[..sid.len().min(8)]), msg)
    }

    /// 복사본을 지우고 기록에서 뺀다
    pub fn discard(&self, sid: &str) {
        let mut l = lock(&self.list);
        if let Some(w) = l.iter().find(|w| w.sid == sid) {
            worktree::discard(Path::new(&w.copy.root));
        }
        l.retain(|w| w.sid != sid);
        self.save(&l);
    }

    /// 만들 때 모습에서 바뀐 것이 없으면(또는 복사본이 이미 없으면) 지우고 기록에서 뺀다 → 지웠나.
    /// 부탁마다 새로인 도우미가 닫힐 때: 그 대화는 다시 열리지 않으니 빈 복사본만 쌓인다. 바뀐 것이 있으면 사람이 고르게 둔다
    pub fn discard_if_clean(&self, sid: &str) -> bool {
        let Some(w) = self.get(sid) else { return false };
        let v = worktree::changes(&w.copy, 1);
        let gone = v["gone"] == true;
        let clean = v.get("error").is_none() && v["stat"].as_str().is_some_and(|s| s.trim().is_empty()) && v["new_files"].as_array().is_some_and(|a| a.is_empty());
        if gone || clean {
            self.discard(sid);
        }
        gone || clean
    }

    /// 만들다 만 복사본 정리 (세션을 띄우지 못했을 때)
    pub fn drop_copy(&self, copy: &Copy) {
        worktree::discard(Path::new(&copy.root));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) {
        let o = Command::new("git").arg("-C").arg(dir).args(["-c", "user.email=t@t", "-c", "user.name=t"]).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    #[test]
    fn discards_only_clean_copies() {
        let dir = std::env::temp_dir().join(format!("fleet-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        sh(&repo, &["init", "-q"]);
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-q", "-m", "처음"]);
        let ws = Workspaces::open(&dir.join("data"));
        let origin = repo.to_string_lossy().into_owned();
        // 바뀐 것 없음 → 지움
        let c = ws.create(&origin).unwrap();
        let root = c.root.clone();
        ws.attach("s1", &origin, c);
        assert!(ws.discard_if_clean("s1"));
        assert!(ws.get("s1").is_none() && !Path::new(&root).exists());
        // 고친 파일 → 둠
        let c = ws.create(&origin).unwrap();
        std::fs::write(Path::new(&c.dir).join("a.txt"), "b\n").unwrap();
        let root = c.root.clone();
        ws.attach("s2", &origin, c);
        assert!(!ws.discard_if_clean("s2"));
        assert!(ws.get("s2").is_some() && Path::new(&root).exists());
        // 새 파일만 → 둠
        let c = ws.create(&origin).unwrap();
        std::fs::write(Path::new(&c.dir).join("new.txt"), "n\n").unwrap();
        ws.attach("s3", &origin, c);
        assert!(!ws.discard_if_clean("s3"));
        // 복사본이 이미 없음 → 기록만 뺌
        let c = ws.create(&origin).unwrap();
        let root = c.root.clone();
        ws.attach("s4", &origin, c);
        let _ = std::fs::remove_dir_all(&root);
        assert!(ws.discard_if_clean("s4") && ws.get("s4").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
