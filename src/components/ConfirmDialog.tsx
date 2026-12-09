import React, { useEffect } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import { AlertTriangle, X } from 'lucide-react';
import { SPRING_SHEET, SPRING_SNAPPY } from './MotionPrimitives';

export function useEscapeKey(active: boolean, onEscape: () => void) {
  useEffect(() => {
    if (!active) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onEscape();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [active, onEscape]);
}

export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel = '确认',
  cancelLabel = '取消',
  danger = false,
  onConfirm,
  onCancel,
}: {
  open: boolean;
  title: string;
  description: string;
  confirmLabel?: string;
  cancelLabel?: string;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  useEscapeKey(open, onCancel);

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          role="dialog"
          aria-modal="true"
          aria-label={title}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16 }}
          className="absolute inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-[2px] p-5"
          onClick={onCancel}
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 6 }}
            transition={SPRING_SNAPPY}
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-[320px] rounded-2xl bg-[var(--aa-surface-elevated)] border border-[var(--aa-border-strong)] p-5 space-y-4 shadow-2xl"
          >
            <div className="flex items-start gap-3">
              {danger && (
                <span className="flex items-center justify-center w-9 h-9 rounded-xl bg-[var(--aa-signal-danger-soft)] text-[var(--aa-signal-danger)] shrink-0 mt-0.5">
                  <AlertTriangle className="w-4 h-4" />
                </span>
              )}
              <div className="space-y-1 min-w-0">
                <h3 className="text-[15px] font-semibold text-[var(--aa-ink)] leading-snug">
                  {title}
                </h3>
                <p className="text-[12.5px] text-[var(--aa-muted)] leading-relaxed">
                  {description}
                </p>
              </div>
            </div>

            <div className="flex items-center justify-end gap-2 pt-1">
              <button
                type="button"
                onClick={onCancel}
                className="px-4 min-h-[44px] rounded-xl text-[13px] font-medium text-[var(--aa-ink-soft)] hover:bg-[var(--aa-subtle)] transition-colors whitespace-nowrap"
              >
                {cancelLabel}
              </button>
              <button
                type="button"
                onClick={onConfirm}
                className={`px-4 min-h-[44px] rounded-xl text-[13px] font-semibold transition-colors whitespace-nowrap ${
                  danger
                    ? 'bg-[var(--aa-signal-danger)] text-white hover:opacity-90'
                    : 'aa-accent-button'
                }`}
              >
                {confirmLabel}
              </button>
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

export function ModalBottomSheet({
  open,
  title,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}) {
  useEscapeKey(open, onClose);

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          role="dialog"
          aria-modal="true"
          aria-label={title}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16 }}
          className="absolute inset-0 z-40 flex flex-col justify-end bg-black/48 backdrop-blur-[2px]"
        >
          <button
            type="button"
            aria-label="关闭面板"
            onClick={onClose}
            className="flex-1 w-full cursor-default"
          />
          <motion.div
            initial={{ y: '100%' }}
            animate={{ y: 0 }}
            exit={{ y: '100%' }}
            transition={SPRING_SHEET}
            className="rounded-t-[24px] bg-[var(--aa-surface-elevated)] border-t border-[var(--aa-border-strong)] p-4 pb-6 aa-pb-safe space-y-3 shadow-2xl max-h-[82%] flex flex-col"
          >
            <div className="w-9 h-1 rounded-full bg-[var(--aa-border-strong)] mx-auto shrink-0" />
            <div className="flex items-center justify-between gap-2 px-1 shrink-0">
              <h3 className="text-[14.5px] font-semibold text-[var(--aa-ink)] truncate">{title}</h3>
              <button
                type="button"
                onClick={onClose}
                aria-label="关闭"
                className="flex items-center justify-center w-11 h-11 -mr-2 rounded-full text-[var(--aa-muted)] hover:bg-[var(--aa-subtle)] transition-colors"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <div className="overflow-y-auto aa-scroll">{children}</div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
