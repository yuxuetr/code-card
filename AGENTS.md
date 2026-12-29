# `CodeCard` 项目工程规范与协作指南 (`AGENTS.md`)

> 本文件是 `CodeCard` 仓库的唯一工程约定入口。所有设计、Spike 验证、编码、测试、上游反哺与提交均须遵守本规范。

---

## 1. 项目定位与文档索引（Document-First）

本项目致力于打造面向 AI Agent 与技术创作者的 **纯 Rust 声明式代码卡片与代码动画引擎**：
- 以**单一声明式 IR（`.codecard.yaml` / `.codecard.json` / `.codecard`）**为唯一真相源，彻底消除图像/视频大模型直接“画”代码导致的错字、乱缩进、缺字体、溢出错位与静动态割裂问题。
- 向上提供 **CLI + stdio MCP Server + 开源 AI Agent Skill + 确定性可读性质检闭环**；
- 向下以 **纯 Rust 零 `<foreignObject>` SVG 引擎**驱动 **SVG / 高清透明 PNG / 矢量 PDF / 原生 PPTX（含已有 `.pptx` 占位框原位注入）/ AI 视频透明通道动画（Magic Move + SRT 卡点）**，以及可选的 **Dioxus 0.7 + `dioxus-shadcn` 桌面工作台**。

动手改代码前先查阅以下真相源文档：
- 目标、技术决策与演进边界：[docs/vision-and-roadmap.md](docs/vision-and-roadmap.md)
- 系统架构、IR 分层与阶段规划：[docs/architecture-and-phases.md](docs/architecture-and-phases.md)
- `dioxus-ui` 上游反哺台账：[docs/DIOXUS_UI_FEEDBACK.md](docs/DIOXUS_UI_FEEDBACK.md)
- 当前任务进度清单：[TODOs.md](TODOs.md)

---

## 2. Workspace 架构边界（CRITICAL）

仓库采用最小三 Crate 布局（与 `SpecDraw` 同源分层），严禁破坏单向依赖关系：

| Crate / 目录 | 职责 | 硬性边界 |
| :--- | :--- | :--- |
| `crates/codecard-core` | 声明式 IR、语义锚点解析、`syntect`+`two-face` 语法高亮、ANSI 终端解析、`cosmic-text` 排版测量、布局与标注、确定性质检、纯 SVG / PNG / PDF / PPTX 渲染与注入、Token 级动画插值 | **零 GUI / 零 Dioxus / 零外部进程依赖**；必须保持纯 Rust 无 C 工具链依赖并可编译至 `wasm32-unknown-unknown`（光栅/PDF/PPTX/并行出帧通过 feature gate 控制） |
| `crates/codecard-cli` | 单文件 `codecard` CLI（`init`/`from-file`/`validate`/`render`/`pptx`/`video`/`md`/`fmt`/`watch`/`schema`/`completions`）与 stdio MCP Server（`mcp`） | 不依赖 GUI / WebView / Node.js / Chromium；核心静态图/PDF/PPTX/PNG 序列帧零外部依赖；`ffmpeg` 仅作为可选管道加速器检测调用；所有诊断支持机器可读 JSON 输出 |
| `crates/codecard-studio` | （可选 Stage 3）Dioxus 0.7 + `dioxus-shadcn` 原生桌面预览与局部精修工作台 | 与 CLI 读写同一份 IR；人工精修仅写入 `overrides`，绝不破坏 `card` 语义层 |
| `skills/codecard` | 开源 AI Agent Skill（`SKILL.md` + IR 速查 + 黄金样例 + `PostToolUse` 校验 Hook） | 与 `codecard-core` Schema 及 `codecard` CLI / MCP 工具契约保持严格同步 |

---

## 3. 核心工程红线与代码规范

### 通用与 Rust 铁律
- **缩进**：全仓库统一使用 **2 空格缩进、禁用 Tab**（已在 `rustfmt.toml` / `.editorconfig` 中固化）。
- **生产代码禁 `unwrap()` / `expect()`**：必须通过 `?`、`match`、`if let`、`.ok_or*()`、`.unwrap_or*()` 或类型设计消除非法状态；逻辑不可达分支须写 `unreachable!("具体原因")` 并加注释；例外仅限测试代码、示例与一次性 Spike。
- **核心逻辑优先，拒绝过度抽象**：不为一个实现提前抽 trait/注册表/工厂；不写空壳框架加 `todo!()`；新增代码主体必须是直接产出功能的实现。
- **纯 Rust 与 WASM 兼容红线**：`codecard-core` 默认高亮引擎使用 `syntect` 的纯 Rust `regex-fancy` 后端（严禁引入 C `oniguruma` 或强制 C 工具链的默认依赖），保证 `wasm32-unknown-unknown` 与全平台无痛交叉编译。
- **本地 HTTP 测试**：涉及 `reqwest` 访问本地测试端口时，测试客户端必须启用 `.no_proxy()`。

### 渲染、排版与多端导出红线
- **禁 `<foreignObject>` 与跨端像素一致**：所有输出 SVG 必须为纯标准 SVG 图元，文本宽度测量与换行由 `cosmic-text` 统一计算，提供 `TextRenderMode::BrowserClean`（对外 SVG / `WKWebView` 文本可选中复制）与 `TextRenderMode::UsvgExact`（精确 `<tspan x>` 切分绕过 `usvg` 整行回退覆写缺陷），确保 `usvg` 误差 `≈ 0px`、`WKWebView` 误差 `< 4px` 且 0 裁切。
- **锁定共享 `usvg` 版本**：`resvg` 与 `svg2pdf` 必须对齐同一 `usvg` 主版本（默认锁定 `resvg = "0.45"` + `svg2pdf = "0.13"` 共享 `usvg 0.45.1`，经 Stage 0 Spike 复核后冻结），避免双份 `usvg` 树解析与体积膨胀。
- **PDF 矢量洁净度**：PNG / 视频模式允许使用 SVG `<feDropShadow>` 阴影；PDF 导出模式必须自动切换为纯矢量边框/柔边层，防止 `svg2pdf` 对滤镜区触发模糊光栅化。
- **零外部强依赖底线**：SVG、PNG、矢量 PDF、PPTX 导出/占位注入、PNG 透明序列帧必须 100% 纯 Rust 完成；视频封装（ProRes 4444 `.mov` / WebM VP9 Alpha / `.mp4`）通过可选 `ffmpeg` Raw RGBA stdin 管道实现，检测不到 `ffmpeg` 时优雅降级输出 PNG 序列帧与可直接复用的 `ffmpeg` 命令。
- **语义锚点优先**：`focus`、`diff`、`fold`、`annotations` 必须同时支持行号与代码子串锚点（`match` / `range`），从设计上根治 AI 数错行号的问题。

### 质检门禁纪律
- `codecard-core::lint` 中**每一条新增质检规则**都必须具备**反向验证测试**：构造必定违规的输入验证其报红（返回预期诊断码），修复后验证其报绿（0 错误/0 告警）。

### 可选桌面 Studio 交互与功耗红线（Stage 3）
- **Dioxus 0.7 & `dioxus-shadcn`**：仅使用 Dioxus 0.7 API；优先复用 `dioxus-shadcn` 组件而非手写基础控件；Web/WASM 路径禁用 `'unsafe-eval'`。
- **禁高频帧 Rust IPC**：画布平移、缩放、标注拖拽与时间轴拖动必须在薄 WebView JS 控制器内通过 `setPointerCapture` + `requestAnimationFrame` 完成，仅在交互结束提交一次语义事件。
- **无 Portal 与 `overflow-hidden` 适配**：画布 `ContextMenu` / `Popover` / `Dialog` 必须挂载在 Transform 容器与 `ResizablePanelGroup` 外部。
- **零空闲功耗与剪贴板安全**：严禁使用高开销 `backdrop-filter: blur(...)` 与轮询线程；文件监听纯事件驱动；macOS「Copy PNG」必须走纯 Rust PNG 编码直写 `NSPasteboardTypePNG`，严禁走 `NSImage`/`ImageIO`/`libTIFF` 路径规避 `SIGBUS`。

---

## 4. 上游 `dioxus-ui` 协同与反哺规范（Stage 3 启用）

- 上游组件库：[github.com/dioxuspress/dioxus-ui](https://github.com/dioxuspress/dioxus-ui)（`dioxus-shadcn`）。
- 发现通用桌面组件缺陷或缺失时，先在 [docs/DIOXUS_UI_FEEDBACK.md](docs/DIOXUS_UI_FEEDBACK.md) 登记 `FB-codecard-NNN` 及最小复现证据，再统一向上游提 PR 并过其 `npm run verify`（公开仓 Commit/PR 用英文、无 `Co-Authored-By:`）。
- 绝不把代码卡片画布、语法高亮器、时间轴关键帧引擎等业务组件塞入 `dioxus-ui`。

---

## 5. 验证门禁（代码变更提交前必跑）

- **Stage 0 文档与 Spike 阶段**：确保所有规划文档链接有效、Spike 实验具备可复现代码与量化实测报告。
- **Stage 1+ Workspace 建仓后**，所有代码提交前必须全绿通过：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p codecard-core --target wasm32-unknown-unknown
cargo check -p codecard-core --no-default-features --features wasm --target wasm32-unknown-unknown
```

*(Stage 3 接入 `codecard-studio` 后追加 `node crates/codecard-studio/tests/viewport_js_test.mjs`。)*

---

## 6. Git 分支、Commit 与 TODO 驱动纪律

- **分支策略**：除仓库首个初始化提交外，严禁直接在 `main` 分支开发；每次任务从最新 `main` 切出 `feat/<kebab-case>` 或 `fix/<kebab-case>`。
- **Commit 格式**（严禁附带 `Co-Authored-By:`）：
  - 首行：英文 Conventional Commit 祈使句（`<type>(<scope>): <desc>`，≤72 字符，句尾无句号）。
  - 空行 + 中文 `- ` 逐条改动列表；使用 `HEREDOC` 传参防换行丢失。
- **TODO 驱动节奏**：
  - 严格按 [TODOs.md](TODOs.md) 顺序推进；使用平铺复选框 `- [ ]` / `- [x]`，禁止嵌套子复选框，子说明用无 `[ ]` 的缩进条目。
  - 每个任务完成并通过门禁后：先做原子 `git commit`，再将 `TODOs.md` 对应项翻转为 `- [x] **ID** *(DONE)*: ...`。
  - `git push`、合并主干及破坏性 Git 操作须经用户明确确认。
