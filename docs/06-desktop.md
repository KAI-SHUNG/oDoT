# 06 · apps/desktop 设计（跨平台灵动岛浮窗 + 托盘静默主体）

`apps/desktop` 是一个**静默常驻系统托盘**的跨平台桌面客户端（支持 **Windows 10/11** 与 **Linux**，既可连接自托管服务端同步，也支持免部署单机本机运行），由两部分组成：

1. **顶部灵动岛（`island`）**：屏幕顶部始终显示一条**极透通润的毛玻璃微胶囊**，遵循“**未到点不占用注意力、此刻只聚焦该做的事**”原则（无激活事项时自动收窄为极简时钟）；按下全局快捷键 **`Alt+/`** 时，以灵动岛风格的弹性过渡动画平滑扩展为圆角弧度一致的矩形，光标直接进入顶部输入框，下方仅列出**「当前」激活定时项与「待办」无时间队列**（**无任何多余按钮**），全程键盘完成添加、完成、调序、撤销/重做与 `Esc` 收折。
2. **托盘静默主体（`main`）**：应用全程在系统托盘静默运行，**平时不显示主体窗口**；仅在按下第二个全局快捷键（默认 **`Alt+Shift+/`**）或点击托盘时才显示主体，界面参考手机端卡片布局（见 [08-ui-design §3.3](08-ui-design.md)），承载“待办 / 今天 / 明天 / 完成 / 全部 / 回收站 / 完整新建编辑 / 设置”。

联机模式下它与网页端完全独立，只通过 `/api/v1` 与服务端通信；与网页端共享的只有 `crates` 中的协议、客户端核心与 UI 组件。同时作为桌面通知通道接收服务端推送并弹出系统原生通知（Windows WinRT Toast / Linux D-Bus）；单机模式下由本机 SQLite 存储与本地提醒调度器独立驱动。

## 1. 进程内架构

```mermaid
flowchart LR
  subgraph Core["Rust 核心（src-tauri）"]
    API["core::api<br/>client + 令牌"]
    CRED["core::credential<br/>Windows 凭据管理器"]
    SYNC["core::sync + sse<br/>增量同步 / 事件流"]
    STORE["core::store<br/>内存条目 + rev + 撤销/重做栈"]
    CACHE["core::cache<br/>本地快照 SQLite"]
    ISL["island::controller<br/>灵动岛状态机与窗口几何"]
    FS["island::watcher<br/>全屏检测（可选）"]
    HK["hotkeys<br/>全局快捷键 Alt+/ · Alt+Shift+/"]
    TOAST["notify::toast<br/>WinRT Toast"]
    TRAY["tray<br/>静默托盘"]
  end
  subgraph UI["WebView2（ui，Leptos + ui）"]
    V1["灵动岛视图（island）"]
    V2["主体视图（main，参考手机端）"]
  end
  SERVER[("odot-server")]

  UI -- "invoke 命令" --> Core
  Core -- "emit 事件" --> UI
  API <--> SERVER
  SYNC <--> SERVER
  SYNC --> STORE --> CACHE
  SYNC --> TOAST
  FS --> ISL
  HK --> ISL
  HK --> TRAY
  TRAY --> ISL
```

**职责划分**：

- **Rust 核心**拥有一切“有副作用”的能力：网络、令牌、SSE、缓存、操作撤销/重做编排、窗口显隐与尺寸控制、全屏检测、全局快捷键、Toast、系统托盘。
- **WebView 前端**只负责渲染与交互，通过 Tauri `invoke` 调用核心暴露的命令；它**不直接持有令牌、不直接访问网络**（`tauri.conf.json` 的 CSP 禁止外部 `connect-src`）。
- 前端复用 `ui` 组件，通过实现 `ui::Backend` trait 的 `TauriBackend`（底层是 `invoke`）获取数据——与网页端的 `HttpBackend` 对称。

## 2. 窗口清单

| 标签 | 用途 | 关键属性 |
| --- | --- | --- |
| `island` | 顶部灵动岛（胶囊 ⇄ 展开矩形） | `transparent: true`、`decorations: false`、`alwaysOnTop: true`、`skipTaskbar: true`、`shadow: false`、`resizable: false`、`focus: false`；**启动后始终显示**于屏幕顶部居中；收起态 `268 × 30`（逻辑像素），展开态 `384 × 自适应`（≤ 工作区 65%） |
| `main` | 托盘静默主体（紧凑窄竖版微透明窗口，保持原有单栏卡片布局） | 默认**隐藏**（不出现在任务栏，仅静默驻留托盘）；`minimizable: false`、`maximizable: false`（隐藏最小化与最大化按钮，仅保留关闭按钮回收到托盘）；紧凑窄竖版默认 `367 × 607`（最小 `320 × 400`，可自由缩放并记忆尺寸），默认出现在主屏**右侧偏下**工作区且轻度微透明（~95.5% 不透明）、隐藏滚动条、5 条以上事项免滚动；按第二快捷键或点托盘显示，点关闭按钮仅隐藏回托盘；首次未登录时自动弹出显示登录页 |

## 3. 顶部灵动岛行为与形变动画

### 3.1 灵动岛状态机

```mermaid
stateDiagram-v2
  [*] --> Collapsed
  Collapsed --> Expanded: 全局快捷键 Alt+/ 或点击胶囊（记录原前台窗口 → 扩宿主窗口 → 弹性展开 → 聚焦输入框）
  Expanded --> Collapsed: Esc / 再按 Alt+/（弹性收折 → 缩回胶囊 → 归还原前台窗口焦点）
  Expanded --> Collapsed: 点击外部 / 窗口失焦（弹性收折 → 缩回胶囊，不抢回焦点）
  Collapsed --> FullscreenHidden: 前台进入全屏且开启 hide_on_fullscreen
  FullscreenHidden --> Collapsed: 退出全屏
```

| 状态 | 可见 | 置顶 | 原生窗口区域 | 拥有焦点 | 内容 |
| --- | :---: | :---: | --- | :---: | --- |
| `Collapsed`（胶囊条） | ✓（始终） | ✓ | 贴合胶囊矩形（有内容 `268 × 30`；无内容收窄为极简时钟 `96 × 30`，其余区域绝不吞点击） | ✗（`WS_EX_NOACTIVATE`） | 状态点 + 时间 `HH:mm`（有内容时再显示分隔符 + 焦点标题 + 可行动计数；定时待办逾期不拼 `逾期：` 前缀，1 小时内绿色温和提示，满 1 小时升级红色警示；无内容时仅显示时钟，不展示“今明已清空”；后续计划将分隔符 `·` 演进为日出日落等状态指示） |
| `Expanded`（展开矩形） | ✓ | ✓ | 展开包络矩形（`384 × h` + 阴影留白） | ✓（自动聚焦输入框） | **仅**顶部输入框 + 「当前」（仅激活的 Timed，未到点及稍后提醒中隐藏）+ 「待办」（无时间 Untimed 队列，不显示时间），**零多余按钮** |
| `FullscreenHidden` | ✗ | — | — | ✗ | 仅在开启全屏避让且前台为全屏游戏/视频时生效 |

- **严格极简与即时行动约束（硬性设计红线）**：
  - 浮窗遵循“只在意此刻可立即行动的事情”：有明确时间条件（Timed）的事项在未到达时间点或提醒时间前、以及用户触发稍后提醒（Snooze）期间**不显示在浮窗**；到达激活窗口后**优先覆盖** Untimed 显示；无激活 Timed 时按顺序显示第 1 条 Untimed（不显示时间）；两者均为空时收窄为极简时钟胶囊，不显示“今明已清空”。
  - 展开后的灵动岛内**只包含**：最上方 1 个输入框（无时间词默认创建 Untimed；仅日期待办自动归入 `09:00`/`15:00`/`20:00` 未到达最早时段）+ 下方「当前」激活定时项（无则隐藏区块）与「待办」无时间队列（按创建顺序，支持键盘 `Alt+↑/↓/Home/End` 与拖拽调整顺序）。
  - **禁止在灵动岛内放置任何其他按钮**：不允许出现“全部”“完成”“设置”“图钉”“锁定”“打开网页”“关闭 ×”等按钮；位置锁定等配置收口在托盘菜单与主体设置页。
- **失焦即收折与焦点归还（区分触发来源）**：
  - **点击外部 / 窗口失焦（`WM_ACTIVATE(WA_INACTIVE)`）**：灵动岛立即平滑收折回顶部胶囊，**不调用** `SetForegroundWindow(prev)`，避免抢走用户刚刚点击的目标窗口焦点（仅在灵动岛已获得焦点后启用失焦监听，且中文输入法 `isComposing` 期间不误触）。
  - **按键退出（`Esc` 或再按 `Alt+/`）**：收折回胶囊后，若前台仍是灵动岛，则调用 `SetForegroundWindow(prev)` 将焦点归还给展开前记录的原工作窗口，做到“按 `Alt+/` → 记一笔或勾完 → `Esc`”无缝衔接。

状态机实现为**纯逻辑**（`island/state_machine.rs`：`(Config, IslandState, Input) → (IslandState, Vec<Effect>)`），与 Win32 调用分离，便于单元测试。

### 3.2 灵动岛平滑形变（零掉帧方案）

Win32 逐帧 `SetWindowPos` 改窗口大小在 WebView2 上极易撕裂掉帧，因此采用**“一次扩缩宿主 + CSS 弹性形变”**：

- **视觉曲线**：胶囊（`268 × 30`，`border-radius: 15px`）⇄ 圆角矩形（`384 × auto`，`border-radius: 22px`，弧度观感连贯），过渡曲线 `width / height 310ms cubic-bezier(.22, 1.12, .36, 1)`、`border-radius 280ms cubic-bezier(.22, 1, .36, 1)`；胶囊文字快速淡出（150ms），展开内容微延迟淡入上浮（200ms delay 70ms）；`prefers-reduced-motion` 时关闭弹性形变直接切换。
- **展开顺序**：
  1. 核心一次性把透明宿主窗口设为展开尺寸（居中对齐当前胶囊中心，预留外阴影边距）；
  2. 核心 `ShowWindow` + `set_focus()`，emit `island://expand`；
  3. 前端下一帧切换为 `.expanded` 类并写入测量高度，触发 CSS 弹性形变，同时光标立即进入顶部输入框。
- **收折顺序**：
  1. 触发源为 `Esc` / 再按 `Alt+/` 或**点击外部失焦**（`WM_ACTIVATE(WA_INACTIVE)`），核心 emit `island://collapse`；
  2. 前端切换为 `.collapsed` 类，胶囊平滑缩回 `268 × 30`、`radius: 15px`；
  3. `transitionend` 触发 `invoke("island_collapsed")` → 核心一次性将原生宿主窗口缩回胶囊矩形（若为按键退出则归还原前台焦点；若为点击外部失焦则保留新点击窗口的焦点）。

### 3.3 位置、锁定与多显示器

- **默认位置**：主显示器工作区顶部居中（`offset_x = 0`，`top = 4px` 逻辑像素），胶囊高 `30px`，正好落在大多数最大化窗口标题栏的中间空白区，**不挡正文、不挡标签、不挡右上角关闭按钮**。
- **位置锁定（`position_locked`）**：默认 `true`（在托盘菜单或主体设置页切换）。锁定后不可拖动，防止误碰；解锁后在胶囊态可沿顶部水平拖动，距屏幕居中 `< 24px` 时自动吸附居中，位置以相对居中偏移 `offset_x`（逻辑像素）+ `monitor` 持久化。
- **多显示器与 DPI**：显示器选择支持 `primary`（默认）/ `cursor`（按 `Alt+/` 时跟随光标所在屏展开）/ 指定显示器名；几何计算集中在 `island/geometry.rs`（纯函数，物理像素输出，单元测试覆盖 100%/125%/150%/200% DPI 与显示器变更回退）。

## 4. 主体窗口（托盘静默运行，参考手机端）

- **静默驻留**：应用开机自启或手动启动后，**不弹出主体窗口**、不在任务栏占位，只显示系统托盘图标与顶部灵动岛胶囊。
- **按需唤出**：按下第二个全局快捷键（默认 **`Alt+Shift+/`**）或左键单击托盘图标，才显示/隐藏主体窗口；点击窗口关闭按钮（`×`）仅隐藏回托盘，不退出应用。
- **界面布局（参考手机端，见 [08-ui-design §3.3](08-ui-design.md)）**：
  - 紧凑窄竖版桌面窗口（默认 `367 × 607`，最小 `320 × 400`，默认右下偏置、轻度微透明、隐藏滚动条、舒适紧凑字号与统一圆角，5 条以上事项免滚动），内部保持原有单栏卡片布局不变：
    - 顶栏（卡片外）：`oDoT` 标题 + `[⚙ 设置]` `[退出]`；
    - 第一张卡片：`待办`（无时间待办排序队列 + 同步状态点）+ 细分隔线 + `今天`（含逾期）+ 细分隔线 + `明天`（空区块显示“无”）；
    - 下方入口卡片：`完成`（带计数 `›`）、`全部`（带计数 `›`）、`回收站`；
    - 底部固定栏：`⊕ 新提醒事项`（打开与移动端一致的单页平铺新建/编辑表单，不嵌套二级“详细信息”页）与撤销/重做按钮。
  - **设置页内置于主体窗口**：管理运行模式（单机/连接服务器、本地备份导入导出与迁移上云）、全局快捷键录制、灵动岛位置锁定/通透度/白蒙版/全屏自动避让、主题（跟随系统/浅色/深色）、通知与开机自启、版本与更新。

## 5. 快捷键（全键盘操作）

### 5.1 全局快捷键（`tauri-plugin-global-shortcut`）

| 默认快捷键 | 动作 | 说明 |
| --- | --- | --- |
| `Alt+/` | 展开 ⇄ 收起顶部灵动岛 | 纯原生 `RegisterHotKey`（不安装 `WH_KEYBOARD_LL` 钩子，避免与 PowerToys 键位映射冲突；Windows 中文输入法占用 `Win+/` 故默认 `Alt+/`，设置页可自由改绑） |
| `Alt+Shift+/` | 显示 ⇄ 隐藏主体窗口 | 静默托盘运行期间唯一唤出主体窗口的快捷键（也可从托盘打开） |

- 设置页提供“按下组合键”录制控件；若 `Alt+/` 或 `Alt+Shift+/` 在个别系统/软件下被占用，注册失败时弹出红色冲突提示并保留旧值，允许任意改绑（如 `Ctrl+Alt+/`）或单独禁用。

### 5.2 灵动岛内快捷键（`Expanded` 状态）

焦点分两区：**输入框**（展开即默认聚焦）与**当前 / 待办列表**。

| 区域 | 按键 | 动作 |
| --- | --- | --- |
| 输入框 | `Enter` | 经 `quickadd` 解析日期/时间并保存（不含时间词默认创建无时间待办；仅日期待办归入默认时段），清空输入框并**保持聚焦**便于连续录入 |
| 输入框 | `Ctrl+Z` / `Ctrl+Y` | 输入框有草稿时走原生文本撤销/重做；输入框为空时触发待办操作撤销/重做 |
| 输入框 | `↓` / `Tab` | 光标进入当前/待办列表并选中第一项 |
| 列表（光标选中态） | `↑` / `↓` / `Home` / `End` | 移动选中项；在第一项按 `↑`（或 `Shift+Tab`）回到输入框 |
| 列表（无时间待办选中态） | `Alt+↑` / `Alt+↓` / `Alt+Home` / `Alt+End` | 上移 / 下移 / 置顶 / 沉底调整无时间待办顺序（亦支持拖拽，均可 `Ctrl+Z` 撤销） |
| 列表（光标选中态） | `Space` | 完成 / 取消完成当前选中项（乐观更新 + 压入撤销栈） |
| 列表（光标选中态） | `Enter` | 行内编辑标题（`Enter` 保存并压入撤销栈、`Esc` 取消） |
| 列表（光标选中态） | `Delete` | 软删除当前选中项（压入撤销栈） |
| 列表（光标选中态） | **`Ctrl+Z`** | **撤销**最近一次待办操作（新增 / 完成 / 恢复 / 改标题 / 删除） |
| 列表（光标选中态） | **`Ctrl+Y`** / `Ctrl+Shift+Z` | **重做**已撤销的待办操作 |
| 列表（光标选中态） | 任意可打印字符 | 自动跳回顶部输入框并开始输入（type-to-add） |
| 通用 | `Esc` / 点击外部失焦 | **收折回胶囊**：`Esc` 遵循分层退出（先取消行内编辑，再收折并归还原窗口焦点）；**点击灵动岛外部区域或窗口失焦时立即收折回胶囊**（不抢走新点击窗口的焦点，草稿保留，不退出程序） |

- **输入法兼容**：`keydown` 中 `isComposing == true`（或 `keyCode == 229`）时直接放行 `Enter` / `Esc` / `Space` 给中文输入法上屏或取消组字。
- **纯函数按键映射**：所有按键到意图的映射写在 `ui/src/keymap.rs`（`(FocusZone, KeyChord, HasDraft, Composing) → Option<IslandIntent>`），完整单元测试覆盖；视图层只分发 Intent。
- **撤销/重做栈**：由核心 `core/store.rs`（或 `core/history.rs`）维护可逆操作栈（上限 50 步），灵动岛与主体窗口共享同一套撤销/重做历史。

## 6. 通透毛玻璃视觉规范

| 项 | 方案 |
| --- | --- |
| 窗口透明 | `transparent: true`，`html, body { background: transparent }`（固定使用全透明大圆角画布，已移除原生 8px 亚克力/Mica 材质） |
| 通透毛玻璃材质 | 全透明大圆角画布 + 极通透纵向渐变底色（`linear-gradient(180deg, rgba(..., alpha+0.06), rgba(..., alpha-0.08))`），默认 `glass_alpha = 0.64`（范围 `0.32–0.76`），呈现通润轻盈的液态玻璃质感 |
| 白色半透明隔色蒙版 | 在底层通透渐变与内容之间**额外叠加一层白色半透明蒙版**（`--glass-veil`，默认 `glass_veil_alpha = 0.20`，通过伪元素覆盖整块灵动岛），用于轻微隔离背后窗口/壁纸的高饱和色块与杂色，在保持通透质感的同时让底面更干净柔和 |
| 边缘折射高光 | 顶部 1px 亮折射边（浅色 `rgba(255,255,255,0.78)` / 深色 `rgba(255,255,255,0.26)`）+ 1px 柔雾环边 + 柔和多层外阴影（在 WebView 内绘制，关闭系统原生阴影防灰框） |
| 通透下的文字清晰度 | 使用专用高对比度玻璃文字色（`--glass-text-*`）+ 极轻同色系保护光晕（浅色 `0 1px 6px rgba(255,255,255,0.65)` / 深色 `0 1px 6px rgba(0,0,0,0.55)`），在通透玻璃下跨明暗背景依然清晰；禁用 `--text-muted` |
| 圆角弧度一致性 | 胶囊态高 `30px`、`border-radius: 15px`；展开态宽 `384px`、`border-radius: 22px`，四角弧度与胶囊视觉连贯 |
| 主体窗口视觉 | 与网页/移动端完全共享 `tokens.css` 与 `ui` 组件，支持跟随系统 / 浅色 / 深色三档，并与灵动岛同步切换明暗变量 |

## 7. 网络、令牌与同步

| 能力 | 实现 |
| --- | --- |
| 服务器地址 | 首次运行自动打开主体窗口登录页填写（如 `https://api.todo.example.com`），保存在本地设置 |
| 登录 | `POST /auth/login`，`device.kind = "win"`，设备名默认取计算机名 |
| 令牌保存 | `keyring` → Windows 凭据管理器（服务名 `oDoT`，账户名为服务器源），不写入任何文件 |
| 注册桌面通道 | 登录成功后 `POST /channels { "type": "desktop", "name": "<计算机名>" }`，服务端按会话幂等返回同一通道 |
| 实时 | `reqwest-eventsource` 连接 `GET /events`（带 Authorization 头）；指数退避重连；系统从睡眠恢复或网络变化时立即重连 |
| 同步 | 收到 `changed` → `GET /sync?since=rev` → 更新内存 Store → 向 `island` 与 `main` 同步 emit `store://delta` |
| 本地缓存 | `%LOCALAPPDATA%\oDoT\cache.db`（rusqlite）保存条目快照与 `rev`；启动先显示缓存再同步 |
| 离线 | 只读显示缓存，胶囊状态点变琥珀色；v1 离线时禁用写入并提示，v2 引入本地写队列（outbox） |
| 401 / `session_revoked` | 删除凭据，弹出主体窗口登录页，托盘图标显示警告 |

## 8. 桌面通知

```mermaid
sequenceDiagram
  participant S as odot-server
  participant C as Win 核心
  participant T as Windows Toast
  S-)C: SSE notification {id, item_id, title, body, actions}
  C->>T: 显示 Toast（标题、正文、按钮：完成 / 10 分钟后）
  C->>S: POST /notifications/{id}/ack {action:"shown"}
  alt 点击“完成”
    T->>C: 激活回调 action=complete
    C->>S: POST /items/{item_id}/complete
  else 点击“10 分钟后”
    T->>C: action=snooze
    C->>S: POST /notifications/{id}/snooze {minutes:10}
  else 点击 Toast 本体
    T->>C: action=open
    C->>C: 显示主体窗口并定位到该条目
  end
```

- 使用 Windows 官方 WinRT API（`windows` crate `Windows.UI.Notifications.ToastNotificationManager`）构建带按钮的交互式 Toast；启动时调用 `SetCurrentProcessExplicitAppUserModelID("com.odot.win")` 并写入 `HKCU\Software\Classes\AppUserModelId\com.odot.win` 显示名，确保开发态与安装版均在 Windows 操作中心正确展示名称。
- 遵循 Windows“专注助手/勿扰”设置（由系统处理）。
- 离线期间的通知：服务端保留 `desktop_offline_ttl_hours`（默认 12h）并在完成/删除时立即作废队列投递；同一条目在离线期间积压的多条提醒在开机/重连时只保留最新 1 条做一次提醒。
- 本地防御与必回 `ack`：收到 `notification` 时核对本地 `MemoryStore`（已完成/已删除不弹窗）、同一条目在刚开机/重连窗口内最多弹窗一次、并对已展示过或被抑制的通知统一回传 `ack(dismissed)` 终止服务端重推。

## 9. 静默托盘、自启与单实例

| 能力 | 实现 |
| --- | --- |
| 托盘图标 | 静默常驻；左键单击切换主体窗口显隐；有逾期项时图标右下角加红/蓝提示点；悬停提示“oDoT · 今天 3 项待办” |
| 托盘菜单 | 展开 / 收起灵动岛 / 显示 / 隐藏主体 / ✓锁定灵动岛位置 / ✓全屏时隐藏灵动岛 / 设置… / 打开网页版 / 退出 oDoT |
| 开机自启 | 写入每用户注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\oDoT`（`"<exe>" --silent`，默认开启，随设置页开关实时同步，无需管理员权限） |
| 单实例 | Win32 命名互斥体 `Local\oDoT.Win.SingleInstance`：重复启动时自动唤出已有主窗口并安全退出新进程 |
| 自动更新 | `tauri-plugin-updater`（可选），更新源可配置为自建地址或 GitHub Releases |

## 10. IPC 命令与事件

### 10.1 命令（前端 → 核心）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| `auth_status` | — | `{ logged_in, server_url, device_name }` |
| `auth_login` | `{ server_url, password, device_name }` | `Result<SessionInfo>` |
| `auth_logout` | — | — |
| `store_snapshot` | `{ view }` | `{ items, rev, today, conn, can_undo, can_redo }` |
| `item_create` | `NewItem` | `Item` |
| `item_quick` | `{ text, default_today }` | `Item` |
| `item_update` | `{ id, patch, version }` | `Item` |
| `item_complete` / `item_reopen` / `item_delete` / `item_restore` | `{ id }` | `Item` |
| `item_move` | `{ id, after_id?, before_id? }` | `Item` |
| `history_undo` / `history_redo` | — | `{ applied, summary }` |
| `local_settings_get` / `local_settings_set` | `LocalSettings` | — |
| `hotkey_record_test` | `{ accelerator, for_action? }` | `Result<{ normalized }>`（校验语法、本应用内自冲突、系统级热键冲突检测） |
| `island_expand` / `island_collapse` | — | 展开或触发灵动岛收折 |
| `island_collapsed` | — | 前端收折动画结束回调（核心缩回胶囊宿主窗口并归还焦点） |
| `island_drag_move` / `island_drag_end` | `{ offset_x }` | 拖动中实时预览与松手持久化的吸附后 `{ offset_x }`（核心 `geometry.rs` 计算） |
| `main_toggle` / `main_open_settings` | — | 切换主体显隐或直接打开主体设置页 |
| `open_web` | `{ path }` | 用默认浏览器打开 `web_base_url + path` |

### 10.2 事件（核心 → 前端）

`store://snapshot`、`store://delta`、`conn://status`、`island://expand`、`island://collapse`、`nav://item`、`auth://expired`。

### 10.3 权限（capabilities）

- `island.json` / `main.json` 只授予本应用自定义命令与必要的 `core:window` 权限（拖动、隐藏）。
- 不向 WebView 暴露 `fs`、`shell`、`http` 插件；前端 CSP：`default-src 'self'; connect-src ipc: http://ipc.localhost; script-src 'self' 'wasm-unsafe-eval'`。

## 11. 本地设置

`%APPDATA%\oDoT\settings.toml`（不含任何密钥）：

```toml
server_url = "https://api.todo.example.com"   # 可配置域名/IP 及自定义端口，如 http://127.0.0.1:8080
web_base_url = "https://todo.example.com"     # 可选，留空则回退 server_url
device_id = "0193f5c2-7a1e-7c4b-9d0e-1f2a3b4c5d6e" # 首次启动自动生成的设备唯一 UUID，用于桌面通知通道防重与重登绑定
device_name = "WORK-PC"
theme = "system"              # system | light | dark

[island]
monitor = "primary"           # primary | cursor | 显示器名
top_margin = 8                # 距工作区顶边偏移（逻辑像素）
offset_x = 0                  # 距顶部居中的水平偏移（逻辑像素）
position_locked = true        # 锁定位置，防误拖；解锁后按住胶囊左右拖动，靠近居中 ±24px 自动吸附
collapsed_width = 268
collapsed_height = 30
expanded_width = 384
expanded_max_height_ratio = 0.65
glass_alpha = 0.64            # 大圆角通透玻璃基准不透明度（0.32–0.76）
glass_veil_alpha = 0.20       # 额外白色半透明隔色蒙版强度
backdrop = "none"             # 固定使用全透明大圆角画布（已移除 8px 原生毛玻璃选项）
hide_on_fullscreen = true     # 全屏游戏/视频时临时避让

[main_window]
width = 367
height = 607

[hotkeys]                     # 全局快捷键；空字符串 = 不注册
island_toggle = "Alt+/"
main_toggle = "Alt+Shift+/"

[notify]
toast = true
sound = true

[startup]
autostart = true
```

## 12. 文件树

```text
apps/desktop/
├── Cargo.toml                     # 独立工作区：members = ["ipc-types", "src-tauri", "ui"]
├── Cargo.lock
├── README.md
│
├── ipc-types/                     # —— Native / WASM 共用纯 IPC 类型（零 Tauri/Win32/DOM 依赖）——
│   ├── Cargo.toml
│   └── src/lib.rs                 # LocalSettings/IslandSettings、StoreSnapshot/StoreDelta、命令参数/事件名、compute_island_glass_vars
│
├── src-tauri/                     # —— Rust 核心（native）——
│   ├── Cargo.toml
│   ├── build.rs                   # tauri_build::build()
│   ├── tauri.conf.json            # 应用标识、island/main 窗口定义、CSP、引用 ../../../assets/icons/app/ 统一图标
│   ├── capabilities/
│   │   ├── island.json
│   │   └── main.json
│   └── src/
│       ├── main.rs                # 桌面入口；调用 lib::run()
│       ├── lib.rs                 # Builder：插件、setup、命令注册
│       ├── state.rs               # AppState：薄组合入口（编排 SettingsService/SessionService/ItemService/SyncService/IslandController）
│       ├── settings.rs            # 本地设置 TOML 读写、URL 校验（复用 client::normalize_*）
│       ├── settings_service.rs    # 串行设置服务：校验、热键重绑与写盘失败回滚、窗口尺寸防覆盖持久化
│       ├── windows.rs             # 创建 island / main 窗口（关闭 main 拦截为 hide）
│       ├── tray.rs                # 静默托盘图标、菜单、更新提示与降级兼容
│       ├── hotkeys.rs             # 全局快捷键注册（Alt+/、Alt+Shift+/）与冲突检测
│       ├── autostart.rs           # 开机自启（Windows 注册表 / Linux XDG desktop）
│       ├── single_instance.rs     # 单实例互斥与已有主窗口唤起
│       ├── platform/              # 平台适配（Linux wlr-layer-shell 等）
│       ├── commands/
│       │   ├── mod.rs
│       │   ├── auth.rs
│       │   ├── items.rs           # CRUD + history_undo / history_redo
│       │   ├── settings.rs
│       │   └── island.rs          # 展开/收折、吸附、主体切换、紧凑宽度联动
│       ├── core/
│       │   ├── mod.rs
│       │   ├── api.rs             # client 封装、错误映射为前端可读信息
│       │   ├── credential.rs      # keyring 读写
│       │   ├── error.rs           # CoreError → IpcError 映射
│       │   ├── store.rs           # 内存条目 + rev + 共享 client-core 撤销/重做栈，增量携带 history flags
│       │   ├── session.rs         # SessionService：统一启动、切服、登录、退出、401 失效与通道/去重重置
│       │   ├── items.rs           # ItemService：事项 CRUD、quickadd、历史执行与按行持久化
│       │   ├── local_store.rs     # 单机本地 SQLite 库（事项、提醒、JSON 备份导入导出、迁移上云）
│       │   ├── local_scheduler.rs # 单机模式本机提醒调度器
│       │   ├── cache.rs           # rusqlite 按行快照与分库通知去重
│       │   ├── sync.rs            # 全量/增量同步协调
│       │   ├── sse.rs             # 事件流、退避重连、睡眠唤醒检测
│       │   └── updater.rs         # manifest.json 更新检查（含 GitHub Releases 回退）
│       ├── island/
│       │   ├── mod.rs             # IslandController：将状态机副作用落到窗口
│       │   ├── state_machine.rs   # 纯逻辑状态机（单测覆盖）
│       │   ├── geometry.rs        # 胶囊/展开包络矩形、居中吸附与 DPI 换算（纯函数，单测覆盖）
│       │   ├── watcher.rs         # 低频全屏检测线程
│       │   ├── win32.rs           # Windows 前台焦点、全屏检测、显示器信息
│       │   └── effects.rs         # 窗口透明与圆角呈现适配
│       └── notify/
│           ├── mod.rs
│           └── toast.rs           # Windows WinRT Toast / Linux D-Bus 交互通知与去重
│
├── ui/                            # —— WebView 前端（wasm32）——
│   ├── Cargo.toml                 # 依赖 desktop-ipc-types、ui、protocol、quickadd、client-core
│   ├── Trunk.toml
│   ├── index.html                 # 单入口，按窗口标签渲染 Island / Main
│   ├── styles/
│   │   ├── island.css             # 通透毛玻璃、灵动岛弹性形变过渡、焦点列表与逾期分级样式
│   │   └── main.css               # 紧凑窄竖版主窗口布局样式
│   └── src/
│       ├── main.rs
│       ├── app.rs                 # 读取当前窗口 label → Island / Main
│       ├── bridge/                # 拆分后的 Tauri 桥接层
│       │   ├── mod.rs             # 统一导出 desktop-ipc-types 与桥接方法
│       │   ├── invoke.rs          # 命令调用与错误传播
│       │   ├── events.rs          # 事件监听与双窗共用 WindowStoreSignals / subscribe_store_events
│       │   ├── theme.rs           # 主题与毛玻璃 CSS 变量应用（复用 compute_island_glass_vars）
│       │   └── window.rs          # 窗口标签、紧凑密度与页面表面属性 DOM 控制
│       ├── backend.rs             # TauriBackend：实现 ui::Backend
│       ├── keymap.rs              # 灵动岛按键 → Intent 纯函数（含 Ctrl+Z/Y、Alt 调序、IME 保护，单测覆盖）
│       ├── island_model.rs        # 即时焦点派生视图模型与无时间待办排序规划
│       └── views/
│           ├── island.rs          # 胶囊视图（含极简时钟）+ 展开态（输入框 + 当前/待办，零多余按钮）
│           └── main/              # 主体窗口（参考手机端）
│               ├── mod.rs         # 路由：首页 / 完成 / 全部 / 回收站 / 新建编辑 / 设置 / 登录
│               ├── home.rs
│               ├── collection.rs
│               ├── item_form.rs
│               ├── login.rs
│               └── settings.rs
│
└── tests/
    └── README.md                  # 手动验收清单（Alt+/ 冲突检测、形变动画、多屏 DPI、全屏避让、托盘静默、通知）
```

## 13. 打包与系统要求

- `cargo tauri build` 产出 Windows NSIS / MSI 与 Linux AppImage / `.deb` / `.rpm`。
- 系统要求：Windows 10 1809+ / Windows 11（含 WebView2 运行时）；主流 Linux 发行版（WebKitGTK 4.1）。
- 安装包体积目标 < 10MB；空闲内存 < 120MB；空闲 CPU ≈ 0%。
- 可选代码签名（减少 SmartScreen 警告）。
