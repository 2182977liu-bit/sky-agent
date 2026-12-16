#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Sky Agent 的 Tauri 壳：托盘 + 主面板 + 确认弹窗 + 绘制覆盖层。
//!
//! 会话本身在 [`session`] 模块的线程里跑；这里只管界面、设置、密钥和 brain 进程。

mod audio;
mod brain;
#[cfg(windows)]
mod job;
#[cfg(not(windows))]
mod job {
    pub struct Job;
    impl Job {
        pub fn new() -> Result<Self, String> {
            Err("Job Object 仅 Windows".into())
        }
        pub fn assign(&self, _: &std::process::Child) -> Result<(), String> {
            Ok(())
        }
    }
}
mod secrets;
mod session;
mod settings;

use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use session::{Cmd, ConfirmGate, SessionHandle};
use settings::Settings;

pub struct AppState {
    settings: Mutex<Settings>,
    session: Mutex<Option<SessionHandle>>,
    brain: Mutex<Option<brain::Brain>>,
    mcp: Mutex<Option<brain::Brain>>,
    job: Option<Arc<job::Job>>,
    gate: Arc<ConfirmGate>,
    draw: Arc<AtomicBool>,
}

#[tauri::command]
fn get_settings(state: tauri::State<'_, AppState>) -> Settings {
    state.settings.lock().map(|s| s.clone()).unwrap_or_default()
}

#[tauri::command]
fn save_settings(state: tauri::State<'_, AppState>, settings: Settings) -> Result<(), String> {
    settings::save(&settings)?;
    state.draw.store(settings.draw_enabled, Ordering::SeqCst);
    if let Ok(mut s) = state.settings.lock() {
        *s = settings;
    }
    Ok(())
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
fn start_session(app: AppHandle) -> Result<(), String> {
    start(&app)
}

#[tauri::command]
fn stop_session(app: AppHandle) {
    stop(&app);
}

#[tauri::command]
fn send_text(state: tauri::State<'_, AppState>, text: String) -> Result<(), String> {
    let guard = state.session.lock().map_err(|_| "状态锁坏了".to_string())?;
    guard.as_ref().ok_or("没有正在跑的会话")?.send(Cmd::Text(text));
    Ok(())
}

#[tauri::command]
fn talk(state: tauri::State<'_, AppState>, on: bool) -> Result<(), String> {
    let guard = state.session.lock().map_err(|_| "状态锁坏了".to_string())?;
    let handle = guard.as_ref().ok_or("没有正在跑的会话")?;
    handle.send(if on { Cmd::TalkStart } else { Cmd::TalkEnd });
    Ok(())
}

#[tauri::command]
fn confirm_reply(state: tauri::State<'_, AppState>, approved: bool) -> bool {
    state.gate.reply(approved)
}

/// 弹窗窗口是后建的：建起来时把还没回答的那一次请求取走。
#[tauri::command]
fn pending_confirm(state: tauri::State<'_, AppState>) -> Option<serde_json::Value> {
    state.gate.pending()
}

#[tauri::command]
fn draw_event(state: tauri::State<'_, AppState>, kind: String) -> Result<(), String> {
    let guard = state.session.lock().map_err(|_| "状态锁坏了".to_string())?;
    if let Some(handle) = guard.as_ref() {
        handle.send(Cmd::DrawEvent(kind));
    }
    Ok(())
}

#[tauri::command]
fn set_draw_enabled(state: tauri::State<'_, AppState>, enabled: bool) {
    state.draw.store(enabled, Ordering::SeqCst);
}

/// 界面用来判断是不是安装版（自带 brain 运行时）还是源码运行。
#[tauri::command]
fn runtime_status(app: AppHandle) -> serde_json::Value {
    match brain::bundled_python(&app) {
        Some(p) => serde_json::json!({ "bundled": true, "python": p.to_string_lossy() }),
        None => serde_json::json!({ "bundled": false, "python": "" }),
    }
}

/// MCP 服务状态：地址 + token + 是否在跑，界面直接展示给 MCP 客户端用。
#[tauri::command]
fn mcp_status(app: AppHandle) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    let s = state.settings.lock().map_err(|_| "状态锁坏了".to_string())?;
    let running = state
        .mcp
        .lock()
        .ok()
        .and_then(|mut g| g.as_mut().map(|b| b.alive()))
        .unwrap_or(false);
    Ok(serde_json::json!({
        "enabled": s.mcp_enabled,
        "port": s.mcp_port,
        "token": s.mcp_token,
        "url": format!("http://127.0.0.1:{}/mcp", s.mcp_port),
        "running": running,
    }))
}

#[tauri::command]
fn set_mcp(app: AppHandle, enabled: bool) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut s = state.settings.lock().map_err(|_| "状态锁坏了".to_string())?;
        s.mcp_enabled = enabled;
        settings::save(&s)?;
    }
    sync_mcp(&app)
}

/// 本地回环服务的 token：48 位十六进制，够长且无空格。
fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut out = String::new();
    for salt in 0u128..3 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos ^ (pid << 64) ^ salt);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// 按设置把 MCP 子进程拉起来或停掉；已在跑就不重复拉。
fn sync_mcp(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (enabled, mcp_port, brain_port, token, python) = {
        let mut s = state.settings.lock().map_err(|_| "状态锁坏了".to_string())?;
        // 首次开启（或设置里 token 为空）时生成并落盘，保证子进程拿得到合法 token。
        if s.mcp_enabled && s.mcp_token.len() < 32 {
            s.mcp_token = new_token();
            settings::save(&s)?;
        }
        (s.mcp_enabled, s.mcp_port, s.brain_port, s.mcp_token.clone(), s.python.clone())
    };
    let mut slot = state.mcp.lock().map_err(|_| "状态锁坏了".to_string())?;
    if let Some(b) = slot.as_mut() {
        if !enabled {
            b.stop();
            *slot = None;
            return Ok(());
        }
        if b.alive() {
            return Ok(());
        }
        *slot = None;
    }
    if !enabled {
        return Ok(());
    }
    let b = brain::start_mcp(
        brain::bundled_python(app).as_deref(),
        &python,
        mcp_port,
        brain_port,
        &token,
        state.job.as_deref(),
    )?;
    *slot = Some(b);
    Ok(())
}

fn start(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let s = state.settings.lock().map_err(|_| "状态锁坏了".to_string())?.clone();
    if state.session.lock().map(|g| g.is_some()).unwrap_or(false) {
        return Err("已经有会话在跑".into());
    }
    if s.mode == "drive" && !s.drive_consent {
        return Err("drive 模式要先在设置里勾选同意".into());
    }

    if s.start_brain {
        let mut keys = Vec::new();
        if let Some(env) = secrets::env_for(&s.provider) {
            if let Some(value) = secrets::get(env)? {
                keys.push((env.to_string(), value));
            }
        }
        let b = brain::start(
            brain::bundled_python(app).as_deref(),
            &s.python,
            &s.provider,
            &s.decider,
            &s.stt,
            &s.stt_language,
            s.brain_port,
            &keys,
            state.job.as_deref(),
        )?;
        if let Ok(mut slot) = state.brain.lock() {
            *slot = Some(b);
        }
        if let Err(e) = wait_for_port(s.brain_port, Duration::from_secs(20)) {
            let taken = state.brain.lock().ok().and_then(|mut slot| slot.take());
            if let Some(mut b) = taken {
                b.stop();
            }
            return Err(e);
        }
    }

    // MCP 服务跟随设置：开了就随会话一起可用（没开则不动）。
    if let Err(e) = sync_mcp(app) {
        let _ = app.emit("session://error", serde_json::json!({ "code": "mcp", "message": e }));
    }

    let app_for_done = app.clone();
    let on_done = Box::new(move || {
        let Some(state) = app_for_done.try_state::<AppState>() else {
            return;
        };
        let taken = state.brain.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut b) = taken {
            b.stop();
        }
        if let Ok(mut slot) = state.session.lock() {
            *slot = None;
        };
    });
    let handle = session::spawn(
        app.clone(),
        s,
        state.gate.clone(),
        state.draw.clone(),
        on_done,
    );
    if let Ok(mut slot) = state.session.lock() {
        *slot = Some(handle);
    }
    Ok(())
}

fn stop(app: &AppHandle) {
    let state = app.state::<AppState>();
    let handle = state.session.lock().ok().and_then(|mut g| g.take());
    if let Some(h) = handle {
        h.stop();
    }
}

fn wait_for_port(port: u16, timeout: Duration) -> Result<(), String> {
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().map_err(|e| format!("{e}"))?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!("brain 在 {timeout:?} 内没有起来（127.0.0.1:{port} 连不上），看 brain.log"))
}

/// 确认弹窗：有就显示，没有就建一个。
pub(crate) fn ensure_confirm(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("confirm") {
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "confirm", WebviewUrl::App("confirm.html".into()))
        .title("确认操作")
        .inner_size(460.0, 240.0)
        .resizable(false)
        .always_on_top(true)
        .build();
}

/// 绘制覆盖层：全屏、透明、置顶、鼠标穿透。v1 只盖主显示器。
pub(crate) fn ensure_overlay(app: &AppHandle) {
    if app.get_webview_window("overlay").is_some() {
        return;
    }
    if let Ok(w) = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("sky-agent overlay")
        .fullscreen(true)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .build()
    {
        let _ = w.set_ignore_cursor_events(true);
    }
}

fn main() {
    let loaded = settings::load();
    let draw = Arc::new(AtomicBool::new(loaded.draw_enabled));
    // 作业对象建不起来也不致命：还有 stdin 看门狗兜底。
    let job = job::Job::new().ok().map(Arc::new);
    tauri::Builder::default()
        .manage(AppState {
            settings: Mutex::new(loaded),
            session: Mutex::new(None),
            brain: Mutex::new(None),
            mcp: Mutex::new(None),
            job,
            gate: Arc::new(ConfirmGate::default()),
            draw,
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            key_status,
            save_key,
            start_session,
            stop_session,
            send_text,
            talk,
            confirm_reply,
            pending_confirm,
            draw_event,
            set_draw_enabled,
            runtime_status,
            mcp_status,
            set_mcp
        ])
        .setup(|app| {
            let show = MenuItemBuilder::with_id("show", "打开面板").build(app)?;
            let toggle = MenuItemBuilder::with_id("toggle", "开始 / 停止").build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "退出").build(app)?;
            let menu = MenuBuilder::new(app).items(&[&show, &toggle, &quit]).build()?;
            let mut tray = TrayIconBuilder::with_id("tray").menu(&menu);
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_menu_event(|app, event| match event.id().as_ref() {
                "show" => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
                "toggle" => {
                    let running = app
                        .state::<AppState>()
                        .session
                        .lock()
                        .map(|g| g.is_some())
                        .unwrap_or(false);
                    if running {
                        stop(app);
                    } else if let Err(e) = start(app) {
                        let _ = app.emit("session://state", serde_json::json!({ "state": "error", "message": e }));
                    }
                }
                "quit" => app.exit(0),
                _ => {}
            })
            .build(app)?;

            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Sky Agent")
                .inner_size(460.0, 760.0)
                .build()?;
            // MCP 若已开启，随 app 启动，不必等点“开始”。
            let _ = sync_mcp(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // 退出时显式收掉会话与子进程；Job Object 再保证崩溃/被杀时也清干净。
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<AppState>();
                stop(app);
                if let Ok(mut slot) = state.brain.lock() {
                    if let Some(mut b) = slot.take() {
                        b.stop();
                    }
                };
                if let Ok(mut slot) = state.mcp.lock() {
                    if let Some(mut b) = slot.take() {
                        b.stop();
                    }
                };
            }
        });
}
