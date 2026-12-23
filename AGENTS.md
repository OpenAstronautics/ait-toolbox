# AIT Toolbox Repository Instructions

- Maintain `catalog-apps.json` as the canonical product-group definition shared by `toolbox-core`, the Tauri tray, and `web/src/platform.ts`.
- Keep launches explicit with native confirmation, SHA-256 fingerprint verification, and ordinary current-user boundaries. Never register or launch background service binaries (`AIT-Pulse-Worker.exe`) or arbitrary shells.
- Keep build dependency pins reproducible in `shared-inputs.json`, `web/package-lock.json`, and `src-tauri/Cargo.lock`.

## AIT-4L Ownership

AIT Toolbox is an **L1 Micro App** under the pinned [AIT-4L v0.3.0 standard](https://github.com/OpenAstronautics/AITSoftwareCollection/blob/26a4ace93a57af8e35d4872b6b0fd541b0fd33d2/standards/FOUR-LAYER-APPLICATION-ARCHITECTURE.md). See [ARCHITECTURE.md](ARCHITECTURE.md). Keep manual catalog rules in **PRODUCT**, generic shell primitives in **UI** (`@ait/ait-ui`), typed IPC validation in **PLATFORM** (`@ait/ait-sdk`), and narrow Windows operations in **HOST** (`src-tauri/` + `ait-sdk-host`).
