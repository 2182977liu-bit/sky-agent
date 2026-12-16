//! 会话线程：把 freefall 的客户端核心跑起来，接上确认弹窗、绘制覆盖层、麦克风
//! 和 `open` 启动器，并把状态事件发给界面。
//!
//! 客户端核心是阻塞式的（`pump` / `poll_user` / `capture_once`），所以整个会话
//! 独占一个线程；界面通过 [`Cmd`] 通道和 `session://*` 事件跟它说话。

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freefall_client_core::backend::Capture;
use freefall_client_core::draw::{DrawItem, Drawer};
use freefall_client_core::plan::Mapping;
use freefall_client_core::privacy::{CaptureScope, TargetBinding};
use freefall_client_core::protocol::brain::{DrawKind, InkDraw, InkShape};
use freefall_client_core::protocol::{BrainEvent, ConfirmRequest, Mode};
use freefall_client_core::safety::Decision;
use freefall_client_core::session::{Client, ClientConfig};
use freefall_client_core::transport::WsTransport;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::audio;
use crate::settings::Settings;

const MAX_DRAWS: usize = 24;
const MAX_KEPT: usize = 8;
const FRAME_EVERY: Duration = Duration::from_millis(1000);

/// 界面 → 会话线程。
pub enum Cmd {
    Text(String),
    TalkStart,
    TalkEnd,
    /// 用户动了绘制（`cleared` / `dismissed` / `moved` / `paused` / `resumed`）。
    DrawEvent(String),
    Stop,
}

pub struct SessionHandle {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
}

impl SessionHandle {
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// 确认弹窗的信箱：会话线程问，界面答。
#[derive(Default)]
pub struct ConfirmGate {
    slot: Mutex<Option<Sender<bool>>>,
    /// 最近一次请求，弹窗窗口是后建的，靠它补上没听到的那一次。
    last: Mutex<Option<Value>>,
}

impl ConfirmGate {
    pub fn reply(&self, approved: bool) -> bool {
        let Ok(mut slot) = self.slot.lock() else {
            return false;
        };
        match slot.take() {
            Some(tx) => tx.send(approved).is_ok(),
            None => false,
        }
    }

    pub fn pending(&self) -> Option<Value> {
        self.last.lock().ok().and_then(|g| g.clone())
    }
}

pub fn spawn(
    app: AppHandle,
    settings: Settings,
    gate: Arc<ConfirmGate>,
    draw: Arc<AtomicBool>,
    on_done: Box<dyn FnOnce() + Send>,
) -> SessionHandle {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    std::thread::spawn(move || {
        let result = run(&app, &settings, rx, &stop_thread, &gate, draw);
        on_done();
        let (state, message) = match result {
            Ok(()) => ("stopped", String::new()),
            Err(e) => ("error", e),
        };
        let _ = app.emit("session://state", json!({ "state": state, "message": message }));
    });
    SessionHandle { tx, stop }
}

fn run(
    app: &AppHandle,
    s: &Settings,
    rx: Receiver<Cmd>,
    stop: &AtomicBool,
    gate: &Arc<ConfirmGate>,
    draw: Arc<AtomicBool>,
) -> Result<(), String> {
    let mode = Mode::parse(&s.mode).ok_or_else(|| format!("未知模式：{}", s.mode))?;
    let url = format!("ws://127.0.0.1:{}/v1/session", s.brain_port);
    let _ = app.emit("session://state", json!({ "state": "connecting", "message": url }));

    freefall_windows::win::init()?;
    let private = s.private_app.trim();
    let target = if private.is_empty() {
        None
    } else {
        Some(freefall_windows::win::find_target(private)?)
    };
    let backends = freefall_windows::win::backends(target, mode == Mode::Background)?;
    let monitor = freefall_windows::win::monitor::Monitor::start()?;
    let transport = WsTransport::connect(&url, Duration::from_secs(5))?;

    let mut cfg = ClientConfig::new(freefall_windows::CLIENT_NAME);
    cfg.mode = mode;
    cfg.drive_consent = s.drive_consent;
    if let Some(binding) = target {
        let display = pick_display(backends.capture.as_ref(), binding)
            .ok_or_else(|| format!("{private:?} 没有可见窗口，找不到该截哪块屏"))?;
        cfg.scope = CaptureScope::Private {
            display,
            binding,
            name: private.to_string(),
        };
    }
    let mut client = Client::new(cfg, transport, backends);
    client.set_user_monitor(Box::new(move || monitor.drain()));

    let app_for_confirm = app.clone();
    let gate_for_confirm = gate.clone();
    client.set_confirm_handler(Box::new(move |req: &ConfirmRequest| {
        let (tx, rx) = mpsc::channel();
        if let Ok(mut slot) = gate_for_confirm.slot.lock() {
            *slot = Some(tx);
        }
        let payload = json!({
            "confirm_id": req.confirm_id,
            "summary": req.summary,
            "countdown_s": req.countdown_s,
        });
        if let Ok(mut last) = gate_for_confirm.last.lock() {
            *last = Some(payload.clone());
        }
        let _ = app_for_confirm.emit("confirm", payload);
        crate::ensure_confirm(&app_for_confirm);
        let wait = Duration::from_secs_f64(req.countdown_s.clamp(1.0, 120.0));
        let approved = matches!(rx.recv_timeout(wait), Ok(true));
        if let Ok(mut slot) = gate_for_confirm.slot.lock() {
            *slot = None;
        }
        if let Ok(mut last) = gate_for_confirm.last.lock() {
            *last = None;
        }
        approved
    }));
    client.set_drawer(Box::new(OverlayDrawer::new(app.clone(), draw.clone())));
    client.set_launcher(Box::new(launch));

    let created = client.start(Duration::from_secs(5))?;
    let _ = app.emit(
        "session://state",
        json!({
            "state": "running",
            "message": "",
            "session": created.session,
            "brain": created.brain,
            "provider": created.provider,
            "mode": mode.as_str(),
        }),
    );
    if draw.load(Ordering::SeqCst) {
        crate::ensure_overlay(app);
    }
    client.capture_once()?;

    let mut last_capture = Instant::now();
    let mut mic: Option<audio::Mic> = None;
    let mut log_seen = 0usize;

    while !stop.load(Ordering::SeqCst) {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Text(text)) => client.send_text(&text)?,
                Ok(Cmd::TalkStart) => {
                    if mic.is_none() {
                        mic = Some(audio::start()?);
                        let _ = app.emit("session://talk", json!({ "on": true }));
                    }
                }
                Ok(Cmd::TalkEnd) => {
                    if let Some(m) = mic.take() {
                        let rest = audio::drain(&m);
                        if !rest.is_empty() {
                            client.send_audio(&rest)?;
                        }
                        client.end_audio()?;
                        let _ = app.emit("session://talk", json!({ "on": false }));
                    }
                }
                Ok(Cmd::DrawEvent(kind)) => {
                    if let Some(kind) = DrawKind::parse(&kind) {
                        client.report_draw_event(kind, None)?;
                    }
                }
                Ok(Cmd::Stop) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }

        // Esc 两次或用户接管：客户端自己会停，这里跟着退出。
        if matches!(client.poll_user()?, Decision::KillAll) || client.stopped() {
            let _ = app.emit(
                "session://state",
                json!({ "state": "stopped", "message": "用户按了 Esc 两次或接管了输入" }),
            );
            return Ok(());
        }

        loop {
            match client.pump(Duration::from_millis(20))? {
                None => break,
                Some(BrainEvent::Say(s)) => {
                    let _ = app.emit("session://say", json!({ "text": s.text }));
                }
                Some(BrainEvent::Label(l)) => {
                    let _ = app.emit("session://label", json!({ "label": l.label, "detail": l.detail }));
                }
                Some(BrainEvent::Error(e)) => {
                    let _ = app.emit("session://error", json!({ "code": e.code, "message": e.message }));
                }
                Some(BrainEvent::TaskUpdated(t)) => {
                    let _ = app.emit("session://task", json!({ "task": t }));
                }
                Some(_) => {}
            }
            if client.stopped() {
                let _ = app.emit(
                    "session://state",
                    json!({ "state": "stopped", "message": "用户按了 Esc 两次" }),
                );
                return Ok(());
            }
        }

        if let Some(m) = &mic {
            let pcm = audio::drain(m);
            if !pcm.is_empty() {
                client.send_audio(&pcm)?;
            }
        }

        if last_capture.elapsed() >= FRAME_EVERY {
            client.capture_once()?;
            last_capture = Instant::now();
        }

        if client.log.len() > log_seen {
            for line in &client.log[log_seen..] {
                let _ = app.emit("session://log", json!({ "line": line }));
            }
            log_seen = client.log.len();
        }
    }
    Ok(())
}

/// 私有模式截哪块屏：绑定实例的第一扇可见窗口占得最多的那块，面积相同取靠前的。
/// 与 core 内部的 `privacy::private_display` 同一规则（它是 `pub(crate)`）。
fn pick_display(capture: &dyn Capture, binding: TargetBinding) -> Option<u32> {
    let displays = capture.displays();
    for window in capture.windows().iter().filter(|w| w.owner == binding && w.on_screen) {
        let mut best: Option<(f64, u32)> = None;
        for d in &displays {
            let [x, y] = d.origin;
            let (w, h) = overlap(window.rect, [x, y, d.width_pt, d.height_pt]);
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let area = w * h;
            if best.map_or(true, |(a, _)| area > a) {
                best = Some((area, d.id));
            }
        }
        if let Some((_, id)) = best {
            return Some(id);
        }
    }
    None
}

/// 两个 `[x, y, w, h]` 的交集尺寸（不相交时为负或零）。
fn overlap(a: [f64; 4], b: [f64; 4]) -> (f64, f64) {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    (w, h)
}

/// `open "name"`：交给 `cmd /C start`。cmd 会再解析一次参数，所以先挡住元字符，
/// 不给 `open "calc & ..."` 这类注入留口子。
fn launch(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("bad_command: empty name".into());
    }
    if name.chars().any(|c| matches!(c, '&' | '|' | '<' | '>' | '^' | '"' | '%')) {
        return Err("bad_command: unsafe characters in the name".into());
    }
    Command::new("cmd")
        .args(["/C", "start", "", name])
        .spawn()
        .map_err(|e| format!("open failed: {e}"))?;
    Ok(())
}

/// 绘制层：把绘制项换算成全局点，转发给覆盖层窗口（`overlay.html`）去画。
struct OverlayDrawer {
    app: AppHandle,
    enabled: Arc<AtomicBool>,
    count: usize,
    kept: usize,
}

impl OverlayDrawer {
    fn new(app: AppHandle, enabled: Arc<AtomicBool>) -> Self {
        OverlayDrawer {
            app,
            enabled,
            count: 0,
            kept: 0,
        }
    }

    fn on(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }
}

impl Drawer for OverlayDrawer {
    fn draw(&mut self, item: &DrawItem, map: &Mapping) -> Result<(), String> {
        if !self.on() {
            return Err("draw_paused".into());
        }
        let kept_after = self.kept + usize::from(item.keep);
        if self.count + 1 > MAX_DRAWS || kept_after > MAX_KEPT {
            return Err("draw_limit".into());
        }
        let payload = to_payload(item, map)?;
        self.app.emit("draw", payload).map_err(|e| e.to_string())?;
        self.count += 1;
        self.kept = kept_after;
        Ok(())
    }

    fn erase(&mut self, id: &str) -> Result<(), String> {
        self.app
            .emit("draw-erase", json!({ "id": id }))
            .map_err(|e| e.to_string())?;
        self.count = self.count.saturating_sub(1);
        Ok(())
    }

    fn clear(&mut self) -> Result<(), String> {
        self.app.emit("draw-clear", json!({})).map_err(|e| e.to_string())?;
        self.count = 0;
        self.kept = 0;
        Ok(())
    }

    fn ink(&mut self, ink: &InkDraw, map: Option<Mapping>) -> Result<(), String> {
        if !self.on() {
            return Err("draw_paused".into());
        }
        let shape = match &ink.shape {
            InkShape::Circle => "circle",
            InkShape::Rect => "rect",
            InkShape::Arrow => "arrow",
            InkShape::Line => "line",
            InkShape::Text => "text",
            InkShape::Clear => "clear",
        };
        if shape == "clear" {
            return self.clear();
        }
        let Some(map) = map else { return Ok(()) };
        let mut params = ink.params.clone();
        if let Some(color) = &ink.color {
            params.insert("color".into(), json!(color));
        }
        if let Some(ttl) = ink.ttl_ms {
            params.insert("ttl_ms".into(), json!(ttl));
        }
        let payload = to_global_params(&Value::Object(params), &map)?;
        self.app
            .emit("ink", json!({ "shape": shape, "params": payload }))
            .map_err(|e| e.to_string())
    }
}

/// 一条绘制项 → 覆盖层能直接画的 JSON（全局点，原点也带上）。
fn to_payload(item: &DrawItem, map: &Mapping) -> Result<Value, String> {
    let sx = map.region[2] / map.frame[0] as f64;
    let sy = map.region[3] / map.frame[1] as f64;
    let pt = |x: i64, y: i64| -> Result<[f64; 2], String> {
        let (gx, gy) = map.to_global(x, y)?;
        Ok([gx, gy])
    };
    let rect = |x: i64, y: i64, w: i64, h: i64| -> Result<[f64; 4], String> {
        let (gx, gy) = map.to_global(x, y)?;
        Ok([gx, gy, w as f64 * sx, h as f64 * sy])
    };
    let n = &item.numbers;
    let mut out = json!({
        "verb": item.verb,
        "id": item.id,
        "text": item.text,
        "color": item.color,
        "keep": item.keep,
        "width": item.width,
        "straight": item.straight,
        "origin": [map.region[0], map.region[1]],
    });
    match item.verb.as_str() {
        "box" | "highlight" | "ellipse" => {
            let r = match item.rect {
                Some([x, y, w, h]) => rect(x, y, w, h)?,
                None => rect(n[0], n[1], n[2], n[3])?,
            };
            out["rect"] = json!(r);
        }
        "circle" => {
            let (cx, cy, r) = match item.rect {
                Some([x, y, w, h]) => (x + w / 2, y + h / 2, (w.max(h) / 2).max(1)),
                None => (n[0], n[1], n[2]),
            };
            out["center"] = json!(pt(cx, cy)?);
            out["radius"] = json!(r as f64 * sx);
        }
        "line" | "arrow" => {
            let (a, b) = match item.rect {
                Some([x, y, w, h]) => (pt(x, y)?, pt(x + w / 2, y + h / 2)?),
                None => (pt(n[0], n[1])?, pt(n[2], n[3])?),
            };
            out["points"] = json!([a, b]);
        }
        "stroke" => {
            let mut pts = Vec::new();
            for c in n.chunks(2) {
                pts.push(pt(c[0], c[1])?);
            }
            out["points"] = json!(pts);
        }
        "step" => {
            let (k, p) = match item.rect {
                Some([x, y, w, h]) => (n.first().copied().unwrap_or(1), pt(x + w / 2, y + h / 2)?),
                None => (n[0], pt(n[1], n[2])?),
            };
            out["k"] = json!(k);
            out["point"] = json!(p);
        }
        "label" | "card" | "text" => {
            let p = match item.rect {
                Some([x, y, w, h]) => pt(x + w / 2, y + h / 2)?,
                None => pt(n[0], n[1])?,
            };
            out["point"] = json!(p);
        }
        "pen" | "marker" => {
            let (mut x, mut y) = (n[0], n[1]);
            let mut pts = vec![pt(x, y)?];
            for c in n[2..].chunks(2) {
                x += c[0];
                y += c[1];
                pts.push(pt(x, y)?);
            }
            out["points"] = json!(pts);
        }
        "answer" => {
            if n.len() == 2 {
                out["point"] = json!(pt(n[0], n[1])?);
            }
        }
        other => return Err(format!("bad_command: cannot draw {other}")),
    }
    Ok(out)
}

/// `ink.draw` 的 params（帧像素）→ 全局点。
fn to_global_params(params: &Value, map: &Mapping) -> Result<Value, String> {
    let mut out = params.clone();
    let obj = out.as_object_mut().ok_or("bad ink params")?;
    let sx = map.region[2] / map.frame[0] as f64;
    let sy = map.region[3] / map.frame[1] as f64;
    for (kx, ky) in [("x", "y"), ("x1", "y1"), ("x2", "y2")] {
        let pair = (obj.get(kx).and_then(Value::as_i64), obj.get(ky).and_then(Value::as_i64));
        if let (Some(x), Some(y)) = pair {
            let (gx, gy) = map.to_global(x, y)?;
            obj.insert(kx.into(), json!(gx));
            obj.insert(ky.into(), json!(gy));
        }
    }
    for (key, scale) in [("w", sx), ("h", sy)] {
        let v = obj.get(key).and_then(Value::as_i64);
        if let Some(v) = v {
            obj.insert(key.into(), json!(v as f64 * scale));
        }
    }
    let pts = obj.get("points").and_then(Value::as_array).cloned();
    if let Some(pts) = pts {
        let mut converted = Vec::new();
        for p in pts {
            let arr = p.as_array().ok_or("bad ink point")?;
            if arr.len() != 2 {
                return Err("bad ink point".into());
            }
            let x = arr[0].as_i64().ok_or("bad ink point")?;
            let y = arr[1].as_i64().ok_or("bad ink point")?;
            let (gx, gy) = map.to_global(x, y)?;
            converted.push(json!([gx, gy]));
        }
        obj.insert("points".into(), json!(converted));
    }
    Ok(out)
}
