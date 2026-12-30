# 10 · 公共组件 `crates/`、`assets/` 与 `api/`

`crates/`、`assets/` 与 `api/` 是唯一允许被三个应用共同引用的共享层。它们的存在是为了**“消除重复定义，同时守住解耦边界”**：只放协议契约、纯计算逻辑、无状态客户端、纯展示/受控 UI 组件与设计令牌样式，**绝不包含**服务端数据库代码、Web 浏览器存储逻辑或 Windows 系统调用。

## 1. 依赖规则与约束

| 规则 | 说明 |
| --- | --- |
| **单向依赖** | `apps/*` → `crates/*`；`crates/*` 永远不得引用 `apps/server` / `apps/web` / `apps/desktop` |
| **最小暴露** | `apps/server` 只引入 `protocol` + `quickadd`（不引入 `client` / `client-core` / `ui`）；`apps/web` 与 `apps/desktop` 按需引入全部五个 crate |
| **目标无关** | `protocol`、`quickadd` 与 `client-core` 为纯计算 crate，零 IO，可在 native 与 `wasm32-unknown-unknown` 上无缝编译 |
| **轻依赖** | 为控制前端 WASM 体积，`protocol`、`quickadd` 与 `client-core` 禁止引入 `regex`、`tokio`、`sqlx`、`leptos`、`tauri`、`reqwest`、`rusqlite` 等重依赖 |
| **独立版本** | `crates/` 自身作为一个测试用工作区（可独立跑 `cargo test`），各应用通过相对路径 `../../crates/...` 或 `../../../crates/...` 引用 |

## 2. 完整文件树

```text
api/
├── openapi.json                   # 由 odot-server openapi 导出，供契约测试比对
└── CHANGELOG.md                   # 协议演进记录

assets/
├── icons/                         # Lucide 线框 SVG + 唯一主应用图标 app-icon.svg + scripts/generate-icons.py 统一导出的 app/（Web/iOS/Desktop 共用）
└── styles/
    ├── tokens.css                 # 设计令牌与尺度变量（:root Web/Win 主窗 100% 共享 iOS-16 视觉，Win 主窗原生等比缩放 / .density-compact 灵动岛毛玻璃）
    └── components.css             # crates/ui 组件、统一页面壳/底栏/列表分隔线及共享表单/卡片/子页头/完成态样式

crates/
├── Cargo.toml                     # 公共库工作区（供单测、wasm 检查与依赖继承）
├── README.md                      # 公共组件规范与变更流程
├── THIRD_PARTY_NOTICES.md         # Lucide 图标（ISC 许可）声明
├── protocol/                      # 包名 protocol（feature: "openapi"；含 routes / NotificationPayload）
├── quickadd/                      # 包名 quickadd（零正则中英文词法解析 + submit 提交策略）
├── client/                        # 包名 client（features: "native" / "wasm"）
├── client-core/                   # 包名 client-core（跨端动作 action、统一撤销重做 history、日历 calendar、同步 sync、首页视图模型 views、通知与深链决策 notification）
└── ui/                            # 包名 ui（Leptos 受控组件 + 统一页面视图 HomeView/CollectionView/BottomDock + 共享表单模型 forms::ItemFormDraft + 快捷键 shortcuts + Backend trait）
    └── src/
        ├── lib.rs
        ├── backend.rs             # trait Backend / UiError
        ├── forms.rs               # ItemFormDraft / parse_tags / reminder_option_from_item
        ├── format.rs              # 日期/时间/日程格式化
        ├── icons.rs               # 统一 Lucide SVG 图标组件
        ├── shortcuts.rs           # 跨端键盘快捷键解析器（IME 保护、文本编辑保留、长按防重）
        └── components/
            ├── bottom_dock.rs     # <BottomDock/> / <ToastPill/>（双端统一底栏与轻提示）
            ├── button.rs
            ├── card.rs
            ├── checkbox.rs
            ├── collection_view.rs # <CollectionView/>（双端统一完成/全部/回收站列表页）
            ├── conn_dot.rs
            ├── home_view.rs       # <HomeView/>（双端统一首页：顶栏、快速添加、待办/今天/明天分组与排序、入口卡片）
            ├── inline_calendar.rs
            ├── item_form.rs       # <ItemFormView/>（Web 与 Win 共用的完整新建/编辑表单）
            ├── item_list.rs       # <ItemListView/>（双端统一列表与同日分隔线，支持 Web 左滑/桌面悬停删除插槽）
            ├── item_row.rs        # <ItemRow/>
            ├── login_card.rs      # <LoginCard/>（支持可选服务器地址、设备名、公共设备选项）
            ├── quick_add.rs       # <QuickAddBar/>
            ├── schedule_card.rs   # <ScheduleCard/>（类型/日期/时间/提醒统一卡片）
            ├── segmented.rs       # <SegmentedControl/>
            ├── subpage_header.rs  # <SubpageHeader/> / <EntryCard/> / <TrashList/>
            ├── switch.rs          # <ToggleSwitch/>
            └── time_wheel.rs      # <IosTimeWheel/>
```

## 3. 核心抽象：`ui::Backend`

为了让 `apps/web` 和 `apps/desktop` 共用同一套业务组件，而又不把 HTTP 或 Tauri IPC 写死进 UI 组件，定义一个窄接口：

```rust
// crates/ui/src/backend.rs
#[async_trait(?Send)]
pub trait Backend: Clone + 'static {
    async fn create_item(&self, input: NewItem) -> Result<Item, UiError>;
    async fn quick_create(&self, text: String) -> Result<Item, UiError>;
    async fn patch_item(&self, id: ItemId, patch: PatchItem, version: u32) -> Result<Item, UiError>;
    async fn complete_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn reopen_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn delete_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn restore_item(&self, id: ItemId) -> Result<Item, UiError>;
    async fn move_item(&self, id: ItemId, target: MoveTarget) -> Result<Item, UiError>;
}
```

- **Web 端实现**（`apps/web/app/src/backend.rs`）：调用 `client` 直接发 HTTPS 请求。
- **桌面端实现**（`apps/desktop/ui/src/backend.rs`）：调用 Tauri `invoke(...)` 委托给 Rust 核心（核心再按模式走 `client` 或本地库）。
- **组件测试实现**：内存 `MockBackend`，可在不启服务的情况下完整验证 UI 交互。

## 4. `quickadd` 语法规范

支持中文自然语言与轻量符号，且**服务端 `POST /items/quick` 与客户端实时预览调用同一函数**，保证结果 100% 一致：

| 类别 | 支持写法示例 | 解析结果 |
| --- | --- | --- |
| 相对日期 | `今天`、`明天`、`后天`、`大后天`、`3天后` | `Schedule::Date` |
| 星期 | `周五`、`本周五`、`下周一` | `Schedule::Date`（本周已过则顺延下周） |
| 绝对日期 | `12月20日`、`12/20`、`2027-01-05` | `Schedule::Date` |
| 时间点 | `9点`、`上午9点半`、`下午3点`、`14:30` | 升级为 `Schedule::Datetime` |
| 时间区间 | `14:00-15:00`、`下午2点到3点半` | 自动推导 `kind = Event` + `Schedule::TimeRange` |
| 提醒 | `@准时`、`@提前10分钟`、`@提前1小时` | `Trigger::Before` |
| 标签 | `#工作`、`#生活` | `tags` |
| 优先级 | `!高` / `!!!`、`!中` / `!!`、`!低` / `!` | `priority = 3 / 2 / 1` |
| 无日期 | 不含任何日期片段（如 `买牛奶`） | `schedule = None`（进入主页「待办」与浮窗待办队列） |

返回值包含 `spans: Vec<MatchedSpan>`（字节起止位置 + 类别），前端据此渲染淡蓝下划线并允许用户按 `Esc` 放弃本次解析（把原文作为纯标题保存）。

## 5. 防腐蚀检查（`scripts/check-decoupling.sh`）

每次 PR 自动校验：

1. `apps/server/Cargo.toml` 不得出现 `apps/web`、`apps/desktop`、`client`、`client-core`、`ui`。
2. `apps/web/**/Cargo.toml` 不得出现 `apps/server`、`apps/desktop`。
3. `apps/desktop/**/Cargo.toml` 不得出现 `apps/server`、`apps/web`。
4. `crates/**/Cargo.toml` 不得出现任何 `apps/server` / `apps/web` / `apps/desktop`。
5. `odot-server openapi` 输出与 `api/openapi.json` diff 为空。
