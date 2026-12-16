//! 会话：一条后台线程跑 `freefall-client-core` 的会话，UI 只发命令、看事件。
//!
//! 线程职责（与 `clients/windows/src/main.rs` 的上游 CLI 相同，只多了界面接缝）：
//! 1. 需要时起 brain；连上 `ws://127.0.0.1:<port>/ws/client`；
//! 2. 握手（`client.hello`）后按 `started` 抓屏发帧；
//! 3. brain 来的 `computer.commands` 逐条过安全闸；
//! 4. 确认弹窗、绘制、麦克风、文本输入都从 UI 线程经共享状态递进来。

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Emitter, Manager};

use freefall_client_core::backend::{AxAction, Backends};
use freefall_client_core::draw::{DrawItem, Drawer};
use freefall_client_core::plan::Mapping;
use freefall_client_core::protocol::brain::{DrawKind, InkDraw, InkShape};
use freefall_client_core::protocol::{
    ClientConfig, ConfirmPolicy, ConfirmRequest, DisplayInfo, Mode, Scope,
};
use freefall_client_core::{Client, Result as CoreResult};

use crate::audio::{self, Mic};
use crate::brain::{self, Brain};
use crate::settings::Settings;

/// 发给前端的窗口事件。
#[derive(Clone, serde::Serialize)]
#[serde(tag = "state")]
pub enum UiEvent {
    #[serde(rename = "connecting")]
    Connecting { message: String },
    #[serde(rename = "running")]
    Running { message: String, mode: String, session: String },
    #[serde(rename = "stopped")]
    Stopped { message: String },
    #[serde(rename = "error")]
    Error { message: String },
    #[serde(rename = "log")]
    Log { line: String },
    #[serde(rename = "label")]
    Label { label: String },
    #[serde(rename = "say")]
    Say { text: String },
    #[serde(rename = "brain-error")]
    BrainError { code: String, message: String },
    #[serde(rename = "talk")]
    Talk { on: bool },
}

/// 确认弹窗上显示的内容。
#[derive(Clone, serde::Serialize)]
pub struct PendingConfirm {
    pub id: String,
    pub summary: String,
    pub countdown_s: u32,
}

/// UI 线程 → 会话线程。
enum UiMsg {
    Text(String),
    Talk(bool),
    Draw(String),
    DrawEnabled(bool),
    Stop,
}

pub struct Shared {
    pub running: bool,
    tx: Option<mpsc::Sender<UiMsg>>,
    /// 确认弹窗的回答：Some(approved) 表示用户答了。
    confirm: Option<mpsc::Sender<bool>>,
    /// 当前等待回答的确认请求（弹窗被重新打开时用）。
    pub pending: Option<PendingConfirm>,
    draw_enabled: bool,
}

impl Default for Shared {
    fn default() -> Self {
        Shared { running: false, tx: None, confirm: None, pending: None, draw_enabled: true }
    }
}

type SharedState = Arc<Mutex<Shared>>;

fn emit(app: &tauri::AppHandle, ev: UiEvent) {
    let name = match &ev {
        UiEvent::Connecting { .. } | UiEvent::Running { .. } | UiEvent::Stopped { .. } | UiEvent::Error { .. } => {
            "session://state"
        }
        UiEvent::Log { .. } => "session://log",
        UiEvent::Label { .. } => "session://label",
        UiEvent::Say { .. } => "session://say",
        UiEvent::BrainError { .. } => "session://error",
        UiEvent::Talk { .. } => "session://talk",
    };
    let _ = app.emit(name, ev);
}

/// 绘制层：把绘制项交给覆盖层窗口。
struct OverlayDrawer {
    app: tauri::AppHandle,
    enabled: bool,
    shown: bool,
    origin: [i64; 2],
    size: [i64; 2],
}

impl OverlayDrawer {
    fn overlay(&self) -> Option<tauri::WebviewWindow> {
        self.app.get_webview_window(crate::OVERLAY_LABEL)
    }

    fn ensure(&mut self, map: &Mapping) {
        if self.shown {
            return;
        }
        let Some(w) = self.overlay() else { return };
        // 覆盖层只盖主显示器（协议里的第一个），多显示器以后再说。
        let _ = w.set_fullscreen(true);
        let _ = w.set_ignore_cursor_events(true);
        let _ = w.show();
        self.origin = [map.region.x, map.region.y];
        self.size = [map.frame.width, map.frame.height];
        self.shown = true;
    }

    fn hide(&mut self) {
        if let Some(w) = self.overlay() {
            let _ = w.hide();
        }
        self.shown = false;
    }

    fn emit_draw(&self, verb: &str, item: &DrawItem, map: &Mapping) -> Result<(), String> {
        let mut payload = serde_json::json!({
            "verb": verb,
            "origin": [map.region.x, map.region.y],
        });
        let obj = payload.as_object_mut().unwrap();
        if let Some(r) = item.rect {
            obj.insert("rect".into(), serde_json::json!(r));
        }
        match item.verb.as_str() {
            "box" | "highlight" | "ellipse" | "erase" if item.numbers.len() == 4 => {
                obj.insert("rect".into(), serde_json::json!([item.numbers[0], item.numbers[1], item.numbers[2], item.numbers[3]]));
            }
            "circle" if item.numbers.len() == 3 => {
                obj.insert("center".into(), serde_json::json!([item.numbers[0], item.numbers[1]]));
                obj.insert("radius".into(), serde_json::json!(item.numbers[2]));
            }
            "line" | "arrow" if item.numbers.len() == 4 => {
                obj.insert("points".into(), serde_json::json!([[item.numbers[0], item.numbers[1]], [item.numbers[2], item.numbers[3]]]));
            }
            "stroke" | "pen" | "marker" => {
                let pts: Vec<[i64; 2]> = item.numbers.chunks(2).map(|c| [c[0], c[1]]).collect();
                obj.insert("points".into(), serde_json::json!(pts));
            }
            "step" if item.numbers.len() == 3 => {
                obj.insert("point".into(), serde_json::json!([item.numbers[1], item.numbers[2]]));
                obj.insert("k".into(), serde_json::json!(item.numbers[0]));
            }
            "label" | "text" | "card" => {
                let p = if let Some(r) = item.rect { [r[0], r[1]] } else { [item.numbers[0], item.numbers[1]] };
                obj.insert("point".into(), serde_json::json!(p));
            }
            "answer" if item.numbers.len() == 2 => {
                obj.insert("point".into(), serde_json::json!([item.numbers[0], item.numbers[1]]));
            }
            _ => {}
        }
        if let Some(t) = &item.text {
            obj.insert("text".into(), serde_json::json!(t));
        }
        if let Some(id) = &item.id {
            obj.insert("id".into(), serde_json::json!(id));
        }
        if let Some(c) = &item.color {
            obj.insert("color".into(), serde_json::json!(c));
        }
        if let Some(w) = item.width {
            obj.insert("width".into(), serde_json::json!(w));
        }
        if item.keep {
            obj.insert("keep".into(), serde_json::json!(true));
        }
        if item.straight {
            obj.insert("straight".into(), serde_json::json!(true));
        }
        self.app.emit("draw", payload).map_err(|e| e.to_string())
    }
}

impl Drawer for OverlayDrawer {
    fn draw(&mut self, item: &DrawItem, map: &Mapping) -> Result<(), String> {
        if !self.enabled {
            return Err("draw_paused".into());
        }
        self.ensure(map);
        self.emit_draw(&item.verb, item, map)
    }

    fn erase(&mut self, id: &str) -> Result<(), String> {
        self.app.emit("draw-erase", serde_json::json!({ "id": id })).map_err(|e| e.to_string())
    }

    fn clear(&mut self) -> Result<(), String> {
        self.app.emit("draw-clear", serde_json::json!({})).map_err(|e| e.to_string())
    }

    fn ink(&mut self, ink: &InkDraw, map: Option<Mapping>) -> Result<(), String> {
        if !self.enabled {
            return Err("draw_paused".into());
        }
        if let Some(m) = &map {
            self.ensure(m);
        }
        let shape = match ink.shape {
            InkShape::Rect => "rect",
            InkShape::Line => "line",
            InkShape::Clear => "clear",
            _ => "line",
        };
        let params = serde_json::json!({
            "x": ink.x, "y": ink.y, "w": ink.w, "h": ink.h, "color": ink.color, "points": ink.points,
        });
        self.app
            .emit("ink", serde_json::json!({ "shape": shape, "params": params, "origin": self.origin }))
            .map_err(|e| e.to_string())
    }
}

/// 私有模式的显示器：core 的 `privacy::private_display` 是 `pub(crate)`，这里自己挑。
fn pick_display(displays: &[DisplayInfo], app: Option<&str>) -> Option<DisplayInfo> {
    if let Some(name) = app {
        let want = name.trim().to_lowercase();
        let hit = displays.iter().find(|d| {
            d.id.to_lowercase().contains(&want)
        });
        if hit.is_some() {
            return hit.cloned();
        }
    }
    displays
        .iter()
        .filter(|d| d.width_pt > 0 && d.height_pt > 0)
        .max_by_key(|d| d.width_pt as i64 * d.height_pt as i64)
        .cloned()
}

fn build_config(s: &Settings) -> Result<ClientConfig, String> {
    let mode = match s.mode.as_str() {
        "dry-run" => Mode::DryRun,
        "background" => Mode::Background,
        "drive" => Mode::Drive,
        "guide" => Mode::Guide,
        other => return Err(format!("未知模式：{other}")),
    };
    let scope = if s.private_app.trim().is_empty() {
        Scope::Full
    } else {
        Scope::Private { app: s.private_app.trim().to_string() }
    };
    Ok(ClientConfig {
        mode,
        scope,
        confirm: if s.drive_consent { ConfirmPolicy::Approve } else { ConfirmPolicy::Deny },
        platform: Some("windows".to_string()),
        ..Default::default()
    })
}

/// 跑一次会话（连接 → 握手 → 主循环 → 收尾）。
fn run_session(app: tauri::AppHandle, shared: SharedState, s: Settings, rx: mpsc::Receiver<UiMsg>) -> Result<(), String> {
    let mut child: Option<Brain> = None;
    if s.start_brain {
        emit(&app, UiEvent::Connecting { message: "启动 brain…".into() });
        let b = brain::start(&s)?;
        child = Some(b);
        // 等端口起来。
        let mut up = false;
        for _ in 0..60 {
            if brain::alive(s.brain_port) {
                up = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if !up {
            let tail = child.as_ref().map(|b| b.log_tail(20)).unwrap_or_default();
            return Err(format!("brain 没有在 15 秒内起来（端口 {}）\n{}", s.brain_port, tail));
        }
    }

    emit(&app, UiEvent::Connecting { message: "连接 brain…".into() });
    let cfg = build_config(&s)?;
    let target = match &cfg.scope {
        Scope::Private { app } => Some(app.clone()),
        Scope::Full => None,
    };
    let mode = cfg.mode;
    let consent = s.drive_consent;

    // 上游 Windows 后端：截屏 / UIA / SendInput / 探测。
    let backends: Backends = freefall_windows::win::backends(target.clone(), mode == Mode::Background);
    freefall_windows::win::init();
    let mut client = Client::connect(format!("ws://127.0.0.1:{}/ws/client", s.brain_port), cfg, backends)
        .map_err(|e| format!("连接 brain 失败：{e}"))?;

    // 界面接缝。
    let (confirm_tx, confirm_rx) = mpsc::channel::<bool>();
    {
        let shared_c = shared.clone();
        client.set_confirm_handler(Box::new(move |r: &ConfirmRequest| {
            let (tx, _old) = {
                let mut g = shared_c.lock().unwrap();
                let old = g.confirm.replace(confirm_tx.clone());
                g.pending = Some(PendingConfirm { id: r.id.clone(), summary: r.summary.clone(), countdown_s: 30 });
                (g.confirm.clone().unwrap(), old)
            };
            drop(tx);
            // 弹窗可能已经开着：直接换内容。
            if let Some(w) = shared_c.lock().unwrap().pending.clone() {
                let _ = w;
            }
            emit_confirm(&shared_c, r);
            // 阻塞到用户回答；弹窗自己倒计时，超时按拒绝。
            confirm_rx.recv().unwrap_or(false)
        }));
    }
    client.set_drawer(Box::new(OverlayDrawer {
        app: app.clone(),
        enabled: s.draw_enabled,
        shown: false,
        origin: [0, 0],
        size: [0, 0],
    }));
    client.set_launcher(Box::new(|name: &str| {
        // 不带 shell 解释：`cmd /C start "" name`，挡掉 `& | < > ^ " %`。
        let bad = ['&', '|', '<', '>', '^', '"', '%'];
        if name.chars().any(|c| bad.contains(&c)) {
            return Err("bad_command: open name has a shell character".into());
        }
        std::process::Command::new("cmd")
            .args(["/C", "start", "", name])
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("open failed: {e}"))
    }));

    // 私有模式：自己把显示器选好告诉 core（core 不做这步）。
    if let Some(name) = &target {
        let displays = client.displays();
        if let Some(d) = pick_display(&displays, Some(name)) {
            client.set_private_display(d.id.clone());
        }
    }

    let session_id = client.start().map_err(|e| format!("握手失败：{e}"))?;
    emit(
        &app,
        UiEvent::Running { message: "已连接".into(), mode: format!("{mode:?}").to_lowercase(), session: session_id.clone() },
    );

    // 用户动了鼠标键盘 → brain 停手（上游的安全闸）。
    let monitor = freefall_windows::win::monitor::Monitor::start();
    client.set_user_monitor(Box::new(move || monitor.drain()));

    let mut mic: Option<Mic> = None;
    let mut talking = false;
    let mut stopping = false;

    while !stopping {
        if client.stopped() {
            emit(&app, UiEvent::Stopped { message: "用户中断".into() });
            break;
        }
        // UI 消息（不等）。
        while let Ok(msg) = rx.try_recv() {
            match msg {
                UiMsg::Text(t) => {
                    if let Err(e) = client.send_text(&t) {
                        emit(&app, UiEvent::Log { line: format!("发送失败：{e}") });
                    }
                }
                UiMsg::Talk(on) => {
                    if on {
                        match audio::start() {
                            Ok(m) => {
                                mic = Some(m);
                                talking = true;
                                emit(&app, UiEvent::Talk { on: true });
                            }
                            Err(e) => emit(&app, UiEvent::Log { line: format!("麦克风：{e}") }),
                        }
                    } else if talking {
                        talking = false;
                        emit(&app, UiEvent::Talk { on: false });
                        if let Some(m) = mic.take() {
                            let pcm = audio::drain(&m);
                            if let Err(e) = client.send_audio(&pcm) {
                                emit(&app, UiEvent::Log { line: format!("发送音频失败：{e}") });
                            } else if let Err(e) = client.end_audio() {
                                emit(&app, UiEvent::Log { line: format!("结束语音失败：{e}") });
                            }
                        }
                    }
                }
                UiMsg::Draw(kind) => {
                    let k = DrawKind::parse(&kind).unwrap_or(DrawKind::Cleared);
                    if let Err(e) = client.report_draw_event(k, None) {
                        emit(&app, UiEvent::Log { line: format!("draw.event：{e}") });
                    }
                    if k == DrawKind::Cleared {
                        let _ = app.emit("draw-clear", serde_json::json!({}));
                    }
                }
                UiMsg::DrawEnabled(on) => {
                    // 只能改标志位；绘制层由 core 持有，这里用事件告诉覆盖层。
                    let _ = app.emit("draw-enabled", serde_json::json!({ "enabled": on }));
                }
                UiMsg::Stop => stopping = true,
            }
        }

        // 按住说话时持续送音频。
        if talking {
            if let Some(m) = &mic {
                let pcm = audio::drain(m);
                if !pcm.is_empty() {
                    if let Err(e) = client.send_audio(&pcm) {
                        emit(&app, UiEvent::Log { line: format!("发送音频失败：{e}") });
                    }
                }
            }
        }

        // 抓一帧（brain 空闲时不会要）。
        if let Err(e) = client.capture_once() {
            emit(&app, UiEvent::Log { line: format!("抓屏失败：{e}") });
        }

        // 收 brain 的消息（最多等 50 ms）。
        match client.pump(Duration::from_millis(50)) {
            Ok(_) => {}
            Err(e) => {
                emit(&app, UiEvent::Error { message: e.clone() });
                return Err(e);
            }
        }

        // 把 brain 的日志 / 标签 / 语音 / 错误搬到 UI。
        for line in client.log.drain(..) {
            emit(&app, UiEvent::Log { line });
        }
        for label in client.labels.drain(..) {
            emit(&app, UiEvent::Label { label });
        }
        for said in client.said.drain(..) {
            emit(&app, UiEvent::Say { text: said });
        }
        for r in client.results.drain(..) {
            if !r.ok {
                emit(&app, UiEvent::BrainError { code: "command".into(), message: r.error.clone().unwrap_or_default() });
            }
        }
        for err in client.errors.drain(..) {
            emit(&app, UiEvent::BrainError { code: err.code.clone(), message: err.message.clone() });
        }
        let _ = consent;
    }

    if let Some(w) = app.get_webview_window(crate::OVERLAY_LABEL) {
        let _ = w.hide();
    }
    let _ = child.as_mut().map(|b| b.stop());
    let _ = CoreResult::<()>::Ok(());
    let _ = AxAction::Press;
    Ok(())
}

/// 把确认请求显示到弹窗上。
fn emit_confirm(shared: &SharedState, r: &ConfirmRequest) {
    let pending = shared.lock().unwrap().pending.clone();
    if let Some(p) = pending {
        if let Some(app) = tauri::AppHandle::try_current() {
            if let Some(w) = app.get_webview_window(crate::CONFIRM_LABEL) {
                let _ = w.show();
                let _ = w.set_focus();
                let _ = app.emit("confirm", p);
            }
        }
    }
    let _ = r;
}

// ---------------------------------------------------------------- UI 侧入口

pub fn start(app: tauri::AppHandle, shared: SharedState, s: Settings) -> Result<(), String> {
    {
        let mut g = shared.lock().unwrap();
        if g.running {
            return Err("已经在跑".into());
        }
        g.running = true;
        g.pending = None;
    }
    let (tx, rx) = mpsc::channel();
    shared.lock().unwrap().tx = Some(tx);
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = run_session(app2.clone(), shared.clone(), s, rx);
        {
            let mut g = shared.lock().unwrap();
            g.running = false;
            g.tx = None;
            g.confirm = None;
            g.pending = None;
        }
        if let Err(e) = result {
            emit(&app2, UiEvent::Error { message: e });
        }
        emit(&app2, UiEvent::Stopped { message: "已停止".into() });
    });
    Ok(())
}

pub fn stop(app: &tauri::AppHandle) {
    let shared = app.state::<SharedState>().inner().clone();
    let tx = shared.lock().unwrap().tx.clone();
    if let Some(tx) = tx {
        let _ = tx.send(UiMsg::Stop);
    }
}

pub fn send_text(app: &tauri::AppHandle, text: String) -> Result<(), String> {
    let shared = app.state::<SharedState>().inner().clone();
    let tx = shared.lock().unwrap().tx.clone().ok_or("没有在跑的会话")?;
    tx.send(UiMsg::Text(text)).map_err(|e| e.to_string())
}

pub fn talk(app: &tauri::AppHandle, on: bool) -> Result<(), String> {
    let shared = app.state::<SharedState>().inner().clone();
    let tx = shared.lock().unwrap().tx.clone().ok_or("没有在跑的会话")?;
    tx.send(UiMsg::Talk(on)).map_err(|e| e.to_string())
}

pub fn draw_event(app: &tauri::AppHandle, kind: &str) -> Result<(), String> {
    let shared = app.state::<SharedState>().inner().clone();
    let tx = shared.lock().unwrap().tx.clone().ok_or("没有在跑的会话")?;
    tx.send(UiMsg::Draw(kind.to_string())).map_err(|e| e.to_string())
}

pub fn set_draw_enabled(app: &tauri::AppHandle, enabled: bool) {
    let shared = app.state::<SharedState>().inner().clone();
    {
        let mut g = shared.lock().unwrap();
        g.draw_enabled = enabled;
    }
    if let Some(tx) = shared.lock().unwrap().tx.clone() {
        let _ = tx.send(UiMsg::DrawEnabled(enabled));
    }
    let _ = app.emit("draw-enabled", serde_json::json!({ "enabled": enabled }));
}

pub fn confirm_reply(app: &tauri::AppHandle, approved: bool) {
    let shared = app.state::<SharedState>().inner().clone();
    let tx = shared.lock().unwrap().confirm.take();
    {
        let mut g = shared.lock().unwrap();
        g.pending = None;
    }
    if let Some(tx) = tx {
        let _ = tx.send(approved);
    }
    if let Some(w) = app.get_webview_window(crate::CONFIRM_LABEL) {
        let _ = w.hide();
    }
}

pub fn pending_confirm(app: &tauri::AppHandle) -> Option<PendingConfirm> {
    let shared = app.state::<SharedState>().inner().clone();
    shared.lock().unwrap().pending.clone()
}
