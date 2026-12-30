<div align="center">
<img src="assets/icons/app/128x128@2x.png" alt="oDoT" width="96" height="96" />

# oDoT

**only Doing one Thing**

<p>
  <img src="https://img.shields.io/badge/Version-v1.0.1-1875ea?style=flat-square" alt="Version v1.0.1" />
  <img src="https://img.shields.io/badge/API-v1-0c55bd?style=flat-square" alt="API v1" />
  <img src="https://img.shields.io/badge/Rust-1.85%2B%20(2024)-dea584?style=flat-square&logo=rust&logoColor=white" alt="Rust 1.85+" />
  <img src="https://img.shields.io/badge/Platforms-Windows%20%7C%20Linux%20%7C%20Web%20%26%20iOS%20PWA-247a4d?style=flat-square" alt="Supported Platforms" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-334155?style=flat-square" alt="MIT License" /></a>
</p>

**oDoT** 是一款轻量、全栈 Rust 的跨端日程与待办工具：支持桌面端**免部署单机本机运行**，也支持**自托管多端实时同步**，提供 Windows / Linux 顶部润毛玻璃灵动胶囊、Web / iOS PWA 与多通道实时提醒。

<p>
  <a href="#philosophy">设计哲学</a> ·
  <a href="#preview">界面预览</a> ·
  <a href="#features">核心特色</a> ·
  <a href="#architecture">系统架构</a> ·
  <a href="#quick-start">快速开始</a> ·
  <a href="#shortcuts">快捷键</a> ·
  <a href="#deployment">部署运维</a> ·
  <a href="#docs">文档索引</a> ·
  <a href="#license">License</a>
</p>

</div>

---

<a id="philosophy"></a>
## 🧠 设计哲学：only Doing one Thing

多数待办工具习惯把**今天、明天、下周**的所有任务一股脑摊在眼前，结果真正该投入当下时，视线却被几小时后才开始的日程不断打断。**oDoT（only Doing one Thing）** 围绕一条克制的注意力原则设计：**有明确时间点的事情，在到达时间前不应该占用你的注意力；桌面浮窗与日常视线只留给此刻真正该做的事。**

- **未到点，不打扰（Timed 静默待命）**：带时间条件的待办与日程，在未到达提醒或开始时刻前、以及点击「稍后提醒」期间，都**不会出现在顶部灵动浮窗**；日程结束后自动退场。记住未来交给系统，不必占用工作记忆。
- **此刻只聚焦一件事（Timed 优先，Untimed 兜底）**：当定时事项进入激活窗口时，自动浮现并置顶聚焦；其余时间则按顺序呈现无时间「待办」队列的首条事项（不显示多余时间），让你一眼明确眼下顺手该推进的任务；当两者皆空时，顶部浮窗自动收窄为极简时钟胶囊，不显示多余空态提示。
- **温和推进，不制造焦虑（逾期渐进分级）**：定时待办到点后不再拼接刺眼的 `逾期：` 前缀——逾期 1 小时内以柔和绿色提示，满 1 小时再升级为红色警示，既不错过节点，也避免无意义的紧迫感。
- **录入无负担，界面零冗余**：快速录入与新建待办默认直出无时间待办，不强迫填写日期；仅指定日期而不填时间时，自动归位至 `09:00` / `15:00` / `20:00` 中未到达的最早时段并参与提醒；日程则强制明确起止时间。顶部浮窗严格零多余按钮，完整规划收口在托盘主窗与网页端。

---

<a id="preview"></a>
## 🖼️ 界面预览

### 🪟 Windows 顶部灵动胶囊（常驻微胶囊 ⇄ 展开态）

<div align="center">
  <img src="docs/assets/screenshots/win-island.png" alt="Windows 顶部灵动胶囊收起态与展开态" width="100%" />
  <p><sub>屏幕顶部常驻极透润毛玻璃微胶囊，不遮挡工作区与标签页（无激活事项时自动收窄为极简时钟）；按下 <code>Alt + /</code> 弹性展开为圆角卡片，光标自动聚焦输入框，仅呈现此刻激活的定时项与无时间待办队列，<code>Esc</code> 或点击外部自动收折。</sub></p>
</div>

### 📱 手机端 UI（Web / iOS PWA） & 🖥️ Windows 桌面主界面

<table>
  <tr>
    <th width="50%">📱 手机端 UI（iOS Safari / PWA）</th>
    <th width="50%">🖥️ Windows 托盘静默主界面</th>
  </tr>
  <tr>
    <td align="center">
      <img src="docs/assets/screenshots/mobile-ui.png" alt="oDoT 手机端 Web / iOS PWA 界面" width="320" />
    </td>
    <td align="center">
      <img src="docs/assets/screenshots/win-main.png" alt="oDoT Windows 桌面主界面" width="320" />
    </td>
  </tr>
  <tr>
    <td>
      <sub>浅色卡片 + 蓝色控件极简风格，支持添加到 iOS / Android 主屏幕独立运行、安全区适配、左滑两段删除与 3 秒待完成防误触。</sub>
    </td>
    <td>
      <sub>平时静默驻留系统托盘，按 <code>Alt + Shift + /</code> 按需唤出紧凑窄竖版微透明窗口（隐藏最小化/最大化按钮，关闭即回收到托盘），与移动端共享统一单栏卡片体验。</sub>
    </td>
  </tr>
</table>

---

<a id="features"></a>
## ✨ 核心特色

- **🖥️ 跨平台桌面端（Windows / Linux）顶部灵动岛 + 托盘静默主体**
  - 顶部微胶囊常驻屏幕居中（支持位置锁定、全屏自动避让、透明度与白蒙版调节）：未到点的定时事项与稍后提醒不占视线，有激活定时项时优先显示，否则展示无时间待办队列首条，全部清空时自动收窄为极简时钟。
  - 按 `Alt + /` 零掉帧弹性展开，**严格零多余按钮**：仅保留快速输入框与「当前（激活定时项）/ 待办（无时间队列）」，全键盘完成新增、勾选、行内编辑、删除、`Alt + ↑/↓/Home/End`（或拖拽）调整无时间待办顺序，以及 `Ctrl+Z` / `Ctrl+Y` 撤销重做。
  - 完整主界面平时静默在系统托盘，不占任务栏，按 `Alt + Shift + /` 或单击托盘图标按需唤出，首页统一呈现「待办 / 今天 / 明天」三区块。
  - 覆盖 **Windows 10/11** 与 **Linux 多发行版**（支持 X11 / Wayland `wlr-layer-shell`、D-Bus 原生通知、XDG 开机自启，以及内置 `manifest.json` 更新检查）。

- **💾 免部署单机独立运行，随时一键迁移上云**
  - 桌面端首次启动即可直接选择「**仅在本机使用**」，无需部署任何后端服务器：本地内置 SQLite 存储与本机提醒调度器，零配置开箱即用。
  - 日后搭建自托管服务器时，可在设置页直接一键将本地事项与提醒迁移至远端并平滑切换为多端同步模式。

- **📱 响应式 Web 与 iOS / Android PWA**
  - 统一浅色卡片与蓝色主视觉，支持**跟随系统 / 浅色 / 深色**三档主题（首屏同步初始化无闪白）。
  - 支持添加到主屏幕独立窗口运行，适配 iOS 安全区与原生状态栏颜色；新建/编辑表单单页平铺，免除多级嵌套。

- **⚡ 自然语言快速录入与精准日期语义**
  - 内置轻量纯函数 `quickadd` 解析器：不含时间词时默认直出无时间待办；输入 `明天 9点 交周报` 自动识别日期与时间；仅指定日期的待办自动归入 `09:00` / `15:00` / `20:00` 未到达最早时段并参与提醒。
  - 完整区分 **待办（Todo）** 与 **日程（Event）**，基于 `jiff` 正确处理 IANA 时区、跨日自动刷新与夏令时，并支持逾期 1 小时内绿 → 满 1 小时红的渐进提示。

- **🔔 服务端单一调度，多通道实时送达**
  - 联机模式下提醒计时集中在服务端完成，避免多端重复响铃或关机漏提醒；支持服务宕机恢复后宽限补发与静默时段延迟投递。
  - 原生支持多端并行扇出：**iOS Bark**（官方或自建）、**Web Push（iOS 16.4+ PWA 与现代浏览器原生通知）**、**Windows 原生交互式 Toast** 与 **Linux D-Bus 桌面通知**（支持通知内直接点选“完成”或“稍后提醒”）。

- **🔄 SSE 实时同步与开放统一 API**
  - 多端通过 **REST + SSE（Server-Sent Events）** 增量同步，修改秒级触达所有在线设备，断网自动重连补齐。
  - 所有客户端均只调用统一的 `/api/v1` 接口（附带自动导出的 [`api/openapi.json`](api/openapi.json)），方便接入 iOS 快捷指令、脚本与第三方自动化工作流。

- **🦀 全栈 Rust 严格解耦，轻量化自托管**
  - **零 Node.js 运行时依赖**：后端 `Axum + Tokio + SQLite (WAL)`，前端 `Leptos (WASM)`，桌面端 `Tauri 2`。
  - **纯密码鉴权**：Argon2id 密码哈希 + 不透明 Bearer 会话令牌，单文件 SQLite（WAL）低内存常驻、易于备份，1 核 512MB VPS 即可长期稳定运行。

---

<a id="architecture"></a>
## 🏗️ 系统架构

oDoT 遵循“**一个服务、三个独立应用、一套协议**”的解耦原则：`apps/server`、`apps/web`、`apps/desktop` 各自拥有独立的 Cargo Workspace 与 `Cargo.lock`，彼此**零代码依赖**，仅通过 `/api/v1` 协议协作，公共能力下沉至 `crates/`。

```text
oDoT/
├── api/                    # 协议契约（openapi.json、CHANGELOG.md）
├── assets/                 # 统一应用图标（SVG / PNG / ICO）与跨端 CSS 设计令牌
├── crates/                 # 公共库工作区（被应用依赖，绝不反向依赖应用）
│   ├── protocol/           # DTO、枚举、错误码、校验、深链路由与视图排序
│   ├── quickadd/           # 自然语言快速输入解析（纯函数）
│   ├── client/             # 类型化 HTTP / SSE 客户端（Native + WASM）
│   ├── client-core/        # 客户端共享纯规则（动作、撤销栈、日历与通知决策）
│   └── ui/                 # Leptos 跨端共享组件、表单状态机与快捷键映射
├── apps/                   # 三个完全独立的应用工作区
│   ├── server/             # API 服务 + 提醒调度器 + 多通道投递（odot-server）
│   ├── web/                # Leptos WASM 前端 + 轻量静态托管服务（odot-web-host）
│   └── desktop/            # Tauri 2 跨平台桌面端（Windows / Linux，灵动岛 + 托盘主窗口，odot-desktop）
├── docs/                   # 完整架构、协议、UI、安全与部署设计文档
└── scripts/                # 解耦校验、图标生成与服务端更新脚本
```

详细架构图与依赖约束见 [`docs/01-architecture.md`](docs/01-architecture.md)。

---

<a id="quick-start"></a>
## 🚀 快速开始

### 方式一：直接下载预编译安装包（推荐）

前往 [**GitHub Releases**](https://github.com/KAI-SHUNG/oDoT/releases/latest) 下载对应平台的发布产物（附 `SHA256SUMS.txt` 校验文件）：

| 平台 / 组件 | 发布包格式 | 说明 |
| --- | --- | --- |
| **Windows 桌面端** | `*.exe`（NSIS） / `*.msi` | 双击安装即用，首次启动可选**本机单机使用**或**连接服务器** |
| **Linux 桌面端** | `*.AppImage` / `*.deb` / `*.rpm` | 适配主流发行版（Debian/Ubuntu、Fedora/Arch 等），支持单机与联机模式 |
| **Linux 服务端** | `odot-server-linux-x86_64.tar.gz` | 内含 `odot-server` 单二进制与示例配置 `odot-server.example.toml` |
| **Linux 网页托管** | `odot-web-host-linux-x86_64.tar.gz` | 内含 `odot-web-host` 二进制与已编译好的 `dist/` 静态前端 |

---

### 方式二：从源码构建运行

#### 环境要求

- **Rust**：`1.85+`（Edition 2024），建议使用 `rustup` 管理
- **构建网页端 / 桌面 UI 额外需要**：
  ```bash
  rustup target add wasm32-unknown-unknown
  cargo install trunk
  ```
- **打包桌面安装程序额外需要**：
  - 通用：`cargo install tauri-cli --version "^2"`
  - Windows：Windows 10 1809+ / Windows 11（含 WebView2 运行时）
  - Linux（Ubuntu / Debian 示例）：`libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libdbus-1-dev patchelf`（运行时若在精简容器/Distrobox 中缺少系统托盘库，客户端会自动降级为无托盘主窗模式而不崩溃；如需托盘图标，Debian/Ubuntu 安装 `libayatana-appindicator3-1`，Fedora 安装 `libayatana-appindicator-gtk3`）

---

#### 1. 启动后端服务（`apps/server`）

```bash
cd apps/server

# 1) 生成访问密码的 Argon2id 哈希
cargo run -- hash-password

# 2) 使用环境变量快速启动（默认监听 127.0.0.1:8081，自动建库迁移）
ODOT_AUTH__PASSWORD_HASH='<上一步输出的 $argon2id$... 哈希>' \
  cargo run -- serve --port 8081
```

> 也可以复制 [`apps/server/config/odot-server.example.toml`](apps/server/config/odot-server.example.toml) 为 `server.toml` 写入 `auth.password_hash`，运行 `cargo run -- serve --config server.toml`。

---

#### 2. 启动网页端（`apps/web`）

**本地开发模式**（热重载，自动将 `/api/` 代理到本机 `:8081`）：

```bash
cd apps/web/app
trunk serve --port 8080 --proxy-backend=http://127.0.0.1:8081/api/
```

启动后访问 `http://127.0.0.1:8080` 并输入第 1 步设置的密码即可使用。

**生产静态构建 + 独立托管进程（`odot-web-host`）**：

```bash
# 编译 WASM 前端产物到 apps/web/app/dist
cd apps/web/app
trunk build --release

# 启动轻量静态托管服务（运行时注入 /config.json）
cd ../host
cargo run --release -- \
  --port 8080 \
  --dist ../app/dist \
  --api-base http://127.0.0.1:8081/api/v1
```

---

#### 3. 运行与打包桌面客户端（`apps/desktop`）

```bash
# 1) 构建桌面端 WASM 前端资源（输出到 apps/desktop/ui/dist）
cd apps/desktop/ui
trunk build --release

# 2) 本地运行桌面客户端
cd ../src-tauri
cargo run --release

# 或使用 Tauri CLI 打包桌面安装程序（Windows NSIS/MSI，Linux AppImage/deb/rpm）
cargo tauri build
```

首次启动后会弹出引导界面：可直接选择「**仅在本机使用**」离线运行（数据存本地 SQLite），或填入服务器地址（例如 `http://127.0.0.1:8081` / `https://api.todo.example.com`）与访问密码连接自托管服务端；联机凭据自动存入系统凭据管理器。

---

<a id="shortcuts"></a>
## ⌨️ 快捷键一览（桌面端）

全局快捷键可在主窗口「设置」页自由录制改绑：

| 作用域 | 默认快捷键 | 功能 |
| --- | --- | --- |
| 全局 | `Alt + /` | 展开 ⇄ 收折顶部灵动胶囊 |
| 全局 | `Alt + Shift + /` | 显示 ⇄ 隐藏托盘主窗口 |
| 灵动岛输入框 | `Enter` | 解析自然语言并快速保存（无时间词直出无时间待办，保持聚焦便于连录） |
| 灵动岛输入框 | `↓` / `Tab` | 光标进入当前/待办列表 |
| 灵动岛列表 | `↑` / `↓` | 上下选择事项（支持直接打字跳回输入框） |
| 灵动岛列表（无时间待办） | `Alt + ↑ / ↓ / Home / End` | 上移 / 下移 / 置顶 / 沉底调整顺序（亦支持拖拽与 `Ctrl + Z` 撤销） |
| 灵动岛列表 | `Space` | 勾选完成 / 取消完成 |
| 灵动岛列表 | `Enter` | 行内编辑标题 |
| 灵动岛列表 | `Delete` | 软删除选中事项 |
| 灵动岛列表 | `Ctrl + Z` / `Ctrl + Y` | 撤销 / 重做最近操作 |
| 灵动岛通用 | `Esc` / 点击外部 | 弹性收折回微胶囊（按键退出归还原窗口焦点） |

---

<a id="deployment"></a>
## 📦 部署与运维

生产环境推荐使用 **Linux（systemd）+ Caddy 自动 HTTPS**，分别托管 `odot-web-host`（`:8080`）与 `odot-server`（`:8081`），或使用 Docker Compose 分别编排容器。

- **Caddy 反向代理提示**：请务必为 API 的 SSE 路由配置 `flush_interval -1`（Nginx 需关闭 `proxy_buffering`），确保多端变更与桌面通知零延迟下发。
- **一键更新脚本**：仓库提供 [`scripts/update.sh`](scripts/update.sh) 用于服务端与网页端更新，默认从 GitHub Releases `manifest.json` 下载预编译包、执行 SHA-256 校验与原子替换，探活失败时自动回滚（亦支持 `--from-source` 源码构建）。
- 完整 systemd 单元文件、Caddyfile、Docker Compose 示例、自动备份与恢复指南请参阅 [`docs/11-deployment.md`](docs/11-deployment.md)。

---

## 🛠️ 开发与验证

仓库采用多工作区隔离架构，提交前可分别运行测试与解耦红线校验：

```bash
# 运行各工作区单元测试与集成测试
cargo test --manifest-path crates/Cargo.toml
cargo test --manifest-path apps/server/Cargo.toml
cargo test --manifest-path apps/web/Cargo.toml
cargo test --manifest-path apps/desktop/Cargo.toml

# 校验 WASM 目标编译
cargo check --target wasm32-unknown-unknown --manifest-path apps/web/app/Cargo.toml
cargo check --target wasm32-unknown-unknown --manifest-path apps/desktop/ui/Cargo.toml

# 架构解耦与分层边界静态检查（Linux / macOS）
./scripts/check-decoupling.sh
```

```powershell
# Windows PowerShell 解耦检查
pwsh -NoProfile -File scripts/check-decoupling.ps1
```

---

<a id="docs"></a>
## 📚 文档索引

完整阅读路径与核心决策速览请参阅 [`docs/README.md`](docs/README.md)：

| 文档 | 说明 |
| --- | --- |
| [`docs/00-requirements.md`](docs/00-requirements.md) | 需求拆解、用户场景与功能范围 |
| [`docs/01-architecture.md`](docs/01-architecture.md) | 系统拓扑、解耦原则（D1–D8）与技术选型 |
| [`docs/02-api.md`](docs/02-api.md) | 统一 `/api/v1` REST 与 SSE 协议规范 |
| [`docs/03-data-model.md`](docs/03-data-model.md) | 数据模型、日期时间语义、焦点激活规则与 SQLite 表结构 |
| [`docs/04-server.md`](docs/04-server.md) | `apps/server` 分层架构、调度器与配置说明 |
| [`docs/05-web.md`](docs/05-web.md) | `apps/web` SPA、PWA 适配与 `odot-web-host` 静态托管 |
| [`docs/06-desktop.md`](docs/06-desktop.md) | `apps/desktop` 跨平台桌面端（顶部灵动岛、托盘主窗口与单机模式） |
| [`docs/07-notifications.md`](docs/07-notifications.md) | 提醒调度、Bark / Web Push / 桌面 / Webhook 多通道通知 |
| [`docs/08-ui-design.md`](docs/08-ui-design.md) | 设计令牌、暗色模式、逾期分级与跨端交互规范 |
| [`docs/09-security.md`](docs/09-security.md) | 纯密码鉴权、令牌机制、CSP 与安全威胁模型 |
| [`docs/10-shared.md`](docs/10-shared.md) | 公共组件 `crates/`（5 个共享库）、`assets/` 与 `api/` 边界 |
| [`docs/11-deployment.md`](docs/11-deployment.md) | Linux systemd、Caddy、Docker 与备份升级方案 |
| [`docs/12-testing-roadmap.md`](docs/12-testing-roadmap.md) | 测试策略、开发里程碑与 ADR 架构决策记录 |
| [`docs/13-client-refactoring-and-standalone.md`](docs/13-client-refactoring-and-standalone.md) | 跨端行为、通知与独立运行改造方案 |
| [`docs/14-update-and-release-plan.md`](docs/14-update-and-release-plan.md) | `manifest.json` 统一更新架构与未来 CLI/TUI 演进计划 |
| [`docs/15-distribution-and-installer-plan.md`](docs/15-distribution-and-installer-plan.md) | 软件源分发、统一安装脚本与跨端更新协同方案 |
| [`AGENTS.md`](AGENTS.md) | 架构红线、契约同步与贡献自检守则 |

---

<a id="license"></a>
## 📄 License

本项目基于 [MIT License](LICENSE) 开源。

图标设计采用 [Lucide](https://lucide.dev/) 线框风格（ISC License）。
