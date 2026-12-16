"""Windows 上的 CLI 信任检查（Codex、Claude Code 等"复用本机订阅"的路子）。

上游的检查是 POSIX 的：文件、它的文件夹、以及符号链接指向的文件和文件夹，
都必须只有 root、admin 组或当前用户能改（`st_uid` / `st_mode`）。Windows 上没有
这些位，`providers/chatgpt.py` 因此在 Windows 上一律拒绝（`ownership_issue()`），
`chatgpt:` 和 `claudecode:` 这类 provider 在 Windows 上根本找不到 CLI。

这里给一个意图相同、但**更弱**的 Windows 规则：

- 只认系统目录（`%SystemRoot%`、`%ProgramFiles%`、`%ProgramFiles(x86)%`、
  `%ProgramData%`）和当前用户自己的目录（`%LOCALAPPDATA%`、`%APPDATA%`、
  `%USERPROFILE%`）下面的路径；
- 绝不认 `%TEMP%`、`Downloads`、`Desktop`、`Public`、当前目录和 UNC/网络路径；
- 路径解析后（穿过符号链接和目录联接）必须仍然落在上述目录里。

比 POSIX 的检查弱在哪里：标准库证明不了"只有当前用户能写"，管理员和 SYSTEM
仍然能改这些目录。它挡的是别的用户、临时目录和随手下载的假 CLI，不是提权。
真要更严，用 `FREEFALL_CODEX_BIN` / `FREEFALL_CLAUDE_BIN` 指定绝对路径。
"""

from __future__ import annotations

import os
from pathlib import Path

_ROOT_VARS = (
    "SystemRoot",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "ProgramData",
    "LOCALAPPDATA",
    "APPDATA",
    "USERPROFILE",
)

# 常见安装位置：npm 全局 shim、用户级安装器、winget 链接、node 本身。
_SUBDIRS = (
    ("npm",),
    ("Programs",),
    (".local", "bin"),
    (".bun", "bin"),
    (".cargo", "bin"),
    ("Microsoft", "WinGet", "Links"),
    ("nodejs",),
)

# 子进程需要的环境变量（Windows 上 `os.environ` 的键都是大写）。
ENV_KEEP = frozenset(
    {
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "PROGRAMW6432",
        "SYSTEMDRIVE",
        "OS",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_IDENTIFIER",
        "PSMODULEPATH",
        "USER",
        "USERNAME",
        "LOGNAME",
        "LANG",
        "TERM",
        "TZ",
        "CODEX_HOME",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "NODE_EXTRA_CA_CERTS",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "ALL_PROXY",
    }
)


def available() -> bool:
    """This is the Windows rule (elsewhere the POSIX check in `chatgpt` applies)."""
    return os.name == "nt"


def _norm(path: str | Path) -> str:
    return os.path.normcase(os.path.normpath(str(path)))


def _resolve(path: str | Path) -> str | None:
    try:
        return _norm(Path(path).resolve(strict=True))
    except (OSError, RuntimeError, ValueError):
        return None


def roots() -> list[str]:
    out: list[str] = []
    for name in _ROOT_VARS:
        value = os.environ.get(name)
        if not value:
            continue
        resolved = _resolve(value)
        if resolved and resolved not in out:
            out.append(resolved)
    return out


def forbidden() -> list[str]:
    out: list[str] = []
    for name in ("TEMP", "TMP"):
        value = os.environ.get(name)
        if value:
            out.append(_norm(value))
    system_root = os.environ.get("SystemRoot")
    if system_root:
        out.append(_norm(os.path.join(system_root, "Temp")))
    home = os.environ.get("USERPROFILE")
    if home:
        for tail in (("Downloads",), ("Desktop",), ("AppData", "Local", "Temp")):
            out.append(_norm(os.path.join(home, *tail)))
    public = os.environ.get("PUBLIC")
    if public:
        out.append(_norm(public))
    return [p for p in out if p]


def _ok(path: str) -> bool:
    if path.startswith("\\\\"):  # UNC / 网络盘
        return False
    for bad in forbidden():
        if path == bad or path.startswith(bad + os.sep):
            return False
    return any(path == root or path.startswith(root + os.sep) for root in roots())


def safe_owner(path: str | Path) -> bool:
    """`path`（文件或目录）本身和解析后的真实路径是否都在受信任的根下、不在禁区里。"""
    real = _resolve(path)
    return real is not None and _ok(_norm(path)) and _ok(real)


def names(binary: str) -> list[str]:
    """Windows 上一个 CLI 可能是 `claude.exe`，也可能是 npm 装的 `claude.cmd` shim。"""
    return [f"{binary}.exe", f"{binary}.cmd", f"{binary}.bat", binary]


def candidate_dirs(home: Path) -> list[str]:
    """Windows 上 CLI 常住的文件夹（先于 PATH 搜索，免得 PATH 里靠前的目录抢位）。"""
    out: list[str] = []
    bases = [os.environ.get(v) for v in ("APPDATA", "LOCALAPPDATA", "USERPROFILE", "ProgramFiles", "ProgramFiles(x86)")]
    bases.append(str(home))
    for base in bases:
        if not base:
            continue
        for tail in _SUBDIRS:
            folder = os.path.join(base, *tail)
            if folder not in out:
                out.append(folder)
    return out


def system_dirs() -> list[str]:
    system_root = os.environ.get("SystemRoot")
    if not system_root:
        return []
    return [os.path.join(system_root, "System32"), system_root]
