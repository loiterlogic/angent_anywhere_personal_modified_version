import type {
  AgentDevice,
  AgentProject,
  AgentSession,
  AppState,
  ModelCatalogItem,
  PermissionCatalogItem,
  RemoteFileEntry,
} from './types';

export const MODEL_CATALOG: ModelCatalogItem[] = [
  {
    id: 'gemini-4-neon',
    group: 'Gemini',
    label: 'Gemini 4 Neon',
    shortLabel: 'Gemini 4 Neon',
    efforts: [
      { id: 'low', label: '低', description: '快速响应，适合轻量问答与检索' },
      { id: 'medium', label: '中', description: '均衡速度与推理深度' },
      { id: 'high', label: '高', description: '深度代码规划与多文件重构' },
      { id: 'xhigh', label: '超高', description: '复杂架构排障与长链推理' },
    ],
  },
  {
    id: 'gemini-4-carbon',
    group: 'Gemini',
    label: 'Gemini 4 Carbon',
    shortLabel: 'Gemini 4 Carbon',
    efforts: [
      { id: 'low', label: '低', description: '快速扫描和单步修改' },
      { id: 'medium', label: '中', description: '常规工程任务默认档位' },
      { id: 'high', label: '高', description: '高准确度实现与测试补全' },
    ],
  },
  {
    id: 'gemini-4-hydrogen',
    group: 'Gemini',
    label: 'Gemini 4 Hydrogen',
    shortLabel: 'Gemini 4 Hydrogen',
    efforts: [
      { id: 'low', label: '低', description: '极速补全与文档摘要' },
      { id: 'medium', label: '中', description: '日常对话与快速脚本编写' },
    ],
  },
  {
    id: 'claude-opus-5-5',
    group: 'Claude',
    label: 'Claude Opus 5.5',
    shortLabel: 'Opus 5.5',
    efforts: [
      { id: 'medium', label: '中', description: '稳健架构分析' },
      { id: 'high', label: '高', description: '深度多模块重构' },
      { id: 'xhigh', label: '超高', description: '极限推理预算' },
    ],
  },
  {
    id: 'claude-sonnet-5-5',
    group: 'Claude',
    label: 'Claude Sonnet 5.5',
    shortLabel: 'Sonnet 5.5',
    efforts: [
      { id: 'low', label: '低', description: '轻量改动' },
      { id: 'medium', label: '中', description: '日常编程主力' },
      { id: 'high', label: '高', description: '复杂调试与代码评审' },
    ],
  },
];

export const PERMISSION_CATALOG: PermissionCatalogItem[] = [
  {
    id: 'request_approval',
    label: '请求批准',
    description: '编辑工作区外文件、执行风险命令或访问网络前始终询问',
  },
  {
    id: 'auto_review',
    label: 'Auto review',
    description: '常规文件读写自动放行，仅对高风险操作请求批准',
  },
  {
    id: 'full_access',
    label: '完全访问权限',
    description: '可不受限制地读写工作区并执行本机终端命令',
  },
];

export const SAMPLE_PROJECT_FILES: Record<string, RemoteFileEntry[]> = {
  'proj-aa': [
    {
      path: '/home/chen/Agents-Anywhere/android/app/src/main/java/com/agentsanywhere/app/ui/designsystem/Theme.kt',
      name: 'Theme.kt',
      isDir: false,
      sizeLabel: '8.4 KB',
      language: 'kotlin',
      preview: `object AAColor {
  val Canvas = Color(0xFFF5F4EF)
  val Surface = Color(0xFFFFFFFF)
  val Ink = Color(0xFF121417)
  val Accent = Color(0xFF0C7A62)
  val Border = Color(0xFFE4E1D8)
}

@Composable
fun AgentsAnywhereTheme(
  appearanceMode: String = AAAppearanceMode.System,
  content: @Composable () -> Unit,
) {
  // 浅色暖瓷 / 深色黑曜石双主题语义映射
}`,
    },
    {
      path: '/home/chen/Agents-Anywhere/android/app/src/main/java/com/agentsanywhere/app/ui/screens/home/HomeMetricsStrip.kt',
      name: 'HomeMetricsStrip.kt',
      isDir: false,
      sizeLabel: '10.2 KB',
      language: 'kotlin',
      preview: `@Composable
internal fun HomeMetricsStrip(
  devices: List<AgentDevice>,
  operations: DeviceMetricsOperations,
  onOpenDevice: (AgentDevice) -> Unit,
) {
  // 首页顶栏下方实时硬件健康条：CPU / 内存 / 电池 / 温度 / 风扇
  // 点击直达设备详情与电源控制
}`,
    },
    {
      path: '/home/chen/Agents-Anywhere/android/app/src/main/java/com/agentsanywhere/app/ui/screens/devices/DevicePowerSection.kt',
      name: 'DevicePowerSection.kt',
      isDir: false,
      sizeLabel: '8.1 KB',
      language: 'kotlin',
      preview: `// 三项电源控制相互独立：
// 1. 保持唤醒 (systemd-inhibit / caffeinate)
// 2. 关闭显示器 (wlopm / xset)
// 3. 电源方案 (performance / balanced / power-saver)
ProfileSegmentBar(
  selected = power.profile,
  onSelect = { profile -> controller.setProfile(connectorId, profile) },
)`,
    },
    {
      path: '/home/chen/Agents-Anywhere/PROJECT.md',
      name: 'PROJECT.md',
      isDir: false,
      sizeLabel: '20.6 KB',
      language: 'markdown',
      preview: `# Agents Anywhere 自托管个人版
- 线上服务：https://34-180-83-53.sslip.io (origin-tokyo)
- 数据库：PostgreSQL 17 · Redis 8
- 客户端：Android Jetpack Compose + DSH Bridge`,
    },
  ],
  'proj-bridge': [
    {
      path: '/home/chen/antigravity-bridge/src/adapter.ts',
      name: 'adapter.ts',
      isDir: false,
      sizeLabel: '6.2 KB',
      language: 'typescript',
      preview: `export async function pollTranscript(sessionId: string) {
  // 约 0.5s 轮询官方 transcript，转换 thinking、正文与工具调用到 ACP 时间线
  const events = await readNativeTranscript(sessionId);
  return mapToAcpTimeline(events);
}`,
    },
    {
      path: '/home/chen/antigravity-bridge/src/models.ts',
      name: 'models.ts',
      isDir: false,
      sizeLabel: '2.9 KB',
      language: 'typescript',
      preview: `export const DEFAULT_MODEL_CATALOG = [
  'gemini-4-neon-high',
  'gemini-4-carbon-medium',
  'gemini-4-hydrogen-medium',
  'claude-opus-5-5-high',
  'claude-sonnet-5-5-medium',
];`,
    },
  ],
  'proj-dsh': [
    {
      path: '/home/chen/dsh-plugin-next/src/system_metrics.py',
      name: 'system_metrics.py',
      isDir: false,
      sizeLabel: '4.7 KB',
      language: 'python',
      preview: `def sample_sysfs_metrics() -> dict:
    """直接读取 /sys 与 /proc，不 fork 子进程，样本缓存 2 秒。"""
    return {
        "cpu": read_cpu_usage(),
        "memory": read_meminfo(),
        "temperature": read_hwmon_temps(),
        "fans": read_fan_rpm(),
    }`,
    },
  ],
};

const NOW = Date.now();

export const INITIAL_DEVICES: AgentDevice[] = [
  {
    id: 'conn_-hxrAnWXxP_t9w',
    name: 'chen-workstation',
    deviceOs: 'linux',
    osLabel: 'Ubuntu 24.04 · 32 核',
    online: true,
    ipLabel: 'origin-tokyo 桥接 · 86ms',
    connectorVersion: 'v2.3.0',
    confirmQuitOnShutdown: true,
    metrics: {
      capturedAt: NOW - 2_000,
      cpu: { percent: 8.8, cores: 32 },
      memory: {
        percent: 67.0,
        usedBytes: 21.4 * 1024 * 1024 * 1024,
        totalBytes: 32 * 1024 * 1024 * 1024,
      },
      battery: { percent: 100, plugged: true },
      temperature: { cpuCelsius: 73, gpuCelsius: 46 },
      fans: { rpm: 2700, perFanRpm: [2500, 2700] },
    },
    metricsHistory: [
      { cpu: 14.2, mem: 64.8, temp: 69 },
      { cpu: 18.6, mem: 65.4, temp: 71 },
      { cpu: 12.1, mem: 66.0, temp: 72 },
      { cpu: 10.4, mem: 66.5, temp: 72 },
      { cpu: 15.8, mem: 66.8, temp: 74 },
      { cpu: 9.6, mem: 67.1, temp: 73 },
      { cpu: 8.8, mem: 67.0, temp: 73 },
    ],
    power: {
      inhibited: true,
      supportsInhibit: true,
      supportsDisplayOff: true,
      displayOffLastAt: null,
      profile: 'balanced',
      supportsProfile: true,
    },
    runtimes: [
      {
        id: 'rt-antigravity-desktop',
        type: 'antigravity-desktop',
        name: 'Antigravity Desktop',
        maturity: '桌面桥接',
        status: 'running',
        activeSessions: 2,
        supportsModelCatalog: true,
        supportsPermissionCatalog: true,
        supportsInterrupt: false,
      },
      {
        id: 'rt-dsh',
        type: 'dsh',
        name: 'DSH Bridge',
        status: 'running',
        activeSessions: 1,
        supportsModelCatalog: true,
        supportsPermissionCatalog: true,
        supportsInterrupt: true,
      },
      {
        id: 'rt-codex',
        type: 'codex',
        name: 'Codex CLI',
        status: 'available',
        activeSessions: 1,
        supportsModelCatalog: true,
        supportsPermissionCatalog: true,
        supportsInterrupt: true,
      },
      {
        id: 'rt-claude',
        type: 'claude',
        name: 'Claude Code',
        status: 'stopped',
        activeSessions: 0,
        supportsModelCatalog: true,
        supportsPermissionCatalog: true,
        supportsInterrupt: true,
      },
    ],
  },
  {
    id: 'conn_macbook_m4_dev',
    name: 'MacBook-Pro-M4',
    deviceOs: 'macos',
    osLabel: 'macOS 15.3 · 14 核',
    online: false,
    ipLabel: '离线 · 上次在线 3 小时前',
    connectorVersion: 'v2.2.8',
    confirmQuitOnShutdown: false,
    metrics: null,
    power: {
      inhibited: false,
      supportsInhibit: true,
      supportsDisplayOff: true,
      displayOffLastAt: null,
      profile: 'power-saver',
      supportsProfile: false,
    },
    runtimes: [
      {
        id: 'rt-mac-codex',
        type: 'codex',
        name: 'Codex CLI',
        status: 'stopped',
        activeSessions: 0,
        supportsModelCatalog: true,
        supportsPermissionCatalog: true,
        supportsInterrupt: true,
      },
      {
        id: 'rt-mac-claude',
        type: 'claude',
        name: 'Claude Code',
        status: 'stopped',
        activeSessions: 0,
        supportsModelCatalog: true,
        supportsPermissionCatalog: true,
        supportsInterrupt: true,
      },
    ],
  },
];

export const INITIAL_PROJECTS: AgentProject[] = [
  {
    id: 'proj-aa',
    name: 'Agents-Anywhere',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    workspacePath: '/home/chen/Agents-Anywhere',
    pinned: true,
    updatedAt: NOW - 120_000,
  },
  {
    id: 'proj-bridge',
    name: 'antigravity-bridge',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    workspacePath: '/home/chen/antigravity-bridge',
    pinned: false,
    updatedAt: NOW - 900_000,
  },
  {
    id: 'proj-dsh',
    name: 'dsh-plugin-next',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    workspacePath: '/home/chen/dsh-plugin-next',
    pinned: false,
    updatedAt: NOW - 3_600_000,
  },
];

export const INITIAL_SESSIONS: AgentSession[] = [
  {
    id: 'sess-ui-redesign',
    projectId: 'proj-aa',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    runtime: 'antigravity-desktop',
    runtimeLabel: 'Antigravity Desktop',
    title: 'Android 客户端视觉重塑与电源面板优化',
    status: 'waiting_approval',
    pinned: true,
    archived: false,
    updatedAt: NOW - 90_000,
    updatedAtLabel: '2 分钟前',
    modelId: 'gemini-4-neon',
    effortId: 'high',
    permissionId: 'request_approval',
    timeline: [
      {
        id: 'msg-1',
        role: 'user',
        timestampLabel: '14:22',
        content: '帮我梳理 Android 端现在的配色和电源面板，电源方案选中态现在居然是红色 danger 样式，把这套视觉整体升级得更精致耐看。',
      },
      {
        id: 'msg-2',
        role: 'assistant',
        timestampLabel: '14:23',
        thinkingSummary:
          '已检查 Theme.kt、HomeMetricsStrip.kt 和 DevicePowerSection.kt。原版缺乏材质层次，且 ProfileButton 误复用了 SmallActionButton(danger = selected) 导致选中电源方案呈现红色警告态。建议采用曜石黑与铂金白双材质体系、精密环形仪表与物理内凹分段滑块。',
        thinkingDuration: '3.8s',
        toolCalls: [
          {
            id: 'tc-1',
            kind: 'edit',
            title: '修改了 Theme.kt 与 DevicePowerSection.kt',
            filePath: 'android/app/src/main/java/com/agentsanywhere/app/ui/screens/devices/DevicePowerSection.kt',
            diffLines: [
              { type: 'ctx', text: 'private fun ProfileButton(label: String, selected: Boolean) {' },
              { type: 'del', text: '  SmallActionButton(icon = Lucide.Zap, label = label, danger = selected)' },
              { type: 'add', text: '  SegmentedProfileOption(label = label, selected = selected, accent = colors.accent)' },
              { type: 'ctx', text: '}' },
            ],
            durationLabel: '0.6s',
            status: 'done',
          },
          {
            id: 'tc-2',
            kind: 'command',
            title: '执行了 ./gradlew testDebugUnitTest',
            command: 'JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew testDebugUnitTest',
            output: 'BUILD SUCCESSFUL in 14s\n42 tests completed, 0 failed',
            durationLabel: '14.2s',
            status: 'done',
          },
        ],
        content:
          '已完成 Android 端视觉极简重塑与电源面板修复：\n\n1. **克制单色层级**：采用极简浅纸白与哑光曜石黑双套外观，去掉冗余色块与装饰描边，只用留白、字号与 `1px` 细线建立清晰的阅读秩序。\n2. **减法信息架构**：首页将设备状态收束为一行实时状态条，待批准事项直达处理，不再重复堆叠相同会话。\n3. **电源方案修复**：将电源方案改为单色滑块切换，彻底移除原版 `danger = selected` 导致的误标红。',
        approval: {
          id: 'appr-1',
          title: '允许构建并输出调试 APK？',
          command: './gradlew assembleDebug && cp app/build/outputs/apk/debug/app-debug.apk ../dist/',
          riskSummary: '将在工作区 `dist/` 写入新的 Android 调试安装包（约 18.4 MB）',
          resolution: 'pending',
        },
      },
    ],
  },
  {
    id: 'sess-transcript-poll',
    projectId: 'proj-bridge',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    runtime: 'antigravity-desktop',
    runtimeLabel: 'Antigravity Desktop',
    title: 'ACP 时间线 0.5s 增量轮询与工具输出透传',
    status: 'running',
    pinned: false,
    archived: false,
    updatedAt: NOW - 240_000,
    updatedAtLabel: '4 分钟前',
    modelId: 'gemini-4-hydrogen',
    effortId: 'medium',
    permissionId: 'auto_review',
    timeline: [
      {
        id: 'msg-b1',
        role: 'user',
        timestampLabel: '14:15',
        content: '验证一下 echo AA_TOOL_OK 的工具调用和输出是否能正常进入手机端 ACP 时间线。',
      },
      {
        id: 'msg-b2',
        role: 'assistant',
        timestampLabel: '14:16',
        thinkingSummary: '正在比对 antigravity-bridge 轮询偏移量与 GENERIC 工具回传格式，确认 tool_result 节点完整落库。',
        thinkingDuration: '1.9s',
        toolCalls: [
          {
            id: 'tc-b1',
            kind: 'command',
            title: '执行了 echo AA_TOOL_OK',
            command: 'echo AA_TOOL_OK',
            output: 'AA_TOOL_OK',
            durationLabel: '0.1s',
            status: 'done',
          },
        ],
        content: '端到端验证通过：原生 transcript 已记录 `gemini-4-hydrogen-medium`，工具参数与标准输出 `AA_TOOL_OK` 均在 500ms 内同步到手机端时间线。',
      },
    ],
  },
  {
    id: 'sess-tokyo-tls',
    projectId: 'proj-aa',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    runtime: 'codex',
    runtimeLabel: 'Codex CLI',
    title: '东京 VM Caddy TLS 续期与延迟压测',
    status: 'unread',
    pinned: false,
    archived: false,
    updatedAt: NOW - 1_400_000,
    updatedAtLabel: '23 分钟前',
    modelId: 'claude-sonnet-5-5',
    effortId: 'medium',
    permissionId: 'auto_review',
    timeline: [
      {
        id: 'msg-t1',
        role: 'user',
        timestampLabel: '13:52',
        content: '检查一下 34-180-83-53.sslip.io 的 HTTPS 证书有效期和 /api/v2/health/ready 响应耗时。',
      },
      {
        id: 'msg-t2',
        role: 'assistant',
        timestampLabel: '13:53',
        toolCalls: [
          {
            id: 'tc-t1',
            kind: 'command',
            title: '执行了 curl 健康检查',
            command: 'curl -s -w "\\nTTFB: %{time_starttransfer}s\\n" https://34-180-83-53.sslip.io/api/v2/health/ready',
            output: '{"status":"ready","schemaVersion":"2.58"}\nTTFB: 0.094s',
            durationLabel: '0.2s',
            status: 'done',
          },
        ],
        content: '东京实例健康检查正常（`schemaVersion: 2.58`），国内直连首包耗时 **94ms**（原美西实例约 260ms），Let’s Encrypt 证书剩余 74 天，由 `caddy.service` 自动续期。',
      },
    ],
  },
  {
    id: 'sess-dsh-metrics',
    projectId: 'proj-dsh',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    runtime: 'dsh',
    runtimeLabel: 'DSH Bridge',
    title: 'sysfs 传感器采样器 2 秒缓存与风扇转速修复',
    status: 'idle',
    pinned: false,
    archived: false,
    updatedAt: NOW - 5_200_000,
    updatedAtLabel: '1 小时前',
    modelId: 'gemini-4-carbon',
    effortId: 'medium',
    permissionId: 'request_approval',
    timeline: [
      {
        id: 'msg-d1',
        role: 'user',
        timestampLabel: '12:40',
        content: '确认双风扇 RPM 在 sysfs hwmon 下读取正常，并且缺失传感器字段不要填 0。',
      },
      {
        id: 'msg-d2',
        role: 'assistant',
        timestampLabel: '12:42',
        content: '已核对 `system_metrics.py`：CPU/GPU 温度与双风扇（2500 / 2700 rpm）均直接从 `/sys/class/hwmon` 读取，无子进程 fork；缺失传感器返回 `null`，移动端渲染为 `—`。',
      },
    ],
  },
  {
    id: 'sess-archived-gateway',
    projectId: 'proj-aa',
    connectorId: 'conn_-hxrAnWXxP_t9w',
    runtime: 'codex',
    runtimeLabel: 'Codex CLI',
    title: '清理模型网关 v2_58 迁移与内存瘦身',
    status: 'idle',
    pinned: false,
    archived: true,
    updatedAt: NOW - 86_400_000,
    updatedAtLabel: '昨天',
    modelId: 'claude-opus-5-5',
    effortId: 'high',
    permissionId: 'full_access',
    timeline: [
      {
        id: 'msg-a1',
        role: 'user',
        timestampLabel: '昨天 19:10',
        content: '执行 v2_58 迁移清理冗余网关表并核对容器 RSS 内存。',
      },
      {
        id: 'msg-a2',
        role: 'assistant',
        timestampLabel: '昨天 19:15',
        content: '已完成 `v2_58` 数据库迁移，Server 容器 RSS 从 243 MiB 降至 **191.7 MiB**，空闲 CPU 约 5%。',
      },
    ],
  },
];

export const INITIAL_APP_STATE: AppState = {
  appearance: 'light',
  visualStyle: 'linear',
  profile: {
    displayName: 'Chen',
    email: 'admin@local.test',
    serverUrl: 'https://34-180-83-53.sslip.io',
    role: '管理员',
    notificationsEnabled: true,
  },
  devices: INITIAL_DEVICES,
  projects: INITIAL_PROJECTS,
  sessions: INITIAL_SESSIONS,
  expandedProjectIds: ['proj-aa', 'proj-bridge'],
  sessionStatusFilter: 'active',
  selectedDeviceFilterId: null,
  selectedRuntimeFilter: null,
};
