//! 启动和停止本机 brain：`python -m freefall serve`，只监听 127.0.0.1。

use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};

use crate::settings;

pub struct Brain {
    child: Child,
    /// 一直开着：brain 设了 `FREEFALL_EXIT_WITH_APP=1` 后盯着 stdin，
    /// stdin 一关（app 退出、崩溃、被强杀）它就自己退出，不留后台孤儿进程。
    _stdin: ChildStdin,
}

impl Brain {
    /// 结束进程（先礼后兵：结束不了就 kill）。
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `python` 可以是解释器路径，也可以是空（回落到 `python`）。
pub fn start(
    python: &str,
    provider: &str,
    decider: &str,
    stt: &str,
    stt_language: &str,
    port: u16,
    keys: &[(String, String)],
) -> Result<Brain, String> {
    let exe = if python.trim().is_empty() { "python" } else { python.trim() };
    let mut cmd = Command::new(exe);
    cmd.args(["-m", "freefall", "serve", "--host", "127.0.0.1", "--port", &port.to_string()]);
    if !provider.trim().is_empty() {
        cmd.args(["--provider", provider.trim()]);
    }
    if !decider.trim().is_empty() {
        cmd.args(["--decider", decider.trim()]);
    }
    if !stt.trim().is_empty() {
        cmd.args(["--stt", stt.trim()]);
    }
    if !stt_language.trim().is_empty() {
        cmd.args(["--stt-language", stt_language.trim()]);
    }
    for (name, value) in keys {
        cmd.env(name, value);
    }
    // 只告诉 brain 有哪些密钥由 app 托管，不带值。
    let names: Vec<&str> = keys.iter().map(|(n, _)| n.as_str()).collect();
    cmd.env("FREEFALL_APP_KEYS", names.join(","));
    // app 退出时 brain 跟着退出，不留后台孤儿进程。
    cmd.env("FREEFALL_EXIT_WITH_APP", "1");

    let log_dir = settings::dir();
    std::fs::create_dir_all(&log_dir).map_err(|e| format!("创建日志目录失败：{e}"))?;
    let log_path: PathBuf = log_dir.join("brain.log");
    let log = File::create(&log_path).map_err(|e| format!("打开 brain 日志失败：{e}"))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    cmd.stdout(Stdio::from(log)).stderr(Stdio::from(err));
    // 不能是 null：那样 stdin 立刻 EOF，brain 会当 app 已退出而自杀。
    cmd.stdin(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        format!("启动 brain 失败（{exe}）：{e}。先确认这个解释器里装好了 freefall（仓库根目录 `pip install -e .`）。")
    })?;
    let stdin = child.stdin.take().ok_or("拿不到 brain 的 stdin")?;
    Ok(Brain { child, _stdin: stdin })
}
