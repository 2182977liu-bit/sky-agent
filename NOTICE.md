# NOTICE

本仓库（sky-agent）是 [walidboulanouar/freefall](https://github.com/walidboulanouar/freefall) 的衍生作品，
并移植了 [Anil-matcha/open-skydive](https://github.com/Anil-matcha/open-skydive) 的一部分代码。
两者都是 MIT 许可，版权声明原样保留。

## 上游

| 项目 | 许可 | 版权 | 本仓库用到的部分 |
|---|---|---|---|
| freefall | MIT，见 [`LICENSE`](LICENSE) | Copyright (c) 2026 Freefall contributors | `src/freefall/`（Python brain）、`clients/`（Rust 客户端核心 + Windows/Linux 后端 + Rust 化的 brain 组件）、`protocol/`、`tests/`、`scripts/`、`app/`（macOS Swift 客户端，只作协议与界面参考）、`Makefile`、`pyproject.toml`、`CONTRIBUTING.md`、`SECURITY.md`、`.env.example`、`.gitignore` |
| open-skydive | MIT，见 [`licenses/open-skydive-LICENSE.txt`](licenses/open-skydive-LICENSE.txt) | Copyright (c) 2026 Freefall contributors（原作）；Copyright (c) 2026 Open Skydive contributors | `src/freefall/providers/claude_code.py`（由 `src/openskydive/providers/claude_code.py` 移植：改成 freefall 的包名、CLI 名 `FREEFALL_CLAUDE_BIN`、接入 `wincli` 的 Windows 规则） |

上游 README 原文保留在本地 `docs/upstream-freefall.md`（随完整工程一起推送，见 README 文末）。

未从 freefall 复制：`assets/`、`benchmarks/`、`BENCHMARKS.md`、`.github/`、`docs/`（上游的官网静态站）。

## 本仓库的改动

### 新增

| 路径 | 内容 |
|---|---|
| `app-tauri/` | Tauri 2 壳：托盘、主面板、确认弹窗、绘制覆盖层、设置、凭据、brain 进程、麦克风采集、会话线程 |
| `clients/core/src/draw.rs` | 绘制行解析、绘制项、[`Drawer`] 接缝、包围盒与相交判断（带单元测试） |
| `src/freefall/providers/claude_code.py` | `claudecode:` provider，用本机 Claude Code CLI 出计划（移植自 open-skydive） |
| `src/freefall/providers/wincli.py` | Windows 上的 CLI 信任规则、常见安装目录、可执行名、子进程环境变量白名单 |
| `README.md`、`NOTICE.md`、`licenses/open-skydive-LICENSE.txt` | 说明与许可 |
| `patches/` | 对上游已有文件的改动，一文件一份 unified diff（已自检：打回上游原文后与本仓库逐行相同） |

### 修改

| 路径 | 改动 |
|---|---|
| `clients/protocol/src/lib.rs` | `BrainEvent::Ink(InkDraw)` 变体与 `ev::INK_DRAW` 解析分支 |
| `clients/protocol/src/brain.rs` | `DrawKind::parse(&str)` |
| `clients/core/src/lib.rs` | `pub mod draw;` |
| `clients/core/src/lines.rs` | `Line::Draw(DrawLine)`；`posts_input()` 不含绘制；`int` 改为 `pub(crate)`；`parse` 先走绘制解析 |
| `clients/core/src/plan.rs` | `Line::Draw(_)` 不产生任何输入事件 |
| `clients/core/src/session.rs` | 确认回调、绘制层、语音输出、`open` 启动器、麦克风音频（`send_audio` / `end_audio`）、`draw.event` 上报、能力声明加 `draw` / `voice.out`、绘制时避开密码框 |
| `src/freefall/providers/chatgpt.py` | Windows 上不再一律拒绝：改用 `wincli` 的规则，找 `codex.exe` / `codex.cmd` / `codex.bat`，子进程环境变量按平台取 |
| `src/freefall/accounts.py` | 文档说明 `claudecode:` 这条路；CLI 名带扩展名 |
| `src/freefall/providers/__init__.py` | 注册 `claudecode` / `claude-code` / `claude-plan` |
| `src/freefall/cli.py` | 这三个厂商不需要 API key |
| `app/Resources/AppIcon.icns` | 删除（macOS 专用）；图标改用 `app-tauri/icons/icon.png` |

上游文件里除上表以外的内容未改动。
