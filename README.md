# CodeCard (`v0.6.0`)

**AI-Native Declarative Code Card & Code Animation Engine (Pure Rust)**

> 解决 AI 生成技术 PPT、技术 PDF 与技术视频时，代码卡片“不生成、画错字、乱换行、缺字体、静动态割裂”的工程痛点。

---

## 核心理念

不要让概率型图像/视频大模型去“画”代码像素。**CodeCard** 采用“**AI 产出声明式语义 IR，纯 Rust 引擎做 100% 确定性渲染与注入**”的架构：

- **统一声明式 IR（`.codecard.yaml` / `.codecard.json` / `.codecard`）**：一份真相源覆盖单卡（`single`）、对比卡（`split`）、差异卡（`diff`）与多步分镜演进（`sequence`）；内置代码子串**语义锚点**防 AI 数错行，内置单行/多行/多组非连续重点行着重提示（`spotlight` / `band` / `box` / `popout` + `context_lines` 自动折叠 + Token 标注 + `values` 执行追踪气泡 + `cover` 排版封面步 + `progress_badge` 连载页码 + `chrome: "tabs"` 多文件 IDE 标签栏 + `meta.watermark` 创作者署名角标），支持 **20 套 WCAG-AA 内置主题**与 **10 套纯矢量渐变壁纸**（及自定义角度/色标线性渐变）。
- **零 `<foreignObject>` 纯 Rust 像素级渲染**：`syntect (regex-fancy)` + `two-face`（199 门语法 + ANSI 终端解析）+ `cosmic-text 0.19` + 内置 7 份 SIL OFL 1.1 字体（`JetBrains Mono` + `Inter` + `Noto Sans SC`，支持 `--font-dir` 外挂 `Maple Mono CN`），零 C 工具链依赖、零外部动态库依赖，精准输出：
  - **SVG / 高清透明 PNG**（`resvg 0.45`，含 `social-3x4` 1080×1440 社媒连载组图）
  - **0 光栅纯矢量 PDF（含 `sequence` 单步与多页讲义合并）& 已有 PDF 留白坐标无损矢量叠图**（`svg2pdf 0.13` + `lopdf 0.34`，标准 PDF Form XObject）
  - **16:9 原生 PPTX 幻灯片 & 已有 `.pptx` 母版双引擎原位注入**（`codecard pptx scan` / `inject`，支持 `{{code:<slug>}}` + `SpecDraw` `{{diagram:<slug>}}` + `{{asset:<slug>}}` 联合注入，`sequence` 自动一步一页跨步零抖动对齐）
  - **AI 视频辅助透明通道代码动画与零 `ffmpeg` 轻量动图**（Token 级 Magic Move + 聚光灯滑移 + 执行追踪脉冲 + 16:9/9:16 矢量推镜头相机 + UTF-8 打字机 + SRT/TTS 时间戳绑定 + 合成敲击音效 `--sfx` + 纯矢量烧录字幕 `--burn-subtitles` + 零 `ffmpeg` 纯 Rust Animated SVG / 透明 APNG + `rayon` 并行 ProRes 4444 / WebM VP9 Alpha / PNG 序列 + `codecard video composite` `SpecDraw` 分屏/画中画/混音合成）
- **AI 自愈闭环 + 真实源码直取**：单文件 CLI + 10 工具 stdio MCP Server（含 `include_png_preview` / `include_keyframe_preview` 多模态自检、`codecard_from_file` 真实文件/Git 提取、`codecard_pdf` 无损矢量叠图、`codecard_md` Markdown 刷新与 9 套零告警 `init` 场景模板）+ 开源 AI Agent Skill（[skills/codecard/](skills/codecard/)，内置 `SpecDraw` × `CodeCard` × Git × TTS 联动剧本）+ 13 项确定性红→绿门禁与无损 `--fix`。
- **完整生态出口**：Dioxus 0.7 + `dioxus-shadcn` 原生桌面应用（`CodeCard.app`，Visual/IR 双模式编辑器、纯 Rust 语法高亮代码编辑器与粘性行号、重点行显式起止行号设置、社媒封面/执行追踪气泡/多文件 IDE Tab 图形化编辑、中英文双语界面自动检测与持久化、偏好设置弹窗 `⌘,` 自定义编辑器代码字体/字号/全局默认卡片字体、序列实时播放、后台异步导出含 APNG/Animated SVG、快捷键/Recent Files/未保存保护、Finder 双击/拖放打开与源码导入、自定义渐变/版式/Token/折叠/Diff 标记可视化、60fps 零逐帧 IPC、空闲 CPU `0.0%`、macOS 纯 PNG 剪贴板）、`codecard md --write/--check` Markdown/Slidev/Marp 增量管线、`notify` 零轮询 `codecard watch`，以及 `3.82 MiB` 零 `'unsafe-eval'` 浏览器 WASM Playground（支持导出零 JS Animated SVG）。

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

| 算法执行追踪气泡（Live Value Lens） | 多文件 IDE 标签栏跨语言演进（Rust → TS） |
| :---: | :---: |
| ![Algorithm Sliding Window](docs/showcase/algorithm-sliding-window.svg) | ![Multi-Tab Fullstack](docs/showcase/multi-tab-fullstack.svg) |

| 3:4 社媒连载排版封面与页码进度徽章 | AI Prompt 前后工程对比 |
| :---: | :---: |
| ![Social 3x4 Cover](docs/showcase/social-carousel-cover.svg) | ![Prompt Compare](docs/showcase/prompt-compare.svg) |

> 本地一键复现全部 SVG + 300 DPI `.pptx` + 0 光栅矢量 `.pdf` + 1080p WebM VP9 Alpha `.webm` 展示包与 `SHA256SUMS`：
> ```bash
> ./scripts/build-showcase.sh
> ```

---

## 安装方式

### 1. 一键脚本安装（macOS / Linux，强制校验 `SHA256SUMS`）
```sh
curl -fsSL https://raw.githubusercontent.com/yuxuetr/code-card/main/scripts/install.sh | sh
```

### 2. Homebrew（Formula 见 [packaging/homebrew/codecard.rb](packaging/homebrew/codecard.rb)）
```bash
brew install --formula packaging/homebrew/codecard.rb
```

### 3. `cargo-binstall` / 源码编译（Rust 1.89+，零 C 工具链）
```bash
# 预编译二进制极速安装
cargo binstall codecard-cli

# 或从源码构建单文件 CLI 与可选桌面 Studio
cargo build --release -p codecard-cli
cargo build --release -p codecard-studio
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

# 1. 从真实源码或 Git 提交历史直接提取 IR（杜绝 AI 手抄误差）
codecard from-file src/worker.rs --lines 18..=28 --focus "guard.snapshot()" -o card.codecard.yaml
codecard from-file src/auth.rs --git HEAD~1..HEAD -o diff.codecard.yaml
codecard from-file src/auth.rs --git HEAD~3..HEAD --sequence --preset video-16x9 -o history.codecard.yaml

# 2. 或生成零告警起始模板（single | split | diff | sequence | algorithm-trace | prompt-compare | log-triage | social-carousel | multi-tab-flow）
codecard init single --slug tokio-mutex --preset ppt-16x9 -o card.codecard.yaml

# 3. 严格校验 13 项确定性可读性门禁（支持 --fix 无损自愈与 --srt / --tts-json 卡点校验）
codecard validate card.codecard.yaml --strict --json

# 4. 一键导出 SVG / 2× 透明 PNG / 0 光栅矢量 PDF / 16:9 PPTX（sequence 支持 --all-steps）
codecard render card.codecard.yaml --format svg,png,pdf,pptx --scale 2.0 -o ./out --strict

# 5. 扫描并向已有 .pptx 模板原位注入 300 DPI 代码卡片（支持联合 SpecDraw {{diagram:slug}} 与通用 {{asset:slug}}）
codecard pptx scan deck.pptx --json
codecard pptx inject deck.pptx card.codecard.yaml --specdraw arch.specdraw.yaml -o deck-filled.pptx --scale 3.0

# 6. 已有 PDF 指定页码与留白坐标无损矢量叠图（0 光栅 Form XObject）
codecard pdf info report.pdf
codecard pdf overlay report.pdf card.codecard.yaml --page 1 --x 48 --y 100 --width 499 -o report-with-code.pdf

# 7. 渲染 1080p 透明通道代码动画 / 零 ffmpeg 轻量动图（支持 --sfx 敲击音效、--burn-subtitles 纯矢量字幕与 SpecDraw 分屏/画中画合成）
codecard video render fixtures/video-auth-refactor.codecard.json --format svg-anim -o code-animated.svg --strict
codecard video render fixtures/video-auth-refactor.codecard.json --format apng -o code.apng --strict
codecard video render fixtures/video-auth-refactor.codecard.json --format webm-alpha --sfx mechanical -o code.webm --strict
codecard video render fixtures/video-auth-refactor.codecard.json --srt narration.srt --write-timeline --burn-subtitles --format prores-alpha -o code.mov --strict
codecard video composite --base arch.specdraw.yaml --overlay code.webm --layout split-h --audio voiceover.mp3 -o final.mp4

# 8. Markdown / Slidev / Marp 围栏 codecard 增量渲染与 CI 新鲜度门禁
codecard md docs/ --write --strict
codecard md docs/ --check --strict

# 9. 启动 10 工具 stdio MCP Server（供 AI Agent 自主调用）
codecard mcp

# 10. 管理 20 套 WCAG-AA 内置主题、10 套纯矢量渐变壁纸与自定义代码字体（持久化至 ~/.config/codecard/config.yaml）
codecard themes list
codecard themes set dracula
codecard fonts set Monaco

# 11. 启动或一键安装原生桌面应用 CodeCard.app（Dioxus 0.7 + Visual/IR 双模式编辑器，空闲 CPU 0.0%）
codecard-studio fixtures/ppt-tokio-mutex.codecard.yaml
./scripts/install-studio-app.sh

# 12. 构建零 'unsafe-eval'、3.82 MiB 浏览器 WASM Playground（含 20 主题、10 渐变壁纸与 Animated SVG 导出）
./examples/wasm-playground/build.sh
```

---

## 实测性能与质量基线

| 指标 | 实测结果 | 门禁要求 |
| :--- | :---: | :---: |
| 单文件 `codecard` CLI 体积 & 外部库 | `16 MB` / 0 第三方动态库 / 0 `onig` | 零外部动态库 |
| 静态卡片渲染耗时（SVG / 0 光栅 PDF / 2× PNG） | `0.5–8.5 ms` / `4.7–17.8 ms` / `42.9 ms` | `< 50 ms` |
| 10s @ 30fps 1080p 300 帧渲染（PNG 序列 / WebM VP9 Alpha / ProRes 4444） | `0.26 s` / `2.21 s` / `4.01 s` | `< 5.0 s` |
| `codecard_core.wasm` 浏览器引擎（199 语法 + 20 主题 + 10 渐变 + Animated SVG） | `3.82 MiB` / 0 `'unsafe-eval'` | `< 4.0 MiB` |
| Release `codecard-studio` 带活跃文件监听空闲功耗 | `0.0%` CPU / 0 `backdrop-filter` / 0 逐帧 IPC | `0.0%` CPU |
| 已有 PDF 矢量叠图光栅数 | `0` `/Subtype /Image`（纯 `/Subtype /Form`） | `0` 光栅图 |

---

## 里程碑进度（`60/60` 全部达成）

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

## 文档与资源索引

- 工程规范与协作红线：[AGENTS.md](AGENTS.md)
- 统一声明式 IR v0.1 规格：[docs/ir-spec-v0.1.md](docs/ir-spec-v0.1.md)
- 目标、技术决策与演进路线：[docs/vision-and-roadmap.md](docs/vision-and-roadmap.md)
- 系统架构与阶段规划：[docs/architecture-and-phases.md](docs/architecture-and-phases.md)
- 开源 AI Agent Skill 与自动校验 Hook：[skills/codecard/SKILL.md](skills/codecard/SKILL.md)
- 黄金样例集：[fixtures/](fixtures/)
- 桌面 Studio 使用指南：[crates/codecard-studio/README.md](crates/codecard-studio/README.md)
- 浏览器 WASM Playground：[examples/wasm-playground/](examples/wasm-playground/)
- `dioxus-ui` 上游反哺台账：[docs/DIOXUS_UI_FEEDBACK.md](docs/DIOXUS_UI_FEEDBACK.md)

## License

MIT License — see [LICENSE](LICENSE). Bundled fonts are licensed under SIL OFL 1.1 (see [crates/codecard-core/THIRD_PARTY_NOTICES.md](crates/codecard-core/THIRD_PARTY_NOTICES.md)).
