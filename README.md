# sky-agent

Windows 上的语音 + 屏幕智能体：Tauri 2 壳 + freefall 的客户端核心 + freefall 的 Python brain。

底座是 [walidboulanouar/freefall](https://github.com/walidboulanouar/freefall)（MIT，macOS 菜单栏 App + Python brain，
自带 Rust 的 Windows/Linux 客户端骨架），另外从 [Anil-matcha/open-skydive](https://github.com/Anil-matcha/open-skydive)
移植了 `claudecode:` provider。来源与逐文件改动见 [`NOTICE.md`](NOTICE.md)。

> **状态：代码已写完，但没有编译、没有运行、没有在真机 Windows 上验证过。**
> 本仓库由 AI 一次性改写完成，按约定没有执行任何构建或测试；下面的命令需要你自己跑。

> **仓库内容**：本仓库是 freefall 的增量——新增文件按原路径存放，对上游已有文件的改动在
> [`patches/`](patches/)。GitHub 上如果看不到 `src/freefall/brain/`、`clients/windows/src/win/`、
> `tests/` 这些上游目录，说明远端只推了增量（推送时这台机器没有 git，连接器只能逐个文件传文本）；
> 完整工程在本地 `E:\project\doubao\sky`，按文末「把完整工程推上去」补齐。
>
> **GitHub Actions 出安装包需要完整工程**：`.github/workflows/build-windows.yml` 在 main 分支上
> 被 push 时自动编译，前提是仓库里有上面那些上游目录。只推了增量时它会在 checkout 之后失败，先按文末补齐。

## 安装（普通用户，不用敲命令）

1. 打开仓库的 [Releases](../../releases) 页面，下载最新 `build-*` 里的 `sky-agent_0.1.0_x64-setup.exe`。
2. 双击安装（按当前用户装，不需要管理员权限）。安装包**自带 brain 运行时**（内嵌 Python + freefall + 依赖），
   不需要另装 Python、Rust 或任何命令。
3. 安装包未签名，Windows SmartScreen 可能拦一下：点“更多信息 → 仍要运行”。
4. 打开 Sky Agent，跟着首次引导选模型（Demo 免 key / ChatGPT 订阅 / Claude 订阅 / API key / 本机 Ollama），
   点“完成，开始使用”，再点“开始”。高级设置默认折叠在下面，平时不用碰。

运行时文件：`%APPDATA%\sky-agent\settings.json`、`%APPDATA%\sky-agent\brain.log`；API key 存 Windows 凭据管理器（服务名 `sky-agent`）。

## 自动出包（GitHub Actions）

`.github/workflows/build-windows.yml`：push 到 main（或手动 Run workflow）时——

1. `packaging/stage-brain.ps1` 把 python.org 内嵌 Python 3.13.17（SHA-256 锁定）和
   `scripts/brain-lock-windows.txt` 哈希锁定的依赖、`src/freefall` 装进 `app-tauri/brain-runtime/`；
2. `packaging/make-icons.py` 把 `icon.png`（横幅图）做成 256×256 的 `icons/icon.ico`；
3. `tauri build --bundles nsis` 生成 NSIS 安装包（`bundle.resources` 把 `brain-runtime/` 装到安装目录 `brain/`）；
4. 安装包上传为 Actions artifact，并自动挂到 Releases（标签 `build-<运行号>`，prerelease）。

壳启动 brain 时（`app-tauri/src/brain.rs`）依次找 `资源目录\brain\python\python.exe`、exe 同级
`brain\python\python.exe`、源码树的 `app-tauri\brain-runtime\python\python.exe`，找到就用 `-I -B -m freefall.cli serve`
启动，用户完全无感；都找不到才回落到手填的 Python 路径或 PATH 里的 `python`。

## 首版包含

| 能力 | 实现 |
|---|---|
| 语音输入 | 壳里用 `cpal` 采麦克风（PCM16 24 kHz 单声道），按住说话松开后发 `input.audio.end`，由 brain 转写 |
| drive 模式 + 确认弹窗 | 设置里勾选 drive 同意才允许真实鼠标键盘；brain 的 `confirm.request` 弹独立窗口，带倒计时和批准/拒绝 |
| Guide 模式屏幕绘制 | 客户端声明 `draw` 能力；绘制行走 `clients/core/src/draw.rs` 解析，交给全屏透明覆盖层画，永不投递输入；密码框上不画 |
| MCP Server | brain 自带：`python -m freefall mcp`（stdio）或 `--http 127.0.0.1:8766`（需 `FREEFALL_MCP_TOKEN`，32 位以上） |
| 模型接入 | ChatGPT 订阅（`chatgpt`，跑本机 Codex CLI）、Claude 订阅（`claudecode`，跑本机 Claude Code CLI）、本地（`ollama:模型名`）、API key（`openrouter:` / `openai:` / `anthropic:` / `gemini:` / `deepseek:` / `vercel:`） |
| 托盘 + 界面 | 首次打开的模型引导（Demo / ChatGPT 订阅 / Claude 订阅 / API key / Ollama），之后只有输入框、模式、开始/停止；provider/decider/stt/Python/端口/密钥/日志收进折叠的“高级设置” |

## 目录

```
src/freefall/        Python brain（planner + decision model + safety gate + MCP server）
clients/protocol/    协议 crate（会话、命令、事件、能力）
clients/core/        客户端核心（会话、安全闸、隐私过滤、绘制接缝）
clients/windows/     Windows 后端（WGC 截屏、UIA、SendInput、低层钩子）
clients/linux/       上游的 Linux 后端，未改动
app-tauri/           本仓库新增的 Tauri 壳
app/                 上游 macOS Swift 客户端，仅作协议与界面参考
protocol/            协议 JSON（freefall-protocol.v1.json，含 x-draw）
packaging/           stage-brain.ps1（组装内置 brain 运行时）、make-icons.py（生成 .ico）
.github/workflows/   build-windows.yml（自动编译 NSIS 安装包并发 Release）
tests/ scripts/      上游测试与脚本
```

## 从源码运行（开发者）

需要：Python 3.13.x（与内嵌 Python 同小版本，脚本会检查）、Rust ≥ 1.88（core 用了 let-chain）、WebView2（Win11 自带）。

```powershell
# 1. brain 运行时（组装到 app-tauri\brain-runtime\，大约 100+ MB，装到内嵌 Python 的 site-packages）
pwsh -NoProfile -File packaging\stage-brain.ps1 -HostPython python

# 2. 图标（可选：不跑的话 build.rs 会写一个蓝色方块占位）
python -m pip install pillow==13.0.0
python packaging\make-icons.py

# 3. 跑壳（会自动用 brain-runtime 里的 Python 启动 brain）
cd app-tauri
cargo run
```

想手动装 venv 开发 brain 本体也可以（这一步只影响命令行开发，不影响安装包）：

```powershell
python -m venv .venv
.\.venv\Scripts\python -m pip install -e .
.\.venv\Scripts\python -m freefall doctor
```

本地语音模型（可选，约 121 MB）没打进安装包，需要的话：

```powershell
.\.venv\Scripts\python -m pip install -e ".[local-stt]"
.\.venv\Scripts\python -m freefall speech-model install
```

## 已知限制（如实）

1. **什么都没编译过。** 上面每条命令都可能直接报错，尤其是 `app-tauri`（Tauri 2 的 API 细节）和
   `clients/core` 的新补丁。安装包链路（`packaging/stage-brain.ps1`、`bundle.resources` 映射、
   NSIS、`build.rs` 占位图标）同样没实际跑过，第一次 Actions 构建可能要按日志修。
   依赖锁沿用上游 `scripts/brain-lock-windows.txt`（和本仓库 `pyproject.toml` 的依赖完全一致）。
2. **drive 模式未在真机验证。** 上游 `clients/core/src/runner.rs` 自己写着：drive 的修复
   "All are built and tested with fakes; none has run on Windows yet"。本仓库加的同意勾选和确认弹窗同样没跑过。
3. **绘制覆盖层只盖主显示器**，多显示器没处理；`ink.draw`（Live 模式的即时墨迹）只做了最简处理（矩形和折线）。
4. **语音输出没接播放器**：core 里有 `voice.out` 的接缝（`set_voice_sink`），壳里没有播 PCM 的代码，
   所以也不声明 `voice.out` 能力。
5. **`claudecode:` 与上游立场相反。** 上游 `accounts.py` 写明 Anthropic 的条款不允许别的应用拿 Claude 订阅转发请求，
   所以它只把已登录的 Claude Code 导向 API key。本仓库按需求移植了这条路，它只在显式选 `claudecode:` 时启用，
   是否合乎条款由使用者自己判断。
6. **Windows 上的 CLI 信任检查比 POSIX 弱**（`src/freefall/providers/wincli.py`）：只认系统目录和当前用户目录，
   不认临时目录、下载、桌面和 UNC 路径；标准库证明不了"只有当前用户能写"，管理员和 SYSTEM 仍能改这些目录。
7. **`open` 走 `cmd /C start`**，挡住了 `& | < > ^ " %`，但没有应用白名单。
8. `Makefile` 的目标大多针对 macOS/Linux，Windows 上请直接用上面的命令；`app/`（Swift）和 `clients/linux/` 原样保留，未适配。

## 把完整工程推上去（需要 git）

远端目前只有增量（新增文件 + `patches/`）。装好 git 后，在本地完整工程上执行：

```powershell
cd E:\project\doubao\sky
git init -b main
git add -A
git commit -m "sky-agent: freefall 的 Windows 版（Tauri 壳 + 绘制/确认/麦克风 + claudecode）"
git remote add origin https://github.com/2182977liu-bit/sky-agent.git
git push -u origin main --force
```

`--force` 会用本地完整工程覆盖远端的增量内容（远端没有本地没有的文件，所以不会丢东西）。
二进制文件（`app-tauri/icons/icon.png`、`tests/` 里的 `.wav`、`clients/brain/*/tests/fixtures/*.json`）
也只能靠这条命令上去：连接器传的是文本，推不了二进制。

## 路线图

- 多显示器覆盖层；`ink.draw` 完整绘制
- 语音输出播放（接 `set_voice_sink`）
- 把本地语音识别（`local-stt`，约 121 MB）打成可选组件
- Live 模式（`live` 能力）与 Guide 的逐步动画

## 许可

MIT。上游版权声明见 [`LICENSE`](LICENSE) 与 [`licenses/open-skydive-LICENSE.txt`](licenses/open-skydive-LICENSE.txt)。
