# apps/desktop

跨平台桌面端独立工作区（Windows / Linux）：**顶部灵动岛润毛玻璃微胶囊 + 托盘静默主体（参考手机端）**。
架构与交互规范详见 [docs/06-desktop.md](../docs/06-desktop.md) 与 [docs/08-ui-design.md](../docs/08-ui-design.md)。

## 分批实现清单（每 2 个功能提交 + 解耦检查）

- [x] **F1 · 共享视图逻辑下沉**：将 `is_event_ended` / `today_active_items` / `tomorrow_active_items` / `all_open_items` / `done_items_desc` / `trash_items_desc` 与 `today_tomorrow_summary` 下沉至 `protocol::views`，Web 端改为复用共享实现。
- [x] **F2 · 独立工作区骨架 + 核心纯逻辑层**：`apps/win` 独立工作区、`settings.rs`、`island/state_machine.rs`、`island/geometry.rs`、`core/history.rs`、`ui/src/keymap.rs` 及全套单元测试，并补齐 `scripts/check-decoupling.*` 对 Win 端的分层边界检查。
- [x] **F3 · 网络、凭据、增量同步与本地 SQLite 缓存**：`core/api.rs`、`core/credential.rs`、`core/store.rs`、`core/cache.rs`、`core/sync.rs`、`core/sse.rs`（支持含端口的可配置 `server_url` 与按 origin 隔离缓存/凭据）。
- [x] **F4 · Tauri 2 应用壳、静默托盘与全局快捷键**：`island`/`main` 双窗口、`tray.rs`、`hotkeys.rs`（可配置 `Win+/`、`Win+Shift+/`，含自冲突与系统冲突检测及失败自动回滚）、`capabilities`、`state.rs` 与 `commands/*`。
- [x] **F5 · Win32 灵动岛原生控制与润毛玻璃特效**：焦点捕获/归还（`GetForegroundWindow`/`SetForegroundWindow`）、失焦收折、`WS_EX_NOACTIVATE`、`window-vibrancy` 亚克力/Mica、全屏检测、`island/mod.rs`。
- [x] **F6 · 顶部灵动岛前端视图与弹性形变动画**：`ui/src/bridge.rs`、`backend.rs`（实现 `ui::Backend`）、`views/island.rs`、`components/island_list.rs`、`island_actions.rs`、`styles/island.css`（润玻璃 + 白色隔色蒙版 + 弹性形变 + 零多余按钮 + 光标选中 `Ctrl+Z`/`Ctrl+Y`）。
- [ ] **F7 · 托盘静默主体前端（参考手机端）**：`views/main/{home,list,item_form,login}.rs`、`styles/main.css`。
- [ ] **F8 · 主体内置设置页**：`views/main/settings.rs`（锁定位置、润玻璃通透度/白蒙版、快捷键录制、主题、通知与账号）。
- [ ] **F9 · Windows 原生交互式 Toast 通知**：`notify/toast.rs`（完成 / 稍后 10 分钟 / 点击定位与去重）。
- [ ] **F10 · 开机自启、单实例、打包配置与验收清单**：`autostart`、`single-instance`、NSIS/MSI 配置与 `tests/README.md`。

## 本地测试与检查

```powershell
cargo test --manifest-path apps/desktop/Cargo.toml
cargo check --target wasm32-unknown-unknown --manifest-path apps/desktop/ui/Cargo.toml
.\scripts\check-decoupling.ps1
```
