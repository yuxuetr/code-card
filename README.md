# CodeCard

**AI-Native Declarative Code Card & Code Animation Engine (Pure Rust)**

> 解决 AI 生成技术 PPT、技术 PDF 与技术视频时，代码卡片“不生成、画错字、乱换行、缺字体、静动态割裂”的工程痛点。

## 核心理念

不要让概率型图像/视频大模型去“画”代码像素。**CodeCard** 采用“**AI 产出声明式语义 IR，纯 Rust 引擎做 100% 确定性渲染与注入**”的架构：

- **统一声明式 IR（`.codecard.yaml` / `.codecard.json` / `.codecard`）**：支持单卡（`single`）、对比卡（`split`）、差异卡（`diff`）与多步分镜演进（`sequence`），内置代码子串**语义锚点（Semantic Anchor）**避免 AI 数错行号，内置单行/多行/多组非连续重点行着重提示（`spotlight` / `band` / `box` / `popout` + `context_lines` 自动折叠 + Token 标注）。
- **零 `<foreignObject>` 纯 Rust 像素级渲染**：`syntect (regex-fancy)` + `two-face`（199 种语法 + ANSI 终端解析）+ `cosmic-text` 精确中英混排测量 + 内置 SIL OFL 1.1 字体（`JetBrains Mono` + `Inter` + `Noto Sans SC`，并支持 `--font-dir` 外挂 `Maple Mono CN`），零外部动态库依赖，稳定输出：
  - **SVG / 高清透明 PNG**（`resvg`）
  - **0 光栅图纯矢量 PDF**（`svg2pdf`，自动降级阴影为纯矢量多层软影）
  - **独立 16:9 PPTX 幻灯片 & 已有 `.pptx` 占位框原位注入**（`codecard pptx scan` / `inject`，`sequence` 分镜自动“一步一页”跨步零抖动对齐）
  - **AI 视频辅助透明通道代码动画**（Token 级 Magic Move + 聚光灯滑移 + 16:9/9:16 矢量推镜头相机 + UTF-8 打字机 + SRT/TTS 词级时间戳绑定 + `rayon` 分批并行出帧 + ProRes 4444 / WebM VP9 Alpha / 零依赖 PNG 序列 + `codecard video composite` 无黑边叠底）
- **AI 自愈闭环**：单文件 CLI（零外部动态库）+ stdio MCP Server（7 项工具，支持 `include_png_preview` / `include_keyframe_preview` 多模态视觉自检）+ 开源 AI Agent Skill（[skills/codecard/](skills/codecard/)），内置 13 项确定性可读性与视觉质检门禁与无损 `--fix`。

## 快速开始 (`v0.3.0`)

```bash
# 从源码编译单文件 CLI（Rust 1.89+，零 C 工具链依赖）
cargo build --release -p codecard-cli

# 1. 生成零告警起始模板（single | split | diff | sequence）
codecard init single --slug tokio-mutex --preset ppt-16x9 -o card.codecard.yaml

# 2. 严格运行 13 项确定性门禁（可加 --fix 自动修复，或 --srt / --tts-json 校验分镜卡点）
codecard validate card.codecard.yaml --strict --json

# 3. 一次导出 SVG / 2x 透明 PNG / 零光栅矢量 PDF / 16:9 PPTX（多步分镜可加 --all-steps）
codecard render card.codecard.yaml --format svg,png,pdf,pptx --scale 2.0 -o ./out --strict

# 4. 扫描并向已有 .pptx 模板原位注入 300 DPI 代码卡片
codecard pptx scan deck.pptx --json
codecard pptx inject deck.pptx card.codecard.yaml -o deck-filled.pptx --scale 3.0

# 5. 渲染 1080p 透明通道代码动画（支持 webm-alpha | prores-alpha | mp4 | gif | png-seq）
codecard video render fixtures/video-auth-refactor.codecard.json --format webm-alpha -o code.webm --strict
codecard video render fixtures/video-auth-refactor.codecard.json --format prores-alpha -o code.mov --strict

# 6. 将透明代码动画无黑边叠合到底层口播/录屏视频（保留原音轨）
codecard video composite --base speaker.mp4 --overlay code.webm --position center -o final.mp4

# 7. 启动零依赖 stdio MCP Server（供 AI Agent 调用 7 项工具）
codecard mcp

# 8. Markdown / Slidev / Marp 围栏 codecard 增量渲染与 CI 新鲜度门禁
codecard md docs/ --write --strict
codecard md docs/ --check --strict

# 9. 启动可选原生桌面预览与精修工作台（Dioxus 0.7 + dioxus-shadcn，空闲 CPU 0.0%）
cargo run --release -p codecard-studio -- fixtures/ppt-tokio-mutex.codecard.yaml

# 10. 构建零 'unsafe-eval'、3.70 MiB 浏览器 WASM Playground
./examples/wasm-playground/build.sh
```

## 当前状态

- **Stage 0、Stage 1 (`v0.1.0`)、Stage 2 (`v0.2.0`) 与 Stage 3 (`v0.3.0`) 已全部交付并合入 `main`**（`25/28` 任务完成）：核心引擎、13 项红→绿门禁、SVG/PNG/PDF/PPTX 导出与原位注入、`sequence` 跨步对齐分镜、Token 级 Magic Move、矢量推镜头/聚光灯滑移/打字机动效、SRT/TTS 时间戳绑定、`rayon` 并行透明通道视频管道与叠底合成、单文件 CLI、7 工具 stdio MCP Server、开源 AI Agent Skill、Dioxus 0.7 原生桌面 `codecard-studio`（60fps 零逐帧 IPC、空闲 CPU `0.0%`、macOS 纯 PNG 剪贴板）、`codecard md --write/--check` 管线与 `3.70 MiB` 零 `'unsafe-eval'` WASM Playground 均已通过实机验收。
- **下一阶段（Stage 4 `v0.4+`）**：`codecard from-file` / `--git <range>` 真实代码库提取、已有 PDF 留白坐标纯 Rust 矢量叠图与多平台自动化 Release 分发。

## 文档与资源索引

- 工程规范与协作红线：[AGENTS.md](AGENTS.md)
- 统一声明式 IR v0.1 规格：[docs/ir-spec-v0.1.md](docs/ir-spec-v0.1.md)
- 目标、技术决策与演进路线：[docs/vision-and-roadmap.md](docs/vision-and-roadmap.md)
- 系统架构与阶段规划：[docs/architecture-and-phases.md](docs/architecture-and-phases.md)
- 开源 AI Agent Skill 与自动校验 Hook：[skills/codecard/SKILL.md](skills/codecard/SKILL.md)
- 黄金样例集：[fixtures/](fixtures/)
- `dioxus-ui` 上游反哺台账：[docs/DIOXUS_UI_FEEDBACK.md](docs/DIOXUS_UI_FEEDBACK.md)
- 任务进度看板：[TODOs.md](TODOs.md)

## License

MIT License — see [LICENSE](LICENSE). Bundled fonts are licensed under SIL OFL 1.1 (see [crates/codecard-core/THIRD_PARTY_NOTICES.md](crates/codecard-core/THIRD_PARTY_NOTICES.md)).
