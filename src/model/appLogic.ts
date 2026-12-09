import { MODEL_CATALOG, PERMISSION_CATALOG } from './seedData.ts';
import type {
  AgentDevice,
  AgentProject,
  AgentSession,
  AppearanceMode,
  DeviceMetrics,
  MetricSamplePoint,
  PowerProfile,
  ProjectSessionStatusFilter,
  RuntimeType,
  TimelineApproval,
  TimelineItem,
} from './types.ts';

export function formatPercent(value: number | null | undefined): string {
  if (value == null || Number.isNaN(value)) return '—';
  const rounded =
    value >= 10 || Number.isInteger(value) ? Math.round(value).toString() : value.toFixed(1);
  return `${rounded}%`;
}

export function formatCelsius(value: number | null | undefined): string {
  if (value == null || Number.isNaN(value)) return '—';
  return `${Math.round(value)}°C`;
}

export function formatRpm(value: number | null | undefined): string {
  if (value == null || Number.isNaN(value)) return '—';
  return `${Math.round(value).toLocaleString('en-US')} rpm`;
}

export function formatRpmCompact(value: number | null | undefined): string {
  if (value == null || Number.isNaN(value)) return '—';
  if (value >= 1000) return `${(value / 1000).toFixed(1)}k`;
  return `${Math.round(value)}`;
}

export function formatMemoryUsage(
  usedBytes: number | null | undefined,
  totalBytes: number | null | undefined,
): string | null {
  if (usedBytes == null || totalBytes == null || totalBytes <= 0) return null;
  const gb = 1024 * 1024 * 1024;
  return `${(usedBytes / gb).toFixed(1)} / ${(totalBytes / gb).toFixed(0)} GB`;
}

export function formatAgeSeconds(
  capturedAtMillis: number | null | undefined,
  nowMillis: number,
): string | null {
  if (capturedAtMillis == null) return null;
  const seconds = Math.max(0, Math.floor((nowMillis - capturedAtMillis) / 1000));
  if (seconds < 60) return `${seconds} 秒前`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)} 分钟前`;
  return `${Math.floor(seconds / 3600)} 小时前`;
}

export function formatFileSize(sizeBytes: number): string {
  if (sizeBytes < 1024) return `${sizeBytes} B`;
  if (sizeBytes < 1024 * 1024) return `${(sizeBytes / 1024).toFixed(1)} KB`;
  return `${(sizeBytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatClockLabel(date: Date = new Date()): string {
  return `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
}

export function resolveEffectiveDark(
  appearance: AppearanceMode,
  systemPrefersDark: boolean,
): boolean {
  return appearance === 'dark' || (appearance === 'system' && systemPrefersDark);
}

export type MetricSeverity = 'normal' | 'warm' | 'danger';

export function getMetricSeverity(
  kind: 'cpu' | 'memory' | 'temp' | 'battery',
  value: number | null | undefined,
  plugged?: boolean | null,
): MetricSeverity {
  if (value == null || Number.isNaN(value)) return 'normal';
  switch (kind) {
    case 'cpu':
      if (value >= 90) return 'danger';
      if (value >= 75) return 'warm';
      return 'normal';
    case 'memory':
      if (value >= 90) return 'danger';
      if (value >= 75) return 'warm';
      return 'normal';
    case 'temp':
      if (value >= 85) return 'danger';
      if (value >= 72) return 'warm';
      return 'normal';
    case 'battery':
      if (plugged === false && value <= 15) return 'danger';
      if (plugged === false && value <= 25) return 'warm';
      return 'normal';
  }
}

export interface DeviceAlert {
  deviceId: string;
  deviceName: string;
  severity: 'warm' | 'danger';
  message: string;
}

export function getDeviceAlerts(devices: AgentDevice[]): DeviceAlert[] {
  const alerts: DeviceAlert[] = [];
  for (const device of devices) {
    if (!device.online || !device.metrics) continue;
    const temp = device.metrics.temperature?.cpuCelsius;
    if (temp != null && temp >= 78) {
      alerts.push({
        deviceId: device.id,
        deviceName: device.name,
        severity: temp >= 85 ? 'danger' : 'warm',
        message: `CPU 温度偏高 (${Math.round(temp)}°C)`,
      });
    }
    const mem = device.metrics.memory?.percent;
    if (mem != null && mem >= 85) {
      alerts.push({
        deviceId: device.id,
        deviceName: device.name,
        severity: mem >= 92 ? 'danger' : 'warm',
        message: `内存占用偏高 (${formatPercent(mem)})`,
      });
    }
    const bat = device.metrics.battery;
    if (bat && bat.plugged === false && bat.percent != null && bat.percent <= 20) {
      alerts.push({
        deviceId: device.id,
        deviceName: device.name,
        severity: bat.percent <= 15 ? 'danger' : 'warm',
        message: `未接电源且电量较低 (${formatPercent(bat.percent)})`,
      });
    }
  }
  return alerts;
}

export function sessionMatchesFilter(
  session: AgentSession,
  statusFilter: ProjectSessionStatusFilter,
  deviceId: string | null,
  runtime: RuntimeType | null,
): boolean {
  if (statusFilter === 'active' && session.archived) return false;
  if (statusFilter === 'archived' && !session.archived) return false;
  if (deviceId && session.connectorId !== deviceId) return false;
  if (runtime && session.runtime !== runtime) return false;
  return true;
}

export function sortSessions(sessions: AgentSession[]): AgentSession[] {
  const statusWeight: Record<AgentSession['status'], number> = {
    waiting_approval: 4,
    running: 3,
    unread: 2,
    error: 1,
    idle: 0,
  };
  return [...sessions].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    if (statusWeight[a.status] !== statusWeight[b.status]) {
      return statusWeight[b.status] - statusWeight[a.status];
    }
    return b.updatedAt - a.updatedAt;
  });
}

export function sortProjects(projects: AgentProject[], sessions: AgentSession[]): AgentProject[] {
  const latestByProject = new Map<string, number>();
  for (const s of sessions) {
    const prev = latestByProject.get(s.projectId) ?? 0;
    if (s.updatedAt > prev) latestByProject.set(s.projectId, s.updatedAt);
  }
  return [...projects].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    const aTime = Math.max(a.updatedAt, latestByProject.get(a.id) ?? 0);
    const bTime = Math.max(b.updatedAt, latestByProject.get(b.id) ?? 0);
    return bTime - aTime;
  });
}

export interface PendingApprovalEntry {
  session: AgentSession;
  approval: TimelineApproval;
}

export function getPendingApprovals(sessions: AgentSession[]): PendingApprovalEntry[] {
  const results: PendingApprovalEntry[] = [];
  for (const session of sessions) {
    if (session.archived) continue;
    for (const item of session.timeline) {
      if (item.approval && item.approval.resolution === 'pending') {
        results.push({ session, approval: item.approval });
      }
    }
  }
  return results;
}

export function getSessionPreview(session: AgentSession): string | null {
  if (session.timeline.length === 0) return null;
  const last = session.timeline[session.timeline.length - 1];
  if (last.approval?.resolution === 'pending') {
    return `待批准：${last.approval.title}`;
  }
  const plain = last.content
    .replace(/\*\*([^*]+)\*\*/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();
  if (!plain) return null;
  return last.role === 'user' ? `你：${plain}` : plain;
}

export function getModelDisplay(
  modelId: string,
  effortId: string,
): { modelLabel: string; effortLabel: string } {
  const model = MODEL_CATALOG.find((m) => m.id === modelId) ?? MODEL_CATALOG[0];
  const effort =
    model.efforts.find((e) => e.id === effortId) ?? model.efforts[model.efforts.length - 1];
  return {
    modelLabel: model.shortLabel,
    effortLabel: effort?.label ?? '默认',
  };
}

export function getPermissionDisplay(permissionId: string): string {
  return PERMISSION_CATALOG.find((p) => p.id === permissionId)?.label ?? '请求批准';
}

export function resolveApprovalInSession(
  session: AgentSession,
  approvalId: string,
  resolution: Exclude<TimelineApproval['resolution'], 'pending'>,
): AgentSession {
  let resolvedApproval: TimelineApproval | null = null;
  const nextTimeline = session.timeline.map((item) => {
    if (item.approval && item.approval.id === approvalId) {
      resolvedApproval = item.approval;
      return {
        ...item,
        approval: {
          ...item.approval,
          resolution,
        },
      };
    }
    return item;
  });

  if (resolvedApproval) {
    const approvedEntry: TimelineApproval = resolvedApproval;
    const timestampLabel = formatClockLabel();
    const followUp: TimelineItem =
      resolution === 'denied'
        ? {
            id: `msg-appr-deny-${Date.now()}`,
            role: 'assistant',
            timestampLabel,
            content: `已取消执行「${approvedEntry.title}」，未修改或写入任何文件。如果你希望调整命令参数或改用其他方式，请直接告诉我。`,
          }
        : {
            id: `msg-appr-ok-${Date.now()}`,
            role: 'assistant',
            timestampLabel,
            toolCalls: [
              {
                id: `tc-appr-${Date.now()}`,
                kind: 'command',
                title: `已执行：${approvedEntry.title.replace(/[？?]$/, '')}`,
                command: approvedEntry.command,
                output: 'EXIT 0 · 命令执行完成，产物已同步输出至目标目录。',
                durationLabel: '2.4s',
                status: 'done',
              },
            ],
            content:
              resolution === 'approved_session'
                ? '命令已执行成功，并已记录**本会话内免重复审批**，后续同类工作区构建指令将直接放行。'
                : '命令已按批准执行完成，输出无异常。你可以继续下达下一步指令。',
          };
    nextTimeline.push(followUp);
  }

  const hasOtherPending = nextTimeline.some((i) => i.approval?.resolution === 'pending');
  return {
    ...session,
    status: hasOtherPending ? 'waiting_approval' : 'idle',
    sessionApproved: resolution === 'approved_session' ? true : session.sessionApproved,
    updatedAt: Date.now(),
    updatedAtLabel: '刚刚',
    timeline: nextTimeline,
  };
}

export function buildInterruptedTimelineItem(): TimelineItem {
  return {
    id: `msg-interrupt-${Date.now()}`,
    role: 'assistant',
    timestampLabel: formatClockLabel(),
    interrupted: true,
    content: '已按你的指令中断本次运行。可以补充上下文后重新发送。',
  };
}

export function buildSimulatedAssistantReply(
  prompt: string,
  modelLabel: string,
  effortLabel: string,
  sessionApproved = false,
): TimelineItem {
  const trimmed = prompt.trim();
  const timestampLabel = formatClockLabel();

  return {
    id: `msg-ai-${Date.now()}`,
    role: 'assistant',
    timestampLabel,
    thinkingSummary: `已使用 ${modelLabel}（推理强度：${effortLabel}）分析工作区上下文，核对相关组件状态与文件依赖。${
      sessionApproved ? '本会话已开启同类操作免审批。' : ''
    }`,
    thinkingDuration: '1.4s',
    toolCalls: [
      {
        id: `tc-${Date.now()}`,
        kind: 'search',
        title: '检索了工作区相关实现',
        command: `rg -n "${trimmed.slice(0, 24).replace(/"/g, '')}" src`,
        output: '已定位 3 处关联文件，无冲突改动。',
        durationLabel: '0.3s',
        status: 'done',
      },
    ],
    content: `已收到指令：「${trimmed}」。\n\n我已同步检查当前工作区，准备好按照 **${modelLabel} · ${effortLabel}** 的配置推进下一步。你可以继续补充细节，或在下方切换模型与权限模式。`,
  };
}

export function computeBulkArchivePlan(
  sessions: AgentSession[],
  selectedIds: string[],
  targetArchive: boolean,
): { affectedIds: string[]; skippedCount: number } {
  const idSet = new Set(selectedIds);
  const affectedIds: string[] = [];
  let skippedCount = 0;

  for (const s of sessions) {
    if (!idSet.has(s.id)) continue;
    if (s.archived !== targetArchive) {
      affectedIds.push(s.id);
    } else {
      skippedCount += 1;
    }
  }
  return { affectedIds, skippedCount };
}

export function appendMetricsHistory(
  history: MetricSamplePoint[] | undefined,
  metrics: DeviceMetrics,
  maxLength = 12,
): MetricSamplePoint[] {
  const nextPoint: MetricSamplePoint = {
    cpu: metrics.cpu?.percent ?? 0,
    mem: metrics.memory?.percent ?? 0,
    temp: metrics.temperature?.cpuCelsius ?? 0,
  };
  const base = history ?? [];
  const next = [...base, nextPoint];
  return next.length > maxLength ? next.slice(next.length - maxLength) : next;
}

export function jitterDeviceMetrics(metrics: DeviceMetrics, nowMillis: number): DeviceMetrics {
  const clamp = (v: number, min: number, max: number) => Math.max(min, Math.min(max, v));
  const cpuPct =
    metrics.cpu?.percent != null
      ? Number(clamp(metrics.cpu.percent + (Math.random() - 0.48) * 2.4, 3.2, 42.0).toFixed(1))
      : null;
  const memPct =
    metrics.memory?.percent != null
      ? Number(clamp(metrics.memory.percent + (Math.random() - 0.5) * 0.6, 58, 78).toFixed(1))
      : null;
  const cpuTemp =
    metrics.temperature?.cpuCelsius != null
      ? Math.round(clamp(metrics.temperature.cpuCelsius + (Math.random() - 0.5) * 2, 62, 82))
      : null;
  const fanRpm =
    metrics.fans?.rpm != null
      ? Math.round(clamp(metrics.fans.rpm + (Math.random() - 0.5) * 120, 2200, 3100))
      : null;

  return {
    ...metrics,
    capturedAt: nowMillis,
    cpu: metrics.cpu ? { ...metrics.cpu, percent: cpuPct } : null,
    memory:
      metrics.memory && memPct != null && metrics.memory.totalBytes != null
        ? {
            ...metrics.memory,
            percent: memPct,
            usedBytes: (memPct / 100) * metrics.memory.totalBytes,
          }
        : metrics.memory,
    temperature: metrics.temperature ? { ...metrics.temperature, cpuCelsius: cpuTemp } : null,
    fans: metrics.fans
      ? {
          rpm: fanRpm,
          perFanRpm:
            fanRpm != null ? [Math.max(1800, fanRpm - 180), fanRpm] : metrics.fans.perFanRpm,
        }
      : null,
  };
}

export function updateDevicePowerProfile(
  devices: AgentDevice[],
  deviceId: string,
  profile: PowerProfile,
): AgentDevice[] {
  return devices.map((d) =>
    d.id === deviceId
      ? {
          ...d,
          power: { ...d.power, profile },
        }
      : d,
  );
}

export function toggleDeviceInhibit(
  devices: AgentDevice[],
  deviceId: string,
  inhibited: boolean,
): AgentDevice[] {
  return devices.map((d) =>
    d.id === deviceId
      ? {
          ...d,
          power: { ...d.power, inhibited },
        }
      : d,
  );
}

export function recordDeviceDisplayOff(
  devices: AgentDevice[],
  deviceId: string,
  nowMillis: number,
): AgentDevice[] {
  return devices.map((d) =>
    d.id === deviceId
      ? {
          ...d,
          power: { ...d.power, displayOffLastAt: nowMillis },
        }
      : d,
  );
}

export function onlineAgentCount(device: AgentDevice): number {
  return device.runtimes.filter((r) => r.status === 'running' || r.status === 'available').length;
}
