# CodeCard

**AI-Native Declarative Code Card & Code Animation Engine (Pure Rust)**

> 解决 AI 生成技术 PPT、技术 PDF 与技术视频时，代码卡片“不生成、画错字、乱换行、缺字体、静动态割裂”的工程痛点。

## 核心理念

不要让概率型图像/视频大模型去“画”代码像素。**CodeCard** 采用“**AI 产出声明式语义 IR，纯 Rust 引擎做 100% 确定性渲染与注入**”的架构：

- **统一声明式 IR（`.codecard.yaml` / `.codecard.json` / `.codecard`）**：支持单卡（`single`）、对比卡（`split`）、差异卡（`diff`）与多步分镜演进（`sequence`），内置代码子串**语义锚点（Semantic Anchor）**避免 AI 数错行号。
- **零 `<foreignObject>` 纯 Rust 像素级渲染**：`syntect (regex-fancy)` + `two-face`（150+ 语言）+ `cosmic-text` 精确中英混排测量 + 零外部浏览器依赖的纯 SVG 引擎，稳定输出：
  - **SVG / 2×–4K 透明底 PNG**（`resvg`）
  - **可复制文字的矢量 PDF**（`svg2pdf`）
  - **PPTX 幻灯片导出 & 已有 `.pptx` 占位框原位注入**（`codecard pptx inject`）
  - **AI 视频辅助透明通道代码动画**（纯 Rust Token 级 Magic Move / 聚光灯推镜头 / 打字机 / 终端输出 + SRT 时间戳同步，支持零依赖 PNG 序列帧或管道直出 ProRes 4444 `.mov` / WebM VP9 Alpha / `.mp4`）
- **AI 自愈闭环**：单文件 CLI + stdio MCP Server + 开源 AI Agent Skill，内置可读性字号下限、溢出、锚点、缺字形与对比度等确定性门禁。
- **可选桌面工作台**：基于 Dioxus 0.7 + `dioxus-shadcn` 的轻量实时预览与局部微调（微调仅写 `overrides`，不污染语义层）。

## 当前状态

项目处于 **Stage 0（规划与技术选型验证）**，遵循 Document-First 与 TODO 驱动开发模式。

## 文档索引

- 工程规范与协作红线：[AGENTS.md](AGENTS.md)
- 目标、技术决策与演进路线：[docs/vision-and-roadmap.md](docs/vision-and-roadmap.md)
- 系统架构、IR 概念分层与阶段规划：[docs/architecture-and-phases.md](docs/architecture-and-phases.md)
- `dioxus-ui` 上游反哺台账：[docs/DIOXUS_UI_FEEDBACK.md](docs/DIOXUS_UI_FEEDBACK.md)
- 任务进度看板：[TODOs.md](TODOs.md)

## License

MIT License — see [LICENSE](LICENSE).
