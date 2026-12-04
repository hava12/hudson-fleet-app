//! 결과물: Job 이 남긴 파일(보고서 페이지, 마크다운, 이미지, 표 등)을 모아 앱에서 보여 준다.
//!
//! - Job 파일의 `artifacts = ["out/report.html", "out/*.png"]` 가 모을 파일이다 (Job 폴더 기준, gitignore 처럼 * ** 사용).
//! - 이번 실행에서 새로 만들거나 바꾼 파일만 모은다 (예전에 있던 파일을 이번 결과로 잘못 보이지 않도록).
//! - 모은 파일은 `<data>/artifacts/<번호>/<파일 이름>` 에 복사해 둔다. 실행마다 쌓이므로 그대로 버전이 된다.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// 파일 하나의 크기 한도
pub const MAX_SIZE: u64 = 20 * 1024 * 1024;
/// 실행 한 번에 모으는 파일 수 한도
pub const MAX_FILES: usize = 50;

/// 모을 파일 경로가 Job 폴더 안을 가리키는지 본다. 잘못이면 이유.
pub fn check_pattern(p: &str) -> Result<(), String> {
    let t = p.trim();
    if t.is_empty() {
        return Err("artifacts 에 빈 경로가 있음".into());
    }
    if t.starts_with('/') || t.starts_with('~') || t.contains("..") || t.contains('\\') {
        return Err(format!("artifacts \"{p}\" 는 Job 폴더 안의 경로로 적어요 (/, ~, .. 없이)"));
    }
    glob::Pattern::new(t).map(|_| ()).map_err(|e| format!("artifacts \"{p}\" 를 읽지 못함: {e}"))
}

/// 화면에서 어떻게 보여 줄지: html · markdown · image · csv · text · file
pub fn kind_of(path: &str) -> &'static str {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "html",
        "md" | "markdown" => "markdown",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => "image",
        "mp4" | "m4v" | "mov" | "webm" => "video",
        "mp3" | "wav" | "m4a" | "aac" | "ogg" | "flac" => "audio",
        "csv" => "csv",
        "txt" | "json" | "log" | "toml" | "yaml" | "yml" | "xml" | "diff" | "patch" => "text",
        // 코드·설정 파일도 글자로 보여 준다 (세션이 고친 파일 보기)
        "rs" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "py" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "c" | "h" | "cc" | "cpp" | "hpp"
        | "cs" | "sh" | "zsh" | "bash" | "css" | "scss" | "sql" | "vue" | "svelte" | "lua" | "ini" | "cfg" | "conf" | "gradle" | "dart" | "r" => "text",
        _ => "file",
    }
}

/// 내려줄 때의 Content-Type
pub fn content_type(path: &str) -> &'static str {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" | "aac" => "audio/mp4",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        _ if !matches!(kind_of(path), "file" | "video" | "audio") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// 모은 파일 하나
pub struct Found {
    /// Job 폴더 기준 경로
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
}

/// Job 폴더에서 patterns 에 맞고 since 이후에 바뀐 파일을 찾는다. (찾은 것, 실행 기록에 남길 말)
pub fn collect(folder: &Path, patterns: &[String], since: SystemTime) -> (Vec<Found>, Vec<String>) {
    let mut found: Vec<Found> = Vec::new();
    let mut notes = Vec::new();
    let Ok(root) = folder.canonicalize() else {
        return (found, vec![format!("폴더를 찾지 못함: {}", folder.display())]);
    };
    // 파일 시각은 초 단위로 거칠 수 있어 2초 여유를 둔다
    let since = since.checked_sub(Duration::from_secs(2)).unwrap_or(since);
    for pattern in patterns {
        let full = root.join(pattern.trim());
        let Ok(paths) = glob::glob(&full.to_string_lossy()) else { continue };
        let mut matched = false;
        for path in paths.flatten() {
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if !meta.is_file() {
                continue;
            }
            // 바로가기로 Job 폴더 밖을 가리키는 파일은 모으지 않는다
            let Ok(real) = path.canonicalize() else { continue };
            if !real.starts_with(&root) {
                continue;
            }
            matched = true;
            let rel = real.strip_prefix(&root).unwrap_or(&real).to_string_lossy().replace('\\', "/");
            if found.iter().any(|f| f.rel == rel) {
                continue;
            }
            if meta.modified().map(|m| m < since).unwrap_or(true) {
                notes.push(format!("이번에 바뀌지 않아 모으지 않음: {rel}"));
                continue;
            }
            if meta.len() > MAX_SIZE {
                notes.push(format!("20MB 를 넘어 모으지 않음: {rel}"));
                continue;
            }
            if found.len() >= MAX_FILES {
                notes.push(format!("{MAX_FILES}개를 넘어 나머지는 모으지 않음"));
                return (found, notes);
            }
            found.push(Found { rel, abs: real, size: meta.len() });
        }
        if !matched {
            notes.push(format!("파일이 없음: {pattern}"));
        }
    }
    (found, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_must_stay_inside() {
        assert!(check_pattern("out/report.html").is_ok());
        assert!(check_pattern("out/**/*.png").is_ok());
        for bad in ["/etc/passwd", "~/x", "../x", "a/../../b", ""] {
            assert!(check_pattern(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of("a/b.HTML"), "html");
        assert_eq!(kind_of("notes.md"), "markdown");
        assert_eq!(kind_of("c.png"), "image");
        assert_eq!(kind_of("d.csv"), "csv");
        assert_eq!(kind_of("e.json"), "text");
        assert_eq!(kind_of("f.zip"), "file");
        assert_eq!(content_type("f.zip"), "application/octet-stream");
        assert_eq!(content_type("e.md"), "text/plain; charset=utf-8");
    }

    #[test]
    fn collects_only_files_changed_in_this_run() {
        let dir = std::env::temp_dir().join(format!("fleet-artifact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out")).unwrap();
        let old = dir.join("out/old.md");
        std::fs::write(&old, "예전").unwrap();
        let f = std::fs::File::options().write(true).open(&old).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
        let start = SystemTime::now();
        std::fs::write(dir.join("out/new.md"), "새것").unwrap();
        std::fs::write(dir.join("out/pic.png"), [1u8, 2, 3]).unwrap();
        let (found, notes) = collect(&dir, &["out/*.md".into(), "out/*.png".into(), "missing.txt".into()], start);
        std::fs::remove_dir_all(&dir).unwrap();
        let rels: Vec<_> = found.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(rels, ["out/new.md", "out/pic.png"]);
        assert!(notes.iter().any(|n| n.contains("바뀌지 않아") && n.contains("out/old.md")));
        assert!(notes.iter().any(|n| n.contains("파일이 없음: missing.txt")));
    }
}
