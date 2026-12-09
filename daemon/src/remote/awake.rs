//! 잠자기 막기: 원격(중계·같은 망 입구)을 켜 둔 동안 이 Mac 이 저절로 잠들지 않게 한다.
//! macOS 의 전원 약속(IOPMAssertion, PreventUserIdleSystemSleep) — 화면은 꺼져도 되고, 덮개를 닫으면 잠든다.
//! 이 앱이 꺼지면 macOS 가 저절로 푼다. `pmset -g assertions` 에 이름이 보인다 (pmset 은 한글 이름을 비워 보여 영어로).

#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::{CString, c_char, c_void};

    type CFStringRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    const UTF8: u32 = 0x0800_0100;
    const LEVEL_ON: u32 = 255;

    fn cf(s: &str) -> Option<CFStringRef> {
        let c = CString::new(s).ok()?;
        // SAFETY: c 는 NUL 로 끝나는 문자열이고, 돌려받은 것은 아래에서 CFRelease 한다
        let r = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
        (!r.is_null()).then_some(r)
    }

    pub fn hold(name: &str) -> Option<u32> {
        let kind = cf("PreventUserIdleSystemSleep")?;
        let Some(n) = cf(name) else {
            // SAFETY: 위에서 만든 CFString
            unsafe { CFRelease(kind) };
            return None;
        };
        let mut id = 0u32;
        // SAFETY: 두 CFString 은 살아 있고, id 는 쓸 수 있는 자리
        let rc = unsafe { IOPMAssertionCreateWithName(kind, LEVEL_ON, n, &mut id) };
        // SAFETY: 만든 것을 놓는다 (약속은 macOS 가 따로 든다)
        unsafe {
            CFRelease(kind);
            CFRelease(n);
        }
        (rc == 0).then_some(id)
    }

    pub fn release(id: u32) {
        // SAFETY: hold 가 돌려준 번호
        unsafe {
            IOPMAssertionRelease(id);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn hold(_: &str) -> Option<u32> {
        None
    }
    pub fn release(_: u32) {}
}

/// 잠자기를 막기 시작한다 → 약속 번호 (못 하면 None)
pub fn hold(name: &str) -> Option<u32> {
    sys::hold(name)
}

/// 막기를 푼다
pub fn release(id: u32) {
    sys::release(id)
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(target_os = "macos")]
    fn holds_and_releases() {
        let id = super::hold("hudson-fleet test: keep awake").expect("잠자기 막기를 들지 못함");
        let out = std::process::Command::new("pmset").args(["-g", "assertions"]).output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("hudson-fleet test: keep awake"));
        super::release(id);
        let out = std::process::Command::new("pmset").args(["-g", "assertions"]).output().unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).contains("hudson-fleet test: keep awake"));
    }
}
