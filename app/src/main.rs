//! hudson-fleet Mac 앱. 서버를 앱 안에서 돌리고, 창과 메뉴 막대 아이콘으로 보여 준다.
//!
//! - 권한(폴더 접근, 알림 등)은 "hudson-fleet" 앱 이름으로 받는다. claude 와 확인 명령은 앱의 자식으로 돈다.
//! - 창을 닫아도 앱은 메뉴 막대에 남아 Job 이 계속 돈다. Dock 아이콘이나 메뉴 막대의 "창 열기"로 다시 연다.
//! - 끝내기(⌘Q 또는 메뉴 막대)를 하면 도는 claude 도 끈다.
//! - 터미널에서 켠 hudson-fleet 서버가 이미 있으면 그 서버를 그대로 보여 준다.

use hudson_fleet::{Config, Runner, Start};
use std::sync::Arc;
use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};

/// 앱이 직접 돌리는 서버의 실행기. 다른 서버를 빌려 쓰면 None.
struct Owned(Option<Arc<Runner>>);

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    let cfg = Config::from_env();
    let url = cfg.url();

    let app = tauri::Builder::default()
        .setup(move |app| {
            let runner = match tauri::async_runtime::block_on(hudson_fleet::bind(cfg.clone())) {
                Ok(Start::Ready(server)) => {
                    let runner = server.runner();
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
            app.manage(Owned(runner));

            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
                .title("hudson-fleet")
                .inner_size(1280.0, 860.0)
                .min_inner_size(720.0, 520.0)
                .build()?;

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
        .on_window_event(|window, event| {
            // 창을 닫으면 숨기기만 한다. Job 은 계속 돈다.
            if let WindowEvent::CloseRequested { api, .. } = event {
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
                if let Some(runner) = &owned.0 {
                    runner.kill_all();
                }
            }
        }
        _ => {}
    });
}
