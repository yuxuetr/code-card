# 统一声明式代码卡片 IR 规格说明书 (`ir-spec-v0.1`)

> 对应任务：`TODOs.md` -> `S0.3`
> 实测依据：[01-highlight-font-parity.md](spikes/01-highlight-font-parity.md)、[02-pptx-and-video-perf.md](spikes/02-pptx-and-video-perf.md)
> 黄金样例：[ppt-tokio-mutex.codecard.yaml](../fixtures/ppt-tokio-mutex.codecard.yaml)、[pdf-lock-comparison.codecard.yaml](../fixtures/pdf-lock-comparison.codecard.yaml)、[diff-auth-constant-time.codecard.yaml](../fixtures/diff-auth-constant-time.codecard.yaml)、[video-auth-refactor.codecard.json](../fixtures/video-auth-refactor.codecard.json)

---

## 1. 设计原则与双编码契约

1. **AI 只写代码语义，绝不算像素坐标**：`card` 段仅声明源码、语言、语义锚点、重点行强调、Diff、标注与分镜节奏；语法高亮、中英排版测量、折行、可读字号缩放、标注避碰与画布几何全由 `codecard-core` 确定性计算。
2. **语义锚点优先，消除数行号幻觉**：`focus`、`diff`、`fold`、`annotations` 均同时支持显式行号与代码子串/起止片段锚定（`match` / `range`），AI 可直接引用代码文本而非手数行号。
3. **静动态同源**：同一份 `Document` IR 通过 `card.kind` 覆盖 `single`、`split`、`diff`、`sequence` 四种形态；`sequence` 一份源码同时驱动逐页递进 `.pptx` 幻灯片与透明通道 Magic Move 视频。
4. **语义层与人工精修层解耦**：`overrides` 独立存放可选的标注偏移或桌面视口状态；AI 修订 `card` 时，有效 `overrides` 自动保留，失效条目仅报 `ORPHAN_OVERRIDE` 警告并可由 `--fix` 安全清理。
5. **YAML / JSON 无损双编码与严格校验**：
   - 支持 `.codecard.yaml`（推荐 AI Skill 与人类维护）、`.codecard.json`（推荐 MCP 工具与 Schema 校验）与 `.codecard`（按首非空字符自动嗅探 YAML/JSON）。
   - 任意合法 YAML 转 JSON 再转回 YAML 后反序列化得到的 Rust `Document` 必须 `PartialEq` 严格相等。
   - 所有核心结构体默认启用 `#[serde(deny_unknown_fields)]`，配合精准 `line`/`column` 与 `Did you mean` 纠错提示，防止 AI 幻觉字段静默丢失。

---

## 2. 顶层信封契约 (`Document`)

```yaml
version: "0.1"                 # 必填，当前规格固定 "0.1"
meta:                          # 必填，文档元数据、交付文件名与无障碍信息
  slug: "tokio-mutex-guard"    # 可选，默认 "code-card"，用于导出文件名与 PPTX 占位槽 {{code:<slug>}}
  title: "Avoid Holding Mutex Across .await" # 必填，卡片语义标题
  subtitle: null               # 可选，副标题/场景说明
  badges: []                   # 可选，标题区复杂度/算法标签徽章 [{ text: "Time O(n)", tone?: "success" }]
  caption: null                # 可选，图注（文档/PDF 场景）
  watermark: null              # 可选，右下角创作者署名/项目角标（自动与 caption 避碰并适配渐变背景高对比墨色）
  alt: null                    # 可选，无障碍描述与 SVG <desc>（省略时自动合成）
  forbidden: []                # 可选，禁用词列表（命中即触发 FORBIDDEN_TERM 错误）

canvas:                        # 可选，省略时按 auto 紧凑布局
  preset: "auto"               # auto | ppt-16x9 | ppt-half | video-16x9 | video-9x16 | social-3x4 | square | a4-print
  width: null                  # 可选 u32（320..=7680），显式覆盖 preset 逻辑宽
  height: null                 # 可选 u32（180..=7680），显式覆盖 preset 逻辑高
  padding: 32                  # 可选 u32（0..=256），画布外留白（默认 32px）
  transparent: true            # 可选 bool，默认 true（PPT/视频叠加透明底；false 时填充主题画布底色）
  backdrop: null               # 可选外围纯矢量渐变壁纸：内置名("sunset"|"ocean"|"aurora"|"midnight"|"peach"|"slate"|"mint"|"lavender"|"hyper"|"ember") 或 { angle, stops[], radius? }；设置后优先于 transparent 并强制内嵌标题保证对比度
  font_size: null              # 可选 f32（10.0..=72.0），省略时由布局器按 preset 自适应计算
  min_font_size: 16.0          # 可选 f32（10.0..=48.0），可读性硬底线；低于此值触发 FONT_BELOW_MIN
  wrap: "auto"                 # none | auto | hard，长行处理策略（默认 auto）
  tab_size: 2                  # 可选 u8（1..=8），Tab 展开宽度（默认 2）

theme:                         # 可选，缺省为 tokyo-night
  preset: "tokyo-night"        # 20 套 WCAG-AA 内置主题（13 暗色 + 7 浅色，见第 2.2 节）
  chrome: "macos"              # macos | minimal | terminal | tabs | none
  shadow: "layered"            # layered(默认纯矢量软影，PDF 0 光栅且 10x 提速) | blur(仅 SVG/PNG) | none
  line_numbers: true           # 可选 bool，默认 true
  ligatures: true              # 可选 bool，默认 true（false 时浏览器用 CSS、usvg 按操作符拆 tspan 禁连字）
  font_family: null            # 可选 String，外挂等宽字族名（如 "Maple Mono CN"，需配合 --font-dir）
  tokens: {}                   # 可选 Map<String, "#RRGGBB">，白名单主题色覆写

card:                          # 必填，按 kind 判别（#[serde(tag = "kind", rename_all = "snake_case")]）
  kind: "single"               # single | split | diff | sequence
  # ... 见第 5 节 ...

overrides: {}                  # 可选，人工/Studio 微调层（见第 6 节）
```

### 2.1 画布预设表 (`CanvasPreset`)

| `preset` | 默认逻辑尺寸 (px) | 推荐默认 `min_font_size` | 典型交付场景 |
| :--- | :---: | :---: | :--- |
| `auto` | 自适应 (`[480, 1280] × auto`) | `14.0` | 技术博客、README、Markdown 文档 |
| `ppt-16x9` | `1280 × 720` | `16.0` | 16:9 宽屏 PPT 整页代码展示（2×/300 DPI） |
| `ppt-half` | `640 × 720` | `15.0` | 左文右码 16:9 PPT 半栏槽位注入 |
| `video-16x9` | `1920 × 1080` | `20.0` | 横屏 1080p 技术视频透明叠层 |
| `video-9x16` | `1080 × 1920` | `22.0` | 竖屏短视频 / Reels 代码动画 |
| `social-3x4` | `1080 × 1440` | `20.0` | 小红书 / 社媒 3:4 连载组图套件（配合 `cover` 与 `progress_badge`） |
| `square` | `1080 × 1080` | `18.0` | 社交媒体技术卡片 |
| `a4-print` | `794 × auto` | `11.5` | A4 矢量 PDF 论文与白皮书印刷 |

### 2.2 内置主题预设表 (`ThemePreset`, 20 套 WCAG-AA)

| `preset` | 极性 | 典型场景 | 默认压暗保底 (`dim_opacity`) |
| :--- | :---: | :--- | :---: |
| `tokyo-night` | Dark | 演讲 PPT、深色视频主推默认主题 | `0.38` |
| `catppuccin-mocha` | Dark | 柔和对比度代码动画与教程视频 | `0.40` |
| `github-dark` | Dark | Git Diff / PR 评审对比卡片 | `0.40` |
| `dracula` | Dark | 经典高活力紫/粉/青深色主题 | `0.40` |
| `nord` | Dark | 极光冷灰蓝护眼演示卡片 | `0.45` |
| `one-dark-pro` | Dark | 经典 Atom / VS Code 平衡深灰主题 | `0.42` |
| `monokai-pro` | Dark | 暖炭黑配高对比洋红/金黄/翠绿 | `0.42` |
| `gruvbox-dark` | Dark | 复古暖色大地调与奶油高对比代码 | `0.42` |
| `solarized-dark` | Dark | 精密深青绿背景配均衡暖色高亮 | `0.42` |
| `rose-pine` | Dark | 低饱和暮色玫瑰、松青与暗金 | `0.38` |
| `kanagawa` | Dark | 浮世绘水墨靛蓝与和纸柔白 | `0.40` |
| `night-owl` | Dark | 深海海军蓝，暗室高清晰度演示 | `0.38` |
| `vitesse-dark` | Dark | 极简近黑配克制植物青绿/橄榄 | `0.38` |
| `github-light` | Light | 浅色商务 PPT、技术博客文档 | `0.58`（亮色防发虚保底） |
| `academic-print` | Light | 矢量 PDF 学术论文、黑白打印高对比度 | `0.60`（印刷清晰保底） |
| `catppuccin-latte` | Light | 清爽柔和浅色马卡龙教程卡片 | `0.62` |
| `rose-pine-dawn` | Light | 暖色羊皮纸质感浅色卡片 | `0.62` |
| `solarized-light` | Light | 经典暖米白画布配精密配色 | `0.62` |
| `gruvbox-light` | Light | 复古象牙黄配浓郁大地对比色 | `0.60` |
| `vitesse-light` | Light | 极简白纸配克制青绿与橄榄色 | `0.58` |

> **PDF 阴影与渐变洁净铁律**（见 Spike 01）：当 `theme.shadow == "blur"` 时，仅在 SVG/PNG 目标输出 `<feDropShadow>`；矢量 PDF 导出目标**强制自动降级**为 `layered` 纯矢量多层软影，`canvas.backdrop` 严格使用标准纯矢量 `<linearGradient>`（映射为 PDF Type 2 Axial Shading），确保 `svg2pdf` 产出 **0 个光栅 `/Subtype /Image` XObject**。
>
> **`transparent` 与 `backdrop` 协同语义**：未设置 `canvas.backdrop` 时按 `transparent` 决定透明底（`true`）或主题实色底（`false`）；设置 `canvas.backdrop` 后即使用纯矢量渐变壁纸填充外围画布，卡片标题自动内嵌于卡片表面且底部 `caption` 自动计算高对比度墨色，确保社交卡片、封面图、PPT 与 PDF 均保持 WCAG-AA 可读性。清空 `backdrop` 即可恢复透明叠层。

### 2.3 语义色板 (`Tone`)

所有重点行、Diff 标记与标注气泡共享 5 种语义色调：`accent`（主题强调色，默认）、`info`（提示蓝）、`warning`（警告琥珀）、`danger`（错误/漏洞红）、`success`（修复/通过绿）。

---

## 3. 语义锚点契约 (`Anchor`)

为避免 AI 手数行号错位，`Anchor` 支持 4 种互等定位形式（Rust 强类型无歧义反序列化，拒绝空匹配或非法区间）：

| 形式 | YAML 示例 | JSON 示例 | 解析语义 |
| :--- | :--- | :--- | :--- |
| **单行号** | `{ line: 22 }` | `{"line": 22}` | 1-based 显示行号（受 `line_start` 偏移影响） |
| **闭区间行号** | `{ lines: [20, 24] }` | `{"lines": [20, 24]}` | 含首尾的 1-based 连续多行（要求 `start <= end`） |
| **内容子串匹配** | `{ match: "guard.snapshot()", occurrence: 1 }` | `{"match": "guard.snapshot()"}` | `occurrence` 默认 `1`（1-based）；在 `focus`/`diff`/`fold` 中锚定命中所在整行，在 `annotations` 中锚定精确行内 Token 字符区间 |
| **内容起止区间** | `{ range: { start_match: "let payload = {", end_match: "};" } }` | `{"range": {"start_match": "let payload = {", "end_match": "};"}}` | 从首次匹配 `start_match` 的行起，向下寻址至匹配 `end_match` 的行（支持可选 `start_occurrence` / `end_occurrence`） |

- **确定性失败语义**：行号越界（不在 `[line_start, line_start + line_count - 1]`）、`lines[0] > lines[1]`、`match` 未命中或 `occurrence` 超出命中次数，以及 `end_match` 未在 `start_match` 之后出现时，均确定性报 `ANCHOR_NOT_FOUND` 并附带真实行号范围或最相似行提示。

---

## 4. 重点单行 / 多行着重提示契约 (`FocusSpec` & `Annotation`)

### 4.1 `FocusSpec`（行级着重提示）

```yaml
focus:
  mode: "spotlight"            # spotlight(默认) | band | box | popout
  dim_opacity: null            # 可选 f32（0.15..=1.0）；null 时按主题极性自动取值（Dark 0.38 / Light 0.58+）
  context_lines: null          # 可选 u16（0..=20）；非空时仅保留重点行上下各 N 行，其余自动折叠为 "··· K lines hidden ···"
  items:                       # 必填且非空，支持单行、连续多行及多组非连续重点行
    - target: { range: { start_match: "let payload = {", end_match: "};" } }
      tone: "accent"           # 可选 Tone，默认 "accent"
      badge: "1"               # 可选短徽标（≤ 4 字符，数字 "1".."9" 自动美化为圆圈编号 ①..⑨）
      label: "锁在局部作用域内释放，绝不跨越 .await" # 可选内联说明，由布局器自动排布且零碰撞
    - target: { match: "state.tx.send(payload).await?" }
      tone: "info"
      badge: "2"
      label: "无锁状态下安全执行异步发送"
```

#### 四种视觉强调模式 (`FocusMode`)

| `focus.mode` | 视觉行为 | 最佳使用场景 |
| :--- | :--- | :--- |
| `spotlight`（默认） | 重点行 100% 锐利高亮 + 左侧 4px 语义色竖条 + 柔和行底色带；非重点行按 `dim_opacity` 压暗 | 技术演讲 PPT、代码视频主镜头、单/多行核心逻辑讲解 |
| `band` | 不压暗非重点行（全码保持 100% 不透明），仅以左竖条 + 语义色带标出重点行 | 需要同时看清上下完整上下文的对比或 Diff 评审 |
| `box` | 为每组连续重点行绘制圆角高亮线框与可选徽标角标，不压暗或轻压暗上下文 | 亮色矢量 PDF 论文、白皮书、黑白打印材料 |
| `popout` | 将重点 1–N 行抽离微放大（`1.05×`）并配多层矢量软影浮出，强烈推荐配合 `context_lines: 2` | 高密 PPT 远距投影、9:16 竖屏短视频关键行特写 |

### 4.2 行内 Token 级标注 (`Annotation`)

用于聚焦**单行内的某个关键标识符/调用/运算符**（比整行聚焦更细粒度）：

```yaml
annotations:
  - id: "drop_guard"           # 必填，卡片内唯一（供 overrides 与诊断定位）
    target: { match: "guard.snapshot()" }
    tone: "accent"             # 可选 Tone，默认 "accent"
    label: "仅拷贝只读快照"      # 必填，简明说明（建议 ≤ 28 汉字或 ≤ 48 英文）
    placement: "auto"          # auto(默认) | below(行下展开提示条) | right(右侧边栏正交引导线)
```

---

## 5. 四类卡片形态语义规格 (`card`)

### 5.1 单卡 (`kind: "single"`)

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| :--- | :--- | :---: | :--- | :--- |
| `filename` | `String?` | 否 | `null` | 窗口标题栏文件名（如 `"src/worker.rs"`） |
| `language` | `String` | 是 | — | `two-face` 199 语言名/扩展名，或 `"ansi"` / `"text"` |
| `line_start` | `u32` | 否 | `1` | 起始行号（≥ 1） |
| `code` | `String` | 是 | — | 代码正文（不可为空或全空白） |
| `cursor` | `Anchor?` | 否 | `null` | 行级执行指针（在行号左侧独立槽位绘制纯矢量 `▶` 指针，与 `focus` 解耦） |
| `focus` | `FocusSpec?` | 否 | `null` | 重点单行/多行/多组着重提示 |
| `diff` | `DiffMark[]` | 否 | `[]` | 手动行级 Diff 标记 `{ target: Anchor, kind: "added" \| "removed" \| "modified" }` |
| `fold` | `FoldRange[]` | 否 | `[]` | 显式代码折叠 `{ target: Anchor, label?: String }` |
| `annotations` | `Annotation[]` | 否 | `[]` | 行内 Token 级下划线/框选标注 |
| `values` | `ValueLens[]` | 否 | `[]` | 行尾执行追踪气泡 `{ target: Anchor, text: String, tone?: Tone, changed?: bool }`（超长行自动折落防碰撞） |
| `visual` | `VisualPanel?` | 否 | `null` | 声明式纯矢量数据结构面板（`placement`: `auto\|bottom\|right`, `title?`, `note?`, `items[]` 覆盖 `array`/`matrix`/`stack`/`queue`/`map`/`list`，见 [algorithm-walkthrough-design.md](algorithm-walkthrough-design.md)） |
| `terminal` | `TerminalDock?` | 否 | `null` | 底部终端输出坞 `{ command?: String, output: String, exit_code?: i32, ansi?: bool }` |

### 5.2 双栏对比 (`kind: "split"`)

适用于 Before / After 写法对比、双语言等价实现（如 Python vs Rust）或并发策略对比。

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| :--- | :--- | :---: | :--- | :--- |
| `layout` | `"horizontal" \| "vertical"` | 否 | `"horizontal"` | 左右并排（宽屏/A4）或上下堆叠（竖屏 9:16） |
| `ratio` | `f32` | 否 | `0.5` | 左/上栏占比（`0.25..=0.75`） |
| `left` | `CodePane` | 是 | — | 左/上代码面板 |
| `right` | `CodePane` | 是 | — | 右/下代码面板 |
| `terminal` | `TerminalDock?` | 否 | `null` | 底部共享终端验证输出坞 |

**`CodePane` 字段**：`label` (`String`, 必填，如 `"Before · 跨 await 持锁"`), `tone` (`Tone?`), `filename` (`String?`), `language` (`String`, 必填), `line_start` (`u32`, 默认 `1`), `code` (`String`, 必填), `cursor` (`Anchor?`), `focus` (`FocusSpec?`), `diff` (`DiffMark[]`), `fold` (`FoldRange[]`), `annotations` (`Annotation[]`), `values` (`ValueLens[]`)。

### 5.3 语义 Diff 卡 (`kind: "diff"`)

由引擎基于 Myers 算法自动算出精确行级与**行内词级** Diff，杜绝 AI 手写 `+/-` 漏行或对不齐。

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| :--- | :--- | :---: | :--- | :--- |
| `filename` | `String?` | 否 | `null` | 文件名标题 |
| `language` | `String` | 是 | — | 源码语言（用于对 Diff 内容本身保持完整语法高亮） |
| `line_start` | `u32` | 否 | `1` | 起始行号 |
| `view` | `"unified" \| "word-inline"` | 否 | `"word-inline"` | `unified`: 标准行级红绿块；`word-inline`: 额外高亮成对删增行内的词级变化子串 |
| `before` | `String?` | 条件必填 | `null` | 修改前代码（与 `after` 成对提供，与 `patch` 互斥） |
| `after` | `String?` | 条件必填 | `null` | 修改后代码（与 `before` 成对提供，与 `patch` 互斥） |
| `patch` | `String?` | 条件必填 | `null` | 原始 Unified Diff 补丁文本（与 `before`/`after` 互斥） |
| `focus` | `FocusSpec?` | 否 | `null` | 在 Diff 基础上进一步聚光灯强调关键变更行（锚点作用于最终渲染行） |
| `annotations` | `Annotation[]` | 否 | `[]` | 行内 Token 标注 |
| `terminal` | `TerminalDock?` | 否 | `null` | 测试/构建结果终端坞 |

### 5.4 多步分镜与视频动画 (`kind: "sequence"`)

同一份 IR 向下导出：（1）`step-01.png` ... 分步静图；（2）每步一页递进 `.pptx`；（3）纯 Rust Token Magic Move 透明通道视频（ProRes 4444 `.mov` / WebM VP9 Alpha / `.mp4` / PNG 序列）。

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| :--- | :--- | :---: | :--- | :--- |
| `filename` | `String?` | 否 | `null` | 默认文件名（步骤可覆写） |
| `language` | `String` | 是 | — | 默认语法高亮语言 |
| `line_start` | `u32` | 否 | `1` | 默认起始行号 |
| `fps` | `u16` | 否 | `30` | 目标视频帧率（`15 \| 24 \| 30 \| 60`） |
| `progress_badge` | `bool` | 否 | `false` | 标题栏右侧自动绘制 `01 / 0N` 页码进度胶囊（自动避让标题折行） |
| `steps` | `SequenceStep[]` | 是 | — | 有序分镜步骤（至少 2 步，步骤 `id` 全局唯一） |

**`SequenceStep` 字段**：
- `id` (`String`, 必填，唯一)
- `title` (`String?`, 可选本步讲解标题 / PPT 单页副标题)
- `at` (`String?`, 可选绝对起始时间戳 `"MM:SS.mmm"` 或 `"HH:MM:SS.mmm"`，用于对齐口播/SRT)
- `duration_ms` (`u32?`, 可选本步停留时长，默认 `3000`；与 `at` 共存时 `at` 优先且不得时间倒挂)
- `transition` (`"magic-move" | "fade" | "typewriter" | "cut"`, 默认 `"magic-move"`)
- `transition_ms` (`u32`, 默认 `650`, 范围 `0..=5000`)
- `camera` (`CameraSpec?`): `{ mode: "fit" | "focus-zoom", zoom?: f32 (1.0..=2.0) }`（`focus-zoom` 在推镜头时平稳放大当前 `focus` 区域）
- `cover` (`CoverSpec?`): `{ eyebrow?: String, title: String, subtitle?: String, tags?: String[], tone?: Tone }`（排版级封面步，与 `code` 互斥，不拉低后续代码步统一字号）
- `code` (`String?`): **可选！** 省略时自动继承上一步源码（仅切换 `focus` 聚光灯位置、标注、`values` 或展开终端，零重复代码！）
- `filename` (`String?`), `language` (`String?`, 可继承上一步语言；多文件名序列或 `chrome: "tabs"` 自动开启多文件 IDE 标签栏与平滑切换), `cursor` (`Anchor?`, 行号槽纯矢量 `▶` 执行指针，Magic Move 中平滑滑移), `focus` (`FocusSpec?`), `diff` (`DiffMark[]`), `fold` (`FoldRange[]`), `annotations` (`Annotation[]`), `values` (`ValueLens[]`), `visual` (`VisualPanel?`, 跨步几何锁定的 8 类纯矢量数据结构面板：`array`/`matrix`/`stack`/`queue`/`map`/`list`/`tree`/`graph`), `terminal` (`TerminalDock?`)。

---

## 6. 人工精修覆盖层 (`overrides`)

```yaml
overrides:
  annotations:                 # key 对应 Annotation.id
    drop_guard:
      dx: 12.0                 # 相对自动布局 X 偏移 (px，±2000)
      dy: -6.0                 # 相对自动布局 Y 偏移 (px，±2000)
      placement: "right"       # 可选覆盖摆放模式
  focus_labels:                # key 对应 FocusItem.badge 或 "item:<index>"
    "1":
      dx: 0.0
      dy: 8.0
  viewport:                    # 仅 Desktop Studio 记忆缩放/平移，不影响 CLI/MCP 导出
    zoom: 1.0
    pan_x: 0.0
    pan_y: 0.0
```

---

## 7. 确定性诊断报告与 15 项标准诊断码契约

`codecard validate --json` 与 MCP `codecard_validate` 返回统一机器可读结构：

```json
{
  "ok": false,
  "error_count": 1,
  "warning_count": 1,
  "summary": "1 error (ANCHOR_NOT_FOUND), 1 warning (EXCESSIVE_DENSITY)",
  "diagnostics": [
    {
      "code": "ANCHOR_NOT_FOUND",
      "severity": "error",
      "path": "card.focus.items[1].target",
      "message": "Match target 'state.tx.send_async' was not found in 9 lines of code",
      "suggestion": "Closest line (L7): 'state.tx.send(payload).await?;'",
      "fixable": false
    }
  ]
}
```

### 标准诊断码全表（每项门禁均须具备红→绿反向验证单测）

| 诊断码 | 默认级别 | 触发条件 | 支持 `--fix` | 给 AI 的修复引导 |
| :--- | :---: | :--- | :---: | :--- |
| `IR_SCHEMA_ERROR` | Error | YAML/JSON 语法错误、未知字段、缺必填项、非法值域（含 `line`/`column` + `Did you mean`） | 否 | 给出精确路径与合法字段名 |
| `UNSUPPORTED_LANGUAGE` | Error | `language` 未命中 `two-face` 199 语言表或内置别名 (`ansi`/`text`) | 否 | 给出编辑距离最近的候选语言 |
| `ANCHOR_NOT_FOUND` | Error | `cursor`/`focus`/`diff`/`fold`/`annotations`/`values` 行号越界、反区间或 `match` 未命中 | 否 | 返回实际行号范围与最相近代码行 |
| `EMPTY_CODE` | Error | 源码为空或全空白；或 `diff` 同时缺少 `before`/`after` 与 `patch` | 否 | 提示补全代码或检查互斥字段 |
| `LINE_OVERFLOW` | Error | `wrap: "none"` 且某行测量宽度超出画布可用版心 | 是（自动切换 `wrap: "auto"` 或在 `auto` 画布下放宽宽度） | 返回溢出像素与最长行号，建议折行或缩减行宽 |
| `FONT_BELOW_MIN` | Error | 自适应缩放后实际字号 `< canvas.min_font_size` | 否 | 提示使用 `context_lines`/`fold` 或拆分为 `sequence` 多步 |
| `EXCESSIVE_DENSITY` | Warning | 可见代码行数超过当前预设推荐上限（`ppt-*` > 22 行、`video-9x16` > 18 行、`video-16x9` > 20 行） | 否 | 建议使用 `context_lines` 折叠或拆为分镜 |
| `MISSING_GLYPH` | Error | `cosmic-text` 检出 `glyph_id == 0` 缺字形，或命中内置字体不支持的彩色 Emoji / `U+FE0F` | 否 | 返回字符、Unicode 码位与行号，建议改用 `✓`/`✗`/`⚠`/`①` 或传入 `--font-dir` |
| `ANNOTATION_COLLISION` | Error | 标注气泡与重点说明相互重叠或遮挡代码 Token | 是（自动切至 `below` 行下展开并重算槽位） | 提示缩短 `label` 或使用 `--fix` 自动重排 |
| `CONTRAST_BELOW_AA` | Warning | 重点代码、色带底文字、标注或亮色/PDF 压暗上下文对比度低于 WCAG-AA (`4.5:1`，压暗上下文保底 `2.5:1`) | 否 | 提示调大 `dim_opacity`、更换内置主题或调整 `theme.tokens` |
| `ORPHAN_OVERRIDE` | Warning | `overrides.annotations` 或 `overrides.focus_labels` 中存在已删除的 ID | 是（清理孤立键） | 列出孤立 key 并提示运行 `codecard validate --fix` |
| `FORBIDDEN_TERM` | Error | 标题、代码、标注或终端输出命中 `meta.forbidden` 禁用词（如泄露内部秘钥/占位词） | 否 | 返回命中字段路径与禁用词 |
| `INVALID_TIMELINE` | Error | `sequence` 步骤 `at` 时间戳格式非法、时间倒挂、`transition_ms >= step_duration` 或步骤数 `< 2` | 否 | 返回冲突步骤 ID 与建议时间戳 |
| `VISUAL_OUT_OF_BOUNDS` | Error | `visual` 数组/链表/树指针、区间、高亮、`active_edges` 下标越界或指向 `null` 孤立节点；矩阵行列越界或不等长；图重复/空节点 ID、边/指针引用未知节点或 `coords` 超出 `[0,1]` | 否 | 返回具体 widget 路径与有效索引/节点范围 |
| `VISUAL_DENSITY_EXCEEDED` | Warning | `visual` 数据规模过大（数组 > 16、矩阵 > 8×10、链表 > 10、树 > 15 槽位/深度 > 4、图 > 10 节点或 > 20 边）或单元格字号低于可读下限 | 否 | 建议裁剪教学输入样例规模、切换 `placement: "bottom"` 或复杂大图交给 `SpecDraw` |
| `FONT_NOT_FOUND` | Warning | 自定义 `theme.font_family` 未在内置、显式加载或本机系统字体中找到 | 否 | 提示传入 `--font-file`/`--font-dir` 或运行 `codecard fonts` |
| `DUPLICATE_KEY` | Error | YAML 块/流映射或 JSON 对象中存在重复键（带首现与重复行号） | 否 | 删除或合并重复键，防止 `serde` 静默覆写 |
| `IR_SYNTAX_HYGIENE` | Error/Warning | 误粘 Markdown 围栏 ```` ```yaml ````、YAML 结构前导 Tab 缩进或未加引号浮点 `version: 0.1` | 是 | 运行 `codecard validate --fix` 自动剥离围栏、规范缩进（保留代码块内 Tab）并加引号 |
| `AMBIGUOUS_ANCHOR` | Warning | 语义锚点 `match`/`range` 省略 `occurrence` 但命中多处 | 否 | 列出全部命中行号，建议延长唯一子串或显式设置 `occurrence`/`start_occurrence`/`end_occurrence` |
| `PLACEHOLDER_CONTENT` | Warning | 代码或标题含未替换 AI 截断/占位符（`// ...`、`# ...`、`/* ... */`、`TODO_PLACEHOLDER`、`FIXME`、`<YOUR_...>`） | 否 | 替换为真实代码（建议用 `codecard from-file`），或显式设置 `meta.allow_placeholders: true` |
| `DEAD_FIELD` | Warning | `cover` 步附带了被忽略的代码区字段（`code`/`focus`/`cursor`/`visual` 等） | 是 | 移除死字段或运行 `codecard validate --fix` 自动清理 |
| `REDUNDANT_STEP` | Warning | `sequence` 相邻两步解析后的代码、焦点、光标、标注、气泡与视觉面板完全一致 | 否 | 更新差异状态或合并冗余步 |
| `RENDER_INVARIANT_VIOLATION` | Error | 布局失败或 `--verify-render` 检出 `<foreignObject>`、`NaN`/`Infinity`、重复 DOM `id` 或非法 `viewBox` | 否 | 先解决上游配置错误并重跑 `codecard validate --verify-render` |
| `SOURCE_MISMATCH` | Error | 启用 `--source-root <dir>` 时，声明的 `filename` 不存在或代码/`line_start` 与真实仓库源文件不一致 | 否 | 给出精确行漂移或首处差异，并提示 `codecard from-file` 重抽命令 |

---

## 8. 黄金样例清单 (`fixtures/`)

| 样例文件 | 卡片形态 (`kind`) | 编码格式 | 核心验证覆盖点 |
| :--- | :---: | :---: | :--- |
| [ppt-tokio-mutex.codecard.yaml](../fixtures/ppt-tokio-mutex.codecard.yaml) | `single` | YAML | `ppt-16x9`、`tokyo-night`、`spotlight` 多组非连续重点行（`range` + `match`）、编号徽标 `1`/`2` + 内联说明、Token 标注、终端输出坞 |
| [pdf-lock-comparison.codecard.yaml](../fixtures/pdf-lock-comparison.codecard.yaml) | `split` | YAML | `a4-print` 矢量 PDF、`academic-print` 亮色主题、`ligatures: false`、`shadow: "layered"`、`focus.mode: "box"` + `context_lines: 2`、双栏 Before/After 对比 |
| [diff-auth-constant-time.codecard.yaml](../fixtures/diff-auth-constant-time.codecard.yaml) | `diff` | YAML | `ppt-16x9`、`github-dark`、`before`/`after` 语义词级 Diff (`word-inline`)、`focus.mode: "band"`、中文注释与标注气泡 |
| [video-auth-refactor.codecard.json](../fixtures/video-auth-refactor.codecard.json) | `sequence` | JSON | `video-16x9`、`catppuccin-mocha`、3 步分镜（含 `code` 省略继承、`magic-move`、`popout` 重点行特写、`focus-zoom` 推镜头、时间戳对齐与终端滑入） |
| [algorithm-sliding-window.codecard.yaml](../fixtures/algorithm-sliding-window.codecard.yaml) | `sequence` | YAML | 滑动窗口算法讲解：`meta.badges`、`cursor` `▶`、Live Value Lenses 与 `visual` `array`（`L`/`R` 指针滑移 + 区间伸缩 + 不变量说明） |
| [algorithm-binary-search.codecard.yaml](../fixtures/algorithm-binary-search.codecard.yaml) | `sequence` | YAML | 二分查找算法讲解：同下标 `lo`/`hi`/`mid` 多指针防碰撞堆叠、淘汰半区置灰与收缩搜索区间 |
| [algorithm-dp-knapsack.codecard.yaml](../fixtures/algorithm-dp-knapsack.codecard.yaml) | `sequence` | YAML | 0/1 背包二维 DP 讲解：`matrix` 行列头、`active` 目标格脉冲与 `sources` 依赖转移箭头 |
| [algorithm-monotonic-stack.codecard.yaml](../fixtures/algorithm-monotonic-stack.codecard.yaml) | `sequence` | YAML | 单调栈每日温度讲解：双图元组合（`array` + `stack` `TOP` 入栈/弹栈脉冲）与实时状态推导 |
| [algorithm-binary-heap.codecard.yaml](../fixtures/algorithm-binary-heap.codecard.yaml) | `sequence` | YAML | 二叉最小堆 `sift_up` 讲解：`tree` 层序树、堆下标、父子节点值对称弧线交换飞行与活跃边高亮 |
| [algorithm-dijkstra.codecard.yaml](../fixtures/algorithm-dijkstra.codecard.yaml) | `sequence` | YAML | Dijkstra 最短路讲解：`graph`（`coords` 有向带权图、双向防重叠弧线、距离徽章脉冲与节点指针游走） |
