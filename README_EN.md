# BasaltManager

BasaltManager is a Windows desktop launcher for the Basalt local large-language-model engine, rewritten in Rust. It brings engine installation, model management, launch parameters, built-in chat, run logs, WebUI and self-check into a single interface so you can get started quickly and use it day to day.

Current version: 1.1.2.

> **Platform notice: this launcher supports Windows (64-bit) only. Linux, macOS and other operating systems are not supported.**

[中文 README](README.md)

## Features

- Overview: live CPU, memory (including remaining system commit), GPU (sampled directly through NVML, no repeated `nvidia-smi` subprocesses), VRAM, disk, network and engine decode/prefill metrics.
- Download & Install: runtime environment checks, Basalt engine version management, download source and proxy fallback.
- Model list: register local `.basalt` models and inspect format, size, status and path.
- Launch parameters: 156 engine parameters grouped by category (updated for Basalt 0.12.0: new `adapter`, KV disk directory, conversation-cache page-lock/park-mode, late-edit checkpoint, vision cache and log colour parameters; Linux-only and old control-vector parameters removed), with search, recommended presets, VRAM presets and multi-GPU configuration; the Custom Parameters group accepts arbitrary extra command-line arguments (multi-line) appended verbatim to the end of the launch command.
- Built-in chat: conversation management, chat/plan/execute modes, streaming output, full Markdown rendering, tool-call cards and parameter overrides.
- Run log: start/stop the server, filter, save and inspect logs, health checks and simple API tests.
- Smart start: automatically sleeps after the configured idle time to release VRAM and memory, wakes on any incoming request, and reports state changes via tray toast notifications.
- WebUI: open the engine's web interface in the built-in browser (miniblink offscreen rendering) or the default browser.
- Close behaviour: when closing the window, choose to minimise to the tray (keeping the server running) or exit directly (stopping the server).
- Environment self-check: Windows version, GPU, driver, VRAM, memory, CUDA/cuBLAS, runtime libraries and download sources.
- Dark theme: a consistent dark theme (basalt dark with ember-orange accents), card layout, side navigation and status hints.

## Requirements

- **Windows only**: Windows 10 64-bit or later (Linux / macOS are not supported).
- **Runtime**: no .NET required; the built-in WebUI needs `mb.dll` (miniblink x64) next to `basalt-launcher.exe`.
- **Build**: stable Rust toolchain (`x86_64-pc-windows-gnu` or `x86_64-pc-windows-msvc`).
- Basalt engine 0.10.0 or a compatible version; the engine itself is not included in this repository.
- Building the MSI requires WiX Toolset v4 (recommended: `dotnet tool install --global wix` plus the `WixToolset.UI.wixext` extension; alternatively place an offline toolset under `..\..\tools\wix4` and the script will pick it up automatically).

## Build

Open a command prompt in the project directory and run:

```bat
build.bat
```

The script runs `cargo build --release` and copies `mb.dll` into `target\release\`; the output is `target\release\basalt-launcher.exe`.
You can also do it manually:

```bat
cargo build --release
copy /Y mb.dll target\release\mb.dll
```

## Build the MSI

```bat
installer\build_msi.bat
```

The script uses WiX v4 to produce `dist\BasaltManager-1.1.2-x64.msi`, containing `basalt-launcher.exe`, `mb.dll`, the documentation and the third-party notices (`THIRD_PARTY_NOTICES.md`, `LICENSES\`).

## Usage

1. Install the Basalt engine and make sure `basalt.exe` and `.venv` are available.
2. Run `basalt-launcher.exe`.
3. Confirm the engine directory, model directory and download source on the Settings page.
4. Register or download `.basalt` models on the Model List page.
5. Check the parameters on the Launch Parameters page, then start the server from the Run page (Smart Start can be enabled).
6. Open the WebUI page when you need the web interface.

This repository does not include `config.json`, `cookies.dat`, `presets.json` or run logs. On first launch the launcher creates a default configuration file next to the executable; do not commit your personal configuration files to a public repository.

Command-line diagnostics: `basalt-launcher.exe selfcheck [report file]`, `basalt-launcher.exe apitest [result file]`.

## Directory layout

```text
.
├── src\                  Rust sources (UI, engine, chat, Markdown, smart start, tray, ...)
├── Cargo.toml / Cargo.lock
├── build.bat             build script (cargo build --release + copy mb.dll)
├── installer\            WiX MSI sources and build script
├── app.ico / app_icon_512.png  icon assets
├── mb.dll                miniblink x64 runtime (required by the built-in WebUI)
└── .gitignore            ignores build outputs and runtime data
```

## Notes

- The launcher does not contain the Basalt engine or any model files.
- All directories and paths use relative paths or system defaults and are not tied to a particular machine.
- Download sources support the official GitHub release pages; public mirrors are tried automatically when the network is restricted.
- GPU monitoring reads NVML (`nvml.dll`) directly instead of spawning `nvidia-smi.exe`.

## Licence and third-party components

This project (BasaltManager launcher) is licensed under the **MIT License**; see [`LICENSE`](LICENSE).

The built-in WebUI uses **miniblink** (`mb.dll`, official x64 binary, unmodified). Bundled third-party components are **not** covered by the MIT License and remain under their original licences:

- miniblink (miniblink49): Copyright 2019 weolar, **Apache License 2.0**, https://github.com/weolar/miniblink49 ; full licence text in [`licenses/Apache-2.0.txt`](licenses/Apache-2.0.txt).
- miniblink is built on Chromium/Blink; Chromium and other embedded components remain under their respective licences (Chromium: BSD 3-Clause), see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) and [`licenses/Chromium-BSD-3-Clause.txt`](licenses/Chromium-BSD-3-Clause.txt).

These notices and licence texts are installed alongside the application by the MSI (`THIRD_PARTY_NOTICES.md` and `LICENSES\`).
