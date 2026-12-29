# 系统架构、IR 概念分层与阶段规划 (`architecture-and-phases`)

> 本文档细化 `CodeCard` 的 Workspace 架构、核心模块职责、声明式 IR v0.1 概念模型、PPTX 占位注入与纯 Rust Token Magic Move 动画管线，以及 Stage 0–4 工作包与退出门禁。

---

## 1. Workspace 三 Crate 架构

沿真实变化边界切分，严格维持单向依赖：

```mermaid
flowchart TD
    AI["AI Agent (Skill + CLI / stdio MCP)"] -->|"YAML / JSON IR"| CLI["codecard-cli (CLI + MCP Server)"]
    HUMAN["Creator / Engineer"] -->|"Watch / Theme / Overrides"| STUDIO["codecard-studio (Dioxus 0.7 + dioxus-shadcn)"]
    CLI --> CORE["codecard-core (Pure Rust · Zero UI · WASM-ready)"]
    STUDIO --> CORE
    CORE -->|"Diagnostics JSON + Summary"| AI
    CORE -->|"Pure SVG (BrowserClean)"| STUDIO
    CORE -->|"SVG / 3x PNG / Vector PDF / PPTX Inject"| DOCS["PPT / PDF / Markdown Docs"]
    CORE -->|"Parallel RGBA Frames -> PNG Seq / FFmpeg Pipe"| VIDEO["Alpha Video (.mov / .webm / .mp4)"]
```

### 各 Crate 与目录职责边界

1. **`crates/codecard-core`**（纯 Rust、零 GUI/Dioxus 依赖、支持 `wasm32-unknown-unknown`）
   - `ir`：强类型声明式 IR 数据模型（`deny_unknown_fields`）、YAML/JSON 无损双编码、`schemars` JSON Schema 导出、精准行列与 `Did you mean` 错误恢复、`overrides` 合并与孤立项检测。
   - `anchor`：语义锚点解析器——将行号区间（`5..=8`）与内容模式（`match` / `start_match..end_match` + `occurrence`）确定性映射为真实行号与字符列区间，避免 AI 数错行。
   - `highlight`：基于 `syntect`（`regex-fancy` 纯 Rust）+ `two-face` 扩展语法集的词法高亮，将 TextMate Scope 映射为统一的 Design-System 语义 Token；内置轻量 ANSI SGR 解析器驱动终端输出区。
   - `text`：基于 `cosmic-text 0.19` + 内置 SIL OFL 1.1 字体（按 `bundled-fonts` feature 可选注入）实现零 `<foreignObject>` 精确字形测量、中英混排等宽对齐、缺字形扫描及 `BrowserClean` / `UsvgExact` 双模式 `<tspan>` 发射。
   - `layout`：按 4 类卡片形态解耦排版——自适应画布与可读字号缩放、长行折行与省略折叠（`fold`）、聚焦聚光灯（`focus`）、Diff 标记与行内词级 Diff、`split` 双栏对比、`terminal` 输出坞、无碰撞标注气泡（行下展开 / 右侧边栏正交引导线）。
   - `lint`：10 项确定性可读性与视觉门禁（每项必带红→绿反向验证测试）、紧凑 `summary` 摘要与无损安全 `--fix`。
   - `render`：Design-System 主题系统（暗色演讲 / 亮色印刷多套 WCAG-AA 预设）、纯标准 SVG 发射（区分 PNG 阴影模式与 PDF 纯矢量边框模式）。
   - `export`（feature-gated）：
     - `export-raster`：`resvg 0.45` 光栅化 2×/3×/4K 透明底 PNG 与内存 RGBA `Pixmap`。
     - `export-pdf`：`svg2pdf 0.13` 矢量 PDF 卡片导出（共享 `usvg 0.45.1`，字体子集自动嵌入）。
     - `export-pptx`：纯 Rust ECMA-376 OOXML（`crc32fast` + `flate2` + `roxmltree`）实现新建 16:9 幻灯片（`sequence` 自动每步一页）与**已有 `.pptx` 模板占位框原位注入**。
   - `animate`（Stage 2，`feature = "animate"`）：Token 级 Myers/LCS Diff、Magic Move 缓动轨迹插值、聚焦推镜头相机、打字机/终端滑入、SRT 时间戳绑定与 `rayon` 并行出帧引擎。
2. **`crates/codecard-cli`**（单文件零外部强依赖发布）
   - CLI 子命令：`init`、`from-file`、`validate`（含 `--strict`/`--fix`）、`render`、`pptx`（`export` / `inject` / `scan`）、`video`（`render` / `composite`）、`md`（`--write` / `--check`）、`fmt`、`watch`、`schema`、`completions`、`mcp`。
   - stdio MCP Server：暴露token 节约型工具（支持传本地 `path` 与 `include_png_preview: true` 供多模态 Agent 视觉自检）。
3. **`crates/codecard-studio`**（可选 Stage 3，Dioxus 0.7 + `dioxus-shadcn`）
   - 三栏轻编辑工作台：左侧语法高亮 YAML/JSON IR 编辑器 + 文件树；中间纯 SVG 实时预览 + 60fps JS 视口控制器 + `sequence` 步骤时间轴滑块；右侧主题/窗口/字号/标注/质检/导出面板。
4. **`skills/codecard/`**（开源 AI Agent Skill）
   - `SKILL.md`、精炼 IR 速查表、覆盖 PPT / PDF / 视频的零告警黄金样例、以及 `PostToolUse` 自动校验 Hook。

---

## 2. 统一声明式 IR v0.1 概念分层

### 2.1 单卡示例（PPT / PDF 场景：语义锚点 + 聚光灯 + 标注 + 终端输出）

```yaml
version: "0.1"
meta:
  slug: "tokio-mutex-guard"
  title: "Avoid Holding std::sync::Mutex Across .await"
  caption: "图：异步任务中跨 await 持有同步互斥锁的修正写法"
  alt: "Rust 代码卡片，展示局部作用域释放 MutexGuard 后再执行异步发送"

canvas:
  preset: "ppt-16x9"       # auto | ppt-16x9 | ppt-half | video-16x9 | video-9x16 | square
  transparent: true        # PPT 与视频叠加默认透明背景
  min_font_size: 16        # 可读性硬底线：低于该字号直接触发 lint 告警

theme:
  preset: "tokyo-night"    # tokyo-night | catppuccin-mocha | github-dark | github-light | academic-print
  chrome: "macos"          # macos | minimal | terminal | none
  line_numbers: true
  ligatures: true

card:
  kind: "single"
  filename: "src/worker.rs"
  language: "rust"
  line_start: 18
  code: |
    pub async fn send_metric(state: &AppState, value: u64) -> Result<()> {
      let payload = {
        let mut guard = state.counter.lock()?;
        *guard += value;
        guard.snapshot()
      }; // 锁在此处释放，不跨越 .await
      state.tx.send(payload).await?;
      Ok(())
    }
  focus:
    mode: "spotlight"      # spotlight(压暗其他行) | band(语义底色带) | box(聚焦线框) | popout(微放大浮出特写)
    dim_opacity: 0.35      # spotlight 模式下非重点行透明度（PDF 亮色模式自动保底可读）
    context_lines: null    # 可选：如设为 2，则仅保留重点行上下各 2 行，其余自动折叠省略
    items:
      - target: { range: { start_match: "let payload = {", end_match: "};" } }
        tone: "accent"     # accent | info | warning | danger | success
        badge: "1"         # 可选步骤编号徽标 ①
        label: "锁在局部作用域内释放，绝不跨越 .await"
      - target: { match: "state.tx.send(payload).await?" }
        tone: "info"
        badge: "2"
        label: "无锁状态下安全执行异步发送"
  annotations:             # 可选：行内更细粒度的 Token 级下划线/框选提示
    - id: "drop_guard"
      target: { match: "guard.snapshot()" }
      tone: "accent"
      label: "仅拷贝快照"
  terminal:
    command: "cargo clippy -- -D warnings"
    output: "    Finished `dev` profile in 0.42s (0 warnings)"

overrides: {}              # 可选：Desktop 微调偏移，AI 编辑 card 时保留有效项
```

### 2.2 多步分镜示例（一套 IR 同时生成逐页 PPT 与 AI 视频透明动画）

```yaml
version: "0.1"
meta:
  slug: "auth-refactor-video"
  title: "从明文校验重构为恒定时间签名验证"

canvas:
  preset: "video-16x9"     # 1920x1080；做短视频/Reels 时切为 video-9x16 (1080x1920)
  transparent: true
  min_font_size: 20

theme:
  preset: "catppuccin-mocha"
  chrome: "macos"

card:
  kind: "sequence"
  filename: "src/auth.rs"
  language: "rust"
  fps: 30
  steps:
    - id: "vulnerable"
      at: "00:00.000"      # 支持绝对时间戳或 duration_ms，也可外部 --srt 覆盖
      title: "存在时序侧信道风险"
      code: |
        pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
          sig == expected
        }
      focus:
        - match: "sig == expected"
      annotations:
        - id: "timing_warn"
          target: { match: "sig == expected" }
          tone: "danger"
          label: "首字节不等即提前返回"
    - id: "fixed"
      at: "00:03.500"
      transition: "magic-move"
      transition_ms: 650
      title: "改用恒定时间比较"
      code: |
        use subtle::ConstantTimeEq;

        pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
          bool::from(sig.ct_eq(expected))
        }
      focus:
        - match: "sig.ct_eq(expected)"
      diff:
        - { match: "use subtle::ConstantTimeEq;", kind: "added" }
        - { match: "sig.ct_eq(expected)", kind: "added" }
      annotations:
        - id: "ct_ok"
          target: { match: "ct_eq" }
          tone: "success"
          label: "固定耗时，免疫时序攻击"
```

---

## 3. 核心关键管线设计

### 3.1 零 `<foreignObject>` 双模式文本排版（继承 `SpecDraw` Spike 01）
- 使用 `cosmic-text 0.19` 完成全量中英文与等宽字符 shaping，按连续相同 `font_id` + `syntax_color` 切分为有序 `TextRun`。
- **`TextRenderMode::BrowserClean`**：输出标准 `<tspan font-family="..." fill="...">`，不锁死逐 span `x`，确保浏览器与 `WKWebView` 可自由选中复制且优雅回退。
- **`TextRenderMode::UsvgExact`**：供内部 `resvg` / `svg2pdf` 管线使用，写入 `cosmic-text` 计算的精确 `<tspan x>`，规避 `usvg 0.45.1` 整行回退覆盖字体与丢失粗体的底层缺陷，确保 `0.00 px` 精度。
- **PDF 洁净投影策略**：`RenderTarget::Raster` 发射平滑 `<feDropShadow>`；`RenderTarget::VectorPdf` 自动切换为纯矢量双层描边/柔边卡片底座，防止 `svg2pdf` 产生局部模糊栅格块。

### 3.2 重点单行 / 多行着重提示展示机制（Line Emphasis & Callout）
针对技术 PPT 演讲、技术文档与技术视频中最核心的“把观众视线锁在某 1 行或某几行代码上”的需求，引擎提供结构化、多层次的重点提示能力：

- **4 类选区定位（行号与语义锚点等价）**：
  1. **单行定位**：`line: 22` 或 `match: "guard.snapshot()"`；
  2. **连续多行区间**：`lines: "20..=24"` 或 `range: { start_match: "...", end_match: "..." }`；
  3. **非连续多组重点行**：通过 `focus.items[]` 在同一张卡中同时标出多处关联逻辑（如声明行 + 调用行），并支持附加顺序徽标（`badge: "1"` / `"2"` → `①` / `②`）与独立 `tone` 配色；
  4. **行内 Token 精准聚焦**：通过 `annotations` 对单行内的特定子串（如 `ct_eq(expected)`、`.await?`）画下划线、圆角框与引导提示。
- **4 种视觉强调形态（`focus.mode`）**：
  1. **`spotlight`（聚光灯压暗，默认）**：重点行保持 100% 锐利高亮 + 左侧彩色强调竖条（accent bar）+ 柔和底色带，其余非重点行按 `dim_opacity` 自动压暗（亮色/PDF 印刷模式自动限制最小透明度以保证打印上下文清晰）；
  2. **`band`（语义高亮带）**：不压暗其余代码，仅以 `accent` / `info` / `warning` / `danger` / `success` 语义色带 + 左竖条突出目标单行或多行；
  3. **`box`（聚焦线框）**：为连续多行绘制圆角高亮线框，适合在亮色 PDF / 学术材料中醒目圈出核心代码块；
  4. **`popout`（微放大浮出特写）**：将重点 1–N 行抽离微放大并配投影/引出说明，同时支持 `context_lines: N` 自动折叠上下文非关键代码（显示 `... N lines hidden`），专治高密 PPT 与 9:16 竖屏短视频看不清细节的问题。
- **静动态统一联动**：
  - 重点条目直接内联支持 `badge` + `label` 提示文字（自动放置于行侧边栏或行下展开区且零碰撞），AI 无需把“高亮行”和“文字提示”拆成容易写错位的两处配置；
  - 在 `sequence` 分镜模式下，步骤切换时支持聚光灯高亮带平滑垂直滑移、`dim_opacity` 渐变切换与可选局部推镜头（Camera Focus Zoom）特写目标几行。

### 3.3 已有 `.pptx` 模板占位框原位注入（`codecard pptx inject`）
解决“已有 AI PPT / 模板 PPT，只需把精准代码卡片贴入指定位置”的最高频诉求：
1. 纯 Rust 使用 `flate2` + `roxmltree` 解包 `.pptx` ZIP 归档并扫描 `ppt/slides/slide*.xml`。
2. 识别含约定占位符的形状 `<p:sp>`（正文文本或 `<p:cNvPr descr="...">` 匹配 `{{code:<slug>}}` 或 `codecard:<slug>`），读取其 `<a:xfrm>` 精确坐标与尺寸 `(off.x, off.y, ext.cx, ext.cy)`（单位：EMU，1 inch = 914400 EMU）。
3. 将目标槽位宽高比与 300 DPI 目标像素尺寸传入 `codecard-core` 布局器：
   - 保持卡片内容按目标槽位等比排版并跑完可读性门禁（字号不足或严重溢出时即时告警）；
   - 通过 `resvg` 生成高分透明底 PNG（无缺失字体风险，PowerPoint / Keynote / WPS 100% 一致）。
4. 将 PNG 写入 `ppt/media/codecard_<slug>.png`，幂等更新 `[Content_Types].xml` 与 `ppt/slides/_rels/slideN.xml.rels`，用 `<p:pic>` 原位替换原占位 `<p:sp>` 并保留其 `(x, y, cx, cy)` 居中/适应变换，重新打包输出完整 `.pptx`。

### 3.4 纯 Rust Token 级 Magic Move 与并行视频出帧（Stage 2）
无需 Chromium，全确定性逐帧生成：
1. **布局关键帧化**：对 `steps[0..M]` 各自执行一次静态 `highlight + text + layout`，得到每一步的 `StepLayout`（包含窗口框几何、行号、每个 Token 的 `(text, color, font_weight, x, y, width)`、聚焦行带、标注气泡框及可选终端区）。
2. **Token 级 Diff 匹配（Magic Move）**：
   - 将相邻两步 `StepLayout[i]` 与 `StepLayout[i+1]` 的 Token 序列按 `(text, scope_category)` 做 Myers/LCS 对齐（优先同行/邻近行匹配，减少无意义大跨度飞线）。
   - 生成 `TokenTrajectory`：
     - **Matched**：位置 `(x, y)` 按三次贝塞尔缓动 `cubic-bezier(0.22, 1.0, 0.36, 1.0)` 平滑移动，颜色在线性 sRGB/OKLab 空间平滑过渡；
     - **Removed**：前 40% 时长淡出 + 轻微下移/缩放；
     - **Inserted**：后 60% 时长淡入 + 轻微上移到位；
     - **Window & Camera**：窗口高度/宽度与聚焦推镜头矩形同步平滑插值。
3. **并行光栅化与零临时文件封装**：
   - 在时间轴 `t ∈ [0, total_ms]` 按 `fps` 离散化出帧索引 `0..total_frames`；
   - 使用 `rayon` 并行在内存生成每帧 `UsvgExact` SVG 并经 `resvg` 渲染为 RGBA `Pixmap`（单帧 ~5–15ms，8 核渲染 300 帧仅 ~1–2s）；
   - **零依赖出口**：直接输出 `frames/00001.png` 透明序列帧（任意剪辑软件即拖即用）；
   - **可选 `ffmpeg` 管道出口**：以子进程流式写入 `ffmpeg -f rawvideo -pix_fmt rgba -s WxH -r FPS -i pipe:0`，直接编码：
     - `prores-alpha`：`prores_ks -profile:v 4444 -pix_fmt yuva444p10le`（`.mov`，Premiere / DaVinci / FCPX / 剪映通用无损透明层）
     - `webm-alpha`：`libvpx-vp9 -pix_fmt yuva420p`（`.webm`，网页 / Remotion / FFmpeg 叠层通用）
     - `mp4`：`libx264 -pix_fmt yuv420p`（直接播放与分发）。

---

## 4. 确定性可读性与视觉门禁清单（10 项）

所有门禁通过 `codecard validate --strict` 输出结构化 JSON，并均须在单测中配备 **红→绿反向验证**：

| 诊断码 | 级别 | 检查内容 | 支持 `--fix` | 给 AI 的修复引导 |
| :--- | :---: | :--- | :---: | :--- |
| `IR_SCHEMA_ERROR` | Error | 未知字段、类型错误、缺失必填字段（精确 `line`/`column` + `Did you mean`） | 否 | 给出合法字段名与路径 |
| `UNSUPPORTED_LANGUAGE` | Error | `language` 未命中 `two-face` 语言表 | 否 | 给出模糊匹配 `Did you mean` 建议 |
| `ANCHOR_NOT_FOUND` | Error | `focus`/`diff`/`fold`/`annotation` 的行号越界或 `match` 未命中 | 否 | 返回实际行数范围与最接近片段 |
| `EMPTY_CODE` | Error | 代码内容为空或全空白 | 否 | 提示填充代码或检查 `source_file` |
| `LINE_OVERFLOW` | Error/Warn | 单行渲染宽度超出版心（未开启折行时触发截断风险） | 是（可自动开启安全软折行或适度调宽 `auto` 画布） | 返回超宽行号与溢出像素，建议折行/缩短/拆卡 |
| `FONT_BELOW_MIN` | Error | 自适应缩放后实际字号低于 `canvas.min_font_size` | 否 | 提示代码过长或过密，建议折叠次要行或改为 `sequence` 分步 |
| `EXCESSIVE_DENSITY` | Warn | 单卡可见行数超过当前预设推荐阈值（PPT > 22 行 / 9:16 视频 > 18 行） | 否 | 建议使用 `fold` 或拆分为 `sequence` 多步 |
| `MISSING_GLYPH` | Error | 内置字体集中存在无法渲染的字形（防止 `□` 豆腐块） | 否 | 返回具体字符、Unicode 码位与所在行，提示替换字符或提供 `--font-dir` |
| `ANNOTATION_COLLISION` | Error | 标注气泡相互重叠或遮挡代码 Token | 是（自动重排外边距槽位） | 缩短标注文字或切换为行下展开模式 |
| `CONTRAST_BELOW_AA` | Warn | 聚焦代码、高亮色带底文字、标注文字或 PDF 亮色模式下压暗上下文对比度低于可读阈值（核心文本 AA `4.5:1`） | 否 | 提示切换预设主题、调大 `dim_opacity` 或调整自定义 Token |
| `ORPHAN_OVERRIDE` / `FORBIDDEN_TERM` | Warn/Error | 存在已删实体的悬挂 `overrides` 或命中 `meta.forbidden` 禁用词 | 是（清理孤立 `overrides`） | 指向具体 key 或禁用词位置 |

---

## 5. 阶段工作包与退出门禁

### Stage 0：技术选型验证与规格锁定（低成本证伪）
- **目标**：先通过最小可复现实验验证语法高亮库、等宽+CJK 字体、PPTX 占位注入与并行帧渲染性能，再锁死依赖版本和 Workspace 脚手架。
- **工作包**：
  1. `S0.0`：初始化项目仓库、`AGENTS.md`、`docs/` 与 `TODOs.md`。
  2. `S0.1`（Spike A）：实测 `syntect (regex-fancy)` + `two-face` 在 8 门主流语言（Rust/TS/TSX/Python/Go/SQL/Bash/Diff）上的高亮准确度、二进制体积与 `wasm32-unknown-unknown` 编译通过性；实测 `Maple Mono CN` vs `JetBrains Mono + Noto Sans SC` 在 `cosmic-text 0.19` + `resvg 0.45` + `svg2pdf 0.13` 下的中英等宽对齐、连字与误差，产出 `docs/spikes/01-highlight-font-parity.md`。
  3. `S0.2`（Spike B）：实测纯 Rust OOXML 读写并向真实 `.pptx` 模板占位框原位注入透明 PNG；实测 `rayon` + `resvg` 渲染 1080p 代码卡片单帧与 300 帧（10s @ 30fps）吞吐耗时及 `ffmpeg` stdin Alpha 管道，产出 `docs/spikes/02-pptx-and-video-perf.md`。
  4. `S0.3`：定稿 IR v0.1 规格文档 `docs/ir-spec-v0.1.md` 与 4 类黄金样例（`single` / `split` / `diff` / `sequence`）。
  5. `S0.4`：搭建三 Crate Cargo Workspace 脚手架并全绿通过 `fmt`/`clippy`/`test` 与双 `wasm32` 检查。
- **退出门禁**：两份 Spike 报告量化达标；IR v0.1 文档与黄金样例定稿；Workspace 空骨架全门禁绿灯。

### Stage 1：Pure-Rust 核心引擎 + PPT/PDF + CLI/MCP + AI Skill（`v0.1`）
- **目标**：交付生产可用的静态代码卡片引擎、已有 `.pptx` 模板回填能力与 AI Agent 1–2 轮自愈闭环。
- **工作包**：IR 与 Schema（`S1.1`）→ 语法高亮/ANSI 与字体主题引擎（`S1.2`）→ 语义锚点、自适应可读性布局与标注气泡（`S1.3`）→ 10 项质检门禁含反向验证与 `--fix`（`S1.4`）→ 纯 SVG / PNG / PDF 渲染与 `single`/`split`/`diff` 黄金样例视觉目检（`S1.5`）→ 纯 Rust PPTX 导出与已有 `.pptx` 占位框注入（`S1.6`）→ 单文件 `codecard` CLI 与 stdio MCP Server（`S1.7`）→ 开源 AI Agent Skill 与端到端 AI 自愈实测（`S1.8`）→ Stage 1 性能与全量门禁锁死（`S1.9`）。
- **退出门禁**：4 类静态样例全过 `validate --strict`（0 err / 0 warn）；单卡 SVG+PNG `< 50ms`；`.pptx` 占位注入在 macOS Keynote / PowerPoint 校验无破损；AI Agent 通过 Skill + MCP 实测 1–2 轮零告警出图。

### Stage 2：AI 视频辅助代码动画引擎（`v0.2`）
- **目标**：让 `sequence` IR 成为技术视频与逐页 PPT 的统一源码。
- **工作包**：`sequence` 分镜布局与逐页 PPTX 导出（`S2.1`）→ Token 级 Myers/LCS Diff 与 Magic Move 缓动轨迹（`S2.2`）→ 聚光灯推镜头、打字机、终端输出滑入与标注动效（`S2.3`）→ SRT / TTS 时间戳绑定器（`S2.4`）→ `rayon` 并行 RGBA 出帧 + 零依赖 PNG 序列 + 可选 `ffmpeg` Alpha 管道（ProRes 4444 / WebM VP9 / MP4）与视频叠层辅助 `codecard video composite`（`S2.5`）→ 视频 MCP 工具、Skill 工作流与性能/画质验收（`S2.6`）。
- **退出门禁**：10s 30fps 1080p 透明 Magic Move 视频渲染 `< 5s`；`ffprobe` 验证 Alpha 通道完整，实机合成到背景视频无黑边、无抖动。

### Stage 3：可选 Dioxus 0.7 桌面 Studio、Markdown 管线与 WASM（`v0.3`）
- **目标**：补齐人工可视化微调工作台、文档生态集成与浏览器零后端体验。
- **工作包**：`codecard-studio` 三栏框架 + 热重载 + `overrides` 保护（`S3.1`）→ 薄 JS 60fps 视口控制器 + `sequence` 时间轴预览条 + 标注微调与 Undo/Redo（`S3.2`）→ 主题/画布/质检定位检查器 + macOS 纯 PNG 剪贴板与一键导出（`S3.3`）→ `codecard md --write/--check`（适配 Markdown / Slidev / Marp / DioxusPress）与 `codecard_core.wasm` 最小 Playground（`S3.4`）→ `dioxus-ui` 上游反馈复核与 Stage 3 实机功耗验收（`S3.5`）。
- **退出门禁**：Studio 空闲 CPU `0.0%`；零高频帧 IPC；WASM 体积 `< 4 MiB`；全仓门禁全绿。

### Stage 4：真实代码库提取、PDF 原位叠图与开源分发（`v0.4+`）
- **目标**：消除手工粘贴代码，打通 Git 真实变更转卡片与跨平台零摩擦安装。
- **工作包**：`codecard from-file` 与 `--git <range>` 真实代码/Commit 自动生成 `single`/`diff` 卡片（`S4.1`）→ 已有 PDF 页面留白坐标矢量叠加（`S4.2`）→ GitHub Actions CI + 多平台 Release（Homebrew / `cargo-binstall` / `install.sh` / `.dmg` / `.zip` + `SHA256SUMS`）与开源首发材料（`S4.3`）。
