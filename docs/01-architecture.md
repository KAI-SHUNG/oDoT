# 01 · 总体架构

## 1. 系统拓扑

```mermaid
flowchart LR
  subgraph Clients["客户端（各自独立应用）"]
    WEB["apps/web 前端<br/>浏览器 / iOS Safari / PWA"]
    WIN["apps/desktop<br/>跨平台桌面端（Win / Linux）"]
    SCRIPT["脚本 / iOS 快捷指令<br/>curl"]
  end

  subgraph Server["Linux 服务器"]
    CADDY["Caddy<br/>TLS 终止 :443"]
    HOST["odot-web-host<br/>静态网页 :8080"]
    API["odot-server<br/>API :8081"]
    DB[("SQLite<br/>odot.db")]
    SCHED["提醒调度器<br/>(server 内部任务)"]
  end

  BARK["Bark 服务<br/>api.day.app 或自建"]
  IPHONE["iPhone<br/>Bark App"]

  WEB -- "HTTPS 获取页面" --> CADDY
  CADDY --> HOST
  WEB -- "REST + SSE /api/v1" --> CADDY
  WIN -- "REST + SSE /api/v1" --> CADDY
  SCRIPT -- "REST /api/v1" --> CADDY
  CADDY --> API
  API <--> DB
  SCHED <--> DB
  SCHED -- "HTTP POST /push" --> BARK --> IPHONE
  SCHED -- "SSE notification 事件" --> WIN
```

要点：

- **网页端口与 API 端口分离**：`odot-web-host` 只发静态文件和一个运行时 `config.json`；`odot-server` 只提供 `/api/v1/*`。两个进程可单独重启、单独升级、甚至部署在不同机器。
- **联机模式以服务端为唯一事实来源（Single Source of Truth）**：联机时数据、提醒调度、通知投递全部在服务端完成，避免多端重复提醒或关机漏提醒；客户端作为视图与缓存接收推送。
- **桌面端支持免部署单机模式**：`apps/desktop` 亦可在不连接服务器的情况下运行本地 SQLite 库与本机提醒调度器，并随时一键迁移上云。

## 2. 解耦原则（硬性约束）

| # | 原则 | 落实方式 |
| --- | --- | --- |
| D1 | **应用间零代码依赖** | `apps/web`、`apps/server`、`apps/desktop` 互相之间不得出现跨应用 `path = "../..."` 依赖；CI 中用脚本检查 `Cargo.toml` |
| D2 | **只通过 HTTP 协议耦合** | 唯一契约是 `/api/v1` + `api/openapi.json`；任何客户端能做的事，`curl` 都能做 |
| D3 | **公共组件只向下依赖** | `protocol` ← `client` / `ui` / `quickadd`；`crates/*` 不得依赖任何应用 |
| D4 | **独立工作区与锁文件** | 每个应用一个 Cargo workspace + 自己的 `Cargo.lock`，独立 CI、独立版本号、独立发布产物 |
| D5 | **运行时配置注入** | 网页的 API 地址由 `config.json` 运行时下发，不在编译期写死；Windows 端在设置中填写服务器地址 |
| D6 | **端口与进程隔离** | 网页、API 不同进程不同端口；网页挂了不影响 API，反之网页仍可显示“无法连接服务器” |
| D7 | **协议版本化** | URL 前缀 `/api/v1`；`GET /api/v1/meta` 返回 `api_version` 与 `min_client_version`，客户端启动时校验 |
| D8 | **可替换实现** | 服务端内部以 trait 隔离存储（`Store`）、通知通道（`Notifier`）、时钟（`Clock`）；UI 组件以 `Backend` trait 隔离数据来源 |

```mermaid
flowchart TB
  subgraph Shared["crates/（公共库工作区）"]
    P["protocol<br/>DTO / 枚举 / 校验 / 错误码 / 深链路由"]
    C["client<br/>类型化 API 客户端"]
    CC["client-core<br/>客户端纯规则（动作 / 历史 / 通知决策）"]
    U["ui<br/>Leptos 组件 + 共享表单 + 快捷键"]
    Q["quickadd<br/>快速输入解析与提交策略"]
    C --> P
    CC --> P
    U --> P
    U --> Q
    U --> CC
    Q --> P
  end

  S["apps/server"] --> P
  S --> Q
  W["apps/web"] --> C
  W --> CC
  W --> U
  W --> Q
  N["apps/desktop"] --> C
  N --> CC
  N --> U
  N --> Q

  S -. "仅 HTTP" .- W
  S -. "仅 HTTP" .- N
```

> [!IMPORTANT]
> 服务端**不依赖** `client` 与 `ui`，只依赖 `protocol` 与纯函数的 `quickadd`（用于 `POST /items/quick`）。即使删掉 `apps/web` 与 `apps/desktop` 两个文件夹，服务端依然可以独立编译、测试、部署。

## 3. 仓库顶层文件树

```text
oDoT/
├── README.md                     # 项目简介、快速开始、指向 docs/
├── LICENSE
├── .gitignore
├── AGENTS.md                     # 开发与架构守则
├── docs/                         # 本设计文档
│
├── api/                          # 协议契约（由 server 生成并提交）
│   ├── openapi.json
│   └── CHANGELOG.md
│
├── assets/                       # 公共前端静态资产与统一样式令牌
│   ├── icons/                    # Lucide 线框 SVG（ISC 许可）、主应用图标 app-icon.svg 及统一导出 app/
│   └── styles/
│       ├── tokens.css            # 设计令牌与密度变量（:root / .ui-compact / .density-compact）
│       └── components.css        # crates/ui 组件与共享表单/卡片/头部样式
│
├── crates/                       # ★ 公共库（被应用依赖，不依赖应用）
│   ├── Cargo.toml                # 公共库测试与依赖继承工作区
│   ├── protocol/                 # DTO、枚举、校验、错误码、深链路由、通知载荷、视图排序（无 IO，可编译到 wasm）
│   ├── client/                   # 类型化 API 客户端（native + wasm）
│   ├── client-core/              # 客户端共享纯规则（ItemAction、HistoryStack、通知交互与深链决策；无 IO/UI/DB）
│   ├── ui/                       # Leptos 共享组件、表单模型（forms）、快捷键（shortcuts）与 Backend trait
│   └── quickadd/                 # “明天 9点 开会” 解析与提交策略（纯函数）
│
├── apps/                         # ★ 独立应用入口（各自独立 Cargo 工作区与 Cargo.lock）
│   ├── server/                   # 应用一：API 服务 + 提醒调度（二进制：odot-server）
│   ├── web/                      # 应用二：网页前端 + 静态托管程序（二进制：odot-web-host）
│   └── desktop/                  # 应用三：跨平台桌面客户端（二进制：odot-desktop）
│
└── scripts/
    ├── check-decoupling.ps1      # 校验应用间无 path 依赖与分层红线（Windows）
    ├── check-decoupling.sh       # 同上（Linux CI）
    └── update.sh                 # 服务端与网页端更新部署脚本
```

> [!NOTE]
> 不在仓库根放总 `Cargo.toml` 工作区，这是有意为之：服务端（native + tokio）、网页（wasm32）、Windows（Tauri）三者的依赖特性与 release profile 差异很大，放在同一工作区会导致 feature 统一（feature unification）互相污染、锁文件互相牵连。各应用通过相对路径引用 `crates/*`。

## 4. 技术栈与选型理由

### 4.1 服务端 apps/server

| 组件 | 选型 | 理由 |
| --- | --- | --- |
| 语言 | Rust（stable） | 用户首选；单二进制、低内存、无 GC 停顿，适合常驻 |
| 异步运行时 | `tokio` | 生态事实标准 |
| HTTP 框架 | `axum` + `tower-http` | 与 tokio/tower 深度整合；CORS、压缩、超时、追踪中间件现成 |
| 数据库 | SQLite（`sqlx`，WAL 模式） | 个人/小团队规模足够；单文件易备份；`sqlx` 迁移与编译期 SQL 校验 |
| 序列化 | `serde` / `serde_json` | — |
| 时间 | `jiff`（含 IANA 时区数据库） | 正确处理时区、夏令时、日期运算；比 `chrono-tz` API 更清晰 |
| 密码哈希 | `argon2`（Argon2id） | OWASP 推荐 |
| 出站 HTTP | `reqwest`（rustls） | 调用 Bark |
| 配置 | `figment`（TOML + 环境变量） | 分层覆盖 |
| CLI | `clap` | `serve` / `hash-password` / `migrate` / `openapi` / `check-config` / `rotate-password` 子命令 |
| 日志追踪 | `tracing` + `tracing-subscriber` | 结构化日志，JSON 输出可选 |
| API 文档 | `utoipa` | 由代码生成 OpenAPI，导出到 shared 作为契约 |
| ID | UUIDv7（`uuid`） | 时间有序，适合索引与游标分页 |

### 4.2 网页端 apps/web

| 组件 | 选型 | 理由 |
| --- | --- | --- |
| UI 框架 | `Leptos`（CSR 模式） | Rust 编写、细粒度响应式、产物小；可与 Windows 端共享组件 |
| 构建 | `Trunk` | 一条命令产出 `dist/`（wasm + js glue + css + 资源哈希） |
| 路由 | `router.rs`（轻量路径路由 + `protocol::DeepLinkRoute`） | History API + `odot-web-host` SPA 回退，覆盖 `/`、`/all`、`/done`、`/trash`、`/new`、`/item/:id`、`/settings` |
| HTTP | `client`（wasm 下基于 `fetch`） | 与 Windows 端同一套客户端 |
| 静态托管 | `odot-web-host`（axum + `tower-http::ServeDir`） | 独立进程监听网页端口；下发 `config.json`、安全响应头、可选 API 反代 |
| PWA | Web App Manifest + 最小 Service Worker | iOS“添加到主屏幕”、壳缓存 |

### 4.3 桌面端 apps/desktop（Windows / Linux）

| 组件 | 选型 | 理由 |
| --- | --- | --- |
| 外壳 | `Tauri 2` | 透明/无边框/置顶窗口、托盘、全局快捷键、单实例与跨平台打包；安装包体积小 |
| 前端 | Leptos（复用 `ui`） | 与网页一致的视觉与交互（全透明大圆角 CSS 毛玻璃） |
| 原生能力 | Windows `windows` crate / Linux `wlr-layer-shell` + XDG | 前台窗口焦点归还、全屏应用检测、多屏 DPI 几何定位与自启 |
| 通知 | Windows WinRT Toast / Linux `notify-rust`（D-Bus） | 带“完成 / 稍后提醒”按钮的原生交互式系统通知 |
| 凭据 | `keyring`（系统凭据管理器） | 令牌不落明文文件 |
| 本地存储 | `rusqlite`（本地快照缓存 + 单机本地库） | 联机模式提供快照缓存，单机模式独立持久化与本地提醒调度 |
| 实时 | `reqwest-eventsource` | SSE 长连接，自动重连 |

### 4.4 为什么不是 Go / Python / C++

- **Go**：服务端同样合适，但网页前端与 Windows 浮窗缺少同等成熟的“同语言共享 UI”方案（Go WASM 体积大、桌面 GUI 生态弱）。全 Rust 能让协议类型、客户端、UI 组件在三端复用，最符合“公有组件”要求。
- **Python**：适合脚本，但桌面浮窗打包体积与性能不理想，类型契约难共享。
- **C++**：开发效率与内存安全成本高，无明显收益。

详见 [12-testing-roadmap.md](12-testing-roadmap.md) 中的 ADR。

## 5. 关键数据流

### 5.1 创建条目并多端同步

```mermaid
sequenceDiagram
  participant W as Win 浮窗
  participant S as odot-server
  participant DB as SQLite
  participant B as 网页（另一台设备）
  W->>S: POST /api/v1/items {kind:"todo", title, schedule}
  S->>DB: 事务：插入 item、reminders；rev+1
  S-->>W: 201 Created {item, rev}
  S-)B: SSE event: changed {rev}
  S-)W: SSE event: changed {rev}（自身忽略已知 rev）
  B->>S: GET /api/v1/sync?since=旧rev
  S-->>B: {changes:[item], next_rev}
```

### 5.2 提醒触发与多端投递

```mermaid
sequenceDiagram
  participant SC as 调度器
  participant DB as SQLite
  participant D as 投递器 Dispatcher
  participant BK as Bark
  participant WN as Win 客户端（SSE）
  SC->>DB: 查询 fire_at <= now 且 pending 的提醒
  SC->>DB: 生成 notification 记录，提醒标记 fired
  SC->>D: dispatch(notification)
  par 并行投递到所有启用通道
    D->>BK: POST /push（每个 Bark 设备）
    BK-->>D: 200
  and
    D->>WN: SSE event: notification
    WN->>D: POST /notifications/{id}/ack
  end
  D->>DB: 写 deliveries 结果（失败则按退避重试）
```

## 6. 版本与兼容策略

- **应用版本**：三个应用各自 SemVer，互不绑定（如 server 1.3.0、web 1.1.2、win 1.2.0）。
- **协议版本**：`api_version`（整数，当前 `1`）+ `protocol` crate 版本（SemVer）。向后兼容的新增字段只升 minor；破坏性变更走 `/api/v2` 并保留 v1 至少一个大版本周期。
- **兼容规则**：客户端忽略未知字段（`serde` 默认行为，禁止 `deny_unknown_fields` 用于响应类型）；服务端对请求体使用 `deny_unknown_fields` 以尽早暴露错误拼写。
- **握手**：客户端启动调用 `GET /api/v1/meta`，若 `client_version < min_client_version[kind]` 则提示升级。
