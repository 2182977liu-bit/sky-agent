#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! sky-agent：freefall 的 Windows 壳。
//!
//! 结构：
//! - [`settings`] / [`secrets`]：配置（`%APPDATA%\sky-agent\settings.json`）与密钥（凭据管理器）。
//! - [`brain`]：起/停 `python -m freefall serve`。
//! - [`audio`]：麦克风采集（PCM16 24 kHz 单声道）。
//! - [`session`]：一条后台线程跑 `freefall-client-core` 的会话，UI 通过事件看它。
//!
//! 三个窗口：主面板（设置 + 文本/语音输入 + 日志）、确认弹窗（drive 模式的确认）、
//! 全屏透明覆盖层（Guide 模式的屏幕绘制）。

mod audio;
mod brain;
mod secrets;
mod session;
mod settings;

use std::sync::{Arc, Mutex};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager, WindowEvent};

use session::{Shared, UiEvent};

type SharedState = Arc<Mutex<Shared>>;

const CONFIRM_LABEL: &str = "confirm";
const OVERLAY_LABEL: &str = "overlay";

/// 托盘图标取自 `icons/icon.png`；Tauri 2 的窗口图标要 RGBA。
fn window_icon(app: &tauri::App) -> Option<tauri::image::Image<'static>> {
    let path = app
        .path()
        .resolve("icons/icon.png", tauri::path::BaseDirectory::Resource)
        .ok()?;
    if !path.exists() {
        return None;
    }
    // `image-png` feature 只给 Image 读 PNG 的能力；解码走 tauri 自己。
    std::fs::read(&path).ok().and_then(|b| tauri::image::Image::from_bytes(&b).ok())
}

#[tauri::command]
fn get_settings() -> settings::Settings {
    settings::load()
}

#[tauri::command]
fn save_settings(app: tauri::AppHandle, settings: settings::Settings) -> Result<(), String> {
    // 端口只有不在跑的时候能改。
    if let Some(shared) = app.try_state::<SharedState>() {
        if shared.lock().unwrap().running {
            return Err("会话在跑，先停止再改设置".into());
        }
    }
    settings::save(&settings)
}

#[tauri::command]
fn key_status() -> Vec<(String, String, bool)> {
    secrets::status()
}

#[tauri::command]
fn save_key(name: String, value: String) -> Result<(), String> {
    secrets::set(&name, &value)
}

#[tauri::command]
fn start_session(app: tauri::AppHandle) -> Result<(), String> {
    let s = settings::load();
    if s.mode == "drive" && !s.drive_consent {
        return Err("drive 模式需要先勾选同意".into());
    }
    let shared = app.state::<SharedState>().inner().clone();
    session::start(app, shared, s)
}

#[tauri::command]
fn stop_session(app: tauri::AppHandle) {
    session::stop(&app);
}

#[tauri::command]
fn send_text(app: tauri::AppHandle, text: String) -> Result<(), String> {
    session::send_text(&app, text)
}

#[tauri::command]
fn talk(app: tauri::AppHandle, on: bool) -> Result<(), String> {
    session::talk(&app, on)
}

#[tauri::command]
fn draw_event(app: tauri::AppHandle, kind: String) -> Result<(), String> {
    session::draw_event(&app, &kind)
}

#[tauri::command]
fn set_draw_enabled(app: tauri::AppHandle, enabled: bool) {
    session::set_draw_enabled(&app, enabled);
}

#[tauri::command]
fn confirm_reply(app: tauri::AppHandle, approved: bool) {
    session::confirm_reply(&app, approved);
}

#[tauri::command]
fn pending_confirm(app: tauri::AppHandle) -> Option<session::PendingConfirm> {
    session::pending_confirm(&app)
}

#[tauri::command]
fn show_main(app: tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn build_windows(app: &mut tauri::App) -> tauri::Result<()> {
    let icon = window_icon(app);

    let mut main = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into()))
        .title("Sky Agent")
        .inner_size(460.0, 760.0)
        .min_inner_size(420.0, 620.0)
        .visible(false);
    if let Some(i) = icon.clone() {
        main = main.icon(i);
    }
    main.build()?;

    let mut confirm = tauri::WebviewWindowBuilder::new(app, CONFIRM_LABEL, tauri::WebviewUrl::App("confirm.html".into()))
        .title("确认操作")
        .inner_size(420.0, 230.0)
        .always_on_top(true)
        .visible(false)
        .skip_taskbar(true);
    if let Some(i) = icon.clone() {
        confirm = confirm.icon(i);
    }
    confirm.build()?;

    let mut overlay = tauri::WebviewWindowBuilder::new(app, OVERLAY_LABEL, tauri::WebviewUrl::App("overlay.html".into()))
        .title("sky-agent overlay")
        .fullscreen(true)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .shadow(false)
        .focused(false)
        .visible(false)
        .skip_taskbar(true);
    if let Some(i) = icon {
        overlay = overlay.icon(i);
    }
    overlay.build()?;

    Ok(())
}

fn build_tray(app: &mut tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示面板", true, None::<&str>)?;
    let start = MenuItem::with_id(app, "start", "开始", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "停止", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &start, &stop, &PredefinedMenuItem::separator(app)?, &quit])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("Sky Agent")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app.clone()),
            "start" => {
                let _ = start_session(app.clone());
            }
            "stop" => session::stop(app),
            "quit" => {
                session::stop(app);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let tauri::tray::TrayIconEvent::Click { button: tauri::tray::MouseButton::Left, .. } = event {
                show_main(tray.app_handle().clone());
            }
        });
    if let Some(i) = window_icon(app) {
        builder = builder.icon(i);
    }
    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(Arc::new(Mutex::new(Shared::default())) as SharedState)
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            key_status,
            save_key,
            start_session,
            stop_session,
            send_text,
            talk,
            draw_event,
            set_draw_enabled,
            confirm_reply,
            pending_confirm,
            show_main,
        ])
        .setup(|app| {
            build_windows(app)?;
            build_tray(app)?;
            let handle = app.handle().clone();
            // 快捷键：Ctrl+Alt+S 显示面板，Ctrl+Alt+X 停止。
            let _ = app.global_shortcut().on_shortcut("CmdOrCtrl+Alt+S", move |_app, _sc, _ev| {
                show_main(handle.clone());
            });
            let stop_handle = app.handle().clone();
            let _ = app.global_shortcut().on_shortcut("CmdOrCtrl+Alt+X", move |_app, _sc, _ev| {
                session::stop(&stop_handle);
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // 关主面板只是隐藏；真正退出走托盘。
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
