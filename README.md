<div align="center">
  <img src="assets/icon.png" width="84" height="84" alt="Token Lite Logo" />
  <h1>Token Lite</h1>
  <p>
    <strong>轻量级、本地优先的 AI 用量与额度桌面监控工具（Windows &amp; macOS）</strong><br />
    <sub>单文件轻量部署 · 0% 空载 CPU · Win11 任务栏嵌入 / macOS 顶部菜单栏 · 三边零缝隙贴边小条</sub>
  </p>

  <p>
    <img src="https://img.shields.io/badge/Rust-2021-1f2937?style=flat-square&logo=rust&logoColor=white" alt="Rust" />
    <img src="https://img.shields.io/badge/Windows_11-Native_Taskbar-2563eb?style=flat-square&logo=windows&logoColor=white" alt="Windows 11" />
    <img src="https://img.shields.io/badge/macOS-Apple_Silicon_%26_Intel-0f172a?style=flat-square&logo=apple&logoColor=white" alt="macOS" />
    <img src="https://img.shields.io/badge/Idle_CPU-0%25-16a34a?style=flat-square&logoColor=white" alt="0% Idle CPU" />
    <img src="https://img.shields.io/badge/Storage-Local_SQLite_WAL-475569?style=flat-square&logo=sqlite&logoColor=white" alt="SQLite WAL" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.0-red?style=flat-square" alt="License: MITNC-1.0" /></a>
  </p>

  <p>
    <a href="#核心特性">核心特性</a> ·
    <a href="#界面预览">界面预览</a> ·
    <a href="#支持的-ai-工具">支持工具</a> ·
    <a href="#速度与额度口径">口径说明</a> ·
    <a href="#架构与性能">架构与性能</a> ·
    <a href="#快速开始">快速开始</a>
  </p>
</div>

<br />

<div align="center">
  <img src="docs/images/hero-overview.png" alt="Token Lite 概览主界面" width="100%" />
</div>

<br />

**Token Lite** 专为重度多 AI 工具开发者打造。面对动辄上万份本地会话日志与臃肿的常驻监控软件，它采用 **Rust + 增量书签扫描 + SQLite 预聚合**，在不改动任何原始日志的前提下，把冷启动同步压到秒级，把桌面常驻空载 CPU 压到 **0%**，并将官方剩余额度直接放进 **Windows 11 原生任务栏**与**三边贴边小条**。

---

## 核心特性

| | |
| :--- | :--- |
| **⚡ 0% 稳态空载 CPU & 4.4 MB 单文件**<br />无亚克力毛玻璃、无常驻轮询动画、无 Electron 冗余开销。LTO + Strip 编译的单可执行文件仅 `4.4 MB`，常驻一整天零体感负担。 | **🖥️ 原生 Win11 任务栏嵌入**<br />通过 Win32 `Shell_TrayWnd` 分层子窗 + GDI+ 直接绘制，不额外拉起 WebView2 进程。支持「品牌圆环」与「双行紧凑」双版式与任务栏内直接水平拖动。 |
| **🧲 三边零缝隙贴边弧形小条**<br />透明硬件合成，支持左 / 右 / 顶三边 `0px` 紧贴屏幕边缘。拖动靠近任意边缘实时变向，吸顶自动切换为横向贴顶条，轻点即唤出主窗。 | **🧩 主 / 子会话归并 + 缓存命中率**<br />自动识别多智能体派生关系并折叠到主会话下，展开即可查看每个子会话的独立 Token、缓存命中率、花销与纯吐字速度。 |
| **🎯 真实纯吐字速度（扣掉等首字）**<br />仅采纳同时具备首字耗时与流式生成时长的配对样本，按总输出 Token 除以纯吐字总时长计算，不被长思考或高缓存拉偏。 | **🔒 严格只读 · 纯本地零上传**<br />对所有 AI 工具日志与数据库只做只读扫描；自有增量账本、游标和偏好全部存放在 `%LOCALAPPDATA%\token-lite`，凭据永不打印或外传。 |

---

## 为什么选择 Token Lite

| 维度 | Token Lite | 传统重型桌面监控工具 |
| :--- | :--- | :--- |
| **发布体积** | **`4.4 MB`** 单文件可执行 | `150 – 250 MB`（整套 Chromium / Node 运行时） |
| **空载 CPU 占用** | **`0%`**（事件驱动，无常驻动画） | 持续 `2% – 8%`（毛玻璃合成 + 高频定时重绘） |
| **万级历史日志增量同步** | **`~1.1 秒`**（跳过 99.9% 未变更文件） | 数十秒至数分钟（全量重扫解析） |
| **Win11 任务栏常驻** | **原生 GDI+ 分层子窗**（零额外浏览器进程） | 仅托盘图标，或额外起独立渲染窗口 |
| **多智能体会话视图** | **主 / 子会话自动归并** + 逐条缓存命中率 | 主会话与子代理混排刷屏 |
| **吐字速度统计** | **扣掉等首字（TTFT）**，缺计时诚实标注 | 端到端混算，高缓存长思考下失真严重 |

---

## 界面预览

### 1. 原生 Win11 任务栏 & 三边贴边弧形小条

两种桌面常驻形态可独立开关：任务栏小条支持在桌面底部直接按住拖动、右键速切版式；贴边弧形条支持左、右、顶部三边实时变向吸附；两者都能直接拖到另一块屏幕并记住位置，悬停即可查看 7 天与 5 小时双窗口余量。

<div align="center">
  <img src="docs/images/feature-widgets.png" alt="Win11 原生任务栏与三边贴边弧形小条" width="100%" />
</div>

### 2. 可视化任务栏定制

在「任务栏」页中实时预览效果，自由勾选 6 项指标、单独开关键盘与鼠标的电量小条、切换额度统计口径（`7 天周额度` / `5 小时窗口` / `最紧窗口`）、版式、停靠区域、5 套配色与自定义取色器，所有改动即时同步到任务栏且不会覆盖你拖动好的自定义位置。

<div align="center">
  <img src="docs/images/feature-taskbar.png" alt="任务栏可视化设置工作室" width="100%" />
</div>

### 3. 主 / 子会话归并、缓存命中率与纯吐字速度

支持按关键词、工具、时间范围筛选，支持按最近活跃 / 花费 / Token / 缓存命中率 / 纯吐字速度排序；点击任意带 `+N 子` 标记的主会话即可展开 8 项耗时与 Token 明细及所有合并子会话。

<div align="center">
  <img src="docs/images/feature-sessions.png" alt="会话列表与子会话明细展开" width="100%" />
</div>

### 4. 三家官方剩余额度与重置倒计时

后台每 60 秒静默刷新 Codex 的官方接口额度；Antigravity 优先复用状态栏快照，未开启会话时每 10 分钟通过本地 CLI 查一次，失败时拉长间隔。界面展示各周期窗口余量与精确重置倒计时。Claude 的额度接口有限流，每 3 分钟查一次；被限流时自动拉长间隔，并保留上次查到的额度。

> **让 Claude / Antigravity 额度实时更新（可选）**：Claude Code 与 `agy` CLI 都会把实时额度交给各自的状态栏脚本。在脚本里把它存下来，Token Lite 就直接读这份快照，不再频繁请求接口或拉起本地 CLI：
>
> ```js
> // Claude Code (~/.claude/statusline.js)
> if (data.rate_limits) fs.writeFileSync(path.join(os.homedir(), '.claude', 'token-lite-rate-limits.json'),
>   JSON.stringify({ at: Date.now(), rate_limits: data.rate_limits }));
>
> // Antigravity CLI (~/.gemini/antigravity-cli/statusline.js)
> if (data.quota) fs.writeFileSync(path.join(os.homedir(), '.gemini', 'antigravity-cli', 'token-lite-quota.json'),
>   JSON.stringify({ at: Date.now(), email: data.email || null, quota: data.quota }));
> ```

<div align="center">
  <img src="docs/images/feature-limits.png" alt="三家官方剩余额度详情" width="100%" />
</div>

---

## 支持的 AI 工具

| 工具 | 本地数据来源（严格只读） | 主 / 子会话归并 | 缓存命中率 | 纯吐字速度（扣首字） | 官方剩余额度 |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **Claude Code** | `~/.claude/projects/**/*.jsonl` | ✅ | ✅ | ✅ 首块计时配对（2.1.300+） | ✅ OAuth 官方接口 |
| **Codex** | `~/.codex/sessions/**/*.jsonl` | ✅ | ✅ | ✅ 思考 / 正文段计时配对 | ✅ 官方接口 + 只读 CLI 兜底 |
| **Antigravity** | `~/.gemini/antigravity*/conversations/*.db` | ✅ | ✅ | ✅ 精确流式配对 | ✅ 状态栏快照 + `agy usage --json` |
| **DSH** *(DeepSeek Harness)* | `~/.dsh/sessions/**/*.zst` | ✅ | ✅ | ✅ 精确流式配对 | — |
| **ZCode** | `~/.zcode/` 本地会话库 | ✅ | ✅ | ✅ 精确流式配对 | — |

---

## 速度与额度口径

1. **纯吐字速度**：仅纳入同时记录了首字耗时（TTFT）与流式生成耗时的调用，严格按 `Σ 流式输出 Token ÷ Σ 纯流式耗时` 计算，不与缺首字耗时的样本混算。Claude Code 用日志里首个思考 / 工具块自带的流式时长反推首字时刻；直接以正文开头的回复没有这个时长，只计入「含首字」速度。Codex 取首个思考 / 正文段的开始时刻到该次用量记录写下的时刻，工具执行时间不算在内；一开头就调工具的回复没有可靠的开始时刻，同样只计入「含首字」速度。
2. **缓存命中率**：统一按 `缓存读取 ÷ (新输入 + 缓存读取 + 缓存写入)` 计算，概览页、主会话与展开子会话口径完全一致。
3. **额度显示口径**：Antigravity、Claude 等平台同时存在 **7 天周额度**与 **5 小时窗口**。任务栏小条与边缘条默认固定展示 **7 天周额度**（避免短期 5 小时窗口波动与重置导致读数来回跳变），也可在「任务栏」页随时切换为「5 小时窗口」或「最紧窗口」。

---

## 架构与性能

```mermaid
flowchart LR
    A["本地 5 家 AI 日志<br/>(严格只读)"] -->|"增量游标<br/>mtime / size / offset"| B["Rust 解析器<br/>Claude · Codex · AG · DSH · ZCode"]
    B --> C["SQLite WAL 账本<br/>calls + dirty_days + rollup"]
    D["官方额度后台轮询<br/>60s 静默更新"] --> C
    C --> E["本地 HTTP 服务<br/>127.0.0.1:47821"]
    E --> F["主界面 WebView2<br/>概览 · 会话 · 项目 · 额度 · 任务栏 · 外设"]
    E --> G["三边贴边弧形小条<br/>0px 吸附 · 实时变向"]
    C -->|"零额外浏览器进程"| H["Win11 原生任务栏<br/>Shell_TrayWnd + GDI+ 分层子窗"]
```

- **单进程增量架构**：首次建立账本后，后续同步仅读取字节偏移新增部分，并只重算 `dirty_days` 涉及的日期聚合行。
- **单实例保护**：重复双击不会多开进程，会自动唤出已在运行的实例主窗口。
- **纯净 WebView2**：引擎层禁用默认浏览器打印 / 共享右键菜单、快捷键与 DevTools，防止小窗被系统弹窗卡死。

---

## 快速开始

### 直接下载（推荐）

前往 [GitHub Releases](https://github.com/linjunsu/token-lite/releases/latest) 下载对应系统的发布包：

- **Windows 10 / 11**：下载 `token-lite.exe`（单文件约 `4.4 MB`），放进任意可写文件夹双击即可运行。
- **macOS（Apple Silicon M 系列 / Intel）**：下载 `Token-Lite-macos-arm64.dmg`（M 芯片）或 `Token-Lite-macos-x64.dmg`（Intel），打开后把 `Token Lite.app` 拖入「应用程序」文件夹。
  - 开源版本暂未购买苹果付费公证，首次打开若系统提示「已损坏」或「无法验证开发者」，在终端执行一次放行命令即可正常打开：
    ```bash
    xattr -cr "/Applications/Token Lite.app"
    ```
- **内置自动更新**：Windows 与 macOS 均会在启动后与每 6 小时静默检测 GitHub Releases 新版本（自动适配 Windows 注册表代理与 macOS 系统代理，空载 CPU 仍为 `0%`）。检测到新版后界面顶部弹出温和提示条，点击「立即更新」自动完成 **SHA-256 校验 → 原子替换 → 重启升级**，历史账本与偏好完整保留；也可随时点击左下角版本号或托盘 / 菜单栏手动检查。

### 从源码构建

#### 环境要求

- **Windows**：Windows 10 / 11 + Rust 工具链（`rustup` + MSVC）+ 系统自带 WebView2 Runtime
- **macOS**：macOS 12+ + Xcode Command Line Tools + Rust 工具链（`rustup`）

#### 构建与运行

```powershell
# Windows：克隆仓库并构建单文件发布版
git clone https://github.com/linjunsu/token-lite.git
cd token-lite
cargo build --release
.\target\release\token-lite.exe
```

```bash
# macOS：构建并打包为 Token Lite.app 与 .dmg 安装包
git clone https://github.com/linjunsu/token-lite.git
cd token-lite
cargo build --release --target aarch64-apple-darwin
bash scripts/package_macos.sh aarch64-apple-darwin arm64 0.2.0
```

默认仅监听本机 `127.0.0.1:47821`，账本目录在 Windows 为 `%LOCALAPPDATA%\token-lite`，在 macOS 为 `~/Library/Application Support/token-lite`。

#### 常用命令与参数

| 命令 / 参数 | 说明 |
| :--- | :--- |
| `cargo test` | 运行全部 Rust 单元测试 |
| `cargo clippy --all-targets -- -D warnings` | 零警告静态检查 |
| `--scan-only` | 仅执行一次增量扫描并输出 JSON 摘要后退出 |
| `--fetch-limits` | 仅拉取三家官方额度并输出 JSON（不含任何凭据） |
| `--no-gui` | 无窗口纯本地 HTTP 服务模式 |
| `--no-scan` | 启动时跳过首次日志扫描 |
| `--port <PORT>` | 指定本地监听端口（默认 `47821`） |
| `--data-dir <DIR>` | 指定独立数据目录（默认 `%LOCALAPPDATA%\token-lite`） |

---

## 隐私与只读承诺

- **零遥测、零云端上传**：除查询官方额度接口外不发起任何外网请求，所有统计完全在本地完成。
- **原始日志零写入**：绝不修改、移动或清理 Claude、Codex、Antigravity、DSH、ZCode 的任何原始文件。
- **凭据隔离**：读取本地 OAuth 令牌仅用于请求额度接口，内存外绝不记录日志、输出终端或写入错误消息。

## License

本项目采用 [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE) 许可协议。
