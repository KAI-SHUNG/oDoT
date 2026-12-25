# DoToDo-win 测试与验收清单

本目录记录 `DoToDo-win` 的自动化测试命令、架构解耦检查，以及需要在真实 Windows 11 桌面环境中核对的手工验收项（覆盖 F1–F10）。

## 1. 自动化测试与构建命令

在仓库根目录执行：

```powershell
# 1. 跨端架构与分层解耦检查
.\scripts\check-decoupling.ps1

# 2. 共享协议 / UI / 客户端测试
cargo test --manifest-path DoToDo-shared/Cargo.toml

# 3. Windows 端核心与前端纯逻辑单元测试
cargo test --manifest-path DoToDo-win/Cargo.toml

# 4. 构建前端 WASM 资源包
trunk build --config DoToDo-win\ui\Trunk.toml

# 5. 构建 Windows 桌面可执行文件
cargo build --manifest-path DoToDo-win/Cargo.toml --bin dotodo-win

# 6. 打包 Windows NSIS / MSI 安装包（需要已安装 tauri-cli）
cargo tauri build --config DoToDo-win\src-tauri\tauri.conf.json
```

## 2. 真实 Windows 11 手工验收清单

| 编号 | 场景 | 预期结果 |
| --- | --- | --- |
| W1 | 首次启动与可配置服务器登录 | 未登录时右下偏置弹出窄竖版登录窗（`367 × 607`）；支持填写自定义域名/IP 与端口（如 `http://127.0.0.1:8080`），登录后令牌写入 Windows 凭据管理器，不落盘明文 |
| W2 | 顶部灵动岛默认视觉与零抖动形变 | 顶部居中胶囊（`268 × 30`，15px 全圆角）常驻；按 `Alt+/` 或点击胶囊展开为 `384 × H`（22px 大圆角），不透明度平滑提高便于阅读；展开与收回全程水平零抖动、无黑角、无标题栏、无矩形裁切阴影 |
| W3 | 全键盘工作流与失焦收回 | 展开后光标自动进入顶部输入框（界面零多余按钮）；支持 `↑/↓`、`Space` 完成、`Enter` 行内编辑、`Delete` 软删、`Ctrl+Z` / `Ctrl+Y` 撤销重做；中文输入法组字期间不误触发 `Enter`/`Esc`；按 `Esc` 归还原前台窗口焦点；点击窗外任意位置立即收回且不抢新窗口焦点 |
| W4 | 解锁位置拖动与居中吸附 | 在主窗口「设置」关闭「锁定顶部位置」并保存后，按住收起态胶囊左右拖动可实时移动，拖至居中 `±24px` 自动吸附并亮蓝色细边，松手持久化；重新锁定后禁止拖动 |
| W5 | 托盘静默主窗口与完整 CRUD | 按 `Alt+Shift+/` 或左键点击托盘图标切换窄竖版主窗口（右下偏置、95.5% 微透、隐藏滚动条、5+ 条事项免滚动）；支持快速添加、今天/明天/完成/全部/回收站、新建/编辑表单（日历+时间滚轮）与关闭隐藏回托盘 |
| W6 | 全局快捷键录制与冲突检测 | 在主窗口「设置」点击快捷键录制框，按下新组合键实时调用 `hotkey_record_test` 检测系统占用与本应用自冲突；冲突时提示错误并原子回滚，且不使用 `WH_KEYBOARD_LL`（不干扰 PowerToys `CapsLock -> Esc`） |
| W7 | 原生交互式 Toast 通知 | 服务端 SSE 推送 `notification` 时弹出 Windows 原生 Toast（遵循通知与提示音开关）并回传 `ack(shown)`；点击「完成」直接完成事项、点击「10 分钟后」调用 `snooze(10)`、点击横幅本体唤出主窗口并直达该条目编辑页 |
| W8 | 开机自启与单实例 | 切换设置页「开机静默自启」同步写入/删除 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DoToDo`；应用已运行时再次双击 `dotodo-win.exe` 会直接唤出已有主窗口并退出新进程，不产生双托盘图标 |
