//! 앱 비밀 값과 기록 폴더 권한.
//!
//! - 비밀 값: 앱 서버가 켤 때마다 새로 만들어 기록 폴더의 `secret` 파일(나만 읽기, 0600)에 둔다.
//!   앱 화면은 처음 주소의 `?k=` 로 받아 쿠키로, MCP·훅·설치 스크립트는 이 파일을 읽어 `X-HF-Key` 머리글로 보낸다.
//!   이 Mac 의 다른 사용자 계정·웹 페이지·이 파일을 못 읽는 프로그램은 앱 API 를 부르지 못한다.
//! - 기록 폴더: 700 (나만 들어감), 그 안의 파일은 600. 작업 기록·지시문·대화 내용이 다른 사용자 계정에 보이지 않게.

use std::path::{Path, PathBuf};

pub const HEADER: &str = "x-hf-key";
pub const COOKIE: &str = "hf_key";

pub fn path(data: &Path) -> PathBuf {
    data.join("secret")
}

/// 새 비밀 값을 만들어 파일에 적는다 (임시 파일에 0600 으로 쓰고 바꿔 끼움)
pub fn renew(data: &Path) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut raw = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut raw)?;
    let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let file = path(data);
    let tmp = file.with_extension("tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(key.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, &file)?;
    Ok(key)
}

/// 지금 비밀 값 (앱이 켜져 있을 때 적어 둔 것)
pub fn read(data: &Path) -> Option<String> {
    std::fs::read_to_string(path(data)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// 같은 값인가 (글자를 하나씩 다 견줘 걸린 시간으로 값을 알아내지 못하게)
pub fn same(a: &str, b: &str) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 기록 폴더를 나만 들어가게(700), 바로 아래 파일은 나만 읽게(600), 아래 폴더는 700 으로
pub fn lock_down(data: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let set = |p: &Path, mode: u32| {
            if let Ok(m) = std::fs::metadata(p)
                && m.permissions().mode() & 0o777 != mode
            {
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
            }
        };
        set(data, 0o700);
        if let Ok(rd) = std::fs::read_dir(data) {
            for e in rd.flatten() {
                match e.file_type() {
                    Ok(t) if t.is_dir() => set(&e.path(), 0o700),
                    Ok(t) if t.is_file() => set(&e.path(), 0o600),
                    _ => {}
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = data;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_private_secret_and_locks_the_folder() {
        let dir = std::env::temp_dir().join(format!("fleet-secret-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("fleet.db"), "x").unwrap();
        lock_down(&dir);
        let a = renew(&dir).unwrap();
        let b = renew(&dir).unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b, "켤 때마다 바뀐다");
        assert_eq!(read(&dir).as_deref(), Some(b.as_str()));
        assert!(same(&b, &b) && !same(&a, &b) && !same("", ""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join("fleet.db")), 0o600);
            assert_eq!(mode(&dir.join("logs")), 0o700);
            assert_eq!(mode(&path(&dir)), 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
