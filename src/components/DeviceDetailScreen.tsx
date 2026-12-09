import React, { useMemo, useState } from 'react';
import {
  Check,
  ChevronLeft,
  Ellipsis,
  Flame,
  Gauge,
  Leaf,
  MonitorOff,
  Pencil,
  Trash2,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import {
  computeBulkArchivePlan,
  formatAgeSeconds,
  formatCelsius,
  formatMemoryUsage,
  formatPercent,
  getMetricSeverity,
  type MetricSeverity,
} from '../model/appLogic';
import type {
  AgentDevice,
  AgentSession,
  MetricSamplePoint,
  PowerProfile,
  VisualStyleMode,
} from '../model/types';
import { RuntimeBadgeIcon } from './AgentGlyph';
import { ConfirmDialog, ModalBottomSheet, useEscapeKey } from './ConfirmDialog';
import { SPRING_SNAPPY } from './MotionPrimitives';

interface DeviceDetailScreenProps {
  device: AgentDevice;
  sessions: AgentSession[];
  visualStyle: VisualStyleMode;
  nowMillis: number;
  onBack: () => void;
  onOpenSession: (sessionId: string) => void;
  onToggleInhibit: (deviceId: string, inhibited: boolean) => void;
  onDisplayOff: (deviceId: string) => void;
  onSelectPowerProfile: (deviceId: string, profile: PowerProfile) => void;
  onToggleRuntime: (deviceId: string, runtimeId: string) => void;
  onToggleConfirmQuit: (deviceId: string, enabled: boolean) => void;
  onBulkArchiveSessions: (sessionIds: string[], archived: boolean) => void;
  onRenameDevice: (deviceId: string, name: string) => void;
  onRemoveDevice: (deviceId: string) => void;
}

export function DeviceDetailScreen({
  device,
  sessions,
  nowMillis,
  onBack,
  onOpenSession,
  onToggleInhibit,
  onDisplayOff,
  onSelectPowerProfile,
  onToggleRuntime,
  onToggleConfirmQuit,
  onBulkArchiveSessions,
  onRenameDevice,
  onRemoveDevice,
}: DeviceDetailScreenProps) {
  const [sessionFilter, setSessionFilter] = useState<'active' | 'archived' | 'all'>('active');
  const [selectMode, setSelectMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [menuOpen, setMenuOpen] = useState(false);
  const [renameOpen, setRenameOpen] = useState(false);
  const [nameDraft, setNameDraft] = useState(device.name);
  const [confirmDisplayOff, setConfirmDisplayOff] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);

  const metrics = device.metrics;
  const ageLabel = metrics ? formatAgeSeconds(metrics.capturedAt, nowMillis) : null;
  const displayOffAge = device.power.displayOffLastAt
    ? formatAgeSeconds(device.power.displayOffLastAt, nowMillis)
    : null;
  const displayOffCooldown =
    device.power.displayOffLastAt != null && nowMillis - device.power.displayOffLastAt < 5000;

  const deviceSessions = useMemo(() => {
    const owned = sessions.filter((s) => s.connectorId === device.id);
    if (sessionFilter === 'active') return owned.filter((s) => !s.archived);
    if (sessionFilter === 'archived') return owned.filter((s) => s.archived);
    return owned;
  }, [sessions, device.id, sessionFilter]);

  const archivePlan = useMemo(
    () => computeBulkArchivePlan(deviceSessions, selectedIds, true),
    [deviceSessions, selectedIds],
  );
  const restorePlan = useMemo(
    () => computeBulkArchivePlan(deviceSessions, selectedIds, false),
    [deviceSessions, selectedIds],
  );

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  useEscapeKey(renameOpen, () => setRenameOpen(false));

  const cpuSev = getMetricSeverity('cpu', metrics?.cpu?.percent);
  const memSev = getMetricSeverity('memory', metrics?.memory?.percent);
  const tempSev = getMetricSeverity('temp', metrics?.temperature?.cpuCelsius);
  const batSev = getMetricSeverity(
    'battery',
    metrics?.battery?.percent,
    metrics?.battery?.plugged,
  );

  return (
    <div className="relative flex flex-col h-full bg-transparent text-[var(--aa-ink)]">
      {/* Frosted Header */}
      <header className="shrink-0 aa-pt-safe flex items-center justify-between gap-2 min-h-[54px] px-3 border-b border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
        <div className="flex items-center gap-1 min-w-0">
          <motion.button
            type="button"
            whileTap={{ scale: 0.92 }}
            onClick={onBack}
            aria-label="返回"
            className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-accent-soft)] shrink-0 transition-colors"
          >
            <ChevronLeft className="w-5 h-5" />
          </motion.button>
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h1 className="text-[15px] font-semibold tracking-[-0.02em] text-[var(--aa-ink)] truncate">
                {device.name}
              </h1>
              <span
                className={`text-[11px] font-semibold whitespace-nowrap ${
                  device.online ? 'text-[var(--aa-signal-live)]' : 'text-[var(--aa-faint)]'
                }`}
              >
                {device.online ? '在线' : '离线'}
              </span>
            </div>
            <p className="text-[11.5px] text-[var(--aa-muted)] truncate">
              {device.osLabel} · {device.ipLabel}
            </p>
          </div>
        </div>

        <motion.button
          type="button"
          whileTap={{ scale: 0.92 }}
          onClick={() => setMenuOpen(true)}
          aria-label="设备更多操作"
          className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-accent-soft)] shrink-0 transition-colors"
        >
          <Ellipsis className="w-5 h-5" />
        </motion.button>
      </header>

      <main className="flex-1 overflow-y-auto aa-scroll px-4 py-4 space-y-5 aa-pb-safe">
        {/* Compact Hardware Telemetry Cockpit with Live Sparklines & Semantic Health Color */}
        <section aria-label="系统指标" className="space-y-2.5">
          <div className="flex items-center justify-between px-1">
            <h2 className="text-[11.5px] font-semibold text-[var(--aa-muted)]">硬件遥测</h2>
            {ageLabel && (
              <span className="text-[11px] font-mono tabular-nums text-[var(--aa-faint)]">
                更新于 {ageLabel}
              </span>
            )}
          </div>

          {!device.online || !metrics ? (
            <div className="rounded-2xl aa-surface-card p-5">
              <p className="text-[13px] text-[var(--aa-muted)]">设备离线，暂时没有实时指标。</p>
            </div>
          ) : (
            <div className="rounded-2xl aa-surface-card overflow-hidden">
              {/* Compact 2-Column Sparkline Telemetry Row */}
              <div className="grid grid-cols-2 divide-x divide-[var(--aa-border)]">
                <CompactMetricCard
                  label="CPU 负载"
                  value={formatPercent(metrics.cpu?.percent)}
                  detail={metrics.cpu?.cores ? `${metrics.cpu.cores} 核心` : '—'}
                  percent={metrics.cpu?.percent ?? 0}
                  severity={cpuSev}
                  series={(device.metricsHistory ?? []).map((p: MetricSamplePoint) => p.cpu)}
                />
                <CompactMetricCard
                  label="内存占用"
                  value={formatPercent(metrics.memory?.percent)}
                  detail={
                    formatMemoryUsage(metrics.memory?.usedBytes, metrics.memory?.totalBytes) ?? '—'
                  }
                  percent={metrics.memory?.percent ?? 0}
                  severity={memSev}
                  series={(device.metricsHistory ?? []).map((p: MetricSamplePoint) => p.mem)}
                />
              </div>

              {/* 3-Column Sensor Strip */}
              <div className="grid grid-cols-3 divide-x divide-[var(--aa-border)] border-t border-[var(--aa-border)]">
                <SensorReadoutCell
                  label="温度"
                  value={formatCelsius(metrics.temperature?.cpuCelsius)}
                  sub={
                    metrics.temperature?.gpuCelsius != null
                      ? `GPU ${formatCelsius(metrics.temperature.gpuCelsius)}`
                      : '传感器'
                  }
                  severity={tempSev}
                />
                <SensorReadoutCell
                  label="电源"
                  value={formatPercent(metrics.battery?.percent)}
                  sub={
                    metrics.battery?.plugged === true
                      ? '交流供电'
                      : metrics.battery?.plugged === false
                        ? '电池供电'
                        : '桌面主机'
                  }
                  severity={batSev}
                />
                <SensorReadoutCell
                  label="风扇"
                  value={
                    metrics.fans?.rpm != null
                      ? `${Math.round(metrics.fans.rpm).toLocaleString('en-US')}`
                      : '—'
                  }
                  sub={
                    metrics.fans && metrics.fans.perFanRpm.length > 1
                      ? '双风扇 rpm'
                      : 'rpm'
                  }
                />
              </div>
            </div>
          )}
        </section>

        {/* Power Control Module */}
        <section aria-label="电源控制" className="space-y-2.5">
          <div className="flex items-center justify-between px-1">
            <h2 className="text-[11.5px] font-semibold text-[var(--aa-muted)]">电源控制</h2>
            <span className="text-[11px] text-[var(--aa-faint)]">三项独立生效</span>
          </div>

          <div className="rounded-2xl aa-surface-card divide-y divide-[var(--aa-border)]">
            {/* Keep Awake */}
            <div className="flex items-center justify-between gap-3 p-4">
              <div className="min-w-0">
                <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">保持唤醒</p>
                <p className="text-[12px] text-[var(--aa-muted)] mt-0.5 leading-snug">
                  阻止工作机自动休眠以保障长任务运行
                </p>
              </div>
              <ToggleSwitch
                checked={device.power.inhibited}
                disabled={!device.online || !device.power.supportsInhibit}
                label="切换保持唤醒"
                liveTone
                onChange={(next) => onToggleInhibit(device.id, next)}
              />
            </div>

            {/* Display Off — Guarded by ConfirmDialog + Timestamp Feedback */}
            <div className="flex items-center justify-between gap-3 p-4">
              <div className="min-w-0">
                <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">关闭显示器</p>
                <p className="text-[12px] text-[var(--aa-muted)] mt-0.5 leading-snug">
                  {displayOffAge
                    ? `已于 ${displayOffAge} 发送熄屏指令`
                    : '仅熄灭屏幕节能，主机与 Agent 照常运行'}
                </p>
              </div>
              <motion.button
                type="button"
                whileTap={{ scale: 0.94 }}
                disabled={!device.online || !device.power.supportsDisplayOff || displayOffCooldown}
                onClick={() => setConfirmDisplayOff(true)}
                className="inline-flex items-center gap-1.5 min-h-[40px] px-3.5 rounded-xl bg-[var(--aa-well)] border border-[var(--aa-border-strong)] hover:bg-[var(--aa-subtle)] text-[12.5px] font-semibold text-[var(--aa-ink)] disabled:opacity-40 whitespace-nowrap shrink-0 transition-colors"
              >
                <MonitorOff className="w-3.5 h-3.5" />
                <span>{displayOffCooldown ? '已发送' : '立即关屏'}</span>
              </motion.button>
            </div>

            {/* Power Profile — Distinct Semantic Icons (Flame / Gauge / Leaf) */}
            {device.power.supportsProfile && (
              <div className="p-4 space-y-2.5">
                <div className="flex items-center justify-between">
                  <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">电源方案</p>
                  <span className="text-[12px] font-medium text-[var(--aa-muted)]">
                    当前：
                    {device.power.profile === 'performance'
                      ? '性能'
                      : device.power.profile === 'balanced'
                        ? '平衡'
                        : '省电'}
                  </span>
                </div>
                <div className="grid grid-cols-3 gap-1 p-1 rounded-xl aa-recess">
                  {(
                    [
                      { id: 'performance', label: '性能', Icon: Flame },
                      { id: 'balanced', label: '平衡', Icon: Gauge },
                      { id: 'power-saver', label: '省电', Icon: Leaf },
                    ] as const
                  ).map(({ id, label, Icon }) => {
                    const selected = device.power.profile === id;
                    return (
                      <button
                        key={id}
                        type="button"
                        disabled={!device.online}
                        onClick={() => onSelectPowerProfile(device.id, id)}
                        className={`relative inline-flex items-center justify-center gap-1.5 min-h-[40px] rounded-[9px] text-[12.5px] font-semibold transition-colors disabled:opacity-40 whitespace-nowrap ${
                          selected
                            ? 'text-[var(--aa-accent-ink)]'
                            : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)]'
                        }`}
                      >
                        {selected && (
                          <motion.span
                            layoutId="power-profile-pill"
                            transition={SPRING_SNAPPY}
                            className="absolute inset-0 rounded-[9px] aa-accent-button"
                          />
                        )}
                        <span className="relative z-10 inline-flex items-center gap-1.5">
                          <Icon className="w-3.5 h-3.5" strokeWidth={1.9} />
                          <span>{label}</span>
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </div>
        </section>

        {/* Configured Agents */}
        <section aria-label="已配置的 Agent" className="space-y-2.5">
          <h2 className="text-[11.5px] font-semibold text-[var(--aa-muted)] px-1">
            Agent 运行时
          </h2>
          <div className="rounded-2xl aa-surface-card divide-y divide-[var(--aa-border)]">
            {device.runtimes.map((rt) => {
              const isOn = rt.status === 'running' || rt.status === 'available';
              return (
                <div key={rt.id} className="flex items-center justify-between gap-3 p-3.5">
                  <div className="flex items-center gap-3 min-w-0">
                    <RuntimeBadgeIcon runtime={rt.type} size={17} />
                    <div className="min-w-0">
                      <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                        {rt.name}
                      </p>
                      <p className="text-[11.5px] text-[var(--aa-muted)] truncate mt-0.5">
                        {rt.status === 'running'
                          ? `运行中 · ${rt.activeSessions} 个会话`
                          : rt.status === 'available'
                            ? '可用 · 按需启动'
                            : '已停止'}
                        {rt.maturity ? ` · ${rt.maturity}` : ''}
                      </p>
                    </div>
                  </div>
                  <ToggleSwitch
                    checked={isOn}
                    disabled={!device.online}
                    label={`切换 ${rt.name} 运行状态`}
                    liveTone
                    onChange={() => onToggleRuntime(device.id, rt.id)}
                  />
                </div>
              );
            })}
          </div>
        </section>

        {/* Device Settings */}
        <section aria-label="设备设置" className="space-y-2.5">
          <h2 className="text-[11.5px] font-semibold text-[var(--aa-muted)] px-1">设备设置</h2>
          <div className="rounded-2xl aa-surface-card p-4 flex items-center justify-between gap-3">
            <div className="min-w-0">
              <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">关机时询问是否退出</p>
              <p className="text-[12px] text-[var(--aa-muted)] mt-0.5 leading-snug">
                关机或重启前先弹窗确认，避免中断正在运行的会话
              </p>
            </div>
            <ToggleSwitch
              checked={device.confirmQuitOnShutdown}
              label="关机时询问是否退出"
              onChange={(next) => onToggleConfirmQuit(device.id, next)}
            />
          </div>
        </section>

        {/* Device Sessions Section — Unified Underline Tabs Matching HomeScreen */}
        <section aria-label="设备会话" className="space-y-2.5 pb-4">
          <div className="flex items-center justify-between px-1">
            <h2 className="text-[11.5px] font-semibold text-[var(--aa-muted)]">
              会话 · {deviceSessions.length}
            </h2>
            {deviceSessions.length > 0 && (
              <button
                type="button"
                onClick={() => {
                  setSelectMode((v) => !v);
                  setSelectedIds([]);
                }}
                className="min-h-[36px] px-2 text-[12.5px] font-semibold text-[var(--aa-ink)] hover:underline underline-offset-4"
              >
                {selectMode ? '取消选择' : '批量管理'}
              </button>
            )}
          </div>

          <div
            role="tablist"
            aria-label="设备会话筛选"
            className="flex items-center gap-5 px-1 border-b border-[var(--aa-border)]"
          >
            {(
              [
                { id: 'active', label: '活跃' },
                { id: 'archived', label: '已归档' },
                { id: 'all', label: '全部' },
              ] as const
            ).map((tab) => {
              const active = sessionFilter === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => {
                    setSessionFilter(tab.id);
                    setSelectedIds([]);
                  }}
                  className={`relative min-h-[40px] flex items-center text-[13px] font-medium transition-colors whitespace-nowrap ${
                    active
                      ? 'text-[var(--aa-ink)] font-semibold'
                      : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink-soft)]'
                  }`}
                >
                  <span>{tab.label}</span>
                  {active && (
                    <motion.span
                      layoutId="device-sessions-underline"
                      transition={SPRING_SNAPPY}
                      className="absolute left-0 right-0 bottom-0 h-[1.5px] rounded-full bg-[var(--aa-ink)]"
                    />
                  )}
                </button>
              );
            })}
          </div>

          {selectMode && (
            <div className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5 rounded-xl aa-surface-card">
              <span className="text-[12px] font-mono tabular-nums text-[var(--aa-muted)]">
                已选择 {selectedIds.length} 个
              </span>
              <div className="flex items-center gap-2">
                {sessionFilter !== 'archived' && (
                  <button
                    type="button"
                    disabled={archivePlan.affectedIds.length === 0}
                    onClick={() => {
                      onBulkArchiveSessions(archivePlan.affectedIds, true);
                      setSelectMode(false);
                      setSelectedIds([]);
                    }}
                    className="px-3 min-h-[36px] rounded-lg aa-accent-button text-[12px] font-semibold disabled:opacity-40 whitespace-nowrap"
                  >
                    归档所选 ({archivePlan.affectedIds.length})
                  </button>
                )}
                {sessionFilter !== 'active' && (
                  <button
                    type="button"
                    disabled={restorePlan.affectedIds.length === 0}
                    onClick={() => {
                      onBulkArchiveSessions(restorePlan.affectedIds, false);
                      setSelectMode(false);
                      setSelectedIds([]);
                    }}
                    className="px-3 min-h-[36px] rounded-lg bg-[var(--aa-subtle)] border border-[var(--aa-border-strong)] text-[12px] font-semibold text-[var(--aa-ink)] disabled:opacity-40 whitespace-nowrap"
                  >
                    恢复所选 ({restorePlan.affectedIds.length})
                  </button>
                )}
              </div>
            </div>
          )}

          <div className="rounded-2xl aa-surface-card divide-y divide-[var(--aa-border)] overflow-hidden">
            {deviceSessions.length === 0 ? (
              <p className="p-4 text-[12.5px] text-[var(--aa-muted)]">这台设备暂无对应会话。</p>
            ) : (
              deviceSessions.map((s) => {
                const checked = selectedIds.includes(s.id);
                return (
                  <button
                    key={s.id}
                    type="button"
                    onClick={() => (selectMode ? toggleSelect(s.id) : onOpenSession(s.id))}
                    className="w-full flex items-center gap-3 px-4 py-3.5 text-left hover:bg-[var(--aa-accent-soft)]/40 transition-colors"
                  >
                    {selectMode && (
                      <span
                        className={`flex items-center justify-center w-5 h-5 rounded-full border shrink-0 ${
                          checked
                            ? 'bg-[var(--aa-accent)] border-[var(--aa-accent)] text-[var(--aa-accent-ink)]'
                            : 'border-[var(--aa-border-strong)]'
                        }`}
                      >
                        {checked && <Check className="w-3 h-3" />}
                      </span>
                    )}
                    <div className="flex-1 min-w-0">
                      <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                        {s.title}
                      </p>
                      <p className="text-[11.5px] font-mono tabular-nums text-[var(--aa-faint)] mt-0.5">
                        {s.runtimeLabel} · {s.updatedAtLabel}
                        {s.archived ? ' · 已归档' : ''}
                      </p>
                    </div>
                  </button>
                );
              })
            )}
          </div>
        </section>
      </main>

      {/* Device Actions Bottom Sheet */}
      <ModalBottomSheet open={menuOpen} title={device.name} onClose={() => setMenuOpen(false)}>
        <div className="space-y-1">
          <button
            type="button"
            onClick={() => {
              setMenuOpen(false);
              setNameDraft(device.name);
              setRenameOpen(true);
            }}
            className="w-full flex items-center gap-3 px-3.5 min-h-[44px] rounded-xl text-[13.5px] font-medium text-[var(--aa-ink)] hover:bg-[var(--aa-subtle)] transition-colors"
          >
            <Pencil className="w-4 h-4 text-[var(--aa-muted)]" />
            <span>重命名设备</span>
          </button>
          <button
            type="button"
            onClick={() => {
              setMenuOpen(false);
              setConfirmRemove(true);
            }}
            className="w-full flex items-center gap-3 px-3.5 min-h-[44px] rounded-xl text-[13.5px] font-medium text-[var(--aa-signal-danger)] hover:bg-[var(--aa-signal-danger-soft)] transition-colors"
          >
            <Trash2 className="w-4 h-4" />
            <span>解绑并移除设备</span>
          </button>
        </div>
      </ModalBottomSheet>

      {/* Rename Device Dialog (Backdrop + Escape Close) */}
      <AnimatePresence>
        {renameOpen && (
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label="重命名设备"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            onClick={() => setRenameOpen(false)}
            className="absolute inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-[2px] p-5"
          >
            <motion.div
              initial={{ opacity: 0, scale: 0.96, y: 10 }}
              animate={{ opacity: 1, scale: 1, y: 0 }}
              exit={{ opacity: 0, scale: 0.96, y: 10 }}
              transition={SPRING_SNAPPY}
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-[330px] rounded-2xl bg-[var(--aa-surface-elevated)] border border-[var(--aa-border-strong)] p-5 space-y-4 shadow-2xl"
            >
              <h3 className="text-[15px] font-semibold text-[var(--aa-ink)]">重命名设备</h3>
              <input
                type="text"
                value={nameDraft}
                onChange={(e) => setNameDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && nameDraft.trim()) {
                    onRenameDevice(device.id, nameDraft.trim());
                    setRenameOpen(false);
                  }
                }}
                aria-label="设备新名称"
                autoFocus
                className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-subtle)] border border-[var(--aa-border)] text-[14px] font-medium text-[var(--aa-ink)] focus:outline-none focus:border-[var(--aa-ink)]"
              />
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setRenameOpen(false)}
                  className="px-4 min-h-[44px] rounded-xl text-[13px] font-medium text-[var(--aa-muted)] hover:bg-[var(--aa-subtle)]"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={!nameDraft.trim()}
                  onClick={() => {
                    onRenameDevice(device.id, nameDraft.trim());
                    setRenameOpen(false);
                  }}
                  className="px-5 min-h-[44px] rounded-xl aa-accent-button text-[13px] font-semibold disabled:opacity-40"
                >
                  保存
                </button>
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Confirm Display Off */}
      <ConfirmDialog
        open={confirmDisplayOff}
        title={`关闭 ${device.name} 显示器？`}
        description="将立即向工作机发送熄屏指令，不影响后台 Agent 运行。移动鼠标或按键可随时亮屏。"
        confirmLabel="立即关屏"
        onCancel={() => setConfirmDisplayOff(false)}
        onConfirm={() => {
          onDisplayOff(device.id);
          setConfirmDisplayOff(false);
        }}
      />

      {/* Confirm Unbind Device */}
      <ConfirmDialog
        open={confirmRemove}
        title={`解绑设备 ${device.name}？`}
        description="解绑后该设备将从列表移除，需在工作机重新运行配对命令才可恢复连接。"
        confirmLabel="确认解绑"
        danger
        onCancel={() => setConfirmRemove(false)}
        onConfirm={() => {
          setConfirmRemove(false);
          onRemoveDevice(device.id);
        }}
      />
    </div>
  );
}

function severityColor(severity: MetricSeverity): string {
  if (severity === 'danger') return 'var(--aa-signal-danger)';
  if (severity === 'warm') return 'var(--aa-signal-warm)';
  return 'var(--aa-ink)';
}

function CompactMetricCard({
  label,
  value,
  detail,
  percent,
  severity,
  series,
}: {
  label: string;
  value: string;
  detail: string;
  percent: number;
  severity: MetricSeverity;
  series: number[];
}) {
  const clamped = Math.max(2, Math.min(100, Number.isFinite(percent) ? percent : 0));
  const tone = severityColor(severity);

  // Build compact sparkline path normalized to local data domain for clear visual trend
  const sparkPoints = series.length >= 2 ? series : [percent, percent];
  const dataMin = Math.min(...sparkPoints);
  const dataMax = Math.max(...sparkPoints);
  const pad = Math.max(2, (dataMax - dataMin) * 0.25);
  const minVal = Math.max(0, dataMin - pad);
  const maxVal = Math.min(100, dataMax + pad);
  const range = Math.max(4, maxVal - minVal);
  const w = 74;
  const h = 24;
  const coords = sparkPoints.map((val, idx) => {
    const x = (idx / Math.max(1, sparkPoints.length - 1)) * w;
    const y = h - ((val - minVal) / range) * (h - 4) - 2;
    return { x, y };
  });
  const pathD = coords
    .map((pt, idx) => `${idx === 0 ? 'M' : 'L'}${pt.x.toFixed(1)},${pt.y.toFixed(1)}`)
    .join(' ');
  const areaD = `${pathD} L${w},${h} L0,${h} Z`;
  const lastPt = coords[coords.length - 1];

  return (
    <div className="p-3.5 space-y-2.5">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="text-[11px] font-medium text-[var(--aa-muted)]">{label}</p>
          <p
            className="mt-0.5 text-[20px] font-bold font-mono tabular-nums tracking-tight leading-none"
            style={{ color: tone }}
          >
            {value}
          </p>
        </div>
        <svg
          width={w}
          height={h}
          viewBox={`0 0 ${w} ${h}`}
          className="shrink-0 mt-1 overflow-visible"
          aria-hidden="true"
        >
          <path d={areaD} fill={tone} opacity="0.1" />
          <path
            d={pathD}
            fill="none"
            stroke={tone}
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          {lastPt && <circle cx={lastPt.x} cy={lastPt.y} r="2.2" fill={tone} />}
        </svg>
      </div>

      {/* Crisp Proportional Bar */}
      <div className="h-1.5 w-full rounded-full bg-[var(--aa-subtle)] overflow-hidden">
        <div
          className="h-full rounded-full transition-all duration-300"
          style={{ width: `${clamped}%`, backgroundColor: tone }}
        />
      </div>

      <p className="text-[11px] font-mono tabular-nums text-[var(--aa-faint)] truncate">{detail}</p>
    </div>
  );
}

function SensorReadoutCell({
  label,
  value,
  sub,
  severity = 'normal',
}: {
  label: string;
  value: string;
  sub: string;
  severity?: MetricSeverity;
}) {
  return (
    <div className="flex flex-col items-center justify-center py-3 px-2 text-center min-w-0">
      <span className="text-[10.5px] font-medium text-[var(--aa-muted)]">{label}</span>
      <span
        className="mt-1 text-[14px] font-bold font-mono tabular-nums tracking-tight"
        style={{ color: severityColor(severity) }}
      >
        {value}
      </span>
      <span className="mt-0.5 text-[10.5px] font-mono tabular-nums text-[var(--aa-faint)] truncate max-w-full">
        {sub}
      </span>
    </div>
  );
}

function ToggleSwitch({
  checked,
  disabled = false,
  label,
  liveTone = false,
  onChange,
}: {
  checked: boolean;
  disabled?: boolean;
  label: string;
  liveTone?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex items-center w-11 h-6 rounded-full transition-colors shrink-0 disabled:opacity-40 ${
        checked
          ? liveTone
            ? 'bg-[var(--aa-signal-live)]'
            : 'bg-[var(--aa-accent)]'
          : 'bg-[var(--aa-subtle)] border border-[var(--aa-border-strong)]'
      }`}
    >
      <motion.span
        layout
        transition={SPRING_SNAPPY}
        className={`inline-block w-[18px] h-[18px] rounded-full shadow-[0_1px_2px_rgba(0,0,0,0.28)] ${
          checked
            ? liveTone
              ? 'ml-[22px] bg-white'
              : 'ml-[22px] bg-[var(--aa-accent-ink)]'
            : 'ml-[3px] bg-[var(--aa-muted)]'
        }`}
      />
    </button>
  );
}
