# AIT Toolbox Architecture

- **Product:** AIT Toolbox
- **Product level:** L1 Micro App
- **Repository:** `https://github.com/OpenAstronautics/ait-toolbox`
- **License:** Apache-2.0
- **AIT-4L standard commit:** `dc5ba6feebb8302187e3bece629d9853be0b6353` ([AIT-4L v0.3.0](https://github.com/OpenAstronautics/AITSoftwareCollection/blob/dc5ba6feebb8302187e3bece629d9853be0b6353/standards/FOUR-LAYER-APPLICATION-ARCHITECTURE.md))

## Layer map

| AIT-4L Layer | Source Paths / Packages | Notes |
| --- | --- | --- |
| **PRODUCT** | `catalog-apps.json`, `web/src/main.tsx`, `web/src/launch-observations.ts`, `src-tauri/toolbox-core/` | Single Pulse product group (Control, Server Manager UI, Board), manual enrollment, fingerprint verification, isolated catalog storage (`openastronautics-toolbox-catalog.json`). |
| **UI** | `@ait/ait-ui` (`v0.1.1`) | `TitleBar`, `ThemeScope`, `StatusBar`, semantic CSS tokens. |
| **PLATFORM** | `@ait/ait-sdk` (`v0.1.1`), `web/src/platform.ts` | Strict typed capability adapter validating every command input and output. |
| **HOST** | `src-tauri/src/`, `src-tauri/preflight/`, `ait-sdk-host` (`v0.1.1`) | Native file picker, confirmation dialogs, system tray, Explorer handoff, and non-GUI Evergreen WebView2 preflight. |
