# CodeCard `v0.7.0` 架构设计：算法示例讲解引擎（Algorithm Walkthrough Engine）

> 状态：已定版并落地（Stage 12–13）。本文定义算法讲解内核的最小高价值实现边界、IR v0.1 向后兼容扩展契约、零心算误差的 `trace.jsonl` 执行轨迹协议、纯 Rust 单文件离线交互式 HTML 课件播放器及全链路验证门禁。

---

## 1. 架构评估与边界决策

### 为什么在 `CodeCard` 内演进，而不是另起新项目？
算法示例讲解天然需要「精确语法高亮 + 中英等宽排版 + 语义锚点聚焦 + 多步平滑插值 + 多端交付（视频/PPT/0 光栅 PDF/3:4 组图/交互网页）」。`CodeCard` 已完成 70%+ 的纯 Rust 排版与多端渲染底座；在现有单向架构下增量扩展三块高内聚模块即可构成完整闭环：

```mermaid
flowchart LR
  Run["真实代码运行 (Python/Rust/JS)"] --> Trace["trace.jsonl (零心算误差)"]
  AI["AI Agent / Studio 人工编辑"] --> IR["CodeCard IR (.codecard.yaml)"]
  Trace -->|"codecard trace import"| IR
  IR --> Core["codecard-core (纯 Rust / WASM)"]
  Core --> Visual["Visual Dock: Array / Matrix / Stack / Queue / Map / List"]
  Core --> Deliver1["视频 MP4/Alpha + SFX + 字幕"]
  Core --> Deliver2["PPTX / 0-光栅 PDF / 3:4 组图"]
  Core --> Deliver3["离线单文件交互 HTML 课件"]
  SpecDraw["SpecDraw (复杂树/图)"] -.->|"split-h / pptx inject"| Deliver1
  SpecDraw -.->|"{{diagram:slug}}"| Deliver2
```

### 当前版本边界（做什么 vs 坚决不做什么）
- **要做**：
  1. **6 类确定性数据结构纯矢量面板**（`array` / `matrix` / `stack` / `queue` / `map` / `list`）：全部收口于 `crates/codecard-core/src/visual.rs`，几何布局纯数学可算、0 图论启发式求解、支持 0 光栅 PDF 与跨步 Magic Move 零抖动插值，覆盖 80%+ 高频算法与面试题。
  2. **调试器级教学视觉线索**：行号槽 `▶` 执行指针（`cursor`）、标题区复杂度/算法标签徽章（`meta.badges`）、面板内算法不变量提示条（`visual.note`）。
  3. **零心算误差的 `trace.jsonl` 编译器**：真跑算法代码产出 JSONL 轨迹，`crates/codecard-core/src/trace.rs` 纯内存编译成带自动差异 `changed: true`、`old -> new` 气泡与经 `resolve_anchor` 校验的语义 `match` 锚点的规范 `.codecard.yaml`。
  4. **单文件离线交互式 HTML 播放器（`--format html-player`）**：预渲染全部步骤纯矢量 `BrowserClean` SVG + `< 5 KB` 零 CDN / 零 `'unsafe-eval'` 原生交互栏（~60–180 KB 秒开），同时升级 WASM Playground 与 `CodeCard.app`。
- **当前版本坚决不做（及可执行重估条件）**：
  1. **不在 `codecard-core` 内置任何语言解释器或 DAP 调试器**：死守纯 Rust、零外部进程、`< 4.0 MiB` WASM 红线；真实执行留在 CLI / Skill 侧，靠 `trace.jsonl` 数据契约解耦。
  2. **不在 `codecard-core` 内实现通用图论/力导向/任意树自动布局**：复杂图/红黑树/调用树通过已有 `CodeCard` × `SpecDraw` `split-h` 视频合成与双引擎 `.pptx` 注入协同完成。**重估条件**：当真实例题中出现 `>= 3` 类高频二叉树/图论讲解场景，且 `SpecDraw` 静态分屏底图无法满足帧内节点位移动画时，再评估固定层序坐标的轻量子集。

---

## 2. Pillar 1：声明式数据结构面板与教学 Chrome（IR v0.1 向后兼容扩展）

所有新增字段均带 `#[serde(default, skip_serializing_if = "...")]`，100% 兼容既有 `version: "0.1"` 卡片。

### 2.1 复杂度与算法标签徽章 (`meta.badges`)
```yaml
meta:
  slug: "sliding-window-trace"
  title: "滑动窗口最小子数组：单步执行追踪"
  badges:
    - text: "Time O(n)"
      tone: "success"
    - text: "Space O(1)"
      tone: "info"
    - text: "Two Pointers"
      tone: "accent"
```
- 排布于标题区（自动避让 `progress_badge`），所有 4 类卡片形态通用。

### 2.2 行级执行指针 (`cursor: Option<Anchor>`)
位于 `SingleCard`、`CodePane` 与 `SequenceStep`：
```yaml
cursor:
  match: "sum -= nums[left];"
```
- 与 `focus` 解耦：`focus` 可高亮整个 `while` 块，`cursor` 精准指向当前正在执行的那一行，在行号左侧独立预留的 `16px` 槽位中绘制纯矢量 `<polygon>` `▶` 指针。
- 在 `sequence` `magic-move` 过渡中，`Storyboard` 全局锁定执行指针槽位宽度，`▶` 沿 Y 轴丝滑滑移至下一步执行行，确保零水平抖动。

### 2.3 声明式数据结构面板 (`visual: Option<VisualPanel>`)
位于 `SingleCard` 与 `SequenceStep`（紧邻 `terminal` 停靠位，二者可共存或单独存在）：

| `kind` | 典型算法场景 | 核心字段与纯矢量表现 |
| :--- | :--- | :--- |
| `array` | 双指针、滑动窗口、二分、排序、前缀和 | 等宽单元格 + 可选下标 + 两遍绘制同下标防碰撞垂直堆叠指针箭头 + 区间括号/标签 + 变更脉冲/置灰 |
| `matrix` | 0/1 背包、编辑距离、路径 DP、网格 BFS | `rows` + 可选 `row_headers`/`col_headers` + `active` 目标格脉冲 + `sources` 依赖格淡色高亮与矢量箭头 |
| `stack` | 单调栈、括号匹配、DFS 模拟 | 右开口 U 框条带 + `TOP` 标识 + 栈顶变更脉冲 |
| `queue` | BFS 层序、滑动窗口最值双端队列 | 双轨通道条带 + `FRONT` / `BACK` 标识 + 队首/队尾变更脉冲 |
| `map` | 哈希表、频次统计、Two Sum、LRU 缓存 | 平齐分隔双段 `key │ value` 胶囊网格 + 命中/更新脉冲 |
| `list` | 链表反转、快慢指针判环、合并有序链表 | 圆角节点 + 矢量 `→` 箭头 + 同下标堆叠指针标签 + 可选 `null` 尾端 |

- **自适应停靠 (`placement: "auto" | "bottom" | "right"`)**：横屏宽画布且代码与紧凑图元并排不挤占可读性时自动 `right` 停靠；竖屏（`social-3x4`、`video-9x16`）、`a4-print`、`square` 或超宽数组自动回落 `bottom`。
- **跨步几何锁与 Magic Move 插值**：`Storyboard` 双遍锁定全分镜 `visual_side`（任一步需 `bottom` 则全局统一 `bottom`）与 `visual_min_height`，同名指针跨下标平滑滑移、区间括号伸缩、变更单元发射纯矢量脉冲环、不变量 `note` 错峰淡入淡出防重影。

### 2.4 新增确定性质检门禁（15 项全覆盖，均含红→绿反向验证测试）
- `VISUAL_OUT_OF_BOUNDS`：数组/链表指针、区间、高亮下标越界、`start > end`、矩阵行列越界或行长度不一致。
- `VISUAL_DENSITY_EXCEEDED`：数组超过 16 格、链表超过 10 节点、矩阵超过 8×10 或单元格字号低于可读下限。
- `ANCHOR_NOT_FOUND`：全面覆盖 `cursor`。
- `FORBIDDEN_TERM`：全面覆盖 `meta.badges`、`visual.title`/`note` 及所有 6 类数据结构文案。
- **20 套内置主题 × 5 色调 WCAG-AA 对比度数学校验**。

---

## 3. Pillar 2：零心算误差的 `trace.jsonl` 编译与 AI Agent 剧本

- **极简行式 JSON 协议**：1 条可选 `{"kind": "meta", ...}` + 1..N 条步进记录（含 1-based `line`、`vars`、`note`、`visual`），JSON 数字/布尔自动转字符串，`map.entries` 同时兼容数组与字典对象。
- **智能编译器 (`crates/codecard-core/src/trace.rs`)**：
  1. 相邻步 `vars` 自动 diff 为 `old -> new` `ValueLens`（附 `changed: true`）；
  2. 相邻步 6 类数据结构自动 diff 注入单元格 `changed: true` 与 `matrix.active`；
  3. 从 1-based `line` 自动合成经 `resolve_anchor` 往返校验的语义 `match` 锚点并绑定 `cursor` + `focus`；
  4. 支持 `--dedup` 连续去重、`--max-steps <N>` 关键帧采样与 `--with-cover` 封面步合成。
- **CLI & MCP 接口**：`codecard trace schema`（内置 Python/JS/Rust 10 行采集模板）、`codecard trace import` 及第 11 项 MCP 工具 `codecard_trace`。

---

## 4. Pillar 3：纯 Rust 单文件离线交互式 HTML 播放器与全端升级

- **`codecard-core::export::html_player`**（`--format html-player [--embed]`）：预渲染全部步骤几何锁定纯矢量 `BrowserClean` SVG，内嵌 `< 5 KB` 零 CDN / 零 `'unsafe-eval'` / 零未转义 `innerHTML` 原生控制条（上一步/下一步/播放暂停/循环/0.5×–2× 倍速/进度条点击/快捷键 `←`/`→`/`Space`/`Home`/`End`/`1`–`9`/`C`/`F`/一键复制当前步代码/暗亮主题自适应/`--embed` 博客 `<iframe>` 模式）。
- **Studio (`CodeCard.app`)**：Visual 面板新增复杂度徽章、`+ Cursor ▶` 指针设置、`Visual Dock` 图形化编辑、`Import Trace (.jsonl)`、一键导出交互式 `.html` 课件及新算法内置样例；保持原子 Undo/Redo、中英双语、0 `backdrop-filter`、100% SSR CSS 覆盖与 `0.0%` 空闲 CPU。
- **WASM Playground**：升级为支持分镜播放栏与一键下载离线 `.html` 课件的交互式算法沙盒，保持 `wasm-opt -Oz` 后 `< 4.0 MiB` 与零 `'unsafe-eval'`。
