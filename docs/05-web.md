# 05 · apps/web 设计

`apps/web` 包含两个产物：

1. **app**：Leptos 编写、编译为 WASM 的单页应用（SPA），是用户看到的网页。
2. **host**：`odot-web-host`，一个极小的 Rust 静态托管程序，监听**网页端口（默认 8080）**，提供页面文件、运行时配置 `config.json` 与安全响应头。

网页与 API 服务是两个进程、两个端口；网页只通过 `/api/v1` 与服务端交互。

## 1. 文件树

```text
apps/web/
├── Cargo.toml                    # 独立工作区：members = ["app", "host"]，resolver = "3"
├── Cargo.lock
├── README.md
├── Makefile.toml                 # cargo-make：dev / build / release（trunk build → host 嵌入）
│
├── app/                          # —— 前端 SPA（target: wasm32-unknown-unknown）——
│   ├── Cargo.toml
│   ├── Trunk.toml                # 构建配置：dist 目录、wasm-opt -Oz、资源哈希
│   ├── index.html                # Trunk 入口：<link data-trunk rel="rust">、css、manifest、图标
│   ├── public/                   # 原样拷贝到 dist/（应用图标统一从 ../../../assets/icons/app/ 拷贝到 dist/icons/）
│   │   ├── manifest.webmanifest  # PWA 清单
│   │   ├── sw.js                 # Service Worker：仅缓存应用壳，不缓存 API
│   │   └── config.example.json   # 本地开发用的运行时配置示例
│   ├── styles/
│   │   ├── layout.css            # 页面壳、视口锁缩放与 16px 输入防放大
│   │   ├── swipe.css             # 左滑两段删除手势样式
│   │   └── pages.css             # 页面级样式（登录、设置）
│   └── src/
│       ├── main.rs               # 入口：panic hook、mount_to_body(App)
│       ├── app.rs                # <App/>：上下文注入（AppStore / WebServices）、页面壳与生命周期
│       ├── config.rs             # 启动时 fetch("/config.json") → RuntimeConfig { api_base, … }
│       ├── router.rs             # 轻量路径路由 + protocol::DeepLinkRoute 深链解析
│       ├── auth.rs               # 凭据读写（通过 storage.rs）
│       ├── storage.rs            # 浏览器 localStorage / sessionStorage 唯一出口
│       ├── backend.rs            # HttpBackend：唯一适配 OdotClient<WasmTransport> 并实现 ui::Backend
│       ├── store.rs              # AppStore：items、sync_cursor、calendar、settings、conn、历史状态
│       ├── sync.rs               # SyncController：全量/增量同步、SSE 票据与退避重连、生命周期补拉
│       ├── shell_actions.rs      # 跨页共享的用户动作提交与错误处理
│       ├── sw_update.rs          # Service Worker 新版本检测与 Toast 一键刷新
│       ├── theme.rs              # 主题切换（跟随系统/浅色/深色）、同步 html[data-theme] 与 theme-color
│       ├── push/                 # Web Push 能力探测、SW 注册与浏览器订阅管理
│       ├── services/             # 用例协调（auth / items / channels / push_subscription / settings）
│       ├── components/           # Web 专属交互壳（swipe_row / web_push_card / channel_cards）
│       └── pages/
│           ├── login.rs          # 登录卡片
│           ├── list.rs           # 首页（复用 ui::HomeView：待办 / 今天 / 明天 + 入口卡片）
│           ├── all.rs            # 全部页（复用 ui::CollectionView）
│           ├── done.rs           # 已完成页（复用 ui::CollectionView）
│           ├── trash.rs          # 回收站页（复用 ui::CollectionView + TrashList）
│           ├── new_item.rs       # 新建/编辑事项单页表单（复用 ui::ItemFormView）
│           └── settings.rs       # 设置页（外观主题、本机 Web Push、通道列表、Bark）
│
├── host/                         # —— 静态托管程序 odot-web-host（native）——
│   ├── Cargo.toml
│   ├── build.rs                  # 可选：将 ../app/dist 嵌入二进制（feature = "embed"）
│   └── src/
│       ├── main.rs               # CLI 与启动
│       ├── config.rs             # 端口、dist 目录、API 地址、CSP 额外来源
│       ├── assets.rs             # 静态资源：目录模式（ServeDir）或嵌入模式（rust-embed）
│       ├── spa.rs                # 非文件路径回退到 index.html
│       ├── runtime_config.rs     # 动态生成 /config.json
│       ├── headers.rs            # CSP（自动计算 Trunk 内联启动脚本哈希）、缓存、安全头
│       └── proxy.rs              # 可选：/api/* 反向代理到 odot-server（单端口部署时用）
│
├── tests/
│   └── e2e/                      # 端到端测试（fantoccini + WebDriver，或 Playwright 可选）
│       ├── login.rs
│       ├── create_items.rs
│       └── ios_viewport.rs
│
└── deploy/
    ├── odot-web.service        # systemd 单元
    └── Dockerfile                # 多阶段：trunk build → 编译 host（嵌入 dist）→ 运行镜像
```

## 2. 启动与鉴权流程

```mermaid
flowchart TD
  A["加载 index.html + wasm"] --> B["fetch /config.json<br/>得到 api_base"]
  B --> C{"localStorage 有凭据?"}
  C -- 否 --> L["显示登录卡片"]
  C -- 是 --> D["先用本地快照渲染列表（灰色同步中）"]
  D --> E["GET /auth/session"]
  E -- 200 --> F["GET /sync 增量 → 刷新列表<br/>建立 SSE"]
  E -- 401 --> G["清除凭据与快照"] --> L
  E -- 网络错误 --> H["保留快照，顶部提示“离线，只读”<br/>后台重试"]
  L --> I["POST /auth/login"]
  I -- 200 --> J["保存凭据"] --> F
  I -- 401 --> K["密码错误，请重试"]
  I -- 429 --> M["尝试次数过多，请 N 分钟后再试"]
```

### 2.1 凭据缓存

| 键 | 存储 | 内容 |
| --- | --- | --- |
| `odot.auth.v1` | `localStorage`（默认）或 `sessionStorage`（勾选“这是公共设备”） | `{ token, session_id, expires_at, api_base }` |
| `odot.snapshot.v1` | `localStorage` | `{ rev, today, items: [...最多 500 条], saved_at }` |
| `odot.ui.v1` | `localStorage` | 上次视图、侧栏折叠、快速添加的默认类型、主题偏好（`system` / `light` / `dark`） |

规则：

- `api_base` 写入凭据：若 `config.json` 的 API 地址改变，旧凭据视为无效，避免把令牌发给其他服务器。
- 任意 API 返回 `401` 或 SSE 收到 `session_revoked` → 清除凭据与快照，回到登录页，提示“登录已失效，请重新登录”。
- 退出登录：先调用 `POST /auth/logout`（失败也继续），再清除本地数据。
- 令牌滑动续期由服务端完成（`GET /auth/session` 与普通请求都会刷新 `last_seen_at`，超过 1 天自动延长 `expires_at`），网页无需刷新令牌。
- 登录表单使用 `<input type="password" autocomplete="current-password">`，允许 iOS 钥匙串 / 浏览器密码管理器保存密码。

## 3. 状态管理与同步

- **AppStore**（Leptos `RwSignal` 集合）：`items: HashMap<ItemId, Item>`、`rev`、`today`、`settings`、`conn: Online | Syncing | Offline`。
- 首页与集合视图均是对 `items` 的 `Memo` 派生，筛选与排序规则统一来自 `protocol::views` 与 `client_core::compute_home_view_data`，切换页面不需要请求网络。
- **写操作 = 乐观更新**：立即修改本地 `items`，同时发请求；失败回滚并显示错误；成功后以服务端返回的条目覆盖（获取权威 `version`、`fire_at`）。
- **增量同步**：收到 SSE `changed{rev}` 且 `rev > store.rev` → `GET /sync?since=store.rev`。同一时刻只运行一个同步任务，期间到达的事件合并。
- **iOS 后台限制**：Safari 在页面进入后台后会断开 SSE。`visibilitychange(visible)`、`pageshow`、`online` 事件触发立即补同步并重建 SSE。
- **冲突**：`PATCH` 带 `If-Match`。收到 `412` 时，若用户改动的字段与远端改动不重叠则自动合并重试，否则弹出“该条目已在其他设备修改”对话框（保留我的 / 使用最新）。

## 4. 页面与路由

| 路由 | 页面 | 说明 |
| --- | --- | --- |
| `/` | 首页 | 顶栏 + 快速添加 + 主卡片（「待办」无时间排序队列 / 「今天」含逾期 / 「明天」）+ 完成/全部/回收站入口 |
| `/all` | 全部 | 仅显示未完成事项（不含已完成、已删除与已结束日程） |
| `/done` | 已完成 | 已完成事项与已结束日程，可取消完成 |
| `/trash` | 回收站 | 恢复 / 彻底删除 |
| `/new` | 新建事项 | 单页平铺新建表单（待办默认无日期，日程强制锁定日期+时间） |
| `/item/:id` | 条目编辑 | 深链（Bark / Web Push 通知点击直达此页） |
| `/settings` | 设置 | 外观主题、本机 Web Push 订阅、通道管理与新增 Bark |

页面视觉、线框与组件规格见 [08-ui-design](08-ui-design.md)。

### 4.1 录入与列表交互

- **快速添加栏（`ui::QuickAddBar`）**：首页顶部提供单行快速添加栏，经 `quickadd` 实时解析日期/时间与标签：
  - 不含时间词时默认直出无时间待办（进入首页「待办」区块与桌面浮窗待办队列）；
  - 仅指定日期而不填时间时，自动归位至 `09:00` / `15:00` / `20:00` 中未到达的最早时段并参与提醒；
  - 识别到的日期片段高亮预览，按 `Esc` 可取消解析按纯文本保存；回车保存后清空并保持焦点。
- **新建/编辑表单（`ui::ItemFormView`）**：点击底栏 **“⊕ 新提醒事项”** 或列表条目打开单页平铺表单（**不嵌套二级“详细信息”页**），标题、备注、类型、日期/时间/提醒、优先级、标签同页平铺；待办默认关闭日期开关，切换为日程时日期与时间开关强制开启并锁定。
- **列表交互**：
  - 首页「待办」区块支持置顶与上下移按钮调整顺序（写入 `Move` 撤销栈，兼容触屏且不干扰左滑删除）；
  - 点击左侧圆形复选框进入 3 秒待完成状态（期间可撤销，3 秒后提交）；左滑露出红色「删除」按钮（一段点击、二段续滑直删，底部 `ToastPill` 支持撤销）；
  - 定时待办逾期 1 小时内绿色温和提示，满 1 小时升级红色警示。

### 4.2 键盘快捷键（桌面浏览器）

| 键 | 动作 |
| --- | --- |
| `N` 或 `Q` | 聚焦快速添加 |
| `/` | 搜索 |
| `J` / `K` | 下 / 上一个条目 |
| `X` 或 `Space` | 完成 / 取消完成 |
| `E` 或 `Enter` | 打开详情 |
| `Delete` | 删除（可撤销 Toast） |
| `1`–`5` | 切换视图 |
| `Esc` | 关闭弹层 / 取消 |

## 5. 添加到主屏幕（PWA）、iOS 与暗色模式适配

| 项 | 方案 |
| --- | --- |
| 添加到主屏幕（PWA） | `manifest.webmanifest`：`name: "oDoT"`、`short_name: "oDoT"`、`display: "standalone"`、`start_url: "/"`、`scope: "/"`、`background_color: "#f1f3f6"`、`theme_color: "#f1f3f6"`；提供 `192×192`、`512×512`、`maskable-512` 图标与 iOS `apple-touch-icon`（180×180） |
| iOS 独立窗口与状态栏 | `<meta name="apple-mobile-web-app-capable" content="yes">`、`<meta name="apple-mobile-web-app-title" content="oDoT">`、`<meta name="apple-mobile-web-app-status-bar-style" content="default">`；并配置双 `<meta name="theme-color">`（浅色 `#f1f3f6` / 暗色 `#0f141c`）随主题实时同步，使刘海区与状态栏底色与页面融为一体 |
| 安装引导 | ① iOS Safari 非 standalone 时，设置页展示分步图文引导（“点底部分享按钮 → 添加到主屏幕”）；<br>② Android / 桌面 Chrome/Edge 捕获 `beforeinstallprompt`，设置页提供一键“安装到主屏幕 / 桌面”按钮；<br>③ 已处于 `standalone` 模式后自动隐藏引导，外链统一 `target="_blank"` 防止跳离独立窗口 |
| 暗色模式 | 支持 `跟随系统（默认）` / `浅色` / `深色` 三档，存 `localStorage["odot.ui.v1"]`；`index.html` `<head>` 放极小同步初始化脚本提前写入 `data-theme`，彻底消除暗色首屏闪白；监听 `matchMedia("(prefers-color-scheme: dark)")` 随系统实时切换 |
| 刘海 / 底部条 | `viewport-fit=cover` + `padding: env(safe-area-inset-*)`，底部“⊕ 新提醒事项”栏自动避让 Home Indicator |
| 输入框与视口防缩放 | `viewport` 锁定 `maximum-scale=1, user-scalable=no`，阻止 Safari `gesturestart`/`gesturechange` 与双指缩放；`(max-width: 1024px), (pointer: coarse)` 下输入控件统一 `font-size: 16px` 避免聚焦自动放大 |
| 日期时间选择 | 共享内联月历（`InlineCalendar`）与滚轮时间选择器（`IosTimeWheel`），两端体验统一 |
| 触控 | 点击目标 ≥ 44×44；仿 iOS 提醒事项点击左侧圆形复选框完成、两段式左滑删除（一段露按钮点击，二段续滑直删）；底部固定“⊕ 新提醒事项”按钮；`touch-action: pan-x pan-y` 禁用捏合缩放并保持流畅滚动 |
| 离线 | SW 缓存应用壳与图标；离线时显示快照只读并提示，避免主屏幕打开白屏 |
| 通知 | 支持 PWA Web Push（iOS 16.4+ 添加到主屏幕后直出系统原生通知，零第三方 App）并与 Bark 共存；`sw.js` 接收 `push` 弹窗并在点击时跳转 `/item/:id` |

## 6. odot-web-host

### 6.1 职责

| 职责 | 细节 |
| --- | --- |
| 监听网页端口 | 默认 `0.0.0.0:8080`（前置 Caddy 时 `127.0.0.1:8080`） |
| 静态资源 | 目录模式 `--dist ./dist`；或嵌入模式（单二进制，`--features embed`） |
| SPA 回退 | 非静态文件路径 → `index.html` |
| 运行时配置 | `GET /config.json` 由参数/环境变量生成：`{ "api_base": "https://api.todo.example.com/api/v1", "app_name": "oDoT" }` |
| 缓存策略 | 带哈希的资源 `Cache-Control: public, max-age=31536000, immutable`；`index.html`、`config.json`、`sw.js` 为 `no-cache` |
| 安全头 | CSP、`X-Content-Type-Options`、`Referrer-Policy: no-referrer`、`Permissions-Policy`、`X-Frame-Options: DENY` |
| 可选反代 | `--api-proxy http://127.0.0.1:8081`：把 `/api/*` 转发给服务端，此时 `api_base` 自动为同源 `/api/v1`（只能开放一个端口时使用） |

### 6.2 CLI

```text
odot-web-host [--bind 0.0.0.0] [--port 8080]
                [--dist ./dist]                  # 嵌入模式下可省略
                --api-base https://api.todo.example.com/api/v1
                [--api-proxy http://127.0.0.1:8081]
                [--csp-connect-extra https://…]  # 额外允许连接的来源
环境变量：ODOT_WEB_BIND / ODOT_WEB_PORT / ODOT_WEB_DIST / ODOT_WEB_API_BASE / ODOT_WEB_API_PROXY
```

### 6.3 CSP

```text
default-src 'self';
script-src 'self' 'wasm-unsafe-eval' 'sha256-<Trunk 内联启动脚本哈希>';
style-src 'self';
img-src 'self' data:;
connect-src 'self' https://api.todo.example.com;
manifest-src 'self'; worker-src 'self';
frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'
```

host 启动时读取 `index.html`，自动计算其中全部内联 `<script>`（主题防闪白脚本 + Trunk 启动脚本）的 SHA-256 写入 CSP，无需 `'unsafe-inline'`；`connect-src` 自动包含 `api_base` 的来源。

## 7. 构建与体积预算

```bash
# 开发：前端热重载，代理 API 到本机服务端
cd apps/web/app && trunk serve --port 8080 --proxy-backend=http://127.0.0.1:8081/api/

# 发布：构建前端，再编译嵌入 dist 的 host 单二进制
cd apps/web/app && trunk build --release
cd ../host && cargo build --release --features embed
```

| 产物 | 预算（gzip/br 后） |
| --- | --- |
| `app_bg.wasm` | ≤ 350KB（`opt-level="z"`、`lto=true`、`codegen-units=1`、`wasm-opt -Oz`、`panic="abort"`） |
| JS 胶水 + CSS | ≤ 30KB |
| 图标 | 内联 SVG，无图标字体 |

> [!TIP]
> 若 WASM 体积超出预算，优先排查 `regex`、`chrono` 一类重依赖是否被带入前端；`quickadd` 采用手写分词，不依赖 `regex`。
