# 上游 `dioxus-ui` 反馈与反哺台账 (`DIOXUS_UI_FEEDBACK`)

> 本文件记录在 `codecard-studio`（Stage 3，基于 Dioxus 0.7 + `dioxus-shadcn`）开发过程中遇到的通用桌面 UI 组件缺陷、API 缺失与交互阻塞项。
> 凡属通用桌面组件能力，均先在此登记 `FB-codecard-NNN` 并附最小复现证据，随后统一回馈至上游 [dioxus-ui](https://github.com/dioxuspress/dioxus-ui)，避免在业务仓内堆积脆弱 hack。

---

## 登记规范

- **编号格式**：`FB-codecard-001`、`FB-codecard-002`……
- **状态枚举**：`CANDIDATE`（待复核）→ `CONFIRMED`（已最小复现确认）→ `UPSTREAM_PR`（已提上游 PR）→ `ADOPTED`（上游合入发版并已在本仓切回）。
- **边界红线**：绝不将代码卡片画布、语法高亮器、时间轴关键帧控制器等业务组件放入 `dioxus-ui`。

---

## 台账清单

*(Stage 0 初始化，暂无条目；进入 Stage 3 `codecard-studio` 开发后按规范登记。)*
