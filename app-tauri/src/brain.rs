//! 启动和停止本机 brain：`python -m freefall serve`，只监听 127.0.0.1。
//!
//! 安装版里 brain 运行时（内嵌 Python + freefall + 依赖）随安装包放在资源目录
//! `brain\python\python.exe`，用户什么都不用装；开发时才回落到手填的 Python 或 PATH。

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use tauri::Manager;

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

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// 随安装包一起装进来的 Python（或开发时 `packaging/stage-brain.ps1` 暂存的）。
/// 依次找：资源目录 `brain\python\python.exe`、exe 同级的 `brain\python\python.exe`、
/// 源码树的 `app-tauri\brain-runtime\python\python.exe`。
pub fn bundled_python(app: &tauri::AppHandle) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = app.path().resource_dir() {
        candidates.push(dir.join("brain").join("python").join("python.exe"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("brain").join("python").join("python.exe"));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("brain-runtime")
            .join("python")
            .join("python.exe"),
    );
    candidates.into_iter().find(|p| p.is_file())
}

/// 启动 brain。有内置运行时就用它（`-I -B` 隔离模式，不读用户 site-packages 和 PYTHONPATH）；
/// 没有才用 `python` 参数或 PATH 里的 `python`。
pub fn start(
    bundled: Option<&Path>,
    python: &str,
    provider: &str,
    decider: &str,
    stt: &str,
    stt_language: &str,
    port: u16,
    keys: &[(String, String)],
    job: Option<&crate::job::Job>,
) -> Result<Brain, String> {
    let (exe, prefix): (PathBuf, Vec<OsString>) = match bundled {
        Some(p) => (
            p.to_path_buf(),
            vec!["-I".into(), "-B".into(), "-m".into(), "freefall.cli".into(), "serve".into()],
        ),
        None => {
            let exe = if python.trim().is_empty() { "python" } else { python.trim() };
            (PathBuf::from(exe), vec!["-m".into(), "freefall".into(), "serve".into()])
        }
    };
    let mut cmd = Command::new(&exe);
    cmd.args(&prefix);
    cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()]);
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
        let shown = exe.display();
        if bundled.is_some() {
            format!("启动内置 brain 失败（{shown}）：{e}。安装可能不完整，重新安装一次试试。")
        } else {
            format!("启动 brain 失败（{shown}）：{e}。安装版应自带 brain 运行时；源码运行请先跑 packaging/stage-brain.ps1 或填好 Python 路径。")
        }
    })?;
    let stdin = child.stdin.take().ok_or("拿不到 brain 的 stdin")?;
    if let Some(j) = job {
        // 挂进 KILL_ON_JOB_CLOSE 作业：app 没了，整棵子进程树由系统直接清掉，
        // 不依赖子进程自觉看 stdin（看门狗保留作第二道保险）。
        let _ = j.assign(&child);
    }
    Ok(Brain { child, _stdin: stdin })
}

/// MCP 服务子进程：`cli mcp --http 127.0.0.1:port`，Bearer token 鉴权。
/// 它通过回环控制口桥接到正在跑的 brain；没有 brain 时退化为本地 dry-run 会话。
pub fn start_mcp(
    bundled: Option<&Path>,
    python: &str,
    mcp_port: u16,
    brain_port: u16,
    token: &str,
    job: Option<&crate::job::Job>,
) -> Result<Brain, String> {
    let (exe, prefix): (PathBuf, Vec<OsString>) = match bundled {
        Some(p) => (
            p.to_path_buf(),
            vec!["-I".into(), "-B".into(), "-m".into(), "freefall.cli".into(), "mcp".into()],
        ),
        None => {
            let exe = if python.trim().is_empty() { "python" } else { python.trim() };
            (PathBuf::from(exe), vec!["-m".into(), "freefall".into(), "mcp".into()])
        }
    };
    let mut cmd = Command::new(&exe);
    cmd.args(&prefix);
    cmd.args(["--http", &format!("127.0.0.1:{mcp_port}")]);
    cmd.env("FREEFALL_EXIT_WITH_APP", "1");
    cmd.env("FREEFALL_MCP_TOKEN", token);
    cmd.env("FREEFALL_PORT", brain_port.to_string());
    cmd.env("FREEFALL_NO_BANNER", "1");
    cmd.env("PYTHONIOENCODING", "utf-8");
    cmd.env("PYTHONUTF8", "1");

    let log_dir = settings::dir();
    std::fs::create_dir_all(&log_dir).map_err(|e| format!("创建日志目录失败：{e}"))?;
    let log = File::create(log_dir.join("mcp.log")).map_err(|e| format!("打开 mcp 日志失败：{e}"))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    cmd.stdout(Stdio::from(log)).stderr(Stdio::from(err));
    cmd.stdin(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("启动 MCP 失败（{}）：{e}", exe.display()))?;
    let stdin = child.stdin.take().ok_or("拿不到 MCP 的 stdin")?;
    if let Some(j) = job {
        let _ = j.assign(&child);
    }
    Ok(Brain { child, _stdin: stdin })
}
