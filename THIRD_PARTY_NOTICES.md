# 第三方组件与开源许可声明 / Third-Party Notices

BasaltManager 本体采用 MIT License（见 `LICENSE`）。安装包与源码仓库还包含下列第三方组件，
这些组件不受 MIT 许可覆盖，分别受其各自的开源许可约束，相关版权归各自权利人所有。

## 1. miniblink（`mb.dll`）

- 组件：miniblink（miniblink49），文件 `mb.dll`（官方 64 位二进制 `mb132_x64.dll`，未作修改）
- 用途：内置 WebUI 的离屏浏览器内核（通过 `wke` / miniblink C API 调用）
- 版权：Copyright 2019 weolar
- 许可：**Apache License, Version 2.0**
- 项目地址：https://github.com/weolar/miniblink49
- 许可全文：见 [`licenses/Apache-2.0.txt`](licenses/Apache-2.0.txt)

本软件未修改 `mb.dll` 二进制文件，仅按 Apache License 2.0 第 4 条随附许可副本与版权声明。
`mb.dll` 与源码仓库根目录的 `mb.dll` 保持字节一致（MD5 `f017dc45629349a45881beaa6d82bd47`）。

## 2. Chromium / Blink（包含于 miniblink 内核）

miniblink 基于 Chromium/Blink 构建，`mb.dll` 内包含 Chromium 及其他第三方组件
（如 ICU、zlib、libjpeg、libpng、libwebp、ffmpeg 等），分别遵循其各自的开源许可。

- 版权：Copyright 2015 The Chromium Authors（及其他各自权利人）
- 许可：BSD 3-Clause License
- 许可全文：见 [`licenses/Chromium-BSD-3-Clause.txt`](licenses/Chromium-BSD-3-Clause.txt)

## 3. Basalt 引擎与模型

Basalt 引擎及其模型文件不包含在本软件中，需由用户自行获取并安装，其使用须遵守相应的许可协议。

---

# Third-Party Notices (English)

BasaltManager itself is licensed under the MIT License (see `LICENSE`). The installer and
repository also bundle the following third-party components, which are NOT covered by the MIT
License and remain under their respective licences:

- **miniblink** (`mb.dll`, official x64 build `mb132_x64.dll`, unmodified):
  Copyright 2019 weolar, licensed under the **Apache License, Version 2.0**
  (full text in `licenses/Apache-2.0.txt`; project: https://github.com/weolar/miniblink49).
  `mb.dll` is based on Chromium/Blink and includes other third-party components under their
  respective licenses (Chromium: BSD 3-Clause, see `licenses/Chromium-BSD-3-Clause.txt`).
- **Basalt engine and models** are not bundled with this software and must be obtained separately.
