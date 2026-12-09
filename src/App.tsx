import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import { DeviceDetailScreen } from './components/DeviceDetailScreen';
import { DevicesScreen } from './components/DevicesScreen';
import { HomeScreen } from './components/HomeScreen';
import { SPRING_NAVIGATION } from './components/MotionPrimitives';
import { NewSessionScreen } from './components/NewSessionScreen';
import { ArchivedSessionsScreen, ProfileDrawer } from './components/ProfileDrawer';
import { SessionDetailScreen } from './components/SessionDetailScreen';
import { StudioShell, type ToastNotice } from './components/StudioShell';
import {
  appendMetricsHistory,
  buildInterruptedTimelineItem,
  buildSimulatedAssistantReply,
  formatClockLabel,
  getModelDisplay,
  jitterDeviceMetrics,
  recordDeviceDisplayOff,
  resolveApprovalInSession,
  resolveEffectiveDark,
  toggleDeviceInhibit,
  updateDevicePowerProfile,
} from './model/appLogic';
import { INITIAL_APP_STATE } from './model/seedData';
import type {
  AgentDevice,
  AgentProject,
  AgentSession,
  AppearanceMode,
  AppScreen,
  AppState,
  DeviceOs,
  PowerProfile,
  RuntimeType,
  TimelineApproval,
  TimelineAttachment,
  VisualStyleMode,
} from './model/types';

const STORAGE_KEY = 'agents-anywhere-mobile-preview-v5';
const VALID_PRESETS: VisualStyleMode[] = ['linear', 'raycast', 'claude', 'classic'];

function loadInitialState(): AppState {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return INITIAL_APP_STATE;
    const parsed = JSON.parse(raw) as Partial<AppState>;
    if (!Array.isArray(parsed.devices) || !Array.isArray(parsed.sessions)) {
      return INITIAL_APP_STATE;
    }
    const visualStyle = VALID_PRESETS.includes(parsed.visualStyle as VisualStyleMode)
      ? (parsed.visualStyle as VisualStyleMode)
      : INITIAL_APP_STATE.visualStyle;
    return {
      ...INITIAL_APP_STATE,
      ...parsed,
      visualStyle,
    };
  } catch {
    return INITIAL_APP_STATE;
  }
}

export default function App() {
  const [state, setState] = useState<AppState>(loadInitialState);
  const [persistRevision, setPersistRevision] = useState(0);
  const [screen, setScreen] = useState<AppScreen>({ type: 'home' });
  const [profileOpen, setProfileOpen] = useState(false);
  const [toast, setToast] = useState<ToastNotice | null>(null);
  const [nowMillis, setNowMillis] = useState(() => Date.now());
  const [systemPrefersDark, setSystemPrefersDark] = useState(() =>
    typeof window !== 'undefined' && window.matchMedia
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
      : false,
  );

  const toastTimerRef = useRef<number | null>(null);
  const toastSeqRef = useRef(0);
  const pendingReplyTimersRef = useRef<Map<string, number>>(new Map());
  const stateRef = useRef(state);
  stateRef.current = state;

  // Mutate state and schedule persistence (excludes noisy 2.5s telemetry ticks)
  const updatePersistedState = useCallback((updater: (prev: AppState) => AppState) => {
    setState(updater);
    setPersistRevision((r) => r + 1);
  }, []);

  const showToast = useCallback(
    (message: string, undo?: { label?: string; onUndo: () => void }) => {
      toastSeqRef.current += 1;
      setToast({
        id: toastSeqRef.current,
        message,
        undoLabel: undo?.label ?? '撤销',
        onUndo: undo?.onUndo,
      });
      if (toastTimerRef.current != null) {
        window.clearTimeout(toastTimerRef.current);
      }
      toastTimerRef.current = window.setTimeout(
        () => setToast(null),
        undo ? 4200 : 2400,
      );
    },
    [],
  );

  const dismissToast = useCallback(() => {
    if (toastTimerRef.current != null) {
      window.clearTimeout(toastTimerRef.current);
    }
    setToast(null);
  }, []);

  const clearAllReplyTimers = useCallback(() => {
    for (const timerId of pendingReplyTimersRef.current.values()) {
      window.clearTimeout(timerId);
    }
    pendingReplyTimersRef.current.clear();
  }, []);

  useEffect(() => {
    return () => {
      clearAllReplyTimers();
      if (toastTimerRef.current != null) {
        window.clearTimeout(toastTimerRef.current);
      }
    };
  }, [clearAllReplyTimers]);

  // Persist user mutations only (never fires on 2.5s telemetry ticks)
  useEffect(() => {
    if (persistRevision === 0) return;
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(stateRef.current));
    } catch {
      // Ignore storage quota errors
    }
  }, [persistRevision]);

  // Live listener for OS prefers-color-scheme changes
  useEffect(() => {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const handleChange = (e: MediaQueryListEvent) => setSystemPrefersDark(e.matches);
    mq.addEventListener('change', handleChange);
    return () => mq.removeEventListener('change', handleChange);
  }, []);

  const effectiveDark = resolveEffectiveDark(state.appearance, systemPrefersDark);

  useEffect(() => {
    document.documentElement.classList.toggle('dark', effectiveDark);
  }, [effectiveDark]);

  // Simulate realistic 2.5-second sysfs telemetry sampling without writing localStorage
  useEffect(() => {
    const timer = window.setInterval(() => {
      const now = Date.now();
      setNowMillis(now);
      setState((prev) => ({
        ...prev,
        devices: prev.devices.map((d) => {
          if (!d.online || !d.metrics) return d;
          const nextMetrics = jitterDeviceMetrics(d.metrics, now);
          return {
            ...d,
            metrics: nextMetrics,
            metricsHistory: appendMetricsHistory(d.metricsHistory, nextMetrics, 12),
          };
        }),
      }));
    }, 2500);
    return () => window.clearInterval(timer);
  }, []);

  const clockLabel = useMemo(() => formatClockLabel(new Date(nowMillis)), [nowMillis]);

  const archivedCount = useMemo(
    () => state.sessions.filter((s) => s.archived).length,
    [state.sessions],
  );

  const handleAppearanceChange = (appearance: AppearanceMode) => {
    updatePersistedState((prev) => ({ ...prev, appearance }));
  };

  const handleVisualStyleChange = (visualStyle: VisualStyleMode) => {
    updatePersistedState((prev) => ({ ...prev, visualStyle }));
  };

  const handleToggleProjectExpanded = (projectId: string) => {
    updatePersistedState((prev) => {
      const exists = prev.expandedProjectIds.includes(projectId);
      return {
        ...prev,
        expandedProjectIds: exists
          ? prev.expandedProjectIds.filter((id) => id !== projectId)
          : [...prev.expandedProjectIds, projectId],
      };
    });
  };

  const handleOpenSession = (
    sessionId: string,
    returnTo: 'home' | 'devices' | 'archived' | { type: 'deviceDetail'; deviceId: string } = 'home',
  ) => {
    updatePersistedState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) =>
        s.id === sessionId && s.status === 'unread' ? { ...s, status: 'idle' } : s,
      ),
    }));
    setProfileOpen(false);
    setScreen({ type: 'session', sessionId, returnTo });
  };

  const handleSendMessage = (
    sessionId: string,
    text: string,
    attachments: TimelineAttachment[],
  ) => {
    const timestampLabel = formatClockLabel();
    const target = stateRef.current.sessions.find((s) => s.id === sessionId);
    if (!target) return;
    const { modelLabel, effortLabel } = getModelDisplay(target.modelId, target.effortId);
    const sessionApproved = Boolean(target.sessionApproved);

    // Cancel any previous pending reply timer for this session to prevent out-of-order status flips
    const existingTimer = pendingReplyTimersRef.current.get(sessionId);
    if (existingTimer != null) {
      window.clearTimeout(existingTimer);
      pendingReplyTimersRef.current.delete(sessionId);
    }

    updatePersistedState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) =>
        s.id === sessionId
          ? {
              ...s,
              status: 'running',
              updatedAt: Date.now(),
              updatedAtLabel: '刚刚',
              timeline: [
                ...s.timeline,
                {
                  id: `msg-user-${Date.now()}`,
                  role: 'user',
                  timestampLabel,
                  content: text,
                  attachments: attachments.length > 0 ? attachments : undefined,
                },
              ],
            }
          : s,
      ),
    }));

    const timerId = window.setTimeout(() => {
      pendingReplyTimersRef.current.delete(sessionId);
      const reply = buildSimulatedAssistantReply(text, modelLabel, effortLabel, sessionApproved);
      updatePersistedState((prev) => ({
        ...prev,
        sessions: prev.sessions.map((s) =>
          s.id === sessionId
            ? {
                ...s,
                status: 'idle',
                updatedAt: Date.now(),
                updatedAtLabel: '刚刚',
                timeline: [...s.timeline, reply],
              }
            : s,
        ),
      }));
    }, 1400);

    pendingReplyTimersRef.current.set(sessionId, timerId);
  };

  const handleInterruptSession = (sessionId: string) => {
    const existingTimer = pendingReplyTimersRef.current.get(sessionId);
    if (existingTimer != null) {
      window.clearTimeout(existingTimer);
      pendingReplyTimersRef.current.delete(sessionId);
    }

    const interruptedMsg = buildInterruptedTimelineItem();
    updatePersistedState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) =>
        s.id === sessionId
          ? {
              ...s,
              status: 'idle',
              updatedAt: Date.now(),
              updatedAtLabel: '刚刚',
              timeline: [...s.timeline, interruptedMsg],
            }
          : s,
      ),
    }));
    showToast('已中断当前运行');
  };

  const handleResolveApproval = (
    sessionId: string,
    approvalId: string,
    resolution: Exclude<TimelineApproval['resolution'], 'pending'>,
  ) => {
    updatePersistedState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) =>
        s.id === sessionId ? resolveApprovalInSession(s, approvalId, resolution) : s,
      ),
    }));
    showToast(
      resolution === 'denied'
        ? '已拒绝该操作'
        : resolution === 'approved_session'
          ? '已批准并记住本会话权限'
          : '已批准并执行完成',
    );
  };

  const handleUpdateRuntimeSettings = (
    sessionId: string,
    patch: { modelId?: string; effortId?: string; permissionId?: string },
  ) => {
    updatePersistedState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) => (s.id === sessionId ? { ...s, ...patch } : s)),
    }));
    showToast('已更新模型配置');
  };

  const handleCreateSession = (payload: {
    title: string;
    connectorId: string;
    projectId: string;
    runtime: RuntimeType;
    runtimeLabel: string;
    modelId: string;
    effortId: string;
    permissionId: string;
    initialPrompt: string;
  }) => {
    const id = `sess-${Date.now()}`;
    const timestampLabel = formatClockLabel();
    const { modelLabel, effortLabel } = getModelDisplay(payload.modelId, payload.effortId);

    const newSession: AgentSession = {
      id,
      projectId: payload.projectId,
      connectorId: payload.connectorId,
      runtime: payload.runtime,
      runtimeLabel: payload.runtimeLabel,
      title: payload.title,
      status: 'idle',
      pinned: false,
      archived: false,
      updatedAt: Date.now(),
      updatedAtLabel: '刚刚',
      modelId: payload.modelId,
      effortId: payload.effortId,
      permissionId: payload.permissionId,
      timeline: payload.initialPrompt
        ? [
            {
              id: `msg-init-u-${Date.now()}`,
              role: 'user',
              timestampLabel,
              content: payload.initialPrompt,
            },
            buildSimulatedAssistantReply(payload.initialPrompt, modelLabel, effortLabel),
          ]
        : [],
    };

    updatePersistedState((prev) => ({
      ...prev,
      sessions: [newSession, ...prev.sessions],
      expandedProjectIds: prev.expandedProjectIds.includes(payload.projectId)
        ? prev.expandedProjectIds
        : [...prev.expandedProjectIds, payload.projectId],
    }));
    showToast('会话已创建');
    setScreen({ type: 'session', sessionId: id, returnTo: 'home' });
  };

  const handleCreateProject = (payload: {
    name: string;
    connectorId: string;
    workspacePath: string;
  }) => {
    const newProject: AgentProject = {
      id: `proj-${Date.now()}`,
      name: payload.name,
      connectorId: payload.connectorId,
      workspacePath: payload.workspacePath,
      pinned: false,
      updatedAt: Date.now(),
    };
    updatePersistedState((prev) => ({
      ...prev,
      projects: [newProject, ...prev.projects],
      expandedProjectIds: [...prev.expandedProjectIds, newProject.id],
    }));
    showToast(`项目「${newProject.name}」已创建`);
    setScreen({ type: 'home' });
  };

  const handleAddDevice = (name: string, os: DeviceOs) => {
    const newDevice: AgentDevice = {
      id: `conn_${Date.now()}`,
      name,
      deviceOs: os,
      osLabel:
        os === 'macos'
          ? 'macOS 15 · Apple Silicon'
          : os === 'windows'
            ? 'Windows 11 · 16 核'
            : 'Linux · 16 核',
      online: true,
      ipLabel: 'origin-tokyo 桥接 · 92ms',
      connectorVersion: 'v2.3.0',
      confirmQuitOnShutdown: true,
      metrics: {
        capturedAt: Date.now(),
        cpu: { percent: 11.4, cores: 16 },
        memory: {
          percent: 42,
          usedBytes: 13.4 * 1024 ** 3,
          totalBytes: 32 * 1024 ** 3,
        },
        battery: { percent: 94, plugged: true },
        temperature: { cpuCelsius: 58, gpuCelsius: 41 },
        fans: { rpm: 1900, perFanRpm: [1900] },
      },
      metricsHistory: [
        { cpu: 9.8, mem: 41.2, temp: 56 },
        { cpu: 12.1, mem: 41.5, temp: 57 },
        { cpu: 11.4, mem: 42.0, temp: 58 },
      ],
      power: {
        inhibited: false,
        supportsInhibit: true,
        supportsDisplayOff: true,
        displayOffLastAt: null,
        profile: 'balanced',
        supportsProfile: os === 'linux',
      },
      runtimes: [
        {
          id: `rt-codex-${Date.now()}`,
          type: 'codex',
          name: 'Codex CLI',
          status: 'available',
          activeSessions: 0,
          supportsModelCatalog: true,
          supportsPermissionCatalog: true,
          supportsInterrupt: true,
        },
      ],
    };
    updatePersistedState((prev) => ({ ...prev, devices: [newDevice, ...prev.devices] }));
    showToast(`${name} 已配对上线`);
  };

  const handleRemoveDevice = (deviceId: string) => {
    const target = stateRef.current.devices.find((d) => d.id === deviceId);
    updatePersistedState((prev) => ({
      ...prev,
      devices: prev.devices.filter((d) => d.id !== deviceId),
    }));
    setScreen({ type: 'devices' });
    showToast(target ? `已解绑 ${target.name}` : '已解绑设备');
  };

  const handleToggleInhibit = (deviceId: string, inhibited: boolean) => {
    updatePersistedState((prev) => ({
      ...prev,
      devices: toggleDeviceInhibit(prev.devices, deviceId, inhibited),
    }));
    showToast(inhibited ? '已开启保持唤醒' : '已释放唤醒锁');
  };

  const handleDisplayOff = (deviceId: string) => {
    const now = Date.now();
    setNowMillis(now);
    updatePersistedState((prev) => ({
      ...prev,
      devices: recordDeviceDisplayOff(prev.devices, deviceId, now),
    }));
    showToast('已发送关闭显示器指令');
  };

  const handleSelectPowerProfile = (deviceId: string, profile: PowerProfile) => {
    updatePersistedState((prev) => ({
      ...prev,
      devices: updateDevicePowerProfile(prev.devices, deviceId, profile),
    }));
    const label = profile === 'performance' ? '性能' : profile === 'balanced' ? '平衡' : '省电';
    showToast(`电源方案已切换为「${label}」`);
  };

  const handleToggleRuntime = (deviceId: string, runtimeId: string) => {
    updatePersistedState((prev) => ({
      ...prev,
      devices: prev.devices.map((d) => {
        if (d.id !== deviceId) return d;
        return {
          ...d,
          runtimes: d.runtimes.map((r) => {
            if (r.id !== runtimeId) return r;
            const nextStatus = r.status === 'stopped' ? 'running' : 'stopped';
            return { ...r, status: nextStatus };
          }),
        };
      }),
    }));
    showToast('已更新 Agent 运行状态');
  };

  const handleToggleSessionArchive = (sessionId: string) => {
    const target = stateRef.current.sessions.find((s) => s.id === sessionId);
    if (!target) return;
    const prevArchived = target.archived;
    updatePersistedState((p) => ({
      ...p,
      sessions: p.sessions.map((s) =>
        s.id === sessionId ? { ...s, archived: !prevArchived } : s,
      ),
    }));
    showToast(prevArchived ? '已恢复至活跃列表' : '会话已归档', {
      onUndo: () => {
        updatePersistedState((p) => ({
          ...p,
          sessions: p.sessions.map((s) =>
            s.id === sessionId ? { ...s, archived: prevArchived } : s,
          ),
        }));
      },
    });
  };

  const handleDeleteSession = (sessionId: string) => {
    const existingTimer = pendingReplyTimersRef.current.get(sessionId);
    if (existingTimer != null) {
      window.clearTimeout(existingTimer);
      pendingReplyTimersRef.current.delete(sessionId);
    }
    updatePersistedState((p) => ({
      ...p,
      sessions: p.sessions.filter((s) => s.id !== sessionId),
    }));
    showToast('会话已删除');
  };

  const handleArchiveProjectSessions = (projectId: string) => {
    const affectedIds = stateRef.current.sessions
      .filter((s) => s.projectId === projectId && !s.archived)
      .map((s) => s.id);
    if (affectedIds.length === 0) {
      showToast('该项目下没有活跃会话');
      return;
    }
    const idSet = new Set(affectedIds);
    updatePersistedState((p) => ({
      ...p,
      sessions: p.sessions.map((s) => (idSet.has(s.id) ? { ...s, archived: true } : s)),
    }));
    showToast(`已归档 ${affectedIds.length} 个会话`, {
      onUndo: () => {
        updatePersistedState((p) => ({
          ...p,
          sessions: p.sessions.map((s) => (idSet.has(s.id) ? { ...s, archived: false } : s)),
        }));
      },
    });
  };

  const handleDeleteProject = (projectId: string) => {
    const relatedIds = stateRef.current.sessions
      .filter((s) => s.projectId === projectId)
      .map((s) => s.id);
    for (const sid of relatedIds) {
      const t = pendingReplyTimersRef.current.get(sid);
      if (t != null) {
        window.clearTimeout(t);
        pendingReplyTimersRef.current.delete(sid);
      }
    }
    updatePersistedState((p) => ({
      ...p,
      projects: p.projects.filter((proj) => proj.id !== projectId),
      sessions: p.sessions.filter((s) => s.projectId !== projectId),
      expandedProjectIds: p.expandedProjectIds.filter((id) => id !== projectId),
    }));
    showToast('项目已删除');
  };

  const renderHomeScreen = () => (
    <HomeScreen
      devices={state.devices}
      projects={state.projects}
      sessions={state.sessions}
      expandedProjectIds={state.expandedProjectIds}
      statusFilter={state.sessionStatusFilter}
      selectedRuntimeFilter={state.selectedRuntimeFilter}
      visualStyle={state.visualStyle}
      nowMillis={nowMillis}
      userInitial={state.profile.displayName.slice(0, 1).toUpperCase()}
      onOpenProfile={() => setProfileOpen(true)}
      onOpenDevices={() => setScreen({ type: 'devices' })}
      onOpenDeviceDetail={(deviceId) =>
        setScreen({ type: 'deviceDetail', deviceId, returnTo: 'home' })
      }
      onOpenSession={(sessionId) => handleOpenSession(sessionId, 'home')}
      onResolveApproval={handleResolveApproval}
      onNewSession={(projectId) =>
        setScreen({ type: 'newSession', initialProjectId: projectId })
      }
      onNewProject={() => setScreen({ type: 'newSession', projectOnly: true })}
      onToggleProjectExpanded={handleToggleProjectExpanded}
      onStatusFilterChange={(sessionStatusFilter) =>
        updatePersistedState((p) => ({ ...p, sessionStatusFilter }))
      }
      onRuntimeFilterChange={(selectedRuntimeFilter) =>
        updatePersistedState((p) => ({ ...p, selectedRuntimeFilter }))
      }
      onRenameSession={(id, title) => {
        updatePersistedState((p) => ({
          ...p,
          sessions: p.sessions.map((s) => (s.id === id ? { ...s, title } : s)),
        }));
        showToast('会话已重命名');
      }}
      onToggleSessionPin={(id) => {
        updatePersistedState((p) => ({
          ...p,
          sessions: p.sessions.map((s) => (s.id === id ? { ...s, pinned: !s.pinned } : s)),
        }));
        showToast('已更新置顶状态');
      }}
      onToggleSessionArchive={handleToggleSessionArchive}
      onDeleteSession={handleDeleteSession}
      onRenameProject={(id, name) => {
        updatePersistedState((p) => ({
          ...p,
          projects: p.projects.map((proj) => (proj.id === id ? { ...proj, name } : proj)),
        }));
        showToast('项目已更新');
      }}
      onToggleProjectPin={(id) => {
        updatePersistedState((p) => ({
          ...p,
          projects: p.projects.map((proj) =>
            proj.id === id ? { ...proj, pinned: !proj.pinned } : proj,
          ),
        }));
        showToast('已更新项目置顶');
      }}
      onArchiveProjectSessions={handleArchiveProjectSessions}
      onDeleteProject={handleDeleteProject}
    />
  );

  const renderScreen = () => {
    if (screen.type === 'session') {
      const session = state.sessions.find((s) => s.id === screen.sessionId);
      if (!session) return renderHomeScreen();

      const project = state.projects.find((p) => p.id === session.projectId);
      const device = state.devices.find((d) => d.id === session.connectorId);
      return (
        <SessionDetailScreen
          session={session}
          project={project}
          deviceOnline={device?.online ?? true}
          visualStyle={state.visualStyle}
          onBack={() => {
            if (screen.returnTo === 'archived') {
              setScreen({ type: 'archived' });
            } else if (screen.returnTo === 'devices') {
              setScreen({ type: 'devices' });
            } else if (
              screen.returnTo &&
              typeof screen.returnTo === 'object' &&
              screen.returnTo.type === 'deviceDetail'
            ) {
              setScreen({
                type: 'deviceDetail',
                deviceId: screen.returnTo.deviceId,
                returnTo: 'devices',
              });
            } else {
              setScreen({ type: 'home' });
            }
          }}
          onSendMessage={handleSendMessage}
          onInterruptSession={handleInterruptSession}
          onResolveApproval={handleResolveApproval}
          onUpdateRuntimeSettings={handleUpdateRuntimeSettings}
          onNotify={(msg) => showToast(msg)}
        />
      );
    }

    if (screen.type === 'devices') {
      return (
        <DevicesScreen
          devices={state.devices}
          onBack={() => setScreen({ type: 'home' })}
          onOpenDevice={(deviceId) =>
            setScreen({ type: 'deviceDetail', deviceId, returnTo: 'devices' })
          }
          onAddDevice={handleAddDevice}
          onNotify={(msg) => showToast(msg)}
        />
      );
    }

    if (screen.type === 'deviceDetail') {
      const device =
        state.devices.find((d) => d.id === screen.deviceId) ?? state.devices[0];
      if (!device) {
        return (
          <DevicesScreen
            devices={state.devices}
            onBack={() => setScreen({ type: 'home' })}
            onOpenDevice={(deviceId) =>
              setScreen({ type: 'deviceDetail', deviceId, returnTo: 'devices' })
            }
            onAddDevice={handleAddDevice}
            onNotify={(msg) => showToast(msg)}
          />
        );
      }
      return (
        <DeviceDetailScreen
          device={device}
          sessions={state.sessions}
          visualStyle={state.visualStyle}
          nowMillis={nowMillis}
          onBack={() =>
            setScreen(screen.returnTo === 'home' ? { type: 'home' } : { type: 'devices' })
          }
          onOpenSession={(sessionId) =>
            handleOpenSession(sessionId, { type: 'deviceDetail', deviceId: device.id })
          }
          onToggleInhibit={handleToggleInhibit}
          onDisplayOff={handleDisplayOff}
          onSelectPowerProfile={handleSelectPowerProfile}
          onToggleRuntime={handleToggleRuntime}
          onToggleConfirmQuit={(deviceId, enabled) => {
            updatePersistedState((p) => ({
              ...p,
              devices: p.devices.map((d) =>
                d.id === deviceId ? { ...d, confirmQuitOnShutdown: enabled } : d,
              ),
            }));
            showToast('设备设置已保存');
          }}
          onBulkArchiveSessions={(ids, archived) => {
            if (ids.length === 0) return;
            const idSet = new Set(ids);
            updatePersistedState((p) => ({
              ...p,
              sessions: p.sessions.map((s) => (idSet.has(s.id) ? { ...s, archived } : s)),
            }));
            showToast(archived ? `已归档 ${ids.length} 个会话` : `已恢复 ${ids.length} 个会话`, {
              onUndo: () => {
                updatePersistedState((p) => ({
                  ...p,
                  sessions: p.sessions.map((s) =>
                    idSet.has(s.id) ? { ...s, archived: !archived } : s,
                  ),
                }));
              },
            });
          }}
          onRenameDevice={(deviceId, name) => {
            updatePersistedState((p) => ({
              ...p,
              devices: p.devices.map((d) => (d.id === deviceId ? { ...d, name } : d)),
            }));
            showToast('设备已重命名');
          }}
          onRemoveDevice={handleRemoveDevice}
        />
      );
    }

    if (screen.type === 'newSession') {
      return (
        <NewSessionScreen
          devices={state.devices}
          projects={state.projects}
          initialProjectId={screen.initialProjectId}
          projectOnly={screen.projectOnly}
          onBack={() => setScreen({ type: 'home' })}
          onOpenDeviceDetail={(deviceId) =>
            setScreen({ type: 'deviceDetail', deviceId, returnTo: 'home' })
          }
          onCreateSession={handleCreateSession}
          onCreateProject={handleCreateProject}
        />
      );
    }

    if (screen.type === 'archived') {
      return (
        <ArchivedSessionsScreen
          sessions={state.sessions}
          onBack={() => setScreen({ type: 'home' })}
          onOpenSession={(sessionId) => handleOpenSession(sessionId, 'archived')}
          onRestoreSession={(id) => {
            updatePersistedState((p) => ({
              ...p,
              sessions: p.sessions.map((s) => (s.id === id ? { ...s, archived: false } : s)),
            }));
            showToast('会话已恢复至活跃列表', {
              onUndo: () => {
                updatePersistedState((p) => ({
                  ...p,
                  sessions: p.sessions.map((s) => (s.id === id ? { ...s, archived: true } : s)),
                }));
              },
            });
          }}
        />
      );
    }

    return renderHomeScreen();
  };

  return (
    <StudioShell
      screen={screen}
      profileOpen={profileOpen}
      appearance={state.appearance}
      effectiveDark={effectiveDark}
      visualStyle={state.visualStyle}
      clockLabel={clockLabel}
      toast={toast}
      onDismissToast={dismissToast}
      onAppearanceChange={handleAppearanceChange}
      onVisualStyleChange={handleVisualStyleChange}
      onJumpHome={() => {
        setProfileOpen(false);
        setScreen({ type: 'home' });
      }}
      onJumpSession={() => {
        setProfileOpen(false);
        const firstActive = state.sessions.find((s) => !s.archived) ?? state.sessions[0];
        if (firstActive) setScreen({ type: 'session', sessionId: firstActive.id, returnTo: 'home' });
      }}
      onJumpDevice={() => {
        setProfileOpen(false);
        setScreen({ type: 'devices' });
      }}
      onJumpNewSession={() => {
        setProfileOpen(false);
        setScreen({ type: 'newSession' });
      }}
      onJumpProfile={() => {
        setProfileOpen(true);
      }}
      onResetDemo={() => {
        clearAllReplyTimers();
        localStorage.removeItem(STORAGE_KEY);
        setState(INITIAL_APP_STATE);
        setPersistRevision(0);
        setProfileOpen(false);
        setScreen({ type: 'home' });
        showToast('已重置演示数据');
      }}
    >
      <div className="relative h-full w-full overflow-hidden">
        <AnimatePresence mode="popLayout" initial={false}>
          <motion.div
            key={
              screen.type === 'session'
                ? `session-${screen.sessionId}`
                : screen.type === 'deviceDetail'
                  ? `device-${screen.deviceId}`
                  : screen.type
            }
            initial={
              screen.type === 'home'
                ? { opacity: 0.5, x: -18, scale: 0.985 }
                : { opacity: 0, x: 26, scale: 0.99 }
            }
            animate={{ opacity: 1, x: 0, scale: 1 }}
            exit={
              screen.type === 'home'
                ? { opacity: 0.4, x: -16, scale: 0.985 }
                : { opacity: 0, x: 24, scale: 0.99 }
            }
            transition={SPRING_NAVIGATION}
            className="h-full w-full"
          >
            {renderScreen()}
          </motion.div>
        </AnimatePresence>
      </div>
      <ProfileDrawer
        open={profileOpen}
        profile={state.profile}
        appearance={state.appearance}
        effectiveDark={effectiveDark}
        archivedCount={archivedCount}
        onClose={() => setProfileOpen(false)}
        onAppearanceChange={handleAppearanceChange}
        onNotificationsChange={(enabled) => {
          updatePersistedState((p) => ({
            ...p,
            profile: { ...p.profile, notificationsEnabled: enabled },
          }));
          showToast(enabled ? '已开启会话通知' : '已关闭会话通知');
        }}
        onUpdateDisplayName={(displayName) => {
          updatePersistedState((p) => ({
            ...p,
            profile: { ...p.profile, displayName },
          }));
          showToast('昵称已更新');
        }}
        onOpenArchived={() => setScreen({ type: 'archived' })}
      />
    </StudioShell>
  );
}
