# 上游 `dioxus-ui` 反馈与反哺台账 (`DIOXUS_UI_FEEDBACK`)

> 本文件记录在 `codecard-studio`（Stage 3，基于 Dioxus 0.7 + `dioxus-shadcn 0.11.0`）开发过程中遇到的通用桌面 UI 组件缺陷、API 缺失与交互阻塞项。
> 凡属通用桌面组件能力，均先在此登记 `FB-codecard-NNN` 并附最小复现证据，随后统一回馈至上游 [dioxus-ui](https://github.com/dioxuspress/dioxus-ui)，避免在业务仓内堆积脆弱 hack。

---

## 登记规范

- **编号格式**：`FB-codecard-001`、`FB-codecard-002`……
- **状态枚举**：`CANDIDATE`（待复核）→ `CONFIRMED`（已最小复现确认）→ `UPSTREAM_PR`（已提上游 PR）→ `ADOPTED`（上游合入发版并已在本仓切回）。
- **边界红线**：绝不将代码卡片画布、语法高亮器、时间轴关键帧控制器等业务组件放入 `dioxus-ui`。

---

## Stage 3 (`v0.3`) 复核摘要

- **集成版本**：`dioxus = "0.7.10"` + `dioxus-shadcn = "0.11.0"`。
- **已启用并验证通过的 10 项上游组件**：`badge`、`button`、`kbd`、`native-select`、`resizable`（`ResizablePanelGroup` / `ResizablePanel` / `ResizableHandle` / `resizable_resize_pair`）、`sonner`（`SonnerViewport` / `SonnerToast`）、`switch`、`tabs`、`theme-controller`、`toolbar`。
- **结论**：全部 10 项组件在 `codecard-studio` Desktop + `dioxus-ssr` 回归测试与 Release 实机运行（空闲 CPU `0.0%`）下均零崩溃、零视觉错乱、无阻塞性上游缺陷；以下 2 项非阻塞 API 改进建议留档供后续按需反哺。

---

## 台账清单

### `FB-codecard-001` — 桌面画布视口坐标受控 `ContextMenu` 定位模式
- **状态**：`CANDIDATE`
- **归属组件**：`dioxus-shadcn` (`context-menu` / `resizable`)
- **观察事实**：`ResizablePanel` 采用 `overflow-hidden` 且 Dioxus Desktop WebView 目前无内置 DOM Portal，导致右键画布内任意 SVG 元素时无法在面板内部直接触发嵌套 `ContextMenu`。当前 `codecard-studio` 按规范将浮层挂载在 `ResizablePanelGroup` 与 CSS Transform 容器外部并以 `position: fixed; left/top` 渲染，工作稳定。
- **潜在上游改进**：若更多 Dioxus Desktop 画布类应用（如 `SpecDraw`、`CodeCard`）需要类似能力，可为 `ContextMenu` 增加可选的受控视口坐标定位模式（`open: bool`, `anchor_client: (f64, f64)`），复用同一套键盘导航与语义令牌样式。

### `FB-codecard-002` — `ButtonVariant` 枚举命名文档补充
- **状态**：`CANDIDATE`
- **归属组件**：`dioxus-shadcn` (`button`)
- **观察事实**：`ButtonVariant` 主按钮变体名为 `ButtonVariant::Primary`（对应 `Default` trait），区别于原版 React shadcn/ui 的 `variant="default"`；在首次接入时易按习惯误写 `ButtonVariant::Default`。
- **潜在上游改进**：在 `dioxus-shadcn` crate 文档与 `Button` rustdoc 顶部显式标注变体对照表（`Primary` / `Secondary` / `Outline` / `Ghost` / `Destructive`）。
