# Android 客户端 UI 审核报告

> 日期：2026-12-10 · 范围：`android/app/src/main/java/com/agentsanywhere/app/ui/`（110 个 Kotlin 文件）
> 只审美观度：**视觉 UI / 动效 / 用户交互**。不含架构、性能、业务正确性。
> 方法：读源码字面量 + 核对 Material3 1.3.1 的 token 字节码。**环境里没有模拟器或真机，没有做像素级渲染**；标 `UNVERIFIED` 的条目需要在设备上确认。
> 证据标记：✅ = 我逐行读过源码核实；◻ = 取证清单给出、我抽检未覆盖（都带文件:行号，可直接核对）。
> 行号格式 `文件:行`，路径相对 `android/app/src/main/java/com/agentsanywhere/app/`。

## 落地状态（2026-12-10）

本报告的问题已按 P0 → P1 → 用量页的顺序落地，`assembleDebug` 通过。逐条状态：

| 项 | 状态 |
| --- | --- |
| P0-1 会话详情返回 + 进入转场 | 已修：`SessionDetailHeader` 左侧 `BackIconButton`；`SessionWorkspace` 手机端用 `AAMotion.navigation` 推入 |
| P0-2 触控目标 | 已修：发送 / 审批 / 复制 / 折叠头 / 首页项目按钮 / 设备开关与按钮 / 返回按钮全部 ≥ 44dp |
| P0-3 用量页紫灰 | 已修：`Theme.kt` 补齐 M3 全部颜色角色；用量页不再使用 M3 控件 |
| P0-4 动效 | 已修：`AAMotion` 常量、`noRippleClickable` 按压反馈、Tab 指示条弹簧、项目折叠、导航弹簧、无限动画 reduced-motion |
| P0-5 语义色与状态 | 已修：电源档位选中态、首页预警横条、离线提示；首页待审批卡片已加（暖色卡片、1/N 翻页、直达会话） |
| P0-6 高影响操作确认 | 已修：关屏确认 + 5 秒冷却、清空队列、删除队列项、清除目标 |
| P0-7 确认弹窗 | 已修：统一 `AAConfirmDialog`（16dp、`signalDanger` + `TriangleAlert`） |
| P0-8 费用条文案与精度 | 已修：第三段改为 Token 总数；全应用共用 `moneyText()` |
| P0-9 提醒横幅 | 已修：本地化时间、滑入 + 6 秒自动消失、顶部 / 底部 |
| P0-10 深色结构 | 已修：输入栏、归档页描边、「跟随系统 · 当前深色」 |
| P0-11 代码块 / Markdown | 已修：单色语法高亮、`well` 底、JetBrains Mono、Markdown token 化 |
| P0-12 品牌外彩色 | 已修：头像、扫码线、生成文件图标、提示符 |
| P0-13 设置抽屉 | 已修：86% 宽、遮罩、点遮罩关闭、弹簧 |
| P0-14 登录按钮 | 已修 |
| P0-15 骨架屏错位 | 已修：首页与设备列表 |
| 用量页 | 按 [usage-ui-design.md](usage-ui-design.md) 重做：周期 Tab、筛选 chips、Hero、趋势拖动读数、热力图、排行占比条、定价 / 显示 / 渠道 / 导入导出、会话内费用条与明细 |
| P1 外壳与基元 | 大部分已统一：页面内边距 16dp、顶栏 12dp、返回按钮、Toast 62dp、输入框 / 开关 / 按钮 / 列表行基元 |

### 后续补完（同一轮）

- 残余 token 清扫完成：硬编码色 191 → 1（相机快门），`fontSize` 约 320 → 5（字标参数、Markdown 的计算字号、引用 token 的写法），`FontFamily.Monospace` 31 → 0。
- 归档 / 置顶 / 批量归档的 Toast 带「撤销」；Toast 动作区 44dp。
- 配对流程：步骤指示（"第 n / 7 步" + 进度条）、等待设备的脉冲点与计时、上线成功态。
- 新建会话渐进披露：「首个任务（可选）」置顶并预填到会话输入框；模型 / 推理 / 权限收进「模型与执行权限」摘要行，点开底部抽屉调整。

### 尚未完成

- 首页待审批卡片只做「提醒 + 直达」：批准 / 拒绝按钮留在会话内。首页没有审批通知的数据管线，直接批准需要复用会话详情的 notice 响应逻辑，属于功能改动。
- 真机 / 模拟器验证未做（环境无设备）。

## 0. 结论

**设计系统是对的，产品只按它做了一半。**

DESIGN.md 定义的 Quiet Monochrome Editorial 语言，在 Android 端有完整镜像：`Theme.kt` 与 CSS token 1:1，`AAText` 九级字号，`AASurfaceCard` / `AABottomSheet` / `AAToast` / `AAMetricCard` 都存在。核心三屏（首页、会话详情、设备）确实长成了那个样子。

问题出在**没有强制层**。token 只有颜色和字号，没有间距、圆角、动效常量，也没有按钮、输入框、开关、列表行、骨架屏这些高频基元。于是每个后加的页面都重新造一遍轮子，而且常常退回 Material3 默认控件——而 `Theme.kt:240-260` 的 `lightColorScheme` 只覆盖了 8 个颜色角色，M3 控件自带的基线紫灰（`secondaryContainer` 等）就直接漏到界面上。动效层基本没有落地：规范里的 4 条弹簧在 `ui/` 下 `spring(` 出现 **0 次**，`noRippleClickable` 出现 **144 次**——它把"不要涟漪"做成了"不要反馈"。

「用量与费用」是最新加的一屏，也是脱离设计系统最彻底的一屏：整页由 Material3 默认控件拼成，没有一个 AA 组件、没有一处动效，入口图标语义也不对。它需要一份独立的设计规范，见 [usage-ui-design.md](usage-ui-design.md)。

### 成熟度

| 维度 | 1–5 | 依据 |
| --- | :---: | --- |
| 设计系统定义 | 4 | token 与 CSS 1:1；组件库覆盖卡片 / 抽屉 / Toast / 遥测卡；语义阈值与 DESIGN.md §2.5 一致 |
| Token 落地 | 2 | `Color(0x…)` 硬编码 **191** 处（Theme.kt 之外）；`fontSize = N.sp` 约 **320** 处、**29** 个不同字号；圆角 **19** 种 |
| 组件一致性 | 2 | `AASurfaceCard(` 全仓只用了 **2** 次；M3 控件与自绘组件同屏混用；M3 配色角色未覆盖 |
| 动效 | 1 | `spring(` **0** 次 / `tween(` 16 次；按压缩放 6 处；"减少动态效果"检查 3 处 |
| 触控与无障碍 | 2 | 主路径成片 < 44dp；图标按钮缺 `contentDescription`；`noRippleClickable` 不带 role |
| 深色模式 | 2.5 | token 齐全；存在仅浅色可用的硬编码，以及深浅结构不一致 |
| 状态覆盖 | 2.5 | 待审批首屏、预警横条、离线提示缺失；加载 / 错误语言三套以上 |
| 文案 | 3 | 中英资源齐全；存在硬编码中英文、原始 ID、ISO 时间戳直出 |

### 五个根因

1. **设计系统缺"强制层"**：没有 `AASpace` / `AARadius` / `AAMotion`，没有 `AAButton` / `AATextField` / `AASwitch` / `AADialog` / `AAListRow` / `AASkeleton`。屏幕只能自己拼，或者退回 M3。
2. **M3 主题只覆盖 8 个角色**（`Theme.kt:240-260`）：`secondaryContainer`、`onSecondaryContainer`、`surfaceContainerLow/High/Highest`、`onSurfaceVariant`、`error` 都是基线紫灰。任何 M3 控件都会带色。
3. **`noRippleClickable` = 无反馈**（`ui/designsystem/NoRippleClickable.kt:9-19`）：`indication = null`，没有按压缩放、没有 role。144 处调用全部如此。
4. **动效常量没有代码化**：DESIGN.md §6 的四条弹簧在代码里不存在；页面切换、Tab、折叠、展开各自用 `tween` 或硬切。
5. **页面外壳没有统一骨架**：顶栏高度 / 内边距、返回按钮、Toast 偏移、确认弹窗、阴影各有 3–6 套。

## 1. P0：必须修（主路径上的可见缺陷或红线）

### P0-1 会话详情没有可见的返回入口 ✅

- `ui/screens/sessiondetail/SessionDetailHeader.kt:54`：左侧只有一个 `Box(Modifier.size(44.dp))` 空占位。
- 手机布局下 `app/SessionWorkspace.kt:46` 是 `showHome = !showDetail`，详情页直接替换首页，没有转场。
- 结果：最高频的"进会话"既没有返回按钮，也没有进入动画，只能靠系统返回手势。顶栏注释还写着"frosted header … hairline bottom border"，实现里既没有背景也没有底边（`:44-50`），只有 88dp 渐变 `HeaderVeil`（`:77-94`）。
- 修法：左侧换 `BackIconButton`（44dp）；给 SessionWorkspace 的 showDetail 切换加 `SPRING_NAVIGATION` 位移；顶栏加 1dp `border` 底边，去掉渐变遮罩。

### P0-2 触控目标成片小于 44dp ✅

| 位置 | 尺寸 |
| --- | --- |
| 输入栏动作行 / 发送按钮 `SessionComposer.kt:545,581` | 34dp |
| 输入栏 "+" / 模型胶囊 `SessionComposer.kt:525,536` | 30dp / 28dp |
| 审批按钮 `SessionRuntimeControls.kt:534,597` | 32dp |
| 复制 / 分享 `SessionMessages.kt:682,1553` | 30dp |
| 时间线折叠头 `SessionMessages.kt:901,939,1016,1077,1705,1808` | 34dp |
| 发送失败重试 `SessionMessages.kt:1515` | 32dp |
| 首页项目行「更多」「新建会话」`HomeProjectComponents.kt:397,509` | 38dp |
| 设备页 Agent 开关 `DeviceAgentsSection.kt:491` | 32 × 20dp |
| 设备页会话筛选胶囊 `DeviceDetailScreen.kt:861` | 34dp |
| 设备详情返回 / 更多 `DeviceDetailControls.kt:96` ◻ | 38dp |
| 设备页次级按钮 `DeviceDetailScreen.kt:905,987` ◻ | 30dp / 34dp |
| 新建会话小胶囊 / 圆钮 `NewSessionCommonComponents.kt:39,69` | 30dp / 36dp |
| 文件预览返回 / 模式切换 `RemoteFilePreviewScreen.kt:444,459` | 38dp / 32dp |
| 返回按钮基元 `designsystem/Components.kt:47` | 40dp |
| 设备列表返回 `DevicesScreen.kt:246` | 40dp |

- 修法：给 `BackIconButton` 和所有图标按钮定 44dp；列表里的图标按钮用"视觉 20dp + 热区 44dp"（`Modifier.size(44.dp)` 包 `Icon(Modifier.size(20.dp))`）。`AgentSwitch` 外包 `Modifier.defaultMinSize(44.dp)` 并保持 32×20 视觉。

### P0-3 用量页的 Material3 默认控件会漏出基线紫灰 ✅（未渲染验证）

- `Theme.kt:240-260` 只覆盖 `primary / onPrimary / background / onBackground / surface / onSurface / surfaceVariant / outline`。
- 核对 Material3 1.3.1 token：`FilterChip` 选中容器 = `secondaryContainer`、选中文字 = `onSecondaryContainer`、未选中容器 = `surfaceContainerLow`、标签 = `onSurfaceVariant`；`Switch` 关闭态拇指 = `outline`、轨道 = `surfaceContainerHighest`；`OutlinedTextField` 标签 = `onSurfaceVariant`、容器圆角 4dp。这些角色都没被覆盖。
- 后果：`UsageDashboard.kt:134,173`、`UsagePrices.kt:161`、`UsageDisplayEditor.kt:33,76` 的 `FilterChip` 选中态是 M3 基线紫（浅 `#E8DEF8` / 深 `#4A4458`）；`UsageComponents.kt:77` 的 `Switch` 关闭时拇指是 8.5% 透明度的 ink，几乎看不见，轨道是紫灰；`UsageFilters.kt:88` 的输入框是 4dp 圆角 + 紫灰标签。
- 修法：两条路选一条。(a) 把 `lightColorScheme` / `darkColorScheme` 的全部角色从 AA 调色板补齐（最小改动，全局受益）；(b) 用量页不用 M3 控件。(a) 是必须的，(b) 是推荐的。

### P0-4 动效体系没有落地 ✅

- `spring(` 在 `ui/` 下 **0** 次；导航用 `tween(260)` + `fadeIn(180)` / `fadeOut(160)`（`app/AgentsAnywhereNavHost.kt:270-280`），不是 `SPRING_NAVIGATION`。
- 打开会话没有转场（见 P0-1）。
- Tab 指示条硬切：`designsystem/AASurfaces.kt:118-125` 是 `width(if (selected) 18.dp else 0.dp)`，文件顶部 import 了 `Spring` / `animateFloatAsState` / `spring` 却全未使用；厚度 1.5dp，规范是 2px。
- 首页项目展开 / 折叠硬切：`HomeProjectComponents.kt:291`（`if (expanded) { … }`）、文件夹图标瞬切（`:377`）、区块箭头 `rotationZ = if (expanded) 0f else -90f`（`:473`）。
- 按压反馈：`noRippleClickable` 144 处无缩放无涟漪；全仓按压缩放只有 6 处。
- 无限循环动画不尊重"减少动态效果"：`SessionMessages.kt:1191,2393`、`QrAuthScreens.kt:396`；只有 `SessionPlanningPanel.kt:113` 和 `WorkspaceMarqueeText.kt:46` 做了检查。
- 修法：新增 `AAMotion.kt`（四条弹簧 + `aaPressScale` + `rememberReducedMotion()`）；`noRippleClickable` 改名 `aaClickable` 并内置 0.97 缩放（图标按钮 0.92）；`AAUnderlineTabs` 指示条改 `animateDpAsState(SPRING_SNAPPY)` + 2dp；项目折叠用 `AnimatedVisibility(expandVertically)`。

### P0-5 语义色误用与关键状态缺失 ✅

- 设备电源档位**选中态**用危险红：`DevicePowerSection.kt:224-230` 把 `danger = selected` 传给按钮，`DeviceDetailScreen.kt:974-985` 映射成红底红字。语义色用在了非错误状态上。
- 首页预警横条算出来不用：`HomeMetricsStrip.kt:121` 的 `hasAlert` 全文只出现一次。
- 离线提示永不出现：`HomeProjectSessionRow.kt:53` 的 `deviceOnline: Boolean = true` 没有任何调用点传值（全文只有 `:53` 和 `:120` 两处）。
- 首页没有待审批卡片：全仓 grep `批准执行|ApprovalCard|PendingApproval|aa-approval` 零命中；"待批准"只是 `HomeProjectSessionRow.kt:139-142` 的 6dp 点 + 10.5sp 小字。
- 修法：电源档位选中态改 `accentSoft` 底 + ink 字；`hasAlert` 接上横条（`signalWarmSoft` 底 + 14dp 圆角 + 44dp 热区）；调用点传 `deviceOnline`；审批卡片按 DESIGN.md §5.2 补回首屏。

### P0-6 高影响操作没有确认或反馈 ✅

- 「立即关屏」点击即发请求：`DevicePowerSection.kt:73-79`；整个文件没有 `DeviceConfirmDialog`、没有冷却、没有"已发送"文案。DESIGN.md §5.2 要求二次确认 + 5 秒冷却 + 「已于 X 秒前 发送熄屏指令」。
- 「清空队列」「删除」直接执行：`SessionMessageQueuePanel.kt:101-103,237-240`。
- 「清除目标」直接执行：`SessionGoalPanel.kt:28`。
- 修法：三者都接统一的确认弹窗；关屏加冷却态（按钮禁用 + 倒计时 + mono 计时）。

### P0-7 确认弹窗有四套，危险样式不统一 ✅

| 弹窗 | 圆角 | 标题 | 危险按钮 | 图标 |
| --- | --- | --- | --- | --- |
| `DeviceConfirmDialog.kt:138-165,198-205` | 26dp + 34dp 阴影 | 24sp ExtraBold | `0xFFEF4444`（非 `signalDanger`）| 无 |
| `HomeSessionActions.kt:335-343` ◻ | 26dp + 34dp 阴影 | 24sp ExtraBold | — | 无 |
| `HomeProjectComponents.kt:845,881` ◻ | 26dp + 34dp 阴影 | 22sp ExtraBold | 用 `primaryAction` | 无 |
| `ProfileSettingsDialogs.kt:79-93` ◻ | 20dp | 20sp | 用 `primaryAction` | 无 |
| M3 `AlertDialog`：`RuntimeWorkflowDialog.kt:47`、`NativeHistoryControls.kt:89` | M3 默认 28dp | M3 22sp | M3 | 无 |

- `RuntimeWorkflowDialog.kt:47` 的 `onDismissRequest = {}` 让弹窗无法用返回键或点遮罩关闭。
- 修法：收敛到一个 `AAConfirmDialog`：16dp 圆角、`AAText.cardTitle`、无重阴影（或 8dp `appShadow`）、危险操作左侧 `AlertTriangle` + `signalDanger` 主按钮、遮罩用 `AABottomSheetDefaults.scrim`。

### P0-8 会话费用条文案与数值不符，金额精度两套 ✅

- `SessionUsageStrip.kt:69-73` 把 `totals.tokens`（Token 总数）填进 `usage_composer_summary` 的第二个参数；中文资源 `res/values-zh-rCN/usage_strings.xml:155` 是 `%1$s · 命中 %2$s`，英文 `:155` 是 `%1$s · Cache %2$s`。界面上显示成"命中 12.3K" / "Cache 12.3K"，实际是总数。
- 金额精度：会话内 `SessionUsageStrip.kt:201` 是 4 位小数，用量页 `UsageComponents.kt:125` 是 8 位小数。同一笔钱在两处显示不同。
- 修法：第二段改为"Token 总数"或删掉；全应用共用一个金额格式化函数（规则见 usage-ui-design.md §7.3）。

### P0-9 峰谷提醒横幅：原始 ISO 时间戳、无动画 ✅

- `app/AgentsAnywhereApp.kt:228`：`getString(R.string.usage_peak_reminder, label, next.nextAt)`，`nextAt` 是 `2026-12-10T14:00:00+08:00` 原样上屏。
- `:595-601`：14dp 圆角 + `shadowElevation = 8.dp`，直接出现 / 消失，没有进出场动画，也没有自动消失；没有复用 `AAToast`。
- `:603` 的 `padding(top = 72.dp, bottom = 24.dp)` 对底部位置同样生效，底部横幅会被多推 72dp。
- 修法：格式化为报表时区的"14:00"；套用 `AAToast` 的反色胶囊语言；滑入 / 淡出 + 6 秒自动消失；位置只暴露"顶部 / 底部"。

### P0-10 深色模式结构不一致 ✅

- 输入栏 "+" 与模型胶囊在深色下没有底色和描边：`SessionComposer.kt:524-542` 的 `if (darkMode)` 两个分支。
- 归档页分组卡、恢复按钮、项目选择器在深色下**不画描边**：`ArchivedSessionComponents.kt:142,227`、`ArchivedProjectPicker.kt:52` ◻。
- 外观选「跟随系统」时不显示当前生效的明暗：`ProfileSettingsSupport.kt:19-23` 只返回 `profile_system`。
- 修法：删掉 `if (darkMode)` 结构分支，统一走 token；描边在两种主题都画；「跟随系统」显示"跟随系统 · 当前深色"。

### P0-11 代码块与 Markdown 脱离 token ✅

- `CodeBlockPreview.kt:68-69`：语法高亮用 TextMate 主题 `quietlight` / `darcula`；`:378-379` 用 `Typeface.MONOSPACE`；`:404-405` 默认底色是纯白 / `0xFF09090B`，不是 `well`。
- `AgentMarkdownText.kt:1559-1579`：正文、muted、border、链接色全部硬编码，链接色 `0xFFEBB353` 深浅共用；`:1567` 的 `codeBackground` 两个分支完全相同（死条件）。
- 修法：定义一套 AA 语法高亮主题（ink 浓淡 + 少量语义色），底色统一 `well`，字体换 `AAFont.Mono`；Markdown 样式从 `LocalAAColors` / `AAText` 取。

### P0-12 品牌外彩色越界 ✅

| 位置 | 色值 |
| --- | --- |
| 个人设置头像底 `ProfileSettingsDetails.kt:237` | `0xFF7857D8` 紫 |
| 扫码线 `QrAuthScreens.kt:422` | `0xFF4F7BFF` 蓝 |
| 生成文件卡片图标 `GeneratedFileCards.kt:111-119` ◻ | 红 / 蓝 / 橙 / 绿 / 紫 5 色 |
| Bash 提示符 `AgentMarkdownText.kt:1496` ◻ | 粉 |

- 修法：头像用 `subtle` 底 + ink 字；扫码线用 ink 或白；文件类型用 Lucide 单色图标；提示符用 `muted`。

### P0-13 个人设置抽屉不是抽屉 ✅

- `ProfileSettingsDrawer.kt:133-142`：`AnimatedVisibility(slideInHorizontally { -it } + fadeIn())` 包 `Box(Modifier.fillMaxSize())`——全屏滑入，没有宽度约束、没有遮罩、不能点遮罩关闭，只有 `BackHandler`。
- 修法：宽 `min(86%, 360dp)`，右侧遮罩（`AABottomSheetDefaults.scrim`），`SPRING_NAVIGATION`，点遮罩关闭。

### P0-14 登录主按钮硬编码浅灰 + 悬停阴影 ✅

- `AuthScreens.kt:121-149`：背景 `0xFFE5E5E5` / 按下 `0xFFD4D4D4` / 禁用 `0xFFBDBDBD`，深浅同一套；次按钮高亮时 `shadow(3.dp)` + 12% 黑。
- 修法：`primaryAction` / `onPrimaryAction`，禁用 38% alpha，去掉阴影。

### P0-15 骨架屏与真实布局错位 ✅

- 首页：`HomeLists.kt:31-58` 的骨架项自带 `padding(horizontal = 16.dp)`，而它所在的 `HomeScreen.kt:462-470` 已经有 16dp 页面内边距 → 骨架左缘 32dp，加载完成后整列左移 16dp。
- 设备列表：`DevicesScreen.kt:466-475` 的 `DevicesLoadingList` 没有水平内边距，真实列表是 24dp（`:133`）→ 横向跳 24dp。
- 修法：骨架与真实列表共用同一个容器。
## 2. P1：一致性问题（同一件事有 3–6 套）

### 2.1 页面外壳

| 项 | 现状 | 规范 |
| --- | --- | --- |
| 页面左右内边距 | 16dp（`HomeScreen.kt:465` ✅）· 18dp（`NewSessionScreen.kt:929`、`ProfileSettingsDrawer.kt:147` ◻）· 20dp（`SessionMessages.kt:503` ◻）· 24dp（`DevicesScreen.kt:133` ✅、`DeviceDetailScreen.kt:228` ◻） | 16dp |
| 顶栏 | 54dp + 4dp（`HomeScreen.kt:686-687` ✅，注释自称 16dp）· 54dp + 12dp（`SessionDetailHeader.kt:49-50` ✅）· 60dp + 12dp（`RemoteFilePreviewScreen.kt:406-436` ◻）· 64dp + 18dp（`ArchivedSessionComponents.kt:53-67` ◻） | min 54dp + 12dp |
| 标题字号 | 15.5sp `pageTitle`（首页、会话）· 17sp（设备列表、添加设备 ◻）· 25sp ExtraBold（设备详情 ◻）· 28sp（Web 登录 ◻）· 20sp ExtraBold（新建会话编辑态 ◻） | 15–16sp semibold |
| 返回按钮 | 40dp + 涟漪（`DevicesScreen.kt:244-259` ✅）· 38dp + 无反馈（`DeviceDetailControls.kt:78-101` ◻）· 40dp `BackIconButton`（`Components.kt:38-61` ✅）· M3 `IconButton`（`UsageScreen.kt:87` ✅） | 一套 44dp |
| Toast 顶部偏移 | 86dp（`HomeScreen.kt:311` ✅）· 8dp（`ArchivedSessionsScreen.kt:204` ✅）· 12dp（`DeviceDetailScreen.kt:370-375` ◻）· 76dp（`SessionDetailScreen.kt:2244` ◻）· statusTop+64dp（`RemoteFilePreviewScreen.kt:384-389` ◻） | 62dp |
| Toast 动作区 | `AAToast.kt:107-109` 只有 4×2dp 内边距 ✅；归档类 Toast 不带「撤销」◻ | ≥ 44dp 热区 + 撤销 |

### 2.2 按钮

- 主按钮圆角：12dp（登录）· 16dp（`DeviceConfirmDialog.kt:204-211` ✅、配对 `Button` ◻）· 18dp（`NewSessionCommonComponents.kt:86-90` 的 54dp `StartChatButton` ✅）· 胶囊（`SheetTextButton` ◻）· M3 胶囊（`AnnouncementGate.kt:143-150` ✅）。
- 禁用态只降背景不降文字（`NewSessionCommonComponents.kt:85-98` ✅），且 `noRippleClickable` 没传 `enabled`，读屏仍报可点。
- 加载态有 15 / 14 / 17 / 20 / 26 / 40dp 六种 spinner ◻，有的只换文案。

### 2.3 输入框

- M3 `OutlinedTextField`：`UsageFilters.kt:88` ✅、`RuntimeWorkflowDialog.kt:80` ✅、`SessionGoalPanel.kt:35`、`SessionMessageQueuePanel.kt:143`、`SessionPlanningPanel.kt:234`、`SessionRuntimeControls.kt:499`、`StructuredAgentFields.kt:41` ◻。
- 自绘：`RuntimeTextInput` 恒定 1dp 描边、无焦点态 ◻；`PairingNameInput` 有焦点描边 ◻；`AuthInputRow` 62dp / 17dp 圆角 / 1.2dp 描边 ◻；`NewProjectScreen` 的 `BasicTextField` 54dp / 18dp ◻；`HomeSessionActions.kt:349-381` 用 `AndroidView { EditText }`，17sp 系统 Roboto Bold ◻。
- 修法：一个 `AATextField`（12dp 圆角、1dp `border`、聚焦 `borderStrong`、错误 `signalDanger`、56dp 高、13.5sp 正文、label 不浮动而是上方 caption）。

### 2.4 图标

- 四套并存：Lucide 矢量 · 自绘 Canvas（`designsystem/Glyphs.kt`、`SessionDetailGlyphs.kt`）· PNG 位图（`ic_session_action_*`、`ic_session_agent_button_*`、`ic_copy_bash_command_*`、`device_icon_*`）· M3 默认图标（compact 模式 `IconButton`）。
- 尺寸从 13dp 到 24dp，Lucide 线宽随尺寸缩放（约 1.1–2dp），同屏粗细不一。
- 修法：只用 Lucide；尺寸限定 16 / 20 / 24dp 三档；位图全部替换。

### 2.5 阴影

- `.shadow(` 共 25 处：34dp × 7、20dp × 2、24 / 18 / 10 / 8 / 1dp；只有 FAB 和 `AAToast` 用了 `appShadow` token。规范是浅色 1dp。
- 修法：卡片 1dp；浮层（抽屉 / 弹窗 / Toast）8dp + `appShadow`；其余删除。

### 2.6 加载 / 空 / 错误

- 加载：shimmer 骨架（首页、设备、新建会话）· `CircularProgressIndicator` · `LinearProgressIndicator` · 空白，四种语言。
- 错误：裸红字（`HomeProjectComponents.kt:292-299` ✅、`DeviceDetailScreen.kt:248-258` ◻、`NewSessionScreen.kt:1074-1116` ◻）· `AuthErrorNotice`（登录）· 系统底部 `Toast`（`AgentMarkdownText.kt:438-446,574-578,694,907,919` ◻）。
- 空态：插画型 `AppEmptyState` · 110dp 单行文字（`HomeProjectComponents.kt:524-537` ◻）· 居中 80dp 圆角盒（归档 ◻）。
- 修法：加载用骨架（内容已知时）或顶栏 2dp 进度线（刷新时）；错误统一 `AuthErrorNotice` + 重试；空态统一 `AppEmptyState` 的三种尺寸。

### 2.7 字体

- `FontFamily.Monospace` 31 处（应为 `AAFont.Mono`）；`FontFamily.SansSerif` 若干 ◻。
- `FontWeight.ExtraBold` 不在 `AAFont.Sans` 的字重里（只有 400 / 500 / 600 / 700），会回落到 Bold。
- 魔法字号：15.1 / 15.3 / 13.2 / 11.2 / 10.8 / 10.5sp。
- 三个"正文"字号：用户气泡 16.5sp、Agent 正文 17sp、输入框 16sp ◻；`AAText.body` 是 13.5sp。

### 2.8 文案

- 硬编码中文：`HomeProjectSessionRow.kt:119-120,141,145` 的"置顶 / 设备离线 / 待批准 / 运行中"◻。
- 硬编码英文：`SessionCameraCapture.kt:80-82` 的 `contentDescription` ◻、WebView 错误 ◻。
- 头像永远是占位 "AA"（`HomeScreen.kt:477` 传 `userInitial = ""` ✅）；旁边的绿点变量叫 `hasDeviceAlert`，实际是"有设备在线"（`:478` ✅）。

## 3. 分屏审核

### 3.1 首页

P0 之外最值得改的：

| 级别 | 位置 | 问题 |
| --- | --- | --- |
| 高 | `HomeSessionActions.kt:217-220,233-245` ✅ | 会话长按菜单用 PNG 位图 22dp + 硬编码色（`0xFF181818` / `0xFFF4F4F5` / `0xFF2F302D`）；项目长按菜单用 Lucide 21dp ◻。同屏两套菜单 |
| 高 | `HomeSessionActions.kt:225-227` ✅ | 菜单固定 `height(168.dp)`，加第 4 项会被裁 |
| 中 | `HomeScreen.kt:657-679` vs `:683-744` ✅ | compact 模式用 `AAWordmark` 26sp 手写体 + M3 `IconButton` 48dp；手机模式用 `pageTitle` 15.5sp + 44dp 自绘 + 18dp 图标 |
| 中 | `HomeMetricsStrip.kt:129,191-209` ◻ | 状态条是 0.7 alpha 的色带，无圆角无描边；1/N 切换无动画，且只看得到在线设备 |
| 中 | `HomeProjectComponents.kt:422-423,463-464` ◻ / ✅ | 项目标题 16sp Bold，会话标题 `cardTitle` 14sp SemiBold；区块标题 13.2sp ExtraBold |
| 中 | `HomeProjectComponents.kt:292-299` ✅ | 项目加载失败是一行 13sp 红字，热区约 36dp，没有按钮外观 |
| 中 | `HomeScreen.kt:458-459` ✅ | 下拉刷新指示器颜色硬编码 |
| 低 | `HomeScreen.kt:556-564,763` ◻ | FAB 距底 32dp 且无 `navigationBarsPadding`；按压缩放 0.96（规范 0.92 / 0.97）；列表底部留白 96dp（规范 112dp） |

### 3.2 会话详情

| 级别 | 位置 | 问题 |
| --- | --- | --- |
| 高 | `NativeHistoryControls.kt:73-95` ✅ | 恢复控件整块是 M3：`Surface(tonalElevation = 2.dp)` + 默认 `Text` + `TextButton` + `Checkbox` + `AlertDialog`，出现在输入栏正上方 |
| 高 | `SessionDetailScreen.kt:2006-2012` ✅ | 会话页 ↔ 文件页是 `HorizontalPager(userScrollEnabled = true)`；代码编辑器会 `requestDisallowInterceptTouchEvent`（`CodeBlockPreview.kt:386-401` ✅），Markdown 表格没有保护 ◻，横向拖表格可能被翻页抢走 |
| 中 | `SessionMessages.kt:503` ◻ / `SessionComposer.kt:145` ◻ / `SessionDetailHeader.kt:50` ✅ | 垂直堆叠的左缩进有 12 / 14 / 20dp 三种 |
| 中 | `SessionMessages.kt:1404-1452` ◻ | 用户气泡 16.5sp / 22dp 圆角，Agent 正文 17sp 无气泡，层次只靠底色 |
| 中 | `SessionMessages.kt:452-505,608-628,425-431` ◻ | 时间线没有 `animateItem`；回到底部按钮无动画；自己发消息后 `scrollToItem(0)` 瞬移 |
| 中 | `SessionMessages.kt:916-927` 等 ◻ | 工具 / 命令文本用系统等宽 + 12 / 13sp |
| 中 | 多处 ◻ | "复制"反馈三种：有 1100ms 勾选、无反馈、系统 Toast |
| 中 | `SessionDetailScreen.kt:1998-2002` ◻ | 底部堆叠高度变化时时间线内边距跳变 |
| 低 | `SessionMessages.kt:2589-2642` ◻ | 空态欢迎语用第三套字体（Newsreader 32sp）+ 无限循环打字机 |

### 3.3 设备

| 级别 | 位置 | 问题 |
| --- | --- | --- |
| 高 | `DeviceDetailScreen.kt:850-881` ✅ | 会话筛选用 34dp 胶囊，不是 `AAUnderlineTabs`；DESIGN.md §5.1.2 明确要求两页一致 |
| 中 | `AAMetricCard.kt:97-131,150-156` ✅ | 折线和健康条直接重绘，没有过渡；轮询刷新时整条线左移、条宽跳变 |
| 中 | `DeviceMetricsSection.kt:91-94,126-153` ◻ | 历史样本离开页面即丢，首帧没有折线，卡片高度跳变；detail 行（"12 cores"、"8.2 / 16 GB"）是比例字体，实时刷新会抖 |
| 中 | `DevicesScreen.kt:433`、`DeviceDetailScreen.kt:510` ◻ | 在线绿是 `0xFF10B981`，不是 `signalLive` |
| 中 | `DeviceDetailScreen.kt:228,486-495,815-822` ◻ | 24dp 内边距、25sp ExtraBold 标题；分区标题 14sp faint 比子标题 16.5sp ink 还弱，层级倒置 |
| 中 | `DevicesScreen.kt:293-298` ◻ | 列表卡片按压用阴影 2dp → 9dp 表达，不是缩放 |
| 中 | `DeviceRuntimeConfigureSheet.kt:155-166` ◻ | 裸 `ModalBottomSheet`（640dp / 0.92 高），与 `AABottomSheet`（560dp / 0.9）不同 |
| 中 | `AddDeviceScreen.kt`、`DevicePairingSteps.kt` ◻ | 5 步流程没有步骤指示；等待态只有 16dp 转圈；成功无确认 |
| 低 | `DevicePairingComponents.kt:134-150,203-210` ◻ | 复制成功只换图标；配对码"光标"是静态色块 |

### 3.4 新建会话 / 文件预览 / 鉴权 / 设置

| 级别 | 位置 | 问题 |
| --- | --- | --- |
| 高 | `NewSessionScreen.kt:932-960` ✅ | 首屏是 5 行内联配置卡，没有「首个任务（可选）」；模型 / 推理 / 权限没有折叠成 1 行摘要卡（grep `首个任务` 零命中 ✅）。DESIGN.md §5.2 的渐进披露没落地 |
| 高 | `RuntimeWorkflowDialog.kt:47-98` ✅ | M3 `AlertDialog` + `OutlinedTextField` + `Checkbox` + `"✓ "` 文本前缀表示选中 |
| 中 | `NewSessionPathSection.kt:98-321` ◻ | 单文件 13 处硬编码色，全靠 `darkMode` 分支 |
| 中 | `RemoteFilePreviewScreen.kt:455-484` ✅ | 预览 / 源码切换是 32dp 胶囊，两段直接换底色，没有指示动画 |
| 中 | `ProfileSettingsComponents.kt:75-86,88-110` ✅ | `ProfileCard` 15dp 圆角 + 0.8dp 描边 + 4 个硬编码浅色；`ProfileRow` 标题 16sp、无按压反馈 |
| 中 | `QrAuthScreens.kt:125-131,250-262` ◻ | 固定 `spacedBy(128.dp)`、不可滚动，小屏会被裁；取景框角标是白色，无相机权限时落在白底上 |
| 中 | `WebLoginScreen.kt:132-138,254-262,303-307` ◻ | 标题 24 / 28 / 18 / 16sp 四种；WebView 页无 `navigationBars`；加载遮罩无背景 |
| 低 | `ProfileSettingsDrawer.kt:230-236` ✅ | 用量入口用 `SlidersHorizontal`（语义是"调节 / 筛选"），与"用量与费用"不匹配 |

### 3.5 用量与费用（现状）

整体判断：功能完整、数据模型清楚，但**这一屏没有使用设计系统**。它由 Material3 默认控件拼成，没有 AA 组件、没有动效、没有骨架屏，状态语言也是自创的。目标设计见 [usage-ui-design.md](usage-ui-design.md)。

| 级别 | 位置 | 问题 |
| --- | --- | --- |
| 高 | `UsageComponents.kt:37-79` ✅ | `Surface` / `OutlinedButton` / `Switch` / 硬编码 13 / 14 / 15 / 22sp / `FontFamily.Monospace`，没有 `AASurfaceCard`、`AAText`、`AAFont` |
| 高 | `UsageDashboard.kt:134,173`、`UsagePrices.kt:161`、`UsageDisplayEditor.kt:33,76` ✅ | `FilterChip` 带着 M3 基线紫（见 P0-3） |
| 高 | `UsageDashboard.kt:73-95` ✅ | 趋势图：折线无面积填充、无端点以外的标注、无动画、不可点；x 轴用 `UsageValue` 把首末日期塞进"标签 / 数值"行 |
| 高 | `UsageDashboard.kt:98-145` ✅ | 热力图：11dp 单元、横向滚动、星期用 `FilterChip` 二次选择；列头是 `height(40.dp).padding(top = 16.dp)` 的对齐补丁 |
| 高 | `UsageDashboard.kt:165-194` ✅ | 排行：把 `AABottomSheetItem` 当列表行用；没有占比条；选中态靠底色 |
| 高 | `UsageScreen.kt:117` ✅ | 加载条作为列表项插在筛选卡之后，出现 / 消失会推挤下方内容 |
| 中 | `UsageScreen.kt:83-95` ✅ | 顶栏是 M3 `IconButton` + 文字「管理」按钮，四件套挤在 10dp 内边距里，标题不在视觉中心 |
| 中 | `UsageScreen.kt:101-116` ✅ | 切周期要进抽屉（两次点击）；日期范围和时区作为说明文字 |
| 中 | `UsageScreen.kt:118-119` ✅ | 保存成功 / 失败是列表里的说明文字，不是 `AAToast` |
| 中 | `UsageDashboard.kt:31-45` ✅ | 最多 7 张同权重数据卡顺序堆叠，没有主次；`sidebarLayout` 的 5 种布局在手机上没有意义（"侧栏"不存在） |
| 中 | `UsageFilters.kt:33-37,88-99` ✅ | 自定义日期要手输 `YYYY-MM-DD`；选项用 M3 `Checkbox` + 4dp 圆角输入框 |
| 中 | `UsagePrices.kt:70-107,156-170` ✅ | 4 个文本框 + 手输 `HH:mm` + 笼统的一句错误提示；保存按钮在长滚动末尾 |
| 中 | `UsageDisplayEditor.kt:31-81` ✅ | 5 个布局 chip + 「上移 / 下移」文字按钮 + 独立预览卡 + 5 个位置 chip，全在一张抽屉里 |
| 中 | `SessionUsageStrip.kt:53-92` ✅ | 费用条 5 段文字无权重，360dp 屏必然溢出（`UNVERIFIED`）；`darkMode` 参数三个函数都没用 |
| 中 | `SessionUsageStrip.kt:156-165` ✅ | 明细抽屉直接显示原始 `turnId` |
| 低 | `UsageChannels.kt` ✅ | 结构正确（复用了 `AABottomSheet` / `AABottomSheetItem` / `DeviceConfirmDialog`），只需把「添加」移到分区标题右侧、把已删除项收进折叠分组 |
## 4. 值得保留

1. **调色板与 CSS token 1:1**：`Theme.kt:23-59` 的 `AAColor`、`:122-230` 的浅 / 深两套 `AgentsAnywhereColors`，语义色与 DESIGN.md §2.4 完全对应。
2. **字号阶梯**：`AATypography.kt` 九级，`metricValue` / `code` / `numeric` 带 `tnum`，实时数字不抖。
3. **遥测卡**：`AAMetricCard.kt:47-78` + `AASparkline`（局部归一化、10% 面积填充、2.5dp 端点）+ `AAHealthBar`（3dp），正是规范里"不要空心圆环"的做法。
4. **底部抽屉**：`AABottomSheet.kt:87-177` 一个基元统一了把手、标题、关闭、返回、Esc / Back 策略；`AABottomSheetItem:181-245` 有 pressed / hover / focus 三态和 52dp 行高——全项目按压反馈最完整的组件。
5. **顶部 Toast**：`AAToast.kt:64-113` 反色胶囊、错误态、动作位。
6. **确认弹窗复用**：`DeviceConfirmDialog` 在设备区 7 处调用，是全项目唯一被当作通用件使用的弹窗——收敛其它弹窗时以它为蓝本。
7. **用量页的渠道与分组**：`UsageChannels.kt` 正确复用了 `AABottomSheet` / `AABottomSheetItem` / `DeviceConfirmDialog`，是这一屏里唯一"在设计系统内"的模块。
8. **用量页的细节**：趋势图有文字摘要（`UsageDashboard.kt:76-77`）、热力图用 sqrt 映射（`:120`）、中英资源齐全。
9. **会话费用条**：`SessionUsageStrip.kt:53-92` 用了 `AAText.numeric`、44dp 高、`contentDescription`。
10. **"减少动态效果"的两个正确写法**：`SessionPlanningPanel.kt:113`、`WorkspaceMarqueeText.kt:46` ◻——把 `areAnimatorsEnabled()` / `MotionDurationScale` 提到 `AAMotion` 里复用。

## 5. 建议的修复顺序

| 阶段 | 内容 | 规模 |
| --- | --- | --- |
| 0 · 基础设施 | `AAMotion.kt`（四条弹簧 + 按压缩放 + reduced-motion）；`noRippleClickable` → `aaClickable`（0.97 / 0.92 缩放 + role）；`Theme.kt` 补齐 M3 全部颜色角色；`AAText` 增加 `heroValue` / `numericLarge`；`AASpace` / `AARadius` 常量 | S |
| 1 · 红线 | 44dp 清扫（P0-2）；会话详情补返回；关屏确认 + 冷却；清空队列 / 清除目标确认；统一确认弹窗；费用条文案与金额格式；提醒横幅时间格式 | M |
| 2 · 外壳与基元 | `AAScreenScaffold` / `AATopBar` / `AAIconButton` / `AAButton` / `AATextField` / `AASwitch` / `AAListRow` / `AASkeleton` / `AAConfirmDialog`；逐屏迁移；Toast 偏移统一；阴影清理 | L |
| 3 · 动效 | 导航弹簧；Tab 指示条；项目折叠；时间线 `animateItem`；回到底部按钮；发送 ↔ 停止形变；无限循环动画的 reduced-motion | M |
| 4 · 用量页 | 按 [usage-ui-design.md](usage-ui-design.md) 重做 | L |
| 5 · 收尾 | 深色结构分支；硬编码文案；头像占位；代码块 / Markdown token 化；图标位图替换 | M |

**防回归**：在 CI 加一条静态检查——`ui/` 下除 `Theme.kt` 外出现 `Color(0x`、`AATypography.kt` 外出现 `fontSize =`、`FontFamily.Monospace`、`.shadow(` 大于 8dp，直接失败。阶段 0–2 完成后这条规则的成本很低。

## 附录 A：审核覆盖与局限

**我本人完整读过的文件**

- 设计系统：`Theme.kt`、`AATypography.kt`、`AASurfaces.kt`、`Components.kt`、`AABottomSheet.kt`、`AAToast.kt`、`AAMetricCard.kt`、`Glyphs.kt`、`NoRippleClickable.kt`、`AAWordmark.kt`
- 导航：`app/AgentsAnywhereNavHost.kt`、`app/SessionWorkspace.kt`（节选）
- 用量：`ui/screens/usage/` 全部 7 个文件、`SessionUsageStrip.kt`、`feature/usage/` 全部 4 个文件、`api/UsageDtos.kt`、`api/UsageSettingsDtos.kt`、中英 `usage_strings.xml`、`app/AgentsAnywhereApp.kt` 的提醒横幅
- 抽查：`HomeScreen.kt`、`HomeProjectComponents.kt`、`HomeSessionActions.kt`、`HomeLists.kt`、`SessionDetailHeader.kt`、`SessionComposer.kt`、`SessionMessages.kt`、`CodeBlockPreview.kt`、`AgentMarkdownText.kt`、`SessionRuntimeControls.kt`、`NativeHistoryControls.kt`、`DevicePowerSection.kt`、`DeviceAgentsSection.kt`、`DeviceDetailScreen.kt`、`DeviceConfirmDialog.kt`、`DevicesScreen.kt`、`AuthScreens.kt`、`QrAuthScreens.kt`、`ProfileSettingsDrawer.kt`、`ProfileSettingsComponents.kt`、`ProfileSettingsSupport.kt`、`NewSessionScreen.kt`、`NewSessionCommonComponents.kt`、`RuntimeWorkflowDialog.kt`、`RemoteFilePreviewScreen.kt`、`AnnouncementGate.kt`、`ArchivedSessionComponents.kt`

**子任务取证**：首页、会话详情、设备、新建 / 文件 / 鉴权 / 设置四个区域，共约 270 条带文件:行号的发现；其中约 45 条我逐条读码复核（文中标 ✅），其余标 ◻。

**没有覆盖**

- 真机 / 模拟器渲染：颜色观感、动画曲线手感、字体渲染、窄屏溢出、TalkBack 实际朗读、帧率。
- `res/drawable` 内部：位图图标的线宽与深浅版本、空态插画是否有深色版。
- 折叠屏 / 平板 / 横屏的实机布局（只读了 `compact` 分支的代码）。
- Web 原型（`src/`）与 Android 的逐像素对比。

**建议在设备上优先确认**

1. 用量页 `FilterChip` / `Switch` / `OutlinedTextField` 的紫灰（P0-3，结论来自 token 字节码，未渲染）。
2. 会话费用条在 360dp 宽度下是否溢出（`SessionUsageStrip.kt:53-92`）。
3. 设备电源档位三个按钮在窄屏是否被裁（`DevicePowerSection.kt:97-119` ◻）。
4. Markdown 表格横向拖动是否被会话 ↔ 文件翻页手势抢走（`SessionDetailScreen.kt:2006-2012`）。
