# CodeCard 统一声明式代码卡片 IR 稳定规格说明书 (`IR v1.0`)

> 冻结状态：**`v1.0` 正式稳定版**（向后兼容承诺：`SUPPORTED_IR_VERSIONS = &["1.0", "0.1"]`）。
> 历史原型参考：[ir-spec-v0.1.md](ir-spec-v0.1.md) · 算法可视化与动画设计：[algorithm-walkthrough-design.md](algorithm-walkthrough-design.md) · `v1.0.0` 架构评审：[v1.0-design.md](v1.0-design.md)

---

## 1. 版本稳定性与向下兼容承诺 (`SemVer` & `IR 1.x`)

1. **规范版本**：自 `CodeCard v1.0.0` 起，所有新建模板（`codecard init`）、源码抽取（`codecard from-file`）、轨迹编译与录制（`codecard trace import|record`）及 `CodeCard.app` 新建卡片默认输出 **`version: "1.0"`**。
2. **100% 永久兼容 IR `0.1`**：在整个 `1.x` 主版本周期内，`SUPPORTED_IR_VERSIONS` 永久包含 `"1.0"` 与 `"0.1"`。所有存量 `version: "0.1"` 文件均可零修改解析、通过全部 24 条严格门禁（`--strict --verify-render`）并渲染为 SVG / PNG / 0 光栅 PDF / PPTX / 离线 HTML / 透明视频动画。
3. **`1.x` 仅增量演进**：`1.x` 生命周期内绝不移除或破坏已有字段、枚举变体与默认行为；新增能力仅以带安全默认值的可选字段引入。
4. **按需显式升级**：`codecard fmt` 默认原样保留文档 `version` 字段；需要显式升级存量文件时，运行：
   ```bash
   codecard fmt old-card.codecard.yaml --upgrade-ir --write
   ```
5. **核心设计铁律**：
   - **AI 只写代码语义，绝不算像素坐标**：语法高亮、中英排版测量、自适应可读字号、折行、标注避碰与画布几何全由纯 Rust `codecard-core` 确定性计算。
   - **语义锚点优先**：`focus`、`diff`、`fold`、`annotations`、`cursor`、`values` 全面支持行号与代码子串/起止区间锚定（`match` / `range`），并由 `AMBIGUOUS_ANCHOR` 拦截省略 `occurrence` 的多命中歧义。
   - **静动态同源**：同一份 `Document` 驱动静图（SVG / PNG / 0 光栅矢量 PDF）、递进 `.pptx`（含 `{{code:<slug>}}` 模板注入）、零 CDN 离线交互 `.html` 课件、零 `ffmpeg` `svg-anim`/`apng` 以及透明通道 Magic Move 视频。
   - **语义层与手工微调层严格隔离**：人工拖拽与视口状态只写入 `overrides`，AI 更新 `card` 时保留有效精修，失效条目仅报 `ORPHAN_OVERRIDE` 警告并由 `--fix` 清理。
   - **无损 YAML/JSON 双编码与严格未知字段拦截**：全结构体默认 `#[serde(deny_unknown_fields)]`，配合预解析卫士与 `line`/`column` + `Did you mean` 精准诊断。

---

## 2. 顶层文档信封 (`Document`)

```yaml
version: "1.0"                 # 必填；规范值 "1.0"（永久兼容 "0.1"）
meta:
  slug: "tokio-mutex-guard"    # 可选，默认 "code-card"（须符合安全路径字符集 [a-zA-Z0-9._-]）
  title: "Avoid Holding Mutex Across .await"  # 必填
  subtitle: null               # 可选，副标题
  badges: []                   # 可选，标题区复杂度/算法标签 [{ text: "Time O(log n)", tone?: "success" }]
  caption: null                # 可选，底部图注
  watermark: null              # 可选，右下角创作者/项目署名
  alt: null                    # 可选，无障碍描述与 SVG <desc>
  forbidden: []                # 可选，禁用词黑名单（命中报 FORBIDDEN_TERM，覆盖代码/标题/标注/终端/旁白）
  allow_placeholders: false    # 可选 bool，默认 false；显式置 true 可豁免 PLACEHOLDER_CONTENT 占位符拦截

canvas:
  preset: "auto"               # auto | ppt-16x9 | ppt-half | video-16x9 | video-9x16 | social-3x4 | square | a4-print
  width: null                  # 可选 u32 (320..=7680)
  height: null                 # 可选 u32 (180..=7680)
  padding: 32                  # 可选 u32 (0..=256)
  transparent: true            # 可选 bool，默认 true（设置 backdrop 后优先使用纯矢量渐变壁纸）
  backdrop: null               # 内置 10 套预设或自定义 { angle, stops[], radius? }
  font_size: null              # 可选 f32 (10.0..=72.0)，省略时自适应计算
  min_font_size: 16.0          # 可选 f32 (10.0..=48.0)，低于此值报 FONT_BELOW_MIN
  wrap: "auto"                 # none | auto | hard
  tab_size: 2                  # 可选 u8 (1..=8)

theme:
  preset: "tokyo-night"        # 20 套 WCAG-AA 内置主题（13 暗色 + 7 浅色）
  chrome: "macos"              # macos | minimal | terminal | tabs | none
  shadow: "layered"            # layered(默认纯矢量软影，PDF 0 光栅) | blur(仅 SVG/PNG) | none
  line_numbers: true           # 可选 bool
  ligatures: true              # 可选 bool
  font_family: null            # 可选自定义等宽字族名（如 "Monaco"、"Fira Code"）
  tokens: {}                   # 可选白名单主题色覆写 "#RRGGBB"

card:
  kind: "single"               # single | split | diff | sequence

overrides: {}                  # 可选人工精修层（annotations / focus_labels / viewport）
```

### 2.1 画布预设 (`CanvasPreset`)

| `preset` | 逻辑尺寸 (px) | 默认 `min_font_size` | 典型场景 |
| :--- | :---: | :---: | :--- |
| `auto` | 自适应 (`[480, 1280] × auto`) | `14.0` | 技术博客、README、Markdown 文档 |
| `ppt-16x9` | `1280 × 720` | `16.0` | 16:9 宽屏 PPT 整页展示 |
| `ppt-half` | `640 × 720` | `15.0` | 16:9 PPT 半栏槽位注入 |
| `video-16x9` | `1920 × 1080` | `20.0` | 横屏 1080p 透明叠加视频 |
| `video-9x16` | `1080 × 1920` | `22.0` | 竖屏短视频 / Reels |
| `social-3x4` | `1080 × 1440` | `20.0` | 小红书 / 社媒 3:4 连载组图 |
| `square` | `1080 × 1080` | `18.0` | 社交媒体方图 |
| `a4-print` | `794 × auto` | `11.5` | A4 论文与白皮书 0 光栅 PDF |

### 2.2 主题与色板

- **20 套内置 WCAG-AA 主题**：13 暗色（`tokyo-night`, `catppuccin-mocha`, `github-dark`, `dracula`, `nord`, `one-dark-pro`, `monokai-pro`, `gruvbox-dark`, `solarized-dark`, `rose-pine`, `kanagawa`, `night-owl`, `vitesse-dark`）+ 7 浅色（`github-light`, `academic-print`, `catppuccin-latte`, `rose-pine-dawn`, `solarized-light`, `gruvbox-light`, `vitesse-light`）。
- **10 套纯矢量渐变壁纸 (`canvas.backdrop`)**：`sunset`, `ocean`, `aurora`, `midnight`, `peach`, `slate`, `mint`, `lavender`, `hyper`, `ember`（或自定义 `{ angle, stops, radius? }`）。
- **5 种语义色调 (`Tone`)**：`accent`、`info`、`warning`、`danger`、`success`。

---

## 3. 语义锚点 (`Anchor`)

支持 4 种定位形式：
- `{ line: 22 }`：1-based 显示行号（受 `line_start` 偏移）。
- `{ lines: [20, 24] }`：1-based 闭区间连续多行。
- `{ match: "guard.snapshot()", occurrence?: 1 }`：代码子串锚定；当省略 `occurrence` 且命中多处时触发 `AMBIGUOUS_ANCHOR` 列出全部命中行号。
- `{ range: { start_match: "...", end_match: "...", start_occurrence?: 1, end_occurrence?: 1 } }`：起止子串区间锚定。

---

## 4. 四类卡片形态 (`card`) 与 8 类算法数据结构面板 (`visual`)

1. **`single`**：单栏代码卡，支持 `filename` / `language` / `line_start` / `code` / `cursor` / `focus`（`spotlight|band|box|popout`）/ `diff` / `fold` / `annotations` / `values` / `visual` / `terminal`。
2. **`split`**：双栏对比（`horizontal` / `vertical`，`ratio: 0.25..=0.75`），包含 `left`、`right`（`CodePane`）与可选共享 `terminal`。
3. **`diff`**：基于 Myers 算法的语法高亮 Diff（`view: "word-inline" | "unified"`），支持 `before` + `after` 或 `patch`（互斥），可叠加 `focus` / `annotations` / `terminal`。
4. **`sequence`**：多步分镜动画（至少 2 步，支持 `fps: 15|24|30|60`、`progress_badge`）：
   - 每步支持 `id`、`title`、**`narration`**（中英口播脚本，自动估算步长、生成 `.srt` 与 TTS 清单 JSON 并纳入 `FORBIDDEN_TERM` 校验）、`at`、`duration_ms`、`transition`（`magic-move|fade|typewriter|cut`）、`transition_ms`、`camera`（`fit|focus-zoom`）、`cover`（排版封面页，与代码区字段互斥）、可继承的 `code`/`filename`/`language`（多文件自动启用 IDE Tab 栏）、`cursor`、`focus`、`diff`、`fold`、`annotations`、`values`、`visual`、`terminal`。
5. **8 类纯矢量数据结构面板 (`visual`)**：
   - `array`（指针、区间、高亮与 `changed` 脉冲）
   - `matrix`（二维 DP 表、行列头、`active` 目标格与 `sources` 依赖箭头）
   - `stack`（LIFO 栈顶 `changed_top` 脉冲）
   - `queue`（FIFO 队首/队尾指针与变化脉冲）
   - `map`（键值桶与更新高亮）
   - `list`（链表节点箭头、指针与 `null` 尾端）
   - `tree`（层序二叉树/堆 `<= 15` 槽位 / 深度 `<= 4`，支持对称弧线交换飞行与 `active_edges`）
   - `graph`（小型有向/无向带权图 `<= 10` 节点 / `<= 20` 边，支持 `coords`/`circle` 布局、双向防重叠弧线、距离徽章与游走指针）

---

## 5. 24 条确定性严格质检门禁

通过 `codecard validate <path-or-dir> [--recursive] --strict --verify-render [--source-root <dir>] --json`（或 `CodeCard.app` 实时校验 / MCP `codecard_validate`）执行全量 24 条门禁；每条规则可通过 `codecard validate --explain <CODE>` 或 `--explain all` 查询完整说明与修复指导：

| 诊断码 | 默认级别 | 自动修复 (`--fix`) | 核心检查项 |
| :--- | :---: | :---: | :--- |
| `IR_SCHEMA_ERROR` | Error | 否 | YAML/JSON 语法、未知字段、缺必填项、值域越界、非法版本或路径不安全 `meta.slug` |
| `DUPLICATE_KEY` | Error | 否 | 预解析拦截 YAML（块/流映射）与 JSON 同级重复键（含首现与重复行号） |
| `IR_SYNTAX_HYGIENE` | Error/Warning | 是 | 误粘 Markdown 围栏 ```` ```yaml ````、YAML 结构前导 Tab、未加引号数字 `version: 1.0` / `0.1` |
| `UNSUPPORTED_LANGUAGE` | Error | 否 | `language` 未命中内置语法或 `ansi`/`text` 别名（提供最相近建议） |
| `ANCHOR_NOT_FOUND` | Error | 否 | 行号越界、反区间或 `match`/`range` 未命中（提供最相近代码行） |
| `AMBIGUOUS_ANCHOR` | Warning | 否 | `match`/`range` 省略 `occurrence` 但命中多行（列出全部命中行号） |
| `EMPTY_CODE` | Error | 否 | 代码为空或 `diff` 同时缺 `before`/`after` 与 `patch` |
| `PLACEHOLDER_CONTENT` | Warning | 否 | 拦截未替换 LLM 省略/占位符（`// ...`、`# ...`、`FIXME`、`<YOUR_...>`；`meta.allow_placeholders: true` 可豁免） |
| `DEAD_FIELD` | Warning | 是 | `cover` 步骤附带了被渲染器忽略的代码区字段 |
| `REDUNDANT_STEP` | Warning | 否 | `sequence` 连续两步解析后的语义与视觉状态完全一致 |
| `LINE_OVERFLOW` | Error | 是 | `wrap: "none"` 下存在超出可用版心的长行 |
| `FONT_BELOW_MIN` | Error | 否 | 自适应字号低于 `canvas.min_font_size` |
| `EXCESSIVE_DENSITY` | Warning | 否 | 可见代码行数超过当前画布预设推荐可读预算 |
| `MISSING_GLYPH` | Error | 否 | `cosmic-text` 检出缺字形（`glyph_id == 0`）或不支持的彩色 Emoji / `U+FE0F` |
| `FONT_NOT_FOUND` | Warning | 否 | 请求的自定义 `theme.font_family` 未在内置/加载/系统字体中找到 |
| `ANNOTATION_COLLISION` | Error | 是 | 标注气泡或重点说明相互重叠或遮挡代码 Token |
| `CONTRAST_BELOW_AA` | Warning | 否 | 文本、色带或压暗上下文对比度低于 WCAG-AA 底线 |
| `ORPHAN_OVERRIDE` | Warning | 是 | `overrides` 中包含已失效的标注或焦点说明键 |
| `FORBIDDEN_TERM` | Error | 否 | 标题、代码、标注、终端或旁白命中 `meta.forbidden` 禁用词 |
| `INVALID_TIMELINE` | Error | 否 | 分镜步骤 `< 2`、时间戳非法/倒挂或 `transition_ms >= step_duration` |
| `VISUAL_OUT_OF_BOUNDS` | Error | 否 | `visual` 指针/区间/高亮/矩阵坐标/图边越界或引用未知节点 |
| `VISUAL_DENSITY_EXCEEDED` | Warning | 否 | `visual` 元素规模或维度超出教学清晰度预算 |
| `RENDER_INVARIANT_VIOLATION` | Error | 否 | 布局报错或 `--verify-render` 检出 `<foreignObject>`、`NaN`/`Infinity`、重复 DOM `id` 或非法 `viewBox` |
| `SOURCE_MISMATCH` | Error | 否 | `--source-root <dir>` 核验出卡片代码或 `line_start` 偏离真实仓库源文件 |
