//! 이 앱이 띄우는 `claude -p`(맡긴 일·구조도·보안 점검)의 울타리.
//!
//! - 명령(Bash)은 Claude Code 샌드박스(macOS 는 seatbelt) 안에서만 돈다 (`--settings` 로 이 실행에만 켠다).
//!   쓰기는 정한 곳만(Claude Code 는 일하는 폴더·임시 폴더를 기본으로 열어 둠), 비밀 폴더 읽기와 네트워크는 막고,
//!   `allowUnsandboxedCommands: false` 로 샌드박스 밖에서 다시 돌리는 길도 막는다.
//!   명령 앞머리로 막는 규칙(git commit 등)만으로는 `git log --output=…` 같은 우회를 다 막지 못해서 OS 수준으로 막는다.
//! - 파일 읽기 도구(Read·Grep·Glob)는 샌드박스 밖이라, 같은 비밀 폴더를 Read 막기 규칙으로도 막는다.

use serde_json::json;
use std::path::Path;

/// 읽지 못하게 할 곳 (집 폴더 기준): 열쇠·토큰·다른 대화 기록
const SECRET_HOME: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gh",
    ".netrc",
    ".docker/config.json",
    ".kube",
    ".codex/auth.json",
    ".claude/.credentials.json",
    ".claude/projects",
    "Library/Keychains",
];
/// 앱 기록 폴더 안에서 읽지 못하게 할 것 (복사본 폴더 worktrees/ 는 일하는 곳이라 뺀다)
const SECRET_DATA: &[&str] = &["secret", "fleet.db", "fleet.db-wal", "fleet.db-shm", "logs", "artifacts", "settings.json", "terms.json", "outbox"];
/// 고치기에서 패키지를 받을 수 있는 곳 (그 밖의 네트워크는 막는다. github.com 은 push 로 내보낼 수 있어 뺀다)
const REGISTRIES: &[&str] = &[
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "crates.io",
    "index.crates.io",
    "static.crates.io",
    "pypi.org",
    "files.pythonhosted.org",
    "proxy.golang.org",
    "sum.golang.org",
    "rubygems.org",
];
/// 고치기에서 빌드 도구가 쓰는 캐시 (집 폴더 기준)
const CACHES: &[&str] = &[".cargo/registry", ".cargo/git", ".npm", ".cache", "Library/Caches"];

pub fn secret_paths(home: &Path, data: &Path) -> Vec<String> {
    SECRET_HOME
        .iter()
        .map(|p| home.join(p))
        .chain(SECRET_DATA.iter().map(|p| data.join(p)))
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// Read 막기 규칙: 그 파일과 그 안의 모든 것 (절대 경로는 권한 규칙에서 `//` 로 시작한다)
pub fn deny_reads(home: &Path, data: &Path) -> Vec<String> {
    secret_paths(home, data).into_iter().flat_map(|p| [format!("Read(/{p})"), format!("Read(/{p}/**)")]).collect()
}

/// 읽기만 하는 실행 (조사 맡기기·구조도·보안 점검): 일하는 폴더에도 쓰지 못하고(임시 폴더만 됨), 네트워크도 막는다
pub fn read_only(folder: &Path, home: &Path, data: &Path) -> String {
    json!({ "sandbox": {
        "enabled": true, "autoAllowBashIfSandboxed": true, "allowUnsandboxedCommands": false,
        "filesystem": { "denyWrite": [folder.to_string_lossy()], "denyRead": secret_paths(home, data) },
        "network": { "allowedDomains": [] },
    } })
    .to_string()
}

/// 고치는 실행: 복사본(없으면 일하는 폴더)과 빌드 캐시에만 쓰고, 원래 저장소는 막고, 네트워크는 패키지 저장소만
pub fn editing(work_root: &Path, origin: Option<&Path>, home: &Path, data: &Path) -> String {
    let mut allow: Vec<String> = vec![work_root.to_string_lossy().into_owned()];
    allow.extend(CACHES.iter().map(|c| home.join(c).to_string_lossy().into_owned()));
    let deny: Vec<String> = origin.filter(|o| *o != work_root).map(|o| o.to_string_lossy().into_owned()).into_iter().collect();
    json!({ "sandbox": {
        "enabled": true, "autoAllowBashIfSandboxed": true, "allowUnsandboxedCommands": false,
        "filesystem": { "allowWrite": allow, "denyWrite": deny, "denyRead": secret_paths(home, data) },
        "network": { "allowedDomains": REGISTRIES },
    } })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn fences_reads_writes_and_network() {
        let (home, data) = (Path::new("/Users/me"), Path::new("/Users/me/.hudson-fleet-app"));
        let r: Value = serde_json::from_str(&read_only(Path::new("/Users/me/dev/app"), home, data)).unwrap();
        let sb = &r["sandbox"];
        assert_eq!((sb["enabled"].as_bool(), sb["allowUnsandboxedCommands"].as_bool()), (Some(true), Some(false)));
        assert_eq!(sb["filesystem"]["denyWrite"], serde_json::json!(["/Users/me/dev/app"]));
        assert_eq!(sb["network"]["allowedDomains"], serde_json::json!([]));
        let reads = sb["filesystem"]["denyRead"].as_array().unwrap();
        assert!(reads.contains(&"/Users/me/.ssh".into()) && reads.contains(&"/Users/me/.hudson-fleet-app/secret".into()));
        assert!(!reads.iter().any(|p| p.as_str().unwrap().contains("worktrees")), "복사본 폴더는 읽을 수 있어야 한다");

        let e: Value = serde_json::from_str(&editing(Path::new("/Users/me/.hudson-fleet-app/worktrees/task-1"), Some(Path::new("/Users/me/dev/app")), home, data)).unwrap();
        let fs = &e["sandbox"]["filesystem"];
        assert_eq!(fs["allowWrite"][0], "/Users/me/.hudson-fleet-app/worktrees/task-1");
        assert_eq!(fs["denyWrite"], serde_json::json!(["/Users/me/dev/app"]));
        assert!(e["sandbox"]["network"]["allowedDomains"].as_array().unwrap().contains(&"registry.npmjs.org".into()));
        let same: Value = serde_json::from_str(&editing(Path::new("/Users/me/dev/app"), Some(Path::new("/Users/me/dev/app")), home, data)).unwrap();
        assert_eq!(same["sandbox"]["filesystem"]["denyWrite"], serde_json::json!([]), "복사본이 아니면 그 폴더에 써야 한다");

        let d = deny_reads(home, data);
        assert!(d.contains(&"Read(//Users/me/.ssh/**)".to_string()) && d.contains(&"Read(//Users/me/.hudson-fleet-app/secret)".to_string()));
    }
}
