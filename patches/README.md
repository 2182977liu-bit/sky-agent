# patches/

本仓库对上游 freefall **已有文件**的改动，一文件一份 unified diff。
新增文件（`app-tauri/`、`clients/core/src/draw.rs`、`src/freefall/providers/claude_code.py`、
`src/freefall/providers/wincli.py`）不在补丁里，它们在仓库中按原路径存放。

补丁由脚本生成并自检：把补丁打回上游原文，结果必须与本仓库的对应文件逐行相同。

| 补丁 | 上游文件 |
|---|---|
| `clients-core-src-lib.rs.patch` | `clients/core/src/lib.rs` |
| `clients-core-src-lines.rs.patch` | `clients/core/src/lines.rs` |
| `clients-core-src-plan.rs.patch` | `clients/core/src/plan.rs` |
| `clients-core-src-session.rs.patch` | `clients/core/src/session.rs` |
| `clients-protocol-src-brain.rs.patch` | `clients/protocol/src/brain.rs` |
| `clients-protocol-src-lib.rs.patch` | `clients/protocol/src/lib.rs` |
| `src-freefall-accounts.py.patch` | `src/freefall/accounts.py` |
| `src-freefall-cli.py.patch` | `src/freefall/cli.py` |
| `src-freefall-providers-__init__.py.patch` | `src/freefall/providers/__init__.py` |
| `src-freefall-providers-chatgpt.py.patch` | `src/freefall/providers/chatgpt.py` |

在上游 freefall 的检出里打补丁：

```powershell
git apply --3way <本仓库>\patches\*.patch
```

上游 `README.md` 在本仓库改名为 `docs/upstream-freefall.md`；上游的 `app/Resources/AppIcon.icns`
（macOS 专用）已删除。两者都不是文本补丁，需要手工处理。
