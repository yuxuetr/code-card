# Spike 02：`.pptx` 占位框原位注入与并行视频出帧吞吐实测报告 (`S0.2`)

> 对应任务：`TODOs.md` -> `S0.2`
> 验证日期：2026-12-29
> 测试环境：macOS (arm64, 12 逻辑核), Rust `1.101.0`, `flate2 1.2.0` (`rust_backend`), `crc32fast 1.5`, `roxmltree 0.21.3`, `rayon 1.12.0`, `resvg 0.45.1`, `cosmic-text 0.19.0`, `LibreOffice Impress (soffice)`, `ffmpeg 9.1` / `ffprobe`

---

## 1. 实验目标与验收门禁

1. **纯 Rust 已有 `.pptx` 模板占位框原位注入门禁**：零外部 ZIP/Office 依赖（仅 `flate2` + `crc32fast` + `roxmltree`），从已有 `.pptx` 中扫描正文 `{{code:<slug>}}` 与 Alt-Text `descr="codecard:<slug>"` 两类占位框，按槽位真实 EMU 尺寸渲染 300 DPI 透明底 PNG 并等比居中替换为 `<p:pic>`，验证 ZIP/CRC-32/XML 结构完整且可在真实幻灯片引擎（LibreOffice Impress / PowerPoint / Keynote 兼容 ECMA-376）正常打开与渲染。
2. **并行视频出帧吞吐门禁**：基于 `rayon` + 共享 `Arc<usvg::fontdb::Database>` + `resvg 0.45`，验证 1080p 10 秒 @ 30fps（**300 帧**）Token Magic Move 透明动画渲染耗时 **`< 5s`**。
3. **零临时文件 `ffmpeg` Alpha 管道门禁**：直接通过 `stdin` 输送非预乘直通道（Straight）RGBA 裸帧至 `ffmpeg`，验证 ProRes 4444 `.mov` 与 WebM VP9 Alpha `.webm` 均被 `ffprobe` 识别出有效 Alpha 透明通道，且实机叠底渐变背景无黑边、无锯齿。

---

## 2. 实验一：纯 Rust `.pptx` 占位框原位注入验证

### 2.1 测试模板与双形态占位符覆盖

构建符合 ECMA-376 PresentationML 标准的双页 16:9 宽屏模板 `template.pptx`（`6.8 KB`，15 个 ZIP 条目）：
- **Slide 1（浅色商务页）**：左侧原生可编辑标题与要点列表；右侧虚线占位框 `<p:sp>` 内含正文占位符 `{{code:tokio-mutex}}`，精确槽位尺寸 `6.60 in × 5.30 in`（`6035040 × 4846320 EMU`，300 DPI 目标 `1980 × 1590 px`）。
- **Slide 2（深色演讲页）**：顶部原生标题；下方宽槽位 `<p:sp>` 通过 `<p:cNvPr id="5" name="CodeSlot" descr="codecard:auth-diff"/>` 声明语义槽位，精确尺寸 `11.83 in × 5.40 in`（`10820400 × 4937760 EMU`，300 DPI 目标 `3550 × 1620 px`）。

### 2.2 注入执行实测与结构校验

| 校验维度 | 实测结果 | 状态 |
| :--- | :--- | :---: |
| Slide 1 `{{code:tokio-mutex}}` 替换 | 渲染 `1980×1082 px` 300 DPI 透明 PNG（`320.3 KB`），按 contain 居中适配原 EMU 槽位，`rId=rId2` | PASS |
| Slide 2 `descr="codecard:auth-diff"` 替换 | 渲染 `3550×1233 px` 300 DPI 透明 PNG（`415.3 KB`），按 contain 居中适配原 EMU 槽位，`rId=rId2` | PASS |
| 端到端双卡渲染 + 注入 + 重打包耗时 | **`87.32 ms`**（输出 `injected.pptx` `742.9 KB`，共 17 个 ZIP 条目） | PASS |
| `[Content_Types].xml` 幂等性校验 | 自动追加 `<Default Extension="png" ContentType="image/png"/>`，二次调用严格幂等零重复 | PASS |
| 外部压缩归档校验（`unzip -t`） | 全部 17 个条目 CRC-32 与 DEFLATE/STORED 流检验 `No errors detected` | PASS |
| 真实 Office 渲染校验（`soffice --headless --convert-to pdf` + `pdftoppm` 视觉目检） | 两页顺利导出 220 KB PDF 及 `slide_preview-1.png` / `slide_preview-2.png`；原页标题/要点完好保留，卡片透明圆角、纯矢量软影、重点行聚光灯竖条与底部徽标清晰锐利、零拉伸变形 | PASS |

### 2.3 工程细节沉淀（固化至 `S1.6`）
1. **PNG 条目使用 PKZIP Method 0（STORED）**：PNG 本身已经过 DEFLATE 压缩，写入 `.pptx` 时对 `.png` 媒体采用 `Method 0` 可避免二次压缩 CPU 浪费且完全符合 ECMA-376 规范；XML/rels 维持 `Method 8 (DEFLATE)`。
2. **原地字节区间倒序替换保留未改内容**：使用 `roxmltree::Node::range()` 对同页多个占位 `<p:sp>` 按 `byte_start` **降序**替换，确保模板中所有未涉及的动画、母版、主题、字体、音视频二进制条目零损保留。
3. **目检暴露的布局提示**：Spike 中固定 `svg_w = 700` 未做自适应宽度计算，导致 Slide 1 首行末尾 `{` 贴近右边框；正式引擎 `S1.3` 必须按槽位宽高比自适应计算卡片宽/字号并过 `LINE_OVERFLOW` 门禁。

---

## 3. 实验二：`rayon` + `resvg` 1080p 300 帧并行出帧与 `ffmpeg` Alpha 管道

### 3.1 测试场景与时间轴（10.0 秒 @ 30fps = 300 帧，`1920×1080` 透明底）

- `0.0s – 3.5s`（帧 `0..105`）：Step 1 静止展示存在时序漏洞的 Rust `verify()`，红色聚光灯高亮 `sig == expected`。
- `3.5s – 4.5s`（帧 `105..135`）：Token 级 Magic Move 过渡——未改动行平滑下移 2 行、新增 `use subtle::ConstantTimeEq;` 与 `sig.ct_eq(expected)` 渐入、旧行渐出、窗口高度平滑展开、聚光灯高亮带沿三次缓动轨迹滑移并由红渐变至绿。
- `4.5s – 5.5s`（帧 `135..165`）：底部终端输出坞 `$ cargo test auth::constant_time → ✓ ok (0 timing leaks)` 滑入揭示。
- `5.5s – 10.0s`（帧 `165..300`）：Step 2 稳定停留。

### 3.2 纯 Rust 渲染吞吐与 `ffmpeg` 零临时文件编码耗时

| 管线环节 | 实测耗时 | 吞吐 / 产物规格 | 门禁对比 |
| :--- | ---: | :--- | :---: |
| **纯 Rust 全 300 帧从零并行渲染**（`rayon` 12 核 + `resvg` + `unpremultiply_rgba`） | **`0.442 s`** | **`1.47 ms/帧`**（`679.0 fps`） | 远优于 `< 5s` |
| **纯 Rust 静止帧去重渲染**（58 个唯一帧复用至 300 帧） | **`0.088 s`** | **`3406.6 effective fps`** | **56× 优于 `< 5s`** |
| `ffmpeg` stdin 管道 → **WebM VP9 Alpha (`.webm`)** | `1.898 s` | `0.33 MiB`（`yuv420p` + `alpha_mode=1`） | 含渲染总计 **`1.99–2.34 s`** |
| `ffmpeg` stdin 管道 → **H.264 (`.mp4`)** | `1.725 s` | `0.17 MiB`（`yuv420p`） | 含渲染总计 **`1.81–2.17 s`** |
| `ffmpeg` stdin 管道 → **ProRes 4444 Alpha (`.mov`)** | `4.675 s` | `73.19 MiB`（`yuva444p12le`） | 去重总计 **`4.76 s` < 5s** |

### 3.3 `ffprobe` Alpha 通道与实机叠底视觉校验

1. **像素级直通道验证**：帧 120 画布外角 `(0, 0)` 测得 `alpha = 0`（完全透明），卡片内部 `(960, 540)` 测得 `alpha = 255`（完全不透明）。
2. **`ffprobe` 流元数据校验**：
   - `magic_move_prores4444.mov`：`codec_name=prores`、`profile=4444`、`width=1920`、`height=1080`、`pix_fmt=yuva444p12le`、`r_frame_rate=30/1`、`nb_frames=300`、`duration=10.000000`。
   - `magic_move_vp9_alpha.webm`：`codec_name=vp9`、`width=1920`、`height=1080`、`r_frame_rate=30/1`、`TAG:alpha_mode=1`。
3. **无黑边叠底目检**：使用 `ffmpeg -filter_complex overlay` 将两份透明视频叠加至蓝粉渐变背景并抽帧目检（`composite_prores_f120.png`、`composite_vp9_f200.png`）。因输出至 `ffmpeg -pix_fmt rgba` 前对 `tiny_skia::Pixmap` 做了**显式反预乘（`unpremultiply_rgba`）**，卡片圆角边缘与 3 层半透明矢量软影过渡丝滑，**0 黑边、0 暗晕、文字边缘 100% 锐利**。

---

## 4. 关键工程结论（固化至 Stage 1 & Stage 2）

1. **`.pptx` 原位注入方案可行且零外部依赖**：纯 Rust `crc32fast + flate2 + roxmltree` 实现读写与原位替换仅 ~200 行核心代码，87 ms 完成双页 300 DPI 注入，直接进入 `S1.6`。
2. **视频引擎两条架构铁律**：
   - **必须保留纯矢量多层软影 + 共享 `Arc<usvg::fontdb::Database>`**：使 1080p 单帧并行均摊耗时压至 **`1.47 ms/帧`**（若用 `<feDropShadow>` 将退化 10 倍以上）。
   - **必须实现静止停留帧哈希去重 + 反预乘直通道 RGBA**：演讲/教程视频中 70%–85% 为静态停留帧，去重使纯 Rust 渲染降至 **88 ms**；反预乘 `unpremultiply_rgba` 彻底消除 ProRes 4444 / WebM VP9 Alpha 的透明边缘暗边。
   - **零临时文件流式架构**：Stage 2 生产实现将按批次（如每 16 帧一 batch 并行渲染后立即顺序写入 `ffmpeg` stdin），使 300 帧 1080p 内存峰值从 `~2.4 GB` 压降至 **`< 150 MB`**，同时支持 4K / 长时长视频。
3. **门禁结论**：**PASS**（`.pptx` `unzip -t` 与 LibreOffice Impress 双验通过；1080p 300 帧渲染 `0.442 s` / 去重 `0.088 s` 远优于 `< 5s`；ProRes 4444 与 VP9 Alpha 均经 `ffprobe` 及渐变背景实机叠底无黑边验证）。
