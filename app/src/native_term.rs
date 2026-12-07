//! 앱 안 네이티브 터미널 (macOS, Ghostty 엔진): 웹 화면의 터미널 자리에 네이티브 뷰를 겹쳐 띄운다.
//!
//! - 화면(ui/fleet.js)이 `native_term` 명령으로 붙이기·위치·숨기기·초점·설정·떼기를 부른다 (Tauri IPC, 부른 창을 안다).
//! - 붙이면 앱 터미널(Terms)의 지난 출력과 새 출력을 뷰에 넣고, 뷰에서 친 키와 칸 수는 Terms 의 write·resize 로 보낸다.
//! - 뷰를 그리는 일은 native/HFTerminal (Swift, GhosttyTerminal 패키지)이 한다. 화면 일은 메인 스레드에서만 부른다
//!   (`native_term` 은 async 가 아닌 명령이라 메인 스레드에서 돈다).
use hudson_fleet::{Out, Terms};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::{CString, c_char, c_void},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::sync::{Notify, broadcast::error::RecvError};

type WriteCb = extern "C" fn(*mut c_void, *const u8, usize);
type ResizeCb = extern "C" fn(*mut c_void, u16, u16);
type HotkeyCb = extern "C" fn(*mut c_void, *const c_char);

unsafe extern "C" {
    fn hf_term_new(window: *mut c_void, ctx: *mut c_void, write: WriteCb, resize: ResizeCb, hotkey: HotkeyCb, config: *const c_char) -> *mut c_void;
    fn hf_term_frame(h: *mut c_void, x: f64, y: f64, w: f64, hh: f64);
    fn hf_term_feed(h: *mut c_void, bytes: *const u8, len: usize);
    fn hf_term_replay(h: *mut c_void, bytes: *const u8, len: usize);
    fn hf_term_visible(h: *mut c_void, visible: bool);
    fn hf_term_focus(h: *mut c_void);
    fn hf_term_config(h: *mut c_void, config: *const c_char);
    fn hf_term_free(h: *mut c_void);
    fn hf_term_describe(h: *mut c_void) -> *mut c_char;
    fn hf_term_text_free(p: *mut c_char);
}

/// 시험용 (HF_NATIVE_DEBUG): 뷰 계층을 로그에 (메인 스레드에서)
fn debug_view(h: *mut c_void, what: &str) {
    if std::env::var_os("HF_NATIVE_DEBUG").is_none() {
        return;
    }
    // SAFETY: 살아 있는 핸들, 돌려받은 C 문자열은 바로 푼다
    unsafe {
        let p = hf_term_describe(h);
        if !p.is_null() {
            eprintln!("[native view {what}] {}", std::ffi::CStr::from_ptr(p).to_string_lossy());
            hf_term_text_free(p);
        }
    }
}

/// 뷰의 콜백이 받는 것: 어느 앱 터미널인지
struct Ctx {
    terms: Arc<Terms>,
    id: String,
    sized: AtomicBool,
    /// 이 뷰의 칸 수 (열 << 16 | 줄). 다른 화면(다른 창·다른 Mac)이 크기를 가져갔으면 키를 칠 때 되찾는다
    view: std::sync::atomic::AtomicU32,
    app: AppHandle,
    /// 뷰가 있는 창 (단축키를 그 창의 웹 화면에 넘긴다)
    window: String,
}

/// 터미널에서 누른 앱 단축키(⌘K 등)를 그 창의 웹 화면에 키 누름으로 넘긴다
extern "C" fn on_hotkey(ctx: *mut c_void, combo: *const c_char) {
    if ctx.is_null() || combo.is_null() {
        return;
    }
    // SAFETY: ctx 는 살아 있는 Box<Ctx>, combo 는 C 문자열
    let (c, combo) = unsafe { (&*(ctx as *const Ctx), std::ffi::CStr::from_ptr(combo).to_string_lossy().into_owned()) };
    let js = match combo.as_str() {
        "cmd+k" => "document.dispatchEvent(new KeyboardEvent('keydown',{key:'k',metaKey:true,bubbles:true,cancelable:true}))",
        "ctrl+shift+k" => "document.dispatchEvent(new KeyboardEvent('keydown',{key:'K',ctrlKey:true,shiftKey:true,bubbles:true,cancelable:true}))",
        _ => return,
    };
    if let Some(w) = c.app.get_webview_window(&c.window) {
        let _ = w.eval(js);
    }
}

extern "C" fn on_write(ctx: *mut c_void, bytes: *const u8, len: usize) {
    if ctx.is_null() || bytes.is_null() || len == 0 {
        return;
    }
    // SAFETY: ctx 는 뷰가 살아 있는 동안 살아 있는 Box<Ctx> (뷰를 없앤 뒤에 푼다), bytes 는 len 만큼 유효
    let (c, data) = unsafe { (&*(ctx as *const Ctx), std::slice::from_raw_parts(bytes, len)) };
    // 입력하는 쪽이 크기를 갖는다: 터미널 크기가 이 뷰와 다르면 (다른 화면에서 입력했으면) 이 뷰 크기로
    let v = c.view.load(Ordering::Relaxed);
    let (vc, vr) = ((v >> 16) as u16, (v & 0xffff) as u16);
    if vc > 0 && vr > 0 && c.terms.info(&c.id).is_some_and(|i| (i.cols, i.rows) != (vc, vr)) {
        let _ = c.terms.resize(&c.id, vc, vr);
    }
    let _ = c.terms.write(&c.id, data);
}

extern "C" fn on_resize(ctx: *mut c_void, cols: u16, rows: u16) {
    if ctx.is_null() || cols == 0 || rows == 0 {
        return;
    }
    // SAFETY: 위와 같음
    let c = unsafe { &*(ctx as *const Ctx) };
    c.view.store((u32::from(cols) << 16) | u32::from(rows), Ordering::Relaxed);
    let _ = c.terms.resize(&c.id, cols, rows);
    // 처음 붙은 뷰는 크기를 맞춘 뒤 다시 그리게 한다 (웹 터미널과 같게)
    if !c.sized.swap(true, Ordering::SeqCst) {
        c.terms.redraw(&c.id);
    }
}

/// 뷰 하나: Swift 핸들과 콜백 문맥. 마지막 Arc 가 사라지면 메인 스레드에서 뷰를 없애고 문맥을 푼다
struct Handle {
    h: usize,
    ctx: usize,
    app: AppHandle,
}

impl Handle {
    fn ptr(&self) -> *mut c_void {
        self.h as *mut c_void
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let (h, ctx) = (self.h, self.ctx);
        let _ = self.app.run_on_main_thread(move || {
            // SAFETY: h 는 hf_term_new 가 돌려준 핸들 (한 번만 푼다), ctx 는 Box::into_raw 한 Ctx
            unsafe {
                hf_term_free(h as *mut c_void);
                drop(Box::from_raw(ctx as *mut Ctx));
            }
        });
    }
}

struct View {
    handle: Arc<Handle>,
    stop: Arc<Notify>,
    window: String,
}

pub struct NativeTerms {
    terms: Arc<Terms>,
    app: AppHandle,
    /// "창 이름/터미널 id" → 뷰
    views: Mutex<HashMap<String, View>>,
    /// 마지막 설정 (새로 붙는 뷰에도)
    config: Mutex<String>,
}

fn key(window: &str, id: &str) -> String {
    format!("{window}/{id}")
}

impl NativeTerms {
    pub fn new(terms: Arc<Terms>, app: AppHandle) -> Self {
        Self { terms, app, views: Mutex::default(), config: Mutex::new("{}".into()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, View>> {
        self.views.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 화면이 부르는 명령 (메인 스레드)
    pub fn op(&self, window: &WebviewWindow, a: &Value) -> Result<Value, String> {
        let label = window.label().to_string();
        let id = a["id"].as_str().unwrap_or("").to_string();
        let k = key(&label, &id);
        let rect = |h: &Handle| {
            let f = |n: &str| a[n].as_f64().unwrap_or(0.0);
            // SAFETY: 살아 있는 핸들, 메인 스레드
            unsafe { hf_term_frame(h.ptr(), f("x"), f("y"), f("w"), f("h")) };
        };
        match a["op"].as_str().unwrap_or("") {
            "ok" => Ok(json!({ "ok": true })),
            "attach" => {
                if self.terms.info(&id).is_none() {
                    return Err("터미널이 없어요".into());
                }
                if let Some(v) = self.lock().get(&k) {
                    rect(&v.handle);
                    // SAFETY: 살아 있는 핸들, 메인 스레드
                    unsafe { hf_term_visible(v.handle.ptr(), true) };
                    return Ok(json!({ "ok": true, "again": true }));
                }
                let nswindow = window.ns_window().map_err(|e| format!("창을 찾지 못했어요: {e}"))?;
                if let Some(c) = a["config"].as_str() {
                    *self.config.lock().unwrap_or_else(|e| e.into_inner()) = c.to_string();
                }
                let cfg = CString::new(self.config.lock().unwrap_or_else(|e| e.into_inner()).clone()).unwrap_or_default();
                let ctx = Box::into_raw(Box::new(Ctx { terms: self.terms.clone(), id: id.clone(), sized: AtomicBool::new(false), view: std::sync::atomic::AtomicU32::new(0), app: self.app.clone(), window: label.clone() }));
                // SAFETY: 메인 스레드, 살아 있는 NSWindow, 콜백은 이 파일의 extern "C" 함수
                let h = unsafe { hf_term_new(nswindow, ctx as *mut c_void, on_write, on_resize, on_hotkey, cfg.as_ptr()) };
                if h.is_null() {
                    // SAFETY: 방금 만든 Box
                    unsafe { drop(Box::from_raw(ctx)) };
                    return Err("네이티브 터미널을 만들지 못했어요".into());
                }
                let handle = Arc::new(Handle { h: h as usize, ctx: ctx as usize, app: self.app.clone() });
                rect(&handle);
                debug_view(handle.ptr(), "attach");
                let stop = Arc::new(Notify::new());
                self.lock().insert(k, View { handle: handle.clone(), stop: stop.clone(), window: label });
                self.pump(id, handle, stop);
                Ok(json!({ "ok": true }))
            }
            "rect" => {
                if let Some(v) = self.lock().get(&k) {
                    rect(&v.handle);
                }
                Ok(json!({ "ok": true }))
            }
            "focus" => {
                if let Some(v) = self.lock().get(&k) {
                    // SAFETY: 살아 있는 핸들, 메인 스레드
                    unsafe { hf_term_focus(v.handle.ptr()) };
                }
                Ok(json!({ "ok": true }))
            }
            // 이 창의 뷰를 다 숨기거나 다시 보인다 (웹 화면의 대화창·메뉴가 터미널 위에 뜰 때)
            "hide" | "show" => {
                let on = a["op"] == "show";
                for v in self.lock().values().filter(|v| v.window == label) {
                    // SAFETY: 살아 있는 핸들, 메인 스레드
                    unsafe { hf_term_visible(v.handle.ptr(), on) };
                }
                Ok(json!({ "ok": true }))
            }
            "config" => {
                let c = a["config"].as_str().unwrap_or("{}").to_string();
                *self.config.lock().unwrap_or_else(|e| e.into_inner()) = c.clone();
                let cfg = CString::new(c).unwrap_or_default();
                for v in self.lock().values() {
                    // SAFETY: 살아 있는 핸들, 메인 스레드
                    unsafe { hf_term_config(v.handle.ptr(), cfg.as_ptr()) };
                }
                Ok(json!({ "ok": true }))
            }
            "detach" => {
                if let Some(v) = self.lock().remove(&k) {
                    // 바로 숨기고, 출력 넣기가 멈추면(마지막 Arc) 없앤다
                    // SAFETY: 살아 있는 핸들, 메인 스레드
                    unsafe { hf_term_visible(v.handle.ptr(), false) };
                    v.stop.notify_one();
                }
                Ok(json!({ "ok": true }))
            }
            o => Err(format!("모르는 명령: {o}")),
        }
    }

    /// 창이 닫히면 그 창의 뷰를 다 뗀다
    pub fn window_closed(&self, label: &str) {
        let gone: Vec<View> = {
            let mut m = self.lock();
            let keys: Vec<String> = m.iter().filter(|(_, v)| v.window == label).map(|(k, _)| k.clone()).collect();
            keys.into_iter().filter_map(|k| m.remove(&k)).collect()
        };
        for v in gone {
            v.stop.notify_one();
        }
    }

    /// 터미널 출력을 뷰에 넣는다: 지난 출력 먼저, 그다음 새 출력. 밀리면 지우고 지난 출력부터 다시
    fn pump(&self, id: String, handle: Arc<Handle>, stop: Arc<Notify>) {
        let terms = self.terms.clone();
        tauri::async_runtime::spawn(async move {
            let Some((buf, mut rx, _)) = terms.attach(&id) else { return };
            // SAFETY: handle 이 살아 있는 동안 핸들도 살아 있다 (Drop 에서만 푼다)
            unsafe { hf_term_replay(handle.ptr(), buf.as_ptr(), buf.len()) };
            loop {
                tokio::select! {
                    _ = stop.notified() => break,
                    m = rx.recv() => match m {
                        Ok(Out::Data(d)) => unsafe { hf_term_feed(handle.ptr(), d.as_ptr(), d.len()) },
                        Ok(Out::Exit(code)) => {
                            let msg = format!("\r\n\x1b[2m[프로그램이 끝났어요{}]\x1b[0m\r\n", code.map(|c| format!(" · 코드 {c}")).unwrap_or_default());
                            unsafe { hf_term_feed(handle.ptr(), msg.as_ptr(), msg.len()) };
                        }
                        Ok(Out::Size(..)) => {}
                        Err(RecvError::Lagged(_)) => {
                            let Some((buf, rx2, _)) = terms.attach(&id) else { break };
                            rx = rx2;
                            let mut all = b"\x1bc".to_vec();
                            all.extend_from_slice(&buf);
                            unsafe { hf_term_feed(handle.ptr(), all.as_ptr(), all.len()) };
                        }
                        Err(RecvError::Closed) => break,
                    },
                }
            }
            drop(handle);
        });
    }
}
