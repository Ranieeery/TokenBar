# TokenBar

A lightweight **Windows 11** desktop app anchored to your taskbar that shows live AI usage limits (**remaining or used %**), complete with a dynamic System Tray icon and a native Quick Settings–style flyout panel.

> Download the latest build from [GitHub Releases](https://github.com/Ranieeery/TokenBar/releases) (`setup.exe` recommended or `portable.exe`).

## Supported providers

Zero OAuth token or cookie extraction — local and official paths only:

- **Claude Code (`CLD`)** — Official `statusLine` hook bundled inside a **single binary** (`tokenbar.exe --claude-hook`, handled before Tauri/WebView2 starts). One-click setup in `Settings` creates an automatic backup of `~/.claude/settings.json`, preserves existing hooks, and chains any previous `statusLine` command via Git Bash. The uninstaller restores your original `statusLine`, and its "Delete app data" option also removes TokenBar settings and the saved OpenCode key. Reads your plan tier from `claude auth status` and includes an **opt-in** **`claude -p "/usage"` fallback** (disabled by default in `Settings`, no window, zero quota spent; turns itself off if a Claude Code version ever sends it to the model) so limits can also update when you use Claude Desktop.
- **ChatGPT / Codex (`CDX`)** — Real-time watcher on the latest `rollout-*.jsonl` under `~/.codex/sessions/` (tail-read, skipping null windows) plus `codex.exe app-server` (`account/rateLimits/read` JSON-RPC) on startup, every 10 minutes, and on demand. Automatically discovers the `OpenAI.Codex_*` MSIX package via the Windows Registry or `codex.exe` on `PATH`.
- **Antigravity (`AGY`)** — Calls `agy usage --json` every 5 minutes and on demand, displaying `Gemini` and `Claude / GPT` groups (`5h` and `7d`).
- **OpenCode Go (`OPC`, optional / off by default)** — Official `GET https://opencode.ai/zen/go/v1/usage` endpoint using your OpenCode Go API key stored locally at `%LOCALAPPDATA%\TokenBar\opencode_key.dat`, encrypted for your Windows user (DPAPI) (`5h`, `7d`, and `30d` windows). *(Free-tier models use dynamic gateway limits with no percentage endpoint.)*

## Features

- **Native Windows 11 Fluent / WinUI 3 UI** with **DWM Acrylic backdrop** and **automatic Light/Dark Mode** (`AppsUseLightTheme` for the panel, `SystemUsesLightTheme` for the taskbar widget and tray icon), switching live without restarting.
- **Automatic EN / PT-BR localization** based on your Windows locale, with a manual `Language` selector (`Auto`, `English`, `Português (BR)`) in `Settings`.
- **60 FPS Auto-Hide sync** via `SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE)` + 95 ms fade/slide, plus an **Always visible** floating pill toggle.
- **Smart Z-order**: stays right above the taskbar without climbing over Snipping Tool (`Win+Shift+S`), Start Menu, or fullscreen apps.
- **`Auto / 5h / 7d` bar window selector**: if `7d` (or `30d`) hits `0%`, the bar overrides to `0%` until reset.
- **Remaining or used**: show what is left (default) or what you have used, in the bar, panel, tray icon and alerts. Colors always follow what is left.
- **Easy to capture**: the panel closes on a click outside, or after 3 seconds without use, and stays open while you take a screenshot with `Win+Shift+S`.
- **Directional growth**: anchored left grows right; anchored right grows left. Includes a precision offset stepper (`±4 px`, `Shift: 1 px`, `Ctrl: 16 px`).
- **Multi-monitor**: `Primary`, `Secondary`, or `Both`.
- **Per-provider toggles** in the tray menu and `Settings` (hides the chip and pauses polling).
- **Start with Windows** enabled by default (`HKCU\...\Run`).
- **Toast alerts**: one-time alert at `≤ 15%` remaining and optional reset-recovery toast when an exhausted window resets.
- **Lightweight update checks**: silently checks GitHub Releases on startup (and every 12 hours) plus a manual `Check for updates` button in `Settings` → `About & updates`, showing an in-app banner with a direct download link when a new version is available.

## Repository layout

```text
tokenbar/
├── Cargo.toml                  # Cargo workspace
├── src/
│   ├── shared/                 # TS types, i18n, formatters, WinUI 3 tokens (Dark & Light)
│   ├── widget/                 # Compact taskbar overlay (1–4 chips)
│   └── panel/                  # WinUI 3 flyout (Usage / Settings)
├── src-tauri/
│   ├── src/
│   │   ├── alerts.rs           # Low-quota (<= 15%) & reset-recovery Toast tracking
│   │   ├── commands.rs         # State orchestration & Tauri IPC commands
│   │   ├── config.rs           # Persistence under %LOCALAPPDATA%\TokenBar
│   │   ├── hook_cli.rs         # `--claude-hook` CLI mode (no Tauri/WebView2 init)
│   │   ├── i18n.rs             # Windows locale detection + localized tray/toast strings
│   │   ├── models.rs           # Shared Rust models
│   │   ├── providers/          # Claude (+ `/usage` fallback), Codex, Antigravity, OpenCode Go
│   │   ├── tray.rs             # System Tray menu & live sync
│   │   ├── updater.rs          # Lightweight GitHub Releases update checker
│   │   └── win32/              # Win32 overlay, 60fps Auto-Hide, theme, fullscreen, RGBA icon
│   └── icons/                  # Generated PNG/ICO icons
└── scripts/
    ├── generate-icons.ts       # Pure Bun/TS PNG/ICO generator
    └── release.ts              # Builds setup + portable + SHA256SUMS.txt into release/
```

## Development & build

> Requires Rust (`x86_64-pc-windows-msvc`), MSVC/Windows SDK, WebView2, and Bun.

```bash
# Install frontend dependencies
bun install

# Regenerate icons (optional)
bun run icons

# Build frontend (TypeScript + Vite)
bun run build

# Run Rust unit tests
cargo test --workspace

# Run in dev mode
bun run tauri dev

# Build distributable package into release/ (setup + portable + SHA256SUMS.txt)
bun run release
```

## License

Licensed under the [MIT License](LICENSE).
