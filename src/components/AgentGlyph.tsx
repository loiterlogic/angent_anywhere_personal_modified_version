import React from 'react';
import { Laptop, Monitor, Terminal } from 'lucide-react';
import type { DeviceOs, RuntimeType, SessionStatus } from '../model/types';

/**
 * Restrained architectural monogram — monochrome, hairline-clean.
 */
export function BrandMark({ className = 'w-5 h-5' }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" className={className} aria-hidden="true">
      <path
        d="M12 3.5L19.5 19.5H16.4L12 10L7.6 19.5H4.5L12 3.5Z"
        fill="currentColor"
      />
      <circle cx="12" cy="17.8" r="1.6" fill="currentColor" />
    </svg>
  );
}

/**
 * Quiet, borderless hairline glyphs for Agent runtimes — no cartoon boxes.
 */
export function RuntimeBadgeIcon({
  runtime,
  size = 16,
}: {
  runtime: RuntimeType;
  size?: number;
}) {
  const iconPx = Math.max(14, size);

  const renderVector = () => {
    switch (runtime) {
      case 'antigravity-desktop':
        return (
          <svg
            width={iconPx}
            height={iconPx}
            viewBox="0 0 20 20"
            fill="none"
            className="text-[var(--aa-ink-soft)]"
          >
            <path
              d="M10 3.2L15.8 14.6H13.2L10 8.2L6.8 14.6H4.2L10 3.2Z"
              fill="currentColor"
            />
            <path
              d="M6 16.8H14"
              stroke="currentColor"
              strokeWidth="1.4"
              strokeLinecap="round"
              opacity="0.45"
            />
          </svg>
        );
      case 'codex':
        return (
          <svg
            width={iconPx}
            height={iconPx}
            viewBox="0 0 20 20"
            fill="none"
            className="text-[var(--aa-ink-soft)]"
          >
            <path
              d="M7.2 6.2L3.6 10L7.2 13.8M12.8 6.2L16.4 10L12.8 13.8"
              stroke="currentColor"
              strokeWidth="1.6"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
            <path
              d="M11 5L9 15"
              stroke="currentColor"
              strokeWidth="1.4"
              strokeLinecap="round"
              opacity="0.55"
            />
          </svg>
        );
      case 'claude':
        return (
          <svg
            width={iconPx}
            height={iconPx}
            viewBox="0 0 20 20"
            fill="none"
            className="text-[var(--aa-ink-soft)]"
          >
            <path
              d="M10 3.5V16.5M3.5 10H16.5M5.4 5.4L14.6 14.6M14.6 5.4L5.4 14.6"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
            />
          </svg>
        );
      case 'dsh':
        return (
          <svg
            width={iconPx}
            height={iconPx}
            viewBox="0 0 20 20"
            fill="none"
            className="text-[var(--aa-ink-soft)]"
          >
            <path
              d="M4.5 6.5L8.5 10L4.5 13.5"
              stroke="currentColor"
              strokeWidth="1.65"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
            <path
              d="M10.5 13.5H15.5"
              stroke="currentColor"
              strokeWidth="1.65"
              strokeLinecap="round"
              opacity="0.55"
            />
          </svg>
        );
    }
  };

  return (
    <span
      className="inline-flex items-center justify-center shrink-0"
      style={{ width: iconPx + 4, height: iconPx + 4 }}
      aria-hidden="true"
    >
      {renderVector()}
    </span>
  );
}

export function DeviceOsIcon({
  os,
  online,
}: {
  os: DeviceOs;
  online: boolean;
}) {
  return (
    <span
      className={`inline-flex items-center justify-center w-9 h-9 rounded-lg shrink-0 transition-colors ${
        online
          ? 'bg-[var(--aa-subtle)] text-[var(--aa-ink)]'
          : 'bg-[var(--aa-subtle)]/50 text-[var(--aa-faint)]'
      }`}
      aria-hidden="true"
    >
      {os === 'macos' ? (
        <Laptop className="w-[17px] h-[17px]" strokeWidth={1.65} />
      ) : os === 'linux' ? (
        <Terminal className="w-[17px] h-[17px]" strokeWidth={1.65} />
      ) : (
        <Monitor className="w-[17px] h-[17px]" strokeWidth={1.65} />
      )}
    </span>
  );
}

export function SessionStatusLabel({ status }: { status: SessionStatus }) {
  if (status === 'idle') return null;

  const map: Record<
    Exclude<SessionStatus, 'idle'>,
    { text: string; dot: string; textClass: string }
  > = {
    waiting_approval: {
      text: '待批准',
      dot: 'bg-[var(--aa-signal-warm)]',
      textClass: 'text-[var(--aa-signal-warm)]',
    },
    running: {
      text: '运行中',
      dot: 'bg-[var(--aa-signal-live)]',
      textClass: 'text-[var(--aa-muted)]',
    },
    unread: {
      text: '未读',
      dot: 'bg-[var(--aa-ink)]',
      textClass: 'text-[var(--aa-ink)]',
    },
    error: {
      text: '出错',
      dot: 'bg-[var(--aa-signal-danger)]',
      textClass: 'text-[var(--aa-signal-danger)]',
    },
  };

  const info = map[status];
  return (
    <span
      className={`inline-flex items-center gap-1.5 text-[11px] font-medium tracking-tight whitespace-nowrap shrink-0 ${info.textClass}`}
    >
      <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${info.dot}`} aria-hidden="true" />
      <span>{info.text}</span>
    </span>
  );
}

export function runtimeDisplayName(runtime: RuntimeType): string {
  switch (runtime) {
    case 'antigravity-desktop':
      return 'Antigravity';
    case 'codex':
      return 'Codex';
    case 'claude':
      return 'Claude Code';
    case 'dsh':
      return 'DSH';
  }
}
