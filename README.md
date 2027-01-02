# CodeCard (`v1.0.1`)

**AI-Native Declarative Code Card & Code Animation Engine (Pure Rust · Stable IR `v1.0`)**

> 解决 AI 生成技术 PPT、技术 PDF 与技术视频时，代码卡片“不生成、画错字、乱换行、缺字体、静动态割裂”的工程痛点。
>
> **在线零安装试玩（`2.84 MiB` 瘦身纯 Rust WASM 沙盒）**：[CodeCard Online Playground](https://codecard-rs.github.io/codecard/) · [交互式算法课件展示廊](https://codecard-rs.github.io/codecard/showcase/)（支持 24 项严格 IR 实时校验与一键 `Safe --fix`、`trace.jsonl` 浏览器直编、2× PNG / Animated SVG / 亮暗双主题离线 `.html` 课件导出与 URL 压缩分享）

---

## 核心理念

不要让概率型图像/视频大模型去“画”代码像素。**CodeCard** 采用“**AI 产出声明式语义 IR，纯 Rust 引擎做 100% 确定性渲染与注入**”的架构：

- **统一声明式 IR（`.codecard.yaml` / `.codecard.json` / `.codecard`）**：一份真相源覆盖单卡（`single`）、对比卡（`split`）、差异卡（`diff`）与多步分镜演进（`sequence`）；内置代码子串**语义锚点**防 AI 数错行，内置单行/多行/多组非连续重点行着重提示（`spotlight` / `band` / `box` / `popout` + `context_lines` 自动折叠 + Token 标注 + `values` 执行追踪气泡 + **`meta.badges` 复杂度徽章 + `cursor` 纯矢量 `▶` 执行指针 + `visual` 8 类数据结构纯矢量面板（`array`/`matrix`/`stack`/`queue`/`map`/`list`/`tree`/`graph`）** + `cover` 排版封面步 + `progress_badge` 连载页码 + `chrome: "tabs"` 多文件 IDE 标签栏 + `meta.watermark` 创作者署名角标），支持 **20 套 WCAG-AA 内置主题**与 **10 套纯矢量渐变壁纸**（及自定义角度/色标线性渐变）。
- **零 `<foreignObject>` 纯 Rust 像素级渲染**：`syntect (regex-fancy)` + `two-face`（CLI/Studio 全量 199 门语法 + ANSI 终端解析；WASM 精简 38 门高频纯 Rust 语法包，体积仅 `2.84 MiB`）+ `cosmic-text 0.19` + 内置 7 份 SIL OFL 1.1 字体（`JetBrains Mono` + `Inter` + `Noto Sans SC`，支持 `--font-dir` 外挂 `Maple Mono CN`），零 C 工具链依赖、零外部动态库依赖，精准输出：
  - **SVG / 高清透明 PNG**（`resvg 0.45`，含 `social-3x4` 1080×1440 社媒连载组图）
  - **单文件离线交互式 HTML 算法课件**（`--format html-player [--embed]`，预渲染亮/暗双极性几何锁定 `BrowserClean` SVG + `< 5 KB` 零 CDN / 零 `'unsafe-eval'` / 零 `innerHTML` 控制器，支持**运行时亮/暗主题一键切换 (`T`)、步间轻量 CSS 平滑过渡、点击代码行直接跳步**、播放/倍速/进度条/键盘快捷键/复制代码/博客 `<iframe>` 嵌入）
  - **0 光栅纯矢量 PDF（含 `sequence` 单步与多页讲义合并）& 已有 PDF 留白坐标无损矢量叠图**（`svg2pdf 0.13` + `lopdf 0.34`，标准 PDF Form XObject）
  - **16:9 原生 PPTX 幻灯片 & 已有 `.pptx` 母版双引擎原位注入**（`codecard pptx scan` / `inject`，支持 `{{code:<slug>}}` + `SpecDraw` `{{diagram:<slug>}}` + `{{asset:<slug>}}` 联合注入，`sequence` 自动一步一页跨步零抖动对齐）
  - **AI 视频辅助透明通道代码动画与零 `ffmpeg` 轻量动图**（Token 级 Magic Move + 聚光灯滑移 + `▶` 执行指针与同名数组/链表/树/图指针平滑滑移 + 二叉堆父子节点双向弧线值交换飞行 + Dijkstra 边松弛与距离脉冲 + 区间伸缩 + 变更脉冲环 + 16:9/9:16 矢量推镜头相机 + UTF-8 打字机 + **`step.narration` 旁白驱动自动节奏 / `--emit-srt` / `--emit-tts-manifest` / `--tts-cmd` 外部配音混流** + SRT/TTS 时间戳绑定 + 合成敲击音效 `--sfx` + 纯矢量烧录字幕 `--burn-subtitles` + 零 `ffmpeg` 纯 Rust Animated SVG / 透明 APNG + `rayon` 并行 ProRes 4444 / WebM VP9 Alpha / PNG 序列 + `codecard video composite` `SpecDraw` 分屏/画中画/混音合成）
- **24 项严格 AI 防错 IR 验证器 + 多语言零侵入轨迹录制 + 跨文件 Git 故事板**：单文件 CLI + **11 工具** stdio MCP Server（含 **`codecard validate --recursive --strict --verify-render --source-root <dir> --explain <CODE>`** 24 项红→绿门禁与无损 `--fix`，拦截 `DUPLICATE_KEY`/`IR_SYNTAX_HYGIENE`/`AMBIGUOUS_ANCHOR`/`PLACEHOLDER_CONTENT`/`DEAD_FIELD`/`REDUNDANT_STEP`/`RENDER_INVARIANT_VIOLATION`/`SOURCE_MISMATCH`；**`codecard trace record`** 零侵入多语言录制——Python `sys.settrace`、Node.js JS/TS 零端口 V8 `inspector` 与 Go/Rust/C++ 通用标准 stdio DAP `--dap-cmd`；**`codecard from-file . --git HEAD~1..HEAD --multi-file`** 跨文件 Git PR 故事板；`codecard fmt --upgrade-ir` 按需升级 IR `0.1` → `1.0`；`include_png_preview`/`include_keyframe_preview` 多模态自检、`codecard_pdf`、`codecard_md` 与 **14 套**零告警 `init` 模板）+ 开源 AI Agent Skill（[skills/codecard/](skills/codecard/)，默认启用 `--strict --verify-render` Hook）。
- **完整生态出口**：Dioxus 0.7 + `dioxus-shadcn` 原生桌面应用（`CodeCard.app`，Visual/IR 双模式编辑器、**完整 24 门禁实时审计 + 预解析一键 `Auto-Fix` + `meta.allow_placeholders` 开关**、**`sequence` 旁白脚本可视化编辑 / 实时时长估算 / 一键按旁白排时 / 纯 Rust `.srt` & TTS 清单导出**、纯 Rust 语法高亮代码编辑器与粘性行号、重点行显式起止行号、**顶栏「导入 Git」跨文件故事板/单文件 Diff 弹窗**、复杂度徽章 / `+ 指针 ▶` / 8 类数据结构面板含树与图可视化编辑 / `.jsonl` 轨迹导入 / 离线交互 HTML 课件一键导出、社媒封面/执行追踪气泡/多文件 IDE Tab、中英文双语界面与偏好设置弹窗 `⌘,`、序列实时播放、后台异步导出、Finder 双击/拖放、60fps 零逐帧 IPC、空闲 CPU `0.0%`、macOS 纯 PNG 剪贴板）、`codecard md --write/--check` 多格式（`svg`/`png`/`svg-anim`/`apng`/`html-player`）与亮暗双主题 `<picture>` 增量管线、`notify` 零轮询 `codecard watch`，以及严格 `< 3.00 MiB` 零 `'unsafe-eval'` 浏览器 WASM 在线沙盒（含 24 项严格实时校验与一键 `Safe --fix` 面板、`trace.jsonl` 直编、2× PNG / Animated SVG / 双主题离线 `.html` 导出与 URL 分享，自动部署至 GitHub Pages）。

---

## 展示集（纯矢量零 `<foreignObject>` SVG 实机直出）

| PPT 16:9 多组重点行 Spotlight + 终端坞 | PDF 印刷亮色双栏对比（0 光栅矢量） |
| :---: | :---: |
| ![PPT Tokio Mutex](docs/showcase/ppt-tokio-mutex.svg) | ![PDF Split Comparison](docs/showcase/pdf-lock-comparison.svg) |

| 词级 LCS Diff 差异卡 | Dracula + Sunset 纯矢量渐变壁纸与署名角标（0 光栅 PDF） |
| :---: | :---: |
| ![Diff Auth Constant-Time](docs/showcase/diff-auth-constant-time.svg) | ![Social Gradient Dracula](docs/showcase/social-gradient-dracula.svg) |

| 多步分镜演进 Step 2（同源生成 PPTX 与 1080p Alpha 视频） | 零 JS 纯 CSS 动画 SVG（免 `ffmpeg` 嵌入 README/博客） |
| :---: | :---: |
| ![Video Sequence Step 2](docs/showcase/auth-refactor-video-step-02.svg) | ![Animated SVG](docs/showcase/auth-refactor-animated.svg) |

| 算法讲解 · 滑动窗口数组 + `▶` 执行指针 | 算法讲解 · 二分查找堆叠指针（附[离线交互课件](docs/showcase/binary-search-interactive.html)） |
| :---: | :---: |
| ![Algorithm Sliding Window](docs/showcase/algorithm-sliding-window.svg) | ![Algorithm Binary Search](docs/showcase/algorithm-binary-search.svg) |

| 算法讲解 · 0/1 背包二维 DP 状态表与转移箭头 | 算法讲解 · 单调栈双图元联动（Array + Stack） |
| :---: | :---: |
| ![Algorithm DP Knapsack](docs/showcase/algorithm-dp-knapsack.svg) | ![Algorithm Monotonic Stack](docs/showcase/algorithm-monotonic-stack.svg) |

| 算法讲解 · 二叉最小堆层序树与值交换（附[离线交互课件](docs/showcase/binary-heap-interactive.html)） | 算法讲解 · Dijkstra 带权有向图边松弛（附[离线交互课件](docs/showcase/dijkstra-interactive.html)） |
| :---: | :---: |
| ![Algorithm Binary Heap](docs/showcase/algorithm-binary-heap.svg) | ![Algorithm Dijkstra](docs/showcase/algorithm-dijkstra.svg) |

| 多文件 IDE 标签栏跨语言演进（Rust → TS） | 3:4 社媒连载排版封面与页码进度徽章 |
| :---: | :---: |
| ![Multi-Tab Fullstack](docs/showcase/multi-tab-fullstack.svg) | ![Social 3x4 Cover](docs/showcase/social-carousel-cover.svg) |

| AI Prompt 前后工程对比 | 生产故障 ANSI 日志聚焦排查 |
| :---: | :---: |
| ![Prompt Compare](docs/showcase/prompt-compare.svg) | ![Log Triage](docs/showcase/log-triage.svg) |

> 本地一键复现全部 SVG + 300 DPI `.pptx` + 0 光栅矢量 `.pdf` + 1080p WebM VP9 Alpha `.webm` 展示包与 `SHA256SUMS`：
> ```bash
> ./scripts/build-showcase.sh
> ```

---

## 安装方式

### 1. 一键脚本安装（macOS / Linux，强制校验 `SHA256SUMS`）
```sh
curl -fsSL https://raw.githubusercontent.com/codecard-rs/codecard/main/scripts/install.sh | sh
```

### 2. Homebrew / Tap（Formula 见 [packaging/homebrew/codecard.rb](packaging/homebrew/codecard.rb)）
```bash
# 通过官方 Homebrew Tap 安装 CLI（含内置 AI Agent Skill）
brew install codecard-rs/tap/codecard

# 通过官方 Homebrew Tap 安装 macOS 桌面端 CodeCard.app（Apple Silicon 签名公证 DMG）
brew install --cask codecard-rs/tap/codecard

# 或从本地仓库直接安装并验证
brew install --formula packaging/homebrew/codecard.rb
ruby -c packaging/homebrew/codecard.rb && brew test codecard
```
> 每次 GitHub Release 发布后，流水线通过 [scripts/render-homebrew-formula.sh](scripts/render-homebrew-formula.sh) 自动解析 `SHA256SUMS` 四平台哈希（`aarch64/x86_64` × `macOS/Linux`）及 macOS DMG 哈希并校验 `ruby -c`，同步 `Formula/codecard.rb` 与 `Casks/codecard.rb` 至 `codecard-rs/homebrew-tap`，同时把 `skills/codecard/` 安装至 `pkgshare/skill-codecard`。

### 3. crates.io / `cargo-binstall` / 源码编译（Rust 1.89+，零 C 工具链）
```bash
# 预编译二进制极速安装（[package.metadata.binstall] 与 Release .tar.gz/.zip 资产严格对齐）
cargo binstall codecard-cli

# 或通过 crates.io / 源码安装单文件 CLI（亦可在 Rust 项目中直接依赖 `codecard-core`）
cargo install codecard-cli
cargo build --release -p codecard-studio   # 可选桌面端（macOS 预签名公证 .dmg 见 Releases）
```

---

## 全流程快速开始

```bash
# 0. 查看本机等宽字体，或将偏好字体（如 Monaco）设为全局默认
codecard fonts list
codecard fonts set Monaco
# 或单次覆盖 / 加载任意 .ttf/.otf/.ttc 文件：
codecard --font "Monaco" render fixtures/ppt-tokio-mutex.codecard.yaml -o ./out --strict
codecard --font-file /path/to/MyMono.ttf --font "MyMono" render card.codecard.yaml -o ./out

# 1. 从真实源码、Git 提交历史或跨文件 PR 直接提取 IR（杜绝 AI 手抄误差）
codecard from-file src/worker.rs --lines 18..=28 --focus "guard.snapshot()" -o card.codecard.yaml
codecard from-file src/auth.rs --git HEAD~1..HEAD -o diff.codecard.yaml
codecard from-file src/auth.rs --git HEAD~3..HEAD --sequence --preset video-16x9 -o history.codecard.yaml
codecard from-file . --git HEAD~1..HEAD --multi-file --max-steps 6 -o pr-storyboard.codecard.yaml

# 2. 零侵入录制真实 Python 算法（不改源码一行）或导入 trace.jsonl 零心算误差编译
codecard trace record algo.py --fn binary_search --args '[[1,3,5,7,9,11], 7]' --watch lo,mid,hi --visual 'array:nums(lo,mid,hi)' -o bsearch.codecard.yaml
codecard trace schema
codecard trace import algo.trace.jsonl --source bsearch.py --dedup -o bsearch.codecard.yaml

# 3. 或生成 14 套零告警起始模板（含 algorithm-binary-heap | algorithm-dijkstra | algorithm-binary-search | algorithm-dp-knapsack | algorithm-monotonic-stack | social-carousel | multi-tab-flow 等）
codecard init algorithm-binary-heap --slug heap -o heap.codecard.yaml

# 4. 严格校验 24 项确定性 AI 防错门禁（支持目录递归、纯矢量渲染不变量审计、源码真值核验、--fix 无损自愈与 --explain 诊断说明）
codecard validate fixtures/ --recursive --strict --verify-render --json
codecard validate bsearch.codecard.yaml --strict --verify-render --source-root . --json
codecard validate --explain AMBIGUOUS_ANCHOR

# 5. 一键导出 SVG / 2× 透明 PNG / 0 光栅矢量 PDF / 16:9 PPTX / 亮暗双主题离线交互 HTML 课件（--embed 适配博客 iframe）
codecard render bsearch.codecard.yaml --format svg,png,pdf,pptx,html-player --scale 2.0 -o ./out --strict
codecard render bsearch.codecard.yaml --format html-player --embed -o ./out/bsearch-embed.html --strict

# 6. 扫描并向已有 .pptx 模板原位注入 300 DPI 代码卡片（支持联合 SpecDraw {{diagram:slug}} 与通用 {{asset:slug}}）
codecard pptx scan deck.pptx --json
codecard pptx inject deck.pptx card.codecard.yaml --specdraw arch.specdraw.yaml -o deck-filled.pptx --scale 3.0

# 7. 已有 PDF 指定页码与留白坐标无损矢量叠图（0 光栅 Form XObject）
codecard pdf info report.pdf
codecard pdf overlay report.pdf card.codecard.yaml --page 1 --x 48 --y 100 --width 499 -o report-with-code.pdf

# 8. 渲染 1080p 透明通道代码动画 / 零 ffmpeg 轻量动图（支持 step.narration 自动推导节奏/--emit-srt/--tts-cmd、--sfx 敲击音效、--burn-subtitles 纯矢量字幕与 SpecDraw 分屏/画中画合成）
codecard video render fixtures/video-auth-refactor.codecard.json --format svg-anim -o code-animated.svg --strict
codecard video render fixtures/video-auth-refactor.codecard.json --format apng -o code.apng --strict
codecard video render fixtures/video-auth-refactor.codecard.json --format webm-alpha --sfx mechanical -o code.webm --strict
codecard video render narrated.codecard.yaml --format mp4 --emit-srt out.srt --emit-tts-manifest tts.json --burn-subtitles --sfx subtle -o out.mp4 --strict
codecard video composite --base arch.specdraw.yaml --overlay code.webm --layout split-h --audio voiceover.mp3 -o final.mp4

# 9. Markdown / Slidev / Marp 围栏 codecard 增量渲染（支持 svg/png/svg-anim/apng/html-player 与亮暗双主题 <picture>）与 CI 新鲜度门禁
codecard md docs/ --write --strict
codecard md docs/ --write --dual-theme --light-theme github-light --dark-theme tokyo-night --strict
codecard md docs/ --check --strict

# 10. 启动 11 工具 stdio MCP Server（供 AI Agent 自主调用）
codecard mcp

# 11. 管理 20 套 WCAG-AA 内置主题、10 套纯矢量渐变壁纸与自定义代码字体（持久化至 ~/.config/codecard/config.yaml）
codecard themes list
codecard themes set dracula
codecard fonts set Monaco

# 12. 启动或一键安装原生桌面应用 CodeCard.app（Dioxus 0.7 + Visual/IR 双模式编辑器 + Git 导入弹窗，空闲 CPU 0.0%）
codecard-studio fixtures/ppt-tokio-mutex.codecard.yaml
./scripts/install-studio-app.sh

# 13. 构建零 'unsafe-eval'、2.84 MiB（< 3.00 MiB）浏览器 WASM 交互算法沙盒（含 24 项严格校验 + Safe --fix、trace.jsonl 直编与 GitHub Pages 站点打包）
./examples/wasm-playground/build.sh
./scripts/build-pages-site.sh _site
```

---

## 实测性能与质量基线

| 指标 | 实测结果 | 门禁要求 |
| :--- | :---: | :---: |
| 单文件 `codecard` CLI 体积 & 外部库 | `19 MB` / 0 第三方动态库 / 0 `onig` | 零外部动态库 |
| 静态卡片渲染耗时（SVG / 0 光栅 PDF / 2× PNG） | `0.5–8.5 ms` / `4.7–17.8 ms` / `42.9 ms` | `< 50 ms` |
| 10s @ 30fps 1080p 300 帧渲染（PNG 序列 / WebM VP9 Alpha / ProRes 4444） | `0.26 s` / `2.21 s` / `4.01 s` | `< 5.0 s` |
| `codecard_core.wasm` 浏览器引擎（38 核心语法 + 20 主题 + 10 渐变 + 8 类数据结构 + 24 项严格校验 & `fixIr` + `trace.jsonl` 直编 + 双主题 HTML 播放器） | `2.84 MiB` / 0 `'unsafe-eval'` | `< 3.00 MiB` |
| 单文件离线双主题交互式 HTML 算法课件（3–4 步堆/图/二分，含亮暗切换 + CSS 过渡 + 点行跳步） | `~180–241 KB` / 0 CDN / 0 控制台报错 | `< 5 KB` JS / 0 `eval` |
| Release `codecard-studio` 带活跃文件监听空闲功耗 | `0.0%` CPU / 0 `backdrop-filter` / 0 逐帧 IPC | `0.0%` CPU |
| 已有 PDF 矢量叠图光栅数 | `0` `/Subtype /Image`（纯 `/Subtype /Form`） | `0` 光栅图 |

---

## 里程碑进度（`93/93` 全部达成 · `v1.0.1` 正式稳定版）

- **Stage 0**（技术选型 Spike、IR v0.1 规格与 Workspace 脚手架）✅
- **Stage 1 `v0.1`**（Pure-Rust 核心引擎、13 项红→绿门禁、SVG/PNG/PDF/PPTX 导出与占位注入、CLI/MCP 与 AI Skill）✅
- **Stage 2 `v0.2`**（`sequence` 分镜对齐、Token 级 Magic Move、矢量推镜头/打字机/聚光灯动效、SRT/TTS 绑定、`rayon` 并行透明视频与叠底合成）✅
- **Stage 3 `v0.3`**（Dioxus 0.7 + `dioxus-shadcn` 桌面 Studio、60fps JS 视口零逐帧 IPC、macOS 纯 PNG 剪贴板、`codecard md` 管线与 `< 4 MiB` WASM Playground）✅
- **Stage 4 `v0.4`**（`codecard from-file` / `--git <range>` 真实代码与 Git 历史提取、已有 PDF 留白纯矢量 Form XObject 叠图、多平台 Release 分发与开源首发材料）✅
- **Stage 5 `v0.5`**（20 套 WCAG-AA 深/浅主题全家桶、10 套纯矢量渐变壁纸背景 `canvas.backdrop`、`codecard themes` 5 级主题记忆、Visual/IR 双模式编辑 + 所见即所得语义锚点聚焦/标注/分镜步骤编辑器与原生 macOS `CodeCard.app` 安装脚本）✅
- **Stage 6 `v0.5.0`–`v0.5.1`**（创作者署名角标 `meta.watermark` 全管线、桌面端实时播放控制 + macOS Finder 双击/拖放打开 + 新建与任意源码导入 + 自定义渐变/版式滑块/行内 Token 与代码折叠可视化、视频 `--write-timeline` 字幕回写、macOS Developer ID 签名与 Apple Notarization 公证流水线）✅
- **Stage 7 `v0.5.2`**（`CodeCard.app` 全量 `dioxus-shadcn` 样式类补齐与 SSR 覆盖率回归门禁、透明画布边界与悬浮 HUD 收口、核心 Callout 间距与 20 主题自动 ≥5.2:1 对比度提亮、`sequence` 单步与多页 0 光栅纯矢量 PDF 导出、后台异步导出 + `Cmd+O`/`Cmd+E`/Recent Files/非阻塞未保存保护条 + Visual `card.diff` 增删改标记、`codecard watch` `notify` 零轮询事件监听与 MCP 10 工具闭环）✅
- **Stage 8 `v0.5.3`**（`CodeCard.app` 纯 Rust `syntect` 语法高亮代码编辑器与粘性同步行号、重点行显式起止行号双向联动控制、顶栏防折行与右侧检视面板排版密度精修、零依赖中英文双语界面自动系统语言检测与 `UserConfig.locale` 持久化）✅
- **Stage 9 `v0.5.4`–`v0.5.5`**（`CodeCard.app` 偏好设置弹窗与 `⌘,` 快捷键、可视化代码编辑器与 IR 源码区自定义等宽字体/自定义 `.ttf`/`.otf`/`.ttc` 与 10–24px 字号持久化、实时高亮对齐预览、`<code>` 元素字体继承修复与 `<pre>`/`<textarea>` 行高像素级零漂移锁定）✅
- **Stage 10 `v0.6.0`**（社媒 3:4 连载组图 `social-3x4` + 排版封面步 `cover` + 页码进度徽章、算法执行追踪气泡 `values` 与变更脉冲动画、多文件 IDE 标签栏 `chrome: "tabs"` 与分步语言覆盖、纯 Rust 零 `ffmpeg` 透明 Animated SVG 与标准 APNG 导出、合成敲击音效 `--sfx` 与纯矢量字幕烧录 `--burn-subtitles` 音字一体管道）✅
- **Stage 11 `v0.6.0`**（`CodeCard` × `SpecDraw` 统一 `.pptx` 母版 `{{code:}}`/`{{diagram:}}`/`{{asset:}}` 双引擎注入、`codecard video composite` `SpecDraw` 分屏/画中画与 `--audio` 智能混音、9 套零告警创意场景模板与跨工具 AI Agent 联动剧本、`CodeCard.app` 创意编辑面板/新内置样例/APNG & Animated SVG 导出与 `3.82 MiB` WASM Playground 升级）✅
- **Stage 12 `v0.7.0`**（算法示例讲解内核：`meta.badges` 复杂度徽章、行号槽纯矢量 `▶` `cursor`、`visual` 6 类确定性数据结构纯矢量面板 `array`/`matrix`/`stack`/`queue`/`map`/`list` 与 15 项红→绿门禁；20 主题 WCAG-AA 数学校验与 0 光栅 PDF；`Storyboard`/Magic Move 跨步几何锁与同名指针/区间/执行指针平滑滑移；零心算误差 `trace.jsonl` 编译器、`codecard trace import|schema` 与第 11 项 MCP 工具 `codecard_trace`；4 份算法黄金样例、12 套启动模板与 Skill 算法精讲剧本）✅
- **Stage 13 `v0.7.0`**（纯 Rust 零 CDN 单文件离线交互 HTML 算法播放器 `--format html-player [--embed]`（`< 5 KB` 零 `eval` 脚本、全步 SVG ID 隔离、Playwright 0 报错验证）；`CodeCard.app` 算法可视化编辑、`.jsonl` 轨迹导入、交互 HTML 导出与新算法内置样例；`3.83 MiB` 浏览器 WASM 交互算法沙盒与算法展示集全量验收）✅
- **Stage 14 `v0.8.0`**（树/堆与小型图确定性纯矢量动画：`VisualTree` 层序二叉树/堆 `≤15` 槽位与父子节点双弧贝塞尔值交换飞行、`VisualGraph` 小型有向/无向带权图 `≤10` 节点/`≤20` 边与 `circle`/`grid`/`coords` 三种布局 + 双向边防重叠弯曲 + 距离徽章脉冲；20 主题 × 5 色调 WCAG-AA 校验与 0 光栅 PDF；`trace.jsonl` 树/图自动 diff 编译；`CodeCard.app` 8 类图元全可视化编辑与 11 套内置样例、`algorithm-binary-heap` / `algorithm-dijkstra` 黄金模板（14 套 `init` 模板）与 Skill 同步）✅
- **Stage 15 `v0.8.0`**（`3.98 MiB` 零 `'unsafe-eval'` 在线 WASM 沙盒升级：`codecard_compile_trace_jsonl` 浏览器直编 + 原生 `<canvas>` 2× PNG 下载 + `deflate-raw` URL Hash 零后端分享 + Binary Heap / Dijkstra 样例；GitHub Pages 自动构建发布流水线与 6 套交互式算法课件展示廊；`codecard md` 五形态 `svg`/`png`/`svg-anim`/`apng`/`html-player`（响应式 `<iframe>`）与亮暗双主题 `<picture>` 增量输出及 `--check` 红→绿 CI 门禁）✅
- **Stage 16 `v0.9.0`**（核心瘦身与工程体检：拆分 `extended-syntaxes` + `text-shaping` feature 并沉淀 38 门纯 Rust 精简语法包将 `codecard_core.wasm` 压至 `< 3.00 MiB` 释放 `> 1.0 MiB` 安全空间，CLI/Studio 全量 199 门语法零回退；沿真实变化边界拆分 7,687 行 `visual.rs` 为 `visual/{mod,linear,tree_graph,animate}.rs` 并升级全仓 GitHub Actions 至 Node 24 兼容版本）✅
- **Stage 17 `v0.9.0`**（24 项严格 AI 防错 IR 验证体系：预解析结构卫士捕获 `DUPLICATE_KEY` 与 `IR_SYNTAX_HYGIENE`、根治布局静默吞错、升级 `AMBIGUOUS_ANCHOR` 列出全部命中行号、拦截 `PLACEHOLDER_CONTENT` / `DEAD_FIELD` / `REDUNDANT_STEP` / 非法 `meta.slug` / `RENDER_INVARIANT_VIOLATION` 与 `SOURCE_MISMATCH`；升级 CLI `codecard validate --recursive --strict --verify-render --source-root --explain`、MCP `codecard_validate` 与 `post-tool-use-validate.sh` Hook，全量 15 份样例 + 14 套模板实测 0 错误 / 0 告警）✅
- **Stage 18 `v0.9.0`**（三大高价值创作闭环：零侵入 Python `sys.settrace` 算法自动录制 `codecard trace record`（不改源码一行直出严验 IR）；`step.narration` 旁白驱动视频自动节奏 / `--emit-srt` / `--emit-tts-manifest` / `--tts-cmd` 外部配音混流；`codecard from-file --multi-file` 跨文件 Git PR 故事板与 `CodeCard.app` 顶栏中英双语「导入 Git」弹窗）✅
- **Stage 19 `v0.9.0`**（离线交互 HTML 播放器进化：运行时亮/暗双极性 WCAG-AA 切换 `T` + 步间轻量 CSS 过渡 + 点击代码行跳步；WASM Playground 接入 24 项严格校验面板与一键 `Safe --fix`，实测 `2.83 MiB` 零 `'unsafe-eval'` 且 Playwright 双端 0 控制台报错；对齐 Homebrew / `cargo-binstall` 生态分发并完成 `v0.9.0` 全量质量与 `0.0%` 空闲功耗门禁验收）✅
- **Stage 20 `v1.0.0`**（多语言零侵入执行轨迹录制扩展：内置零 npm 依赖零端口 Node.js `worker_threads` + V8 `inspector` 录制器覆盖 `.js`/`.mjs`/`.cjs`/`.ts`/`.mts`；纯 Rust 零新增 crate 标准 stdio DAP 客户端 `codecard trace record --dap-cmd` 对接 Go `dlv dap` / Rust & C++ `lldb-dap` / `debugpy.adapter`，同步接入 MCP `codecard_trace` 与 Skill）✅
- **Stage 21 `v1.0.0`**（`CodeCard.app` 桌面端完整对齐：全量 24 门禁 + SVG 渲染不变量实时审计、预解析卫生一键 `Auto-Fix`（支持 `parse_error` 态下直接自愈与原子 Undo/Redo）、诊断卡片 `explain_diagnostic_code` 根因提示与 `meta.allow_placeholders` 开关；补齐 `sequence` 旁白脚本可视化编辑、实时时长估算、一键按旁白排时与纯 Rust `.srt` / TTS 清单 `.json` 导出）✅
- **Stage 22 `v1.0.0`**（冻结稳定 **IR `1.0`** 规范 [`docs/ir-spec-v1.0.md`](docs/ir-spec-v1.0.md) 与永久 `0.1` 100% 向下兼容回归套件、新增 `codecard fmt --upgrade-ir`；`codecard-core` (`4.52 MiB`) & `codecard-cli` crates.io 独立打包自洽与 `scripts/verify-crates-publish.sh`；`scripts/render-homebrew-formula.sh` 与 `release.yml` 自动同步 `codecard-rs/homebrew-tap`（Formula + Cask）& 发布 crates.io；刷新 `docs/showcase/` 与 `< 3.00 MiB` WASM Playground 并完成 `v1.0.0` 全量质量门禁收口）✅
- **Patch `v1.0.1`**（仓库与 GitHub Pages 迁移至 `codecard-rs/codecard` 与 `codecard-rs/homebrew-tap`；Node.js 轨迹录制器改为同线程 `inspector.Session.connect()` 同步步进，彻底消除 Linux Node 22 下跨线程 `connectToMainThread()` 的 `SIGABRT` 崩溃并完成全自动多渠道发版闭环）✅

## 文档与资源索引

- 工程规范与协作红线：[AGENTS.md](AGENTS.md)
- 统一声明式 IR `v1.0` 稳定规格（永久兼容 `0.1`）：[docs/ir-spec-v1.0.md](docs/ir-spec-v1.0.md)（历史参考：[docs/ir-spec-v0.1.md](docs/ir-spec-v0.1.md)）
- `v1.0.0` 多语言零侵入录制、桌面端 24 门禁闭环、IR 1.0 稳定化与生态分发设计：[docs/v1.0-design.md](docs/v1.0-design.md)
- `v0.9.0` 核心瘦身、严格 AI 防错验证器与高价值创作闭环设计：[docs/v0.9-design.md](docs/v0.9-design.md)
- `v0.8.0` 树/图可视化、WASM 沙盒与多形态文档设计：[docs/v0.8-design.md](docs/v0.8-design.md)
- 算法示例讲解引擎架构设计：[docs/algorithm-walkthrough-design.md](docs/algorithm-walkthrough-design.md)
- 目标、技术决策与演进路线：[docs/vision-and-roadmap.md](docs/vision-and-roadmap.md)
- 系统架构与阶段规划：[docs/architecture-and-phases.md](docs/architecture-and-phases.md)
- 开源 AI Agent Skill 与自动校验 Hook：[skills/codecard/SKILL.md](skills/codecard/SKILL.md)
- 黄金样例集：[fixtures/](fixtures/)
- 桌面 Studio 使用指南：[crates/codecard-studio/README.md](crates/codecard-studio/README.md)
- 浏览器 WASM Playground：[examples/wasm-playground/](examples/wasm-playground/)
- `dioxus-ui` 上游反哺台账：[docs/DIOXUS_UI_FEEDBACK.md](docs/DIOXUS_UI_FEEDBACK.md)

## License

MIT License — see [LICENSE](LICENSE). Bundled fonts are licensed under SIL OFL 1.1 (see [crates/codecard-core/THIRD_PARTY_NOTICES.md](crates/codecard-core/THIRD_PARTY_NOTICES.md)).
