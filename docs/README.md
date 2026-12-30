# oDoT 设计与技术方案

> **only Doing one Thing** — 一款轻量、全栈 Rust 的跨端日程 / 待办工具：支持桌面端**免部署单机本机运行**，也支持**自托管多端实时同步**；围绕“**有时间点的事项在未到点前不占用注意力，此刻只聚焦真正该做的事**”设计顶部灵动浮窗与跨端界面。

基线版本：`v1.0.1`（`dev` 迭代中）

## 一句话目标

**一个服务、三个独立应用、一套协议**：`apps/server` 提供 API 与提醒调度，`apps/web` 提供网页（含 iOS / Android PWA），`apps/desktop` 提供跨平台桌面端（Windows / Linux，支持连接服务器或单机本地运行）；三者零代码耦合、仅通过 `/api/v1` 协议协作，共享的只有 `crates/` 中的公共库与 `assets/` 设计令牌。

## 文档目录

| # | 文档 | 内容 |
| --- | --- | --- |
| 00 | [需求与范围](00-requirements.md) | 需求拆解、用户场景、功能清单、非功能约束、不做什么 |
| 01 | [总体架构](01-architecture.md) | 系统拓扑、解耦原则（D1–D8）、仓库文件树、依赖规则、技术栈选型 |
| 02 | [统一 API 规范](02-api.md) | REST 约定、鉴权、全部端点、请求/响应示例、错误码、SSE 事件 |
| 03 | [数据模型](03-data-model.md) | 领域模型、日期与默认时段语义、Timed/Untimed 焦点激活、逾期分级、SQLite 表结构 |
| 04 | [apps/server](04-server.md) | 服务端分层、模块、调度器、配置、文件树 |
| 05 | [apps/web](05-web.md) | 网页端页面、状态管理、凭据缓存、iOS/PWA 适配、`odot-web-host` |
| 06 | [apps/desktop](06-desktop.md) | 跨平台桌面端（即时焦点灵动岛、托盘静默主窗口、单机模式、本地通知与跨平台适配） |
| 07 | [通知系统](07-notifications.md) | 提醒触发、通道抽象、Bark、Web Push、桌面推送、Webhook、重试与去重 |
| 08 | [UI 设计规范](08-ui-design.md) | 继承 music-player 风格的设计令牌、暗色模式、逾期分级、线框图与交互细节 |
| 09 | [鉴权与安全](09-security.md) | 纯密码鉴权流程、令牌、凭据缓存、限流、CORS/CSP、威胁模型 |
| 10 | [公共组件 crates](10-shared.md) | `protocol` / `quickadd` / `client` / `client-core` / `ui` 五个公共 crate 的职责与边界 |
| 11 | [部署与运维](11-deployment.md) | 端口规划、systemd、Caddy、Docker、备份、升级、监控 |
| 12 | [测试、里程碑与决策记录](12-testing-roadmap.md) | 测试策略、开发里程碑、ADR 决策记录、风险清单 |
| 13 | [跨端行为、通知与独立运行改造方案](13-client-refactoring-and-standalone.md) | 跨端行为统一、通知生命周期、同步与单机/离线演进路线 |
| 14 | [跨端更新提示、泛用运维更新与 CLI/TUI 演进计划](14-update-and-release-plan.md) | `manifest.json` 统一版本真源、`client-core` 共享更新规则、桌面自动提示、泛用 `update.sh` 与未来 CLI/TUI `self-update` |
| 15 | [软件源分发、统一安装脚本与跨端更新协同方案](15-distribution-and-installer-plan.md) | 自建 GPG 静态 APT/RPM 源、Winget/Scoop/Homebrew 路线、单脚本选装 `install.sh`/`install.ps1`、`odot update` 与桌面端更新按钮按安装来源分治 |
| — | [历史架构审查红线](date-time-review.md) | 历史解耦审计报告，记录必须持续防范的反模式（参见 [AGENTS.md](../AGENTS.md)） |

## 阅读路径

- **想快速了解全貌**：00 → 01 → 08
- **开发服务端**：01 → 02 → 03 → 04 → 07 → 09 → 11
- **开发网页端**：01 → 02 → 05 → 08 → 10
- **开发桌面端（Windows / Linux）**：01 → 02 → 06 → 07 → 08 → 10
- **分发、运维与演进路线**：11 → 13 → 14 → 15

## 核心决策速览

| 主题 | 决策 |
| --- | --- |
| 语言 | 全栈 Rust（服务端、网页前端 WASM、跨平台桌面端） |
| 服务端 | `axum` + `tokio` + `sqlx`(SQLite) + `reqwest` |
| 网页端 | `Leptos`（CSR，编译为 WASM）+ `Trunk` 构建；附带独立静态托管服务 `odot-web-host` |
| 桌面端 | `Tauri 2` + Leptos 前端；原生 Rust 负责窗口、全局快捷键、全屏避让、系统通知与单机本地库（Windows / Linux） |
| 存储 | 服务端与桌面单机模式均使用单文件 SQLite（WAL），零运维 |
| 鉴权 | 单一访问密码（Argon2id 哈希）→ 不透明 Bearer 令牌；浏览器 `localStorage` 缓存，桌面端系统凭据管理器保存 |
| 实时 | SSE（Server-Sent Events）推送“数据已变更”与“桌面通知” |
| 通知 | 服务端单一调度（桌面单机模式走本地调度）；通道抽象：`bark`（iOS）、`web_push`（PWA/浏览器）、`desktop`（WinRT Toast / Linux D-Bus）、`webhook` |
| 端口 | 网页 `8080`、API `8081`（对外由 Caddy 终止 TLS） |
| 解耦 | 三个应用各自独立 Cargo 工作区与 `Cargo.lock`，互不引用；只依赖 `crates/` |
