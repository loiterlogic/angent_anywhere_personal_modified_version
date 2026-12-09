import React from 'react';
import {
  BatteryFull,
  Moon,
  RotateCcw,
  Signal,
  Sun,
  Wifi,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import type { AppearanceMode, AppScreen, VisualStyleMode } from '../model/types';
import { BrandMark } from './AgentGlyph';
import { SPRING_SNAPPY } from './MotionPrimitives';

export interface ToastNotice {
  id: number;
  message: string;
  undoLabel?: string;
  onUndo?: () => void;
}

interface StudioShellProps {
  screen: AppScreen;
  profileOpen: boolean;
  appearance: AppearanceMode;
  effectiveDark: boolean;
  visualStyle: VisualStyleMode;
  clockLabel: string;
  toast: ToastNotice | null;
  onDismissToast: () => void;
  onAppearanceChange: (mode: AppearanceMode) => void;
  onVisualStyleChange: (style: VisualStyleMode) => void;
  onJumpHome: () => void;
  onJumpSession: () => void;
  onJumpDevice: () => void;
  onJumpNewSession: () => void;
  onJumpProfile: () => void;
  onResetDemo: () => void;
  children: React.ReactNode;
}

type NavKey = 'home' | 'session' | 'device' | 'profile';

export function StudioShell({
  screen,
  profileOpen,
  effectiveDark,
  clockLabel,
  toast,
  onDismissToast,
  onAppearanceChange,
  onJumpHome,
  onJumpSession,
  onJumpDevice,
  onJumpProfile,
  onResetDemo,
  children,
}: StudioShellProps) {
  const activeNav: NavKey = profileOpen
    ? 'profile'
    : screen.type === 'session'
      ? 'session'
      : screen.type === 'devices' || screen.type === 'deviceDetail'
        ? 'device'
        : 'home';

  const navItems: Array<{ id: NavKey; label: string; onClick: () => void }> = [
    { id: 'home', label: '首页', onClick: onJumpHome },
    { id: 'session', label: '会话', onClick: onJumpSession },
    { id: 'device', label: '设备', onClick: onJumpDevice },
    { id: 'profile', label: '设置', onClick: onJumpProfile },
  ];

  return (
    <div className="h-dvh w-full overflow-hidden bg-[var(--aa-studio-bg)] text-[var(--aa-ink)] flex flex-col transition-colors duration-300">
      {/* Whisper-quiet Desktop Gallery Top Bar */}
      <header className="hidden lg:flex shrink-0 items-center justify-between gap-8 h-14 px-8 border-b border-[var(--aa-border)]/70">
        <div className="flex items-center gap-2.5 shrink-0">
          <BrandMark className="w-4 h-4 text-[var(--aa-ink)]" />
          <span className="text-[13px] font-semibold tracking-[-0.01em] text-[var(--aa-ink)] whitespace-nowrap">
            Agents Anywhere
          </span>
        </div>

        <nav
          aria-label="预览页面直达"
          className="flex items-center gap-1 p-1 rounded-full bg-[var(--aa-surface)] border border-[var(--aa-border)]"
        >
          {navItems.map((item) => {
            const active = activeNav === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={item.onClick}
                className={`relative px-4 h-7 rounded-full text-[12px] font-medium transition-colors whitespace-nowrap shrink-0 ${
                  active
                    ? 'text-[var(--aa-accent-ink)]'
                    : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)]'
                }`}
              >
                {active && (
                  <motion.span
                    layoutId="gallery-nav-pill"
                    transition={SPRING_SNAPPY}
                    className="absolute inset-0 rounded-full bg-[var(--aa-accent)]"
                  />
                )}
                <span className="relative z-10">{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={() => onAppearanceChange(effectiveDark ? 'light' : 'dark')}
            aria-label={effectiveDark ? '切换至浅色模式' : '切换至深色模式'}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-[var(--aa-surface)] border border-[var(--aa-border)] text-[12px] font-medium text-[var(--aa-ink-soft)] hover:text-[var(--aa-ink)] transition-colors whitespace-nowrap"
          >
            {effectiveDark ? <Sun className="w-3.5 h-3.5" /> : <Moon className="w-3.5 h-3.5" />}
            <span>{effectiveDark ? '浅色' : '深色'}</span>
          </button>
          <button
            type="button"
            onClick={onResetDemo}
            aria-label="重置演示数据"
            title="重置演示数据"
            className="flex items-center justify-center w-8 h-8 rounded-full bg-[var(--aa-surface)] border border-[var(--aa-border)] text-[var(--aa-muted)] hover:text-[var(--aa-ink)] transition-colors"
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </button>
        </div>
      </header>

      {/* Main Centered Gallery Stage */}
      <div className="flex-1 min-h-0 w-full flex items-center justify-center lg:py-6 overflow-hidden">
        <div className="relative h-full w-full lg:h-auto lg:w-auto flex items-center justify-center">
          {/* Minimalist Matte Handset Frame */}
          <div
            data-testid="android-device-frame"
            className="relative flex flex-col h-full w-full lg:w-[392px] lg:h-[min(812px,calc(100vh-92px))] lg:rounded-[48px] lg:p-[9px] lg:bg-[#111114] lg:ring-1 lg:ring-white/12 lg:shadow-[0_32px_90px_-24px_rgba(0,0,0,0.52)]"
          >
            {/* Display Viewport */}
            <div className="relative flex flex-col flex-1 h-full w-full lg:rounded-[39px] overflow-hidden bg-[var(--aa-canvas)] transition-colors duration-250">
              {/* Android Status Bar (desktop frame only, live clock synced with timeline) */}
              <div className="hidden lg:flex shrink-0 items-center justify-between h-9 px-7 bg-[var(--aa-canvas)] text-[var(--aa-ink)] select-none z-10">
                <span className="text-[11.5px] font-semibold font-mono tabular-nums opacity-85">
                  {clockLabel}
                </span>
                <span
                  aria-hidden="true"
                  className="w-2.5 h-2.5 rounded-full bg-[#09090b] ring-1 ring-white/10"
                />
                <div className="flex items-center gap-1.5 opacity-75">
                  <Signal className="w-3 h-3" strokeWidth={2.2} />
                  <Wifi className="w-3 h-3" strokeWidth={2.2} />
                  <BatteryFull className="w-3.5 h-3.5" strokeWidth={2} />
                </div>
              </div>

              {/* Live App Content */}
              <div className="relative flex-1 min-h-0 overflow-hidden">
                {children}
                <AnimatePresence>
                  {toast && (
                    <PhoneToast
                      key={toast.id}
                      toast={toast}
                      onDismiss={onDismissToast}
                    />
                  )}
                </AnimatePresence>
              </div>

              {/* Android Gesture Bar (desktop frame only) */}
              <div className="hidden lg:flex shrink-0 items-center justify-center h-5 bg-[var(--aa-canvas)]">
                <span
                  aria-hidden="true"
                  className="w-24 h-[3px] rounded-full bg-[var(--aa-ink)]/18"
                />
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function PhoneToast({
  toast,
  onDismiss,
}: {
  toast: ToastNotice;
  onDismiss: () => void;
}) {
  return (
    <motion.div
      role="status"
      aria-live="polite"
      initial={{ opacity: 0, y: -10, scale: 0.96 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: -8, scale: 0.96 }}
      transition={SPRING_SNAPPY}
      className="absolute top-[62px] left-1/2 -translate-x-1/2 z-50 flex items-center gap-2.5 pl-4 pr-3 py-2 rounded-full bg-[var(--aa-ink)] text-[var(--aa-canvas)] text-[12px] font-medium shadow-lg whitespace-nowrap max-w-[90%]"
    >
      <span className="truncate">{toast.message}</span>
      {toast.onUndo && (
        <button
          type="button"
          onClick={() => {
            toast.onUndo?.();
            onDismiss();
          }}
          className="px-2 py-0.5 rounded-full bg-[var(--aa-canvas)]/18 hover:bg-[var(--aa-canvas)]/28 text-[var(--aa-canvas)] text-[11.5px] font-semibold transition-colors shrink-0"
        >
          {toast.undoLabel ?? '撤销'}
        </button>
      )}
    </motion.div>
  );
}
