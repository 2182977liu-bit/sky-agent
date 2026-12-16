//! API key：存 Windows 凭据管理器（`keyring`），不写配置文件、不进日志。
//!
//! 启动 brain 时按名字把密钥放进子进程环境变量，同时设 `FREEFALL_APP_KEYS`
//! 告诉 brain「这些密钥由 app 托管，别要求用户自己 export」。

use keyring::Entry;

const SERVICE: &str = "sky-agent";

/// `(厂商前缀, 环境变量名)`，与 brain 的 `cli.KEY_ENV_FOR` 一致。
pub const KEY_ENV: [(&str, &str); 7] = [
    ("openai", "OPENAI_API_KEY"),
    ("anthropic", "ANTHROPIC_API_KEY"),
    ("gemini", "GEMINI_API_KEY"),
    ("openrouter", "OPENROUTER_API_KEY"),
    ("deepseek", "DEEPSEEK_API_KEY"),
    ("vercel", "AI_GATEWAY_API_KEY"),
    // 豆包订阅：火山方舟 Coding Plan 的 key。
    ("ark", "ARK_API_KEY"),
];

fn entry(name: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, name).map_err(|e| format!("凭据管理器不可用：{e}"))
}

pub fn set(name: &str, value: &str) -> Result<(), String> {
    if !KEY_ENV.iter().any(|(_, env)| *env == name) {
        return Err(format!("未知的密钥名：{name}"));
    }
    let value = value.trim();
    if value.is_empty() {
        return delete(name);
    }
    entry(name)?.set_password(value).map_err(|e| format!("存密钥失败：{e}"))
}

pub fn get(name: &str) -> Result<Option<String>, String> {
    match entry(name)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("读密钥失败：{e}")),
    }
}

pub fn delete(name: &str) -> Result<(), String> {
    match entry(name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("删密钥失败：{e}")),
    }
}

/// 哪些密钥已经存了（只回名字和有没有，不回值）。
pub fn status() -> Vec<(String, String, bool)> {
    KEY_ENV
        .iter()
        .map(|(vendor, env)| {
            let has = get(env).ok().flatten().is_some();
            (vendor.to_string(), env.to_string(), has)
        })
        .collect()
}

/// provider 前缀对应的环境变量名；订阅类（`chatgpt` / `claudecode`）和本地
/// （`ollama` / `lmstudio` / `vllm` / `local`）不需要密钥。
pub fn env_for(provider: &str) -> Option<&'static str> {
    let vendor = provider.split(':').next().unwrap_or(provider).trim();
    KEY_ENV
        .iter()
        .find(|(v, _)| *v == vendor)
        .map(|(_, env)| *env)
}
