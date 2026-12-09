import React from 'react';
import type { ToastNotice } from './types';

/**
 * Phone shell. The prototype's desktop gallery frame, fake status bar and
 * gesture bar are AI-Studio demo chrome, not part of the mobile app — the app
 * is a full-screen phone surface, so the shell is just a full-bleed container
 * that hosts the screen and the top toast.
 */
export interface StudioShellProps {
  toast: ToastNotice | null;
  onDismissToast: () => void;
  children: React.ReactNode;
}

export function StudioShell({ toast, onDismissToast, children }: StudioShellProps) {
  return (
    <div className="relative h-dvh w-full overflow-hidden bg-[var(--aa-canvas)] text-[var(--aa-ink)]">
      <div className="relative flex-1 min-h-0 h-full overflow-hidden">
        {children}
        <PhoneToast toast={toast} onDismiss={onDismissToast} />
      </div>
    </div>
  );
}

function PhoneToast({
  toast,
  onDismiss,
}: {
  toast: ToastNotice | null;
  onDismiss: () => void;
}) {
  if (!toast) return null;
  return (
    <div
      role="status"
      aria-live="polite"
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
    </div>
  );
}
