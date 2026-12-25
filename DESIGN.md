# Agentary — 界面设计参考 (`DESIGN.md`)

> 本文记录当前线上两端的视觉语言：**两端共用暖羊皮纸体系（Warm Alabaster Parchment）**，第一部分为桌面端实现，第二部分为移动端适配。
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
- **系统设置**：`SettingsLayout` 四个分区：账号、设备、Connector、应用（固定服务器地址，不提供切换页；设备页含重新绑定与服务迁移）；应用页含开机自启开关、三选一外观模式卡片（跟随系统/浅色/深色）与应用信息。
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

# 第二部分：Android 客户端（暖羊皮纸移动端适配）

> 视觉语言与桌面端同源：暖白画布、象牙卡片、陶土强调、文学衬线、低饱和 Agent 数据色；
> 针对手机做尺寸、触控与安全区适配。实现位于
> `android/app/src/main/java/com/agentary/app/ui/designsystem/`。

## 1. 设计哲学

1. **同一套暖色体系**：画布 `#F4F1EA`、象牙卡片 `#FFFEFB`、暖咖深色 `#181614 / #211E1B`；不使用冷蓝灰与纯黑 CTA。
2. **陶土只做强调**：`accent` `#C96442`（深色 `#DF7B57`）用于主按钮、选中态、链接、焦点环与主操作；图标、描边和常规状态保持暖灰。
3. **衬线收敛，无衬线承担层级**：衬线只用于页面标题（`pageTitle`）、登录/空态大标题（`display`）与品牌字（`wordmark`）；区块、卡片、列表项与多数弹窗标题统一使用 Plus Jakarta Sans 600；大号 KPI 与遥测读数使用 Fraunces，路径、价格、时间、行内数字使用 JetBrains Mono `tnum`。
4. **单层象牙卡片与细分割列表**：常规卡片 16dp 圆角 + 1dp 暖色描边 + 极轻暖影；大面板/空态 20dp 圆角，可在右上角使用陶土径向柔光（`--hero-glow`）；列表优先用细分割线与留白，而不是每行套一张卡片。
5. **状态色先于装饰**：设备遥测正常读数使用绿色 `signalLive`，仅超阈值才切换 `signalWarm` / `signalDanger`；陶土色只用于主操作、选中态与图表强调。
6. **移动端触控优先**：保留 44dp 最小热区、系统安全区、底部抽屉、顶部 Toast 与 FAB 底部避让；不复制桌面端的固定宽侧栏。
7. **单职责且对齐桌面**：首页只看未归档会话，设备页只看实时状态，用量页复刻桌面报表，会话详情聚焦对话；不新增桌面端独有的 Codex 账号、运行状态或独立模型定价页（模型定价放在用量页「更多」）。

## 2. 色彩系统（`Theme.kt`）

浅色 / 深色成对定义在 `AgentaryColors`，全部通过 `LocalAAColors` 取色。

| 角色 | Light | Dark |
| --- | --- | --- |
| `canvas` | `#F4F1EA` | `#181614` |
| `sidebar`（导航抽屉） | `#ECE8DF` | `#13110F` |
| `surface` | `#FFFEFB` | `#211E1B` |
| `well` / 代码凹槽 | `#F7F4EE` | `#1C1A17` |
| `subtle` / 分段轨道 | `#EAE5DB` | `#2A2622` |
| `surfaceHover` | `#F1ECE3` | `#2E2A25` |
| `activeNav` | `#FFFEFB` | `#292521` |
| `input` | `#FFFEFB` | `#1A1815` |
| `border` | `rgba(45,38,28,.085)` | `rgba(255,244,230,.085)` |
| `borderStrong` | `rgba(45,38,28,.16)` | `rgba(255,244,230,.16)` |
| `ink` | `#1D1A16` | `#F4EFE7` |
| `inkSoft` | `#4A443C` | `#C2B9AC` |
| `muted` | `#787166` | `#8F877B` |
| `faint` | `#A79F93` | `#605A51` |
| `accent` | `#C96442` | `#DF7B57` |
| `accentSoft` | `rgba(201,100,66,.10)` | `rgba(223,123,87,.15)` |
| `accentBorder` | `rgba(201,100,66,.28)` | `rgba(223,123,87,.36)` |
| `accentInk` | `#FFFEFB` | `#171310` |
| `signalLive`（在线/正常/遥测正常） | `#2F7A52` | `#5CC48B` |
| `signalWarm`（审批/遥测偏高） | `#B86E1D` | `#EAB056` |
| `signalDanger`（危险/错误） | `#BD3E37` | `#EB726B` |
| `tooltipBg` / `tooltipInk` | `#221E1A` / `#FAF7F2` | `#2A2520` / `#F5F0E8` |

设备遥测（首页健康条与设备详情）正常读数一律使用 `signalLive`；仅读数超过 Warm/Danger 阈值时才切换为 `signalWarm` / `signalDanger`，不再用陶土色表示正常值。

Material `ColorScheme` 同步映射：`primary = accent`、`background = canvas`、`surfaceVariant = subtle`、
`outline = borderStrong`、`error = signalDanger`，不保留 Material 默认紫灰。

### 2.1 Agent 与图表数据色

| 用途 | Light | Dark |
| --- | --- | --- |
| codex (`chart1`) | `#2B2521` | `#DBD7D0` |
| antigravity (`chart2`) | `#9279D8` | `#A48CEC` |
| dsh (`chart3`) | `#5FB6E2` | `#6CC3EF` |
| trae (`chart4`) | `#2D6D42` | `#5A9E6E` |
| 小浣熊 (`chart5`) | `#D871A1` | `#ED83B4` |
| 输入 / 缓存 / 输出 | `#DA8663` / `#4CB2A8` / `#8B77C7` | 同左 |

`AAChartPalette` 按工具 key 固定解析颜色（codex / antigravity / dsh / trae / raccoon，未知 key 回退服务端 shade），
趋势折线、趋势读数、排行占比条共用同一解析；Token 分布环形图使用 `splitInput` / `splitCache` / `splitOutput` 三色。

## 3. 字体与排版（`AATypography.kt`）

- **Noto Serif SC**（`AAFont.Serif`）：仅用于页面标题（`pageTitle`）与登录/空态大标题（`display`）。
- **Fraunces**（`AAFont.SerifDisplay`）：品牌字 `AAWordmark`（`wordmark`）、大号 KPI `heroValue` 与遥测 `metricValue`。
- **Plus Jakarta Sans**（`AAFont.Sans`）：正文、摘要、标签、区块/卡片/列表标题、弹窗与消息正文。
- **JetBrains Mono**（`AAFont.Mono`）：路径、命令、价格、时间、行内数字与 `numericLarge`，全部 `tnum`。

衬线只保留在页面标题、品牌与登录/空态大标题（少量弹窗标题沿用 `pageTitle`）；列表项、卡片、区块与多数弹窗/抽屉标题统一使用无衬线半粗体。

| 样式 | 规格 | 用途 |
| --- | --- | --- |
| `display` | Noto Serif SC 24sp / 32sp，600，-0.02em | 登录、空态大标题 |
| `pageTitle` | Noto Serif SC 20sp / 26sp，600，-0.02em | PageHeader、详情页顶栏 |
| `sectionTitle` | Plus Jakarta Sans 14sp / 20sp，600 | 区块标题、底部弹窗与确认弹窗标题 |
| `cardTitle` | Plus Jakarta Sans 14.5sp / 20sp，600 | 卡片标题、弹窗内标题 |
| `rowTitle` | Plus Jakarta Sans 14.5sp / 20sp，600 | 列表项/项目行标题 |
| `heroValue` | Fraunces 24sp / 28sp，500，`tnum` | 用量页大号 KPI |
| `metricValue` | Fraunces 18sp / 22sp，500，`tnum` | 遥测读数、指标卡 |
| `body` | Plus Jakarta Sans 13sp / 19sp，400 | 正文、控件、输入框 |
| `secondary` | Plus Jakarta Sans 12sp / 17sp，400 | 摘要、副文本 |
| `caption` | Plus Jakarta Sans 11sp / 14sp，500 | 状态文字、时间戳、元信息 |
| `label` | Plus Jakarta Sans 10.5sp / 14sp，600，tracking 0.05em | 分组标签、表头、eyebrow |
| `wordmark` | Fraunces 20sp / 24sp，600，-0.02em | 抽屉品牌名 |
| `numericLarge` | JetBrains Mono 13sp / 17sp，500，`tnum` | 金额、Token 等指标 |
| `numeric` | JetBrains Mono 11.5sp / 15sp，500，`tnum` | 行内数字（CPU · 内存 · 温度） |
| `code` | JetBrains Mono 11.5sp / 17sp，`tnum` | 路径、命令、代码块 |
| `reading` | Plus Jakarta Sans 14.5sp / 22sp，400 | Agent 回复正文 |
| `readingCompact` | Plus Jakarta Sans 13sp / 20sp，400 | 展开的推理/紧凑正文 |
| `bubble` | Plus Jakarta Sans 14sp / 21sp，400 | 用户消息气泡、输入框 |

## 4. 空间、圆角与组件（`AATokens.kt` / 共用组件）

- 页面左右内边距 16dp，顶栏 12dp，最小触控 44dp；卡片内边距 16dp、卡片间距 12dp、页面区块间距 16dp、大面板内边距 18dp。
- 圆角：小徽标/图标容器 7dp、控件 10dp、卡片/确认弹窗 16dp、大面板 20dp、底部抽屉顶部 24dp。
- **AASurfaceCard / AASurfacePanel**：象牙底、1dp 暖色描边、浅色 1dp 暖影（深色 0dp）；Panel 20dp 圆角并支持 `glow`。
- **AAButton**：Primary 陶土底 + `accentInk`；Secondary 象牙底 + 描边；Ghost `muted`；Danger `signalDanger` + `onDanger`；高 44dp、圆角 10dp。
- **AASegmentedControl**：`subtle` 轨道（11dp 圆角、上下 4dp 内缩）+ 激活象牙底轻影与细描边；用于外观三选一、用量周期、Token/费用等。
- **AAChip**：选中 `accentSoft` 底 + `accentBorder` + `accent` 字；未选中象牙底 + 描边；视觉高 36dp，保留 44dp 触控。
- **AASwitch**：32×20dp 轨道（44dp 触控），开启轨道 `accent`，关闭轨道 `subtle`，14dp 暖白滑块。
- **AATextField**：48dp 高、`input` 底、10dp 圆角；标签 `caption` `muted`，聚焦陶土描边，错误 `signalDanger`。
- **AADropdownMenu**：象牙浮层 13dp 圆角、浅色 8dp 暖影；选中项加粗 + 陶土勾选，选项悬停 `surfaceHover`。
- **AABottomSheet**：`raisedSurface` 容器、顶部 24dp 圆角、`sectionTitle` 标题、暖黑遮罩；列表项最小 52dp。
- **AAConfirmDialog**：象牙 16dp 面板、`sectionTitle`（无衬线）标题、`body` 正文、取消/主操作等宽按钮；危险操作显示 `signalDanger` 图标与危险按钮。
- **AAToast**：顶部居中避开 Composer/FAB；最大宽 340dp、最小高 44dp；`tooltipBg` 底 + `tooltipInk` 字 + 10dp 圆角 + 左侧 4dp 语义色条；支持内联撤销。
- **AAUnderlineTabs**：激活指示条 `accent`，选中字 `ink`，未选中 `muted`（保留组件，当前主要页面已改用分段控件）。
- **AAWordmark**：Fraunces 20sp/24sp 600，不再使用手写体。
- **AppEmptyState**：`AASurfacePanel(glow = true)` + `sectionTitle` 短标签 + 陶土主按钮，不再使用旧插画或引导长句。
- **AAMetricCard**：紧凑遥测读数卡（标签 + Fraunces 读数 + 可选副信息），正常值 `signalLive`，超阈值切换 `signalWarm` / `signalDanger`；不渲染 sparkline、进度条或健康条。

## 5. 左侧导航抽屉

`ProfileSettingsDrawer` 复刻桌面侧栏：

1. 品牌 `AAWordmark` + 关闭按钮。
2. 分组导航：小号 `label` 分组标签（**工作区**：会话、项目；**分析**：用量，仅在可用时显示；主入口为会话、项目、用量、设置，设备状态由首页顶栏与健康卡进入）；导航行高 48dp，激活项 `activeNav` 底 + 细描边 + 轻影 + 陶土图标与文字。
3. **设置**分组：外观（跟随系统 / 浅色 / 深色三选一分段）、会话通知开关、归档会话（进入 `ArchivedSessionsScreen`）、退出登录（确认弹窗）。
4. 底部固定身份卡（头像 + 名称 + 服务器标签，无顶部分隔线），点击进入账号详情。
5. 抽屉宽 `min(320dp, 86%)`，底色 `sidebar`，保留状态栏/导航栏安全区；不显示说明性文案。
6. 首页顶部左侧为菜单按钮（`nav_open`），设备页与用量页同样提供菜单入口；详情页保留返回按钮。用量返回回到进入前目的地，不重开抽屉。

## 6. 页面结构

- **首页**：顶栏（菜单 + 衬线「会话」+ 设备入口，右上有在线绿点）→ 离线/陈旧提示（仅异常时，短状态 + 重试）→ 待审批卡（仅存在时，`HomeApprovalCard` 分页 `1/N` + 打开/下一个）→ 紧凑设备健康卡（象牙控件卡两行：在线点 + 绑定设备名；下行 `内存 · 温度 · 电池 · 风扇` 读数，无 CPU、无预警条）→ 单列表（显示全部项目，除非手动删除；项目行 + 展开后的未归档会话，默认折叠且展开/收起状态持久化；项目右侧拖拽手柄支持手动排序并持久化；项目名旁运行中黄灯、跑完未打开绿灯；不再有置顶区、未分组会话或活跃/归档/全部标签）→ 陶土胶囊 FAB。项目菜单含编辑、置顶、归档会话、删除项目。会话行两行结构：Agent 图标 + 单行标题（`rowTitle`），第二行元信息（Agent · 时间 · 置顶/离线 + 状态点），行间细分割线；列表底部保留 FAB 避让。
- **设备**：列表页为顶栏（菜单/返回 + 衬线「设备」）+ 象牙列表卡（设备行：名称 + 在线状态点 + 在线 Agent 数 + 右箭头，细分割线）；详情页 54dp 顶栏（返回 + 设备名 + 更多）→ 系统指标（2×2 紧凑读数卡：风扇/内存/温度/电池，标签在上、Fraunces 读数在下、可选副信息；正常绿色、超阈值变色，无 CPU、无 sparkline/健康条）→ Agents 区（已接好的 Agent 状态行 + 启停开关，无添加/配置/重命名/删除入口）。详情页不显示会话列表；「更多」底部弹窗承载打开电脑应用、电源控制（保持唤醒/显示器/电源方案）、设备设置（关机确认开关）、重命名、删除；设备页内不内嵌电源/设置区、会话筛选标签、批量选择与归档全部，删除走确认弹窗。
- **用量**：与桌面端同构——顶栏（菜单/返回 + 衬线「用量统计」+ 刷新 + 更多）→ 周期分段（横向滚动：今天 / 7 天 / 30 天 / 90 天 / 全部 / 自定义）→ Agent/模型自定义下拉（选中 Agent 后模型选项联动过滤）→ 2×2 KPI（总 Token / 总费用 / 缓存命中率 / 调用次数，小标签 + 大号数值）→ 按天趋势卡（今日为今日分时；标题条右侧 Token/费用分段；浅色总量柱 + Agent 固定色折线 + 水平网格 + 点击/拖动读数，不堆叠底部图例）→ Token 分布环形图（输入/缓存/输出三色 + 数值占比列表，中心显示总量或选中项）→ 工具消耗排行（序号 + 名称 + 费用 + 细占比条 + 百分比，点击行切换筛选）→ 模型消耗排行（同构，展示 Agent · 模型）。「更多」仅保留「模型定价」与「自定义日期」；模型定价保留台账式 Mono 输入与底部保存条。已删除预算/预算编辑、热力图、历史日账单、最大会话、峰谷组件、总览卡、展示设置、渠道/分组、导入导出。
- **会话详情**：48dp 顶栏（返回 + 单行无衬线标题 ≤16sp + 更多菜单收纳文件浏览/朗读最新回复/打开父会话，仅可用时出现）→ 消息区：Assistant 正文直接排在画布上（`reading` 14.5/22 无衬线），Markdown 标题无衬线加粗且 ≤16sp；用户消息为右对齐淡底（`surface-2`）16dp 圆角气泡（`bubble` 14/21，内边距 10×12dp）；推理/工具/命令/Diff/子智能体默认折叠为紧凑摘要行（图标 + 摘要 + 箭头，点击展开），展开详情使用 `well` 凹槽 + Mono → 底部按需显示阻塞审批、队列、目标、计划、恢复、原生历史面板，无内容时不占位；输入卡为象牙 16dp 圆角（附件入口 + 输入框 + 模型/权限胶囊 + 发送/停止），运行中发送按钮变危险红停止。已删除会话用量条、费用条与用量弹层。
- **新建会话/项目**：54dp 顶栏（返回 + 可编辑 `pageTitle` 标题）→ 首任务输入 → Agent 选择卡（默认使用已绑定电脑，不显示设备选择）→ 模型与权限摘要行（点击打开底部弹窗）→ 工作区/项目选择 → 底部陶土主 CTA；空态/加载态只显示一句短标签 + 操作按钮，底部保留安全区。
- **归档会话**：顶栏（返回 + 衬线标题 + 刷新）+ 项目选择器 + 项目分组/会话行（时间 + 恢复按钮）；空态只显示短标签与重试/加载更多，无引导文案。
- **项目**：独立主入口页，列出项目名称 / 工作区路径，支持新建会话、编辑、置顶、归档会话与删除项目（复用首页项目菜单与确认弹窗）。
- **登录/授权**：`AASurfacePanel(glow)` 承载 `AAWordmark` + `display` 标题与登录按钮，无说明句；QR/服务器设置沿用象牙卡片与陶土 CTA。
- **文件预览**：应用内卡片/代码块使用暖 Token；`PreviewHtml` 的文档纸面为 `#FFFEFB`、暖色边框、陶土链接、衬线标题，表格/代码块使用 `#F7F4EE` 凹槽。

## 7. 文案规范

- 不保留解释性/引导性文案：页面副标题、设置说明、帮助长句、空态引导句、输入提示说明、旧模块提示语均已删除。
- 只保留错误文案、状态短词（加载/离线/权限/审批等）、操作标签与按钮，以及必要的安全提示（破坏性确认标题与单行后果）。
- 空态使用「一句短标签 + 操作按钮」；加载中与失败直接使用短状态词；输入框 placeholder 使用短标签（如「描述任务」「输入消息」）。
- Runtime config 表单只显示字段标签与校验错误，不再显示 `runtime_config_*_description` 说明副文本；命令建议只保留命令标题与参数提示，不显示解释性副标题；扫码帮助保留两行紧凑步骤。
- 通知与晨报文案保持短句：晨报正文为「%d 个运行 · %d 个待处理 · %d 个失败」（英文 `running / pending / failed`），通知渠道描述一句话以内。

## 8. 动效与维护约定

- 动效沿用桌面 `cubic-bezier` 节奏的轻过渡（150–220ms）、按压缩放与弹簧；不做弹跳或发光；支持系统「减少动态效果」。
- **Do**：视觉与桌面同源，颜色/圆角/间距/阴影优先复用 `AATokens`、`LocalAAColors` 与 `desktop/ui/style.css` 比例（手机屏宽按 0.85–0.9 等比适配）。
- **Do**：列表优先用细分割线与克制留白，不逐行套卡片；页面与卡片使用 `AASurfaceCard` / `AASurfacePanel` / `AAButton` / `AASegmentedControl` / `AAText` Token；所有实时数字使用 Mono `tnum`，大号 KPI 用 `heroValue`，遥测读数用 `metricValue` 且正常值为 `signalLive`。
- **Do**：图表与桌面同构：Agent 固定色 `AAChartPalette`，趋势卡浅色总量柱 + 多 Agent 折线 + Token/费用切换，Token 分布三色环形图 + 数值占比，排行细占比条 + 百分比。
- **Do**：保持 44dp 触控热区、安全区、底部抽屉、顶部 Toast 与 FAB 避让；破坏性操作使用 `AAConfirmDialog`；可撤销操作提供内联撤销。
- **Don't**：不要恢复 NowPanel、收件箱入口、首页活跃/归档/全部标签与状态筛选；不要恢复设备页内嵌电源/设置/会话筛选/批量归档、设备预警条、sparkline 或健康条，也不要用陶土/红色显示正常遥测。
- **Don't**：不要恢复用量页预算、热力图、日账单、最大会话、峰谷、总览、展示设置、渠道与导入导出；「更多」只留模型定价与自定义日期；不要恢复会话内用量条/费用条/用量弹层。
- **Don't**：不要恢复解释性/引导性文案、多句空态引导、纯黑主按钮、冷白画布、Caveat 手写品牌字或旧空态插画；不要在页面里硬编码十六进制颜色；不要新增桌面端独有的功能页。
