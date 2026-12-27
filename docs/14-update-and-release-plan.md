# 14 · 跨端更新提示、泛用运维更新与 CLI/TUI 演进计划

> 目标：在严格遵守 [AGENTS.md](../AGENTS.md) 与 [01-architecture.md](01-architecture.md) 解耦红线（D1–D8）的前提下，建立覆盖 **`apps/server`、`apps/web`、`apps/desktop` 以及未来 `apps/cli` / `apps/tui`** 的统一更新架构——**版本发现共享一套契约，升级执行按终端形态与安装来源分治**。

状态：规划定稿（面向 `dev` / `v1.1+` 迭代） · 基线：`v1.0.0`

---

## 1. 背景与现状诊断

### 1.1 当前已有基础

- **桌面端手动检查更新**：`apps/desktop/src-tauri/src/core/updater.rs` + `apps/desktop/ui/src/components/update_section.rs` 已实现点击“检查更新”调用 GitHub Releases API 并在浏览器打开下载直链。
- **多平台发布流水线**：`.github/workflows/release.yml` 已在 Tag `v*` 推送时产出：
  - `odot-server-linux-x86_64.tar.gz`、`odot-web-host-linux-x86_64.tar.gz`
  - Windows NSIS（`.exe`）/ MSI（`.msi`）
  - Linux AppImage / `.deb` / `.rpm`
  - `SHA256SUMS.txt`
- **协议握手基础**：`GET /api/v1/meta` 已具备 `api_version` 与 `min_client_version` 字段。

### 1.2 当前缺口与痛点

1. **直接查 GitHub REST API 的局限**：匿名限流 60 次/小时/IP（共享出口或高频 CLI 易触发 403），且靠文件名后缀匹配产物在未来新增 `cli`/`tui` 与多架构包后会变脆。
2. **更新逻辑耦合在 `apps/desktop`**：SemVer 比较、资产匹配与节流规则尚未下沉到共享层，未来新增 `apps/cli` / `apps/tui` 或 `apps/server` 检查更新时会产生重复代码。
3. **桌面端缺少低频自动提示**：目前仅支持手动点按钮检查，用户不易感知新版本。
4. **`scripts/update.sh` 不适合泛用自托管用户**：
   - 无敏信息泄露风险，但强依赖服务器安装 Rust/Trunk 现场源码编译（低配 VPS 易 OOM 且耗时久）；
   - 包含无条件 `git checkout -- .`（可能抹掉本地修改）；
   - 二进制路径假设源码 `target/release/`，与 [11-deployment.md](11-deployment.md) 约定的 `/usr/local/bin/` 不一致；
   - 缺少按组件更新（仅 server / 仅 web）、SHA256 校验与探活失败自动回滚。
5. **Web PWA 缓存滞后**：服务端更新前端静态产物后，iOS PWA / 浏览器缺少 Service Worker 新版本就绪的刷新提示。

---

## 2. 总体架构：统一版本真源 + 分层纯规则 + 按端分治

```mermaid
flowchart TB
  CI[".github/workflows/release.yml<br/>生成 manifest.json + SHA256SUMS.txt"] --> CDN["GitHub Releases 静态直链<br/>.../releases/latest/download/manifest.json<br/>（零 API 限流，支持镜像覆盖）"]

  subgraph Shared["crates/client-core/src/update.rs（纯函数，零 IO）"]
    RULES["SemVer 比较 · 24h 节流策略<br/>资产 OS/Arch 匹配 · InstallMethod 决策<br/>ODOT_NO_UPDATE_CHECK 抑制规则"]
  end

  CDN --> DESK["apps/desktop<br/>延迟静默检查 + 主窗角标/托盘提示"]
  CDN --> CLI["未来 apps/cli & tui<br/>TTY stderr 单行提示 / 状态栏徽标<br/>odot self-update 或包管理器指引"]
  CDN --> SRV["apps/server（可选低频缓存）<br/>随 /api/v1/meta 提示服务端新版"]
  CDN --> OPS["scripts/update.sh（泛用运维）<br/>Release 包 + SHA256 + 原子替换 + 回滚"]

  DESK --> RULES
  CLI --> RULES
  WEB["apps/web<br/>SW updatefound 刷新提示 + 读取 /meta"] -. "HTTP" .- SRV
```

### 硬性设计边界

1. **版本提示（软提示）与协议不兼容（硬告警）严格分离**：
   - 软提示来自 `manifest.json`，用户可随时关闭自动检查或忽略指定版本；
   - 硬告警来自 `GET /api/v1/meta` 的 `min_client_version`，仅在出现破坏性协议变更时提示升级。
2. **绝不打扰核心交互**：
   - 桌面端**顶部灵动岛（`island`）严禁出现任何更新红点、横幅或按钮**；
   - CLI 在非 TTY、管道、`--json` 或脚本模式下**严禁输出任何更新提示**，且交互模式仅写入 `stderr`（永不污染 `stdout`）；
   - 服务端进程**绝不自动在线覆盖自身二进制**，生产升级必须由管理员显式触发。
3. **全局隐私/离线开关**：所有客户端与运维脚本统一尊重环境变量 `ODOT_NO_UPDATE_CHECK=1` 与本地设置开关，关闭后零外联请求。

---

## 3. 统一发布清单契约（`manifest.json`）

在 `.github/workflows/release.yml` 的 `publish-release` Job 中，聚合所有构建产物并生成 `manifest.json` 上传至 Release 资产，默认拉取地址：

```text
https://github.com/KAI-SHUNG/oDoT/releases/latest/download/manifest.json
```

支持通过环境变量 `ODOT_UPDATE_MANIFEST_URL` 覆盖为自建镜像或内网源。

### 3.1 Schema 约定（向后兼容，客户端禁止 `deny_unknown_fields`）

```json
{
  "schema_version": 1,
  "tag": "v1.1.0",
  "published_at": "2027-01-15T08:00:00Z",
  "release_url": "https://github.com/KAI-SHUNG/oDoT/releases/tag/v1.1.0",
  "api_version": 1,
  "min_client_version": {
    "web": "1.0.0",
    "desktop": "1.0.0",
    "cli": "1.0.0"
  },
  "components": {
    "server": {
      "version": "1.1.0",
      "artifacts": [
        {
          "os": "linux",
          "arch": "x86_64",
          "format": "tar.gz",
          "name": "odot-server-linux-x86_64.tar.gz",
          "url": "https://github.com/KAI-SHUNG/oDoT/releases/download/v1.1.0/odot-server-linux-x86_64.tar.gz",
          "sha256": "<64-hex>"
        }
      ]
    },
    "web_host": {
      "version": "1.1.0",
      "artifacts": [
        {
          "os": "linux",
          "arch": "x86_64",
          "format": "tar.gz",
          "name": "odot-web-host-linux-x86_64.tar.gz",
          "url": "https://github.com/KAI-SHUNG/oDoT/releases/download/v1.1.0/odot-web-host-linux-x86_64.tar.gz",
          "sha256": "<64-hex>"
        }
      ]
    },
    "desktop": {
      "version": "1.1.0",
      "artifacts": [
        { "os": "windows", "arch": "x86_64", "format": "nsis", "name": "oDoT_1.1.0_x64-setup.exe", "url": "...", "sha256": "..." },
        { "os": "windows", "arch": "x86_64", "format": "msi",  "name": "oDoT_1.1.0_x64_en-US.msi", "url": "...", "sha256": "..." },
        { "os": "linux",   "arch": "x86_64", "format": "appimage", "name": "oDoT_1.1.0_amd64.AppImage", "url": "...", "sha256": "..." },
        { "os": "linux",   "arch": "x86_64", "format": "deb",  "name": "oDoT_1.1.0_amd64.deb", "url": "...", "sha256": "..." },
        { "os": "linux",   "arch": "x86_64", "format": "rpm",  "name": "oDoT-1.1.0-1.x86_64.rpm", "url": "...", "sha256": "..." }
      ]
    },
    "cli": {
      "version": "1.1.0",
      "artifacts": []
    }
  }
}
```

### 3.2 跨端资产命名规范

| 组件 | 资产命名模板 |
| --- | --- |
| 服务端 | `odot-server-{os}-{arch}.tar.gz`（含二进制与 `odot-server.example.toml`） |
| 网页静态托管 | `odot-web-host-{os}-{arch}.tar.gz`（含二进制与 `dist/`） |
| 桌面端 | Tauri 原生命名（NSIS `.exe`、`.msi`、`.AppImage`、`.deb`、`.rpm`） |
| 未来 CLI / TUI | `odot-cli-{os}-{arch}.tar.gz`（Linux/macOS）与 `odot-cli-{os}-{arch}.zip`（Windows） |

---

## 4. 共享纯规则层设计（`crates/client-core/src/update.rs`）

严格保持 `crates/client-core` 零 IO / 零网络 / 零 UI 依赖约束，从 `apps/desktop/src-tauri/src/core/updater.rs` 下沉并扩展为跨客户端统一纯规则模块：

- **数据类型**：
  - `UpdateComponent`：`Desktop` | `Cli` | `Server` | `WebHost`
  - `InstallMethod`（编译期环境变量 `ODOT_INSTALL_METHOD` 注入，默认 `Standalone`）：
    - `Standalone`（直接下载二进制 / NSIS / AppImage）
    - `Deb` / `Rpm` / `Homebrew` / `Winget` / `Scoop` / `Cargo` / `Docker`
  - `ReleaseManifest` / `ComponentRelease` / `ReleaseArtifact`（响应类型禁止 `deny_unknown_fields`）
  - `UpdatePolicyConfig`：`auto_check: bool`、`check_interval_secs: u64`（默认 `86_400`）、`ignored_version: Option<String>`、`last_checked_at: Option<i64>`
  - `UpdateDecision`：
    - `SkipCheck`（禁用或未过节流窗口）
    - `UpToDate`
    - `NotifyAvailable { latest_version, release_url, artifact, action: UpgradeAction }`
  - `UpgradeAction`：
    - `SelfUpdate(ReleaseArtifact)`（独立二进制 CLI / TUI）
    - `OpenDownload { url, release_url }`（桌面安装包）
    - `PackageManagerHint { command: String, release_url: String }`（如 `brew upgrade odot`、`winget upgrade KAI-SHUNG.oDoT`、`sudo apt upgrade odot`）
- **核心纯函数（全单测覆盖）**：
  - `parse_semver` / `is_newer_version`
  - `should_auto_check(now_epoch, policy, env_disabled)`
  - `select_artifact(manifest, component, os, arch, preferred_formats)`
  - `evaluate_update(current_version, manifest, component, install_method, os, arch, policy)`

> 注：`apps/server` 遵守 D3 不依赖 `client-core`；服务端若需读取 `manifest.json`，仅需极小结构体或后续评估是否把 `SemVer` 比较放入 `protocol`（默认优先保持 `protocol` 聚焦业务 API 契约，不无故膨胀）。

---

## 5. 各端落地方案

### 5.1 泛用服务端与网页托管更新脚本（`scripts/update.sh`）

将当前仅适用于源码目录编译的 `scripts/update.sh` 重构为面向所有自托管用户的标准升级脚本：

- **默认模式（Release 预编译包，零 Rust 编译依赖）**：
  1. 支持参数：`--component all|server|web`（默认 `all`）、`--version latest|v1.x.x`（默认 `latest`）、`--bin-dir /usr/local/bin`、`--web-dist /var/www/odot`（或随 `odot-web-host` 同目录）、`--dry-run`、`--from-source`。
  2. 拉取 `manifest.json`（或指定 Tag 的 `SHA256SUMS.txt`）与对应压缩包到临时目录。
  3. **强制校验 SHA256**（校验不通过立即中止，不动现网文件）。
  4. 备份当前运行二进制为 `*.bak`（及旧 `dist` 目录），使用 `install` / `mv` 原子替换。
  5. 重启对应 systemd 服务（服务名支持 `ODOT_SERVER_SERVICE` / `ODOT_WEB_SERVICE` 覆盖）。
  6. 轮询健康检查（默认 `http://127.0.0.1:8081/api/v1/readyz` 与 `http://127.0.0.1:8080/config.json`，端口可配置，超时 15s）。
  7. **探活失败自动回滚**：恢复 `.bak` 并再次重启，输出明确错误码与 `journalctl` 排查提示。
- **可选 `--from-source` 模式**：
  - 保留给开发者在含 Rust/Trunk 环境的机器上源码更新；
  - 移除破坏性 `git checkout -- .`，改为先检查 `git status --porcelain`，工作区不干净时中止并提示用户处理。
- **配套容器发布（可选增强）**：在 `release.yml` 增设 GHCR 镜像构建（`ghcr.io/kai-shung/odot-server` 与 `odot-web`），与 [11-deployment.md §5](11-deployment.md) 的 Docker Compose 方案对齐。

### 5.2 桌面端（`apps/desktop`）：静默低频检查 + 克制提示

1. **配置与状态（`apps/desktop/ipc-types` + `settings.rs`）**：
   - 在 `LocalSettings` 新增 `UpdateSettings`：`auto_check: bool`（默认 `true`）、`ignored_version: Option<String>`、`last_checked_at: Option<i64>`。
2. **后台检查任务（`apps/desktop/src-tauri`）**：
   - 应用启动后延迟 20 秒，在后台异步评估 `should_auto_check`；满足条件时拉取 `manifest.json`（失败时可按需回退 GitHub Releases API 或静默记录 debug 日志，不弹错误打扰用户）。
   - 检测到未被忽略的新版本时，更新内存状态、向 `main` 窗口广播 `update://available` 事件，并在托盘菜单顶部动态展示 `发现新版本 vX.Y.Z…` 菜单项。
3. **前端克制展示（`apps/desktop/ui`）**：
   - **灵动岛（`island`）**：零变动，保持绝对极简。
   - **主窗口（`main`）**：右上角设置按钮（⚙）右上角亮 6px 主题蓝提示点；进入「设置 → 版本与更新」可查看版本说明、点击「下载更新」「更新日志」或「忽略此版本」，并可切换「启动时自动检查更新」开关。
4. **后续演进（v1.2+ 可选）**：
   - 如需应用内自动下载并静默重启替换，可在 `Standalone`（NSIS / AppImage）构建上接入 `tauri-plugin-updater` 与签名密钥；`.deb` / `.rpm` 构建保持 `InstallMethod::Deb/Rpm`，走系统包管理器指引。

### 5.3 Web 端与 PWA（`apps/web`）

1. **Service Worker 静态资源更新提示**：
   - 在 `apps/web/app/src/push/browser.rs` 或独立 `src/sw_update.rs` 监听 SW `updatefound` / `waiting` 状态；
   - 新版前端就绪后，通过共享 `ToastPill` 展示温和提示：`网页端已更新 · 点击刷新`（点击发送 `SKIP_WAITING` 并 `location.reload()`），解决 iOS PWA 长期停留在旧静态缓存的问题。
2. **服务端版本展示（可选）**：
   - `odot-server` 可选配置 `[update] check_enabled = false`（默认关闭或低频 24h 缓存，由管理员按需开启），若启用则在 `GET /api/v1/meta` 附带可选字段 `latest_server_version`；Web 设置页仅作只读信息展示。

### 5.4 未来 CLI 与 TUI（规划 `apps/cli` — 单二进制同时承载子命令与 `odot tui`）

> 建议未来将 CLI 与 TUI 合并为同一个独立工作区 `apps/cli`（单二进制 `odot`，默认命令行子命令，`odot tui` 进入全屏终端界面），仅依赖 `crates/protocol`、`crates/quickadd`、`crates/client`、`crates/client-core`，实现真正的零代码冗余。

1. **版本检查铁律**：
   - 共享缓存文件：`~/.cache/odot/update.json`（Windows：`%LOCALAPPDATA%\oDoT\update.json`），记录 `checked_at` 与最新 `manifest` 摘要，24 小时节流；
   - 非阻塞：CLI 执行业务命令时仅在后台线程/子任务刷新过期缓存，当前命令只读已有缓存（零额外延迟）；
   - **严格 TTY 与流隔离**：仅当 `stderr.is_terminal()` 为真、未传 `--json`/`--quiet`、且未设置 `ODOT_NO_UPDATE_CHECK=1` 时，在命令结束后向 `stderr` 输出单行提示；
   - **TUI 展示**：仅在底部状态栏右侧显示紧凑徽标（如 `↑ v1.1.0`），不弹窗、不抢键盘焦点。
2. **`odot self-update` 子命令**：
   - 先读取编译期 `ODOT_INSTALL_METHOD`：
     - 若为 `Homebrew` / `Winget` / `Scoop` / `Deb` / `Rpm` / `Cargo`：打印对应包管理器升级命令并正常退出（除非用户显式加 `--force`）；
     - 若为 `Standalone`：下载 `manifest.json` 对应 `os/arch` 压缩包 → **强校验 SHA256** → 解压到同目录临时文件 → 原子替换当前可执行文件（Windows 采用“旧文件改名 `.old` → 写入新 exe → 下次启动清理 `.old`”标准方案）。
   - 支持 `odot self-update --check`（仅检测并退出码反馈）与 `odot self-update --version v1.x.x`（指定版本或降级）。

---

## 6. 安全与可靠性要点

1. **完整性校验**：`scripts/update.sh` 与未来 `odot self-update` 下载任何二进制前必须校验 `SHA256`（来自同次 Release 的 `manifest.json` / `SHA256SUMS.txt`），拒绝未通过校验的产物。
2. **仅允许 HTTPS**：更新清单与下载地址强制校验 `https://`（仅测试模式允许本地 HTTP），防止中间人降级。
3. **禁止隐私外泄**：检查更新请求仅携带最小 `User-Agent: oDoT-<component>/<version>`，绝不附带服务器域名、条目数量、设备名或任何用户数据；支持 `ODOT_NO_UPDATE_CHECK=1` 与 UI 开关彻底关闭。
4. **防更新死循环与限流**：所有自动检查均带 24h 节流与失败静默退避；优先走静态 `manifest.json` 而非受限的 GitHub REST API。

---

## 7. 分阶段交付里程碑与验收清单

| 阶段 | 目标与主要改动 | 验收标准 |
| --- | --- | --- |
| **U1 · 发布清单与泛用运维脚本 `[DONE]`** | 1. `.github/workflows/release.yml` + `scripts/generate-release-manifest.py` 生成并上传 `manifest.json`<br>2. 重构 `scripts/update.sh`（Release 包 + SHA256 + 原子替换 + 探活失败回滚 + `--from-source`）<br>3. 同步更新 [11-deployment.md](11-deployment.md) | 1. Release 产物包含有效 `manifest.json` 且 SHA256 与 `SHA256SUMS.txt` 一致<br>2. 在无 Rust 工具链的 Linux 环境可通过 `update.sh` 一键升级并验证失败回滚生效 |
| **U2 · 共享更新规则下沉 + 桌面端自动提示 `[DONE]`** | 1. 新增 `crates/client-core/src/update.rs` 纯函数与全套单测<br>2. `apps/desktop` 改走 `manifest.json`（保留失败回退）+ `UpdateSettings`（24h 节流 / 开关 / 忽略版本）<br>3. 主窗口设置图标蓝点 + 托盘菜单项（灵动岛零改动） | 1. `cargo test --manifest-path crates/Cargo.toml` 与 `apps/desktop` 全部通过<br>2. 关闭开关或忽略版本后不再提示；灵动岛界面完全无提示元素 |
| **U3 · Web PWA 刷新提示 `[DONE]`** | 1. `apps/web` 接入 SW `updatefound`/`waiting` 检测与底部 `ToastPill` 一键刷新（`sw_update.rs` + `sw.js` `SKIP_WAITING`）<br>2. （可选）`odot-server` 低频版本提示与 `/api/v1/meta` 展示 | 部署新版 `apps/web` 后，已打开的浏览器与 iOS PWA 能收到刷新提示并一键切换新版 |
| **U4 · CLI / TUI 更新与 `self-update`（随 `apps/cli` 启动）** | 1. `apps/cli` 接入 `client-core::update` + `ODOT_INSTALL_METHOD`<br>2. 实现 TTY `stderr` 提示、TUI 状态栏徽标、`odot self-update`<br>3. `release.yml` 补充 `odot-cli-*` 多平台产物写入 `manifest.json` | 1. 管道 / `--json` / `ODOT_NO_UPDATE_CHECK=1` 下 `stdout` 与 `stderr` 零污染<br>2. `Standalone` 可完成 SHA256 校验与原地升级；包管理器构建输出对应升级命令 |
