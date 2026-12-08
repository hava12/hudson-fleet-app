//! hudson-fleet Mac 앱. 서버를 앱 안에서 돌리고, 창과 메뉴 막대 아이콘으로 보여 준다.
//!
//! - 권한(폴더 접근, 알림 등)은 "hudson-fleet" 앱 이름으로 받는다. claude 와 확인 명령은 앱의 자식으로 돈다.
//! - 창을 닫아도 앱은 메뉴 막대에 남아 Job 이 계속 돈다. Dock 아이콘이나 메뉴 막대의 "창 열기"로 다시 연다.
//! - 끝내기(⌘Q 또는 메뉴 막대)를 하면 도는 claude 도 끈다.
//! - 터미널에서 켠 hudson-fleet 서버가 이미 있으면 그 서버를 그대로 보여 준다.
//! - 워크플로우가 승인을 기다리면 macOS 알림을 띄우고, 기다리는 수를 Dock 배지와 메뉴 막대에 보인다.
//! - 화면이 새 창을 열면(세션 [새 창]) 앱 창을 하나 더 띄운다. 같은 세션이면 있던 창을 앞으로. 바깥 주소는 기본 브라우저로 연다.

use hudson_fleet::{ApprovalHook, Config, CountHook, Hooks, Runner, Start, Terms};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tauri::{
    AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::TrayIconBuilder,
    webview::NewWindowResponse,
};
use tauri_plugin_notification::NotificationExt;

#[cfg(target_os = "macos")]
mod native_term;

/// 앱 안 네이티브 터미널 (이 앱이 띄운 서버의 앱 터미널을 Ghostty 엔진으로 그림). 다른 서버를 빌려 쓰면 None
#[cfg(target_os = "macos")]
struct Native(Option<Arc<native_term::NativeTerms>>);

/// 화면이 부르는 네이티브 터미널 명령 (async 가 아니라 메인 스레드에서 돈다)
#[cfg(target_os = "macos")]
#[tauri::command]
fn native_term(window: tauri::WebviewWindow, state: tauri::State<'_, Native>, args: serde_json::Value) -> Result<serde_json::Value, String> {
    if std::env::var_os("HF_NATIVE_DEBUG").is_some() {
        eprintln!("[native_term] {} {}", window.label(), args);
    }
    // 다른 컴퓨터의 화면 창(r-<포트>)은 그 컴퓨터의 터미널이라 이 앱의 터미널을 붙이면 안 된다 → 화면이 웹으로 그린다
    if window.label().starts_with("r-") {
        return Err("다른 컴퓨터의 창은 터미널을 웹으로 그려요".into());
    }
    match &state.0 {
        Some(n) => n.op(&window, &args),
        None => Err("이 창에서는 네이티브 터미널을 쓸 수 없어요".into()),
    }
}

/// 앱이 직접 돌리는 서버의 실행기. 다른 서버를 빌려 쓰면 None.
/// 이 앱이 띄운 서버의 실행기와 앱 터미널 (앱이 꺼질 때 끝내려고)
struct Owned(Option<(Arc<Runner>, Arc<Terms>)>);

/// 이 앱이 띄운 서버가 꺼질 때 부를 정리 (다른 컴퓨터 터널·중계 연결 닫기)
struct Closer(Option<Arc<dyn Fn() + Send + Sync>>);

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// 화면의 새 창 열기(window.open): 이 앱 화면 주소면 앱 창을 하나 더 띄우고(같은 세션이면 있던 창을 앞으로),
/// 바깥 http(s) 주소는 기본 브라우저로 연다. 화면에는 늘 "열지 않음"으로 답한다 (창은 여기서 따로 만든다)
fn open_from_page(app: &AppHandle, url: Url, base: &Url) -> NewWindowResponse<tauri::Wry> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mine = url.scheme() == base.scheme() && url.host_str() == base.host_str() && url.port_or_known_default() == base.port_or_known_default();
    // 다른 컴퓨터의 화면 (설정 → 다른 컴퓨터 → [열기]: 이 Mac 의 127.0.0.1 다른 포트로 연 SSH 터널, 또는 중계 서버의 https 주소)도 앱 창으로.
    // 그 창 주소에는 그 컴퓨터의 값(k)과 다른 컴퓨터 창 표시(hfr)가 붙어 온다 (터미널 링크 같은 다른 주소는 브라우저로)
    let has = |name: &str| url.query_pairs().any(|(n, _)| n == name);
    let remote = !mine && has("k") && has("hfr") && ((url.scheme() == "http" && url.host_str() == Some("127.0.0.1")) || url.scheme() == "https");
    if remote {
        let label: String = format!("r-{}-{}", url.host_str().unwrap_or(""), url.port_or_known_default().unwrap_or(0)).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
        if let Some(w) = app.get_webview_window(&label) {
            let _ = w.navigate(url);
            let _ = w.show();
            let _ = w.set_focus();
            return NewWindowResponse::Deny;
        }
        let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url)).title("hudson-fleet · 다른 컴퓨터").inner_size(1280.0, 860.0).min_inner_size(720.0, 520.0).build();
        if let Err(e) = built {
            eprintln!("다른 컴퓨터 창을 열지 못했습니다: {e}");
        }
        return NewWindowResponse::Deny;
    }
    if !mine {
        if matches!(url.scheme(), "http" | "https") {
            let _ = std::process::Command::new("open").arg(url.as_str()).spawn();
        }
        return NewWindowResponse::Deny;
    }
    // 새 창도 앱 비밀 값을 들고 연다 (첫 창의 쿠키를 같이 쓰지만, 혹시 못 쓰는 경우에도 열리게)
    let mut url = url;
    if let Some(k) = base.query_pairs().find(|(n, _)| n == "k").map(|(_, v)| v.into_owned())
        && !url.query_pairs().any(|(n, _)| n == "k")
    {
        url.query_pairs_mut().append_pair("k", &k);
    }
    // 세션 창은 세션마다 하나: 주소 끝 #session-<id> 로 창 이름을 정한다
    let label = url
        .fragment()
        .and_then(|f| f.strip_prefix("session-"))
        .filter(|s| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(|s| format!("s-{s}"))
        .unwrap_or_else(|| format!("w-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return NewWindowResponse::Deny;
    }
    let (handle, page) = (app.clone(), base.clone());
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url))
        .title("hudson-fleet")
        // 세션 창 안에서 연 링크도 같은 규칙으로
        .on_new_window(move |u, _features| open_from_page(&handle, u, &page))
        .inner_size(1000.0, 720.0)
        .min_inner_size(480.0, 360.0)
        // 창 제목은 화면의 제목(세션 이름)을 따른다
        .on_document_title_changed(|w, title| {
            let _ = w.set_title(&title);
        })
        .build();
    if let Err(e) = built {
        eprintln!("새 창을 열지 못했습니다: {e}");
    }
    NewWindowResponse::Deny
}

/// 승인 알림과 기다리는 수 표시를 앱에 잇는다.
fn hooks(app: &AppHandle) -> Hooks {
    let handle = app.clone();
    let on_approval: ApprovalHook = Arc::new(move |title: &str, body: &str| {
        let _ = handle.notification().builder().title(title).body(body).show();
    });
    let handle = app.clone();
    let on_waiting_count: CountHook = Arc::new(move |n: usize| {
        if let Some(w) = handle.get_webview_window("main") {
            let _ = w.set_badge_count((n > 0).then_some(n as i64));
        }
        if let Some(tray) = handle.tray_by_id("main") {
            let title = (n > 0).then(|| n.to_string());
            let _ = tray.set_title(title.as_deref());
        }
    });
    Hooks { on_approval: Some(on_approval.clone()), on_waiting_count: Some(on_waiting_count), on_session: Some(on_approval) }
}

fn main() {
    // 앱 서버가 `term-hold <spec>` 으로 띄우면 창 없이 터미널 지기로만 돈다 (앱 터미널 하나를 앱과 따로 든다)
    if std::env::args().nth(1).as_deref() == Some("term-hold") {
        let spec = std::env::args().nth(2).unwrap_or_default();
        std::process::exit(hudson_fleet::term_hold_main(&spec));
    }
    // Claude Code 훅이 `hook prompt` 로 부르면 창 없이 그 세션의 도우미만 알리고 끝난다
    if std::env::args().nth(1).as_deref() == Some("hook") {
        let which = std::env::args().nth(2).unwrap_or_default();
        std::process::exit(match hudson_fleet::hook::run(&Config::from_env(), &which) {
            c if c == std::process::ExitCode::SUCCESS => 0,
            _ => 1,
        });
    }
    // 플러그인이 이 실행 파일을 `mcp` 로 띄우면 창 없이 작업 기록 도구로만 돈다
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(match hudson_fleet::mcp::run(&Config::from_env()) {
            c if c == std::process::ExitCode::SUCCESS => 0,
            _ => 1,
        });
    }
    // 이 앱을 다시 켠 Claude Code 세션의 표시를 지운다 (남으면 앱이 띄우는 터미널의 Claude Code 가 그 세션의 자식으로 여겨짐)
    hudson_fleet::forget_session_env();
    // Finder·Dock 에서 열어도 claude·npm 같은 명령을 찾도록 로그인 셸의 PATH 를 쓴다
    hudson_fleet::adopt_login_path();
    let cfg = Config::from_env();
    let url = cfg.url();

    let builder = tauri::Builder::default().plugin(tauri_plugin_notification::init());
    #[cfg(target_os = "macos")]
    let builder = builder.invoke_handler(tauri::generate_handler![native_term]);
    let app = builder
        .setup(move |app| {
            let started = tauri::async_runtime::block_on(hudson_fleet::bind(cfg.clone(), hooks(app.handle())));
            // 앱 비밀 값: 이 앱이 켠 서버면 그 값, 이미 켜져 있던 서버면 기록 폴더의 secret 파일
            let secret = match &started {
                Ok(Start::Ready(server)) => Some(server.secret()),
                _ => hudson_fleet::read_secret(&cfg.data_dir),
            };
            let mut closer = None;
            let runner = match started {
                Ok(Start::Ready(server)) => {
                    let runner = (server.runner(), server.terms());
                    closer = Some(server.on_exit());
                    // 업데이트가 앱을 끌 때: 이 앱만 정상 종료로 (꺼질 때의 정리가 돌게)
                    let quit_handle = app.handle().clone();
                    server.set_quit(Arc::new(move || quit_handle.exit(0)));
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = server.run(std::future::pending()).await {
                            eprintln!("{e}");
                        }
                    });
                    Some(runner)
                }
                Ok(Start::AlreadyRunning) => None,
                Err(e) => return Err(e.into()),
            };
            #[cfg(target_os = "macos")]
            app.manage(Native(runner.as_ref().map(|(_, terms)| Arc::new(native_term::NativeTerms::new(terms.clone(), app.handle().clone())))));
            app.manage(Owned(runner));
            app.manage(Closer(closer));

            // 첫 화면 주소에 ?k= 로 비밀 값을 붙인다: 서버가 쿠키로 바꿔 주고 주소에서 뺀다
            let mut base: Url = url.parse()?;
            if let Some(k) = &secret {
                base.query_pairs_mut().append_pair("k", k);
            }
            // 시험용: 처음 열 화면 (예: #session-<id>)
            if let Ok(start) = std::env::var("HUDSON_FLEET_APP_START") {
                base.set_fragment(Some(start.trim_start_matches('#')));
            }
            let handle = app.handle().clone();
            let page = base.clone();
            let main = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(base))
                .title("hudson-fleet")
                .inner_size(1280.0, 860.0)
                .min_inner_size(720.0, 520.0)
                .on_new_window(move |u, _features| open_from_page(&handle, u, &page));
            // 화면의 맨 위 줄(검색·명령)이 창 제목 막대 자리에 들어간다: 줄 하나를 아낀다 (VS Code 처럼)
            #[cfg(target_os = "macos")]
            let main = main.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
            main.build()?;
            // 시험용: 처음 열 화면을 정해 띄웠으면 앞으로 가져온다 (뒤에 열린 창은 macOS 가 그리지 않는다)
            if std::env::var_os("HUDSON_FLEET_APP_START").is_some()
                && let Some(w) = app.get_webview_window("main")
            {
                let _ = w.set_focus();
            }

            // 메뉴 막대: 작업대의 명령을 단축키와 함께. ⌘W 는 창이 아니라 탭을 닫는다 (창 닫기는 ⌘⇧W)
            #[cfg(target_os = "macos")]
            {
                let m = |id: &str, text: &str, keys: Option<&str>| MenuItem::with_id(app, id, text, true, keys);
                let sep = || PredefinedMenuItem::separator(app);
                let app_menu = Submenu::with_items(app, "hudson-fleet", true, &[
                    &PredefinedMenuItem::about(app, Some("hudson-fleet 에 대하여"), None)?, &sep()?,
                    &m("hf:settings", "설정…", Some("CmdOrCtrl+,"))?, &sep()?,
                    &PredefinedMenuItem::hide(app, None)?, &PredefinedMenuItem::hide_others(app, None)?, &PredefinedMenuItem::show_all(app, None)?, &sep()?,
                    &PredefinedMenuItem::quit(app, Some("hudson-fleet 끝내기"))?,
                ])?;
                let file = Submenu::with_items(app, "파일", true, &[
                    &m("hf:newSession", "새 세션…", Some("CmdOrCtrl+N"))?, &sep()?,
                    &m("win:close", "창 닫기", Some("CmdOrCtrl+Shift+W"))?,
                ])?;
                // 탭: 메뉴 단축키라 앱 안 네이티브 터미널에 커서가 있어도 먹는다
                let tab_items: Vec<MenuItem<tauri::Wry>> = (1..=8).map(|n| m(&format!("hf:tab{n}"), &format!("{n}번째 탭"), Some(&format!("CmdOrCtrl+{n}")))).collect::<Result<_, _>>()?;
                let mut tab_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = Vec::new();
                let next = m("hf:next", "다음 탭", Some("CmdOrCtrl+Shift+BracketRight"))?;
                let prev = m("hf:prev", "이전 탭", Some("CmdOrCtrl+Shift+BracketLeft"))?;
                let last = m("hf:tab9", "마지막 탭", Some("CmdOrCtrl+9"))?;
                let close_tab = m("hf:close", "탭 닫기", Some("CmdOrCtrl+W"))?;
                let (s1, s2) = (sep()?, sep()?);
                tab_refs.extend([&next as &dyn tauri::menu::IsMenuItem<tauri::Wry>, &prev, &s1]);
                for t in &tab_items {
                    tab_refs.push(t);
                }
                tab_refs.extend([&last as &dyn tauri::menu::IsMenuItem<tauri::Wry>, &s2, &close_tab]);
                let tabs = Submenu::with_items(app, "탭", true, &tab_refs)?;
                let edit = Submenu::with_items(app, "편집", true, &[
                    &PredefinedMenuItem::undo(app, None)?, &PredefinedMenuItem::redo(app, None)?, &sep()?,
                    &PredefinedMenuItem::cut(app, None)?, &PredefinedMenuItem::copy(app, None)?, &PredefinedMenuItem::paste(app, None)?, &PredefinedMenuItem::select_all(app, None)?,
                ])?;
                let view = Submenu::with_items(app, "보기", true, &[
                    &m("hf:palette", "명령 팔레트", Some("CmdOrCtrl+Shift+P"))?, &m("hf:open", "빠른 열기", Some("CmdOrCtrl+P"))?, &sep()?,
                    &m("hf:explorer", "탐색 보이기/숨기기", Some("CmdOrCtrl+B"))?, &m("hf:panel", "아래 패널 접기/펴기", Some("Ctrl+Backquote"))?, &sep()?,
                    &m("hf:theme", "테마 바꾸기 (밝게 · 어둡게 · 시스템)", None)?, &PredefinedMenuItem::fullscreen(app, None)?,
                ])?;
                let window = Submenu::with_items(app, "창", true, &[&PredefinedMenuItem::minimize(app, None)?, &PredefinedMenuItem::maximize(app, None)?])?;
                let bar = Menu::with_items(app, &[&app_menu, &file, &edit, &view, &tabs, &window])?;
                app.set_menu(bar)?;
            }

            let open = MenuItem::with_id(app, "open", "창 열기", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "hudson-fleet 끝내기", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("hudson-fleet")
                .menu(&menu)
                .show_menu_on_left_click(true)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show(app),
                    "quit" => app.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        // 메뉴 막대의 작업대 명령: 지금 앞에 있는 창의 화면에 넘긴다 (HFWB.menu)
        .on_menu_event(|app, event| {
            let target = || app.webview_windows().into_values().find(|w| w.is_focused().unwrap_or(false)).or_else(|| app.get_webview_window("main"));
            // 창 닫기 (⌘⇧W): 미리 정해진 항목은 단축키가 ⌘W 라 따로 만든다. 큰 창은 숨기기만 (CloseRequested)
            if event.id().as_ref() == "win:close" {
                if let Some(w) = target() {
                    let _ = w.close();
                }
                return;
            }
            if let Some(id) = event.id().as_ref().strip_prefix("hf:") {
                if let Some(w) = target() {
                    let id = id.replace(|c: char| !c.is_ascii_alphanumeric(), "");
                    let _ = w.eval(&format!("window.HFWB && window.HFWB.menu && window.HFWB.menu('{id}')"));
                }
            }
        })
        .on_window_event(|window, event| {
            // 창이 없어지면 그 창의 네이티브 터미널을 뗀다
            #[cfg(target_os = "macos")]
            if let WindowEvent::Destroyed = event
                && let Some(n) = window.try_state::<Native>().and_then(|s| s.0.clone())
            {
                n.window_closed(window.label());
            }
            // 큰 창을 닫으면 숨기기만 한다. Job 은 계속 돈다. 세션 창(새 창)은 그대로 닫는다
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("hudson-fleet 앱을 시작하지 못했습니다");

    app.run(|app, event| match event {
        // Dock 아이콘을 누르면 숨긴 창을 다시 보인다
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show(app),
        RunEvent::Exit => {
            if let Some(owned) = app.try_state::<Owned>() {
                if let Some((runner, terms)) = &owned.0 {
                    // 앱 터미널은 터미널 지기가 들고 있어 그대로 둔다 (연결만 놓음, 다시 켜면 다시 붙음). 지기 없이 직접 든 것만 끝낸다
                    terms.end_all();
                    runner.kill_all();
                }
            }
            // 다른 컴퓨터 터널·중계 연결을 닫는다
            if let Some(Closer(Some(close))) = app.try_state::<Closer>().as_deref() {
                close();
            }
        }
        _ => {}
    });
}
