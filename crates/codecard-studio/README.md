# `codecard-studio` (Dioxus 0.7 + `dioxus-shadcn` Desktop Studio)

> 基于 **Dioxus 0.7 + `dioxus-shadcn 0.11.0`** 的轻量原生桌面预览与局部精修工作台（Stage 3 `v0.3` 已落地）。

## 核心特性与架构红线
- 与 `codecard-cli` 共享同一套 `codecard-core`（零反向依赖），读写同一份 `.codecard.yaml` / `.codecard.json` IR，内置 7 份 SIL OFL 1.1 `@font-face` 与 CLI `resvg`/`svg2pdf` 像素对齐；
- **纯 Rust 语法高亮 IR 编辑器**（零 `'unsafe-eval'`）+ **纯事件驱动 `notify` 热重载**（父目录原子保存兼容、零轮询 `Condvar/Waker`、外部 AI 改写 `card` 时保留 `overrides` 并提示孤立项）；
- **薄 WebView JS 60fps 视口控制器**（`assets/viewport.js`，`setPointerCapture` + `rAF` + CSS `matrix(...)` 与标注拖拽，经 `node crates/codecard-studio/tests/viewport_js_test.mjs` 验证 **0 高频帧 Rust IPC**）；
- **`sequence` 分镜时间轴滑块**（实时预览 Magic Move / 推镜头 / 打字机中间帧）、Transform 外挂载右键菜单与全局原子 Undo/Redo；
- **`Design` / `Lint` / `Export` 三标签检查器**：5 套主题 / 4 类 Chrome / 3 类阴影 / 7 类画布预设即时切换、诊断路径行号定位、macOS 纯 Rust PNG 直写 `NSPasteboardTypePNG`（绕开 `ImageIO`/`libTIFF` `SIGBUS`，启动前自动净化 `LD_LIBRARY_PATH`）与一键导出 SVG / 2×·3× PNG / 矢量 PDF / PPTX / 透明视频；
- **零空闲功耗验收**：零 `backdrop-filter`，Release 实机带活跃文件监听线程空闲 CPU **`0.0%`**。

## 快速运行

```bash
# 打开内置黄金样例（ppt | pdf | diff | video）
cargo run --release -p codecard-studio -- --sample video

# 打开并实时监听磁盘上的 CodeCard IR 文件
cargo run --release -p codecard-studio -- fixtures/ppt-tokio-mutex.codecard.yaml
```
