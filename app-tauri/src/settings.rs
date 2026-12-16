//! 设置：存在 `%APPDATA%\sky-agent\settings.json`。**不含任何密钥**，密钥走
//! [`crate::secrets`]（Windows 凭据管理器）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// brain 的 provider，例如 `openrouter:google/gemini-3.1-flash-lite`、`chatgpt`、
    /// `claudecode`、`ollama:qwen2.5vl`。留空用 brain 自己的默认。
    pub provider: String,
    /// 快判模型，留空用 provider 默认。
    pub decider: String,
    /// 语音识别（`whisper-local` / `openai:gpt-4o-mini-transcribe` / `groq:...` /
    /// `deepseek:asr` / `gemini:...`），留空用 brain 默认。
    pub stt: String,
    pub stt_language: String,
    /// 跑 brain 的 Python（装了 freefall 的解释器或 venv 里的 python.exe）。
    pub python: String,
    pub brain_port: u16,
    /// dry-run / background / drive / guide
    pub mode: String,
    /// 私有模式的绑定应用（可执行名，不带 .exe）；留空为全屏。
    pub private_app: String,
    /// drive 模式同意：只有用户明确同意才允许真实鼠标键盘。
    pub drive_consent: bool,
    pub draw_enabled: bool,
    /// 是否由本程序启动 brain（false = 连接已经在跑的 brain）。
    pub start_brain: bool,
    /// 第一次打开的引导（选模型、贴 key）是否走完了。
    pub onboarded: bool,
    /// 是否随 app 启动 MCP 服务（HTTP，仅回环），供豆包/其它 MCP 客户端控制。
    #[serde(default)]
    pub mcp_enabled: bool,
    #[serde(default = "d_mcp_port")]
    pub mcp_port: u16,
    /// MCP HTTP 的 Bearer token（>=32 位可打印 ASCII）。仅存本机设置文件。
    #[serde(default)]
    pub mcp_token: String,
}

fn d_mcp_port() -> u16 {
    8766
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            provider: String::new(),
            decider: String::new(),
            stt: String::new(),
            stt_language: String::new(),
            python: String::new(),
            brain_port: 8765,
            mode: "dry-run".into(),
            private_app: String::new(),
            drive_consent: false,
            draw_enabled: true,
            start_brain: true,
            onboarded: false,
            mcp_enabled: false,
            mcp_port: d_mcp_port(),
            mcp_token: String::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("sky-agent")
}

pub fn path() -> PathBuf {
    dir().join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| format!("创建配置目录失败：{e}"))?;
    let body = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(path(), body).map_err(|e| format!("写设置失败：{e}"))
}
