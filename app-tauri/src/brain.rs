//! brain 子进程：`python -m freefall serve --host 127.0.0.1 --port <port>`。
//!
//! 密钥通过环境变量传，**不写命令行**（命令行会进日志和进程列表）。
//! `FREEFALL_EXIT_WITH_APP=1` 让 brain 在本程序退出（stdin 关）时一起退出。
//!
//! **stdin 必须是管道并保持句柄打开**：brain 侧 `exit_with_app()` 会读到 EOF 才
//! 退出；如果给 `Stdio::null()`，brain 启动后立刻读到 EOF 自己死掉。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::secrets;
use crate::settings::{self, Settings};

pub struct Brain {
    child: Child,
    log: PathBuf,
}

impl Brain {
    /// stdin 已关闭 → brain 读到 EOF 自行退出；这里再等一下并补一刀。
    pub fn stop(&mut self) {
        drop(self.child.stdin.take());
        for _ in 0..20 {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
    }
}

impl Drop for Brain {
    fn drop(&mut self) {
        self.stop();
    }
}

fn log_path() -> PathBuf {
    let dir = settings::dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("brain.log")
}

fn tail(path: &PathBuf, n: usize) -> String {
    match std::fs::read_to_string(path) {
        Ok(s) => {
            let lines: Vec<&str> = s.lines().collect();
            lines[lines.len().saturating_sub(n)..].join("\n")
        }
        Err(_) => String::new(),
    }
}

/// 启动失败时把 brain.log 的末尾带上，否则只有一句 "program not found"。
fn spawn_error(e: std::io::Error, python: &str) -> String {
    format!(
        "启动 brain 失败：{e}\npython = {python}\n{}\n{}",
        tail(&log_path(), 15),
        "提示：python 必须是装了 freefall 的解释器（`python -m freefall doctor` 能跑通）。"
    )
}

pub fn start(s: &Settings) -> Result<Brain, String> {
    let python = if s.python.trim().is_empty() {
        "python".to_string()
    } else {
        s.python.trim().to_string()
    };
    let log = log_path();
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(|e| format!("打开 brain.log 失败：{e}"))?;
    let err = out.try_clone().map_err(|e| format!("打开 brain.log 失败：{e}"))?;

    let mut cmd = Command::new(&python);
    cmd.args([
        "-m",
        "freefall",
        "serve",
        "--host",
        "127.0.0.1",
        "--port",
        &s.brain_port.to_string(),
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::from(out))
    .stderr(Stdio::from(err))
    .env("FREEFALL_EXIT_WITH_APP", "1");

    if !s.provider.trim().is_empty() {
        cmd.args(["--provider", s.provider.trim()]);
    }
    if !s.decider.trim().is_empty() {
        cmd.args(["--decider", s.decider.trim()]);
    }
    if !s.stt.trim().is_empty() {
        cmd.args(["--stt", s.stt.trim()]);
    }
    if !s.stt_language.trim().is_empty() {
        cmd.args(["--stt-language", s.stt_language.trim()]);
    }

    // 密钥：只放需要的那一个。
    let mut managed: Vec<&str> = Vec::new();
    if let Some(env) = secrets::env_for(&s.provider) {
        if let Some(v) = secrets::get(env)? {
            cmd.env(env, v);
            managed.push(env);
        }
    }
    if let Some(env) = secrets::env_for(&s.decider) {
        if !managed.contains(&env) {
            if let Some(v) = secrets::get(env)? {
                cmd.env(env, v);
                managed.push(env);
            }
        }
    }
    if !managed.is_empty() {
        cmd.env("FREEFALL_APP_KEYS", managed.join(","));
    }

    let mut child = cmd.spawn().map_err(|e| spawn_error(e, &python))?;
    // 句柄必须留在 Brain 里；写成 `let _ = cmd.spawn()?.stdin.take()` 会在
    // 这里立刻 drop，等于告诉 brain "app 已经没了"。
    let _stdin = child.stdin.take();
    Ok(Brain { child, log })
}

impl Brain {
    pub fn log_tail(&self, n: usize) -> String {
        tail(&self.log, n)
    }
}

/// 探活：连一下 brain 的端口。
pub fn alive(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        std::time::Duration::from_millis(400),
    )
    .is_ok()
}

/// 让子进程在 Windows 上不弹黑框。
pub fn no_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd;
}

/// 写一行到 brain 的 stdin（保留给后续扩展）。
pub fn write_stdin(stdin: &mut Option<std::process::ChildStdin>, line: &str) {
    if let Some(w) = stdin.as_mut() {
        let _ = w.write_all(line.as_bytes());
        let _ = w.flush();
    }
}
