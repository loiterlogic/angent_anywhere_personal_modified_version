import React, { useMemo, useState } from 'react';
import {
  AlertTriangle,
  Archive,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Ellipsis,
  FolderPlus,
  Monitor,
  Pencil,
  Pin,
  Plus,
  RotateCcw,
  SlidersHorizontal,
  Trash2,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import {
  formatCelsius,
  formatPercent,
  getDeviceAlerts,
  getMetricSeverity,
  getPendingApprovals,
  getSessionPreview,
  sessionMatchesFilter,
  sortProjects,
  sortSessions,
} from '../model/appLogic';
import type {
  AgentDevice,
  AgentProject,
  AgentSession,
  ProjectSessionStatusFilter,
  RuntimeType,
  TimelineApproval,
  VisualStyleMode,
} from '../model/types';
import { RuntimeBadgeIcon, runtimeDisplayName, SessionStatusLabel } from './AgentGlyph';
import { ConfirmDialog, ModalBottomSheet, useEscapeKey } from './ConfirmDialog';
import { SPRING_ACCORDION, SPRING_SNAPPY } from './MotionPrimitives';

interface HomeScreenProps {
  devices: AgentDevice[];
  projects: AgentProject[];
  sessions: AgentSession[];
  expandedProjectIds: string[];
  statusFilter: ProjectSessionStatusFilter;
  selectedRuntimeFilter: RuntimeType | null;
  visualStyle: VisualStyleMode;
  nowMillis: number;
  userInitial: string;
  onOpenProfile: () => void;
  onOpenDevices: () => void;
  onOpenDeviceDetail: (deviceId: string) => void;
  onOpenSession: (sessionId: string) => void;
  onResolveApproval: (
    sessionId: string,
    approvalId: string,
    resolution: Exclude<TimelineApproval['resolution'], 'pending'>,
  ) => void;
  onNewSession: (projectId?: string | null) => void;
  onNewProject: () => void;
  onToggleProjectExpanded: (projectId: string) => void;
  onStatusFilterChange: (filter: ProjectSessionStatusFilter) => void;
  onRuntimeFilterChange: (runtime: RuntimeType | null) => void;
  onRenameSession: (sessionId: string, title: string) => void;
  onToggleSessionPin: (sessionId: string) => void;
  onToggleSessionArchive: (sessionId: string) => void;
  onDeleteSession: (sessionId: string) => void;
  onRenameProject: (projectId: string, name: string) => void;
  onToggleProjectPin: (projectId: string) => void;
  onArchiveProjectSessions: (projectId: string) => void;
  onDeleteProject: (projectId: string) => void;
}

export function HomeScreen({
  devices,
  projects,
  sessions,
  expandedProjectIds,
  statusFilter,
  selectedRuntimeFilter,
  userInitial,
  onOpenProfile,
  onOpenDevices,
  onOpenDeviceDetail,
  onOpenSession,
  onResolveApproval,
  onNewSession,
  onNewProject,
  onToggleProjectExpanded,
  onStatusFilterChange,
  onRuntimeFilterChange,
  onRenameSession,
  onToggleSessionPin,
  onToggleSessionArchive,
  onDeleteSession,
  onRenameProject,
  onToggleProjectPin,
  onArchiveProjectSessions,
  onDeleteProject,
}: HomeScreenProps) {
  const [filterDrawerOpen, setFilterDrawerOpen] = useState(false);
  const [sessionActionTarget, setSessionActionTarget] = useState<AgentSession | null>(null);
  const [renamingSession, setRenamingSession] = useState<AgentSession | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [projectActionTarget, setProjectActionTarget] = useState<AgentProject | null>(null);
  const [editingProject, setEditingProject] = useState<AgentProject | null>(null);
  const [projectNameDraft, setProjectNameDraft] = useState('');
  const [activeDeviceIdx, setActiveDeviceIdx] = useState(0);
  const [approvalIdx, setApprovalIdx] = useState(0);

  // Guarded destructive confirmation states
  const [confirmArchiveProject, setConfirmArchiveProject] = useState<AgentProject | null>(null);
  const [confirmDeleteProject, setConfirmDeleteProject] = useState<AgentProject | null>(null);
  const [confirmDeleteSession, setConfirmDeleteSession] = useState<AgentSession | null>(null);

  const onlineDevices = useMemo(() => devices.filter((d) => d.online), [devices]);
  const currentOnlineDevice =
    onlineDevices.length > 0 ? onlineDevices[activeDeviceIdx % onlineDevices.length] : null;
  const deviceOnlineMap = useMemo(() => {
    const map = new Map<string, boolean>();
    for (const d of devices) map.set(d.id, d.online);
    return map;
  }, [devices]);

  const deviceAlerts = useMemo(() => getDeviceAlerts(devices), [devices]);

  const filteredSessions = useMemo(
    () =>
      sortSessions(
        sessions.filter((s) =>
          sessionMatchesFilter(s, statusFilter, null, selectedRuntimeFilter),
        ),
      ),
    [sessions, statusFilter, selectedRuntimeFilter],
  );

  // Surface ALL pending approvals across active sessions with safe carousel index
  const pendingApprovals = useMemo(
    () => getPendingApprovals(filteredSessions),
    [filteredSessions],
  );
  const safeApprovalIdx =
    pendingApprovals.length > 0 ? approvalIdx % pendingApprovals.length : 0;
  const currentApproval = pendingApprovals[safeApprovalIdx] ?? null;

  const sessionsByProject = useMemo(() => {
    const map = new Map<string, AgentSession[]>();
    for (const s of filteredSessions) {
      const list = map.get(s.projectId) ?? [];
      list.push(s);
      map.set(s.projectId, list);
    }
    return map;
  }, [filteredSessions]);

  const orderedProjects = useMemo(
    () => sortProjects(projects, sessions),
    [projects, sessions],
  );

  const visibleProjects = useMemo(() => {
    if (statusFilter === 'active' && !selectedRuntimeFilter) {
      return orderedProjects;
    }
    return orderedProjects.filter((p) => (sessionsByProject.get(p.id)?.length ?? 0) > 0);
  }, [orderedProjects, sessionsByProject, statusFilter, selectedRuntimeFilter]);

  const hasRuntimeFilter = Boolean(selectedRuntimeFilter);

  const currentTempSev = getMetricSeverity(
    'temp',
    currentOnlineDevice?.metrics?.temperature?.cpuCelsius,
  );
  const currentMemSev = getMetricSeverity(
    'memory',
    currentOnlineDevice?.metrics?.memory?.percent,
  );

  return (
    <div className="relative flex flex-col h-full bg-[var(--aa-canvas)] text-[var(--aa-ink)]">
      {/* Calm Editorial Top Bar with Mobile Safe-Area */}
      <header className="shrink-0 aa-pt-safe flex items-center justify-between min-h-[54px] px-3 bg-[var(--aa-canvas)]">
        <button
          type="button"
          onClick={onOpenProfile}
          aria-label="打开个人设置"
          className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-accent-soft)] transition-colors"
        >
          <span className="flex items-center justify-center w-7 h-7 rounded-full bg-[var(--aa-subtle)] text-[var(--aa-ink)] font-semibold text-[11.5px] border border-[var(--aa-border)]">
            {userInitial}
          </span>
        </button>

        <h1 className="text-[15.5px] font-semibold tracking-[-0.02em] text-[var(--aa-ink)] whitespace-nowrap">
          Agents Anywhere
        </h1>

        <button
          type="button"
          onClick={onOpenDevices}
          aria-label="打开设备列表"
          className="relative flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-ink-soft)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
        >
          <Monitor className="w-[18px] h-[18px]" strokeWidth={1.7} />
          {onlineDevices.length > 0 && (
            <span
              aria-hidden="true"
              className={`absolute top-2.5 right-2.5 w-1.5 h-1.5 rounded-full ${
                deviceAlerts.some((a) => a.severity === 'danger')
                  ? 'bg-[var(--aa-signal-danger)]'
                  : deviceAlerts.length > 0
                    ? 'bg-[var(--aa-signal-warm)]'
                    : 'bg-[var(--aa-signal-live)]'
              }`}
            />
          )}
        </button>
      </header>

      {/* Workstation Telemetry Strip — Supports Multi-Device Switching */}
      {currentOnlineDevice ? (
        <div className="shrink-0 flex items-center border-y border-[var(--aa-border)] bg-[var(--aa-surface)]/70">
          <button
            type="button"
            onClick={() => onOpenDeviceDetail(currentOnlineDevice.id)}
            aria-label={`查看设备 ${currentOnlineDevice.name} 实时指标与电源控制`}
            className="flex-1 min-w-0 flex items-center justify-between gap-2 pl-4 pr-3 min-h-[44px] hover:bg-[var(--aa-accent-soft)]/45 transition-colors text-left"
          >
            <span className="flex items-center gap-2 min-w-0">
              <span
                className="w-1.5 h-1.5 rounded-full bg-[var(--aa-signal-live)] shrink-0"
                aria-hidden="true"
              />
              <span className="text-[12.5px] font-medium text-[var(--aa-ink)] truncate">
                {currentOnlineDevice.name}
              </span>
            </span>

            <span className="flex items-center gap-1.5 shrink-0 text-[11.5px] font-mono tabular-nums text-[var(--aa-muted)]">
              {currentOnlineDevice.metrics ? (
                <span className="flex items-center gap-1">
                  <span>CPU {formatPercent(currentOnlineDevice.metrics.cpu?.percent)}</span>
                  <span aria-hidden="true">·</span>
                  <span
                    className={
                      currentMemSev === 'danger'
                        ? 'text-[var(--aa-signal-danger)] font-semibold'
                        : currentMemSev === 'warm'
                          ? 'text-[var(--aa-signal-warm)] font-semibold'
                          : ''
                    }
                  >
                    内存 {formatPercent(currentOnlineDevice.metrics.memory?.percent)}
                  </span>
                  <span aria-hidden="true">·</span>
                  <span
                    className={
                      currentTempSev === 'danger'
                        ? 'text-[var(--aa-signal-danger)] font-semibold'
                        : currentTempSev === 'warm'
                          ? 'text-[var(--aa-signal-warm)] font-semibold'
                          : ''
                    }
                  >
                    {formatCelsius(currentOnlineDevice.metrics.temperature?.cpuCelsius)}
                  </span>
                </span>
              ) : (
                <span>在线</span>
              )}
              <ChevronRight className="w-3.5 h-3.5 text-[var(--aa-faint)]" />
            </span>
          </button>

          {onlineDevices.length > 1 && (
            <button
              type="button"
              onClick={() => setActiveDeviceIdx((i) => (i + 1) % onlineDevices.length)}
              aria-label={`切换在线设备（当前第 ${(activeDeviceIdx % onlineDevices.length) + 1} 台，共 ${onlineDevices.length} 台）`}
              className="shrink-0 min-h-[44px] px-3 border-l border-[var(--aa-border)] text-[11px] font-mono tabular-nums font-medium text-[var(--aa-muted)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)]/50 transition-colors"
            >
              {(activeDeviceIdx % onlineDevices.length) + 1}/{onlineDevices.length}
            </button>
          )}
        </div>
      ) : (
        <button
          type="button"
          onClick={onOpenDevices}
          className="shrink-0 w-full flex items-center justify-between px-4 min-h-[44px] border-y border-[var(--aa-border)] bg-[var(--aa-surface)]/70 text-[12px] text-[var(--aa-muted)] hover:text-[var(--aa-ink)]"
        >
          <span>当前没有在线工作机</span>
          <span className="inline-flex items-center gap-1 font-medium text-[var(--aa-ink)]">
            <span>前往连接</span>
            <ChevronRight className="w-3.5 h-3.5" />
          </span>
        </button>
      )}

      {/* Scrollable Workspace Content — Generous Bottom Clearance for FAB */}
      <main className="flex-1 overflow-y-auto aa-scroll pb-28">
        {/* Clean Typographic Filter Bar — Distinct FolderPlus icon prevents "+" confusion */}
        <div className="flex items-center justify-between px-4 pt-3.5 pb-1.5">
          <div role="tablist" aria-label="会话状态筛选" className="flex items-center gap-5 pl-1">
            {(
              [
                { id: 'active', label: '活跃' },
                { id: 'archived', label: '已归档' },
                { id: 'all', label: '全部' },
              ] as const
            ).map((tab) => {
              const selected = statusFilter === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  onClick={() => onStatusFilterChange(tab.id)}
                  className={`relative min-h-[44px] flex items-center text-[13px] font-medium transition-colors whitespace-nowrap ${
                    selected
                      ? 'text-[var(--aa-ink)] font-semibold'
                      : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink-soft)]'
                  }`}
                >
                  <span>{tab.label}</span>
                  {selected && (
                    <motion.span
                      layoutId="home-status-underline"
                      transition={SPRING_SNAPPY}
                      className="absolute left-0 right-0 bottom-1.5 h-[1.5px] rounded-full bg-[var(--aa-ink)]"
                    />
                  )}
                </button>
              );
            })}
          </div>

          <div className="flex items-center">
            <button
              type="button"
              onClick={() => setFilterDrawerOpen(true)}
              aria-label="按 Agent 筛选"
              className={`relative flex items-center justify-center w-11 h-11 rounded-full transition-colors ${
                hasRuntimeFilter
                  ? 'text-[var(--aa-ink)] bg-[var(--aa-accent-soft)]'
                  : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)]'
              }`}
            >
              <SlidersHorizontal className="w-4 h-4" strokeWidth={1.7} />
              {hasRuntimeFilter && (
                <span
                  aria-hidden="true"
                  className="absolute top-2.5 right-2.5 w-1.5 h-1.5 rounded-full bg-[var(--aa-ink)]"
                />
              )}
            </button>
            <button
              type="button"
              onClick={onNewProject}
              aria-label="新建项目"
              title="新建项目"
              className="flex items-center justify-center w-11 h-11 -mr-1 rounded-full text-[var(--aa-muted)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
            >
              <FolderPlus className="w-[18px] h-[18px]" strokeWidth={1.7} />
            </button>
          </div>
        </div>

        {/* Active Runtime Filter Indicator */}
        {selectedRuntimeFilter && (
          <div className="px-5 pb-3 flex items-center justify-between text-[12px]">
            <span className="text-[var(--aa-muted)]">
              当前仅显示 <strong className="font-semibold text-[var(--aa-ink)]">{runtimeDisplayName(selectedRuntimeFilter)}</strong> 会话
            </span>
            <button
              type="button"
              onClick={() => onRuntimeFilterChange(null)}
              className="inline-flex items-center gap-1 py-1 px-2 rounded-lg text-[var(--aa-ink)] font-medium hover:bg-[var(--aa-accent-soft)] transition-colors"
            >
              <span>清除筛选</span>
              <X className="w-3 h-3" />
            </button>
          </div>
        )}

        {/* Quiet Hardware Alert Row (only when an online device crosses warning threshold) */}
        {deviceAlerts.length > 0 && (
          <div className="px-4 pb-2.5">
            <button
              type="button"
              onClick={() => onOpenDeviceDetail(deviceAlerts[0].deviceId)}
              className="w-full flex items-center justify-between gap-2 px-3.5 py-2.5 rounded-xl bg-[var(--aa-signal-warm-soft)] border border-[var(--aa-signal-warm-border)] text-left transition-colors hover:opacity-90"
            >
              <span className="flex items-center gap-2 min-w-0 text-[12px] font-medium text-[var(--aa-signal-warm)]">
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">
                  {deviceAlerts[0].deviceName}：{deviceAlerts[0].message}
                </span>
              </span>
              <ChevronRight className="w-3.5 h-3.5 text-[var(--aa-signal-warm)] shrink-0" />
            </button>
          </div>
        )}

        {/* High-Signal Actionable Pending Approval Card (Inline Approve/Deny + Multi-Count) */}
        <AnimatePresence initial={false}>
          {currentApproval && (
            <motion.div
              initial={{ opacity: 0, y: -6 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, height: 0 }}
              transition={SPRING_ACCORDION}
              className="px-4 pt-1 pb-3"
            >
              <div className="rounded-2xl aa-approval-surface p-4 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 text-[11.5px] font-semibold text-[var(--aa-signal-warm)]">
                    <span
                      className="w-1.5 h-1.5 rounded-full bg-[var(--aa-signal-warm)]"
                      aria-hidden="true"
                    />
                    <span>
                      等待你批准执行
                      {pendingApprovals.length > 1
                        ? ` · ${safeApprovalIdx + 1}/${pendingApprovals.length}`
                        : ''}
                    </span>
                  </span>

                  <div className="flex items-center gap-1">
                    {pendingApprovals.length > 1 && (
                      <>
                        <button
                          type="button"
                          aria-label="上一条待批准"
                          onClick={() =>
                            setApprovalIdx(
                              (i) => (i - 1 + pendingApprovals.length) % pendingApprovals.length,
                            )
                          }
                          className="flex items-center justify-center w-7 h-7 rounded-lg text-[var(--aa-muted)] hover:bg-[var(--aa-accent-soft)]"
                        >
                          <ChevronLeft className="w-3.5 h-3.5" />
                        </button>
                        <button
                          type="button"
                          aria-label="下一条待批准"
                          onClick={() =>
                            setApprovalIdx((i) => (i + 1) % pendingApprovals.length)
                          }
                          className="flex items-center justify-center w-7 h-7 rounded-lg text-[var(--aa-muted)] hover:bg-[var(--aa-accent-soft)]"
                        >
                          <ChevronRight className="w-3.5 h-3.5" />
                        </button>
                      </>
                    )}
                    <button
                      type="button"
                      onClick={() => onOpenSession(currentApproval.session.id)}
                      className="inline-flex items-center gap-0.5 text-[11.5px] font-medium text-[var(--aa-ink)] hover:underline underline-offset-2 py-1 pl-1"
                    >
                      <span>查看详情</span>
                      <ChevronRight className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                <div className="space-y-1">
                  <p className="text-[14px] font-semibold text-[var(--aa-ink)] leading-snug">
                    {currentApproval.approval.title}
                  </p>
                  <p className="text-[11.5px] text-[var(--aa-muted)] truncate">
                    来自：{currentApproval.session.title}
                  </p>
                </div>

                <div className="rounded-xl bg-[var(--aa-surface)]/85 border border-[var(--aa-border)] px-3 py-2 font-mono text-[11px] text-[var(--aa-ink-soft)] overflow-x-auto whitespace-nowrap aa-scroll">
                  $ {currentApproval.approval.command}
                </div>

                <div className="flex items-center gap-2 pt-0.5">
                  <motion.button
                    type="button"
                    whileTap={{ scale: 0.97 }}
                    onClick={() =>
                      onResolveApproval(
                        currentApproval.session.id,
                        currentApproval.approval.id,
                        'approved',
                      )
                    }
                    className="flex-1 min-h-[40px] px-3 rounded-xl aa-accent-button text-[12.5px] font-semibold whitespace-nowrap"
                  >
                    批准执行
                  </motion.button>
                  <motion.button
                    type="button"
                    whileTap={{ scale: 0.97 }}
                    onClick={() =>
                      onResolveApproval(
                        currentApproval.session.id,
                        currentApproval.approval.id,
                        'denied',
                      )
                    }
                    className="min-h-[40px] px-4 rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border-strong)] hover:bg-[var(--aa-signal-danger-soft)] hover:text-[var(--aa-signal-danger)] text-[12.5px] font-semibold text-[var(--aa-ink-soft)] whitespace-nowrap transition-colors"
                  >
                    拒绝
                  </motion.button>
                </div>
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {/* Clean Grouped Workspaces */}
        <div className="px-4 pt-2 space-y-5">
          {visibleProjects.length === 0 ? (
            <div className="rounded-2xl aa-surface-card p-8 text-center space-y-2.5">
              <p className="text-[13.5px] font-medium text-[var(--aa-muted)]">
                当前筛选下没有会话
              </p>
              <button
                type="button"
                onClick={() => {
                  onStatusFilterChange('active');
                  onRuntimeFilterChange(null);
                }}
                className="min-h-[44px] px-4 text-[13px] font-medium text-[var(--aa-ink)] underline underline-offset-4"
              >
                恢复默认视图
              </button>
            </div>
          ) : (
            visibleProjects.map((project) => {
              const projectSessions = sessionsByProject.get(project.id) ?? [];
              const expanded = expandedProjectIds.includes(project.id);
              const projectOnline = deviceOnlineMap.get(project.connectorId) ?? true;

              return (
                <section key={project.id} aria-label={project.name} className="space-y-1">
                  {/* Quiet Section Header with 44px Hitboxes */}
                  <div className="flex items-center justify-between gap-1">
                    <button
                      type="button"
                      onClick={() => onToggleProjectExpanded(project.id)}
                      aria-expanded={expanded}
                      className="flex-1 flex items-center gap-1.5 min-w-0 min-h-[44px] px-1 text-left group"
                    >
                      <motion.span
                        animate={{ rotate: expanded ? 0 : -90 }}
                        transition={SPRING_SNAPPY}
                        className="text-[var(--aa-faint)] group-hover:text-[var(--aa-ink)]"
                      >
                        <ChevronDown className="w-3.5 h-3.5" />
                      </motion.span>
                      <span className="text-[13px] font-semibold tracking-[-0.01em] text-[var(--aa-muted)] group-hover:text-[var(--aa-ink)] truncate transition-colors">
                        {project.name}
                      </span>
                      {project.pinned && (
                        <Pin
                          className="w-3 h-3 text-[var(--aa-faint)] shrink-0"
                          aria-label="已置顶"
                        />
                      )}
                      <span className="text-[11.5px] font-mono tabular-nums text-[var(--aa-faint)]">
                        {projectSessions.length}
                      </span>
                      {!projectOnline && (
                        <span className="text-[11px] text-[var(--aa-faint)] whitespace-nowrap">
                          · 设备离线
                        </span>
                      )}
                    </button>

                    <div className="flex items-center shrink-0">
                      <button
                        type="button"
                        onClick={() => onNewSession(project.id)}
                        aria-label={`在 ${project.name} 中新建会话`}
                        className="flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-faint)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
                      >
                        <Plus className="w-4 h-4" />
                      </button>
                      <button
                        type="button"
                        onClick={() => setProjectActionTarget(project)}
                        aria-label={`项目 ${project.name} 操作`}
                        className="flex items-center justify-center w-11 h-11 -mr-1.5 rounded-full text-[var(--aa-faint)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
                      >
                        <Ellipsis className="w-4 h-4" />
                      </button>
                    </div>
                  </div>

                  {/* Clean Hairline Session Group */}
                  <AnimatePresence initial={false}>
                    {expanded && (
                      <motion.div
                        initial={{ height: 0, opacity: 0 }}
                        animate={{ height: 'auto', opacity: 1 }}
                        exit={{ height: 0, opacity: 0 }}
                        transition={SPRING_ACCORDION}
                        className="overflow-hidden"
                      >
                        <div className="rounded-2xl aa-surface-card divide-y divide-[var(--aa-border)] overflow-hidden">
                          {projectSessions.length === 0 ? (
                            <div className="px-4 py-3.5 flex items-center justify-between text-[12.5px] text-[var(--aa-muted)]">
                              <span>暂无会话</span>
                              <button
                                type="button"
                                onClick={() => onNewSession(project.id)}
                                className="min-h-[36px] px-2 font-medium text-[var(--aa-ink)] hover:underline underline-offset-4"
                              >
                                新建会话
                              </button>
                            </div>
                          ) : (
                            projectSessions.map((session) => {
                              const preview = getSessionPreview(session);
                              const sessOnline = deviceOnlineMap.get(session.connectorId) ?? true;
                              return (
                                <div
                                  key={session.id}
                                  className="flex items-center pr-1 hover:bg-[var(--aa-accent-soft)]/45 transition-colors"
                                >
                                  <button
                                    type="button"
                                    onClick={() => onOpenSession(session.id)}
                                    className="flex-1 flex items-start gap-3 min-w-0 pl-4 pr-2 py-3.5 text-left"
                                  >
                                    <span className="mt-0.5 shrink-0">
                                      <RuntimeBadgeIcon runtime={session.runtime} size={15} />
                                    </span>
                                    <div className="flex-1 min-w-0 space-y-1">
                                      <p className="text-[14px] font-medium leading-[1.35] text-[var(--aa-ink)] line-clamp-2">
                                        {session.title}
                                      </p>
                                      {preview && (
                                        <p className="text-[12px] text-[var(--aa-muted)] truncate">
                                          {preview}
                                        </p>
                                      )}
                                      <div className="flex items-center justify-between gap-2 pt-0.5">
                                        <span className="text-[11.5px] text-[var(--aa-faint)] truncate">
                                          {runtimeDisplayName(session.runtime)} ·{' '}
                                          {session.updatedAtLabel}
                                          {session.pinned ? ' · 置顶' : ''}
                                          {!sessOnline ? ' · 设备离线' : ''}
                                        </span>
                                        <SessionStatusLabel status={session.status} />
                                      </div>
                                    </div>
                                  </button>
                                  <button
                                    type="button"
                                    onClick={() => setSessionActionTarget(session)}
                                    aria-label={`会话 ${session.title} 更多操作`}
                                    className="flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-faint)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors shrink-0"
                                  >
                                    <Ellipsis className="w-4 h-4" />
                                  </button>
                                </div>
                              );
                            })
                          )}
                        </div>
                      </motion.div>
                    )}
                  </AnimatePresence>
                </section>
              );
            })
          )}
        </div>
      </main>

      {/* Quiet Monochrome Primary Action Button */}
      <motion.button
        type="button"
        whileHover={{ y: -1 }}
        whileTap={{ scale: 0.96 }}
        transition={SPRING_SNAPPY}
        onClick={() => onNewSession(null)}
        aria-label="新建会话"
        className="absolute right-4 bottom-4 aa-pb-safe z-10 inline-flex items-center gap-1.5 h-12 px-4 rounded-full aa-accent-button text-[13px] font-semibold shadow-[0_10px_28px_-8px_rgba(0,0,0,0.42)] whitespace-nowrap"
      >
        <Plus className="w-4 h-4" strokeWidth={2.2} />
        <span>新会话</span>
      </motion.button>

      {/* Agent Filter Bottom Sheet */}
      <ModalBottomSheet
        open={filterDrawerOpen}
        title="按 Agent 筛选"
        onClose={() => setFilterDrawerOpen(false)}
      >
        <div className="space-y-1">
          {(
            [
              { id: null, label: '全部 Agent' },
              { id: 'antigravity-desktop', label: 'Antigravity' },
              { id: 'codex', label: 'Codex' },
              { id: 'claude', label: 'Claude Code' },
              { id: 'dsh', label: 'DSH' },
            ] as Array<{ id: RuntimeType | null; label: string }>
          ).map((opt) => {
            const active = selectedRuntimeFilter === opt.id;
            return (
              <button
                key={opt.label}
                type="button"
                onClick={() => {
                  onRuntimeFilterChange(opt.id);
                  setFilterDrawerOpen(false);
                }}
                className={`w-full flex items-center justify-between px-3.5 min-h-[44px] rounded-xl text-[13.5px] font-medium transition-colors ${
                  active
                    ? 'bg-[var(--aa-accent-soft)] text-[var(--aa-ink)] font-semibold'
                    : 'text-[var(--aa-muted)] hover:bg-[var(--aa-subtle)] hover:text-[var(--aa-ink)]'
                }`}
              >
                <span>{opt.label}</span>
                {active && <span className="w-1.5 h-1.5 rounded-full bg-[var(--aa-ink)]" />}
              </button>
            );
          })}
        </div>
      </ModalBottomSheet>

      {/* Session Action Sheet */}
      <ModalBottomSheet
        open={Boolean(sessionActionTarget)}
        title={sessionActionTarget?.title ?? ''}
        onClose={() => setSessionActionTarget(null)}
      >
        {sessionActionTarget && (
          <div className="space-y-1">
            <SheetActionRow
              icon={<Pencil className="w-4 h-4" />}
              label="重命名会话"
              onClick={() => {
                setRenamingSession(sessionActionTarget);
                setRenameDraft(sessionActionTarget.title);
                setSessionActionTarget(null);
              }}
            />
            <SheetActionRow
              icon={<Pin className="w-4 h-4" />}
              label={sessionActionTarget.pinned ? '取消置顶' : '置顶会话'}
              onClick={() => {
                onToggleSessionPin(sessionActionTarget.id);
                setSessionActionTarget(null);
              }}
            />
            <SheetActionRow
              icon={
                sessionActionTarget.archived ? (
                  <RotateCcw className="w-4 h-4" />
                ) : (
                  <Archive className="w-4 h-4" />
                )
              }
              label={sessionActionTarget.archived ? '恢复到活跃列表' : '归档会话'}
              onClick={() => {
                onToggleSessionArchive(sessionActionTarget.id);
                setSessionActionTarget(null);
              }}
            />
            <SheetActionRow
              icon={<Trash2 className="w-4 h-4" />}
              label="删除会话"
              danger
              onClick={() => {
                setConfirmDeleteSession(sessionActionTarget);
                setSessionActionTarget(null);
              }}
            />
          </div>
        )}
      </ModalBottomSheet>

      {/* Project Action Sheet */}
      <ModalBottomSheet
        open={Boolean(projectActionTarget)}
        title={projectActionTarget?.name ?? ''}
        onClose={() => setProjectActionTarget(null)}
      >
        {projectActionTarget && (
          <div className="space-y-1">
            <SheetActionRow
              icon={<Plus className="w-4 h-4" />}
              label="在此项目中新建会话"
              onClick={() => {
                const pid = projectActionTarget.id;
                setProjectActionTarget(null);
                onNewSession(pid);
              }}
            />
            <SheetActionRow
              icon={<Pencil className="w-4 h-4" />}
              label="重命名项目"
              onClick={() => {
                setEditingProject(projectActionTarget);
                setProjectNameDraft(projectActionTarget.name);
                setProjectActionTarget(null);
              }}
            />
            <SheetActionRow
              icon={<Pin className="w-4 h-4" />}
              label={projectActionTarget.pinned ? '取消置顶项目' : '置顶项目'}
              onClick={() => {
                onToggleProjectPin(projectActionTarget.id);
                setProjectActionTarget(null);
              }}
            />
            <SheetActionRow
              icon={<Archive className="w-4 h-4" />}
              label="归档项目下全部会话"
              onClick={() => {
                setConfirmArchiveProject(projectActionTarget);
                setProjectActionTarget(null);
              }}
            />
            <SheetActionRow
              icon={<Trash2 className="w-4 h-4" />}
              label="删除项目"
              danger
              onClick={() => {
                setConfirmDeleteProject(projectActionTarget);
                setProjectActionTarget(null);
              }}
            />
          </div>
        )}
      </ModalBottomSheet>

      {/* Rename Session Modal */}
      <AnimatePresence>
        {renamingSession && (
          <InlineDialog
            title="重命名会话"
            value={renameDraft}
            onChange={setRenameDraft}
            onCancel={() => setRenamingSession(null)}
            onSave={() => {
              if (renameDraft.trim()) {
                onRenameSession(renamingSession.id, renameDraft.trim());
                setRenamingSession(null);
              }
            }}
          />
        )}
      </AnimatePresence>

      {/* Rename Project Modal */}
      <AnimatePresence>
        {editingProject && (
          <InlineDialog
            title="重命名项目"
            value={projectNameDraft}
            onChange={setProjectNameDraft}
            onCancel={() => setEditingProject(null)}
            onSave={() => {
              if (projectNameDraft.trim()) {
                onRenameProject(editingProject.id, projectNameDraft.trim());
                setEditingProject(null);
              }
            }}
          />
        )}
      </AnimatePresence>

      {/* Destructive Action Confirmation Dialogs */}
      <ConfirmDialog
        open={Boolean(confirmArchiveProject)}
        title="归档项目下全部会话？"
        description={`将把「${confirmArchiveProject?.name ?? ''}」中的所有活跃会话移至已归档列表，归档后仍可随时撤销或恢复。`}
        confirmLabel="全部归档"
        onCancel={() => setConfirmArchiveProject(null)}
        onConfirm={() => {
          if (confirmArchiveProject) {
            onArchiveProjectSessions(confirmArchiveProject.id);
          }
          setConfirmArchiveProject(null);
        }}
      />

      <ConfirmDialog
        open={Boolean(confirmDeleteSession)}
        title="删除此会话？"
        description={`确定删除「${confirmDeleteSession?.title ?? ''}」吗？此操作无法恢复，聊天记录与工具日志将被移除。`}
        confirmLabel="删除会话"
        danger
        onCancel={() => setConfirmDeleteSession(null)}
        onConfirm={() => {
          if (confirmDeleteSession) {
            onDeleteSession(confirmDeleteSession.id);
          }
          setConfirmDeleteSession(null);
        }}
      />

      <ConfirmDialog
        open={Boolean(confirmDeleteProject)}
        title="删除此项目？"
        description={`确定移除项目「${confirmDeleteProject?.name ?? ''}」及其关联会话吗？工作机本地代码目录不会被删除。`}
        confirmLabel="删除项目"
        danger
        onCancel={() => setConfirmDeleteProject(null)}
        onConfirm={() => {
          if (confirmDeleteProject) {
            onDeleteProject(confirmDeleteProject.id);
          }
          setConfirmDeleteProject(null);
        }}
      />
    </div>
  );
}

function SheetActionRow({
  icon,
  label,
  danger = false,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  danger?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={`w-full flex items-center gap-3 px-3.5 min-h-[44px] rounded-xl text-[13.5px] font-medium transition-colors ${
        danger
          ? 'text-[var(--aa-signal-danger)] hover:bg-[var(--aa-signal-danger-soft)]'
          : 'text-[var(--aa-ink)] hover:bg-[var(--aa-subtle)]'
      }`}
    >
      <span className={danger ? 'text-[var(--aa-signal-danger)]' : 'text-[var(--aa-muted)]'}>
        {icon}
      </span>
      <span>{label}</span>
    </button>
  );
}

function InlineDialog({
  title,
  value,
  onChange,
  onCancel,
  onSave,
}: {
  title: string;
  value: string;
  onChange: (next: string) => void;
  onCancel: () => void;
  onSave: () => void;
}) {
  useEscapeKey(true, onCancel);

  return (
    <motion.div
      role="dialog"
      aria-modal="true"
      aria-label={title}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.16 }}
      onClick={onCancel}
      className="absolute inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-[2px] p-5"
    >
      <motion.div
        initial={{ opacity: 0, scale: 0.96, y: 8 }}
        animate={{ opacity: 1, scale: 1, y: 0 }}
        exit={{ opacity: 0, scale: 0.96, y: 6 }}
        transition={SPRING_SNAPPY}
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-[330px] rounded-2xl bg-[var(--aa-surface-elevated)] border border-[var(--aa-border-strong)] p-5 space-y-4 shadow-2xl"
      >
        <h3 className="text-[15px] font-semibold text-[var(--aa-ink)]">{title}</h3>
        <input
          type="text"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && value.trim()) onSave();
          }}
          aria-label={title}
          autoFocus
          className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-subtle)] border border-[var(--aa-border)] text-[14px] text-[var(--aa-ink)] focus:outline-none focus:border-[var(--aa-ink)]"
        />
        <div className="flex items-center justify-end gap-2">
          <button
            type="button"
            onClick={onCancel}
            className="px-4 min-h-[44px] rounded-xl text-[13px] font-medium text-[var(--aa-muted)] hover:bg-[var(--aa-subtle)]"
          >
            取消
          </button>
          <button
            type="button"
            onClick={onSave}
            disabled={!value.trim()}
            className="px-5 min-h-[44px] rounded-xl aa-accent-button text-[13px] font-semibold disabled:opacity-40"
          >
            保存
          </button>
        </div>
      </motion.div>
    </motion.div>
  );
}
