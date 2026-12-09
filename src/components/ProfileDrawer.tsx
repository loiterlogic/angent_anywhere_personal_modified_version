import React, { useState } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import {
  Archive,
  Bell,
  ChevronLeft,
  ChevronRight,
  Moon,
  RotateCcw,
  Server,
  Sun,
  UserRound,
  X,
} from 'lucide-react';
import type { AgentSession, AppearanceMode, UserProfile } from '../model/types';
import { RuntimeBadgeIcon } from './AgentGlyph';
import { useEscapeKey } from './ConfirmDialog';
import { SPRING_SHEET, SPRING_SNAPPY } from './MotionPrimitives';

interface ProfileDrawerProps {
  open: boolean;
  profile: UserProfile;
  appearance: AppearanceMode;
  effectiveDark: boolean;
  archivedCount: number;
  onClose: () => void;
  onAppearanceChange: (mode: AppearanceMode) => void;
  onNotificationsChange: (enabled: boolean) => void;
  onUpdateDisplayName: (name: string) => void;
  onOpenArchived: () => void;
}

export function ProfileDrawer({
  open,
  profile,
  appearance,
  effectiveDark,
  archivedCount,
  onClose,
  onAppearanceChange,
  onNotificationsChange,
  onUpdateDisplayName,
  onOpenArchived,
}: ProfileDrawerProps) {
  const [accountView, setAccountView] = useState(false);
  const [nameDraft, setNameDraft] = useState(profile.displayName);

  useEscapeKey(open, () => {
    if (accountView) {
      setAccountView(false);
    } else {
      onClose();
    }
  });

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          role="dialog"
          aria-modal="true"
          aria-label="个人设置"
          initial={{ x: '-100%' }}
          animate={{ x: 0 }}
          exit={{ x: '-100%' }}
          transition={SPRING_SHEET}
          className="absolute inset-0 z-40 flex flex-col bg-[var(--aa-canvas)] text-[var(--aa-ink)] shadow-2xl"
        >
          <header className="shrink-0 aa-pt-safe flex items-center justify-between min-h-[54px] px-2.5 border-b border-[var(--aa-border)]/80 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
            <div className="flex items-center gap-1">
              {accountView && (
                <button
                  type="button"
                  onClick={() => setAccountView(false)}
                  aria-label="返回设置"
                  className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-subtle)]"
                >
                  <ChevronLeft className="w-5 h-5" />
                </button>
              )}
              <h2 className="text-[15.5px] font-semibold pl-2">
                {accountView ? '账号信息' : '设置'}
              </h2>
            </div>
            <button
              type="button"
              onClick={() => {
                setAccountView(false);
                onClose();
              }}
              aria-label="关闭设置"
              className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-subtle)]"
            >
              <X className="w-5 h-5" />
            </button>
          </header>

          <main className="flex-1 overflow-y-auto aa-scroll p-4 space-y-4 aa-pb-safe">
            {accountView ? (
              <div className="space-y-4">
                <div className="rounded-2xl aa-surface-card p-4 space-y-3.5">
                  <div className="space-y-1.5">
                    <label
                      htmlFor="profile-display-name"
                      className="text-[12px] font-semibold text-[var(--aa-muted)]"
                    >
                      昵称
                    </label>
                    <input
                      id="profile-display-name"
                      type="text"
                      value={nameDraft}
                      onChange={(e) => setNameDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' && nameDraft.trim()) {
                          onUpdateDisplayName(nameDraft.trim());
                          setAccountView(false);
                        }
                      }}
                      className="w-full h-11 px-3.5 rounded-xl bg-[var(--aa-subtle)] border border-[var(--aa-border)] text-[14px] font-medium focus:outline-none focus:border-[var(--aa-ink)]"
                    />
                  </div>
                  <div className="pt-1 space-y-1">
                    <p className="text-[12px] font-semibold text-[var(--aa-muted)]">管理员邮箱</p>
                    <p className="text-[13.5px] font-mono text-[var(--aa-ink-soft)]">
                      {profile.email}
                    </p>
                  </div>
                  <div className="pt-1 space-y-1">
                    <p className="text-[12px] font-semibold text-[var(--aa-muted)]">自建服务器</p>
                    <p className="text-[12px] font-mono text-[var(--aa-muted)] break-all">
                      {profile.serverUrl}
                    </p>
                  </div>
                  <motion.button
                    type="button"
                    whileTap={{ scale: 0.98 }}
                    disabled={!nameDraft.trim()}
                    onClick={() => {
                      onUpdateDisplayName(nameDraft.trim());
                      setAccountView(false);
                    }}
                    className="w-full h-11 rounded-xl aa-accent-button text-[13.5px] font-semibold disabled:opacity-40"
                  >
                    保存资料
                  </motion.button>
                </div>
              </div>
            ) : (
              <>
                {/* Identity Card */}
                <button
                  type="button"
                  onClick={() => {
                    setNameDraft(profile.displayName);
                    setAccountView(true);
                  }}
                  className="w-full flex items-center gap-3.5 p-4 rounded-2xl aa-surface-card text-left hover:border-[var(--aa-border-strong)] transition-colors"
                >
                  <span className="flex items-center justify-center w-11 h-11 rounded-full bg-[var(--aa-accent-soft)] border border-[var(--aa-border-strong)] text-[var(--aa-ink)] font-semibold text-[15px] shrink-0">
                    {profile.displayName.slice(0, 1).toUpperCase()}
                  </span>
                  <div className="flex-1 min-w-0">
                    <p className="text-[15px] font-semibold text-[var(--aa-ink)] truncate">
                      {profile.displayName}
                    </p>
                    <p className="text-[12px] text-[var(--aa-muted)] truncate mt-0.5">
                      {profile.email} · 自托管服务器
                    </p>
                  </div>
                  <ChevronRight className="w-4 h-4 text-[var(--aa-faint)] shrink-0" />
                </button>

                {/* Server Info */}
                <div className="rounded-2xl aa-surface-card px-4 py-3.5 flex items-center gap-3">
                  <Server className="w-4 h-4 text-[var(--aa-signal-live)] shrink-0" />
                  <div className="min-w-0 flex-1">
                    <p className="text-[11.5px] font-semibold text-[var(--aa-muted)]">
                      当前连接实例
                    </p>
                    <p className="text-[12.5px] font-mono text-[var(--aa-ink)] truncate mt-0.5">
                      {profile.serverUrl}
                    </p>
                  </div>
                </div>

                {/* Appearance Selector */}
                <div className="rounded-2xl aa-surface-card p-4 space-y-3">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5">
                      {effectiveDark ? (
                        <Moon className="w-4 h-4 text-[var(--aa-ink)]" />
                      ) : (
                        <Sun className="w-4 h-4 text-[var(--aa-ink)]" />
                      )}
                      <span className="text-[13.5px] font-semibold text-[var(--aa-ink)]">
                        外观主题
                      </span>
                    </div>
                    {appearance === 'system' && (
                      <span className="text-[11.5px] text-[var(--aa-muted)]">
                        当前：{effectiveDark ? '深色' : '浅色'}
                      </span>
                    )}
                  </div>
                  <div className="grid grid-cols-3 gap-1 p-1 rounded-xl aa-recess">
                    {(
                      [
                        { id: 'light', label: '浅色' },
                        { id: 'dark', label: '深色' },
                        { id: 'system', label: '跟随系统' },
                      ] as const
                    ).map((item) => {
                      const selected = appearance === item.id;
                      return (
                        <button
                          key={item.id}
                          type="button"
                          onClick={() => onAppearanceChange(item.id)}
                          className={`relative min-h-[40px] rounded-[8px] text-[12.5px] font-semibold transition-colors whitespace-nowrap ${
                            selected
                              ? 'text-[var(--aa-accent-ink)]'
                              : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)]'
                          }`}
                        >
                          {selected && (
                            <motion.span
                              layoutId="profile-appearance-pill"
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

                {/* Session Notifications */}
                <div className="rounded-2xl aa-surface-card p-4 flex items-center justify-between gap-3">
                  <div className="flex items-start gap-3 min-w-0">
                    <Bell className="w-4 h-4 text-[var(--aa-ink)] mt-0.5 shrink-0" />
                    <div className="min-w-0">
                      <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">会话通知</p>
                      <p className="text-[12px] text-[var(--aa-muted)] mt-0.5 leading-snug">
                        会话正常结束、出错或等待批准时推送系统通知
                      </p>
                    </div>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={profile.notificationsEnabled}
                    aria-label="切换会话通知"
                    onClick={() => onNotificationsChange(!profile.notificationsEnabled)}
                    className={`relative inline-flex items-center w-11 h-6 rounded-full p-[3px] transition-colors shrink-0 ${
                      profile.notificationsEnabled
                        ? 'justify-end bg-[var(--aa-signal-live)]'
                        : 'justify-start bg-[var(--aa-subtle)] border border-[var(--aa-border-strong)]'
                    }`}
                  >
                    <motion.span
                      layout
                      transition={SPRING_SNAPPY}
                      className={`inline-block w-[18px] h-[18px] rounded-full shadow-[0_1px_3px_rgba(0,0,0,0.32)] ${
                        profile.notificationsEnabled ? 'bg-white' : 'bg-[var(--aa-muted)]'
                      }`}
                    />
                  </button>
                </div>

                {/* Archived Sessions Entry */}
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onOpenArchived();
                  }}
                  className="w-full flex items-center justify-between gap-3 p-4 rounded-2xl aa-surface-card hover:border-[var(--aa-border-strong)] transition-colors"
                >
                  <div className="flex items-center gap-3">
                    <Archive className="w-4 h-4 text-[var(--aa-muted)]" />
                    <span className="text-[13.5px] font-semibold text-[var(--aa-ink)]">
                      已归档会话
                    </span>
                  </div>
                  <div className="flex items-center gap-1.5 text-[12px] font-mono tabular-nums text-[var(--aa-faint)]">
                    <span>{archivedCount}</span>
                    <ChevronRight className="w-4 h-4" />
                  </div>
                </button>

                <div className="px-2 pt-2 flex items-center gap-2 text-[11.5px] text-[var(--aa-faint)]">
                  <UserRound className="w-3.5 h-3.5" />
                  <span>个人自托管版 · 简体中文界面</span>
                </div>
              </>
            )}
          </main>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

export function ArchivedSessionsScreen({
  sessions,
  onBack,
  onOpenSession,
  onRestoreSession,
}: {
  sessions: AgentSession[];
  onBack: () => void;
  onOpenSession: (sessionId: string) => void;
  onRestoreSession: (sessionId: string) => void;
}) {
  const archived = sessions.filter((s) => s.archived);

  return (
    <div className="flex flex-col h-full bg-transparent text-[var(--aa-ink)]">
      <header className="shrink-0 aa-pt-safe flex items-center gap-2 min-h-[54px] px-2.5 border-b border-[var(--aa-border)]/80 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
        <button
          type="button"
          onClick={onBack}
          aria-label="返回"
          className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-subtle)]"
        >
          <ChevronLeft className="w-5 h-5" />
        </button>
        <h1 className="text-[15.5px] font-semibold">已归档会话</h1>
      </header>

      <main className="flex-1 overflow-y-auto aa-scroll p-4 space-y-2.5 aa-pb-safe">
        {archived.length === 0 ? (
          <div className="rounded-2xl aa-surface-card p-8 text-center">
            <p className="text-[13.5px] font-medium text-[var(--aa-muted)]">还没有已归档会话。</p>
          </div>
        ) : (
          archived.map((s) => (
            <div
              key={s.id}
              className="flex items-center gap-2 p-3 rounded-[18px] aa-surface-card"
            >
              <button
                type="button"
                onClick={() => onOpenSession(s.id)}
                className="flex-1 flex items-center gap-3 min-w-0 text-left"
              >
                <RuntimeBadgeIcon runtime={s.runtime} size={16} />
                <div className="min-w-0">
                  <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                    {s.title}
                  </p>
                  <p className="text-[11.5px] font-mono tabular-nums text-[var(--aa-faint)]">
                    {s.runtimeLabel} · {s.updatedAtLabel}
                  </p>
                </div>
              </button>
              <button
                type="button"
                onClick={() => onRestoreSession(s.id)}
                aria-label={`恢复会话 ${s.title}`}
                className="inline-flex items-center gap-1 px-3 min-h-[38px] rounded-xl bg-[var(--aa-subtle)] hover:bg-[var(--aa-accent-soft)] text-[var(--aa-ink)] text-[12px] font-semibold shrink-0 transition-colors whitespace-nowrap"
              >
                <RotateCcw className="w-3.5 h-3.5" />
                <span>恢复</span>
              </button>
            </div>
          ))
        )}
      </main>
    </div>
  );
}
