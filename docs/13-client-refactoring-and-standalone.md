# 13 · oDoT 跨端行为、通知与独立运行改造方案

**2026-12-26 · 代码审查与实施建议 · 批次 1–3 及批次 4（C3 / S2）已完成（`refactor` 分支），批次 4 其余项（R1–R3 / B3）与批次 5–6 待实施**

基线为 `c2635e7`（PWA Web Push 提交），包含 iOS PWA 通知、迁移 0003 和 Service Worker。行号按当前文件从 1 开始，范围含首尾。所有源码链接相对于本文件，若行号移动，以旁边的符号名和行为为准。标注“新增”的路径是建议落点，尚无行号。

**第一批应解决的用户问题**是日历不标今天和明天、跨日后列表过期、重做失败丢历史、同步漏项、重开事项不恢复提醒，以及关闭推送后显示错误的成功提示。可以分别修复并补测试，无需等所有模块迁移完成。

| 入口 | 主要结论 | 先读 |
| --- | --- | --- |
| Windows 日历及两端日期 | 月历格缺少文字，列表还会省略日期。时区和刷新是另一条链路 | [日历定位](#calendar) |
| 新通知功能 | 固定载荷、点击目标和通道生命周期，拆开订阅、发送、确认 | [通知](#notify) |
| 客户端重复实现 | 统一事项动作、撤销、快捷键、快速添加及状态转换 | [共享边界](#boundary) · [交互](#actions) |
| 数据正确性 | 分离同步游标和事项版本，统一事务内状态变化 | [同步](#sync) · [服务端](#server) |
| 大类和重复工作 | 缩小 AppState、页面和 IPC 职责，避免每次操作全量复制 | [实现清单](#cleanup) |
| 脱离远程 | 本地库可独立创建和使用，联网同步以后选配 | [独立运行](#local) · [执行与验证](#delivery) |

“现状”依据当前源码。“风险”指特定执行顺序可能触发的结果。本文单列有内存试验支持的结论，其余未做桌面或真机复现。建议的优先级、交互细节、模块名和本地模式均供评审。现行设计见 [docs/01-architecture.md:42-53](../docs/01-architecture.md#L42-L53)，离线写入和导入导出目前列在 [docs/00-requirements.md:55-66](../docs/00-requirements.md#L55-L66)。本文没有变更现有发布范围。

<a id="calendar"></a>
## 1. Windows 的“今天／明天”到底由谁显示

**先区分三个位置。** 如果指日期抽屉里的一格，缺少文字可由共享组件源码直接解释。如果指日期行、事项副标题或跨日后的列表，分别按下表定位。尚无实机截图，不能把所有表现都归为同一个原因。

### C1 · 月历格只画数字，选中态还会覆盖今天 [DONE]

- 双端入口为 [apps/win/ui/src/views/main/item_form.rs:65-80](../apps/win/ui/src/views/main/item_form.rs#L65-L80) 和 [apps/web/app/src/pages/new_item.rs:63-76](../apps/web/app/src/pages/new_item.rs#L63-L76)，均调用 `ItemFormView`。它在 [crates/ui/src/components/item_form.rs:23-33](../crates/ui/src/components/item_form.rs#L23-L33)、[123](../crates/ui/src/components/item_form.rs#L123) 初始化草稿并传入 `today`。
- [crates/ui/src/components/schedule_card.rs:77-87](../crates/ui/src/components/schedule_card.rs#L77-L87)、[104-112](../crates/ui/src/components/schedule_card.rs#L104-L112) 的 `ScheduleCard` 在日期开关开启后用 `format_relative_date` 显示选中日期，再渲染 `InlineCalendar`。上方“日期”行已有相对日期能力。
- [crates/ui/src/components/inline_calendar.rs:102-131](../crates/ui/src/components/inline_calendar.rs#L102-L131) 的月历按钮只输出 `d.day().to_string()`。第 111–117 行用互斥分支判断选中和今天，既不渲染“今天／明天”，也没有明天状态。第 25–38、92–100 行还固定了周日开始。
- [assets/styles/components.css:909-951](../assets/styles/components.css#L909-L951)、[1230-1239](../assets/styles/components.css#L1230-L1239) 只设置今天和选中色。普通格为 42px，Windows 紧凑格为 32px。两端都加载它，见 [apps/win/ui/index.html:7-11](../apps/win/ui/index.html#L7-L11)、[apps/web/app/index.html:24-29](../apps/web/app/index.html#L24-L29)。

**建议修改**　在 `inline_calendar.rs` 增加纯函数 `day_cell(date, selected, today)`，分别计算 `is_selected` 和 `relative_day`。数字保留，今日与次日格显示“今天”“明天”，选中背景与相对标签可同时出现。用 `CivilDate::tomorrow()` 跨月、跨年，不用日号加一。日期按钮提供完整日期、相对日和选中信息，今天加 `aria-current="date"`。紧凑格给第二行文字留出高度，避免压缩数字。月末次日不在当月网格时，建议抽屉提供“今天／明天”快捷选择，点击后切换到对应月份。周起始按 [crates/protocol/src/settings.rs:53-58](../crates/protocol/src/settings.rs#L53-L58) 同步移动表头及网格偏移。

**预期与验收**　固定今天为 2026-12-31。选中 31 日仍能认出今天，点“明天”选中 2027-01-01，表单上方同步显示“明天”。切到别的日期，今天标记仍在。再测 2028-02-28、周一开头、深浅色、Windows 320px 窗宽与 125% 缩放。补到 [crates/ui/src/components/inline_calendar.rs:137-166](../crates/ui/src/components/inline_calendar.rs#L137-L166) 所在测试模块，另做两端渲染检查。

### C2 · 日期行、事项副标题和分组标题 [DONE]

| 当前入口 | 现状与改法 | 预期效果 |
| --- | --- | --- |
| [crates/ui/src/format.rs:5-20](../crates/ui/src/format.rs#L5-L20)、[30-68](../crates/ui/src/format.rs#L30-L68)、[95-118](../crates/ui/src/format.rs#L95-L118) | `format_relative_date` 已支持相对日。`format_schedule` 对当天时间点、时间段只显示时刻，同月日期范围只显示数字。引入明确的显示场景参数，更新已有时间段测试 | 未分组列表显示“今天 09:00”“明天 09:00”。已明确分组的紧凑行可只保留时间。跨日范围注明结束日 |
| [crates/ui/src/components/item_row.rs:23-32](../crates/ui/src/components/item_row.rs#L23-L32)、[115-126](../crates/ui/src/components/item_row.rs#L115-L126)、[apps/win/ui/src/components/island_list.rs:37-49](../apps/win/ui/src/components/island_list.rs#L37-L49)、[crates/ui/src/components/subpage_header.rs:75-87](../crates/ui/src/components/subpage_header.rs#L75-L87) | 共用同一格式器，调用方传入场景。不在 Windows 端再写一套中文规则 | 主窗、回收站和灵动岛的省略规则有明确依据 |
| [apps/win/ui/src/views/main/home.rs:75-111](../apps/win/ui/src/views/main/home.rs#L75-L111)、[apps/win/ui/src/views/island.rs:212-229](../apps/win/ui/src/views/island.rs#L212-L229)、[apps/web/app/src/pages/list.rs:84-137](../apps/web/app/src/pages/list.rs#L84-L137) | 三处源码已写入“今天／明天”标题。若标题本身看不见，检查实际构建版本、DOM 和 [assets/styles/components.css:258-287](../assets/styles/components.css#L258-L287) 的布局、主题与可见范围 | 复现时能区分缺少节点、标签被裁切、分组为空和分组日期错误。避免重复添加标题 |

### C3 · 同一日期算法也会得到不同的“今天” [DONE]

1. **Windows 数据源。** [apps/win/src-tauri/src/core/store.rs:43-64](../apps/win/src-tauri/src/core/store.rs#L43-L64)、[79-85](../apps/win/src-tauri/src/core/store.rs#L79-L85)、[129-152](../apps/win/src-tauri/src/core/store.rs#L129-L152) 在本地系统时区生成日期。`set_tz` 在当前生产调用中未见接入。[apps/win/src-tauri/src/core/api.rs:15-51](../apps/win/src-tauri/src/core/api.rs#L15-L51) 缺少设置查询，[apps/win/src-tauri/src/core/sync.rs:228-230](../apps/win/src-tauri/src/core/sync.rs#L228-L230) 收到设置变化只同步事项。复用 [crates/client/src/settings.rs:10-18](../crates/client/src/settings.rs#L10-L18) 取设置，登录、恢复、设置变化时更新业务时区并广播。
2. **Windows 跨日。** [apps/win/ui/src/views/main/mod.rs:40-46](../apps/win/ui/src/views/main/mod.rs#L40-L46)、[59-98](../apps/win/ui/src/views/main/mod.rs#L59-L98) 和 [apps/win/ui/src/views/island.rs:20-29](../apps/win/ui/src/views/island.rs#L20-L29)、[46-76](../apps/win/ui/src/views/island.rs#L46-L76)、[98-108](../apps/win/ui/src/views/island.rs#L98-L108) 主要在完整快照设置日期。灵动岛的时钟定时器只更新时分。日期变化时独立通知两个窗口，窗口恢复、机器唤醒、时区改变时立即校准，不依赖收到事项。
3. **Web 跨日。** [apps/web/app/src/store.rs:107-123](../apps/web/app/src/store.rs#L107-L123) 设置更新只写时区，快照还原旧 `today`。[apps/web/app/src/sync.rs:95-115](../apps/web/app/src/sync.rs#L95-L115)、[196-225](../apps/web/app/src/sync.rs#L196-L225)、[320-326](../apps/web/app/src/sync.rs#L320-L326) 主要在同步后按服务端时间算日期。恢复缓存后即按当前时刻重算，前台恢复和时区变化不等待下一次成功同步。
4. **共用语义。** [docs/03-data-model.md:137-147](../docs/03-data-model.md#L137-L147)、[crates/protocol/src/views.rs:7-21](../crates/protocol/src/views.rs#L7-L21)、[165-177](../crates/protocol/src/views.rs#L165-L177)、[crates/ui/src/format.rs:44-66](../crates/ui/src/format.rs#L44-L66) 需一起核对。带时刻的日程目前可优先使用事项自带时区，导致与按设置时区得出的 `today` 错位。纯日期保持日历日，时间点按当前业务时区投影后统一分组和显示，保留原时区作为编辑元数据。

**新增** `crates/client-core/src/calendar.rs`。`CalendarContext` 接收可注入时刻、业务时区和周起始，派生今天、明天与下一次刷新时刻。远程模式优先使用服务端设置和校准时间，断网沿用最近可信设置并继续走时。本地模式使用本地库设置，初次默认系统时区。按该时区下一日边界安排刷新，勿固定加 24 小时。到点日程结束、逾期和应用恢复也要触发重新计算。

**预期与验收**　以同一 UTC 时刻、上海业务时区、另一台设为洛杉矶的电脑测试。午夜前后无网络、无新事项，两端列表和新建默认日都自动切换。跨午夜的已编辑草稿保留其实际选中日期，只刷新相对文字。补充夏令时切换和日期范围案例。


<a id="notify"></a>
## 2. 已接入的 iOS PWA、Windows Toast 和服务端通知

现有链路已包括 Web Push 订阅、公钥接口、推送发送、失效停用和通知点击。以下从当前实现继续重构。`push.rs` 400 行、`web_push.rs` 344 行、`dispatcher.rs` 321 行，含文件内测试。拆分依据是副作用、错误恢复和协议变化的边界，行数用于定位。

### N1 · 共用通知内容、目标和操作，保留通道差异 [DONE]

| 位置 | 修改点 | 预期效果 |
| --- | --- | --- |
| [crates/protocol/src/notify.rs:68-89](../crates/protocol/src/notify.rs#L68-L89)、[145-201](../crates/protocol/src/notify.rs#L145-L201)、[crates/protocol/src/sync.rs:34-42](../crates/protocol/src/sync.rs#L34-L42)、[63-76](../crates/protocol/src/sync.rs#L63-L76) | 在 `protocol/notify.rs` 增加共享展示模型，持久化的 `Notification` 继续描述历史和投递记录。将 `Vec<String>` 中已知动作映射成类型，保留未知值的容错 | 新增动作时旧客户端仍可展示通知 |
| [apps/server/src/notify/mod.rs:10-39](../apps/server/src/notify/mod.rs#L10-L39)、[apps/server/src/notify/desktop.rs:23-46](../apps/server/src/notify/desktop.rs#L23-L46)、[apps/win/src-tauri/src/core/sync.rs:23-32](../apps/win/src-tauri/src/core/sync.rs#L23-L32)、[174-227](../apps/win/src-tauri/src/core/sync.rs#L174-L227) | `DeliveryContext` 转为展示载荷，Windows 适配层去掉重复声明。没有事项的测试通知当前会生成随机 `ItemId`，改为明确的首页目标，隐藏完成和稍后操作 | 测试通知不会打开不存在的事项或发出无效修改 |
| [apps/server/src/notify/web_push.rs:219-234](../apps/server/src/notify/web_push.rs#L219-L234)、[apps/server/src/notify/bark.rs:63-66](../apps/server/src/notify/bark.rs#L63-L66)、[apps/web/app/src/router.rs:14-53](../apps/web/app/src/router.rs#L14-L53) | 新增 `crates/protocol/src/routes.rs`，只共享 `Item(id)` 和 `Home` 的路径构造与解析。Bark 组合已配置的绝对基址，PWA 采用同源相对路径，应用内部路由留在 Web | 修改深链格式只改一处，旧链接仍可打开 |
| [apps/web/app/public/sw.js:46-76](../apps/web/app/public/sw.js#L46-L76)、[78-108](../apps/web/app/public/sw.js#L78-L108) | 用协议样例验证 JS 的 JSON 消费。只接受同源目标与支持的路径，校验解析后的 origin。已有窗口导航失败要尝试其他窗口或新开，无法解析时回首页 | 新开、已开、导航失败均能得到明确结果。SW 无需加载 Leptos 或整个 WASM |

建议的内存模型含 `notification_id`、可选 `item_id`、标题、正文、等级、触发时刻、目标和可用操作。保留 `NotificationTarget::Home / Item(id)`、`NotificationAction::Open / Complete / Snooze(minutes)`。让目标派生路径，避免 ID 和 URL 各自指向不同事项。测试消息不需要真实投递回执，应用中应能识别。

**协议迁移顺序**　现有 SSE 使用 `id` 和必填 `item_id`，Web Push 使用 `notification_id` 和 `url`。先写双格式读入和旧样例测试，保持线上字段不变，分通道转换。旧 SSE 接收方不能直接读 `null`，对无事项测试通知采用能力协商或单独兼容事件，等客户端支持再切换。涉及 API 时依次更新 protocol、服务端、OpenAPI 和变更记录、client、两端，保留旧版 SW 缓存窗口。

### N2 · Web 端订阅生命周期

建议将现有 `apps/web/app/src/push.rs` 逐步移为 `push/mod.rs` 配合下面的文件。迁移时删除原同名入口，避免模块重复。平台能力和浏览器对象留在 Web。

| 现有文件与行号 | 建议落点和工作 | 验收效果 |
| --- | --- | --- |
| [apps/web/app/src/push.rs:7-21](../apps/web/app/src/push.rs#L7-L21)、[48-93](../apps/web/app/src/push.rs#L48-L93)、[266-310](../apps/web/app/src/push.rs#L266-L310)、[apps/web/app/src/services/channels.rs:109-140](../apps/web/app/src/services/channels.rs#L109-L140) | `push/support.rs` 管理权限、独立启动、设备名和能力探测。将“未知／探测失败”与“不支持／尚未订阅”分开 | 普通 iOS 标签页显示安装提示，拒权后给出恢复方法，查询失败允许重试 |
| [apps/web/app/src/push.rs:95-147](../apps/web/app/src/push.rs#L95-L147)、[225-264](../apps/web/app/src/push.rs#L225-L264)、[374-384](../apps/web/app/src/push.rs#L374-L384)、[apps/web/app/index.html:42-51](../apps/web/app/index.html#L42-L51) | `push/browser.rs` 封装 SW 注册、就绪、查询、订阅和退订。启动与设置页共用注册结果，传播异常及退订布尔结果 | 注册失败不会一直等待。重复进入设置不会重复发起初始化 |
| [apps/web/app/src/push.rs:23-34](../apps/web/app/src/push.rs#L23-L34)、[149-223](../apps/web/app/src/push.rs#L149-L223)、[314-371](../apps/web/app/src/push.rs#L314-L371)、[apps/web/app/src/pages/settings.rs:45-54](../apps/web/app/src/pages/settings.rs#L45-L54)、[68-113](../apps/web/app/src/pages/settings.rs#L68-L113) | `push/subscription.rs` 复用或刷新订阅，保持密钥变更检测。当前公钥未缓存时先等待网络再请求权限，改为预取，公钥和 SW 就绪后启用按钮，在用户点击中立即发起授权 | 缓存冷启动和慢网络下可重新点击，取消或拒绝授权不会新建服务端通道 |
| [apps/web/app/src/pages/settings.rs:13-66](../apps/web/app/src/pages/settings.rs#L13-L66)、[115-132](../apps/web/app/src/pages/settings.rs#L115-L132)、[165-180](../apps/web/app/src/pages/settings.rs#L165-L180)、[apps/web/app/src/services/channels.rs:70-106](../apps/web/app/src/services/channels.rs#L70-L106) | 新增 `services/push_subscription.rs`，负责本机与远端的匹配、登记、重试、关闭和复核。页面只发意图、显示结果。普通通道列表删除本机订阅也复用同一流程 | 本机订阅成功而远端登记失败时只补登记。双侧未确认关闭时不显示“已关闭” |
| [apps/web/app/src/components/web_push_card.rs:8-132](../apps/web/app/src/components/web_push_card.rs#L8-L132)、[apps/web/app/src/components/channel_cards.rs:7-75](../apps/web/app/src/components/channel_cards.rs#L7-L75)、[79-127](../apps/web/app/src/components/channel_cards.rs#L79-L127) | 本机卡片消费状态，通道列表负责查看、测试、删除，Bark 表单独立。`enabled=false` 仅说明停用，有明确失效原因才展示“已失效” | 用户能区分未开启、待登记、已启用、已失效和部分失败 |

**关闭的判定 [DONE]**　先确定本机匹配的通道 ID，再分别报告浏览器退订和服务端停用结果。前者成功、后者失败时提示“本机已退订，服务端待清理”，保留待清理标识。反向失败提示“服务端已停用，本机仍保留订阅”。两者都失败时保留原状态并允许重试。列表尚未加载时不能把未知当作不存在。刷新状态后再给出最终结论。

[Apple Web Push 指南](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)和 [WebKit 的 iOS 说明](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/)给出了主屏幕应用、用户手势、系统推送服务和可见通知的限制。这里的本机授权流程需要在 iPhone 主屏幕启动的 PWA 上验收。


### N3 · 发送器、订阅失效与投递状态（条件写回与 ACK 保护：[DONE]）

**服务端文件拆分**

| 位置 | 调整与预期效果 |
| --- | --- |
| [apps/server/src/notify/web_push.rs:19-74](../apps/server/src/notify/web_push.rs#L19-L74)、[77-180](../apps/server/src/notify/web_push.rs#L77-L180)、[182-268](../apps/server/src/notify/web_push.rs#L182-L268)、[270-344](../apps/server/src/notify/web_push.rs#L270-L344)、[apps/server/src/security/vapid.rs:11-98](../apps/server/src/security/vapid.rs#L11-L98)、[128-157](../apps/server/src/security/vapid.rs#L128-L157) | 将 Web Push 的载荷转换、订阅地址处理、加密封装、HTTP 发送及结果分类分开。保留已有 VAPID 管理及互操作测试，移动代码不修改线上格式。纯映射测试无需网络 |
| [apps/server/src/service/channels.rs:12-103](../apps/server/src/service/channels.rs#L12-L103)、[105-144](../apps/server/src/service/channels.rs#L105-L144)、[240-254](../apps/server/src/service/channels.rs#L240-L254)、[apps/server/src/notify/dispatcher.rs:1-27](../apps/server/src/notify/dispatcher.rs#L1-L27)、[30-67](../apps/server/src/notify/dispatcher.rs#L30-L67)、[70-94](../apps/server/src/notify/dispatcher.rs#L70-L94) | `ChannelService` 为测试发送持有具体 `Dispatcher`，后者又导入前者的解密函数。将配置编解码移动到服务端独立模块，测试发送只依赖发送接口。由组装处注入 notifier 注册表，可用假发送器复现失败 |
| [apps/server/src/service/channels.rs:146-203](../apps/server/src/service/channels.rs#L146-L203)、[apps/server/src/store/channels.rs:58-85](../apps/server/src/store/channels.rs#L58-L85)、[142-164](../apps/server/src/store/channels.rs#L142-L164) | Web Push 当前列出并解密所有通道，再按 endpoint 查找。增设按订阅身份的查询和事务内唯一约束，处理并发重复登记。桌面继续按会话匹配。重复点击或重试只保留一个有效通道 |
| [apps/server/src/store/mod.rs:58-100](../apps/server/src/store/mod.rs#L58-L100)、[apps/server/migrations/0003_web_push.sql:1-23](../apps/server/migrations/0003_web_push.sql#L1-L23)、[apps/server/src/api/channels.rs:15-43](../apps/server/src/api/channels.rs#L15-L43)、[135-142](../apps/server/src/api/channels.rs#L135-L142) | 新约束使用后续迁移。验证旧库升级前后 channel ID、已有 deliveries、外键与索引。保留脱敏返回，日志避免记录完整订阅。订阅匹配标识与可展示文字分开 |
| [apps/server/src/notify/dispatcher.rs:97-116](../apps/server/src/notify/dispatcher.rs#L97-L116)、[117-191](../apps/server/src/notify/dispatcher.rs#L117-L191)、[193-319](../apps/server/src/notify/dispatcher.rs#L193-L319)、[apps/server/src/store/notifications.rs:223-287](../apps/server/src/store/notifications.rs#L223-L287)、[367-386](../apps/server/src/store/notifications.rs#L367-L386) | `process_due_once` 加 Web Push 后有 14 处 `update_delivery`。拆为批次读取、投递准备、调用发送器、决策和一次条件写回。合并 184、244 行附近的离线超时判断，处理写回错误。每种发送结果都能单测 |
| [apps/server/src/notify/web_push.rs:250-267](../apps/server/src/notify/web_push.rs#L250-L267)、[apps/server/src/notify/dispatcher.rs:257-270](../apps/server/src/notify/dispatcher.rs#L257-L270)、[apps/server/src/service/channels.rs:240-253](../apps/server/src/service/channels.rs#L240-L253) | 测试发送与实际投递复用订阅失效处理，过期判定只影响本次发送对应的订阅版本。区分上游 404/410、限流和临时网络错误，避免旧请求停用刚续订的通道 |

投递处理建议保留 `Notifier`，由一个纯函数依据发送结果、尝试次数、时钟和配置返回下一状态、下次执行时间及通道副作用。区分“通道不存在或已停用”和“读取通道暂时失败”，后者允许重试。写回前核对预期投递状态及尝试次数，影响 0 行时重读。避免晚到的重试覆盖 ACK，避免完成或删除后的过期投递复活。网关已接收但数据库写失败时需记录不确定结果，避免立即盲目重发。若引入并行扇出，先做原子认领，再设置并发上限。

| 路径 | 真实含义 | 应验证的结果 |
| --- | --- | --- |
| Web Push 返回成功 | 上游接受请求 | `Sent` 不等于设备已展示或点击，不套用桌面 ACK 超时重发 |
| 桌面在线、SSE 已发 | 等待客户端确认 | 保留 ACK 窗口，最后一次发送也应等完窗口。迟到的投递写回不能覆盖已确认状态 |
| 桌面离线 | 等待重连或超时 | 不消耗发送次数。重连同一事项只补最近一条，已完成或删除的事项不弹 |
| Web Push 订阅失效 | 本订阅不可继续使用 | 终止本次并停用对应通道，提示重新订阅。与事项同步的 410 分开处理 |

### N4 · 点击、去重、退出与隐私 [DONE]

- [apps/win/src-tauri/src/notify/mod.rs:8-24](../apps/win/src-tauri/src/notify/mod.rs#L8-L24)、[47-125](../apps/win/src-tauri/src/notify/mod.rs#L47-L125)、[apps/win/src-tauri/src/lib.rs:56-87](../apps/win/src-tauri/src/lib.rs#L56-L87)、[263-299](../apps/win/src-tauri/src/lib.rs#L263-L299)、[apps/win/src-tauri/src/core/sync.rs:174-227](../apps/win/src-tauri/src/core/sync.rs#L174-L227)。保留 Toast XML、激活参数与桌面离线去重。动作交给 `client-core/notification.rs` 转换，通知中的“完成”走与复选框相同的 `SetCompleted(true)`，稍后提醒携带通知 ID 和分钟数。展示、点击、忽略与事项修改成功分别记录。禁用展示、展示失败和用户主动忽略在本地日志中区分。
- [apps/win/ui/src/views/main/mod.rs:113-119](../apps/win/ui/src/views/main/mod.rs#L113-L119)、[apps/web/app/src/app.rs:49-69](../apps/web/app/src/app.rs#L49-L69)、[201-232](../apps/web/app/src/app.rs#L201-L232)。Windows 只查内存，Web 缺项会拉取。共用“按目标库查缓存 → 缺项时按模式加载 → 打开或给出已删除、离线、需登录提示”的决策，禁止从另一个库误开。冷启动点击先保留目标，待窗口和数据就绪再消费一次。
- [apps/server/src/service/auth.rs:163-171](../apps/server/src/service/auth.rs#L163-L171)、[apps/server/src/service/channels.rs:175-186](../apps/server/src/service/channels.rs#L175-L186)、[apps/web/app/src/services/auth.rs:17-55](../apps/web/app/src/services/auth.rs#L17-L55)。Windows 绑定会话，PWA 按 endpoint 注册，当前撤销会话仅停用桌面通道。**建议默认**公共设备禁止持久订阅，个人设备登出时提供“同时关闭本机通知”，默认勾选。若允许保留须明确说明仍可能看到内容。主动登出先尝试停用再清理会话，失败仍应退出且告知残留风险。远程撤销若要求同时停推，需要服务端保存订阅归属并处理续订，不能只靠页面回调。最终策略待产品确认。
- [apps/server/src/store/notifications.rs:115-139](../apps/server/src/store/notifications.rs#L115-L139)、[169-217](../apps/server/src/store/notifications.rs#L169-L217)、[apps/win/src-tauri/src/core/cache.rs:48-66](../apps/win/src-tauri/src/core/cache.rs#L48-L66)、[apps/web/app/public/sw.js:57-73](../apps/web/app/public/sw.js#L57-L73)。区分单通知去重、同事项积压折叠和各设备独立投递。Web 的 `tag` 只用于展示归并，不能视作已提交业务操作。Windows 的已见记录建议按库隔离。保留同一事项后续合法提醒，禁止用永久的事项 ID 去重。


<a id="boundary"></a>
## 3. 共享代码放在哪里

建议先增加一个轻量的 `crates/client-core`。只让有两个实际使用方的行为进入共享层。服务端不依赖客户端应用状态，Windows UI 不直接访问网络或 SQLite。

| 归属 | 保留或新增 | 调用者及边界 |
| --- | --- | --- |
| `crates/protocol` | 现有 DTO、校验、日期类型、视图规则，增加跨端通知载荷和深链接 | 所有 Rust 端。SW 使用受同一组 JSON 样例验证的字段 |
| `crates/client-core/src`（新增） | `action.rs`、`history.rs`、`mutation.rs`、`store.rs`、`sync.rs`、`calendar.rs`、`views.rs`、`notification.rs`，按下文逐个迁移 | Web 和 Windows 原生核心共用纯规则。依赖 protocol，不导入 DOM、Leptos、Tauri、HTTP 客户端或数据库 |
| `crates/quickadd` | 在现有解析器上增加 `submit.rs`，负责解析选择、标题校验和默认日期 | 两个输入界面和 Windows 核心复用。服务器继续复用解析器，保留 API 的 dry-run 语义 |
| `crates/ui` | `shortcuts.rs`、表单状态、日期文案、通用按钮和列表呈现 | Web、主窗、灵动岛。允许依赖 client-core 的动作类型。焦点移动与窗口操作在各自宿主执行 |
| `crates/client` | URL 规范化、HTTP 请求、状态码与结构化错误 | Web HTTP 适配器和 Windows 原生核心。不维护撤销栈、不管理登录页面 |
| `apps/win/ipc-types`（建议新增） | 仅供 native 和 WASM 的命令参数、返回和事件数据 | 无 Tauri、Win32 依赖，含 serde 类型。与跨应用 HTTP 协议分开演进 |
| 各平台 | Web 保留 SW、权限、浏览器存储、手势。Windows 保留进程、窗口、Toast、系统热键。Server 保留事务、队列、密钥和外发 | 平台把输入交给共享规则，执行返回的动作，并报告结果 |

**接线位置**　[crates/Cargo.toml:1-8](../crates/Cargo.toml#L1-L8) 增加 workspace 成员。[apps/web/app/Cargo.toml:8-13](../apps/web/app/Cargo.toml#L8-L13)、[apps/win/src-tauri/Cargo.toml:23-31](../apps/win/src-tauri/Cargo.toml#L23-L31) 引入应用核心。[apps/win/Cargo.toml:1-8](../apps/win/Cargo.toml#L1-L8)、[apps/win/ui/Cargo.toml:16-24](../apps/win/ui/Cargo.toml#L16-L24) 接入共享 IPC 类型。直接使用动作类型的包声明直接依赖。保留独立锁文件和单向依赖。调整 [scripts/check-decoupling.ps1:34-52](../scripts/check-decoupling.ps1#L34-L52)、[98-111](../scripts/check-decoupling.ps1#L98-L111) 和 [scripts/check-decoupling.sh:89-100](../scripts/check-decoupling.sh#L89-L100)，更新迁走的历史栈路径并检查 client-core 不反向引用宿主。正式落地前同步架构文档、共享 crate 清单及仓库守则，避免旧脚本继续检查空路径。

<a id="actions"></a>
## 4. 一种事项行为只有一套业务含义

### A1 · 从输入到提交 [DONE]

现有入口为 [apps/web/app/src/app.rs:86-130](../apps/web/app/src/app.rs#L86-L130)、[apps/win/ui/src/main_actions.rs:18-99](../apps/win/ui/src/main_actions.rs#L18-L99)、[apps/win/ui/src/island_actions.rs:22-143](../apps/win/ui/src/island_actions.rs#L22-L143)、[apps/win/ui/src/components/island_list.rs:65-79](../apps/win/ui/src/components/island_list.rs#L65-L79) 以及 [apps/win/src-tauri/src/lib.rs:263-299](../apps/win/src-tauri/src/lib.rs#L263-L299)。按钮、键盘和通知各自判定要调用的操作，失败提示与版本约束并不相同。

建议定义下面几类小类型。表中是行为设计，不要求将全部操作序列化成一个庞大的 IPC 枚举。

| 类型 | 操作 | 执行规则 |
| --- | --- | --- |
| `ItemAction` | Create、Edit、SetCompleted、Delete、Restore、Move | 指定库和事项。编辑带字段补丁与基线版本，完成显式传目标布尔值。同一目标已达成时避免重复提交 |
| `HistoryAction` | Undo、Redo | 生成一次普通事项操作计划，并标明来源，避免递归记录新历史 |
| `NavigationAction` | Home、OpenItem、NewItem、OpenSettings、Back | 打开事项使用 ID。具体 URL、窗口和焦点由平台决定 |
| `NotificationAction` | Open、Complete、Snooze | 从协议动作映射到导航、明确完成或通知稍后提醒。ACK 单独记录 |
| 仅本地的交互 | 收折灵动岛、拖动、选中下一行、切换抽屉 | 交给相应 UI，避免写入业务历史 |

**执行约定**　输入确定目标 → 读取旧值并检查版本 → 生成修改计划和可选乐观展示 → 由当前模式的执行器提交 → 成功后更新已确认状态和历史 → 通知视图。失败只撤回属于这次操作的乐观修改，保留期间收到的更新。重复请求重用同一操作标识。网络超时而结果未知时先核实，不直接反向修改。Web 由服务持有核心，Windows 由原生进程持有一份，两个窗口仅发送意图。

### A2 · 统一历史记录，先修复重做丢失 [DONE]

- [apps/web/app/src/history.rs:5-42](../apps/web/app/src/history.rs#L5-L42)、[44-94](../apps/web/app/src/history.rs#L44-L94)、[apps/web/app/src/services/items.rs:75-125](../apps/web/app/src/services/items.rs#L75-L125)、[127-191](../apps/web/app/src/services/items.rs#L127-L191)、[214-222](../apps/web/app/src/services/items.rs#L214-L222)。Web 目前记录删除、完成切换和编辑。重做删除在第 160 行弹栈，第 167 行 `await?` 直接返回，绕过第 187 行失败回滚。先补“第一次失败、第二次成功”的回归测试。
- [apps/win/src-tauri/src/core/history.rs:5-43](../apps/win/src-tauri/src/core/history.rs#L5-L43)、[45-114](../apps/win/src-tauri/src/core/history.rs#L45-L114)、[apps/win/src-tauri/src/state.rs:305-375](../apps/win/src-tauri/src/state.rs#L305-L375)、[377-486](../apps/win/src-tauri/src/state.rs#L377-L486)、[583-594](../apps/win/src-tauri/src/state.rs#L583-L594)。Windows 还支持新增和还原。编辑逆操作不恢复提醒，却写入状态且传空版本。Web 快照包含提醒但不含状态。对照 [crates/ui/src/forms.rs:221-246](../crates/ui/src/forms.rs#L221-L246)，共享表单允许修改提醒。仅保留一份字段差异生成器。
- [apps/win/src-tauri/src/core/store.rs:155-180](../apps/win/src-tauri/src/core/store.rs#L155-L180)、[apps/web/app/src/app.rs:108-130](../apps/web/app/src/app.rs#L108-L130)。Web 页面维护 busy，Windows 在网络前移动双栈。把互斥、容量和完成确认收回共享历史模块，避免两个窗口同时撤销同一条。执行异步 I/O 期间不持有同步互斥锁。

| 操作 | 撤销 | 重做 | 需要保留的证据 |
| --- | --- | --- | --- |
| 新增 | 软删除 | 恢复同一 ID | 已确认 ID、版本 |
| 删除／恢复 | 恢复／删除 | 再执行原动作 | 上一删除状态及版本 |
| 完成／重开 | 设置原完成状态 | 设置目标状态 | 实际变更前后值，无变化不入栈 |
| 编辑 | 还原本次变更的字段 | 重新应用差异 | 含日程的未改、清空、设值三态和可编辑提醒。保留其他设备对无关字段的修改 |
| 移动 | 返回原锚点 | 到新锚点 | 前后邻居或排序依据。锚点已删除则提示重新选择 |

**预期与验收**　每个库各有一个最多 50 步的实例，Windows 两窗共享，跨设备不自动复制历史。先预览栈顶，成功才移动，失败仍能重试。仅成功的新变更清空 redo。触及同一字段的远程变化需提示冲突，不能只拿最新版本号强写旧快照。跨入口测试主窗新增、灵动岛完成、主窗撤销、重做、改提醒再撤销、网络失败与双击。


### A3 · 键盘语义 [DONE]

以 [apps/win/ui/src/keymap.rs:12-55](../apps/win/ui/src/keymap.rs#L12-L55)、[65-183](../apps/win/ui/src/keymap.rs#L65-L183)、[189-250](../apps/win/ui/src/keymap.rs#L189-L250) 的纯函数与测试为起点。[apps/win/ui/src/island_dom.rs:4-32](../apps/win/ui/src/island_dom.rs#L4-L32)、[apps/win/ui/src/views/island.rs:131-151](../apps/win/ui/src/views/island.rs#L131-L151) 已转换组合键并保护输入法，[apps/win/ui/src/views/main/mod.rs:132-151](../apps/win/ui/src/views/main/mod.rs#L132-L151) 又直接识别 Ctrl 组合键，可能截走输入框的文本撤销。Web 有 [apps/web/app/src/app.rs:108-137](../apps/web/app/src/app.rs#L108-L137)、[240-248](../apps/web/app/src/app.rs#L240-L248) 的按钮，当前未找到 [docs/05-web.md:158-169](../docs/05-web.md#L158-L169) 所列完整键盘绑定。

**新增** `crates/ui/src/shortcuts.rs`，输入 `KeyChord`、焦点、草稿、组合输入状态、选中 ID、是否重复按键及可用动作。先放行 IME，再处理局部编辑和弹层，最后是页面命令。返回未处理、局部动作或业务动作。仅在实际消费时阻止默认事件，防止子组件和父容器处理两次。

| 建议绑定 | 默认行为 | 例外 |
| --- | --- | --- |
| Ctrl/Cmd + Z、Ctrl/Cmd + Shift + Z、Ctrl + Y | 撤销／重做 | 文本编辑器保留原生操作。灵动岛空草稿按既有规则交给事项历史 |
| Space / X、Delete | 完成切换、软删除 | 仅列表已有选中项时生效。长按不得重复删除 |
| ↑↓、J/K、Home/End | 改变选中项 | 输入框保留光标操作。灵动岛继续处理输入框与列表之间的切换 |
| Enter、Esc | 打开、提交或逐层取消 | 行内编辑先提交或取消，快速添加支持先取消解析，窗口收折由宿主负责 |
| N/Q、/、E、1–5 | 新建或聚焦、搜索、详情、视图 | 只绑定已经存在的能力，不抢占浏览器原生快捷键 |

系统级全局热键继续由 [apps/win/src-tauri/src/hotkeys.rs:27-147](../apps/win/src-tauri/src/hotkeys.rs#L27-L147)、[151-258](../apps/win/src-tauri/src/hotkeys.rs#L151-L258) 管理。[apps/win/ui/src/hotkey_capture.rs:47-101](../apps/win/ui/src/hotkey_capture.rs#L47-L101) 能录入 Delete、方向键等原生解析器尚不接受的键。共用 Windows 键名白名单，或让录制器直接按原生支持结果反馈。测试录制、保存、重启回读、冲突回滚和 IME 组字时的 Enter、Esc、Space。

### A4 · 快速添加与表单 [DONE]

| 入口 | 修改与验收 |
| --- | --- |
| [crates/ui/src/components/quick_add.rs:6-11](../crates/ui/src/components/quick_add.rs#L6-L11)、[40-67](../crates/ui/src/components/quick_add.rs#L40-L67)、[87-100](../crates/ui/src/components/quick_add.rs#L87-L100)、[apps/win/ui/src/main_actions.rs:23-31](../apps/win/ui/src/main_actions.rs#L23-L31)、[apps/win/ui/src/bridge.rs:432-448](../apps/win/ui/src/bridge.rs#L432-L448)、[apps/win/src-tauri/src/commands/items.rs:13-22](../apps/win/src-tauri/src/commands/items.rs#L13-L22)、[58-64](../apps/win/src-tauri/src/commands/items.rs#L58-L64)、[apps/win/src-tauri/src/state.rs:285-303](../apps/win/src-tauri/src/state.rs#L285-L303) | 当前预览和提交重复解析，主窗丢弃 `sub.parsed`，原生端再解析。提交明确携带“已解析结果／按原文保存”和默认日期策略。复用同一规范化输入生成的预览，服务端仍做校验。输入“明天 买牛奶”按 Esc 后保留原文，不提取明天。失败保留或可恢复草稿 |
| [apps/win/ui/src/island_model.rs:37-52](../apps/win/ui/src/island_model.rs#L37-L52)、[103-120](../apps/win/ui/src/island_model.rs#L103-L120)、[apps/win/ui/src/views/island.rs:118-129](../apps/win/ui/src/views/island.rs#L118-L129)、[apps/win/ui/src/island_actions.rs:26-38](../apps/win/ui/src/island_actions.rs#L26-L38) | `parse_island_input` 只有测试调用。把其测试迁到实际的 `quickadd/submit.rs`。默认日期支持无日期、今天、指定日，用户明确日期优先。灵动岛保留默认今天，主窗默认按原入口配置 |
| [crates/quickadd/src/lib.rs:72-83](../crates/quickadd/src/lib.rs#L72-L83)、[126-161](../crates/quickadd/src/lib.rs#L126-L161)、[188-202](../crates/quickadd/src/lib.rs#L188-L202)、[crates/quickadd/src/date_zh.rs:4-15](../crates/quickadd/src/date_zh.rs#L4-L15) | 第四步已处理所有完整日期，后续独立日期分支不会再成功。删除重复路径，保留组合日期时间与切片边界测试。不要顺带改变中英文解析语义 |
| [apps/web/app/src/pages/new_item.rs:9-78](../apps/web/app/src/pages/new_item.rs#L9-L78)、[apps/win/ui/src/views/main/item_form.rs:9-83](../apps/win/ui/src/views/main/item_form.rs#L9-L83)、[crates/ui/src/components/item_form.rs:43-62](../crates/ui/src/components/item_form.rs#L43-L62) | 共用提交、禁用、错误与结束状态。保留各端默认上下文及删除按钮文案。Web 的 `active_view` 当前只见初始化和读取，见 [apps/web/app/src/store.rs:24-40](../apps/web/app/src/store.rs#L24-L40)，打开表单时显式传来源。连续点击只执行一次，失败不丢输入 |

<a id="sync"></a>
## 5. 数据状态与同步

### S1 · 只允许完整应用一页同步结果推进游标 [DONE]

[apps/web/app/src/store.rs:54-63](../apps/web/app/src/store.rs#L54-L63)、[97-105](../apps/web/app/src/store.rs#L97-L105)、[112-140](../apps/web/app/src/store.rs#L112-L140) 与 [apps/win/src-tauri/src/core/store.rs:95-127](../apps/win/src-tauri/src/core/store.rs#L95-L127) 都把收到的单条事项 `rev` 写入全局同步进度。[apps/server/src/store/items.rs:642-670](../apps/server/src/store/items.rs#L642-L670) 按 `rev > since` 查找。因此本机同步到 100，其他设备改 A 得 101，本机先拿到 B 的 102，再从 102 同步，A 可能一直缺失。

- **新增** `client-core/store.rs` 保存每个库的事项集合、已确认事项版本和单独的 `sync_cursor`。单项响应、深链接补载、乐观更新都不能抬高游标。合并旧页时不得用旧事项覆盖更高版本，仍按整页推进进度。
- **快照必须自洽。** Web `take(500)` 只写部分事项，却保存完整 rev。允许将其作为启动预览，显式标为不完整并从 0 重建。完整快照与游标一起提交，失败保留前一个一致版本。旧无完整标记的截断快照保守重拉。Windows 也应对已有可疑游标提供一次完整重建路径。
- **服务端读取同一快照。** 当前先读取行和关联数据，再从池中读取 `current_rev`。并发提交可能让返回游标超过本页覆盖范围。在一致读事务中确定上界、读取事项和关联数据，或实现等价的有界分页。用两连接交错提交测试新增行不被跳过。核对永久删除墓碑的实际传输能力，不能仅凭数据库有表认定客户端已经能消费删除事件。

**验收**　测 0、500、501、跨三页、重启、乱序回包和 100→102 插入 101。完整拉取后每个 ID 和版本与服务端一致，局部预览不能变成完整库。

### S2 · 同步恢复、冲突和会话隔离 [DONE]

| 位置 | 改造及预期效果 |
| --- | --- |
| [apps/web/app/src/sync.rs:93-175](../apps/web/app/src/sync.rs#L93-L175)、[269-341](../apps/web/app/src/sync.rs#L269-L341)、[373-406](../apps/web/app/src/sync.rs#L373-L406)、[apps/win/src-tauri/src/core/sync.rs:98-148](../apps/win/src-tauri/src/core/sync.rs#L98-L148)、[152-173](../apps/win/src-tauri/src/core/sync.rs#L152-L173) | 新增 `client-core/sync.rs`，两端共用分页决策、无进展检测、单次全量重置、并发触发合并。页数到上限仍有数据时显式继续或显示未完成。删掉第 108、120 行未读取的 `any_changes` 复制 |
| [crates/client/src/lib.rs:122-163](../crates/client/src/lib.rs#L122-L163)、[apps/web/app/src/backend.rs:40-51](../apps/web/app/src/backend.rs#L40-L51)、[160-169](../apps/web/app/src/backend.rs#L160-L169)、[apps/win/src-tauri/src/core/error.rs:31-41](../apps/win/src-tauri/src/core/error.rs#L31-L41)、[53-78](../apps/win/src-tauri/src/core/error.rs#L53-L78)、[apps/win/ui/src/bridge.rs:134-147](../apps/win/ui/src/bridge.rs#L134-L147) | client 保留 401、404、410、412、429 和网络错误的结构化信息。Win 当前把 API 错误压成文本，IPC 又丢失冲突对象。同步遇 `ResyncRequired` 时两端都可恢复，编辑冲突保留服务端当前项，限流按建议时间重试 |
| [apps/web/app/src/sync.rs:57-91](../apps/web/app/src/sync.rs#L57-L91)、[196-223](../apps/web/app/src/sync.rs#L196-L223)、[apps/win/src-tauri/src/core/sse.rs:101-163](../apps/win/src-tauri/src/core/sse.rs#L101-L163)、[apps/win/src-tauri/src/state.rs:209-242](../apps/win/src-tauri/src/state.rs#L209-L242)、[514-528](../apps/win/src-tauri/src/state.rs#L514-L528) | 浏览器继续管理 EventSource、可见性和在线事件，Windows 保留原生连接。每个异步结果带库和会话世代，写回前核对。退出、换服、重新登录后，旧请求不得写入新库 |
| [apps/web/app/src/services/items.rs:193-221](../apps/web/app/src/services/items.rs#L193-L221)、[apps/win/src-tauri/src/state.rs:305-358](../apps/win/src-tauri/src/state.rs#L305-L358)、[crates/client/src/items.rs:97-136](../crates/client/src/items.rs#L97-L136) | 将乐观预览和失败恢复放进 `mutation.rs`。Windows 删除前先取得需要的旧值，避免远端成功后才因本地缺项报错。无版本保护的操作先核对状态，若要求原子冲突保护需同步扩展服务端契约 |

**注意**　410 重建只清理该远程库的已确认镜像，保留本地独立库和未来未提交操作。登录失效后暂停重试并要求重新授权。连接恢复时先核对数据再继续，不直接向新服务器重放旧操作。


<a id="server"></a>
## 6. 服务端事项与提醒的一致性

### B1 · 统一事项状态转换 [DONE]

- [apps/server/src/service/items.rs:418-481](../apps/server/src/service/items.rs#L418-L481) 计算更新记录。[apps/server/src/store/items.rs:173-210](../apps/server/src/store/items.rs#L173-L210)、[236-243](../apps/server/src/store/items.rs#L236-L243)、[263-270](../apps/server/src/store/items.rs#L263-L270) 分别在 PATCH、删除和完成时取消提醒。[apps/server/src/store/items.rs:273-297](../apps/server/src/store/items.rs#L273-L297)、[299-325](../apps/server/src/store/items.rs#L299-L325) 又分别在重开与恢复时恢复提醒。仅 PATCH `status=open` 时没有对应的恢复步骤。
- 建议在纯规则中根据变更前后状态、是否已删除、提醒来源和时间生成副作用，事务内统一执行。关闭或删除时取消仍待触发的提醒并作废排队投递。重新有效时只恢复仍在未来、因事项状态变化被取消的提醒。已触发、已过期、用户主动取消或仍属已删除事项的提醒不得复活。如取消原因不足以区分，先补来源字段或收紧恢复条件。
- [apps/server/src/service/items.rs:365-388](../apps/server/src/service/items.rs#L365-L388)、[442-465](../apps/server/src/service/items.rs#L442-L465)、[apps/server/src/service/settings.rs:84-107](../apps/server/src/service/settings.rs#L84-L107) 和 [apps/server/src/store/items.rs:188-196](../apps/server/src/store/items.rs#L188-L196)、[672-690](../apps/server/src/store/items.rs#L672-L690) 重复计算或写回时间。复用同一到期判定和事务内写回函数。设置与批量重算应原子提交或具备可恢复任务，失败不能悄悄留下半套时间。
- [apps/server/src/store/notifications.rs:388-440](../apps/server/src/store/notifications.rs#L388-L440) 两处相同的稍后提醒 INSERT 合并为一个底层插入函数。[apps/server/src/service/reminders.rs:106-122](../apps/server/src/service/reminders.rs#L106-L122)、[174-185](../apps/server/src/service/reminders.rs#L174-L185) 保留手动稍后与每小时自动续提醒的来源区别，明确同一触发只追加一次，追加失败可追查和补偿。

**验收**　同一未过期提醒分别执行完成后 reopen、完成后 PATCH open、删除再还原、已完成后删除再还原。前两条得到相同的可触发状态，第四条仍不投递。时区改变、修改日期、取消日期、用户主动删除提醒和已发提醒分别验证。

### B2 · 批量操作必须使用事务中的最新事项 [DONE]

[apps/server/src/service/items.rs:302-335](../apps/server/src/service/items.rs#L302-L335) 在事务前逐个读取旧事项并生成更新记录。[apps/server/src/store/items.rs:128-168](../apps/server/src/store/items.rs#L128-L168)、[607-640](../apps/server/src/store/items.rs#L607-L640) 事务内虽重新读取当前项，但写入的是先前计算出的整组字段。对同一 ID 先改标题再改备注，第二步可能把标题写回旧值。

建议将批量补丁按请求顺序作用于事务内的最新值。可先读同一快照、在内存按 ID 串行推演并校验初始版本，再一次提交，也可使用事务内读改写。复用单项规则和版本检查，避免把 SQL 事务暴露给 HTTP 层。整批成功后再广播结果。验收覆盖同一 ID 两次 PATCH、完成再改标题、第二项失败回滚以及并发修改冲突。

### B3 · 缩短不必要的数据路径

| 位置 | 建议与预期效果 |
| --- | --- |
| [apps/server/src/api/items.rs:17-52](../apps/server/src/api/items.rs#L17-L52)、[apps/server/src/service/items.rs:20-30](../apps/server/src/service/items.rs#L20-L30) | 八个同名同类型字段逐项转抄。若语义一致，直接复用可反序列化的查询结构。若需区分 HTTP 默认值，则保留显式转换并集中测试 |
| [apps/server/src/store/items.rs:17-58](../apps/server/src/store/items.rs#L17-L58)、[246-254](../apps/server/src/store/items.rs#L246-L254)、[273-282](../apps/server/src/store/items.rs#L273-L282)、[apps/server/src/service/reminders.rs:57-75](../apps/server/src/service/reminders.rs#L57-L75) | 仅判断存在、活动状态或版本时避免加载整套 tags 与 reminders。不能移除事务中的版本复核。批量认领按实际需要批取事项 |
| [apps/server/src/store/channels.rs:9-17](../apps/server/src/store/channels.rs#L9-L17)、[64-85](../apps/server/src/store/channels.rs#L64-L85)、[apps/server/src/notify/dispatcher.rs:116-163](../apps/server/src/notify/dispatcher.rs#L116-L163) | 投递逐条重新获取同一通道，还携带最近投递详情。提供窄查询或按批次预取必要字段，投递前仍校验已停用和已删除状态 |
| [apps/server/src/store/traits.rs:270-331](../apps/server/src/store/traits.rs#L270-L331)、[apps/server/src/store/notifications.rs:265-287](../apps/server/src/store/notifications.rs#L265-L287) | 统一决策使用有类型的状态和重试信息，SQL 映射处才转换为列值。减少字符串拼写错误与无效组合 |

<a id="cleanup"></a>
## 7. 大类、接口和重复渲染的拆分位置

### R1 · Windows 原生核心

[apps/win/src-tauri/src/state.rs:39-98](../apps/win/src-tauri/src/state.rs#L39-L98) 的 `AppState` 有 15 个字段、33 个公开方法（含构造）。[apps/win/src-tauri/src/core/sync.rs:57-84](../apps/win/src-tauri/src/core/sync.rs#L57-L84) 也持有 API、凭据、缓存、内存库和事件出口。保留一个组合入口，逐个抽走行为。仅为减少字段再包一层依赖集合，无法解决多处重置状态的问题。

| 当前代码 | 建议落点 | 预期与验收 |
| --- | --- | --- |
| [apps/win/src-tauri/src/state.rs:136-258](../apps/win/src-tauri/src/state.rs#L136-L258)、[514-528](../apps/win/src-tauri/src/state.rs#L514-L528)、[apps/win/src-tauri/src/core/sync.rs:246-261](../apps/win/src-tauri/src/core/sync.rs#L246-L261) | 新增 `core/session.rs`，统一启动、切服、登录、退出、失效。按原因决定是否清凭据和缓存，统一重置桌面通道、历史、去重状态和连接 | A 服切 B 服不再使用旧通道 ID。显式退出与过期都广播空视图，离线与退出保持不同含义 |
| [apps/win/src-tauri/src/state.rs:260-375](../apps/win/src-tauri/src/state.rs#L260-L375)、[560-574](../apps/win/src-tauri/src/state.rs#L560-L574)、[apps/win/src-tauri/src/core/cache.rs:97-123](../apps/win/src-tauri/src/core/cache.rs#L97-L123) | 新增 `core/items.rs` 适配操作与存储。共用 A1、S1 的提交结果，批量或按行持久化，错误可见 | 单项编辑不再每次克隆、编码全部事项。失败不冒充写入成功 |
| [apps/win/src-tauri/src/state.rs:377-486](../apps/win/src-tauri/src/state.rs#L377-L486)、[583-594](../apps/win/src-tauri/src/state.rs#L583-L594)、[apps/win/src-tauri/src/core/history.rs:45-114](../apps/win/src-tauri/src/core/history.rs#L45-L114) | 迁往 A2 的共享实现。原生层负责执行和广播 | 不再维护两套正向／逆向分支，读取两个布尔值无需复制全库 |
| [apps/win/src-tauri/src/state.rs:488-558](../apps/win/src-tauri/src/state.rs#L488-L558)、[apps/win/src-tauri/src/hotkeys.rs:213-258](../apps/win/src-tauri/src/hotkeys.rs#L213-L258)、[apps/win/src-tauri/src/settings.rs:332-346](../apps/win/src-tauri/src/settings.rs#L332-L346) | 本地设置服务对校验、重绑、写盘和通知统一排序。写盘失败回滚成功重绑的热键，窗口尺寸保存避免旧快照覆盖新设置 | 配置文件写失败、快捷键占用或并发调整窗口时，内存、磁盘与系统绑定可核对 |
| [apps/win/src-tauri/src/state.rs:767-842](../apps/win/src-tauri/src/state.rs#L767-L842) | 将 URL、热键回滚、快速添加和历史场景拆成独立测试，另留一条组合测试 | 修改历史逻辑不必启动真实快捷键、凭据或窗口环境 |

### R2 · Windows 桥接和窗口

- [apps/win/ui/src/bridge.rs:7-132](../apps/win/ui/src/bridge.rs#L7-L132) 对应 [apps/win/src-tauri/src/core/store.rs:8-32](../apps/win/src-tauri/src/core/store.rs#L8-L32)、[apps/win/src-tauri/src/state.rs:21-35](../apps/win/src-tauri/src/state.rs#L21-L35)、[apps/win/src-tauri/src/settings.rs:79-173](../apps/win/src-tauri/src/settings.rs#L79-L173)。移动 IPC 模型和默认值到 Windows 共用类型。`top_margin` 的缺省回退在 UI 为 4，在原生为 8，完整载荷通常会覆盖它。用缺字段、旧设置和完整载荷验证两侧一致。
- [apps/win/ui/src/bridge.rs:134-224](../apps/win/ui/src/bridge.rs#L134-L224)、[227-339](../apps/win/ui/src/bridge.rs#L227-L339)、[341-445](../apps/win/ui/src/bridge.rs#L341-L445) 拆为命令调用、事件监听、主题和窗口 DOM。`invoke_unit` 当前把失败转成成功，应传播真实结果。[apps/win/src-tauri/src/settings.rs:296-301](../apps/win/src-tauri/src/settings.rs#L296-L301) 的旧遮罩系数只有测试使用，实际显示由 UI 计算。保留一份生产规则并迁移测试。
- [apps/win/ui/src/views/main/mod.rs:59-107](../apps/win/ui/src/views/main/mod.rs#L59-L107) 和 [apps/win/ui/src/views/island.rs:46-77](../apps/win/ui/src/views/island.rs#L46-L77) 共用一个窗口内快照与增量订阅函数。当前主窗口收到 delta 后再拉一次全量，只读 `can_undo/can_redo`。在增量中附带历史摘要或独立事件。清空时广播空快照，验证 [apps/win/ui/src/components/island_pill.rs:13-40](../apps/win/ui/src/components/island_pill.rs#L13-L40) 不再显示前一会话的标题。
- [apps/win/src-tauri/src/settings.rs:187-214](../apps/win/src-tauri/src/settings.rs#L187-L214)、[231-256](../apps/win/src-tauri/src/settings.rs#L231-L256) 与 [crates/client/src/lib.rs:30-40](../crates/client/src/lib.rs#L30-L40)、[61-73](../crates/client/src/lib.rs#L61-L73) 重复处理 API 后缀。共享纯 URL 规范化函数，配置层保留合法性检查，Web 页面基址不自动按 API 地址裁剪。端口、子路径和末尾斜杠通过同一组测试。

### R3 · Web 壳与双端 UI

| 位置 | 修改和预期效果 |
| --- | --- |
| [apps/web/app/src/app.rs:35-84](../apps/web/app/src/app.rs#L35-L84)、[86-137](../apps/web/app/src/app.rs#L86-L137)、[139-251](../apps/web/app/src/app.rs#L139-L251) | 将深链加载、页面导航、动作提交与忙状态拆开。异步动作保留在跨页存活的作用域内。切页不丢请求，错误可见 |
| [apps/web/app/src/app.rs:270-278](../apps/web/app/src/app.rs#L270-L278)、[280-344](../apps/web/app/src/app.rs#L280-L344)、[346-374](../apps/web/app/src/app.rs#L346-L374)、[apps/web/app/src/services/auth.rs:50-55](../apps/web/app/src/services/auth.rs#L50-L55) | 会话过期与主动退出复用清理流程。先捕获远程操作需要的上下文，按 N4 处理订阅。凭据只清一次，每个会话复用一套服务 |
| [crates/ui/src/backend.rs:23-36](../crates/ui/src/backend.rs#L23-L36)、[apps/web/app/src/services/items.rs:9-66](../apps/web/app/src/services/items.rs#L9-L66)、[apps/web/app/src/backend.rs:55-106](../apps/web/app/src/backend.rs#L55-L106)、[apps/win/ui/src/backend.rs:6-53](../apps/win/ui/src/backend.rs#L6-L53) | Web 重写七个方法转发给带 Clone 约束的 Backend。收敛成可动态分发的窄能力，Clone 放到持有者，逐步统一 UI 入口。保留平台实际不同的 HTTP 与 IPC 适配 |
| [apps/web/app/src/pages/list.rs:28-68](../apps/web/app/src/pages/list.rs#L28-L68)、[84-143](../apps/web/app/src/pages/list.rs#L84-L143)、[apps/win/ui/src/views/main/home.rs:34-46](../apps/win/ui/src/views/main/home.rs#L34-L46)、[75-118](../apps/win/ui/src/views/main/home.rs#L75-L118)、[crates/protocol/src/views.rs:209-362](../crates/protocol/src/views.rs#L209-L362) | 已共享筛选，仍重复组装首页。`client-core/views.rs` 共用同一时刻的首页数据，只对显示列表排序。完成、全部和回收站计数不再分别克隆排序整表 |
| [apps/web/app/src/components/item_list.rs:9-47](../apps/web/app/src/components/item_list.rs#L9-L47)、[apps/win/ui/src/components/main_item_list.rs:7-55](../apps/win/ui/src/components/main_item_list.rs#L7-L55)、[apps/web/app/src/pages/all.rs:9-40](../apps/web/app/src/pages/all.rs#L9-L40)、[apps/web/app/src/pages/done.rs:9-41](../apps/web/app/src/pages/done.rs#L9-L41)、[apps/win/ui/src/views/main/collection.rs:16-84](../apps/win/ui/src/views/main/collection.rs#L16-L84) | 提取相同的列表和集合呈现，保留 Web 左滑与 Windows 悬停删除。保留已结束日程、跨日事项与回收站的现有分组含义 |
| [apps/web/app/src/components/nav_shell.rs:25-45](../apps/web/app/src/components/nav_shell.rs#L25-L45)、[apps/win/ui/src/views/main/home.rs:121-148](../apps/win/ui/src/views/main/home.rs#L121-L148) | 共享撤销按钮的可用状态、等待反馈和快捷键提示，保留浮动条与底栏布局差异 |


<a id="local"></a>
## 8. 为脱离远程运行做准备

### L1 · 把运行模式作为数据归属，网络状态单独处理

建议现在先定义数据归属、可替换的执行器和离线验收测试。**不必为了纯本地使用先实现双向同步。** 单机模式可以先交付，远程库的离线编辑另行启用。

| 能力 | 远程库在线 | 远程库临时断网 | 独立本地库 |
| --- | --- | --- | --- |
| 启动 | 连接配置和会话 | 沿用该库最近完整镜像 | 无服务器、无账号、无登录页即可打开 |
| 唯一有效数据 | 服务端确认数据 | 已确认镜像，未来叠加待提交操作 | 当前设备的持久数据库 |
| 写入成功条件 | 服务端确认 | 首期只读。实现持久队列后显示“已保存在本机，待同步” | 本地事务提交完成 |
| 历史与设置 | 该库专属 | 不因暂时断网丢失 | 本地时区、提醒偏好、历史独立，退出远程账号不清除 |
| 到期处理 | 服务端认领和多通道投递 | 保持远端调度归属，避免同一提醒本地再发一遍 | Windows 本机运行时调度，PWA 前台检查与恢复补看 |
| 重新联网 | 正常同步 | 先校验原库身份，再补拉与重放 | 无自动上传、合并或注册推送的行为 |

**运行入口**　[apps/web/app/src/app.rs:254-278](../apps/web/app/src/app.rs#L254-L278)、[280-326](../apps/web/app/src/app.rs#L280-L326)、[346-374](../apps/web/app/src/app.rs#L346-L374)、[apps/web/app/src/config.rs:14-34](../apps/web/app/src/config.rs#L14-L34)、[apps/win/src-tauri/src/state.rs:136-162](../apps/win/src-tauri/src/state.rs#L136-L162)、[apps/win/src-tauri/src/lib.rs:161-180](../apps/win/src-tauri/src/lib.rs#L161-L180)、[203-224](../apps/win/src-tauri/src/lib.rs#L203-L224)、[apps/win/ui/src/views/main/mod.rs:150-176](../apps/win/ui/src/views/main/mod.rs#L150-L176)。目前 Web 依赖配置和凭据，Windows 主窗以登录状态分流。新建 `client-core/src/workspace.rs`，由持久的 `LibraryId` 选择 `Local` 或 `Remote`。把当前模式、联网状态、远程登录状态和本地库是否就绪分开。服务端不可达不能自动创建空库或切换数据源。

**效果**　首屏可选“仅在本机使用／连接服务器”。选择本地后不创建远端 token、不注册桌面通道、不请求票据、不轮询 API。可在设置中显式创建另一库或切回原库。Web 需要先装载过静态应用或从本地站点提供构建产物，首次从未访问的网站不能凭空离线启动。

### L2 · 将数据写入与网络传输分开

建议由 `client-core` 返回确定的操作计划，平台执行器承担读写。远程执行器继续调用 `client`，本地执行器实现相同事项语义。不要把令牌、登录、托盘、通知通道、热键等都强塞进本地事项仓库。平台异步能力可以不同，纯规则通过同一组输入输出测试。

| 文件入口 | 准备工作 | 可验证结果 |
| --- | --- | --- |
| [apps/win/src-tauri/src/core/cache.rs:15-28](../apps/win/src-tauri/src/core/cache.rs#L15-L28)、[48-66](../apps/win/src-tauri/src/core/cache.rs#L48-L66)、[72-130](../apps/win/src-tauri/src/core/cache.rs#L72-L130)、[apps/win/src-tauri/src/settings.rs:304-332](../apps/win/src-tauri/src/settings.rs#L304-L332) | 新增 `apps/win/src-tauri/src/core/local_store.rs` 和独立迁移目录。复用现有 SQLite 驱动，按库保存事项、标签、提醒、设置、版本、软删除和调度记录。保留旧快照作缓存，单独命名本地库 | 本机数据无需 server_origin。写失败事务整体回滚，清缓存不删除本地库，重启可恢复 |
| [apps/web/app/src/storage.rs:7-38](../apps/web/app/src/storage.rs#L7-L38)、[apps/web/app/src/store.rs:45-62](../apps/web/app/src/store.rs#L45-L62)、[112-149](../apps/web/app/src/store.rs#L112-L149)、[apps/web/app/src/auth.rs:16-40](../apps/web/app/src/auth.rs#L16-L40) | 新增 `apps/web/app/src/local_store.rs`，用 [IndexedDB 事务](https://developer.mozilla.org/en-US/docs/Web/API/IndexedDB_API) 持久化结构化数据。localStorage 只存轻量偏好和兼容快照。显式处理升级、空间不足、多个标签页的并发写入及变更通知 | 关闭 PWA 后重新打开可编辑完整数据，501 条以上仍完整。公共设备禁用持久缓存的现有约束继续生效 |
| [apps/web/app/public/sw.js:1-44](../apps/web/app/public/sw.js#L1-L44)、[apps/web/app/index.html:17-29](../apps/web/app/index.html#L17-L29)、[apps/web/host/src/lib.rs:93-116](../apps/web/host/src/lib.rs#L93-L116) | 现有安装列表仅含首页、清单和两个图标，其他资源靠运行时缓存。构建时生成带版本的 JS、WASM、CSS 和图标清单，全部就绪才切换，保留旧版本到在用页面可切换。只清理本应用旧缓存。API 和凭据不进入静态缓存 | 首次联网完成安装、关掉页面并断网，从图标和深链均能启动。资源下载中断后仍能使用上版 |
| [crates/protocol/src/ids.rs:14-27](../crates/protocol/src/ids.rs#L14-L27)、[crates/protocol/src/item.rs:60-99](../crates/protocol/src/item.rs#L60-L99)、[113-137](../crates/protocol/src/item.rs#L113-L137)、[apps/server/src/service/items.rs:390-415](../apps/server/src/service/items.rs#L390-L415) | 每个库拥有独立身份、迁移版本和设置。本地生成稳定事项 ID，核对 WASM 随机源。当前服务端在创建时生成 ID，未来导入或同步需持久化本地到服务器 ID 映射，或另行扩展幂等创建协议 | 字段、提醒、历史和深链引用不会因导入重试指向别的记录，不把本地修订号当作远端 rev |
| [apps/server/src/domain/reminder.rs:6-48](../apps/server/src/domain/reminder.rs#L6-L48)、[apps/server/src/domain/quiet_hours.rs:7-56](../apps/server/src/domain/quiet_hours.rs#L7-L56)、[apps/server/src/domain/notification_text.rs:4-97](../apps/server/src/domain/notification_text.rs#L4-L97)、[apps/server/src/service/reminders.rs:46-126](../apps/server/src/service/reminders.rs#L46-L126) | 当本地库需要提醒计算时，将纯触发时间、默认提醒和静默时段规则迁入双方均可依赖的纯模块，优先评估 `crates/protocol/src/reminder_rules.rs`。调度循环、数据库与通道留在各端，服务端不反向依赖 client-core | 同样的日期、时区、提前时间和静默设置算出同一触发时刻。两端都能验证取消、完成、稍后及过期 |

**数据保护**　远程镜像、纯本地库和待提交操作分别命名，使用持久库标识隔离。删除本地库需单独确认。旧的截断或未校验快照只允许预览或显式导入，不能静默升级为完整库。先实现带版本的 JSON 导出、校验、预览和事务导入，包含数据、标签、排序、设置、提醒和删除状态，排除令牌、订阅、密钥及投递凭据。升级前保留可恢复副本，导入失败不影响原库。Web 提示存储配额、备份和清站点数据的影响。按能力申请持久存储，仍需导出备份，参见 [WebKit 存储策略](https://webkit.org/blog/14403/updates-to-storage-policy/)。

### L3 · 独立运行时提醒的能力边界

- **Windows**　复用 [apps/win/src-tauri/src/notify/toast.rs:77-129](../apps/win/src-tauri/src/notify/toast.rs#L77-L129) 和 [apps/win/src-tauri/src/lib.rs:263-299](../apps/win/src-tauri/src/lib.rs#L263-L299)，新增 `core/local_scheduler.rs`。在托盘进程运行时检查本地到期记录，事务认领后交给 Toast，完成和稍后回写本地。以库、提醒和触发批次为幂等依据，休眠恢复后按宽限期补发或标错过。进程已完全退出时不承诺准点投递。如要覆盖退出场景，另行评估系统调度。
- **Web／iOS PWA**　前台展示到期提醒，恢复后列出错过事项。当前 Web Push 需要服务端与上游网关。Service Worker 空闲时可被终止，不能依赖常驻计时器承诺纯离线后台准点提醒，参见 [MDN 的 Worker 生命周期](https://developer.mozilla.org/en-US/docs/Web/API/ServiceWorkerGlobalScope)与 [Apple Web Push](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)。本地库界面明示能力，在用户显式启用联网提醒前不上传内容。
- **避免重复调度**　每个库只有一个调度责任方。本地库转为远程库时先验证导入和调度交接，明确生效时间，停用旧任务后再启用新任务。切换失败保留原库和原调度，重试不得重复排队。

### L4 · 以后再加远程库的离线写入

落点为新增 `crates/client-core/src/outbox.rs` 和两端持久库适配。现有创建幂等检查见 [apps/server/src/service/items.rs:130-167](../apps/server/src/service/items.rs#L130-L167)、[apps/server/src/store/idempotency.rs:21-73](../apps/server/src/store/idempotency.rs#L21-L73)。当前按 session 和 key 查重，事项写入与保存幂等结果分离，不能直接保证跨登录、跨重启的任意操作只执行一次。

1. 在同一事务中保存本地变更和待提交记录，包含库标识、稳定操作 ID、动作、基线版本、顺序、依赖、失败原因。UI 区分已保存、待同步、冲突和失败。
2. 恢复连接时先验证库与身份，补拉确认数据，按依赖顺序重放。新增确认后再发送引用它的编辑或提醒。请求超时先核对，再用原操作 ID 重试。服务端需要操作级幂等和同事务的结果记录，不能假设现有接口已经支持。
3. 同一字段并发修改、远程已删除、本地仍在编辑时保留双方副本供选择。不同字段在证明互不冲突时才自动合并。网络失败退避，鉴权失效暂停，业务冲突不能无限重试。
4. 未发送操作的撤销可以与队列一起原子抵消，已发送但结果不明的操作等待核实，已确认操作使用补偿变更。断网时不清队列，换服禁止重放。第一版可以只做本地库与显式导入导出。


<a id="delivery"></a>
## 9. 建议交付顺序和验证

先在原实现写出能暴露差异的测试，再修复，再把已证明一致的部分提取到共享模块。按可独立验收的行为提交。避免一边替换持久化，一边调整线上通知协议。

| 批次 | 依赖与入口 | 完成标准 |
| --- | --- | --- |
| 1 · 可单独修复 **[DONE]** | C1、C2、A2 的重做回滚、A4 取消解析、N2 关闭反馈 | 先在现有位置补回归测试。用户立即看到正确日期、原文、失败提示和可重试历史 |
| 2 · 数据正确性 **[DONE]** | S1、B1、B2、N3 条件写回，可并行拆分 | 501 条完整、事务内连续修改不丢字段、重开恢复提醒、ACK 不被覆盖 |
| 3 · 统一协议和行为 **[DONE]** | N1、N4、A1、A2，随后 A3、A4 | 旧 SSE 和 SW 兼容，跨窗口历史只执行一次。协议变更先于调用方 |
| 4 · 状态与结构整理（C3 / S2 **[DONE]**） | C3、S2、R1–R3、B3，承接前三批 | 一处管理会话和日期。行为测试可脱离 GUI 跑。单次增量不触发全量读取 |
| 5 · 单机可用 | L1、L2 先做操作和持久化，再接 L3 | 无远程配置，断网启动、编辑、重启、备份恢复、提醒能力提示全部通过 |
| 6 · 可选双向同步 | 仅在明确需要后实施 L4 | 幂等、冲突、设备切换、崩溃重放和调度交接全部通过再启用 |

### 测试入口与具体场景

| 入口 | 新增或补充的断言 |
| --- | --- |
| [crates/ui/src/format.rs:91-118](../crates/ui/src/format.rs#L91-L118)、[crates/ui/src/components/inline_calendar.rs:137-166](../crates/ui/src/components/inline_calendar.rs#L137-L166)、[crates/protocol/src/views.rs:392-430](../crates/protocol/src/views.rs#L392-L430)、[620-686](../crates/protocol/src/views.rs#L620-L686) | 今天同时选中，跨月跨年、闰日、周起始、同月范围、跨日时段、时区切换。共享格式器测试和界面测试分别覆盖 |
| 新增 `crates/client-core/tests/actions.rs`、`calendar.rs`、`sync.rs`，迁移 [apps/web/app/src/history.rs:96-136](../apps/web/app/src/history.rs#L96-L136)、[apps/win/src-tauri/src/core/history.rs:116-171](../apps/win/src-tauri/src/core/history.rs#L116-L171) 的用例 | 一套向量验证两端一致的逆操作、失败保栈、冲突、日期跨界、旧响应和部分缓存。平台测试验证接线而非再复制一套业务规则 |
| [apps/server/tests/api_integration.rs:353-483](../apps/server/tests/api_integration.rs#L353-L483)、[637-732](../apps/server/tests/api_integration.rs#L637-L732)、[790-913](../apps/server/tests/api_integration.rs#L790-L913)、[1001-1078](../apps/server/tests/api_integration.rs#L1001-L1078) | 扩展原子批量与提醒恢复、桌面上线补发、延迟 ACK、已关闭事项、最后一次重试、静默期和过期竞态 |
| [apps/server/tests/api_integration.rs:1079-1208](../apps/server/tests/api_integration.rs#L1079-L1208)、[1209-1268](../apps/server/tests/api_integration.rs#L1209-L1268)、[apps/server/src/notify/web_push.rs:270-344](../apps/server/src/notify/web_push.rs#L270-L344)、[apps/web/app/src/push.rs:387-400](../apps/web/app/src/push.rs#L387-L400) | 保留 Web Push 生命周期、测试发送、410 失效和旧库迁移。增加并发登记、续订碰撞、临时网关错误与部分退订失败 |
| 新增 `apps/web/app/tests/sw-notification.test.mjs`，引用 `crates/protocol/tests/fixtures/` 的通知样本 | 用可控的 SW 环境验证有／无事项、旧格式、未知动作、无窗口、已有窗口、错误路径、导航失败和重复推送。真机另验拒权、授权、锁屏收取、冷启动、退订和退出 |
| 新增 `apps/win/src-tauri/tests/local_library.rs` 与 Web 存储集成测试 | 本地模式阻断所有后端请求，完成新增、修改、撤销、删除、还原、重启、导出再导入。模拟磁盘满、配额不足、升级中断、两窗竞争与清空远程缓存 |

### 本次证据与复核方法

- **已做源码检查。** 对照当前入口、调用方、状态结构、样式、迁移和测试。行号与 `c2635e7` 核对。日历缺字是可读出的渲染行为，Windows 实机具体表现仍需按 C1–C3 区分。
- **内存 SQLite 试验。** 载入 `0001_init.sql` 并从上述 Rust 文件提取实际 SQL，人工模拟调用顺序。完成后只 PATCH open 得到 `open/cancelled`，调用 reopen 得到 `open/pending`。从同一旧值构造两条完整更新，先改标题再改备注，标题回到原值。先 ACK 再执行当前无条件写回可将 `acked` 改回 `queued`。501 条数据从 501 之后查询返回 0 行，无法补回预览漏掉的第 501 条。这些试验仅验证 SQL 和执行顺序，Rust 端到端路径仍需集成测试。
- **SW 模拟。** 用模拟的 registration 和 clients 调用现有 `push` 与 `notificationclick`，确认无窗口时有事项跳转详情，无事项回首页。未通过真实推送网关，未在 iOS 或 Windows 真机操作，也未运行完整 Cargo 测试。
- **实施后执行。** 以下命令从 oDoT 根目录执行，代码迁移时按对应工作区验证。契约变更另导出并审核 `api/openapi.json` 和 [api/CHANGELOG.md:3-7](../api/CHANGELOG.md#L3-L7)。若增加协议字段，同时覆盖旧版载荷与增量升级。

```powershell
pwsh -NoProfile -File scripts/check-decoupling.ps1
cargo test --manifest-path crates/Cargo.toml --workspace
cargo test --manifest-path apps/server/Cargo.toml
cargo test --manifest-path apps/web/Cargo.toml --workspace
cargo test --manifest-path apps/win/Cargo.toml --workspace
cargo check --target wasm32-unknown-unknown --manifest-path apps/web/app/Cargo.toml
cargo check --target wasm32-unknown-unknown --manifest-path apps/win/ui/Cargo.toml
```

### 需要明确的产品选择

- 月历格直接显示“今天／明天”，还是同时提供跨月快捷按钮。建议先保证格内文字可见，快捷按钮作为跨月入口。
- 个人设备退出后是否保留通知，远程撤销是否同步停用该设备的订阅。建议默认停用，允许用户明确保留。
- 独立运行首版是否需要跨设备合并。建议先交付可备份的独立库，远程离线队列后置。
- Windows 进程退出及 PWA 关闭后是否必须保证离线准点提醒。这会影响系统集成与产品范围，不能仅靠现有推送链路承诺。
