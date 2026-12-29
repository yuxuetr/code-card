# Spike 01：语法高亮、等宽中英字体与纯 SVG 渲染一致性实测报告 (`S0.1`)

> 对应任务：`TODOs.md` -> `S0.1`
> 验证日期：2026-12-29
> 测试环境：macOS (arm64), Rust `1.101.0`, `syntect 5.3.0` (`regex-fancy`), `two-face 0.4.5` (`syntect-fancy`), `cosmic-text 0.19.0`, `resvg 0.45.1` (`usvg 0.45.1`), `svg2pdf 0.13.0`, 原生 `WebKit.WKWebView`, `hb-subset 15.2.0`

---

## 1. 实验目标与验收门禁

1. **纯 Rust 语法高亮与 WASM 门禁**：验证 `syntect`（禁用默认 `onig` C 绑定，仅启用 `regex-fancy`）+ `two-face`（`syntect-fancy`）覆盖 Rust / TS / TSX / Python / Go / SQL / Bash / Diff 8 门核心语言，确认 `Cargo.lock` **0 个 `onig*` 依赖**，且 `wasm32-unknown-unknown` 编译一次全绿。
2. **中英等宽字体 A/B 选型与包体积门禁**：量化对比 `JetBrains Mono + Noto Sans SC` vs `Maple Mono CN`（全量 GB2312 子集与混合子集）在 `cosmic-text 0.19` + `resvg 0.45` + `svg2pdf 0.13` + macOS `WKWebView` 下的 2:1 对齐度、连字、缺字形、渲染耗时与包体积。
3. **双模式纯 SVG 零 `<foreignObject>` 一致性门禁**：验证 `BrowserClean` 与 `UsvgExact` 模式在 `usvg` 与 `WKWebView` 下偏差均 **`< 4px`** 且 **0 裁切**。
4. **PDF 纯矢量阴影降级验证**：实测 `<feDropShadow>` 与纯矢量多层软影在 `svg2pdf 0.13` 中的图像光栅化行为及对 PNG 渲染耗时的影响。

---

## 2. 实验一：`syntect (regex-fancy)` + `two-face (syntect-fancy)` 覆盖度与性能

### 2.1 纯 Rust 依赖配置与 WASM 编译验证

```toml
syntect = { version = "5.3", default-features = false, features = ["parsing", "dump-load", "regex-fancy"] }
two-face = { version = "0.4.5", default-features = false, features = ["syntect-fancy"] }
```

- **依赖审计**：`grep -E 'name = "onig' Cargo.lock` 返回 **0 命中**（完全零 C 工具链依赖，底层正则为纯 Rust `fancy-regex 0.16.2`）。
- **WASM 验证**：`cargo check --lib --target wasm32-unknown-unknown` **5.61 s 一次全绿**（含 `syntect` + `two-face` + `cosmic-text 0.19`）。
- **词法集规模与加载耗时**：`two_face::syntax::extra_newlines()` 内含 **199 种语法定义**（内嵌压缩资产约 900 KiB），冷反序列化仅 **3.31 ms**。

### 2.2 八大目标语言 + 常用扩展语言实测结果

| 语言输入 | 命中语法 (`SyntaxReference::name`) | Token 数 | 区分语义色数 | 冷启动首帧耗时 | 热复用耗时 | 状态 |
| :--- | :--- | ---: | ---: | ---: | ---: | :---: |
| `rust` | `Rust` | 83 | 7 | 20.96 ms | **0.74 ms** | PASS |
| `ts` | `TypeScript` | 107 | 7 | 189.34 ms | **2.28 ms** | PASS |
| `tsx` | `TypeScriptReact` | 85 | 7 | 226.75 ms | **1.49 ms** | PASS |
| `python` | `Python` | 52 | 8 | 19.66 ms | **0.54 ms** | PASS |
| `go` | `Go` | 76 | 7 | 11.57 ms | **0.43 ms** | PASS |
| `sql` | `SQL` | 35 | 5 | 17.54 ms | **0.25 ms** | PASS |
| `bash` | `Bourne Again Shell (bash)` | 19 | 6 | 19.53 ms | **0.17 ms** | PASS |
| `diff` | `Diff` | 17 | 4 | 0.71 ms | **0.03 ms** | PASS |

- **扩展语言复核**：`toml` (`TOML`)、`yaml` (`YAML`)、`json` (`JSON`)、`dockerfile` (`Dockerfile`)、`cpp` (`C++`)、`java` (`Java`) 全部 100% 命中真实词法，无一退化为 Plain Text。
- **架构启示**：`TypeScript`/`TypeScriptReact` 首次调用约 190–227 ms 为 `syntect` 惰性编译复杂 TextMate 正则自动机的开销，热复用即降至 **1.5–2.3 ms**。因此 `codecard-core::Engine` 在 CLI 批量渲染、`watch`、MCP Server 及 Stage 2 视频出帧中必须**全局/实例级复用单个 `SyntaxSet`（`OnceLock`）**。

---

## 3. 实验二：等宽中英字体三方案对比（`JetBrains Mono + Noto Sans SC` vs `Maple Mono CN`）

### 3.1 候选字体组合与裁剪体积（SIL OFL 1.1）

使用 `hb-subset 15.2.0` 对 `Maple Mono CN v7.9`（原始单字重 17.7–18.4 MiB，三字重合计 53.85 MiB）按 GB2312 全量汉字 + ASCII + 全角标点 + 常用技术符号（`①..⑳`/`✓`/`✗`/`⚠`/`→` 等共 8,576 码位，保留 `*` 全部连字 OpenType 特性）裁剪后实测三组方案：

| 方案代号 | 字体文件构成 | 文件数 | 总内嵌体积 | 10 汉字 / 20 ASCII 比值 |
| :--- | :--- | :---: | ---: | :---: |
| **`jb_noto`** | `JetBrainsMono-{Regular,Bold,Italic}.ttf` (`808 KiB`) + `NotoSansSC-{Regular,Bold}.otf` (`3.80 MiB`, GB2312 子集) + `Inter-{Regular,Bold}.ttf` (`813 KiB`) | 7 | **5.33 MiB** | `0.8333` (`160.00` vs `192.00 px`) |
| **`maple_cn_sub`** | `MapleMono-CN-{Regular,Bold,Italic}.ttf` (`15.52 MiB`, 全三字重 GB2312 子集) + `Inter-{Regular,Bold}.ttf` (`813 KiB`) | 5 | 16.31 MiB | **1.0000** (`192.00` vs `192.00 px`) |
| **`maple_cn_hybrid`** | `MapleMono-CN-Regular.ttf` (`5.11 MiB`, GB2312) + `MapleMono-CN-{Bold,Italic}-LatinOnly.ttf` (`384 KiB`) + `NotoSansSC-Bold.otf` (`1.87 MiB`) + `Inter-{Regular,Bold}.ttf` (`813 KiB`) | 6 | 8.17 MiB | **1.0000** (`192.00` vs `192.00 px`) |

### 3.2 13 行压力语料跨端对齐精度实测（`font_size = 16px`）

测试语料覆盖 Rust/TS/TSX/Python/Go/SQL/Diff 语法高亮、编程连字（`->`, `!=`, `<=`, `>=`, `==`, `=>`, `<-`）、中文斜体注释、中文字符串、20 ASCII vs 10 CJK 等宽对比、圆圈步骤编号（`① ② ✓ ✗ ⚠`）及 Emoji 压力行（`// 🚀 Deploy ready ✅ ⚠️`）：

| 指标（不含刻意缺字形的 `L13-EMOJI`） | `jb_noto` | `maple_cn_sub` | `maple_cn_hybrid` |
| :--- | ---: | ---: | ---: |
| `usvg` 朴素单 `<text>` 最大偏差 | **`-134.90 px`**（严重塌缩） | `0.00 px` | `-34.87 px` |
| **`usvg` `UsvgExact` 修复后最大偏差** | **`0.00 px`** | **`0.00 px`** | **`0.00 px`** |
| **`WKWebView` `BrowserClean` 最大偏差** | **`0.02 px`** | **`0.02 px`** | **`-35.19 px`（FAIL）** |
| `cosmic-text` 13 行 shaping 耗时 | `2.54 ms` | `0.93 ms` | `0.93 ms` |
| 2× PNG 目检结果（连字/粗体/斜体/符号） | 全部锐利，`① ②` 风格统一 | 全部锐利，严格 2:1 对齐 | 中文斜体注释在 `WKWebView` 回退系统 `PingFang SC` 致宽度失配 |

#### `jb_noto` 逐行明细节选

| LineID | 测试重点 | `cosmic_w` (px) | `usvg` 朴素 Δ | **`usvg` `UsvgExact` Δ** | **`WKWebView` Δ** | 缺失字形检测 |
| :--- | :--- | ---: | ---: | ---: | ---: | :--- |
| `L01` | Rust 粗体关键字 + `->` 连字 | 556.80 | +0.00 | **+0.00** | **+0.01** | `[]` |
| `L02` | 中文斜体注释 | 320.00 | -58.13 | **+0.00** | **+0.00** | `[]` |
| `L03` | 密集连字 `!=` `<=` `==` `..=` `=>` | 614.40 | -0.00 | **-0.00** | **+0.01** | `[]` |
| `L05` | TSX 组件 + 中文属性串 | 572.80 | -134.90 | **+0.00** | **+0.01** | `[]` |
| `L08` | SQL 关键字 + 中文别名 + `>=` | 630.40 | -94.66 | **+0.00** | **+0.01** | `[]` |
| `L10-ASCII20` | 20 列等宽 ASCII 基准 | 192.00 | +0.00 | **+0.00** | **+0.02** | `[]` |
| `L11-CJK10` | 10 列中文字符基准 | 160.00 | +0.00 | **+0.00** | **+0.00** | `[]` |
| `L12-SYMBOLS` | `① ② ✓ ✗ ⚠` 符号集 | 528.00 | +0.00 | **+0.00** | **+0.02** | `[]` |
| `L13-EMOJI` | `// 🚀 Deploy ready ✅ ⚠️` | 201.60 | **PANIC!** | +9.60 | +35.21 | **`['🚀', '✅']`** |

---

## 4. 实验暴露的 4 项关键底层坑点与工程根治策略

### 坑点 1：`usvg 0.45.1` 在朴素多 `<tspan>` 遇到 Emoji 变体选择符时直接 Panic
- **实测现象**：当朴素 SVG（单个 `<text>` 内含多个无 `x` 的 `<tspan>`，且前后字重/斜体切换）渲染 `L13-EMOJI`（含 `⚠️` = `U+26A0 U+FE0F`）时，**三组字体全部在 `usvg-0.45.1/src/text/layout.rs:923` 触发 Panic**（`removal index (is 21) should be < len (is 21)`）。
- **根因**：`usvg` 合并同一 `TextChunk` 下不同字体的多 `<tspan>` 字形数组时，对 `cluster_len > prev_cluster_len` 越界执行 `glyphs.remove(idx + 1)`。
- **根治**：`TextRenderMode::UsvgExact` 为每个 `(font_family, color, weight, style)` 切分后的 `<tspan>` 写入精确 `x` 坐标，使 `usvg` 将其视为独立 `TextChunk`，彻底绕过该分支——**三组字体在 `UsvgExact` 下 0 Panic，且同时根治 `-134.90 px` 的中英混排宽度塌缩**。

### 坑点 2：彩色 Emoji 与变体选择符 `U+FE0F` 导致豆腐块（`▯`）及重复绘制（`⚠⚠`）
- **实测现象**：2× PNG 目检发现 `🚀`/`✅` 命中 `glyph_id == 0`（`cosmic-text` 精确检出 `missing=['🚀', '✅']`），而 `⚠️`（`U+26A0 + U+FE0F`）因 `usvg` 将变体选择符单独再次 shape，在 PNG 上渲染出两个并排的 `⚠⚠`。
- **根治**：
  1. `codecard-core::lint` 的 `MISSING_GLYPH` 门禁同时检出 `glyph_id == 0` 的缺字形字符与彩色 Emoji / `U+FE0F`（`VS16`），引导 AI 改用内置字体完整支持的矢量符号（`✓`/`✗`/`⚠`/`①`/`②`/`→`）或通过 `--font-dir` 挂载自定义字体；
  2. 渲染管线在喂入 `UsvgExact` 前自动剥离紧跟在文本符号后的 `U+FE0F` / `U+FE0E` 变体选择符，杜绝 `⚠⚠` 重影。

### 坑点 3：`maple_cn_hybrid` 在 `WKWebView` 触发 `-35.19 px` 宽度漂移
- **实测现象**：若只给 Regular 保留汉字而 Bold/Italic 裁剪为 Latin-only，在 `WKWebView` 下渲染 `<tspan font-family="'Maple Mono CN'" font-style="italic">` 的中文注释时，WebKit 匹配到 Italic 字面后因缺汉字而直接回退系统 `PingFang SC`（字宽 16px），与 `cosmic-text` 回退至 `MapleMono-CN-Regular`（字宽 19.2px）产生 `-35.19 px` 偏差。
- **结论**：**否决 `maple_cn_hybrid`**。任一字族在内置捆绑时，若启用 CJK 覆盖则必须保证同族各权重/斜体语义一致，或将 CJK 与拉丁等宽解耦为显式独立字族（如 `JetBrains Mono` + `Noto Sans SC`）。

### 坑点 4：`usvg 0.45.1` 不支持 `font-variant-ligatures: none`，且 `<feDropShadow>` 拖慢 PNG 10 倍并破坏 PDF 纯矢量性
- **PDF 阴影实测**：
  - 含 `<feDropShadow stdDeviation="12"/>`：`svg2pdf 0.13` 产出 **2 个光栅 `/Subtype /Image` XObject**（PDF 体积 59.7–75.5 KB），且 `resvg` 2× PNG 耗时飙升至 **121–129 ms**（高斯模糊占 > 88% 耗时）！
  - 纯矢量多层软影降级：`svg2pdf 0.13` 产出 **0 个 `/Subtype /Image` XObject**（100% 纯矢量，45.4 KB，耗时 **7.99 ms**），且 `resvg` 2× PNG 骤降至 **11.93 ms**（**提速 10.8×**）！
- **连字开关方案**：阅读 `usvg-0.45.1/src/text/layout.rs:1390` 确认 `usvg` 未暴露 `calt=0`/`liga=0` 开关。因此：
  - `theme.ligatures: true`（默认）：`BrowserClean` 与 `UsvgExact` 均自然启用编程连字，实测 `0.00 px` 偏差；
  - `theme.ligatures: false`：`BrowserClean` 添加 `font-variant-ligatures="none"`，`UsvgExact` 将相邻操作符字符拆为独立 `<tspan x="...">`（0 额外字体体积、无隐形 ZWNJ 污染 PDF 复制、100% 禁连字）。

---

## 5. 端到端性能汇总与最终选型决策（固化至 Stage 1）

### 5.1 Release 单卡三格式端到端耗时（`880×427` 画布，13 行多语言语料）

| 管线阶段 | `jb_noto`（纯矢量软影） | `jb_noto`（`<feDropShadow>`） | `maple_cn_sub`（纯矢量软影） |
| :--- | ---: | ---: | ---: |
| `syntect + two-face` 热高亮 | ~0.74 ms | ~0.74 ms | ~0.74 ms |
| `cosmic-text 0.19` shaping | 2.54 ms | 2.54 ms | 0.93 ms |
| `usvg 0.45.1` 解析与矢量化 | 6.27 ms | 6.27 ms | 6.89 ms |
| `resvg 0.45.1` 2× PNG 光栅化 | **11.93 ms** (385.5 KB) | 128.96 ms (426.4 KB) | 13.38 ms (391.8 KB) |
| `svg2pdf 0.13.0` 矢量 PDF | **7.99 ms** (45.4 KB, 0 img) | *(59.7 KB, 2 img)* | 9.50 ms (61.2 KB, 0 img) |
| **三格式全产出合计** | **29.47 ms** | 146.50 ms | **31.44 ms** |

### 5.2 冻结技术决策

1. **语法高亮栈锁定**：`syntect 5.3`（`default-features = false`, `parsing` + `dump-load` + `regex-fancy`）+ `two-face 0.4.5`（`default-features = false`, `syntect-fancy`）；0 C 依赖，全量 199 语言，原生兼容 `wasm32-unknown-unknown`。
2. **默认内置字体组合锁定为 `jb_noto`（`5.33 MiB`，SIL OFL 1.1）**：
   - `JetBrainsMono-{Regular,Bold,Italic}.ttf` + `NotoSansSC-{Regular,Bold}.otf`（GB2312 + 符号子集）+ `Inter-{Regular,Bold}.ttf`；
   - **理由**：比 `maple_cn_sub`（`16.31 MiB`）瘦身 **11 MiB**（确保单文件 CLI 控制在 ~14–16 MiB），`usvg` **0.00 px**、`WKWebView` **0.02 px**，`① ② ✓ ✗ ⚠` 视觉最协调；
   - **同时支持 `Maple Mono CN` 作为首等外部字体包**：用户通过 `--font-dir` 挂载 `MapleMono-CN-{Regular,Bold,Italic}.ttf` 时，自动获得严格 `1.0000` (2:1) 中英等宽对齐且同样保持 `usvg 0.00 px / WKWebView 0.02 px`。
3. **默认阴影策略锁定为纯矢量多层软影（`shadow: "layered"`）**：保证 PDF 0 光栅图、单卡 2× PNG 仅 **11.9 ms**（为 Stage 2 300 帧视频 `< 5s` 奠定关键基础）；仅在用户显式开启 `shadow: "blur"` 且导出目标为 SVG/PNG 时才发射 `<feDropShadow>`，PDF 导出强制自动降级为纯矢量软影。
4. **门禁结论**：**PASS**（8/8 语言 100% 命中，0 `onig` 依赖，`wasm32` 绿灯，`usvg` 0.00 px、`WKWebView` 0.02 px 远优于 `< 4px` 门禁，三格式端到端 **29.47 ms** 远优于 `< 50ms` 门禁）。
