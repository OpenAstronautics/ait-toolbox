<p align="center"><img src="assets/brand/ait-toolbox.svg" width="96" height="96" alt="AIT Toolbox"></p>

<h1 align="center">AIT Toolbox</h1>
<p align="center"><em>Optional Windows launcher for manually registering, verifying, and starting installed AIT Pulse desktop applications</em></p>

<p align="center">English · <a href="README.zh-CN.md">简体中文</a></p>

## Status

Public release **v0.1.0** (`Apache-2.0`), part of [OpenAstronautics AIT Software Collection](https://github.com/OpenAstronautics/AITSoftwareCollection). Unsigned engineering release targeting Windows 10/11 x64.

## What it does

- Displays one **AIT Pulse** product group with three manually registerable desktop roles:
  - **AIT Pulse** (`ait-pulse-control` — Control Console)
  - **AIT Pulse Server** (`ait-pulse-server` — Server Manager UI)
  - **AIT Pulse Board** (`ait-pulse-board` — Read-Only Board)
- Verifies executable integrity (PE validation + SHA-256 fingerprint) on every refresh and before every launch, requiring explicit native confirmation and rejecting modified or missing files.
- Provides a Windows system tray menu for registered applications, Explorer location reveal, and standalone Evergreen WebView2 / VC runtime diagnostics (`ait-toolbox-preflight.exe`).
- Uses an isolated public data directory (`%LOCALAPPDATA%\org.openastronautics.ait-toolbox\openastronautics-toolbox-catalog.json`) so existing user directories remain untouched.

## What it does not do

- Does not register or launch background service worker executables (`AIT-Pulse-Worker.exe`) or shell interpreters.
- Does not auto-scan disks, download installers, elevate privileges, or execute arbitrary commands.

## Build from source (Windows x64)

Prerequisites: Node.js 20+, Rust 1.85+ (MSVC toolchain), and shared Evergreen WebView2 on Windows 10/11 x64.

```powershell
# 1. Provision public shared packages (online from OpenAstronautics GitHub Releases):
node scripts/provision-shared.mjs --download

# Or offline using verified local release files:
# node scripts/provision-shared.mjs <abs-dir-with-tgz> <abs-path-to-ait-sdk-host-0.1.0.crate>

# 2. Install web dependencies and run frontend tests + build:
npm --prefix web ci --ignore-scripts
node --test web/tests/launch-observations.test.mjs
npm --prefix web run build

# 3. Run Rust unit/integration tests and build release binaries:
cargo test --manifest-path src-tauri/Cargo.toml --workspace --locked
cargo build --manifest-path src-tauri/Cargo.toml --release --locked
cargo build --manifest-path src-tauri/Cargo.toml -p ait-toolbox-preflight --release --locked --bin ait-toolbox-preflight
```

## Dependencies

- `@ait/ait-ui` `0.1.0` ([OpenAstronautics/ait-ui](https://github.com/OpenAstronautics/ait-ui), Apache-2.0)
- `@ait/ait-sdk` `0.1.0` and `ait-sdk-host` `0.1.0` ([OpenAstronautics/ait-sdk](https://github.com/OpenAstronautics/ait-sdk), Apache-2.0)
- [ARCHITECTURE.md](ARCHITECTURE.md) (AIT-4L v0.3.0 pinned at `26a4ace93a57`)

## License and data

Licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE). All unit tests use isolated temporary directories and synthetic fixtures.
