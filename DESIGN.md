# Agentary — 界面设计参考 (`DESIGN.md`)

> 本文记录当前线上两端的视觉语言：**第一部分为桌面端 UI（当前实现）**，**第二部分为 Android 客户端既有规范**。
> 桌面端实现以 `desktop/charts/`（React 源码）与 `desktop/ui/style.css` 为准；Android 实现以
> `android/app/src/main/java/com/agentary/app/ui/designsystem/` 为准。本文仅作参考记录，不是流程约束。

---

# 第一部分：桌面端 UI（当前实现）

> 视觉基调：**暖羊皮纸 · 象牙卡片 · 文学衬线 · 陶土强调（Warm Alabaster Parchment）**。
> 技术实现：`desktop/charts/` 是完整的 React 桌面前端（Vite 构建到 `desktop/ui/charts/`），
> 布局壳采用 Vibra UI（PageHeader / SectionHeader / StatCardGroup / ChartCard / Widget / DashboardGrid /
> SettingsLayout），图表采用 bklit UI（ComposedChart / Line / SeriesBar / PieChart）。
> Vibra 只提供布局与结构，视觉 Token 全部映射回本文件的暖色体系，不引入 Vibra 的冷色主题。

## 1. 设计哲学

1. **纸张感底色，单层卡片**：画布是低饱和暖白，卡片是略亮的象牙白；卡片使用 1px 极淡描边 + 很轻的暖色投影，不做玻璃拟态、不做多层叠卡。
2. **衬线与等宽的二元分工**：标题、大号指标与卡片标题使用衬线字体（Fraunces / Noto Serif），正文、控件、表格与数字使用无衬线 / 等宽字体；所有数据性数字都开启 `tabular-nums`。
3. **陶土色只做强调**：`--accent`（陶土橙 $\approx$ `#C96442`）仅用于主按钮、选中态、链接与焦点环；图标、描边和状态默认保持中性暖灰。
4. **高信息密度，克制的留白**：侧栏固定 228px，内容最大宽度 1220px；卡片内边距 20px，区块间距 16–18px；紧凑但不拥挤。
5. **数据色成体系**：五个 Agent 与图表共享同一套固定色；同一实体在折线、图例、占比条、环形图中永远同色。颜色整体低饱和、不刺眼、不发灰。
6. **深色是暖咖，不是纯黑**：深色模式保留暖棕底色与陶土强调，卡片用 `#211E1B`，文字用暖白；不使用冷蓝灰。

## 2. 技术架构与文件约定

| 位置 | 职责 |
| --- | --- |
| `desktop/charts/src/App.tsx` | 应用壳：侧栏分组导航、主题、Toast、命令面板、全局快捷键、Tauri 状态刷新 |
| `desktop/charts/src/AppContext.tsx` | 全局上下文：`snapshot`、`refreshState`、`switchTab`、`toast`、`sessionKey`、主题偏好 |
| `desktop/charts/src/pages/*.tsx` | 5 个页签：用量统计 / Codex 账号 / 模型定价 / 运行状态 / 系统设置 |
| `desktop/charts/src/TrendCard.tsx` | bklit 按天趋势图（5 条 Agent 折线 + 浅色总量柱 + 悬停十字线 + Token/费用切换） |
| `desktop/charts/src/TokenSplitPie.tsx` | bklit 环形饼图（输入 / 缓存 / 输出占比） |
| `desktop/charts/src/components/ui/*` | 实际使用的 Vibra UI 布局组件（已按需裁剪） |
| `desktop/charts/src/components/charts/*` | bklit UI 图表基础组件 |
| `desktop/charts/src/index.css` | Vibra / bklit Token 映射与卡片扁平化覆盖样式 |
| `desktop/ui/style.css` | 暖羊皮纸设计系统的全局 Token 与基础组件样式（主样式表） |
| `desktop/ui/index.html` | 仅做主题预置、加载样式与挂载 `#root` |
| `desktop/ui/charts/` | Vite 构建产物（`charts.js` / `charts.css`，随 Tauri `frontendDist: "ui"` 打包） |

构建命令：`cd desktop/charts && npm run build`（需 Node 22；本机位于 `~/.local/node22/bin` 且已软链到 `~/.local/bin`）。

## 3. 色彩系统（Token）

实现位于 `desktop/ui/style.css` 的 `:root` 与 `html[data-theme="dark"]`。主题通过 `html[data-theme="light|dark"]` 切换；偏好保存在
`localStorage["aa-desktop-theme"]`（`system | light | dark`，默认 `system`）。

### 3.1 表面与边框

| Token | 浅色 Light | 深色 Dark | 用途 |
| :--- | :--- | :--- | :--- |
| `--canvas-bg` | `#F4F1EA` | `#181614` | 主内容画布 |
| `--sidebar-bg` | `#ECE8DF` | `#13110F` | 左侧栏底色 |
| `--surface-bg` | `#FFFEFB` | `#211E1B` | 象牙卡片、输入框、弹层表面 |
| `--surface-subtle` | `#F7F4EE` | `#1C1A17` | 次级底、表头、内容浮层 |
| `--surface-2` | `#EAE5DB` | `#2A2622` | 分段控件轨道、徽标底、进度条轨道 |
| `--surface-hover` | `#F1ECE3` | `#2E2A25` | Hover / 菜单选中底 |
| `--active-nav-bg` | `#FFFEFB` | `#292521` | 侧栏选中项底 |
| `--input-bg` | `#FFFEFB` | `#1A1815` | 输入框底 |
| `--border` | `rgba(45,38,28,.085)` | `rgba(255,244,230,.085)` | 常规 1px 描边 / 分割线 |
| `--border-strong` | `rgba(45,38,28,.16)` | `rgba(255,244,230,.16)` | 聚焦 / 强调描边 |
| `--border-subtle` | `rgba(45,38,28,.055)` | `rgba(255,244,230,.05)` | 表格内细分割线 |

### 3.2 文字与强调色

| Token | 浅色 | 深色 | 用途 |
| :--- | :--- | :--- | :--- |
| `--ink-1` | `#1D1A16` | `#F4EFE7` | 主标题、核心数值 |
| `--ink-2` | `#4A443C` | `#C2B9AC` | 正文、次级按钮 |
| `--ink-3` | `#787166` | `#8F877B` | 辅助说明、标签、图标 |
| `--ink-4` | `#A79F93` | `#605A51` | 弱元数据、分组标题 |
| `--accent` | `#C96442` | `#DF7B57` | 主按钮、焦点环、选中态强调 |
| `--accent-hover` | `#B55434` | `#EA8E6C` | 主按钮 hover |
| `--accent-soft` | `rgba(201,100,66,.10)` | `rgba(223,123,87,.15)` | 强调底、选中图标底 |
| `--accent-border` | `rgba(201,100,66,.28)` | `rgba(223,123,87,.36)` | 强调描边 |
| `--accent-ink` | `#FFFEFB` | `#171310` | 强调底上的文字 |

### 3.3 语义状态色

| 语义 | 主色 Light / Dark | 浅底 Light / Dark |
| :--- | :--- | :--- |
| `--st-good`（在线 / 正常） | `#2F7A52` / `#5CC48B` | `rgba(47,122,82,.09)` / `rgba(92,196,139,.13)` |
| `--st-warn`（偏低 / 警告） | `#B86E1D` / `#EAB056` | `rgba(184,110,29,.10)` / `rgba(234,176,86,.14)` |
| `--st-bad`（危险 / 错误） | `#BD3E37` / `#EB726B` | `rgba(189,62,55,.09)` / `rgba(235,114,107,.14)` |

### 3.4 阴影、浮层与装饰

- `--shadow-panel`：`0 1px 2px rgba(29,25,18,.035), 0 10px 30px -12px rgba(29,25,18,.065), 0 0 0 1px rgba(45,38,28,.06)`（深色为内上高光 + 暖黑投影）。
- `--shadow-nav-active`：侧栏激活项的轻浮起阴影；`--shadow-ctrl`：按钮/输入控件的极浅投影。
- `--shadow-pop`：弹层、下拉菜单、命令面板的悬浮阴影。
- `--tooltip-bg` `#221E1A` / `#2A2520`；`--tooltip-ink` `#FAF7F2` / `#F5F0E8`；`--tooltip-muted` `#B1A79B` / `#ADA397`。
- `--hero-glow`：用量页空态/主卡的右上角陶土径向柔光（`radial-gradient`），只在少数主卡使用。

### 3.5 Agent 与图表数据色（oklch，跨主题成对）

| Agent / 用途 | Token | 浅色 | 深色 |
| :--- | :--- | :--- | :--- |
| codex | `--chart-1` | `oklch(0.27 0.012 60)` 暖黑 | `oklch(0.88 0.01 75)` 浅墨（避免深色底不可见） |
| antigravity | `--chart-2` | `oklch(0.64 0.14 294)` 柔紫 | `oklch(0.70 0.14 294)` |
| dsh | `--chart-3` | `oklch(0.74 0.105 232)` 浅蓝 | `oklch(0.78 0.105 232)` |
| trae | `--chart-4` | `oklch(0.48 0.095 152)` 深绿 | `oklch(0.64 0.10 152)` |
| 小浣熊 | `--chart-5` | `oklch(0.68 0.14 352)` 柔粉 | `oklch(0.74 0.14 352)` |
| 环形饼图·输入 | `--aa-split-input` | `oklch(0.70 0.115 43)` | 同左 |
| 环形饼图·缓存 | `--aa-split-cache` | `oklch(0.70 0.095 187)` | 同左 |
| 环形饼图·输出 | `--aa-split-output` | `oklch(0.62 0.12 294)` | 同左 |

原则：整体 chroma 已统一调低，但保留色相辨识度；**不要**再用高饱和霓虹色或让颜色褪成灰。`--chart-1..5` 同时被折线、图例、工具/模型占比条使用，保证同一 Agent 同色。
Vibra 组件语义 Token 映射：`--brand → --accent`、`--background → --canvas-bg`、`--card → --surface-bg`、
`--sidebar → --sidebar-bg`、`--rule → --border-strong`、`--success/warning/danger → --st-good/warn/bad`；
Tailwind 的 `accent`（悬停底）单独映射到 `--ui-accent → --surface-hover`，避免与 `--accent`（陶土）冲突。

## 4. 字体与排版

- `--font-serif`：`"Fraunces", "Noto Serif CJK SC", "Songti SC", Georgia, serif` — 品牌名、页面标题、卡片标题、大号指标。
- `--font-sans`：`"Plus Jakarta Sans", "Noto Sans CJK SC", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif` — 正文、控件、导航。
- `--font-mono`：`"JetBrains Mono", "Noto Sans Mono CJK SC", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace` — 数字、ID、路径、日志。

| 角色 | 规格 | 典型位置 |
| :--- | :--- | :--- |
| 品牌名 | 16px / 600 衬线 | 侧栏顶部 `Agentary` |
| 页面标题 | 29px / 600 衬线，行高 1.12，`-0.022em` | `PageHeader`（用量统计等） |
| 页面副标题 | 12.5px，`--ink-3` | PageHeader description |
| 卡片标题 | 17px / 600 衬线 | ChartCard / Widget / 设置卡片 h2 |
| 大号 KPI 数值 | 28–34px / 500 衬线，`tabular-nums lining-nums`，`-0.03em` | StatCard 值（在窄桌面宽度用 28px） |
| 卡片数值 / 价格 | 13–15px 等宽或衬线 | 模型定价、运行状态 |
| 正文 / 控件 | 12.5–13px | 按钮、输入、表格、说明 |
| 微型标签 | 10.5–11.5px / 600，`letter-spacing: .06em` | 侧栏分组标题（分析/配置）、表头、eyebrow |
| 等宽工具类 | `.font-mono-num` / `.mono` | 所有计数、费用、PID、时间 |

## 5. 空间、圆角与布局骨架

| Token | 值 | 用途 |
| :--- | :--- | :--- |
| `--r-panel` | 20px | 大面板 / 空态面板 |
| `--r-card` | 16px | 常规卡片 |
| `--r-ctrl` | 10px | 按钮、输入框、下拉触发器 |
| `--r-sm` | 7px | 小徽标 / 内嵌小标签 |
| 侧栏宽度 | 228px（≤920px 时 204px） | 固定左侧导航 |
| 内容容器 | `max-width: 1220px`，padding `26px 30px 42px`，gap `18px` | `.page-inner` |
| 卡片内边距 | 20px（Widget/ChartCard 标题条 18–20px） | 所有卡片统一 |
| 栅格间距 | 16px（页面区块 16–18px） | DashboardGrid / StatCardGroup |
| 动效曲线 | `cubic-bezier(0.22, 1, 0.36, 1)` | 全局 `--ease-out` |
| 动效时长 | `--t-fast: 150ms`，`--t-med: 220ms` | Hover / 面板切换 |

**布局规则**：
- 应用壳为「固定侧栏 + 可滚动内容列」。侧栏：品牌 → 分组导航（`分析` / `配置`，不带数字快捷键角标）→ spacer → 左下角身份卡（无顶部分隔线）。主题切换只在设置-应用页提供，侧栏不再放置主题按钮。
- 页面内采用垂直 flex：`PageHeader` → 工具条/筛选条 → 内容区块；空态/错误态使用全宽 `.ui-panel`。
- 用量页栅格使用 Vibra `DashboardGrid` 12 列：趋势卡 `8` 列 + Token 分布卡 `4` 列（`lg` 以上并排，否则上下堆叠）；工具占比 / 模型占比各 `6` 列（`md` 以上并排）。
- KPI 行使用 `StatCardGroup columns={4}`；在 ≥760px 视口强制 4 等列，窄屏回落 2×2；卡片内边距在窄宽度收紧到 16px。
- 系统设置使用 Vibra `SettingsLayout`：左侧 220px 分区导航 + 右侧内容面板，内容卡片最大宽度 860px。

## 6. 组件规范

### 6.1 按钮与分段控件

- 默认按钮：高 34px、圆角 10px、象牙底 + 1px 暖色描边 + 轻阴影，字重 500；hover 变 `--surface-subtle` 且描边加强；active 缩放 0.975。
- 主按钮 `.primary`：陶土底、`--accent-ink` 文字、字重 600；hover 加深并带陶土柔光。
- `.ghost`：无边框、`--ink-3` 文字；`.danger`：错误色文字，hover 用错误浅底；`.small-btn`：高 29px、圆角 8px，用于卡片内操作。
- `.segmented`：轨道 `--surface-2`、圆角 11px、3px 内边距；激活项象牙底 + 轻阴影 + 600 字重（周期选择、状态子标签、Token/费用切换）。
- 按钮均带明确 `:focus-visible` 描边；禁用态 `opacity: .45`。

### 6.2 输入与下拉

- 输入框高 32–34px，圆角 10px，`--input-bg` 底、1px `--border`；聚焦时描边陶土 + 3px `--accent-soft` 光环。
- 表单字段 `.field`：标签 12px `--ink-3`，错误文案 `.field-error` 12px `--st-bad`。
- 筛选器统一使用自定义 `DropdownSelect`（`aa-dropdown-*`）：触发器沿用输入框外观，展开菜单为象牙浮层、圆角 13px、`--shadow-pop`、选项圆角 8px、hover `--surface-hover`、选中项加粗并显示陶土勾选；**禁止原生 `<select>` 展开样式**，支持方向键 / Enter / Esc / 点击外部关闭。
- 开关 `.switch`：36×20px 胶囊轨道，选中填 `--cta-bg`，滑块 14px 暖白；禁用半透明。

### 6.3 卡片、标题与 Vibra 外壳

- 基础卡片 `.card` / `.ui-panel`：`--surface-bg`、圆角 16–20px、`--shadow-panel`、padding 20px。
- Vibra 的 `Card/Widget/ChartCard/StatCard` 在外层被扁平化：取消内层嵌套 sheet 与 ring，保留卡片标题条（`CardHeader` 18–20px 顶部内边距）与内容区（10px/20px 底部内边距），视觉上与 `.ui-panel` 一致。
- `PageHeader`（compact）：左侧衬线页面标题（+ 可选描述）与右侧操作按钮同一行，不额外画底线；`SectionHeader` 用于区块标题（18px 衬线）与右侧操作。
- 卡片标题条不重复堆叠：例如用量页 `ChartCard` 自带「按天趋势」+ 右侧 Token/费用分段切换；Token 分布用 `Widget`；工具/模型占比用 `Widget`。
- 空态 `.empty-state`：居中、衬线 18px 标题 + 说明 + 操作；未登录引导放在带 `--hero-glow` 的 `.ui-panel` 中。

### 6.4 数据展示

- `.badge`：胶囊小标签，语义色：`.ok` / `.warn` / `.err` / `.muted` / `.accent`。
- `.banner`：全宽提示条（错误/警告/信息），左侧图标或文字 + 右侧小按钮；`.message`：行内成功/错误/信息文案（12.5px）。
- `.kv`：两列 key/value 信息表，key 为 `--ink-3`，value 为 `--ink-1`，长路径允许换行。
- `.data-table`：表头暖色 subtle 底、11.5px 500 灰色字；行高 ~14px 上下内边距、细分隔线；hover 行使用 `--surface-subtle`；数字列右对齐并使用等宽 `tabular-nums`。
- `.table-wrap`：窄窗口允许横向滚动，不挤压列宽；在 ≤1120px 时压缩单元格内边距与价格输入宽度。

### 6.5 专用组件

- **Codex 账号**：所有账号平等，统一使用同一张完整额度卡片（名称就地重命名、当前/Pro 徽标、切换/删除按钮）+ 双列额度仪表（5 小时窗口 / 7 天周额度），细进度条 + 剩余百分比 + 语义色（>50% 正常、20–50% 偏低、<20% 危险）；不区分「主/备用账号」表格，当前选中的账号固定排在最上方并显示「当前」徽标。重置时间显示精确到分钟的本地时间（`YYYY-MM-DD HH:mm`），不再使用相对倒计时。
- **模型定价**：搜索/新增工具栏（无说明文字）+ 6 列表格（模型与生效状态、4 档单价、操作）；**模型列表按 Token 用量降序排列**（通过 `get_usage(period=all)` 的 `options.models` 排序，无用量模型保持原序置后）；单价使用无边框 `.ledger-input`（hover 显底、dirty 用陶土浅底与陶土文字、invalid 错误描边）；底部出现保存条；模型编辑器包含谷价 4 项、峰价开关与 4 项、IANA 时区、峰价时段卡片（周一到周日胶囊按钮 + 起止 HH:mm + 移除/添加），以及 `<details>` 定价历史。
- **运行状态**：分段只有「总览 / 日志」；总览先显示两张 `.status-card`（Connector / 设备与账号），下方直接展示运行时区块（SectionHeader + 折叠卡片 `.runtime-card`：标题 / 类型 / 状态徽标 / 可配置字段 / 保存）；日志页为 `.logs-card`（搜索过滤 + 暂停/刷新 + 双栏 `stdout/stderr` 与 `trace` 深色日志框 `--log-bg`）。
- **系统设置**：`SettingsLayout` 五个分区：账号、服务器、设备、Connector、应用；应用页含开机自启开关、三选一外观模式卡片（跟随系统/浅色/深色）与应用信息。
- **命令面板**：居中 520px 象牙浮层，`Ctrl/Cmd+K` 唤起，↑↓ 选择、Enter 执行、Esc 关闭；项目包括 5 个页面跳转与明暗主题切换。
- **Toast**：固定右下角（24px 边距）、最大宽度 420px 的深色胶囊 `.toast`（`--tooltip-bg` + `--tooltip-ink`，圆角 10px），左侧 6px 语义色条（成功绿 / 错误红 / 信息陶土），3.2 秒自动消失。

## 7. 图表设计系统（bklit UI）

- **配色**：使用第 3.5 节的 `--chart-1..5`，按 Agent 固定映射；折线、占比条同色。图表内部网格线 `--border`，坐标标签 `--ink-3`，悬停十字线 `--ink-3`。按天趋势不显示底部图例（图例行已删除，Agent 归属通过悬停提示识别）。
- **按天趋势**：`ComposedChart` + 1 个浅色 `SeriesBar`（当日总量，`color-mix(in oklab, var(--ink-4) 32%, transparent)`，在折线下方不遮挡）+ 最多 5 条 `Line`（对应 Agent，`curveMonotoneX`，线宽 2）；`Grid` 仅水平线；`XAxis` 显示 `MM-DD` 标签；`YAxis` 4 个刻度；`ChartTooltip` 提供十字线、日期胶囊、各线圆点与中文提示（日期 + 总用量 + 各 Agent 数值）。
- **指标切换**：卡片右上 `Token / 费用` 分段按钮；切换时重算同一份数据行（`total` 与每条线的 `tokens/cost`），轴格式化随值变化（`fmtTokens` / `¥` 紧凑格式）。
- **筛选联动**：上方 Agent / 模型筛选传入 `get_usage`，只渲染有数据的 Agent 线；无数据时显示空态。
- **Token 分布**：`PieChart` 环形图（内径 31、外径 56、`padAngle .04`、`cornerRadius 5`、hover 外扩），三色为 `--aa-split-input/cache/output`；中心静止时只显示总数值（不显示「分项合计」字样），hover 时显示对应项名与数值；图例行显示数值与占比，并支持与扇区双向 hover。
- **响应式**：趋势图固定 260px 高、`ParentSize` 自适应宽度；`aspectRatio=""` 填充容器；宽屏 8/4 并排，窄屏上下堆叠。

## 8. 页面结构规范

1. **用量统计**：`PageHeader`（左标题，右周期分段 + 刷新）→ Agent/模型 自定义下拉筛选 → 4 等列 KPI（总 Token / 总费用 / 缓存命中率 / 调用次数）→ 12 栅格（按天趋势 8 + Token 分布 4）→ 工具占比 6 + 模型占比 6。
2. **Codex 账号**：`PageHeader`（右：添加账号 / 导入 / 导出 / 刷新额度）→ 登录状态条 → 全部账号的等权额度卡片列表（当前账号排最前，其余账号带切换按钮）。
3. **模型定价**：`PageHeader`（右：刷新，无页面说明）→ 列表视图（按 Token 用量降序）或编辑器视图（返回列表、谷价/峰价编辑、保存、历史折叠）。
4. **运行状态**：`PageHeader`（右：总览/日志 分段 + 刷新）→ 总览（Connector/设备双卡 + 运行时区块）或日志双栏。
5. **系统设置**：`PageHeader` → `SettingsLayout`（左侧分区导航，右侧对应设置卡片）。

## 9. 主题、交互与无障碍

- **主题**：仅在设置-应用页提供「跟随系统 / 浅色 / 深色」三选一（只显示标题，无副说明）；`system` 时监听 `prefers-color-scheme` 自动切换。
- **快捷键**：`1–5` 切换页签（输入框聚焦时禁用）；`Ctrl/Cmd+K` 打开/关闭命令面板；面板内 `Esc`/`↑`/`↓`/`Enter`。
- **焦点与语义**：下拉、按钮、命令项均支持键盘；`aria-label`、`aria-expanded`、`aria-current`、`aria-pressed`、`role="listbox/option/tab"` 与 `role="dialog"` 完整标注。
- **滚动条**：6px 宽、`--border-strong` 滑块、hover 变 `--ink-3`。
- **减少动效**：`prefers-reduced-motion` 下禁用页面进入动画与全局 transition。

## 10. 动效

- 页面进入：`fadeSlide 210ms var(--ease-out)`（上移 5px + 淡入），由 `.page-enter` 触发。
- 卡片/列表面板：hover 底色过渡 150ms；进度条宽度过渡 300ms；主按钮 hover 有柔光与描边变化，active 轻微缩放。
- 图表：保留 bklit 自带的入场揭示与数据切换补间；静态数据不添加循环动画；支持 `prefers-reduced-motion`。
- 浮层（下拉、命令面板、Toast）：150–180ms `fadeSlide`；不添加弹跳/发光。

## 11. 维护约定（桌面端）

- **Do**：颜色、圆角、间距、阴影优先引用 `desktop/ui/style.css` 的 CSS 变量；Vibra 组件只通过 Token 映射适配暖色体系，不要直接套用其默认冷色或修改组件内部语义。
- **Do**：新增卡片使用 `.ui-panel` 或 Vibra 的 `Widget` / `ChartCard` / `StatCard`（会被统一扁平化），保持 16–20px 圆角与 20px 内边距。
- **Do**：五个 Agent 的配色固定使用 `--chart-1..5`（codex / antigravity / dsh / trae / 小浣熊），并同时用于图例、折线、占比条；环形图使用独立三项色。
- **Do**：新增交互控件支持键盘与 `:focus-visible`；破坏性操作沿用既有确认/错误态样式。
- **Don't**：不要使用原生 `<select>` 或系统默认弹出层；不要引入 Vibra 默认字体/冷色主题；不要重新加回已删除的侧栏副标题、快捷跳转按钮、版本号、导航数字角标、侧栏主题切换、页面副标题/说明（用量/Codex/定价/状态/设置）、定价提示文案、KPI 小字说明、趋势卡片副标题、趋势图例、环形图中心「分项合计」字样、Codex 备用账号表格与最近使用文案、运行时的「重新发现/运行时」独立子标签、设置项副说明与自动启动/退出说明。
- **Don't**：不要在 `desktop/ui/` 中恢复旧的 `app.js` 命令式 DOM 渲染；所有页面状态与渲染放在 `desktop/charts/src/` 的 React 组件中。

---

# 第二部分：Android 客户端（Quiet Monochrome Editorial，既有规范）

> 记录 Android 客户端采用的视觉语言、Design Token、排版、空间与触控规范、组件结构与动效参数。
> 实现以 `android/app/src/main/java/com/agentary/app/ui/designsystem/` 为准。

## 1. 设计哲学：Quiet Monochrome Editorial（克制单色编辑风）

Agentary 是一款面向开发者的自托管移动工作台，核心气质为 **冷静、克制、高信息密度但零视觉噪音**：

1. **单色为主，信号色只在必要时出现**：界面 90% 以上由中性纸白 / 曜石黑与极细 `1px` 描边构成；绿、琥珀、红三种语义色仅用于表达**实时状态、高优审批、硬件预警与危险操作**，绝不用于装饰性渐变或无意义彩色标签。
2. **扁平单层海拔（Single Elevation）**：主页面不堆叠重阴影或玻璃拟态，卡片统一使用 `.aa-surface-card`（实底 + `1px` hairline 边框 + 浅色极微阴影 / 深色零阴影）；仅模态弹窗与底部抽屉使用遮罩与浮层海拔 (`--aa-surface-elevated`)。
3. **操作直达与渐进披露**：高频关键决策（如「待批准执行」）直接浮出至首页首屏可操作；低频高级参数（模型/推理强度/权限、筛选器）收敛进底部抽屉 (`ModalBottomSheet`)。
4. **移动优先的触控人体工学**：所有可点击图标与按钮最小触控热区不小于 `44 × 44px`，严格预留安全区与悬浮按钮防遮挡空间。

---

## 2. 色彩系统与 Token（Android 实现见 `ui/designsystem/Theme.kt`）

颜色通过 Token 引用，深色模式由 `AgentaryColors` 切换。

### 2.1 表面层级（Surface Ladder）

| Token | 浅色 Light | 深色 Dark | 用途 |
| :--- | :--- | :--- | :--- |
| `--aa-canvas` | `#f7f7f5` | `#0b0b0d` | App 主画布背景、顶栏/底栏底色 |
| `--aa-surface` | `#ffffff` | `#131317` | 常规卡片、列表容器 (`.aa-surface-card`) |
| `--aa-surface-elevated` | `#ffffff` | `#1a1a20` | 模态确认框、底部抽屉 (`ModalBottomSheet`) |
| `--aa-subtle` | `#eeeeea` | `#1c1c22` | 次级按钮底色、内凹轨道 (`.aa-recess`)、Hover 反馈 |
| `--aa-well` | `#f2f2ee` | `#15151a` | 代码块/命令预览凹槽、附件预览底色 |
| `--aa-border` | `rgba(17, 17, 19, 0.085)` | `rgba(255, 255, 255, 0.085)` | 常规 `1px` 分割线与卡片描边 |
| `--aa-border-strong` | `rgba(17, 17, 19, 0.16)` | `rgba(255, 255, 255, 0.155)` | 聚焦边框、抽屉顶部描边、弹窗边框 |

### 2.2 文字层级（Text Ladder — 均满足 WCAG AA ≥ 4.5:1）

| Token | 浅色 Light | 深色 Dark | 用途 |
| :--- | :--- | :--- | :--- |
| `--aa-ink` | `#111113` | `#f5f5f7` | 主标题、核心数值、选中态文字 |
| `--aa-ink-soft` | `#323238` | `#d4d4dc` | 正文段落、次级按钮标签、图标主体 |
| `--aa-muted` | `#5a5a63` | `#9c9ca8` | 辅助说明、时间戳、分区小标题、1 行会话摘要 |
| `--aa-faint` | `#6c6c75` | `#848492` | 离线态提示、弱元数据、非活跃图标 |

> **深色模式补偿原则**：深色下禁止使用低于 `#848492` 的灰字承载可读文案，以保证户外强光移动端可读性。

### 2.3 主行动色（Monochrome Primary CTA）

| Token | 浅色 Light | 深色 Dark | 用途 |
| :--- | :--- | :--- | :--- |
| `--aa-accent` | `#111113` | `#f5f5f7` | 主按钮、悬浮 FAB、选中态 Tab 胶囊 (`.aa-accent-button`) |
| `--aa-accent-ink` | `#ffffff` | `#0b0b0d` | 主按钮内文字与图标反色 |
| `--aa-accent-soft` | `rgba(17, 17, 19, 0.065)` | `rgba(255, 255, 255, 0.09)` | 图标按钮 Hover 底色、轻量选中态 |

### 2.4 语义信号色（Disciplined Semantic Signals）

| 语义 | 主色 Light / Dark | 浅底 Tint Light / Dark | 描边 Border Light / Dark | 适用场景 |
| :--- | :--- | :--- | :--- | :--- |
| **Live（在线/运行）** | `#15803d` / `#34d399` | `rgba(21,128,61,0.08)` / `rgba(52,211,153,0.11)` | — | 设备在线点、运行中状态、正常健康进度条 |
| **Warm（审批/预警）** | `#b45309` / `#fbbf24` | `rgba(180,83,9,0.065)` / `rgba(251,191,36,0.085)` | `rgba(180,83,9,0.24)` / `rgba(251,191,36,0.28)` | 待批准卡片 (`.aa-approval-surface`)、温度/内存偏高预警 |
| **Danger（危险/错误）** | `#b91c1c` / `#f87171` | `rgba(185,28,28,0.075)` / `rgba(248,113,113,0.11)` | `rgba(185,28,28,0.24)` / `rgba(248,113,113,0.28)` | 删除/解绑确认、出错状态、严重过热/过载 |
| **Info（中性信息）** | `#3f3f46` / `#a1a1aa` | — | — | 中性系统标签与辅助图标 |

### 2.5 硬件遥测语义阈值（`getMetricSeverity`）

| 指标 | 正常 (`normal`) | 警告 (`warn` · 琥珀) | 危险 (`danger` · 红) |
| :--- | :--- | :--- | :--- |
| CPU | `< 75%` | `75% – 89%` | `≥ 90%` |
| 内存 | `< 78%` | `78% – 89%` | `≥ 90%` |
| 温度 | `< 72°C` | `72°C – 84°C` | `≥ 85°C` |
| 电量（未插电） | `> 25%` | `16% – 25%` | `≤ 15%` |

---

## 3. 字体与排版系统

### 3.1 字体栈

- **UI 与正文 (`--font-sans`)**：`"Plus Jakarta Sans", "Noto Sans SC", -apple-system, BlinkMacSystemFont, sans-serif`
- **数据、路径、命令与代码 (`--font-mono`)**：`"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, monospace`
- **数字对齐**：所有百分比、温度、时钟、内存容量、计数徽标**必须**同时添加 `font-mono tabular-nums`，杜绝实时刷新时数字横向抖动。

### 3.2 字号阶梯

| 角色 | 字号 & 字重 | 字距 / 行高 | 典型位置 |
| :--- | :--- | :--- | :--- |
| 页面标题 / 品牌名 | `15px–16px` `font-semibold` | `tracking-[-0.02em]` | 顶栏标题、设备名、会话名 |
| 卡片主标题 / 弹窗标题 | `14px–15px` `font-semibold` | `leading-snug` | 审批标题、会话行标题、弹窗标题 |
| 遥测大数值 | `20px–22px` `font-semibold` `font-mono tabular-nums` | `tracking-tight` | 硬件遥测 CPU / 内存主读数 |
| 常规正文 / 输入框 | `13px–14px` `font-normal` | `leading-relaxed` | 对话气泡、表单输入、弹窗说明 |
| 列表摘要 / 副文本 | `12px–12.5px` | `leading-relaxed` | 首页 1 行会话预览、次级说明 |
| 分区小标题 / 标签 | `11px–11.5px` `font-semibold` / `font-medium` | `tracking-tight` | 分区 Header、状态文字、时间戳、文件路径 |

---

## 4. 空间网格、圆角与触控规范

### 4.1 布局容器

- 手机端占满屏幕，顶栏与底部操作区分别预留系统安全区（刘海与手势条）。原 Web 预览壳层已随前端删除。

### 4.2 间距与圆角规范

- **页面左右内边距**：主内容区统一 `px-4`（16px）；Header 左右 `px-3`（配合 `44px` 图标按钮边缘视觉对齐）。
- **区块垂直间距**：大模块之间 `space-y-4` 或 `space-y-5`；卡片内部紧凑分组 `space-y-2.5` 或 `space-y-3`。
- **FAB 防遮挡留白**：带有右下角悬浮主按钮（如首页 `+ 新会话`）的滚动列表底部**必须**设置 `pb-28`（112px），避免最后一项内容被 FAB 遮挡。
- **圆角层级**：
  - `rounded-lg` (`8px`)：小图标容器、代码/命令内嵌条
  - `rounded-xl` (`12px`)：常规按钮、表单输入框、设备/Agent 选择项
  - `rounded-2xl` (`16px`)：核心卡片 (`.aa-surface-card`)、待审批卡片 (`.aa-approval-surface`)、确认弹窗
  - `rounded-t-[24px]` (`24px`)：底部抽屉 (`ModalBottomSheet`)
  - `rounded-full`：状态指示点、图标按钮热区、Toast、FAB、桌面导航胶囊

### 4.3 触控与无障碍红线

- **最小热区**：所有按钮与图标触发器最小 `44 × 44px`（`w-11 h-11` 或 `min-h-[44px]`）。
- **焦点环**：全站 `button`、`input`、`textarea` 在 `:focus-visible` 时显示 `2px solid var(--aa-ink)`、`outline-offset: 2px`。
- **键盘与关闭**：所有弹窗、底部抽屉、侧边抽屉均通过 `useEscapeKey` 支持 `Esc` 关闭与点击遮罩关闭。
- **可访问名称去重**：同一路由过渡中相邻或嵌套的返回按钮必须提供清晰区分的 `aria-label`（例如会话页顶栏用 `返回上一页`，文件抽屉用 `返回文件列表` / `关闭文件列表`）。

---

## 5. 核心组件与页面设计模式

### 5.1 通用基础组件

1. **毛玻璃顶栏（Frosted Header）**
   - `min-h-[54px] px-3 border-b border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/82 backdrop-blur-xl aa-pt-safe`
2. **下划线式分段标签（Underline Tabs）**
   - 首页（`活跃 / 已归档 / 全部`）与设备详情页会话列表保持完全一致的下划线 Tab 样式，激活态底部 `2px` 指示条使用 `motion.span` + `layoutId` 弹性过渡，不使用笨重的胶囊分段条。
3. **底部抽屉（`ModalBottomSheet`）与二次确认（`ConfirmDialog`）**
   - 所有选择面板、筛选器、更多操作菜单、模型配置均使用 `ModalBottomSheet`（顶部 `36 × 4px` 拖拽条 + 标题 + `44px` 关闭按钮，最大高度 `82%`）。
   - **禁止使用原生 `<select>` 与 `window.confirm`/`window.alert`**。
   - 所有破坏性或高影响操作（删除会话、删除项目、批量归档项目下全部会话、立即关屏、解绑设备）**必须**经过 `ConfirmDialog`，危险操作配左侧 `AlertTriangle` 图标与 `--aa-signal-danger` 主按钮。
4. **顶部轻提示（`PhoneToast`）**
   - 固定于 `top-[62px]` 水平居中（避开底部输入框与 FAB），反色胶囊（`bg-[var(--aa-ink)] text-[var(--aa-canvas)]`），归档类操作必须附带内联「撤销」按钮。
5. **图标规范（Material Icons + `AgentGlyph`）**
   - 图标语义区分：新建项目用文件夹加号，新建会话用加号；模型配置用芯片图标；电源模式用火焰（性能）/ 仪表（平衡）/ 叶子（省电）；Agent 运行时使用 `RuntimeBadgeIcon` 极简无框矢量字形，不套卡通彩色方块底。

### 5.2 五大核心页面结构规范

- **首页（`HomeScreen`）**：
  - 顶部状态条：单行紧凑展示当前在线设备（支持多设备 `1/N` 切换）与 `CPU · 内存 · 温度`（异常项高亮语义色），若存在硬件预警则下方出现轻提示横条。
  - 首屏焦点：若存在待审批任务，顶部渲染暖色微底 `.aa-approval-surface` 卡片（支持多条审批 `1/N` 翻页），展示命令凹槽与直达按钮：`批准执行`（主色大按钮）+ `拒绝`（次级按钮）+ `查看详情 >`。
  - 项目与会话列表：折叠项目卡片内展示会话标题 + **1 行最近内容预览** + 左侧无框 Runtime 图标 + 底部元数据与右侧语义状态点（`待批准` / `运行中` / `未读` / `出错`）；离线设备归属项目/会话显示柔和离线提示。
- **设备详情（`DeviceDetailScreen`）**：
  - **硬件遥测驾驶舱**：采用紧凑 2 列卡片，呈现大号等宽读数 + **局部归一化域（normalized local-domain）SVG 趋势折线图**（带低透明面积填充与实时端点圆点）+ 细比例健康条；避免使用占空间且信息密度低的巨大空心圆环仪表。
  - **电源控制**：`立即关屏` 需二次确认，触发后进入 5 秒冷却并显示「已于 X 秒前 发送熄屏指令」。
  - **批量会话管理**：多选时根据实际勾选的活跃/归档分布精确计算「归档 N 项 / 恢复 N 项」按钮文案与可用状态。
- **新建会话 / 新建项目（`NewSessionScreen`）**：
  - 采用**渐进披露**：将「首个任务（可选）」提升至首屏最上方，随后是工作区项目与 Agent 运行时选择；将模型、推理强度、执行权限折叠为 1 行摘要卡（「模型与执行权限 · 调整 >」），点击后通过 `ModalBottomSheet` 精调。
  - 当所选设备全部运行时均已停止时，给出可操作的引导空态（「前往设备设置开启」）。
- **会话详情（`SessionDetailScreen`）**：
  - **时间线**：用户消息与 Agent 回复层次分明；工具调用、Diff 与命令输出块统一放入 `--aa-well` 凹槽，支持 `overflow-x-auto whitespace-pre` 横向滚动、行号显示与一键复制；附件卡片可点击打开预览弹窗。
  - **审批闭环**：在会话内或首页批准/拒绝后，立即更新审批状态并追加工具执行结果或取消反馈，支持「本会话始终允许」。
  - **输入栏（Composer）**：默认紧凑单行自动增高（`rows={1}` 最高 `120px`）；当会话 `running` 且输入为空时，右下角发送按钮切换为可点击的**停止/中断按钮**（`aria-label="停止当前运行"`），真实中止运行并写入中断记录。
  - **项目文件抽屉**：严格按当前 `session.projectId` 读取文件列表（无文件则展示空态，禁止静默回退到其他项目），支持代码预览与一键「引用到对话 (`@file`)」。
- **个人设置抽屉（`ProfileDrawer`）**：
  - 左侧滑出，展示连接状态与外观模式（跟随系统 / 浅色 / 深色；选「跟随系统」时明确标注当前生效的浅色或深色状态）。

---

## 6. 动效参数（Android 实现见 `ui/designsystem/AAMotion.kt`）

交互动效在系统开启「减少动态效果」时自动降级为瞬时切换：

| 常量名 | 参数 | 适用场景 |
| :--- | :--- | :--- |
| `SPRING_SNAPPY` | `stiffness: 500, damping: 36, mass: 0.72` | Tab 下划线、胶囊指示器、确认弹窗、Toast、微交互 |
| `SPRING_NAVIGATION` | `stiffness: 390, damping: 34, mass: 0.85` | 页面级 Push / Pop 切换（配合 `returnTo` 返回栈） |
| `SPRING_SHEET` | `stiffness: 420, damping: 36, mass: 0.8` | 底部抽屉滑入滑出 |
| `SPRING_ACCORDION` | `duration: 0.24, ease: [0.16, 1, 0.3, 1]` | 项目折叠展开、工具输出卡片折叠 |

按钮按压统一使用轻触缩放 `whileTap={{ scale: 0.92 }}`（图标按钮）或 `whileTap={{ scale: 0.97 }}`（卡片/主按钮）。

---

## 7. 历史迭代检查清单（记录，非强制）

- **Do**：始终使用 `--aa-*` Token 与 `.aa-surface-card` / `.aa-approval-surface` / `.aa-accent-button` 语义类。
- **Do**：所有实时数字与代码路径使用 `font-mono tabular-nums`；所有破坏性操作接入 `ConfirmDialog`；所有可撤销操作接入带「撤销」的顶部 `PhoneToast`。
- **Do**：页面跳转维护 `returnTo` 返回栈（例如 首页 → 设备详情 → 返回首页），不硬编码返回目标。
- **Do**：新增底部抽屉与弹窗一律复用 `ModalBottomSheet` / `ConfirmDialog`，确保 `44px` 触控热区、安全区与 `Esc` 关闭。
- **Don't**：不要引入品牌外的高饱和渐变、发光阴影、厚左边框警告条或卡通彩色图标盒。
- **Don't**：不要在底部放 Toast（会遮挡输入框和 FAB），也不要在滚动页忘记加 `pb-28` 避让 FAB。
- **Don't**：不要引入全局搜索框或原生 `<select>` / `window.confirm`。
