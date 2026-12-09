import React, { useMemo, useState } from 'react';
import { motion } from 'motion/react';
import {
  AlertCircle,
  Check,
  ChevronLeft,
  ChevronRight,
  Cpu,
  Folder,
  Monitor,
  Play,
} from 'lucide-react';
import { getModelDisplay, getPermissionDisplay } from '../model/appLogic';
import { MODEL_CATALOG, PERMISSION_CATALOG } from '../model/seedData';
import type { AgentDevice, AgentProject, RuntimeType } from '../model/types';
import { RuntimeBadgeIcon } from './AgentGlyph';
import { ModalBottomSheet } from './ConfirmDialog';
import { SPRING_SNAPPY } from './MotionPrimitives';

interface NewSessionScreenProps {
  devices: AgentDevice[];
  projects: AgentProject[];
  initialProjectId?: string | null;
  projectOnly?: boolean;
  onBack: () => void;
  onOpenDeviceDetail: (deviceId: string) => void;
  onCreateSession: (payload: {
    title: string;
    connectorId: string;
    projectId: string;
    runtime: RuntimeType;
    runtimeLabel: string;
    modelId: string;
    effortId: string;
    permissionId: string;
    initialPrompt: string;
  }) => void;
  onCreateProject: (payload: {
    name: string;
    connectorId: string;
    workspacePath: string;
  }) => void;
}

const PRESET_DIRS = [
  '/home/chen/Agents-Anywhere',
  '/home/chen/antigravity-bridge',
  '/home/chen/dsh-plugin-next',
  '/home/chen/projects/mobile-ui-lab',
  '/home/chen/projects/caddy-edge-proxy',
];

export function NewSessionScreen({
  devices,
  projects,
  initialProjectId,
  projectOnly = false,
  onBack,
  onOpenDeviceDetail,
  onCreateSession,
  onCreateProject,
}: NewSessionScreenProps) {
  const onlineDevices = useMemo(() => devices.filter((d) => d.online), [devices]);
  const initialProject = projects.find((p) => p.id === initialProjectId) ?? projects[0] ?? null;

  const [selectedDeviceId, setSelectedDeviceId] = useState(
    projectOnly
      ? onlineDevices[0]?.id ?? devices[0]?.id ?? ''
      : initialProject?.connectorId ?? onlineDevices[0]?.id ?? devices[0]?.id ?? '',
  );
  const [selectedProjectId, setSelectedProjectId] = useState(initialProject?.id ?? '');
  const [title, setTitle] = useState('');
  const [initialPrompt, setInitialPrompt] = useState('');
  const [configSheetOpen, setConfigSheetOpen] = useState(false);

  // Project-only fields
  const [newProjectName, setNewProjectName] = useState('');
  const [newProjectPath, setNewProjectPath] = useState(PRESET_DIRS[3]);

  const selectedDevice =
    devices.find((d) => d.id === selectedDeviceId) ?? onlineDevices[0] ?? devices[0] ?? null;

  const availableRuntimes = useMemo(
    () =>
      selectedDevice?.online
        ? selectedDevice.runtimes.filter(
            (r) => r.status === 'running' || r.status === 'available',
          )
        : [],
    [selectedDevice],
  );

  const [selectedRuntimeId, setSelectedRuntimeId] = useState(availableRuntimes[0]?.id ?? '');
  const selectedRuntime =
    availableRuntimes.find((r) => r.id === selectedRuntimeId) ?? availableRuntimes[0] ?? null;

  const [modelId, setModelId] = useState(MODEL_CATALOG[0].id);
  const currentModel = MODEL_CATALOG.find((m) => m.id === modelId) ?? MODEL_CATALOG[0];
  const [effortId, setEffortId] = useState('high');
  const [permissionId, setPermissionId] = useState('request_approval');

  const { modelLabel, effortLabel } = getModelDisplay(modelId, effortId);
  const permissionLabel = getPermissionDisplay(permissionId);

  const handleModelChange = (nextModelId: string) => {
    setModelId(nextModelId);
    const nextModel = MODEL_CATALOG.find((m) => m.id === nextModelId) ?? MODEL_CATALOG[0];
    if (!nextModel.efforts.some((e) => e.id === effortId)) {
      setEffortId(nextModel.efforts[nextModel.efforts.length - 1].id);
    }
  };

  if (projectOnly) {
    const canCreateProject = Boolean(
      selectedDevice && selectedDevice.online && newProjectName.trim() && newProjectPath.trim(),
    );
    return (
      <div className="flex flex-col h-full bg-transparent text-[var(--aa-ink)]">
        <header className="shrink-0 aa-pt-safe flex items-center gap-2 min-h-[54px] px-3 border-b border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
          <button
            type="button"
            onClick={onBack}
            aria-label="返回"
            className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-subtle)]"
          >
            <ChevronLeft className="w-5 h-5" />
          </button>
          <h1 className="text-[15.5px] font-semibold tracking-[-0.015em]">新建项目</h1>
        </header>

        <main className="flex-1 overflow-y-auto aa-scroll p-4 space-y-5">
          <div className="space-y-1.5">
            <label
              htmlFor="new-proj-name"
              className="text-[12px] font-semibold text-[var(--aa-muted)]"
            >
              项目名称
            </label>
            <input
              id="new-proj-name"
              type="text"
              value={newProjectName}
              onChange={(e) => setNewProjectName(e.target.value)}
              placeholder="例如 mobile-ui-lab"
              className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border)] text-[14px] font-medium focus:outline-none focus:border-[var(--aa-ink)]"
            />
          </div>

          {/* Selectable Target Device Picker */}
          <div className="space-y-1.5">
            <span className="text-[12px] font-semibold text-[var(--aa-muted)]">目标工作机</span>
            {devices.length === 0 ? (
              <div className="rounded-xl aa-surface-card p-3.5 text-[12.5px] text-[var(--aa-muted)]">
                暂无已配对设备，请先在设备列表中添加工作机。
              </div>
            ) : (
              <div className="space-y-1.5">
                {devices.map((dev) => {
                  const selected = dev.id === selectedDevice?.id;
                  return (
                    <button
                      key={dev.id}
                      type="button"
                      disabled={!dev.online}
                      onClick={() => setSelectedDeviceId(dev.id)}
                      className={`w-full flex items-center justify-between gap-2.5 px-3.5 min-h-[48px] rounded-xl border text-left transition-colors disabled:opacity-45 ${
                        selected
                          ? 'bg-[var(--aa-accent-soft)] border-[var(--aa-ink)]/35'
                          : 'bg-[var(--aa-surface)] border-[var(--aa-border)] hover:border-[var(--aa-border-strong)]'
                      }`}
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        <Monitor className="w-4 h-4 text-[var(--aa-ink-soft)] shrink-0" />
                        <div className="min-w-0">
                          <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                            {dev.name}
                          </p>
                          <p className="text-[11px] text-[var(--aa-muted)] truncate">
                            {dev.online ? dev.osLabel : '离线 · 暂不可创建项目'}
                          </p>
                        </div>
                      </div>
                      {selected && dev.online && (
                        <Check className="w-4 h-4 text-[var(--aa-ink)] shrink-0" />
                      )}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="new-proj-path"
              className="text-[12px] font-semibold text-[var(--aa-muted)]"
            >
              项目目录
            </label>
            <input
              id="new-proj-path"
              type="text"
              value={newProjectPath}
              onChange={(e) => setNewProjectPath(e.target.value)}
              className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border)] text-[12.5px] font-mono focus:outline-none focus:border-[var(--aa-ink)]"
            />
            <div className="flex flex-wrap gap-1.5 pt-1">
              {PRESET_DIRS.map((dir) => (
                <button
                  key={dir}
                  type="button"
                  onClick={() => {
                    setNewProjectPath(dir);
                    if (!newProjectName.trim()) {
                      setNewProjectName(dir.split('/').pop() ?? '');
                    }
                  }}
                  className="px-2.5 min-h-[34px] rounded-lg bg-[var(--aa-subtle)] text-[11.5px] font-mono text-[var(--aa-muted)] hover:text-[var(--aa-ink)] transition-colors"
                >
                  {dir.split('/').pop()}
                </button>
              ))}
            </div>
          </div>
        </main>

        <div className="shrink-0 p-4 aa-pb-safe border-t border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/90 backdrop-blur-xl">
          <motion.button
            type="button"
            whileTap={{ scale: 0.98 }}
            disabled={!canCreateProject}
            onClick={() => {
              if (!selectedDevice) return;
              onCreateProject({
                name: newProjectName.trim(),
                connectorId: selectedDevice.id,
                workspacePath: newProjectPath.trim(),
              });
            }}
            className="w-full h-12 rounded-2xl aa-accent-button text-[14px] font-semibold disabled:opacity-40 disabled:shadow-none"
          >
            创建项目
          </motion.button>
        </div>
      </div>
    );
  }

  const canStart = Boolean(
    selectedDevice && selectedDevice.online && selectedRuntime && selectedProjectId,
  );

  return (
    <div className="relative flex flex-col h-full bg-transparent text-[var(--aa-ink)]">
      <header className="shrink-0 aa-pt-safe flex items-center gap-2 min-h-[54px] px-3 border-b border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
        <button
          type="button"
          onClick={onBack}
          aria-label="返回"
          className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-accent-soft)]"
        >
          <ChevronLeft className="w-5 h-5" />
        </button>
        <h1 className="text-[15.5px] font-semibold tracking-[-0.015em] text-[var(--aa-ink)]">
          新建会话
        </h1>
      </header>

      <main className="flex-1 overflow-y-auto aa-scroll p-4 space-y-4">
        {/* First Task Prompt First-Class & Visible Above the Fold */}
        <div className="space-y-1.5">
          <label
            htmlFor="new-session-prompt"
            className="text-[12px] font-semibold text-[var(--aa-muted)]"
          >
            首个任务（可选）
          </label>
          <textarea
            id="new-session-prompt"
            rows={2}
            value={initialPrompt}
            onChange={(e) => setInitialPrompt(e.target.value)}
            placeholder="描述要交给 Agent 的任务，创建后立即执行…"
            className="w-full p-3.5 rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border)] text-[14px] text-[var(--aa-ink)] placeholder:text-[var(--aa-faint)] resize-none focus:outline-none focus:border-[var(--aa-ink)]"
          />
        </div>

        {/* Project Picker */}
        <div className="space-y-1.5">
          <span className="text-[12px] font-semibold text-[var(--aa-muted)]">工作区项目</span>
          <div className="grid grid-cols-1 gap-1.5">
            {projects.map((proj) => {
              const selected = proj.id === selectedProjectId;
              return (
                <button
                  key={proj.id}
                  type="button"
                  onClick={() => {
                    setSelectedProjectId(proj.id);
                    setSelectedDeviceId(proj.connectorId);
                  }}
                  className={`flex items-center justify-between gap-2.5 px-3.5 py-2.5 rounded-xl border text-left transition-colors ${
                    selected
                      ? 'bg-[var(--aa-accent-soft)] border-[var(--aa-ink)]/35'
                      : 'bg-[var(--aa-surface)] border-[var(--aa-border)] hover:border-[var(--aa-border-strong)]'
                  }`}
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    <Folder
                      className={`w-4 h-4 shrink-0 ${
                        selected ? 'text-[var(--aa-ink)]' : 'text-[var(--aa-faint)]'
                      }`}
                    />
                    <div className="min-w-0">
                      <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                        {proj.name}
                      </p>
                      <p className="text-[11px] font-mono text-[var(--aa-faint)] truncate">
                        {proj.workspacePath}
                      </p>
                    </div>
                  </div>
                  {selected && <Check className="w-4 h-4 text-[var(--aa-ink)] shrink-0" />}
                </button>
              );
            })}
          </div>
        </div>

        {/* Agent Runtime Picker with Actionable Empty State */}
        <div className="space-y-1.5">
          <span className="text-[12px] font-semibold text-[var(--aa-muted)]">
            Agent · {selectedDevice?.name ?? '未选择设备'}
          </span>
          {availableRuntimes.length === 0 ? (
            <div className="rounded-xl aa-surface-card p-4 space-y-2.5">
              <div className="flex items-start gap-2.5">
                <AlertCircle className="w-4 h-4 text-[var(--aa-signal-warm)] shrink-0 mt-0.5" />
                <div className="space-y-0.5">
                  <p className="text-[13px] font-semibold text-[var(--aa-ink)]">
                    {selectedDevice && !selectedDevice.online
                      ? '目标工作机当前离线'
                      : '当前设备所有 Agent 均已停止'}
                  </p>
                  <p className="text-[12px] text-[var(--aa-muted)] leading-snug">
                    {selectedDevice && !selectedDevice.online
                      ? '请先唤醒工作机，或切换至在线设备对应的项目。'
                      : '请先在设备详情页开启至少一个 Agent 运行时。'}
                  </p>
                </div>
              </div>
              {selectedDevice && (
                <button
                  type="button"
                  onClick={() => onOpenDeviceDetail(selectedDevice.id)}
                  className="inline-flex items-center gap-1 min-h-[38px] px-3 rounded-lg bg-[var(--aa-subtle)] text-[12.5px] font-semibold text-[var(--aa-ink)] hover:bg-[var(--aa-border)] transition-colors"
                >
                  <span>前往设备设置开启</span>
                  <ChevronRight className="w-3.5 h-3.5" />
                </button>
              )}
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-2">
              {availableRuntimes.map((rt) => {
                const selected = rt.id === selectedRuntime?.id;
                return (
                  <button
                    key={rt.id}
                    type="button"
                    onClick={() => setSelectedRuntimeId(rt.id)}
                    className={`flex items-center gap-2.5 p-3 rounded-xl border text-left transition-colors ${
                      selected
                        ? 'bg-[var(--aa-accent-soft)] border-[var(--aa-ink)]/35'
                        : 'bg-[var(--aa-surface)] border-[var(--aa-border)] hover:border-[var(--aa-border-strong)]'
                    }`}
                  >
                    <RuntimeBadgeIcon runtime={rt.type} size={15} />
                    <div className="min-w-0">
                      <p className="text-[12.5px] font-semibold text-[var(--aa-ink)] truncate">
                        {rt.name}
                      </p>
                      <p className="text-[11px] text-[var(--aa-muted)] truncate">
                        {rt.status === 'running' ? '运行中' : '可用'}
                      </p>
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        {/* Progressive Disclosure: Compact Model / Effort / Permission Summary Row */}
        <button
          type="button"
          onClick={() => setConfigSheetOpen(true)}
          aria-label="调整模型、推理强度与权限模式"
          className="w-full flex items-center justify-between gap-3 px-4 py-3.5 rounded-2xl aa-surface-card hover:border-[var(--aa-border-strong)] transition-colors text-left"
        >
          <div className="flex items-center gap-3 min-w-0">
            <Cpu className="w-4 h-4 text-[var(--aa-muted)] shrink-0" />
            <div className="min-w-0">
              <p className="text-[13px] font-semibold text-[var(--aa-ink)]">模型与执行权限</p>
              <p className="text-[12px] text-[var(--aa-muted)] truncate mt-0.5">
                {modelLabel} · 推理 {effortLabel} · {permissionLabel}
              </p>
            </div>
          </div>
          <span className="inline-flex items-center gap-0.5 text-[12px] font-medium text-[var(--aa-muted)] shrink-0">
            <span>调整</span>
            <ChevronRight className="w-4 h-4" />
          </span>
        </button>

        {/* Optional Custom Session Title */}
        <div className="space-y-1.5">
          <label
            htmlFor="new-session-title"
            className="text-[12px] font-semibold text-[var(--aa-muted)]"
          >
            自定义标题（可选）
          </label>
          <input
            id="new-session-title"
            type="text"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="留空将根据首个任务自动命名"
            className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border)] text-[14px] text-[var(--aa-ink)] placeholder:text-[var(--aa-faint)] focus:outline-none focus:border-[var(--aa-ink)]"
          />
        </div>
      </main>

      <div className="shrink-0 p-4 aa-pb-safe border-t border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/90 backdrop-blur-xl">
        <motion.button
          type="button"
          whileTap={{ scale: 0.98 }}
          disabled={!canStart}
          onClick={() => {
            if (!selectedDevice || !selectedRuntime) return;
            const autoTitle =
              title.trim() ||
              (initialPrompt.trim() ? initialPrompt.trim().slice(0, 22) : '新对话会话');
            onCreateSession({
              title: autoTitle,
              connectorId: selectedDevice.id,
              projectId: selectedProjectId,
              runtime: selectedRuntime.type,
              runtimeLabel: selectedRuntime.name,
              modelId,
              effortId,
              permissionId,
              initialPrompt: initialPrompt.trim(),
            });
          }}
          className="w-full h-12 rounded-2xl aa-accent-button text-[14px] font-semibold inline-flex items-center justify-center gap-2 disabled:opacity-40 disabled:shadow-none"
        >
          <Play className="w-4 h-4 fill-current" />
          <span>开始聊天</span>
        </motion.button>
      </div>

      {/* Custom Bottom Sheet for Model, Effort & Permission (Zero Native <select>) */}
      <ModalBottomSheet
        open={configSheetOpen}
        title="模型与执行权限"
        onClose={() => setConfigSheetOpen(false)}
      >
        <div className="space-y-5 pb-1">
          {/* Model */}
          <div className="space-y-2">
            <p className="text-[12px] font-semibold text-[var(--aa-muted)]">模型</p>
            <div className="flex flex-wrap gap-1.5">
              {MODEL_CATALOG.map((m) => {
                const selected = m.id === modelId;
                return (
                  <button
                    key={m.id}
                    type="button"
                    onClick={() => handleModelChange(m.id)}
                    className={`px-3 min-h-[38px] rounded-xl text-[12.5px] font-semibold transition-colors whitespace-nowrap ${
                      selected
                        ? 'aa-accent-button'
                        : 'bg-[var(--aa-subtle)] text-[var(--aa-ink-soft)] hover:text-[var(--aa-ink)]'
                    }`}
                  >
                    {m.shortLabel}
                  </button>
                );
              })}
            </div>
          </div>

          {/* Reasoning Effort */}
          <div className="space-y-2">
            <p className="text-[12px] font-semibold text-[var(--aa-muted)]">
              {currentModel.label} 推理强度
            </p>
            <div className="grid grid-flow-col auto-cols-fr gap-1 p-1 rounded-xl aa-recess">
              {currentModel.efforts.map((eff) => {
                const selected = eff.id === effortId;
                return (
                  <button
                    key={eff.id}
                    type="button"
                    onClick={() => setEffortId(eff.id)}
                    className={`relative min-h-[40px] rounded-[8px] text-[12.5px] font-semibold transition-colors whitespace-nowrap ${
                      selected
                        ? 'text-[var(--aa-accent-ink)]'
                        : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)]'
                    }`}
                  >
                    {selected && (
                      <motion.span
                        layoutId="new-session-effort-pill"
                        transition={SPRING_SNAPPY}
                        className="absolute inset-0 rounded-[8px] aa-accent-button"
                      />
                    )}
                    <span className="relative z-10">{eff.label}</span>
                  </button>
                );
              })}
            </div>
            <p className="text-[11.5px] text-[var(--aa-muted)]">
              {currentModel.efforts.find((e) => e.id === effortId)?.description}
            </p>
          </div>

          {/* Permission Mode Custom Cards */}
          <div className="space-y-2">
            <p className="text-[12px] font-semibold text-[var(--aa-muted)]">权限模式</p>
            <div className="space-y-1.5">
              {PERMISSION_CATALOG.map((perm) => {
                const selected = perm.id === permissionId;
                return (
                  <button
                    key={perm.id}
                    type="button"
                    onClick={() => setPermissionId(perm.id)}
                    className={`w-full flex items-start justify-between gap-3 p-3.5 rounded-xl border text-left transition-colors ${
                      selected
                        ? 'bg-[var(--aa-accent-soft)] border-[var(--aa-ink)]/35'
                        : 'bg-[var(--aa-canvas)] border-[var(--aa-border)] hover:bg-[var(--aa-subtle)]/50'
                    }`}
                  >
                    <div className="space-y-0.5">
                      <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">
                        {perm.label}
                      </p>
                      <p className="text-[12px] text-[var(--aa-muted)] leading-snug">
                        {perm.description}
                      </p>
                    </div>
                    {selected && <Check className="w-4 h-4 text-[var(--aa-ink)] shrink-0 mt-0.5" />}
                  </button>
                );
              })}
            </div>
          </div>

          <button
            type="button"
            onClick={() => setConfigSheetOpen(false)}
            className="w-full h-11 rounded-xl aa-accent-button text-[13.5px] font-semibold"
          >
            完成配置
          </button>
        </div>
      </ModalBottomSheet>
    </div>
  );
}
