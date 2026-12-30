# `codecard-studio` (Dioxus 0.7 + `dioxus-shadcn` Desktop Studio)

> 基于 **Dioxus 0.7 + `dioxus-shadcn 0.11.0`** 的轻量原生桌面可视化编辑与局部精修工作台（Stage 5 `v0.5` 已落地）。

## 核心特性与架构红线
- 与 `codecard-cli` 共享同一套 `codecard-core`（零反向依赖），读写同一份 `.codecard.yaml` / `.codecard.json` IR，内置 7 份 SIL OFL 1.1 `@font-face` 与自定义本机/外挂字体动态 `@font-face` 注入，与 CLI `resvg`/`svg2pdf` 像素对齐；
- **左侧 `Visual` / `IR Source` 双模式编辑面板**：免手写 YAML 直接编辑标题/副标题/页脚/slug、Single/Split/Diff/Sequence 代码正文、终端输出坞、所见即所得点击代码行/区间添加 `focus` 高亮与 `annotations` 气泡（自动优先生成校验 `match`/`range` 语义锚点）、以及 `sequence` 多步骤分镜增删/复制/重排/时长/过渡/推镜头相机编辑，并可一键切换纯 Rust 语法高亮 IR 源码；
- **纯事件驱动 `notify` 热重载**（父目录原子保存兼容、零轮询 `Condvar/Waker`、外部 AI 改写 `card` 时保留 `overrides` 并提示孤立项）；
- **薄 WebView JS 60fps 视口控制器**（`assets/viewport.js`，`setPointerCapture` + `rAF` + CSS `matrix(...)` 与标注拖拽，经 `node crates/codecard-studio/tests/viewport_js_test.mjs` 验证 **0 高频帧 Rust IPC**）；
- **右侧 `Design` / `Lint` / `Export` 三标签检查器**：**20 套 WCAG-AA 深/浅分组色卡预览选择器** + 一键 `Set Default` 记忆、**10 套纯矢量渐变壁纸芯片**、4 类 Chrome / 3 类阴影 / 7 类画布预设 / 自定义代码字体、诊断定位自动跳转 IR 行号、macOS 纯 Rust PNG 直写 `NSPasteboardTypePNG`（绕开 `ImageIO`/`libTIFF` `SIGBUS`，启动前自动净化 `LD_LIBRARY_PATH`）与一键导出 SVG / 2×·3× PNG / 0 光栅矢量 PDF / PPTX / 透明视频；
- **零空闲功耗验收**：零 `backdrop-filter`，Release 实机带活跃文件监听线程空闲 CPU **`0.0%`**。

## 快速运行与安装 macOS `.app`

```bash
# 打开内置黄金样例（ppt | pdf | diff | video）
cargo run --release -p codecard-studio -- --sample video

# 打开并实时监听磁盘上的 CodeCard IR 文件
cargo run --release -p codecard-studio -- fixtures/ppt-tokio-mutex.codecard.yaml

# 一键构建并安装原生 macOS CodeCard Studio.app（默认安装至 /Applications，或传 --user 至 ~/Applications）
./scripts/install-studio-app.sh
```
