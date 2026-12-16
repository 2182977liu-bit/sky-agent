"""Claude 订阅 provider：用用户自己装好并登录的 Claude Code CLI 出计划。

`claudecode:` 跑的是用户本机已有的 Claude Code CLI（`claude auth login` 登录），
所以有 Claude 订阅的人不用 API key 也能用。做法：一轮非交互的 `claude -p`，
stdin/stdout 走 stream-json，截图以 base64 图片块从 stdin 送进去。

**这与上游 Freefall 的立场不同。** 上游 `accounts.py` 写明"Anthropic 的条款不
允许别的应用拿 Claude Free/Pro/Max/Ultra 订阅转发请求"，所以它只把已登录的
Claude Code 导向 Anthropic API key，不提供这条路。本 provider 移植自同源的
open-skydive（`src/openskydive/providers/claude_code.py`），是本仓库自己的选择：
它只在用户显式选 `claudecode:` 时启用，是否合乎 Anthropic 的条款由使用者自己
判断。

边界（与 Codex provider 相同）：

- 只在常见安装目录和绝对 PATH 目录里找 `claude`，并且只跑通过
  `chatgpt.trusted_executable` 的文件（Windows 上是 `wincli` 的规则，比 POSIX
  弱，见 `wincli.py`）。从不自动安装。
- 从不读取、复制或转发 Claude 的凭据；CLI 自己登录。子进程拿到的是精简过的
  环境，不含任何 API key（否则 CLI 会按 API 计费而不是按订阅）。
- 锁死：不给工具、不给 MCP server、不给斜杠命令、不留会话、工作目录是空的
  临时目录。模型只能把命令行当文本写出来，照样过 LineParser、安全闸门和模式。
- 每次 `stream()` 一个进程；brain 每轮把完整上下文重发。
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import tempfile
from pathlib import Path
from typing import Any, AsyncIterator, Sequence

from . import chatgpt, wincli
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

SIGN_IN_HINT = "Run `claude auth login` in a terminal and sign in with your Claude account."
INSTALL_HINT = (
    "Freefall could not find a trusted Claude Code CLI. Install it yourself (see docs.claude.com/claude-code), "
    "run `claude auth login`, or set claude_bin / FREEFALL_CLAUDE_BIN to its absolute path."
)
# Nothing the model could use to act on the machine.
LOCKDOWN_ARGS = ["--tools", "", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence"]
_ENV_NAMES = {
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "LANG", "LANGUAGE", "TZ", "TMPDIR",
    "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY",
    "http_proxy", "https_proxy", "no_proxy", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "CLAUDE_CONFIG_DIR",
    "__CF_USER_TEXT_ENCODING",
}
_API_KEY_PREFIXES = ("ANTHROPIC_", "OPENAI_", "GEMINI_")


def find_claude(config: Any = None, env: dict[str, str] | None = None, home: Path | None = None) -> str | None:
    """Absolute path to the user's Claude Code CLI, or None. Looks only; never installs.

    An explicit `claude_bin` / FREEFALL_CLAUDE_BIN must be an absolute path to a
    trusted executable, and nothing else is tried. Otherwise the usual install
    folders come first, then absolute PATH folders (empty, relative and
    current-folder entries are skipped)."""
    env = os.environ if env is None else env
    home = home or Path.home()
    override = (getattr(config, "claude_bin", "") or env.get("FREEFALL_CLAUDE_BIN") or "").strip()
    if override:
        p = os.path.expanduser(override)
        return chatgpt.trusted_executable(p) if os.path.isabs(p) else None
    seen: set[str] = set()
    for folder in [*chatgpt._candidate_dirs(home), *chatgpt._path_dirs(env)]:
        if folder in seen or not chatgpt._safe_owner(Path(folder)):
            continue
        seen.add(folder)
        for name in chatgpt._binary_names("claude"):
            found = chatgpt.trusted_executable(os.path.join(folder, name))
            if found:
                return found
    return None


def child_env(env: dict[str, str] | None = None) -> dict[str, str]:
    src = os.environ if env is None else env
    keep = _ENV_NAMES | (set(wincli.ENV_KEEP) if wincli.available() else set())
    out = {
        k: v
        for k, v in src.items()
        if (k if not wincli.available() else k.upper()) in keep
        and not k.upper().startswith(_API_KEY_PREFIXES)
    }
    out["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"] = "1"
    return out


def user_message_line(text: str, images: Sequence[Frame]) -> str:
    """One stream-json user message: a text block plus one base64 image block per frame."""
    content: list[dict] = [{"type": "text", "text": text}]
    for f in images:
        content.append(
            {"type": "image", "source": {"type": "base64", "media_type": f.mime,
                                          "data": base64.b64encode(f.jpeg).decode("ascii")}}
        )
    return json.dumps({"type": "user", "message": {"role": "user", "content": content}}, ensure_ascii=False)


def build_argv(claude: str, model: str, system: str) -> list[str]:
    argv = [claude, "-p", "--verbose", "--include-partial-messages",
            "--input-format", "stream-json", "--output-format", "stream-json", *LOCKDOWN_ARGS]
    if model and model != "default":
        argv += ["--model", model]
    if system:
        argv += ["--system-prompt", system]
    return argv


def delta_text(event: dict) -> str:
    """The text of a streamed delta event, else ''."""
    if event.get("type") != "stream_event":
        return ""
    ev = event.get("event") or {}
    if ev.get("type") == "content_block_delta":
        d = ev.get("delta") or {}
        if d.get("type") == "text_delta":
            return d.get("text") or ""
    return ""


class ClaudeCodeProvider:
    supports_images = True
    supports_audio_in = False

    def __init__(self, model: str = "", config=None) -> None:
        self.model = "" if model == "default" else model
        self.name = f"claudecode:{self.model}" if self.model else "claudecode"
        self.timing = StreamTiming()
        self._config = config

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        self.timing = StreamTiming()
        claude = find_claude(self._config)
        if not claude:
            raise ProviderError(INSTALL_HINT)
        system = "\n\n".join(m.content for m in messages if m.role == "system")
        text = "\n\n".join(m.content for m in messages if m.role != "system")
        with tempfile.TemporaryDirectory(prefix="freefall-claude-") as cwd:
            proc = await asyncio.create_subprocess_exec(
                *build_argv(claude, self.model, system),
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
                cwd=cwd, env=child_env(), limit=16 * 1024 * 1024,
            )
            assert proc.stdin and proc.stdout and proc.stderr
            proc.stdin.write((user_message_line(text, images) + "\n").encode())
            await proc.stdin.drain()
            proc.stdin.close()
            self.timing.mark_headers()
            streamed = False
            final = ""
            try:
                async for raw in proc.stdout:
                    try:
                        ev = json.loads(raw)
                    except json.JSONDecodeError:
                        continue
                    chunk = delta_text(ev)
                    if chunk:
                        streamed = True
                        self.timing.mark_token()
                        yield chunk
                    elif ev.get("type") == "result":
                        if ev.get("is_error"):
                            msg = str(ev.get("result") or "the Claude CLI reported an error")
                            if "login" in msg.lower() or "auth" in msg.lower():
                                msg += " " + SIGN_IN_HINT
                            raise ProviderError(msg)
                        final = ev.get("result") or ""
                        usage = ev.get("usage") or {}
                        self.timing.input_tokens = usage.get("input_tokens")
                        self.timing.output_tokens = usage.get("output_tokens")
                if not streamed and final:
                    self.timing.mark_token()
                    yield final
                code = await proc.wait()
                if code != 0 and not streamed and not final:
                    err = (await proc.stderr.read()).decode(errors="replace").strip()[:300]
                    raise ProviderError(f"Claude CLI exited with {code}. {err} {SIGN_IN_HINT}".strip())
            finally:
                if proc.returncode is None:
                    proc.kill()
                    await proc.wait()
                self.timing.mark_done()


def create(model: str, config=None) -> ClaudeCodeProvider:
    return ClaudeCodeProvider(model, config)
