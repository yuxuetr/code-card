# `codecard-studio` (Stage 3 Reserved Crate)

> 计划于 **Stage 3 (`S3.1` – `S3.5`)** 接入基于 **Dioxus 0.7 + `dioxus-shadcn`** 的轻量原生桌面预览与局部精修工作台。

## 架构边界（预先锁定）
- 与 `codecard-cli` 共享 `codecard-core`（零反向依赖），读写同一份 `.codecard.yaml` / `.codecard.json` IR；
- 人工精修仅写入 `overrides` 层，不破坏 `card` 语义层；
- 画布缩放/平移、标注拖拽与时间轴拖动必须在薄 WebView JS 控制器内通过 `setPointerCapture` + `rAF` 60fps 完成（零高频帧 Rust IPC）；
- 空闲 CPU `0.0%`（纯事件驱动文件监听、禁用 `backdrop-filter: blur`）；macOS 剪贴板复制走纯 Rust PNG 直写 `NSPasteboardTypePNG`；
- Stage 0–2 期间暂不加入根 `Cargo.toml` `[workspace] members`，以保持核心引擎与 CLI 的零 GUI 极速构建与 CI 门禁。
