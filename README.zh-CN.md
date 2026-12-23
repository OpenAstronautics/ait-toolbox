<p align="center"><img src="assets/brand/ait-toolbox.svg" width="96" height="96" alt="AIT Toolbox"></p>

<h1 align="center">AIT Toolbox</h1>
<p align="center"><em>可选的 Windows 启动器：手动登记、指纹核验并确认启动已安装的 AIT Pulse 桌面程序</em></p>

<p align="center">简体中文 · <a href="README.md">English</a></p>

## 当前状态

公开版本 **v0.1.0**（`Apache-2.0`），隶属 [OpenAstronautics AIT Software Collection](https://github.com/OpenAstronautics/AITSoftwareCollection)。面向 Windows 10/11 x64 的未签名开源版本。

## 功能范围

- 展示统一的 **AIT Pulse** 产品组及三个可手动登记的桌面角色：
  - **AIT Pulse**（`ait-pulse-control`，指挥端）
  - **AIT Pulse Server**（`ait-pulse-server`，服务管理界面）
  - **AIT Pulse Board**（`ait-pulse-board`，只读看板）
- 每次刷新与启动前均执行 PE 格式与 SHA-256 指纹核验，经原生弹窗明确确认后在当前用户权限内启动，文件变更或缺失时自动拒绝并提示重新登记。
- 提供系统托盘快速定位、资源管理器位置定位，以及独立环境预检程序（`ait-toolbox-preflight.exe`）。
- 采用独立的数据目录与目录文件（`%LOCALAPPDATA%\org.openastronautics.ait-toolbox\openastronautics-toolbox-catalog.json`），不触碰、不覆盖历史私有目录及备份。

## 明确不做

- 不将后台服务工作进程（`AIT-Pulse-Worker.exe`）或命令行解释器作为可登记启动目标。
- 不自动扫描磁盘、不下载安装器、不提权、不执行任意命令。

## 从源码构建（Windows x64）

前置工具：Node.js 20+、Rust 1.85+（MSVC）以及 Windows 10/11 x64 共享 Evergreen WebView2。

```powershell
# 1. 准备公开共享包（在线从 OpenAstronautics GitHub Releases 下载并校验）：
node scripts/provision-shared.mjs --download

# 或离线使用本地已下载的共享包文件：
# node scripts/provision-shared.mjs <tgz绝对目录> <ait-sdk-host-0.1.0.crate绝对路径>

# 2. 安装前端依赖、运行测试并构建：
npm --prefix web ci --ignore-scripts
node --test web/tests/launch-observations.test.mjs
npm --prefix web run build

# 3. 运行 Rust 测试并构建发布程序：
cargo test --manifest-path src-tauri/Cargo.toml --workspace --locked
cargo build --manifest-path src-tauri/Cargo.toml --release --locked
cargo build --manifest-path src-tauri/Cargo.toml -p ait-toolbox-preflight --release --locked --bin ait-toolbox-preflight
```

## 依赖说明

- `@ait/ait-ui` `0.1.0`（[OpenAstronautics/ait-ui](https://github.com/OpenAstronautics/ait-ui)，Apache-2.0）
- `@ait/ait-sdk` `0.1.0` 与 `ait-sdk-host` `0.1.0`（[OpenAstronautics/ait-sdk](https://github.com/OpenAstronautics/ait-sdk)，Apache-2.0）
- [ARCHITECTURE.md](ARCHITECTURE.md)（AIT-4L v0.3.0，固定标准提交 `26a4ace93a57`）

## 许可证与数据边界

本仓库采用 [Apache License 2.0](LICENSE) 开源许可，详见 [NOTICE](NOTICE)。所有测试均在隔离临时目录使用合成数据运行。
