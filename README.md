# sky-agent

Windows 上的语音 + 屏幕智能体：Tauri 2 壳 + freefall 的客户端核心 + freefall 的 Python brain。

底座是 [walidboulanouar/freefall](https://github.com/walidboulanouar/freefall)（MIT，macOS 菜单栏 App + Python brain，
自带 Rust 的 Windows/Linux 客户端骨架），另外从 [Anil-matcha/open-skydive](https://github.com/Anil-matcha/open-skydive)
移植了 `claudecode:` provider。来源与逐文件改动见 [`NOTICE.md`](NOTICE.md)。

> **状态：安装包由 GitHub Actions 编译；build-8 已在本机真机静默安装、内置 Python runtime 导入验证通过。**
> 界面点击自动化受本机 GUI 自动化基础设施限制没跑完；构建报错就按 `ci-logs` 分支里的日志改，改完推 main 自动重跑。

> **仓库内容**：本仓库是 freefall 的增量——新增文件按原路径存放，对上游已有文件的改动在
> [`patches/`](patches/)。GitHub 上看不到 `src/freefall/brain/`、`clients/windows/src/win/`、
> `tests/` 这些上游目录是正常的：**CI 会自己 checkout 上游并组装**，不需要把完整工程推上来。
> 完整工程在本地 `E:\project\doubao\sky`；想把它整个推上去见文末（可选，只为二进制和测试文件）。

## 安装（普通用户，不用敲命令）

1. 打开仓库的 [Releases](../../releases) 页面，下载最新 `build-*` 里的 `sky-agent_0.1.0_x64-setup.exe`。
2. 双击安装（按当前用户装，不需要管理员权限）。安装包**自带 brain 运行时**（内嵌 Python + freefall + 依赖），
   不需要另装 Python、Rust 或任何命令。
3. 安装包未签名，Windows SmartScreen 可能拦一下：点“更多信息 → 仍要运行”。
4. 打开 Sky Agent，跟着首次引导选模型（Demo 免 key / 豆包订阅 / ChatGPT 订阅 / Claude 订阅 / API key / 本机 Ollama），
   点“完成，开始使用”，再点“开始”。设置默认折叠，平时不用碰。

运行时文件：`%APPDATA%\sky-agent\settings.json`、`brain.log`、`mcp.log`；API key 存 Windows 凭据管理器（服务名 `sky-agent`）。

后台清理：brain 与 MCP 子进程都挂进 Windows Job Object（`KILL_ON_JOB_CLOSE`，`app-tauri/src/job.rs`）。
app 正常退出、崩溃或被强杀，句柄一关整棵子进程树由系统直接结束；`FREEFALL_EXIT_WITH_APP` 的 stdin
看门狗保留作第二道保险。卸载会连 `%APPDATA%\sky-agent`（设置/日志）一起删掉（NSIS `customUnInstall` 钩子），不留残留。

## 自动出包（GitHub Actions，自组装上游源码）

`.github/workflows/build-windows.yml`：push 到 main（或手动 Run workflow）时——

1. checkout 本仓库（增量）+ checkout 上游 freefall，**固定在 `6066e577444ff92e4ec599dcc36925b476e09cd6`**
   （2026-12-16 10:59 UTC，与本地工程逐字节一致）。上游之后的提交改了 `clients/protocol/src/brain.rs`
   （`owner_nonce`/`owner_proof`）和 `src/freefall/brain/loop.py`，与本仓库补丁不兼容，所以不跟 HEAD。
2. 上游树为底、本仓库文件覆盖，再 `git apply -p1 patches/*.patch`，组装出完整源码到 `build/`。
3. `packaging/stage-brain.ps1` 把 python.org 内嵌 Python 3.13.17（SHA-256 锁定）和
   `scripts/brain-lock-windows.txt` 哈希锁定的依赖、`src/freefall` 装进 `app-tauri/brain-runtime/`；
4. `packaging/make-icons.py` 出 256×256 的 `icons/icon.ico`（仓库没有横幅 `icon.png` 时画蓝底白 S 占位）；
5. `tauri build --bundles nsis` 生成 NSIS 安装包（`bundle.resources` 把 `brain-runtime/` 装到安装目录 `brain/`）；
6. 安装包上传为 Actions artifact，并自动挂到 Releases（标签 `build-<运行号>`，prerelease）。

cargo 缓存失败也保存（`cache-on-failure`），改错重跑不用冷编译。

**读 CI 日志**：每次运行结束（成功或失败）都把各步日志（`assemble.log`、`stage-brain.log`、`icons.log`、
`tauri-build.log`、`installer.txt`）和 `status.json`（run 号 / sha / 结论 / 上游 commit）推到孤儿分支
**`ci-logs`**。直接看那个分支的文件即可，不需要 Actions 日志权限。

壳启动 brain 时（`app-tauri/src/brain.rs`）依次找 `资源目录\brain\python\python.exe`、exe 同级
`brain\python\python.exe`、源码树的 `app-tauri\brain-runtime\python\python.exe`，找到就用 `-I -B -m freefall.cli serve`
启动，用户完全无感；都找不到才回落到手填的 Python 路径或 PATH 里的 `python`。

**豆包订阅怎么接**：走火山方舟 Coding Plan 的 API key（`ark:` provider，`src/freefall/providers/ark.py`），
Base URL 固定 `https://ark.cn-beijing.volces.com/api/coding/v3`（订阅额度口；`/api/v3` 会另计费，不用）。
豆包 **CLI** 不接：它的非交互模式只收文本、自己带工具会动文件，喂不进截图，等于在智能体里再套一个
会动手的智能体，既看不见屏幕也不安全。MCP 方向相反：是豆包等客户端来控制本程序，设置里开开关即可。

## 首版包含

| 能力 | 实现 |
|---|---|
| 语音输入 | 壳里用 `cpal` 采麦克风（PCM16 24 kHz 单声道），按住说话松开后发 `input.audio.end`，由 brain 转写 |
| drive 模式 + 确认弹窗 | 设置里勾选 drive 同意才允许真实鼠标键盘；brain 的 `confirm.request` 弹独立窗口，带倒计时和批准/拒绝 |
| Guide 模式屏幕绘制 | 客户端声明 `draw` 能力；绘制行走 `clients/core/src/draw.rs` 解析，交给全屏透明覆盖层画，永不投递输入；密码框上不画 |
| MCP Server | 设置里一键开关：壳拉起 `cli mcp --http 127.0.0.1:8766`，自动生成 Bearer token 并在界面展示 URL/token 供复制；MCP 客户端（豆包、Claude Desktop 等）加 Streamable HTTP 服务器即可 observe / run_task / act / decide / stop |
| 模型接入 | 豆包订阅（`ark:模型`，方舟 Coding Plan 的 OpenAI 兼容口 `api/coding/v3`）、ChatGPT 订阅（`chatgpt`，跑本机 Codex CLI）、Claude 订阅（`claudecode`，跑本机 Claude Code CLI）、本地（`ollama:模型名`）、API key（`openrouter:` / `openai:` / `anthropic:` / `gemini:` / `deepseek:` / `vercel:`） |
| 托盘 + 界面 | 首次引导选模型；主界面状态条 + 四段模式选择 + 输入框 + “它在做什么”动作流；设置抽屉含模型/MCP/会话绘制/运行时/密钥；确认弹窗独立置顶带倒计时 |

## 目录

```
src/freefall/        Python brain（planner + decision model + safety gate + MCP server）
clients/protocol/    协议 crate（会话、命令、事件、能力）
clients/core/        客户端核心（会话、安全闸、隐私过滤、绘制接缝）
clients/windows/     Windows 后端（WGC 截屏、UIA、SendInput、低层钩子）
clients/linux/       上游的 Linux 后端，未改动
app-tauri/           本仓库新增的 Tauri 壳
app/                 上游 macOS Swift 客户端，仅作协议与界面参考（不在本仓库，CI 组装时来自上游）
protocol/            协议 JSON（freefall-protocol.v1.json，含 x-draw）
packaging/           stage-brain.ps1（组装内置 brain 运行时）、make-icons.py（生成 .ico）、installer-hooks.nsh（卸载清用户数据）
patches/             对上游已有文件的 unified diff（CI 用 git apply 打上）
.github/workflows/   build-windows.yml（自组装 + 编译 NSIS 安装包 + 发 Release + 推 ci-logs）
tests/ scripts/      上游测试与脚本（不在本仓库，CI 组装时来自上游）
```

## 从源码运行（开发者，需要本地完整工程）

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

1. **本机不做手工编译。** 安装包由 CI 编译；build-8 已真机安装并验证内置 runtime，
   但界面全流程点击测试没跑完（本机 GUI 自动化不可用）。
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

## 把完整工程推上去（可选，需要 git）

CI 不需要这一步。只有想把二进制（`app-tauri/icons/icon.png`、`tests/` 里的 `.wav`、
`clients/brain/*/tests/fixtures/*.json`）和上游测试也放进仓库时才做：

```powershell
cd E:\project\doubao\sky
git init -b main
git add -A
git commit -m "sky-agent: freefall 的 Windows 版（Tauri 壳 + 绘制/确认/麦克风 + claudecode）"
git remote add origin https://github.com/2182977liu-bit/sky-agent.git
git push -u origin main --force
```

`--force` 会用本地完整工程覆盖远端的增量内容（远端没有本地没有的文件，所以不会丢东西）。
推全量后 CI 仍然能跑：assemble 对每个补丁先 `git apply --check`，失败再 `--reverse --check`，
已应用的自动跳过，不会重复打补丁。

## 路线图

- 多显示器覆盖层；`ink.draw` 完整绘制
- 语音输出播放（接 `set_voice_sink`）
- 把本地语音识别（`local-stt`，约 121 MB）打成可选组件
- Live 模式（`live` 能力）与 Guide 的逐步动画

## 许可

MIT。上游版权声明见 [`LICENSE`](LICENSE) 与 [`licenses/open-skydive-LICENSE.txt`](licenses/open-skydive-LICENSE.txt)。
