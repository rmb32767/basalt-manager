# BasaltManager

BasaltManager 是一个面向 Basalt 本地大语言模型引擎的 Windows 桌面启动器（Rust 重写版）。它把引擎安装、模型管理、启动参数、内置对话、运行日志、WebUI 和自检整合到一个界面中，方便在本机快速上手和日常使用。

当前版本：1.1.2。

> **平台声明：本启动器仅支持 Windows（64 位），不支持 Linux、macOS 或其他操作系统。**

[English (UK) README](README_EN.md)

## 主要功能

- 概览：CPU、内存（含系统提交内存余量）、GPU（NVML 直采，无需反复启动 nvidia-smi）、显存、磁盘、网络以及引擎解码/预填充等实时指标。
- 下载与安装：检测运行环境，管理 Basalt 引擎版本，处理下载源与代理回退。
- 模型列表：登记本地 `.basalt` 模型，查看格式、大小、状态和路径。
- 启动参数：按分组配置 156 个引擎参数（已适配 Basalt 0.12.0：新增适配器 `adapter`、KV 磁盘目录、对话缓存锁页/落盘方式、尾部编辑检查点、视觉缓存、日志颜色等参数，移除 Linux 专属参数与旧控制向量参数），支持搜索、推荐预设、显存预设和多卡配置；「自定义参数」分组可填写任意额外命令行参数（支持多行），原样追加到启动命令末尾。
- 内置对话：会话管理、聊天/计划/执行模式、流式输出、完整 Markdown 渲染、工具调用提示和参数覆盖。
- 运行日志：启动/停止服务器，过滤、保存和查看日志，进行健康检查与简单 API 测试。
- 智能启动：空闲达到设定时间自动休眠释放显存与内存，任意请求自动唤醒，并通过托盘气泡通知状态。
- WebUI：内置浏览器（miniblink 离屏渲染）或默认浏览器打开引擎自带的网页界面。
- 关闭行为：关闭窗口时可选择最小化到托盘（不停止服务器）或直接退出（同时停止服务器）。
- 运行环境检测：检查 Windows 版本、GPU、驱动、显存、内存、CUDA/cuBLAS、运行库和下载源。
- 深色界面：统一的深色主题（玄武岩深色 + 余烬橙强调色）、卡片布局、侧栏导航和状态提示。

## 环境要求

- **仅支持 Windows**：Windows 10 64 位或更高版本（不支持 Linux / macOS）。
- **运行**：无需安装 .NET；内置 WebUI 需要 `mb.dll`（miniblink x64）与 `basalt-launcher.exe` 放在同一目录。
- **编译**：Rust 稳定版工具链（`x86_64-pc-windows-gnu` 或 `x86_64-pc-windows-msvc`）。
- Basalt 引擎 0.10.0 或兼容版本；引擎本体不包含在本仓库中。
- 打包 MSI 需要 WiX Toolset v4（推荐 `dotnet tool install --global wix` 并添加 `WixToolset.UI.wixext` 扩展；也可在 `..\..\tools\wix4` 放置离线工具包，脚本会自动使用）。

## 编译

在项目目录打开命令提示符，运行：

```bat
build.bat
```

脚本会调用 `cargo build --release`，把 `mb.dll` 复制到 `target\release\`，产物为 `target\release\basalt-launcher.exe`。
也可以手动执行：

```bat
cargo build --release
copy /Y mb.dll target\release\mb.dll
```

## 打包 MSI

```bat
installer\build_msi.bat
```

脚本使用 WiX v4 生成 `dist\BasaltManager-1.1.2-x64.msi`，安装包内包含 `basalt-launcher.exe`、`mb.dll`、说明文档以及第三方许可声明（`THIRD_PARTY_NOTICES.md`、`LICENSES\`）。

## 使用

1. 先安装 Basalt 引擎，并确认 `basalt.exe` 与 `.venv` 可用。
2. 运行 `basalt-launcher.exe`。
3. 在「设置」中确认引擎目录、模型目录和下载源。
4. 在「模型列表」中登记或下载 `.basalt` 模型。
5. 在「启动参数」中确认参数，再到「运行」页启动服务器（可开启「智能启动」）。
6. 需要网页界面时，打开「WebUI」页。

本仓库不包含 `config.json`、`cookies.dat`、`presets.json` 和运行日志。首次运行会在程序目录生成配置文件；请不要把这些个人配置文件提交到公开仓库。

命令行诊断模式：`basalt-launcher.exe selfcheck [报告文件]`、`basalt-launcher.exe apitest [结果文件]`。

## 目录结构

```text
.
├── src\                   Rust 源码（界面、引擎、对话、Markdown、智能启动、托盘等）
├── Cargo.toml / Cargo.lock
├── build.bat              编译脚本（cargo build --release + 复制 mb.dll）
├── installer\             WiX MSI 安装包源码与打包脚本
├── app.ico / app_icon_512.png  图标资源
├── mb.dll                 miniblink x64 运行库（内置 WebUI 需要）
└── .gitignore            忽略构建产物与运行期数据
```

## 说明

- 启动器本身不包含 Basalt 引擎，也不包含任何模型文件。
- 所有目录和路径均使用相对路径或系统默认位置，不绑定某台电脑。
- 下载源支持官方 GitHub 发布页；网络受限时会自动尝试公共镜像。
- GPU 监控优先通过 NVML（`nvml.dll`）直接读取，不依赖 `nvidia-smi.exe` 子进程。

## 许可与第三方组件

本项目（BasaltManager 启动器）采用 **MIT License**，许可全文见 [`LICENSE`](LICENSE)。

本软件内置的 WebUI 使用 **miniblink**（`mb.dll`，官方 64 位二进制，未修改）。以下第三方组件不受 MIT 许可覆盖，仍按各自原始许可授权：

- miniblink（miniblink49）：Copyright 2019 weolar，**Apache License 2.0**，项目地址 https://github.com/weolar/miniblink49 ，许可全文见 [`licenses/Apache-2.0.txt`](licenses/Apache-2.0.txt)。
- miniblink 基于 Chromium/Blink 构建，内嵌的 Chromium 及其他第三方组件分别遵循 BSD 3-Clause 等各自许可，详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) 与 [`licenses/Chromium-BSD-3-Clause.txt`](licenses/Chromium-BSD-3-Clause.txt)。

上述第三方声明与许可全文会随 MSI 安装包一并安装到安装目录（`THIRD_PARTY_NOTICES.md` 与 `LICENSES\`）。
