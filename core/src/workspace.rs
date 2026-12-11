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
        l.push(Ws { sid: sid.to_string(), origin: origin.to_string(), copy, created: crate::now() });
        self.save(&l);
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

    /// 만들다 만 복사본 정리 (세션을 띄우지 못했을 때)
    pub fn drop_copy(&self, copy: &Copy) {
        worktree::discard(Path::new(&copy.root));
    }
}
