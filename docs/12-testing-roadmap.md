# 12 · 测试策略、开发里程碑与决策记录

## 1. 测试策略

按解耦边界分层测试，所有自动测试不依赖公网：

| 层级 | 范围 | 工具与方法 |
| --- | --- | --- |
| **共享纯逻辑单测** | `dotodo-protocol`（校验、视图筛选排序、分数索引）、`dotodo-quickadd`（100+ 中英文自然语言用例） | `cargo test`（在 `DoToDo-shared` 独立运行），加 `wasm32-unknown-unknown` 编译检查 |
| **服务端领域单测** | `domain::schedule`（五种日期、跨日、夏令时、改时区）、`reminder`（`fire_at` 重算）、`quiet_hours`、`notification_text` | `cargo test --lib` |
| **服务端集成测试** | 全部 `/api/v1/*` 端点、限流、幂等、`If-Match` 412、增量同步与 410、SSE 广播、调度器（`MockClock` 快进）、Bark 通道（`wiremock` 模拟 200/400/500/超时） | `cargo test --test '*'`（临时目录 SQLite + 真实 axum Router） |
| **契约测试** | `dotodo-server openapi` 输出与 `DoToDo-shared/api/openapi.json` 一致；`dotodo-client` 反序列化服务端真实响应 | CI 强制门禁 |
| **解耦检查** | `scripts/check-decoupling.sh` 扫描全部 `Cargo.toml` 依赖图 | CI 强制门禁 |
| **前端组件 & E2E** | `dotodo-ui` 借助 `MockBackend` 做逻辑测试；`DoToDo-web` 启本地测试 server + host，验证登录、缓存恢复、创建五种日期、iOS 视口 | `wasm-bindgen-test` + Playwright/WebDriver |
| **Windows 端单测** | `island/state_machine.rs`（Collapsed ⇄ Expanded、FullscreenHidden、Esc/Hotkey 归还焦点 vs 点击外部失焦不抢焦点）、`island/geometry.rs`（多屏、DPI 100%/125%/150%/200%、胶囊/展开包络矩形、居中吸附）、`core/history.rs`（操作撤销/重做栈）、`ui/src/keymap.rs`（输入框/列表焦点 × `Ctrl+Z`/`Ctrl+Y`/`Esc` × IME 组字） | `cargo test`（纯 Rust，无需 GUI） |
| **Windows 真机清单** | 透明亚克力渲染、快捷键冲突提示、全屏游戏/视频屏蔽、睡眠唤醒 SSE 重连、WinRT Toast 按钮回调、安装与卸载 | `DoToDo-win/tests/README.md` 发布前逐项勾选 |

## 2. 开发里程碑

以“尽早跑通端到端闭环”为原则分四个阶段推进：

### M1 · 协议与核心服务端（第 1–2 周）

- 初始化仓库骨架、`DoToDo-shared/crates/dotodo-protocol`、`dotodo-client`、`scripts/check-decoupling`。
- 实现 `DoToDo-server`：SQLite 迁移、纯密码鉴权与会话、条目 CRUD（含五种日期）、视图查询、增量同步、SSE `changed`、OpenAPI 导出。
- **验收**：用 `curl` 与集成测试跑通登录、创建待办/日程（有日期与无日期）、完成、同步。

### M2 · 通知系统与网页端 v1（第 3–4 周）

- 服务端补齐：提醒调度器、宕机补发、静默时段、投递器重试、`BarkNotifier`、`DesktopNotifier`、通道管理 API。
- 实现 `DoToDo-shared/crates/dotodo-ui` + `dotodo-quickadd` + `tokens.css`。
- 实现 `DoToDo-web`（Leptos app + `dotodo-web-host`）：登录与凭据缓存、五视图、快速添加、详情编辑、Bark 通道配置与测试、iOS PWA 适配。
- **验收**：部署到测试服务器，iPhone Safari 添加到主屏幕，创建一条 2 分钟后提醒的日程并收到 Bark 推送，点击推送直达条目详情。

### M3 · Windows 透明浮窗客户端（第 5–6 周）

- 实现 `DoToDo-win`（Tauri 2 核心 + Leptos UI，复用 `dotodo-ui`）：
  - 登录与 Windows 凭据管理器、桌面通道自动注册、SSE + 本地快照缓存；
  - 顶部常驻灵动岛微胶囊（极透润毛玻璃 + 可锁定位置）、`Win+/` 弹性形变展开为圆角矩形（仅输入框 + 今日/明日待办、零多余按钮）、全屏自动避让与多屏 DPI；
  - 全局快捷键（`Win+/` 灵动岛、`Win+Shift+/` 托盘静默主体）与全键盘操作（`keymap.rs` + `core/history.rs`，含光标选中时 `Ctrl+Z`/`Ctrl+Y`、IME 组字保护与焦点归还）、参考手机端的主体窗口、静默托盘与开机自启；
  - 前置：今明视图筛选纯函数从 `DoToDo-web/app/src/view_model.rs` 下沉到 `dotodo-protocol::views`（见 [06-win §14](06-win.md)）；
  - WinRT 交互式 Toast（完成 / 稍后 10 分钟 / 点击在主体定位条目）。
- **验收**：电脑按 `Win+/` 顶部胶囊弹性展开，光标直接输入新增待办，iPhone 网页 1 秒内同步；列表选中项可 `Space` 完成并 `Ctrl+Z`/`Ctrl+Y` 撤销重做，`Esc` 收折回胶囊；平时托盘静默，按 `Win+Shift+/` 显示手机端风格主体；到点时 iPhone Bark 与 Windows Toast 同时送达。

### M4 · 打磨与发布 v1.0（第 7 周）

- 安全自检（CSP、CORS、限流、日志脱敏、SSRF 检查）。
- 性能与体积优化（WASM gzip < 350KB、服务端内存 < 30MB、Win 空闲 CPU ≈ 0%）。
- 补齐 systemd / Caddy / Docker Compose 文档、GitHub Actions 自动构建发布（Linux 二进制 + Windows NSIS 安装包）。

## 3. 架构决策记录（ADR）

### ADR-01：全栈采用 Rust（Axum + Leptos + Tauri 2）

- **背景**：偏好 Rust/Go，且需要服务端、网页、Windows 透明浮窗三端，允许公有组件。
- **决策**：全栈 Rust，公共组件下沉为四个 Rust crate。
- **权衡**：编译时间较 Go 慢、WASM 首屏比原生手写 JS 稍大（约 300KB gzip）；换取跨三端 100% 类型安全共享（DTO、日期校验、快速解析、视图排序、UI 组件）、单二进制低内存部署与免 Node.js 工具链。

### ADR-02：服务端与网页端分离为两个独立进程与端口

- **背景**：需求明确要求“解耦，分为三个独立文件夹和应用，开放网页端口和 API 端口”。
- **决策**：`dotodo-server` 只服务 `/api/v1/*`（:8081），`dotodo-web-host` 只托管静态资源与 `/config.json`（:8080）。
- **权衡**：多维护一个极轻量的静态托管服务（~5MB 内存），但彻底切断服务端与网页的构建与发布耦合，网页可单独换主机、上 CDN 或改用 Nginx 托管。

### ADR-03：纯密码 → 不透明 Bearer 令牌（`localStorage` / 凭据管理器）而非 Cookie

- **背景**：网页与 API 分端口/分域，且需支持 Windows 客户端、CLI、iOS 快捷指令。
- **决策**：全端统一 `Authorization: Bearer`；网页存 `localStorage`（配合严格无 `unsafe-inline` CSP），SSE 用 60 秒一次性票据。
- **权衡**：须严格防 XSS（无第三方脚本、禁用 `inner_html`），换取跨端协议 100% 统一、天然免疫 CSRF、避开 iOS Safari 跨站 Cookie 拦截。

### ADR-04：所有提醒统一由服务端调度，多端只做通道

- **背景**：用户同时使用 iPhone（Bark）与多台 Windows 电脑。
- **决策**：服务端运行事件驱动调度器，扇出到 Bark 与在线桌面客户端（离线保留 TTL 重连补发）。
- **权衡**：Windows 离线期间无法本地离线闹铃（v1 接受此约束），换取无多端重复提醒、无时钟漂移、电脑关机时 iPhone 照常收到提醒。

### ADR-05：Windows 灵动岛采用“一次扩缩宿主窗口 + 窗口内 CSS 弹性形变”

- **背景**：在 Win32 + WebView2 上逐帧调用 `SetWindowPos` 做尺寸形变容易撕裂掉帧；而常驻大尺寸透明窗口会吞掉屏幕其他区域的鼠标点击。
- **决策**：收起态原生窗口严格收缩为顶部胶囊矩形（`268 × 30`）；展开前一次性将透明宿主窗口扩至展开包络区并由前端 CSS 播放弹性过渡（`width`/`height`/`border-radius`）；收折动画 `transitionend` 回调后再一次性缩回胶囊矩形并归还前台焦点。
- **权衡**：无需全局鼠标钩子，收起态 0 误吞点击，形变动画稳定 60fps。

### ADR-06：SQLite 单文件 + WAL + 全局单调 `rev`

- **背景**：单人/小团队自托管场景，强调易部署易备份。
- **决策**：SQLite WAL 模式 + `kv.current_rev` 实现增量同步；存储层抽象为 `Store` trait。
- **权衡**：写入单并发（个人场景数千 QPS 级别绰绰有余），换取零数据库运维与单文件热备份。

## 4. 风险与缓解

| 风险 | 影响 | 缓解方案 |
| --- | --- | --- |
| Leptos WASM 体积超标导致移动端首屏偏慢 | iOS 4G 下加载慢 | 严格限制前端依赖（禁 `regex`/重时间库）、`wasm-opt -Oz` + brotli 压缩 + SW 壳缓存 + 本地快照秒开 |
| Windows WebView2 透明与亚克力在部分显卡驱动上闪烁或黑边 | 浮窗观感下降 | 关闭系统窗口阴影改用 CSS 阴影；设置中提供 `backdrop = none`（纯半透明白底）一键降级 |
| iOS Safari 后台挂起断开 SSE | 切回页面数据滞后 | 监听 `visibilitychange`/`pageshow`/`online` 立即补拉 `/sync` 并重建 SSE |
| Bark 公共服务偶尔延迟或限流 | iPhone 提醒晚到 | 指数退避重试 + 支持用户配置自建 Bark 地址 |
| 全局快捷键 `Win+/` 或 `Win+Shift+/` 被其他软件占用 | 无法唤起灵动岛或主体 | 注册失败时设置页红色提示并保留旧值；支持录制自定义组合键或单独禁用 |
| 三个独立仓库/工作区导致协议漂移 | 客户端与服务端不兼容 | 共享 `dotodo-protocol` + OpenAPI 契约测试 + `/api/v1/meta` 最低版本握手 |
