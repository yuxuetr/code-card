# TODOs: CodeCard

> 标准化任务清单（供 `agy`、iTerm2 Status Bar 与 `agy-iterm-watch` 自动解析进度）。
> 规划背景见 [docs/vision-and-roadmap.md](docs/vision-and-roadmap.md) 与 [docs/architecture-and-phases.md](docs/architecture-and-phases.md)。

## Stage 0: 技术选型验证与规格锁定

- [x] **S0.0** *(DONE)*: 初始化项目仓库、工程规范、架构路线、反哺台账与任务清单 — `.gitignore`, `.editorconfig`, `rustfmt.toml`, `LICENSE`, `README.md`, `AGENTS.md`, `docs/vision-and-roadmap.md`, `docs/architecture-and-phases.md`, `docs/DIOXUS_UI_FEEDBACK.md`, `TODOs.md`
- [x] **S0.1** *(DONE)*: 完成语法高亮、等宽中英字体与纯 SVG 渲染一致性 Spike — 实测 `syntect (regex-fancy)` + `two-face` 覆盖度与 `wasm32` 编译，对比 `Maple Mono CN` vs `JetBrains Mono + Noto Sans SC` 在 `cosmic-text 0.19` + `resvg 0.45` + `svg2pdf 0.13` 下的对齐精度与体积，沉淀实测报告至 `docs/spikes/01-highlight-font-parity.md`（199 语言 8/8 命中、0 `onig`、`wasm32` 绿灯；锁定 `jb_noto` 5.33 MiB 默认内置 + 可选 `Maple Mono CN` 外挂；实测 `usvg` 0.00px、`WKWebView` 0.02px、三格式 29.47ms、PDF 0 光栅图，并捕获并根治 `usvg 0.45.1` 朴素多 span Emoji Panic）
  - 覆盖 Rust / TS / TSX / Python / Go / SQL / Bash / Diff 8 门语言与中文注释、Emoji、代码连字
  - 验证 `BrowserClean` / `UsvgExact` 双模式偏差 `< 4px` 且 0 裁切，确认 PDF 阴影矢量降级方案与包体积预算
- [x] **S0.2** *(DONE)*: 完成 `.pptx` 占位框原位注入与并行视频出帧吞吐 Spike — 验证纯 Rust `flate2`/`roxmltree` 向真实 `.pptx` 模板 `{{code:slug}}` 原位注入 300 DPI 透明 PNG，实测 `rayon` + `resvg` 渲染 1080p 300 帧耗时及 `ffmpeg` Alpha 管道，产出 `docs/spikes/02-pptx-and-video-perf.md`（双页 300 DPI 原位注入 87.32ms，经 `unzip -t` 与 LibreOffice Impress 渲染目检通过；1080p 300 帧全帧并行 0.442s / 静止去重 0.088s，ProRes 4444 `yuva444p12le` 与 WebM VP9 `alpha_mode=1` 经 `ffprobe` 与实机叠底无黑边验证）
  - 验证注入后的 `.pptx` ZIP/XML 结构完整且可在 Keynote/PowerPoint 正常打开
  - 验证 10s @ 30fps (300 帧) 1080p 渲染耗时 `< 5s` 且 `ffprobe` 识别出有效 Alpha 透明通道
- [x] **S0.3** *(DONE)*: 撰写统一声明式 IR v0.1 规格与 4 类黄金样例 — 明确 `meta`/`canvas`/`theme`/`card` (`single`/`split`/`diff`/`sequence`)/`overrides`、语义锚点（`match`/`range`）与 10 项诊断码契约，写入 `docs/ir-spec-v0.1.md`（覆盖 `single`/`split`/`diff`/`sequence` 4 形态、重点行 4 模式 `spotlight`/`band`/`box`/`popout` 与 13 项标准诊断码，落地 `fixtures/` 下 3 份 YAML + 1 份 JSON 黄金样例并全部通过语法与锚点自洽校验）
  - 细化重点单行/多行着重提示契约：`focus.mode`（`spotlight`/`band`/`box`/`popout`）、`dim_opacity`、`context_lines` 自动折叠、非连续多组 `focus.items[]`（含 `tone`/`badge`/`label`）与行内 Token 标注
  - 产出覆盖 PPT 16:9、矢量 PDF、对比 Diff 与多步视频分镜的 4 份标准 YAML/JSON 黄金样例
- [x] **S0.4** *(DONE)*: 初始化 Rust 三 Crate Workspace 脚手架与基础 CI 门禁 — 建立 `crates/codecard-core`、`crates/codecard-cli`（及可选预留 `crates/codecard-studio`）与 `Cargo.toml` 锁定依赖，通过 `fmt`/`clippy -D warnings`/`test` 及双 `wasm32` 编译检查（`Cargo.toml` + `clippy.toml` + `.github/workflows/ci.yml` + `Cargo.lock` 零 `onig` 审计，5 项门禁 0 警告全绿，4 份黄金样例在单测中通过 `serde-saphyr`/`serde_json` 解析校验）

## Stage 1: Pure-Rust 核心引擎 + PPT/PDF + CLI/MCP + AI Skill (v0.1)

- [x] **S1.1** *(DONE)*: 实现 `codecard-core::ir` 强类型模型、YAML/JSON 无损编解码与 `schemars` Schema 导出 — 含精确 `line`/`column` + `Did you mean` 错误恢复、`overrides` 合并与孤立项检测，落地 `fixtures/` 4 份黄金样例往返测试（落地 `diagnostics.rs`、`ir/mod.rs`、`ir/syntax.rs`，4 份黄金样例 YAML↔JSON 无损 `PartialEq` 往返通过，14/14 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S1.2** *(DONE)*: 实现 `codecard-core::{highlight, text, theme}` 高亮、字体与主题引擎 — 接入 `syntect (regex-fancy)` + `two-face` 150+ 语言与 ANSI 终端解析、内置 SIL OFL 1.1 字体、`BrowserClean`/`UsvgExact` 双模式排版，落地 5 套 WCAG-AA 暗/亮/印刷主题（内置 7 份 `jb_noto` SIL OFL 1.1 字体 + `THIRD_PARTY_NOTICES.md`，落地 `theme.rs` 5 套 WCAG-AA 数学实测通过主题、`highlight.rs` 199 语法 + ANSI SGR 真彩解析、`text.rs` `cosmic-text 0.19` 双模式排版/禁连字拆 span/Emoji+VS16 过滤与缺字形审计；24/24 单测、零 `onig`、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S1.3** *(DONE)*: 实现语义锚点解析器、自适应可读性布局与标注气泡引擎 (`anchor` + `layout`) — 支持行号与 `match`/`range` 内容锚定、画布预设与可读字号缩放、长行折行与折叠、重点单行/多行着重提示、行内词级 Diff、`split` 双栏、终端输出坞与无碰撞标注气泡（落地 `anchor.rs`、`diff.rs`、`layout.rs`，覆盖单行/连续/多组非连续重点行 4 种模式 `spotlight`/`band`/`box`/`popout`、`①`/`②` 徽标美化、`context_lines` 自动折叠、词级 LCS Diff、双栏 `split` 与碰撞自检；4 份黄金样例布局 0 锚点错/0 碰撞，35/35 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
  - 完整落地单行、连续多行、非连续多组重点行与行内 Token 强调：支持 `spotlight`（压暗非重点行 + 左竖条 + 色带）、`band`、`box`、`popout`（微放大浮出特写）、`context_lines` 上下文自动折叠及内联编号徽标 `①`/`②` 与提示标签无碰撞排布
- [x] **S1.4** *(DONE)*: 实现 10 项确定性可读性与视觉质检门禁 (`lint`) 及无损安全 `--fix` — 覆盖溢出、字号下限、行数密度、锚点失效、缺字形、标注碰撞、对比度、禁用词与孤立覆盖项，并输出紧凑 `summary` JSON（落地 `lint.rs` 覆盖 IR v0.1 全部 13 项标准诊断码与 3 项无损安全 `--fix`，13/13 项门禁全部具备红→绿反向验证单测，4 份黄金样例均 0 错误/0 告警通过 `--strict`；49/49 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
  - 每一项门禁均须具备红→绿反向验证单元测试（造违规输入确认报红，修复后报绿）
- [x] **S1.5** *(DONE)*: 实现纯 SVG、高分透明 PNG (`resvg`) 与矢量 PDF (`svg2pdf`) 渲染管线 — 支持 `single`/`split`/`diff` 完整视觉渲染、重点行分级强调（含 PDF 亮色压暗保底与纯矢量边框降级），完成全部静态黄金样例 2× PNG 视觉目检与 `< 50ms` 性能验收（启用共享 `usvg 0.45.1` 的 `resvg 0.45` + `svg2pdf 0.13` 并缓存 `usvg::fontdb`；落地 `render/mod.rs` 与 `render/export.rs`，透明卡片标题内嵌防白底隐身、`blur` 阴影 PDF 自动降级为 0 光栅图纯矢量软影；全部 5 张 2× PNG 经多模态目检 0 错位/0 遮挡，Release 实测 SVG `0.5–8.5ms`、PDF `4.7–17.8ms` 且 0 `/Subtype /Image`、`a4-print` 2× PNG `42.9ms`；52/52 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S1.6** *(DONE)*: 实现纯 Rust PPTX 导出与已有 `.pptx` 模板占位框原位注入 (`export::pptx`) — 支持单卡/多卡生成 16:9 `.pptx` 幻灯片，以及 `pptx scan` / `pptx inject` 读取 `{{code:slug}}` 精确 EMU 尺寸并原位注入 300 DPI 透明卡片（启用纯 Rust `crc32fast`/`flate2`/`roxmltree`；落地 `export/pptx.rs` 支持单卡/多步分镜 16:9 独立 `.pptx` 生成与既有 `.pptx` 模板 `{{code:<slug>}}` + `descr="codecard:<slug>"` 扫描和原位等比注入，经 `unzip -t` 15/15 OK 与 LibreOffice Impress 渲染双页目检通过；54/54 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S1.7** *(DONE)*: 实现 `codecard-cli` 单文件 CLI 与 stdio MCP Server — 交付 `init`/`validate`/`render`/`pptx`/`fmt`/`watch`/`schema`/`completions`/`mcp` 子命令，MCP 支持本地 `path` 入参及 `include_png_preview: true` 多模态视觉自检（落地 `templates.rs`、`mcp.rs`、`main.rs`，交付 10 项 CLI 子命令含 `--font-dir` 外挂字体与 6 项 stdio MCP 工具，4 套 `init` 模板均 0 告警通过 `--strict`，MCP `include_png_preview: true` 实测回传多模态 Base64 PNG；57/57 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S1.8** *(DONE)*: 编写开源 AI Agent Skill (`skills/codecard/`) 并完成端到端自愈实测 — 交付 `SKILL.md`、IR 速查表、黄金样例与 `PostToolUse` 校验 Hook，实测 AI Agent 1–2 轮内零告警产出 PPT/PDF 代码卡片（交付 `skills/codecard/{SKILL.md,references/ir-quickref.md,hooks/post-tool-use-validate.sh,examples/*}`，4 份样例均通过 Hook 严格校验；端到端 2 轮自愈实测 Round 1 精准拦截 4 类违规并返回 `exit 2`，Round 2 结合提示与 `--fix` 达成 0 错误/0 告警并在 `129.49 ms` 内四格式联出 SVG/PNG/PDF/PPTX）
- [x] **S1.9** *(DONE)*: 完成 Stage 1 全量门禁回归、单二进制体积审计与 `v0.1.0` 里程碑收口 — 验证零外部动态库依赖、Release 渲染耗时 `< 50ms`、双 `wasm32` 编译与真实 `.pptx`/PDF 交付目检通过（Release 单文件 `15 MB`、`otool -L` 仅链接 3 个 macOS 系统库且 0 `onig`/外部库；冷启动单次 CLI 导出 SVG `21–36ms`、0 光栅矢量 PDF `25–47ms`、1× PNG `41–46ms`；6 页组合 PPTX 与纯矢量 PDF 经 `unzip -t`、LibreOffice Impress 与 `pdftoppm` 视觉目检全部通过，同步更新 `README.md`；57/57 单测、`clippy -D warnings` 与双 `wasm32` 全绿）

## Stage 2: AI 视频辅助代码动画引擎 (v0.2)

- [x] **S2.1** *(DONE)*: 实现 `sequence` 多步分镜布局引擎与逐页递进 PPTX 导出 — 统一分步静态图（`step-01.png`...）与“一步一页”PPTX 自动生成，支持步骤继承前步代码仅切聚焦/标注（落地 `animate/storyboard.rs` 与 `StepLayoutOverrides` 双遍跨步几何锁定，全分镜统一字号、画布、行号/diff 槽位 `code_x` 与窗口顶边锚点；打通 `export/pptx.rs` 与 CLI `--all-steps`/`pptx export`，3 步透明 PNG 与 18 项 `unzip -t` OK 的 3 页递进 `.pptx` 经多模态目检 0 抖动；61/61 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S2.2** *(DONE)*: 实现纯 Rust Token 级 Myers/LCS Diff 与 Magic Move 轨迹插值 (`animate::magic_move`) — 匹配 Token 平滑位移动画与色彩插值、增删 Token 渐入渐出、窗口尺寸平滑过渡与单步时间轴确定性求值测试（落地 `animate/magic_move.rs` 两级层次化行级+词级+受限跨行标识符 LCS、`cubic-bezier(0.22, 1.0, 0.36, 1.0)` 缓动、`CompiledStoryboard` 预编译零锁时间轴求值、窗口高度/行号/副标题/终端平滑过渡，完成 `t=0.0/0.25/0.5/0.75/1.0` 确定性求值与多时间戳光栅帧单测；64/64 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S2.3** *(DONE)*: 实现聚焦推镜头相机、重点行聚光灯平滑滑移、打字机逐字揭示、终端输出滑入与标注弹出动效 — 支持重点单行/多行高亮带跨步平滑移位、非重点行明暗渐变与适配 16:9 / 9:16 的局部推镜头特写，确保文字边缘锐利无抖动（落地 `animate/effects.rs` 矢量 `<g id="camera">` 推镜头相机（16:9 与 9:16 聚焦区安全边界零裁切）、跨步聚光灯高亮带平滑滑移与色调渐变、UTF-8 中英安全打字机逐字揭示与实时光标、`Fade` 唯一 ID 交叉淡入淡出及标注弹出/终端滑入动效，全面接入 `CompiledStoryboard`；67/67 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S2.4** *(DONE)*: 实现 SRT 字幕与 TTS 时间戳绑定器 — 解析标准 `.srt` / JSON 词级时间戳并与 `sequence` `steps` 对齐，支持 `at` / `duration_ms` / `--srt` 校验（防时间倒挂或过短不可读）（落地 `animate/timeline.rs` 支持标准 `.srt`（含 BOM/CRLF/多行/`[step:<id>]`）与 Whisper/Edge-TTS/显式 `cues` JSON 词句时间戳解析、优先级对齐绑定、`MIN_READABLE_STEP_MS` 可读性/倒挂/重叠校验及 `Document`/`Storyboard` 回写，同时扩展 `lint::check_timeline` 与 CLI `codecard validate --srt / --tts-json`；72/72 单测、`clippy -D warnings` 与双 `wasm32` 全绿）
- [x] **S2.5** *(DONE)*: 实现 `rayon` 并行 RGBA 出帧、零依赖 PNG 序列与可选 `ffmpeg` Alpha 管道及叠层合成 — 零依赖导出透明 PNG 序列帧/GIF；检测到 `ffmpeg` 时零临时文件直出 ProRes 4444 `.mov`、WebM VP9 Alpha、`.mp4` 并提供 `codecard video composite`（启用 `rayon 1.12` 置于 `animate` feature 保持 `wasm32` 零依赖；落地 `animate/render.rs` 16 帧分批并行出帧、静止 Hold 帧 O(1) 缓存去重、反预乘直通道 RGBA 与零依赖透明 PNG 序列导出；落地 `codecard-cli/src/video.rs` 实现 `codecard video render`（`prores-alpha`/`webm-alpha`/`mp4`/`gif`/`png-seq` 及无 `ffmpeg` 优雅降级）与 `codecard video composite`（保留原音轨+VP9 Alpha 显式解码叠底）；76/76 单测、`clippy -D warnings`、双 `wasm32` 与零 `onig` 全绿）
- [x] **S2.6** *(DONE)*: 扩展视频 MCP 工具与 AI 视频 Skill 指南并完成性能/Alpha 通道验收 — 验证 10s @ 30fps 1080p 透明动画渲染 `< 5s`、`ffprobe` Alpha 通道完整且实机叠底无黑边（MCP 新增第 7 工具 `codecard_video`（支持 `render`/`composite` 与 `include_keyframe_preview` 多模态自检）并升级 `codecard_validate`/`codecard_pptx`；同步更新 `skills/codecard/{SKILL.md,references/ir-quickref.md}` 与 `README.md`；Release 16 MB 单文件零外部动态库实测 10s @ 30fps 1080p 300 帧：纯 Rust PNG 序列 `0.262 s`、WebM VP9 Alpha `2.212 s`（`alpha_mode=1`）、ProRes 4444 Alpha `4.015 s`（`yuva444p12le`），实机 `codecard video composite` 叠底蓝粉渐变背景 5 关键帧多模态目检 0 黑边/0 副标题重影/推镜头居中锐利；76/76 单测、`clippy -D warnings`、双 `wasm32` 与零 `onig` 全绿）

## Stage 3: 可选 Dioxus 0.7 桌面 Studio、Markdown 管线与 WASM (v0.3)

- [x] **S3.1** *(DONE)*: 搭建 `codecard-studio` 三栏工作台与纯事件驱动文件热重载 — 基于 Dioxus 0.7 + `dioxus-shadcn` 实现语法高亮 IR 编辑器、`notify` 保存热刷新与 `overrides` 隔离保护（正式将 `crates/codecard-studio` 纳入 Workspace；落地 `fonts.rs` 7 份内置 SIL OFL 1.1 `@font-face` 进程缓存注入、`highlight.rs` 纯 Rust YAML/JSON 零 eval 语法高亮器、`watcher.rs` 父目录原子保存兼容+零轮询 `Condvar/Waker` 事件监听、`state.rs` 单真相源工作区与外部更新 `overrides` 隔离保护/孤立项检测及原子 Undo/Redo、`app.rs` Dioxus 0.7 + `dioxus-shadcn 0.11.0` 三栏 `ResizablePanelGroup` 工作台；90/90 单测、零 `backdrop-filter`、`clippy -D warnings`、双 `wasm32` 与零 `onig` 全绿）
- [ ] **S3.2**: 实现薄 WebView JS 60fps 视口控制器、分镜时间轴滑块与标注微调 — 严守零高频帧 IPC 红线、Transform 外挂载 Overlay 与原子 Undo/Redo 栈
- [ ] **S3.3**: 实现主题/画布/质检告警定位检查器、macOS 纯 PNG 剪贴板与多格式导出 — 绕开 `ImageIO`/`libTIFF` `SIGBUS` 直写 `NSPasteboardTypePNG`，支持一键导出 SVG/PNG/PDF/PPTX/视频
- [ ] **S3.4**: 实现 `codecard md` Markdown/Slidev/Marp 代码块管线与 `codecard_core.wasm` 最小浏览器 Playground — 支持 `--write`/`--check` 增量渲染与 CI 新鲜度门禁，验证 WASM 零 `'unsafe-eval'` 且体积 `< 4 MiB`
- [ ] **S3.5**: 复核 `docs/DIOXUS_UI_FEEDBACK.md` 上游反哺并完成 Stage 3 实机功耗验收 — 验证 Release Studio 空闲 CPU `0.0%`、零 `backdrop-filter` 回退与全仓门禁绿灯

## Stage 4: 真实源码提取、PDF 原位叠图与开源分发 (v0.4+)

- [ ] **S4.1**: 实现真实源码切片与 Git Diff 自动转卡片 (`codecard from-file` / `--git <range>`) — 直接从仓库源码或 Git Commit 确定性提取 `single`/`diff`/`sequence` IR，杜绝 AI 手抄误差
- [ ] **S4.2**: 实现已有 PDF 指定页码与留白坐标矢量叠加 — 探索纯 Rust PDF 叠图方案，支持将矢量代码卡片无损贴入已有 PDF 留白区
- [ ] **S4.3**: 落地多平台 CI/Release 自动化分发流水线与开源首发材料 — 覆盖 macOS/Linux/Windows CLI、Desktop 安装包、Homebrew / `cargo-binstall` / `install.sh`、`SHA256SUMS` 与 PPT/PDF/视频展示集
