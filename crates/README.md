# crates

`crates/` 是 oDoT 三个独立应用（`apps/server`、`apps/web`、`apps/desktop`）唯一共享的 Rust 公共库工作区。

## Crate 说明

- `crates/protocol`（包名 `protocol`）：协议 DTO、强类型 ID、时间封装、错误码、校验函数、深链路由、通知展示模型、分数索引与视图筛选排序（零 IO，支持 native 与 `wasm32-unknown-unknown`）。
- `crates/quickadd`（包名 `quickadd`）：零正则中英文自然语言快速添加解析器与统一提交策略（前后端共用）。
- `crates/client`（包名 `client`）：基于 `/api/v1` 的无状态客户端（`native` / `wasm` 双传输层，支持 Mock `Transport`）。
- `crates/client-core`（包名 `client-core`）：跨端共享纯客户端规则（`action` 事项动作模型、`calendar` 业务时区与跨日刷新、`history` 统一撤销重做与字段差异冲突检测、`notification` 通知交互与深链决策、`sync` 同步分页/410 重建/单飞合并/会话世代；零 IO/UI/DB 依赖）。
- `crates/ui`（包名 `ui`）：基于 Leptos 的受控 UI 组件、共享表单状态机（`forms::ItemFormDraft`）、共享快捷键语义（`shortcuts`）与 `Backend` 抽象（无平台 API）。

仓库根目录的 `assets/`（设计令牌 `tokens.css`、共享组件与表单样式 `components.css`、Lucide SVG 图标）与 `api/`（`openapi.json` 及 `CHANGELOG.md`）与 `crates/` 配套维护。

## 依赖边界

1. 仅允许单向依赖：`apps/*` → `crates/*`，`crates/*` 绝不引用任何应用目录。
2. `apps/server` 只引入 `protocol` 与 `quickadd`。
3. `protocol`、`quickadd` 与 `client-core` 禁止引入 `regex`、`tokio`、`sqlx` 等重依赖；`client-core` 同时禁止引入 UI / 平台 / 网络 / 数据库依赖。

## 本地验证

```bash
cd crates
cargo test
cargo check -p protocol -p quickadd --target wasm32-unknown-unknown
```
