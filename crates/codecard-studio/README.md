# `CodeCard.app` (`codecard-studio` — Dioxus 0.7 + `dioxus-shadcn` Desktop App)

> 基于 **Dioxus 0.7 + `dioxus-shadcn 0.11.0`** 的轻量原生桌面可视化编辑与局部精修应用（`v0.5.0` Stage 5 + Stage 6 全量落地）。

## 核心特性与架构红线
- 与 `codecard-cli` 共享同一套 `codecard-core`（零反向依赖），读写同一份 `.codecard.yaml` / `.codecard.json` IR，内置 7 份 SIL OFL 1.1 `@font-face` 与自定义本机/外挂字体动态 `@font-face` 注入，与 CLI `resvg`/`svg2pdf` 像素对齐；
- **开箱即用的创作者入口**：顶栏一键 `New`（4 种卡片形态零告警模板）、`Open`、`Import`（任意源码 `.rs`/`.ts`/`.py`/`.go` 直转代码卡）、`Save` / `Save As`（`Cmd/Ctrl+Shift+S`），并原生接通 **macOS Finder 双击打开（`Event::Opened`）与窗口文件拖放**；
- **左侧 `Visual` / `IR Source` 双模式编辑面板**：免手写 YAML 直接编辑标题/副标题/页脚/署名角标（`meta.watermark`）/slug、Single/Split/Diff/Sequence 代码正文、终端输出坞、点击代码行/区间与**行内快捷 Token 芯片**添加 `focus` 高亮、`annotations` 气泡（带实时 `resolve_anchor` 绿/红校验徽章）与 **`Folded Ranges` (`fold`) 代码折叠**，以及 `sequence` 多步骤分镜增删/复制/重排/时长/过渡/推镜头相机编辑，并可一键切换纯 Rust 语法高亮 IR 源码；
- **序列时间轴实时播放**：`sequence` 卡片内置 `Play`/`Pause`（画布空格快捷键）与 `Loop` 实时 1.0× 预览，暂停或切换非分镜时立即取消异步任务；
- **纯事件驱动 `notify` 热重载与零空闲功耗**：父目录原子保存兼容、零轮询 `Condvar/Waker`、外部 AI 改写 `card` 时保留 `overrides` 并提示孤立项；零 `backdrop-filter`，Release 实机带活跃文件监听空闲 CPU **`0.0%`**；
- **薄 WebView JS 60fps 视口控制器**（`assets/viewport.js`，`setPointerCapture` + `rAF` + CSS `matrix(...)` 与标注拖拽，经 `node crates/codecard-studio/tests/viewport_js_test.mjs` 验证 **0 高频帧 Rust IPC**）；
- **右侧 `Design` / `Lint` / `Export` 三标签检查器**：**20 套 WCAG-AA 深/浅分组色卡预览选择器** + 一键 `Set Default` 记忆、**10 套纯矢量渐变壁纸 + Custom 角度/圆角/2–3 色标自定义渐变编辑器**、`Padding` / `Font Size` 滑块、4 类 Chrome / 3 类阴影 / 7 类画布预设 / 自定义代码字体、诊断定位自动跳转 IR 行号、macOS 纯 Rust PNG 直写 `NSPasteboardTypePNG`（绕开 `ImageIO`/`libTIFF` `SIGBUS`，启动前自动净化 `LD_LIBRARY_PATH`）与一键导出 SVG / 2×·3× PNG / 0 光栅矢量 PDF / PPTX / 透明视频。

## 快速运行与安装 macOS `.app`

```bash
# 打开内置黄金样例（ppt | pdf | diff | video）
cargo run --release -p codecard-studio -- --sample video

# 打开并实时监听磁盘上的 CodeCard IR 文件
cargo run --release -p codecard-studio -- fixtures/ppt-tokio-mutex.codecard.yaml

# 一键构建并安装原生 macOS CodeCard.app（默认安装至 /Applications，或传 --user 至 ~/Applications）
./scripts/install-studio-app.sh

# 打包带 /Applications 快捷方式的 macOS .dmg（支持 --sign-identity 传入 Developer ID Application）
./scripts/install-studio-app.sh --dmg dist/CodeCard.dmg
```

## macOS Developer ID 签名与 Apple 公证（Release CI）

`.github/workflows/release.yml` 已接入条件式 Developer ID 签名与 Apple Notarization（覆盖 `CodeCard.app` `.dmg` 与 `codecard` macOS CLI 二进制）：
- 在仓库 GitHub Actions Secrets 中配置以下 7 项时，Release 流水线自动执行 Hardened Runtime 签名、Apple `notarytool` 公证、`stapler` 装订与 `spctl` Gatekeeper 校验：
  - 签名证书组：`APPLE_SIGNING_IDENTITY`、`APPLE_CERTIFICATE`（`.p12` Base64）、`APPLE_CERTIFICATE_PASSWORD`、`KEYCHAIN_PASSWORD`
  - 公证密钥组：`APPLE_API_KEY`、`APPLE_API_ISSUER`、`APPLE_API_KEY_P8`（`.p8` Base64）
- 未配置全部 Secrets 时（如 Fork / 本地测试）自动降级为完整 ad-hoc 签名；若仅配置部分 Secrets，流水线立即 fail-fast 阻止误发未公证包。
