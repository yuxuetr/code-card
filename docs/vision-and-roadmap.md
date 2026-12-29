# 目标、技术决策与演进路线 (`vision-and-roadmap`)

> 本文档定义 `CodeCard` 的问题边界、架构选型决策、全仓 MIT 开源策略、当前版本克制清单与分阶段演进路线，是 [architecture-and-phases.md](architecture-and-phases.md) 与 [../TODOs.md](../TODOs.md) 的上游依据。

---

## 1. 问题本质与产品定位

### 痛点根因
当前 AI 辅助生成技术 PPT、技术 PDF 与技术视频时，代码卡片普遍出现两类致命故障：
1. **压根不生成或降级为丑陋纯文本**：AI PPT / 文档工具跳过代码块，或塞入无高亮、无等宽对齐、溢出版心的普通文本框，换台电脑还会缺字体换行崩坏。
2. **生成错误且不可控**：图像/视频大模型按像素概率生成代码，极易出现字符幻觉（`=` vs `==`、漏分号、错括号）、缩进错乱、中文注释乱码、主题跨页不一致；而技术视频里最出彩的“行聚光灯 + 代码演进 Magic Move + 旁白卡点标注”更无法靠视频大模型稳定生成。

### 一句话定位
面向 AI Agent 与技术创作者的 **纯 Rust 声明式代码卡片与代码动画引擎（Single-Binary CLI + stdio MCP + Agent Skill + 可选 Dioxus 0.7 Desktop Studio）**。

### 四大核心支柱
1. **一份声明式 IR 打通静动态全场景（Single Source of Truth）**
   - 统一 `.codecard.yaml` / `.codecard.json`（可选 `.codecard` 别名）描述 4 种核心形态：单代码卡（`single`）、对比卡（`split`）、差异卡（`diff`）、多步分镜演进（`sequence`）。
   - **同一份 `sequence` 源码**：导出 PPTX 自动拆成逐页递进幻灯片；导出视频自动插值为 30/60fps Token 级 Magic Move 透明通道动画；导出 PDF/SVG 自动产出高清分步插图。
   - **语义层与微调层物理分离**：`card`（语义内容，AI 或人写）与 `overrides`（可选桌面精修偏移，不污染语义结构）严格解耦。
2. **AI-Native 防错与自愈闭环**
   - **语义锚点（Semantic Anchor）**：高亮、Diff、折叠与标注气泡均支持按代码子串（`match: "mutex.lock()"`）或起止模式锚定，彻底治好 AI 数错行号的顽疾。
   - **重点单行 / 多行分级强调展示**：支持对单行、连续多行区间、非连续多组重点行及行内关键 Token 进行着重提示（聚光灯压暗其余行、语义色高亮带、聚焦线框、轻微放大浮出特写、编号徽标 `①`/`②` 与就近提示标签，以及仅保留上下文的自动折叠），并在视频模式下支持聚光灯平滑滑移与局部推镜头特写。
   - **确定性可读性门禁（`codecard validate --strict`）**：自动校验溢出、字号可读下限（PPT / 竖屏短视频不同阈值）、代码密度、缺字形、锚点失效、对比度与标注碰撞，输出结构化 JSON + 修复建议与安全 `--fix`，让 AI 1–2 轮自愈到 0 瑕疵。
3. **100% 确定性纯 Rust 多出口渲染（PPT / PDF / AI 视频）**
   - **静态高保真**：零 `<foreignObject>` 纯标准 SVG、`resvg` 2×/3×/4K 透明底 PNG、`svg2pdf` 可复制文字的矢量 PDF。
   - **PPT 深度集成**：既可直接导出 16:9 幻灯片 `.pptx`，更支持 **`codecard pptx inject <deck.pptx>`**——自动扫描已有 PPT 中的 `{{code:<slug>}}` 占位框，按其精确 EMU 宽高比渲染 300 DPI 透明卡片并原位嵌入。
   - **AI 视频辅助引擎**：纯 Rust Myers/LCS Token Diff 实现 **Magic Move 平滑重构动画**、聚焦推镜头、打字机与终端输出滑出，支持绑定 SRT / TTS 时间戳，并行光栅化输出透明 PNG 序列帧，或通过零临时文件 stdin 管道直出 **ProRes 4444 `.mov` (Alpha) / WebM VP9 (Alpha) / `.mp4`**。
4. **轻量零重型依赖 + 全栈 MIT 开源**
   - 单二进制纯 Rust，**零 Node.js、零 Chromium、零 Python 运行时依赖**，核心 crate 原生可编 `wasm32-unknown-unknown`。
   - 借鉴并同构于 `SpecDraw` 的成熟工程实践，全仓采用 MIT License，内置字体遵循上游 SIL OFL 1.1。

---

## 2. 技术选型决策

### 为什么选“纯 Rust + `cosmic-text` + 纯 SVG (`resvg`/`svg2pdf`)”而非 Headless Chromium 或手拼 SVG？

| 方案 | 优点 | 缺陷与取舍结论 |
| :--- | :--- | :--- |
| **朴素手拼 SVG**（按 `col × charWidth` 算坐标） | 代码极短 | 遇中文注释、全角标点、Emoji、连字必然错位；跨设备缺字体崩坏。**否决** |
| **Node + Shiki + Headless Chromium (Playwright/Remotion)** | CSS 表达力强、Shiki 生态成熟 | 强绑定 300MB+ Chromium 运行时与 Node 生态；冷启动慢、逐帧截图开销大；与轻量 Rust CLI / MCP / Dioxus Desktop 路线冲突。**不作为本项目主栈** |
| **纯 Rust + `syntect/two-face` + `cosmic-text` + 纯 SVG + `resvg`/`svg2pdf` + `rayon` 出帧（选定方案）** | 单二进制零浏览器依赖；`SpecDraw` 已实测 `cosmic-text` + `UsvgExact` 在 `usvg` 下 **0.00 px** 偏差、单帧 **~10–25ms**；`rayon` 多核并行为 30fps 视频出帧速度反超无头浏览器一个量级；核心可编译 WASM | 需要 Stage 0 实测锁定 `two-face` 语法覆盖、`Maple Mono CN` vs `JetBrains Mono + Noto Sans SC` 字体效果与 `svg2pdf` 阴影降级策略。**选定** |

### 复用 vs 自研边界

| 类别 | 组件 / 能力 | 策略 | 理由 |
| :--- | :--- | :--- | :--- |
| **直接复用** | SVG 光栅化 & 矢量 PDF | `resvg 0.45` + `svg2pdf 0.13`（共享 `usvg 0.45.1`） | 纯 Rust 事实标准，已在 `SpecDraw` 验证 0.00 px 精度 |
| **直接复用** | 中英文排版整形与字形测量 | `cosmic-text 0.19` | 纯 Rust `harfrust` 引擎，解决 CJK 混排与 WASM 兼容 |
| **直接复用** | 语法高亮与扩展语言包 | `syntect`（`regex-fancy` 纯 Rust）+ `two-face`（`bat` 150+ 语言） | 避免 C `oniguruma` 依赖；Stage 0 Spike A 实测覆盖度与体积 |
| **直接复用** | IR 编解码 / Schema / 压缩 / XML / 并行 | `serde`、`serde-saphyr`、`serde_json`、`schemars`、`flate2`、`crc32fast`、`roxmltree`、`rayon` | 零冗余胶水，纯 Rust 轻量闭环 |
| **直接复用** | 桌面端 UI 底座（Stage 3） | Dioxus 0.7 + `dioxus-shadcn` | 复用成熟组件并按台账反哺上游 |
| **核心自研** | 声明式代码卡片 IR + 语义锚点解析器 | 自研（`codecard-core::{ir, anchor}`） | 解决 AI 行号偏移的核心差异化壁垒 |
| **核心自研** | 自适应可读性布局 + 标注气泡放置 + 10 项质检门禁 | 自研（`codecard-core::{layout, lint}`） | 专治 PPT / 竖屏视频代码溢出与过小不可读 |
| **核心自研** | 纯 Rust OOXML `.pptx` 导出与占位框原位注入 | 自研（`codecard-core::export::pptx`） | 直接打通已有 AI PPT 模板回填工作流 |
| **核心自研** | Token 级 Myers/LCS Magic Move 插值 + SRT 对齐 + 并行出帧 | 自研（`codecard-core::animate`） | 轻量纯 Rust 视频代码动画的核心竞争力 |

---

## 3. 当前版本（v0.1–v0.2）明确不做与可执行重估条件

> 遵循“评估先于动手”原则：所有“不做”均绑定客观可验证的重估条件。

| 当前版本不做 | 为什么现在不做 | 可执行重估条件 |
| :--- | :--- | :--- |
| 默认在 `.pptx` 中输出原生可编辑代码文本框（DrawingML `<a:t>`） | 观众电脑缺少等宽/中文字体时必然错位折行，PowerPoint / Keynote / WPS 对等宽字符间距与行高亮渲染不一致，违背“100% 视觉准确”首要目标 | 收集到 ≥10 条真实用户需求明确要求“在 PowerPoint 中直接手动改代码文字”且愿意接受字体回退差异时，再增加 `--pptx-mode editable` 可选模式 |
| 对“AI 已经画烂的成品 PPT 截图 / 栅格 PDF”做 OCR 擦除重绘 | 涉及版面检测、背景修补（inpainting）与字体匹配，属于高不确定性 CV 问题；正确工程解是在上游用 IR 与占位符拦截 | 仅当出现高频刚需（≥20 个真实损坏样本）且上游生成链路完全不可控时，作为独立外围预处理脚本评估，绝不塞进 `codecard-core` |
| 在 `codecard-core` 默认依赖中捆绑 C/C++ `tree-sitter` 语法解析器 | 多语言 C grammar 会破坏零 C 工具链交叉编译与 `wasm32` 体积红线；`syntect + two-face` 已覆盖 150+ 主流语言 | 若黄金语料集实测 `syntect` 高亮错误率 `> 5%`，或“按 AST 符号名抽取函数体”成为高频 Top 3 需求时，以独立 optional feature（非默认、非 WASM）评估引入 |
| 静态链接 `libavcodec` / FFmpeg C 绑定进二进制 | 会引入 GPL/LGPL 合规风险、暴涨二进制体积并破坏跨平台单文件分发；纯 Rust PNG 序列帧 + 可选 `ffmpeg` stdin 管道已零临时文件解决 | 若实测超过 30% 目标视频用户在无 `ffmpeg` 环境下拒绝 PNG 序列帧导入，再评估纯 Rust 轻量编码器（如纯 Rust APNG / WebP / GIF 或独立封装插件） |
| 在 `codecard-studio` 里做全功能非线性视频剪辑器（多轨音频/转场/抠像） | 偏离轻量代码卡片工具定位，剪辑应交给剪映 / Premiere / DaVinci / Remotion | 桌面端仅保留 `sequence` 分镜步骤预览、时间轴拖动检查与一键导出透明视频层 |
| 引入自定义模板语言或 CSS 全集引擎 | 已有 YAML/JSON IR + Design-System 主题 Token 足以覆盖 95% 技术卡片视觉需求，无需背负浏览器级布局复杂度 | 仅在主题 Token 覆盖不足以表达高频卡片布局且有 ≥3 类真实独立变体时扩展 IR 字段 |

---

## 4. 分阶段演进路线

| 阶段 | 里程碑 | 核心目标 | 关键交付物 | 退出门禁 |
| :--- | :--- | :--- | :--- | :--- |
| **Stage 0** | 选型验证与蓝图 | 低成本实验证伪高风险假设，锁定 IR v0.1 与 Workspace | 规划文档、`AGENTS.md`、`TODOs.md`；Spike A（高亮/字体/体积/WASM）；Spike B（PPTX 占位注入 + 并行出帧测速）；IR v0.1 规格；三 Crate 脚手架 | 两份 Spike 实测达标；`cargo test` 与双 `wasm32` 检查全绿 |
| **Stage 1** | `v0.1` 静态卡片 + PPT/PDF + AI Skill | 打通纯 Rust 核心渲染、PPT 占位注入、矢量 PDF 与 AI 自愈闭环 | `codecard-core`（`single`/`split`/`diff` + 语义锚点 + 终端输出 + 10 项质检 + SVG/PNG/PDF/PPTX）；`codecard-cli`（CLI + stdio MCP）；`skills/codecard/` | 全部黄金样例 0 质检告警；单卡 SVG+PNG `< 50ms`；PPTX 注入在真实 PPT 模板验证通过；AI 1–2 轮自愈实测通过 |
| **Stage 2** | `v0.2` AI 视频辅助代码动画引擎 | 让同一份 `sequence` IR 直出逐页 PPTX 与 30/60fps 透明通道视频 | Token 级 Myers/LCS Magic Move、聚光灯推镜头、打字机、终端滑出、SRT 时间戳绑定、`rayon`+`resvg` 并行出帧、`ffmpeg` 管道（ProRes 4444 / WebM Alpha / MP4）与视频叠层辅助 | 10 秒 30fps 1080p Magic Move 渲染 `< 5s`；Alpha 透明通道在 `ffprobe` 与实机合成验证无黑边、无抖动 |
| **Stage 3** | `v0.3` 桌面预览 Studio 与文档/WASM 生态 | 提供轻量 Dioxus 0.7 实时预览微调台，接入 Markdown 与零后端 WASM | `codecard-studio`（热重载、60fps JS 视口、分镜预览、主题/标注/导出检查器、macOS 纯 PNG 剪贴板）；`codecard md --write/--check`；`codecard_core.wasm` Demo；`dioxus-ui` 反哺 | 空闲 CPU `0.0%`；零高频帧 IPC；WASM `< 4 MiB`（不带全量字体）；人工微调仅写 `overrides` |
| **Stage 4** | `v0.4+` 真实源码提取、PDF 叠图与分发 | 零手抄直取真实代码/Git Diff 生成卡片，完善多平台自动化发布 | `codecard from-file` / `--git main...HEAD` 差异卡；已有 PDF 指定坐标/留白矢量叠图；多平台 Release CI（Homebrew / `cargo-binstall` / `.dmg` / `.zip` + `SHA256SUMS`） | 真实 Git Commit 一键产出 `diff` 卡与视频；Release 流水线多端产物与校验和全绿 |
