# 15 · 软件源分发、统一安装脚本与跨端更新协同方案

> 目标：在严格遵守 [AGENTS.md](../AGENTS.md) 与 [01-architecture.md](01-architecture.md) 解耦原则（D1–D8）以及 [14-update-and-release-plan.md](14-update-and-release-plan.md) 统一版本真源（`manifest.json`）的前提下，建立覆盖**首次部署、主流软件源（APT / RPM / Winget / Scoop / Homebrew / AUR）、单脚本选装安装器（`install.sh` / `install.ps1`）与多端统一更新（`odot update` / `update.sh` / 桌面端更新按钮）**的完整分发与运维体系。

状态：规划定稿（面向 `v1.1+` 渐进落地） · 基线：`v1.0.1`

---

## 1. 背景与核心原则

当前（`v1.0.1`）已完成 GitHub Releases 多平台打包、`manifest.json` 统一清单、`crates/client-core/src/update.rs` 共享更新规则与 `scripts/update.sh` 预编译包升级，但面向外部自托管与多端用户仍存在三块拼图：

1. **缺少首次部署入口**：`scripts/update.sh` 仅负责升级已有环境，全新 Linux 服务器仍需照 [11-deployment.md](11-deployment.md) 手工建用户、建目录、写配置与 systemd unit。
2. **尚未接入系统软件源**：用户无法通过 `apt` / `dnf` / `winget` / `brew` 等原生包管理器一键安装和跟随系统升级。
3. **跨端更新协同尚未闭环**：未来 `apps/cli`（含 `odot tui`）落地后，需要明确 `odot update`、`scripts/update.sh`、桌面端更新按钮与系统包管理器之间的边界，避免互相覆盖文件。

### 四条硬性原则

1. **谁安装，谁更新（防包冲突铁律）**：通过编译期 `ODOT_INSTALL_METHOD` 与服务端元数据 `/etc/odot/install.meta` 标识安装来源。**独立脚本与 `odot update` 严禁强行覆写由 `apt` / `dnf` / `brew` / `winget` / `scoop` 管理的文件**。
2. **按应用解耦分包（对齐 D1）**：`odot-server`、`odot-web-host`、`odot-desktop`、`odot-cli` 拆分为独立软件包，允许任意组合安装与独立升级，绝不打成单一巨包。
3. **零源码、零编译依赖**：普通自托管与终端用户无需 `git clone` 仓库，也无需安装 Rust / Trunk。
4. **可验证、可回滚、可关闭**：下载产物强制 HTTPS + SHA-256（或软件源 GPG 签名）；服务端升级保留 `.bak` 并在探活失败时自动回滚；所有端统一尊重 `ODOT_NO_UPDATE_CHECK=1` 与 `ODOT_UPDATE_MANIFEST_URL`。

---

## 2. 总体架构

```mermaid
flowchart TB
  CI[".github/workflows/release.yml (Tag v*)"] --> GH["GitHub Releases<br/>manifest.json + SHA256SUMS.txt<br/>tar.gz / .deb / .rpm / .AppImage / .exe / .msi / .sig"]
  CI --> APT["静态 APT / RPM 源<br/>(GitHub Pages / oDoT-website / R2 + GPG 签名)"]
  CI --> PKG["第三方包管理器<br/>Winget / Scoop / Homebrew Tap / AUR"]

  GH --> INST["统一单脚本安装器<br/>install.sh (Linux/macOS) · install.ps1 (Windows)<br/>支持 --components server,web,desktop,cli"]
  APT --> SYS["apt / dnf upgrade"]
  PKG --> SYS

  GH --> CLI["未来 odot update (CLI / TUI)"]
  GH --> DESK["桌面端「检查/下载/应用内更新」"]
  GH --> OPS["scripts/update.sh (无 CLI 轻量运维)"]

  CLI -. "Standalone: 自更新/运维更新<br/>包管理器: 提示或转调" .-> SYS
  DESK -. "Standalone: tauri-plugin-updater<br/>Deb/Rpm/Winget: 包管理器指引" .-> SYS
  OPS -. "读取 /etc/odot/install.meta" .-> SYS
```

---

## 3. 软件源与包管理器分发方案

### 3.1 Debian / Ubuntu：自建 GPG 签名静态 APT 源（首选）

相较于申请进入发行版官方主源（周期长、版本滞后），采用业内通用方案（Tailscale / Caddy / GitHub CLI / Docker）：**在 CI 中自动生成 GPG 签名的静态 APT 仓库，零成本托管在 GitHub Pages（或 `oDoT-website` / Cloudflare R2）**。

#### 软件包拆分约定

| 包名 | 安装内容 | 生命周期钩子（`postinst` / `prerm`） |
| --- | --- | --- |
| `odot-server` | `/usr/bin/odot-server`、`/lib/systemd/system/odot-server.service`、示例配置 `/usr/share/doc/odot-server/server.toml.example` | `postinst`：创建系统用户 `odot`、`/etc/odot`（`0750`）、`/var/lib/odot`（`0700`）；若服务已启用则 `daemon-reload` + `try-restart`；**绝不覆盖已有 `/etc/odot/server.toml` 与 `/var/lib/odot/`** |
| `odot-web-host` | `/usr/bin/odot-web-host`、`/var/www/odot/`（编译好的 WASM `dist/`）、`/lib/systemd/system/odot-web.service` | `postinst`：创建 `odot` 用户（若不存在）；若 `/etc/odot/web.env` 不存在则写入默认模板（含 `ODOT_WEB_DIST=/var/www/odot`）；若服务已启用则 `daemon-reload` + `try-restart` |
| `odot-desktop` | 沿用 Tauri `.deb`（编译期注入 `ODOT_INSTALL_METHOD=deb`） | 沿用现有 `apps/desktop/src-tauri/linux/postinst.sh` 与 `postrm.sh` |
| `odot-cli`（未来） | `/usr/bin/odot`（单二进制含 `odot tui`，编译期注入 `ODOT_INSTALL_METHOD=deb`） | 无后台服务，纯命令行安装 |

#### CI 自动发布流程（`release.yml` 新增 `publish-apt-repo` Job）

1. 在 `build-server-and-web` 中额外使用 `cargo-deb` 或轻量 `dpkg-deb --build` 产出 `odot-server_<ver>_amd64.deb` 与 `odot-web-host_<ver>_amd64.deb`（后续可扩展 `arm64`）。
2. 汇聚上述 `.deb` 与 `odot-desktop`（及未来 `odot-cli`）的 `.deb` 到静态仓库目录 `pool/main/`。
3. 执行 `dpkg-scanpackages` 与 `apt-ftparchive release` 生成索引，使用 GitHub Secrets 中保存的 GPG 私钥签署 `Release.gpg` 与 `InRelease`，并导出公钥 `gpg.key`。
4. 推送至静态托管仓库（如 `gh-pages` 分支或站点 `/apt/` 路径）。

#### 用户使用方式

```bash
# 1. 导入签名公钥并添加软件源（install.sh 也可自动代为配置）
curl -fsSL https://<domain>/apt/gpg.key | sudo gpg --dearmor -o /usr/share/keyrings/odot.gpg
echo "deb [signed-by=/usr/share/keyrings/odot.gpg] https://<domain>/apt stable main" \
  | sudo tee /etc/apt/sources.list.d/odot.list

# 2. 按需组合安装
sudo apt update
sudo apt install odot-server odot-web-host   # 自托管服务端 + 网页端
sudo apt install odot-desktop                # 桌面端
sudo apt install odot-cli                    # 未来 CLI / TUI

# 3. 后续跟随系统统一升级
sudo apt update && sudo apt upgrade
```

### 3.2 其他平台软件源规划

| 平台 | 分发渠道 | 自动化方式 | 覆盖组件 |
| --- | --- | --- | --- |
| **Fedora / RHEL / openSUSE** | 静态 DNF/RPM 源（`createrepo_c` + GPG 签名）或 Fedora COPR | `release.yml` 同步发布 | `odot-server`、`odot-web-host`、`odot-desktop`、`odot-cli` |
| **Windows** | **Winget**（`KAI-SHUNG.oDoT` / `KAI-SHUNG.oDoT.CLI`）+ **Scoop**（`KAI-SHUNG/scoop-odot`） | `winget-releaser` Action 自动提 PR；CI 自动更新 Scoop bucket JSON | `desktop`、`cli` |
| **macOS / Linux CLI** | **Homebrew Tap**（`KAI-SHUNG/homebrew-odot`） | CI 自动更新 Formula / Cask 的 URL 与 SHA-256 | `cli`（及未来 macOS `desktop`） |
| **Arch Linux** | AUR（`odot-desktop-bin`、`odot-cli-bin`、`odot-server-bin`） | 拉取 GitHub Release 预编译产物 | `desktop`、`cli`、`server` |
| **容器部署（可选）** | GHCR（`ghcr.io/kai-shung/odot-server`、`odot-web`） | `release.yml` 多架构镜像推送，对齐 [11-deployment.md §5](11-deployment.md) | `server`、`web` |

---

## 4. 统一单脚本安装器设计（`scripts/install.sh` 与 `scripts/install.ps1`）

### 4.1 入口与参数契约

Linux / macOS 统一入口：

```bash
# 交互式安装（TTY 下展示组件选择菜单）
curl -fsSL https://<domain-or-raw>/install.sh | bash

# 非交互式按需安装指定组件
curl -fsSL https://<domain-or-raw>/install.sh | bash -s -- --components server,web
curl -fsSL https://<domain-or-raw>/install.sh | bash -s -- --components desktop
curl -fsSL https://<domain-or-raw>/install.sh | bash -s -- --components cli --version v1.2.0
```

支持参数与环境变量：

| 参数 | 说明 | 默认值 |
| --- | --- | --- |
| `--components <list>` | 逗号分隔：`server`、`web`、`desktop`、`cli`（或 `all-server` 等别名） | TTY 下交互选择；非 TTY 时报错提示显式指定 |
| `--method <auto\|release\|apt\|dnf>` | 安装来源策略：`auto` 优先按发行版/组件选择，`release` 强制走 `manifest.json` 预编译包 | `auto` |
| `--version <latest\|vX.Y.Z>` | 目标版本（仅 `release` 模式支持指定历史版本） | `latest` |
| `--system` | 对 `cli` 安装到 `/usr/local/bin`（需 `sudo`），默认用户态 `~/.local/bin` | 关闭（用户态） |
| `--non-interactive` | 禁止交互提问，配置项全部从环境变量读取（适合自动化脚本 / Ansible） | 关闭 |
| `--dry-run` | 仅打印计划动作与下载地址，不修改系统 | 关闭 |

环境变量覆盖：`ODOT_UPDATE_MANIFEST_URL`、`ODOT_GITHUB_REPO`、`ODOT_BIN_DIR`、`ODOT_WEB_DIST_DIR`、`ODOT_PASSWORD_HASH`、`ODOT_ALLOWED_ORIGINS`、`ODOT_WEB_API_BASE`、`ODOT_NO_UPDATE_CHECK`。

### 4.2 各组件在 `install.sh` 中的分治行为

#### A. `server` 与 `web`（自托管运维类）

1. **安装来源决策**：
   - `--method apt`（或 Debian/Ubuntu 下用户选择接入 APT 源）：导入 GPG 公钥与 `odot.list`，执行 `apt install odot-server` / `odot-web-host`；
   - `--method release`（默认通用 Linux）：拉取 `manifest.json` → 下载对应架构 `tar.gz` → **强制校验 SHA-256** → 原子安装到 `/usr/local/bin/` 与 `/var/www/odot/`。
2. **智能区分「首次部署」与「已有环境升级」**：
   - **首次部署**（未检测到 `/etc/odot/server.toml`）：
     1. 创建专用低权限用户 `odot`，初始化 `/etc/odot`（`root:odot 0750`）与 `/var/lib/odot`（`odot:odot 0700`）；
     2. 交互引导（或读取环境变量）设置访问密码（调用 `odot-server hash-password`）、CORS 允许域名、监听地址/端口与 `ODOT_WEB_API_BASE`；
     3. 写入 `/etc/odot/server.toml`、`/etc/odot/web.env`（**显式包含 `ODOT_WEB_DIST=/var/www/odot`**）与 [11-deployment.md §3](11-deployment.md) 约定的加固 systemd unit；
     4. 执行 `sudo -u odot odot-server check-config --config /etc/odot/server.toml` 校验配置；
     5. `systemctl daemon-reload && systemctl enable --now ...`，轮询 `/api/v1/readyz` 与 `/config.json` 确认健康。
   - **已有环境**（检测到 `/etc/odot/server.toml`）：跳过初始化，**绝不覆盖 `/etc/odot/*` 与 `/var/lib/odot/*`**，直接走安全升级（备份 `.bak` → 原子替换 → 重启 → 探活失败自动回滚）。
3. **写入安装元数据 `/etc/odot/install.meta`**（`root:odot 0644`）：
   ```ini
   method=release          # release | apt | dnf
   components=server,web
   bin_dir=/usr/local/bin
   web_dist_dir=/var/www/odot
   ```
   供后续 `update.sh` 与 `odot update server|web` 准确判断升级通道。

#### B. `desktop`（桌面客户端）

- Debian / Ubuntu：下载 `.deb`（或走 APT 源）并 `sudo apt install ./oDoT_*.deb`；
- Fedora / RHEL / openSUSE：下载 `.rpm`（或走 DNF 源）并 `sudo dnf install ./oDoT-*.rpm`；
- 其他 Linux 发行版或无 `sudo` 权限：下载 `.AppImage` 到 `~/.local/bin/oDoT.AppImage`（校验 SHA-256 + `chmod +x`），写入 `~/.local/share/applications/odot.desktop` 与图标。

#### C. `cli`（未来 CLI + TUI，单二进制 `odot`）

- 默认无需 `sudo`，从 `manifest.json` 下载 `odot-cli-{os}-{arch}.tar.gz`，校验 SHA-256 后安装到 `~/.local/bin/odot`（加 `--system` 安装到 `/usr/local/bin/odot`）；
- 若 `~/.local/bin` 不在 `$PATH`，在末尾提示用户加入 shell 配置。

#### D. Windows 对应入口 `scripts/install.ps1`

```powershell
irm https://<domain-or-raw>/install.ps1 | iex
```

支持选择安装桌面端（优先调用 `winget install KAI-SHUNG.oDoT`，或从 `manifest.json` 下载校验 NSIS `.exe` 启动安装）与未来 CLI（下载 `odot-cli-windows-x86_64.zip` 校验 SHA-256 解压至 `%LOCALAPPDATA%\oDoT\bin` 并加入用户 `PATH`）。

---

## 5. 跨端统一更新协同设计

所有客户端与运维工具共享 [14-update-and-release-plan.md](14-update-and-release-plan.md) 的 `manifest.json` 真源与 `crates/client-core/src/update.rs` 决策逻辑，按安装来源严格分治：

### 5.1 更新分治矩阵

| 入口 | `Standalone`（脚本 / tar.gz / NSIS / AppImage） | 包管理器（`apt` / `dnf` / `brew` / `winget` / `scoop`） |
| --- | --- | --- |
| **未来 `odot update`**（更新 CLI 自身） | 读 `manifest.json` → 校验 SHA-256 → 解压到同目录临时文件 → 原子替换自身（Windows 采用旧文件改名 `.old`、下次启动清理） | **拒绝覆写受管文件**，打印对应升级命令（如 `sudo apt update && sudo apt upgrade odot-cli`、`brew upgrade odot`）；加 `--exec` 可在用户确认后代为执行 |
| **未来 `odot update server\|web\|all`**（同机运维服务端） | 读取 `/etc/odot/install.meta`（`method=release`）→ 执行与 `update.sh` 一致的 SHA-256 校验、`.bak` 备份、原子替换、重启、探活与失败自动回滚 | 读取 `/etc/odot/install.meta`（`method=apt\|dnf`）→ 提示或经 `--exec` 执行 `sudo apt upgrade odot-server odot-web-host` 并校验探活 |
| **桌面端「版本与更新」按钮** | 现阶段打开对应平台安装包直链；进阶阶段复用 `release.yml` 已生成的 `.sig` 签名接入 **`tauri-plugin-updater`**，实现应用内下载、验签、重启自更新 | 按钮切换为「通过包管理器升级」：展示并支持一键复制升级命令（如 `sudo apt update && sudo apt upgrade odot-desktop` / `winget upgrade KAI-SHUNG.oDoT`）+ 打开 Release 详情页 |
| **`scripts/update.sh`**（无 CLI 轻量运维脚本） | 沿用现有 Release 下载 + SHA-256 + 原子替换 + 探活回滚（支持 `--from-source`） | 检测到 `/etc/odot/install.meta` 为 `apt` / `dnf` 时提示用户走系统包管理器（避免覆盖 `/usr/bin` 与 `/usr/local/bin` 产生双份二进制） |

### 5.2 `odot update` 子命令设计（面向未来 `apps/cli`）

```text
odot update [TARGET] [OPTIONS]

Targets:
  (默认 / self)   更新 odot CLI / TUI 自身
  server          更新本机部署的 odot-server（需具备对应权限）
  web             更新本机部署的 odot-web-host 与静态资源
  all             同时更新本机部署的 server 与 web

Options:
  --check             仅检查是否有新版本，不修改任何文件（有新版返回退出码 0 并提示，或配 --json 输出结构化结果）
  --json              以 JSON 输出检查/更新结果（静默所有人类提示，适配脚本与监控）
  --version <vX.Y.Z>  指定目标版本（支持定点升级或紧急回退）
  --exec              当由包管理器安装时，交互确认后直接代为调用包管理器升级命令
  --force             强制覆盖（仅用于应急排障，默认关闭）
```

> 遵守 [14-update-and-release-plan.md §5.4](14-update-and-release-plan.md)：非交互管道、`--json` 或 `ODOT_NO_UPDATE_CHECK=1` 下，常规业务子命令严禁在 `stdout`/`stderr` 输出任何更新提醒。

### 5.3 桌面端更新按钮演进

- **编译期标记**：在 `.github/workflows/release.yml` 构建桌面包时，按打包目标注入 `ODOT_INSTALL_METHOD`（NSIS / AppImage → `standalone`；`.deb` → `deb`；`.rpm` → `rpm`；Winget 提交复用安装包并在说明中对齐）。
- **应用内自更新（`Standalone`）**：`release.yml` 已配置 `TAURI_SIGNING_PRIVATE_KEY` 并产出 `.sig` 签名文件；后续只需在 `generate-release-manifest.py` 额外导出 Tauri updater 所需的 `latest.json`（或内嵌签名字段到 `manifest.json`），即可在 `apps/desktop` 启用 `tauri-plugin-updater` 实现一键应用内下载与重启替换。
- **灵动岛克制边界不变**：更新提示仅出现在主窗口设置图标与托盘菜单，**顶部灵动岛永不显示更新提示**。

---

## 6. 安全、运维与文档同步要点

1. **GPG 密钥治理**：APT / RPM 签名私钥仅存于 GitHub Actions 专用 Release Environment Secrets，设置合理过期时间并在到期前提前轮换公钥；下载链强制 `https://`（仅本地单测允许 HTTP）。
2. **配置与数据保护红线**：无论是 `install.sh`、`update.sh`、`odot update server` 还是 `.deb`/`.rpm` 的 `postinst`，**严禁覆盖或清空 `/etc/odot/server.toml`、`/etc/odot/web.env` 与 `/var/lib/odot/`**；服务端升级前鼓励通过 SQLite 在线备份 API 做快照，探活失败自动回滚。
3. **已同步对齐的现有文档细节**：
   - [11-deployment.md](11-deployment.md) §3.2 的 `/etc/odot/web.env` 示例已补充 `ODOT_WEB_DIST=/var/www/odot`；
   - [README.md](../README.md) 部署运维章节中 `scripts/update.sh` 的描述已更新为“默认下载 Release 预编译包，支持 `--from-source`”。

---

## 7. 分阶段落地里程碑与验收清单

| 阶段 | 目标与主要改动 | 验收标准 |
| --- | --- | --- |
| **P1 · 统一安装脚本与包冲突保护** | 1. 新增 `scripts/install.sh`（交互/非交互、`--components server,web,desktop`、复用 `manifest.json` + SHA-256、首次部署与已有环境升级合一、写入 `/etc/odot/install.meta`）<br>2. `scripts/update.sh` 增加读取 `/etc/odot/install.meta` 的包管理器冲突保护 | 1. 在全新无 Rust 环境的 Ubuntu/Debian 虚拟机上，一条 `install.sh --components server,web` 完成从零部署且 `/api/v1/readyz`、`/config.json`、首页均返回 200<br>2. 在已部署机器上重复执行 `install.sh` 不覆盖 `/etc/odot/*` 与 `/var/lib/odot/*`<br>3. `install.sh --components desktop` 能按发行版正确安装 `.deb`/`.rpm`/`.AppImage` |
| **P2 · 静态 APT 源与 Windows Winget** | 1. `release.yml` 新增 `odot-server` 与 `odot-web-host` 的 `.deb` 打包（含 systemd unit 与安全 `postinst`）<br>2. `release.yml` 新增 `publish-apt-repo` Job，发布 GPG 签名静态 APT 源至 GitHub Pages / 站点 `/apt/`<br>3. `install.sh` 支持 `--method apt`；Windows 桌面端接入 Winget 自动发布 | 1. 全新 Ubuntu/Debian 添加 APT 源后，`sudo apt install odot-server odot-web-host` 与 `sudo apt upgrade` 全程无报错且不覆盖配置/数据<br>2. `sudo apt install odot-desktop` 后桌面端设置页识别为 `InstallMethod::Deb`<br>3. `winget install KAI-SHUNG.oDoT` 可正常安装 |
| **P3 · 桌面端应用内自更新** | 1. `generate-release-manifest.py` 输出 Tauri updater 签名清单（复用现有 `.sig`）<br>2. `apps/desktop` 对 `Standalone`（Windows NSIS / Linux AppImage）接入 `tauri-plugin-updater`；对 `Deb`/`Rpm`/`Winget` 展示一键复制升级命令 | 1. Windows NSIS / Linux AppImage 点击「更新」可完成验签下载与重启替换<br>2. `.deb`/`.rpm` 安装的桌面端点击「更新」展示系统包管理器升级指引，不尝试自覆写<br>3. 灵动岛界面零更新提示元素 |
| **P4 · `odot update` 与全平台包源** | 1. 随 `apps/cli` 实现 `odot update`（自身更新、`--check`、`--json`、`--version`、以及 `server\|web\|all` 同机运维模式）<br>2. 发布 `odot-cli` 至 APT 源、Homebrew Tap、Scoop bucket、Winget、AUR 与静态 RPM 源 | 1. `Standalone` 下 `odot update` 完成 SHA-256 校验与原子替换；包管理器安装下输出准确升级命令<br>2. 同机执行 `sudo odot update server` 能正确识别 `install.meta` 并完成升级与失败回滚<br>3. 管道 / `--json` / `ODOT_NO_UPDATE_CHECK=1` 下输出零污染 |
