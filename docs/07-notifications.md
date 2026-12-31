# 07 · 通知系统设计

通知系统的核心原则是**“服务端单一调度 + 多通道并行扇出 + 幂等去重”**：提醒只由 `odot-server` 计时并生成一次通知事件，再通过抽象通道（`Notifier` trait）并行投递到所有已启用的终端（多台 iPhone Bark、多台 Windows 浮窗、以及未来扩展的 Webhook）。

## 1. 端到端链路

```mermaid
flowchart LR
  subgraph Scheduler["odot-server · 调度"]
    REM["reminders 表<br/>state=pending"] --> CLAIM["claim_due_reminders()<br/>原子认领 pending→fired"]
    CLAIM --> NOTIF["notifications 表<br/>UNIQUE(reminder_id)"]
  end

  subgraph Dispatcher["odot-server · 投递器"]
    NOTIF --> QH{"静默时段检查"}
    QH -- "放行 / critical" --> FAN["扇出到启用通道<br/>写 deliveries(queued)"]
    QH -- "非紧急且在静默时段" --> DELAY["写 deliveries(queued)<br/>next_attempt_at = 静默结束"]
    FAN --> WORKER["投递工作池<br/>并发上限 8"]
    DELAY --> WORKER
    WORKER -- "失败且 attempts < 5" --> RETRY["指数退避重新入队"]
    RETRY --> WORKER
  end

  subgraph Channels["多端通道"]
    WORKER --> BARK["BarkNotifier<br/>HTTP POST /push"]
    WORKER --> WEBPUSH["WebPushNotifier<br/>RFC 8291/8292 VAPID"]
    WORKER --> DESK["DesktopNotifier<br/>EventHub → SSE"]
    WORKER --> HOOK["WebhookNotifier<br/>HTTP POST"]
  end

  BARK --> IOS["iPhone 1 / iPhone 2<br/>Bark App"]
  WEBPUSH --> IOSPWA["iPhone PWA / 浏览器<br/>iOS 原生系统通知"]
  DESK --> WIN1["Windows 公司电脑<br/>WinRT Toast"]
  DESK --> WIN2["Windows 家用电脑<br/>WinRT Toast"]
```

## 2. 提醒触发与正文生成

### 2.1 触发与认领

- 调度器只依赖 `reminders.fire_at`（计算规则见 [03-data-model §3.4](03-data-model.md)）。
- 到点后单事务执行：
  1. `UPDATE reminders SET state = 'fired' WHERE state = 'pending' AND fire_at <= :now RETURNING …`
  2. 为每条认领成功的提醒在 `notifications` 表插入一行（`reminder_id` 唯一约束防止任何并发或重启导致的重复生成）。
  3. 仅当关联条目满足 `status = 'open' AND deleted_at IS NULL` 时才生成通知；若条目已完成或删除，提醒直接改写为 `cancelled`。

### 2.2 通知分级（`level`）

| `level` | 来源规则 | Bark 映射 | Windows Toast 行为 |
| --- | --- | --- | --- |
| `passive` | 低优先级（`priority = 1`）或全天待办默认提醒 | `level = "passive"`（静默入列表，不亮屏） | 静默 Toast |
| `active` | 普通待办（`priority = 0 / 2`） | `level = "active"`（亮屏+声音） | 标准 Toast |
| `time_sensitive` | 日程（`kind = event`）或高优先级（`priority = 3`） | `level = "timeSensitive"`（穿透专注模式） | 标准 Toast + 优先提示 |
| `critical` | 预留（高危/强提醒，未来显式勾选） | `level = "critical"` | 强提醒 Toast，不受静默时段拦截 |

通道自身可配置 `level_override`（例如某台备用机固定为 `passive`）。

### 2.3 文案生成（`domain::notification_text`）

纯函数生成，保证 Bark 与 Windows 看到的文案统一且简洁：

| 条目形态 | `title` | `body` 示例 |
| --- | --- | --- |
| 日程（时间区间，提前 60 分钟） | `牙医` | `14:00–15:00 · 1 小时后开始` |
| 日程（准时触发） | `周会` | `10:00–11:00 · 现在开始` |
| 待办（具体时刻，提前 15 分钟） | `交周报` | `18:00 截止 · 还有 15 分钟` |
| 待办（仅日期） | `还信用卡` | `今天截止` |
| 无日期待办（绝对时间提醒） | `给家里打电话` | `定时提醒` |
| 稍后提醒（`is_snooze = 1`） | 原标题 | `稍后提醒 · 原正文` |
| 宕机宽限内补发 | 原标题 | `原正文（延迟送达）` |

若条目有备注且长度 > 0，正文第二行截取前 60 字符附注（过滤换行）。

## 3. 通道抽象（`Notifier` trait）

```rust
// apps/server/src/notify/mod.rs
#[async_trait]
pub trait Notifier: Send + Sync {
    fn channel_type(&self) -> ChannelType;
    fn validate_config(&self, raw: &serde_json::Value) -> Result<(), ValidationError>;
    async fn send(&self, ctx: &DeliveryContext) -> Result<SendOutcome, NotifyError>;
}

pub enum SendOutcome {
    /// 已投递给上游（如 Bark 返回 200）
    Sent,
    /// 已通过 SSE 推送给在线客户端，等待 ack
    PushedPendingAck,
    /// 桌面端当前离线，保持 queued 等待重连触发或到期过期
    DeferredOffline,
}

pub enum NotifyError {
    Transient(String),           // 网络超时、5xx、429、桌面端离线测试 → 允许重试（不自动禁用）
    Permanent(String),           // 配置参数错误等永久失败 → 立即标记 failed
    SubscriptionExpired(String), // 上游确认订阅/Key 已失效（WebPush 404/410、Bark 无效 device_key、Webhook 410）→ 标记 failed 并自动禁用通道
}
```

扩展新通道（如 Webhook、ntfy、Telegram、SMTP）只需新增实现并注册到 `NotifierRegistry`，调度器、重试队列与数据库表无需改动。

## 4. iOS Bark 通道（`BarkNotifier`）

### 4.1 配置结构

```json
{
  "server": "https://api.day.app",
  "device_key": "你的 Bark Key（存库加密，接口返回脱敏）",
  "level": "time_sensitive",
  "sound": "minuet",
  "group": "oDoT",
  "icon": null,
  "is_archive": true,
  "call": false,
  "encryption": null
}
```

- 支持官方 `https://api.day.app` 与用户自建 Bark 服务器（必须是 `https://`；内网自建允许通过服务端配置开启 HTTP 白名单）。
- 可添加多个 Bark 通道（例如“我的 iPhone”、“iPad”），分别独立启停；相同规范化 `(server, device_key)` 重复提交时按确定性哈希幂等更新原通道，不会产生重复记录。

### 4.2 请求格式

统一使用 Bark 的 `POST /push` JSON 接口，避免 `device_key` 与标题出现在 URL 路径和访问日志中：

```http
POST https://api.day.app/push
Content-Type: application/json; charset=utf-8

{
  "device_key": "<device_key>",
  "title": "牙医",
  "body": "14:00–15:00 · 1 小时后开始",
  "level": "timeSensitive",
  "group": "oDoT",
  "isArchive": "1",
  "sound": "minuet",
  "url": "https://todo.example.com/item/0193f5c2-7a1e-7c4b-9d0e-1f2a3b4c5d6e",
  "icon": "https://todo.example.com/icons/icon-192.png"
}
```

- 点击 iOS 通知即可通过 `url` 跳回网页（或主屏幕 PWA）的 `/item/{id}` 深链，直接查看或勾选完成。
- **可选端到端加密**：当 `encryption` 配置了 `{ "algorithm": "AES-128-CBC", "key": "...", "iv": "..." }` 时，将 `{ title, body, group, url, ... }` 序列化后加密填入 `ciphertext` 字段，同时清掉外层 `title`/`body`，防止第三方 Bark 节点窥探日程内容。

### 4.3 响应判定

| Bark 响应 | 归类 | 处理 |
| --- | --- | --- |
| HTTP 200 且 JSON `code == 200` | `Sent` | 标记 `sent` |
| HTTP 404 / 410，或 `400` / JSON `code == 400` 返回 `device token` 不存在 | `SubscriptionExpired` | 标记 `failed` 并自动禁用该通道（`enabled = 0`），设置页标示「已失效」 |
| 其他 HTTP 400 参数错误 | `Permanent` | 标记 `failed`，不再重试 |
| HTTP 429 / 5xx / 连接或读写超时（10s） | `Transient` | 按退避策略重试 |

> Webhook 通道收到 HTTP `410 Gone` 时同样归类为 `SubscriptionExpired` 并自动禁用该通道。

## 4.5 iOS / 浏览器 PWA 原生通知通道（`WebPushNotifier`）

适用于 **iOS 16.4+ 添加到主屏幕（PWA）** 以及桌面/Android 现代浏览器，直接走苹果 `web.push.apple.com` 等系统推送网关弹出原生通知，无需安装第三方 App，且与 Bark 通道并行共存。

- **VAPID 密钥零配置管理**：服务端首次启动时自动生成 P-256 密钥对并持久化到 `<data_dir>/vapid.key`（Unix 权限 `0600`，也可通过 `ODOT_VAPID_PRIVATE_KEY` 覆盖）；前端通过 `GET /api/v1/channels/web-push/public-key` 获取 65 字节未压缩公钥用于 `pushManager.subscribe`。
- **唯一设备标识与去重**：前端为每个浏览器/PWA 安装实例生成持久化 `device_id`（非公共设备存于 `localStorage` `odot.device.v1`，退出登录不清除；公共设备存于 `sessionStorage`）。配置结构为 `{ "endpoint": "...", "p256dh": "...", "auth": "...", "device_id": "<uuid>" }`；`p256dh` 与 `auth` 入库前使用 `SecretBox`（XChaCha20-Poly1305）加密，API 返回脱敏。服务端优先按 `device_id` 唯一去重，兼容旧端按 `endpoint` 哈希平滑升级；当 iOS/浏览器静默轮换 `endpoint` 时，设置页检测到变化会自动静默同步更新原通道，避免产生重复条目。
- **加密与投递**：严格遵循 RFC 8291 / RFC 8188（`Content-Encoding: aes128gcm`）与 RFC 8292（`Authorization: vapid t=<ES256 JWT>, k=<pub>`），附带 `TTL`（默认 86400s）与 `Urgency`（`passive → low`、`active → normal`、`time_sensitive/critical → high`）。
- **过期自动清理**：上游推送服务返回 HTTP `404` 或 `410 Gone` 时视为订阅失效，标记本次投递失败并自动禁用该通道（`enabled = 0`），引导用户在设置页重新开启。
- **点击深链**：`sw.js` 收到 `push` 后必须展示可见通知（满足 iOS Safari 规范），点击通知后聚焦已有窗口或打开 `/item/{id}`。

## 5. 桌面通知通道（`DesktopNotifier`）

### 5.1 生命周期与绑定

1. `apps/desktop` 首次启动时在本地 `settings.toml` 自动生成持久化 `device_id`（UUID），登录后调用 `POST /api/v1/channels`（`type: "desktop"`, `name: "<计算机名>"`, `config: { "platform", "device_id" }`）。
2. 服务端将其与当前 `session_id` 唯一绑定（`idx_channels_desktop_session`）并按 `device_id` 写入唯一去重键（`idx_channels_type_dedup_key`）：
   - 同一会话重复注册幂等更新原通道；
   - 同一台电脑退出/重登换发新会话（或修改设备名）时按 `device_id` 自动重新绑定原通道并恢复启用，避免累积失效重复条目；
   - 两台碰巧同名（如默认主机名）但不同 `device_id` 的电脑（或两台未升级旧客户端的在线会话）彼此独立，绝不互相顶号抢占。
3. **区分关机与失效**：
   - 电脑正常关机/休眠但会话未过期时，通道**保持 `enabled = 1`**，提醒投递进入 `DeferredOffline` 队列等待开机补发；手动调用 `POST /channels/{id}/test` 会诚实返回 `502` 提示设备当前离线，但**不会**禁用通道。
   - 当会话被主动登出/吊销、超过 90 天过期、因修改密码导致 `password_epoch` 失效或 `session_id` 缺失时，服务端在列表查询、调度认领和启动对账阶段自动将其置为 `enabled = 0`。

### 5.2 在线推送与离线补发

- **在线时**：`DesktopNotifier` 通过 `EventHub` 向该 `session_id` 发送 `event: notification`，将投递状态置为 `sent`（或记录 `pushed_at` 等待 30s 内 `ack`）。
  - 客户端弹出 WinRT Toast 后立即回报 `POST /notifications/{id}/ack { "channel_id", "action": "shown" }` → 服务端把 `deliveries.state` 更新为 `acked`。
  - 若 30 秒内未收到 `ack`（可能发生半开连接），投递器按退避重试一次；客户端基于 `notification_id` 去重，不会重复弹窗。
- **离线时**：`DesktopPresence` 显示该会话无活跃 SSE 连接 → 返回 `DeferredOffline`，投递保持 `queued`。
  - 当关联条目被完成或软删除时，该条目下所有处于 `queued` 的待投递记录立即置为 `expired`；投递前也会再次核验条目仍为 `open` 且未删除，避免已完结条目在重连后误弹窗。
  - 当同一条目在离线/静默期间产生多条 `queued` 投递（如未完成待办的每小时重复提醒）时，新投递入队及桌面端重连唤醒时均会按 `(channel_id, item_id)` 折叠为仅保留最新 1 条，其余旧记录置为 `expired`，保证刚开机/重连时同一条目最多提醒一次。
  - 超过 TTL（默认 `desktop_offline_ttl_hours = 12h`）的投递在派发前直接标记 `expired`，避免久未开机后弹出一堆过期弹窗。
  - 客户端收到 `notification` 时若本地已展示过、对应条目已完成/删除、或属于本次刚开机/重连补发中同一条目的重复通知，均不弹窗并静默回传 `ack(dismissed)` 终止服务端重推。

## 6. 多端投递与联动

- **并行扇出**：一条提醒触发时，服务端查出所有 `enabled = 1` 的通道（例如 1 台 iPhone Bark + 2 台 Windows 电脑），各自生成一条 `deliveries` 记录并并发投递。
- **跨端状态联动**：
  - 用户在 Windows Toast 上点击“完成” → 调用 `POST /items/{id}/complete` → 服务端把条目改为已完成、取消该条目剩余未触发的提醒，并广播 `changed` 让所有打开的网页和另一台 Windows 同步勾选。
  - 用户点击“10 分钟后” → 调用 `POST /notifications/{id}/snooze { "minutes": 10 }` → 服务端为该条目新增一条 `trigger = At(now + 10m), is_snooze = 1` 的提醒，10 分钟后再次按所有启用通道提醒。
  - 用户在网页端已经勾选完成某条目，该条目的待触发提醒在完成瞬间即被取消，所有端都不会再收到打扰。

## 7. 静默时段（Quiet Hours）

当全局设置启用 `quiet_hours`（例如 `23:00`–`07:30`，按 `settings.timezone` 判断）：

| 场景 | 行为 |
| --- | --- |
| 普通提醒（`passive / active / time_sensitive`）落在静默时段 | 投递不丢弃，而是将 `deliveries.next_attempt_at` 设为静默时段结束时刻（`07:30`）；到期时若条目仍未完成则集中送达 |
| `level == critical` 且 `allow_critical == true` | 立即投递，不受静默时段限制 |
| `POST /channels/{id}/test` | 始终立即发送，不受静默时段限制 |

## 8. 重试、退避、熔断与去重

| 机制 | 规则 |
| --- | --- |
| **退避策略** | 最多 5 次：`10s → 30s → 90s → 270s → 810s`（×3 并加 ±15% 随机抖动），累计约 20 分钟 |
| **永久错误** | 如 Bark 400、无效配置，立即 `failed`，不浪费重试 |
| **单通道连续失败告警** | 某通道连续失败 ≥ 10 次后，通道状态在 `GET /channels` 中标记 `last_delivery.ok = false` 并在网页/Win 设置页高亮红点提示；不自动删除配置 |
| **三重去重** | ① `notifications.reminder_id UNIQUE`（一次提醒只建一条通知）<br>② `deliveries (notification_id, channel_id) UNIQUE`（一通知对一通道只投递一条记录）<br>③ `apps/desktop` 本地 `cache.db` 记录最近 500 个已展示 `notification_id` |
| **并发保护** | 投递工作池限制最大并发 8、出站 HTTP 超时 10s，防止慢上游拖垮服务端 |

## 9. 可观测性

- 网页端“设置 → 通知 → 最近记录”（`GET /notifications?limit=50`）展示每条通知的时间、关联条目、各通道投递状态（已送达 / 已确认 / 队列中 / 失败及原因）。
- 每个通道旁都有“发送测试”按钮（`POST /channels/{id}/test`），即时验证 Bark Key、自建地址或 Windows Toast 是否可用。
