# Agents Anywhere — 界面设计参考 (`DESIGN.md`)

> 记录 Android 客户端当前采用的视觉语言、Design Token、排版、空间与触控规范、组件结构与动效参数。
> 实现以 `android/app/src/main/java/com/agentsanywhere/app/ui/designsystem/` 为准；本文仅作参考记录，不是流程约束。
> 原 Web 前端（`src/`）已删除，文中遗留的 CSS / React 名称仅表示 Android 实现所镜像的语义。

---

## 1. 设计哲学：Quiet Monochrome Editorial（克制单色编辑风）

Agents Anywhere 是一款面向开发者的自托管移动工作台，核心气质为 **冷静、克制、高信息密度但零视觉噪音**：

1. **单色为主，信号色只在必要时出现**：界面 90% 以上由中性纸白 / 曜石黑与极细 `1px` 描边构成；绿、琥珀、红三种语义色仅用于表达**实时状态、高优审批、硬件预警与危险操作**，绝不用于装饰性渐变或无意义彩色标签。
2. **扁平单层海拔（Single Elevation）**：主页面不堆叠重阴影或玻璃拟态，卡片统一使用 `.aa-surface-card`（实底 + `1px` hairline 边框 + 浅色极微阴影 / 深色零阴影）；仅模态弹窗与底部抽屉使用遮罩与浮层海拔 (`--aa-surface-elevated`)。
3. **操作直达与渐进披露**：高频关键决策（如「待批准执行」）直接浮出至首页首屏可操作；低频高级参数（模型/推理强度/权限、筛选器）收敛进底部抽屉 (`ModalBottomSheet`)。
4. **移动优先的触控人体工学**：所有可点击图标与按钮最小触控热区不小于 `44 × 44px`，严格预留安全区与悬浮按钮防遮挡空间。

---

## 2. 色彩系统与 Token（Android 实现见 `ui/designsystem/Theme.kt`）

颜色通过 Token 引用，深色模式由 `AgentsAnywhereColors` 切换。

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
