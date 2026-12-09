import React, { useMemo, useState } from 'react';
import { motion } from 'motion/react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Circle,
  Copy,
  Plus,
  Terminal,
} from 'lucide-react';
import { getDeviceAlerts, onlineAgentCount } from '../model/appLogic';
import type { AgentDevice, DeviceOs } from '../model/types';
import { DeviceOsIcon } from './AgentGlyph';
import { ModalBottomSheet } from './ConfirmDialog';
import { SPRING_SNAPPY } from './MotionPrimitives';

interface DevicesScreenProps {
  devices: AgentDevice[];
  onBack: () => void;
  onOpenDevice: (deviceId: string) => void;
  onAddDevice: (name: string, os: DeviceOs) => void;
  onNotify: (msg: string) => void;
}

export function DevicesScreen({
  devices,
  onBack,
  onOpenDevice,
  onAddDevice,
  onNotify,
}: DevicesScreenProps) {
  const [addOpen, setAddOpen] = useState(false);
  const [deviceName, setDeviceName] = useState('');
  const [selectedOs, setSelectedOs] = useState<DeviceOs>('linux');

  const sorted = useMemo(
    () => [...devices].sort((a, b) => Number(b.online) - Number(a.online)),
    [devices],
  );
  const alertsByDevice = useMemo(() => {
    const map = new Map<string, string>();
    for (const alert of getDeviceAlerts(devices)) {
      if (!map.has(alert.deviceId)) map.set(alert.deviceId, alert.message);
    }
    return map;
  }, [devices]);

  const pairCommand = `uvx anywhere-cli pair --server https://34-180-83-53.sslip.io --name "${deviceName.trim() || 'my-workstation'}"`;

  return (
    <div className="relative flex flex-col h-full bg-transparent text-[var(--aa-ink)]">
      <header className="shrink-0 aa-pt-safe flex items-center gap-2 min-h-[54px] px-3 border-b border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
        <button
          type="button"
          onClick={onBack}
          aria-label="返回首页"
          className="flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
        >
          <ChevronLeft className="w-5 h-5" />
        </button>
        <h1 className="text-[15.5px] font-semibold tracking-[-0.015em] text-[var(--aa-ink)]">
          设备
        </h1>
      </header>

      <main className="flex-1 overflow-y-auto aa-scroll px-4 py-4 space-y-3 aa-pb-safe">
        {/* Add New Device Row */}
        <motion.button
          type="button"
          whileTap={{ scale: 0.985 }}
          onClick={() => {
            setDeviceName('');
            setSelectedOs('linux');
            setAddOpen(true);
          }}
          className="w-full flex items-center gap-3 p-3.5 rounded-[18px] aa-surface-card hover:border-[var(--aa-border-strong)] transition-colors text-left"
        >
          <span className="flex items-center justify-center w-10 h-10 rounded-xl bg-[var(--aa-accent-soft)] border border-[var(--aa-border)] text-[var(--aa-ink)] shrink-0">
            <Plus className="w-[18px] h-[18px]" />
          </span>
          <div className="flex-1 min-w-0">
            <p className="text-[14px] font-semibold text-[var(--aa-ink)]">添加新设备</p>
            <p className="text-[12px] text-[var(--aa-muted)]">配对一台新的工作机并连接 Agent</p>
          </div>
          <ChevronRight className="w-4 h-4 text-[var(--aa-faint)] shrink-0" />
        </motion.button>

        {/* Paired Devices */}
        {sorted.length === 0 ? (
          <div className="rounded-2xl aa-surface-card p-8 text-center space-y-1.5">
            <p className="text-[14px] font-medium text-[var(--aa-ink)]">还没有已配对设备</p>
            <p className="text-[12px] text-[var(--aa-muted)]">
              点击上方“添加新设备”生成工作机配对命令。
            </p>
          </div>
        ) : (
          <div className="space-y-2.5 pt-1">
            {sorted.map((device) => {
              const count = onlineAgentCount(device);
              const alertMsg = alertsByDevice.get(device.id);
              return (
                <motion.button
                  key={device.id}
                  type="button"
                  whileTap={{ scale: 0.985 }}
                  onClick={() => onOpenDevice(device.id)}
                  className="w-full flex items-center gap-3 p-3.5 rounded-[18px] aa-surface-card hover:border-[var(--aa-border-strong)] transition-colors text-left"
                >
                  <DeviceOsIcon os={device.deviceOs} online={device.online} />
                  <div className="flex-1 min-w-0">
                    <div className="flex items-center gap-2">
                      <span
                        className={`text-[14.5px] font-semibold truncate ${
                          device.online ? 'text-[var(--aa-ink)]' : 'text-[var(--aa-muted)]'
                        }`}
                      >
                        {device.name}
                      </span>
                      <span
                        className={`inline-flex items-center gap-1 text-[11px] font-semibold whitespace-nowrap shrink-0 ${
                          device.online ? 'text-[var(--aa-signal-live)]' : 'text-[var(--aa-faint)]'
                        }`}
                      >
                        {device.online ? (
                          <CheckCircle2 className="w-3.5 h-3.5" />
                        ) : (
                          <Circle className="w-3 h-3 opacity-60" />
                        )}
                        {device.online ? '在线' : '离线'}
                      </span>
                    </div>
                    <p className="text-[12px] text-[var(--aa-muted)] truncate mt-0.5">
                      {device.online
                        ? `${count} 个 Agent 可用 · ${device.osLabel}`
                        : device.ipLabel}
                    </p>
                    {alertMsg && (
                      <p className="inline-flex items-center gap-1 text-[11.5px] font-medium text-[var(--aa-signal-warm)] mt-1">
                        <AlertTriangle className="w-3 h-3 shrink-0" />
                        <span className="truncate">{alertMsg}</span>
                      </p>
                    )}
                  </div>
                  <ChevronRight className="w-4 h-4 text-[var(--aa-faint)] shrink-0" />
                </motion.button>
              );
            })}
          </div>
        )}
      </main>

      {/* Add Device Pairing Bottom Sheet (with Escape + Backdrop Dismiss) */}
      <ModalBottomSheet open={addOpen} title="添加新设备" onClose={() => setAddOpen(false)}>
        <div className="space-y-4">
          <div className="space-y-1.5">
            <label
              htmlFor="pair-device-name"
              className="text-[12px] font-semibold text-[var(--aa-muted)]"
            >
              设备名称
            </label>
            <input
              id="pair-device-name"
              type="text"
              value={deviceName}
              onChange={(e) => setDeviceName(e.target.value)}
              placeholder="例如 amber-finch"
              className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-subtle)] border border-[var(--aa-border)] text-[14px] font-medium text-[var(--aa-ink)] focus:outline-none focus:border-[var(--aa-ink)]"
            />
          </div>

          <div className="space-y-1.5">
            <span className="text-[12px] font-semibold text-[var(--aa-muted)]">操作系统</span>
            <div className="grid grid-cols-3 gap-1 p-1 rounded-xl aa-recess">
              {(
                [
                  { id: 'linux', label: 'Linux' },
                  { id: 'macos', label: 'macOS' },
                  { id: 'windows', label: 'Windows' },
                ] as const
              ).map((item) => {
                const selected = selectedOs === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => setSelectedOs(item.id)}
                    className={`relative min-h-[40px] rounded-[8px] text-[12.5px] font-semibold transition-colors whitespace-nowrap ${
                      selected
                        ? 'text-[var(--aa-accent-ink)]'
                        : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)]'
                    }`}
                  >
                    {selected && (
                      <motion.span
                        layoutId="add-device-os-pill"
                        transition={SPRING_SNAPPY}
                        className="absolute inset-0 rounded-[8px] aa-accent-button"
                      />
                    )}
                    <span className="relative z-10">{item.label}</span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="rounded-xl bg-[var(--aa-well)] border border-[var(--aa-border)] p-3 space-y-2">
            <div className="flex items-center justify-between">
              <span className="inline-flex items-center gap-1.5 text-[11.5px] font-semibold text-[var(--aa-muted)]">
                <Terminal className="w-3.5 h-3.5 text-[var(--aa-ink)]" />
                配对启动命令
              </span>
              <button
                type="button"
                onClick={() => {
                  navigator.clipboard?.writeText(pairCommand).catch(() => {});
                  onNotify('已复制配对命令');
                }}
                className="inline-flex items-center gap-1 px-2 py-1 rounded-lg text-[11.5px] font-semibold text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)]"
              >
                <Copy className="w-3 h-3" />
                <span>复制</span>
              </button>
            </div>
            <p className="font-mono text-[11px] text-[var(--aa-ink-soft)] break-all leading-relaxed">
              {pairCommand}
            </p>
          </div>

          <motion.button
            type="button"
            whileTap={{ scale: 0.98 }}
            disabled={!deviceName.trim()}
            onClick={() => {
              onAddDevice(deviceName.trim(), selectedOs);
              setAddOpen(false);
            }}
            className="w-full h-12 rounded-2xl aa-accent-button text-[14px] font-semibold disabled:opacity-40 disabled:shadow-none"
          >
            创建并模拟上线
          </motion.button>
        </div>
      </ModalBottomSheet>
    </div>
  );
}
