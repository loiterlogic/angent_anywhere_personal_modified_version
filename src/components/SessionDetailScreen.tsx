import React, { useEffect, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import {
  ArrowUp,
  AtSign,
  Camera,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Copy,
  Cpu,
  FileCode2,
  FolderOpen,
  Image as ImageIcon,
  Paperclip,
  Plus,
  ShieldAlert,
  Sparkles,
  Square,
  Terminal,
  X,
} from 'lucide-react';
import { formatFileSize, getModelDisplay, getPermissionDisplay } from '../model/appLogic';
import { MODEL_CATALOG, PERMISSION_CATALOG, SAMPLE_PROJECT_FILES } from '../model/seedData';
import type {
  AgentProject,
  AgentSession,
  RemoteFileEntry,
  TimelineApproval,
  TimelineAttachment,
  TimelineToolCall,
  VisualStyleMode,
} from '../model/types';
import { RuntimeBadgeIcon, runtimeDisplayName } from './AgentGlyph';
import { useEscapeKey } from './ConfirmDialog';
import { SPRING_ACCORDION, SPRING_SHEET, SPRING_SNAPPY } from './MotionPrimitives';

interface SessionDetailScreenProps {
  session: AgentSession;
  project?: AgentProject;
  deviceOnline: boolean;
  visualStyle: VisualStyleMode;
  onBack: () => void;
  onSendMessage: (
    sessionId: string,
    text: string,
    attachments: TimelineAttachment[],
  ) => void;
  onInterruptSession: (sessionId: string) => void;
  onResolveApproval: (
    sessionId: string,
    approvalId: string,
    resolution: Exclude<TimelineApproval['resolution'], 'pending'>,
  ) => void;
  onUpdateRuntimeSettings: (
    sessionId: string,
    patch: { modelId?: string; effortId?: string; permissionId?: string },
  ) => void;
  onNotify: (msg: string) => void;
}

export function SessionDetailScreen({
  session,
  project,
  deviceOnline,
  onBack,
  onSendMessage,
  onInterruptSession,
  onResolveApproval,
  onUpdateRuntimeSettings,
  onNotify,
}: SessionDetailScreenProps) {
  const [draft, setDraft] = useState('');
  const [pendingAttachments, setPendingAttachments] = useState<TimelineAttachment[]>([]);
  const [attachMenuOpen, setAttachMenuOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsPage, setSettingsPage] = useState<'model' | 'mode'>('model');
  const [filesOpen, setFilesOpen] = useState(false);
  const [previewFile, setPreviewFile] = useState<RemoteFileEntry | null>(null);
  const [previewAttachment, setPreviewAttachment] = useState<TimelineAttachment | null>(null);
  const [expandedThinking, setExpandedThinking] = useState<Record<string, boolean>>({});
  const [expandedTools, setExpandedTools] = useState<Record<string, boolean>>({
    'tc-1': true,
  });

  const scrollRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const { modelLabel, effortLabel } = getModelDisplay(session.modelId, session.effortId);
  const permissionLabel = getPermissionDisplay(session.permissionId);

  // Strict per-project lookup — never silently fall back to another repository!
  const projectFiles = SAMPLE_PROJECT_FILES[session.projectId] ?? [];

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight, behavior: 'smooth' });
  }, [session.timeline.length]);

  // Auto-grow single-line composer smoothly up to ~5 lines
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 120)}px`;
  }, [draft]);

  // Close overlays cleanly with Escape
  useEscapeKey(
    Boolean(previewAttachment || filesOpen || settingsOpen || attachMenuOpen),
    () => {
      if (previewAttachment) {
        setPreviewAttachment(null);
      } else if (filesOpen) {
        if (previewFile) setPreviewFile(null);
        else setFilesOpen(false);
      } else if (settingsOpen) {
        setSettingsOpen(false);
      } else if (attachMenuOpen) {
        setAttachMenuOpen(false);
      }
    },
  );

  const hasSendableInput = Boolean(draft.trim() || pendingAttachments.length > 0);
  const isStopMode = session.status === 'running' && !hasSendableInput;

  const handlePrimaryAction = () => {
    if (!deviceOnline) return;
    if (isStopMode) {
      onInterruptSession(session.id);
      return;
    }
    const trimmed = draft.trim();
    if (!trimmed && pendingAttachments.length === 0) return;
    onSendMessage(session.id, trimmed || '请查看我发送的附件', pendingAttachments);
    setDraft('');
    setPendingAttachments([]);
    setAttachMenuOpen(false);
  };

  const addMockAttachment = (kind: 'camera' | 'photo' | 'file') => {
    const entry: TimelineAttachment =
      kind === 'camera'
        ? {
            id: `att-${Date.now()}`,
            name: 'IMG_20261209_1428.jpg',
            sizeBytes: 1_840_000,
            isImage: true,
            previewText: '拍摄分辨率 3024 × 4032 · 手机端界面实拍图（已压缩上传至工作机缓存目录）',
          }
        : kind === 'photo'
          ? {
              id: `att-${Date.now()}`,
              name: 'ui_screenshot.png',
              sizeBytes: 942_000,
              isImage: true,
              previewText: '屏幕截图 1170 × 2532 · 展示当前深色模式对比度与布局细节',
            }
          : {
              id: `att-${Date.now()}`,
              name: 'crash_trace.log',
              sizeBytes: 28_400,
              isImage: false,
              previewText:
                '2026-12-09 14:21:08.412 E/BridgeClient: WS reconnect attempt #1 (86ms)\n2026-12-09 14:21:08.504 I/BridgeClient: Session resumed cleanly, offset=418',
            };
    setPendingAttachments((prev) => [...prev, entry]);
    setAttachMenuOpen(false);
  };

  const citeFileToComposer = (file: RemoteFileEntry) => {
    const mention = `@${file.name}`;
    setDraft((prev) => (prev.trim() ? `${prev.trimEnd()} ${mention} ` : `${mention} `));
    setFilesOpen(false);
    setPreviewFile(null);
    onNotify(`已引用 ${file.name} 到输入框`);
    window.setTimeout(() => textareaRef.current?.focus(), 120);
  };

  const currentModel = MODEL_CATALOG.find((m) => m.id === session.modelId) ?? MODEL_CATALOG[0];

  return (
    <div className="relative flex flex-col h-full bg-transparent text-[var(--aa-ink)]">
      {/* Compact Frosted Session Top Bar */}
      <header className="shrink-0 aa-pt-safe flex items-center gap-1.5 min-h-[54px] px-2.5 border-b border-[var(--aa-border)]/70 bg-[var(--aa-canvas)]/82 backdrop-blur-xl">
        <button
          type="button"
          onClick={onBack}
          aria-label="返回上一页"
          className="flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors shrink-0"
        >
          <ChevronLeft className="w-5 h-5" />
        </button>

        <div className="flex-1 min-w-0">
          <h1 className="text-[14.5px] font-semibold tracking-[-0.015em] text-[var(--aa-ink)] truncate">
            {session.title}
          </h1>
          <p className="text-[11.5px] text-[var(--aa-muted)] truncate">
            {project?.name ?? '工作区'} · {runtimeDisplayName(session.runtime)}
            {session.status === 'running' ? ' · 运行中' : ''}
            {!deviceOnline ? ' · 设备离线' : ''}
          </p>
        </div>

        <button
          type="button"
          onClick={() => {
            setPreviewFile(null);
            setFilesOpen(true);
          }}
          aria-label="浏览项目文件"
          className="flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-ink-soft)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors shrink-0"
        >
          <FolderOpen className="w-[18px] h-[18px]" strokeWidth={1.8} />
        </button>
      </header>

      {/* Scrollable Timeline */}
      <div ref={scrollRef} className="flex-1 overflow-y-auto aa-scroll px-4 py-4 space-y-5">
        {session.timeline.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center px-6 py-12 space-y-3">
            <RuntimeBadgeIcon runtime={session.runtime} size={28} />
            <p className="text-[15px] font-semibold text-[var(--aa-ink)]">接下来要做什么？</p>
            <p className="text-[12.5px] text-[var(--aa-muted)] leading-relaxed">
              会话已就绪，输入指令后会直接发往工作机上的 {session.runtimeLabel} 执行。
            </p>
          </div>
        ) : (
          session.timeline.map((item) =>
            item.role === 'user' ? (
              <motion.div
                key={item.id}
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                transition={SPRING_ACCORDION}
                className="flex flex-col items-end space-y-1.5"
              >
                {item.attachments && item.attachments.length > 0 && (
                  <div className="flex flex-wrap justify-end gap-1.5">
                    {item.attachments.map((att) => (
                      <button
                        key={att.id}
                        type="button"
                        onClick={() => setPreviewAttachment(att)}
                        aria-label={`预览附件 ${att.name}`}
                        className="inline-flex items-center gap-1.5 px-2.5 min-h-[32px] rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border)] hover:border-[var(--aa-border-strong)] text-[11.5px] font-medium text-[var(--aa-ink-soft)] transition-colors"
                      >
                        {att.isImage ? (
                          <ImageIcon className="w-3.5 h-3.5 text-[var(--aa-muted)]" />
                        ) : (
                          <Paperclip className="w-3.5 h-3.5 text-[var(--aa-muted)]" />
                        )}
                        <span className="max-w-[150px] truncate">{att.name}</span>
                      </button>
                    ))}
                  </div>
                )}
                <div className="max-w-[85%] px-4 py-2.5 text-[14px] leading-relaxed font-normal rounded-[20px] rounded-tr-md bg-[var(--aa-surface-elevated)] text-[var(--aa-ink)] border border-[var(--aa-border-strong)]">
                  {item.content}
                </div>
                <span className="text-[11px] font-mono tabular-nums text-[var(--aa-faint)] pr-1">
                  {item.timestampLabel}
                </span>
              </motion.div>
            ) : (
              <motion.div
                key={item.id}
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                transition={SPRING_ACCORDION}
                className="space-y-2.5"
              >
                {/* Assistant Meta Header */}
                <div className="flex items-center gap-2">
                  <RuntimeBadgeIcon runtime={session.runtime} size={13} />
                  <span className="text-[12.5px] font-semibold text-[var(--aa-ink)]">
                    {runtimeDisplayName(session.runtime)}
                  </span>
                  <span className="text-[11px] font-mono tabular-nums text-[var(--aa-faint)]">
                    {item.timestampLabel}
                  </span>
                  {item.interrupted && (
                    <span className="text-[11px] font-medium text-[var(--aa-signal-warm)]">
                      · 已中断
                    </span>
                  )}
                </div>

                {/* Collapsible Thinking Step */}
                {item.thinkingSummary && (
                  <div className="rounded-2xl aa-surface-card overflow-hidden">
                    <button
                      type="button"
                      onClick={() =>
                        setExpandedThinking((prev) => ({
                          ...prev,
                          [item.id]: !prev[item.id],
                        }))
                      }
                      aria-expanded={Boolean(expandedThinking[item.id])}
                      className="w-full flex items-center justify-between gap-2 px-3.5 min-h-[42px] text-left hover:bg-[var(--aa-accent-soft)]/50 transition-colors"
                    >
                      <span className="flex items-center gap-2 text-[12px] font-medium text-[var(--aa-muted)]">
                        <Sparkles className="w-3.5 h-3.5 text-[var(--aa-ink-soft)]" />
                        <span>推理过程 · {item.thinkingDuration ?? '1.8s'}</span>
                      </span>
                      <motion.span
                        animate={{ rotate: expandedThinking[item.id] ? 180 : 0 }}
                        transition={SPRING_SNAPPY}
                        className="text-[var(--aa-faint)]"
                      >
                        <ChevronDown className="w-3.5 h-3.5" />
                      </motion.span>
                    </button>
                    <AnimatePresence initial={false}>
                      {expandedThinking[item.id] && (
                        <motion.div
                          initial={{ height: 0, opacity: 0 }}
                          animate={{ height: 'auto', opacity: 1 }}
                          exit={{ height: 0, opacity: 0 }}
                          transition={SPRING_ACCORDION}
                          className="overflow-hidden"
                        >
                          <div className="px-3.5 pb-3 pt-2 text-[12.5px] leading-relaxed text-[var(--aa-muted)] border-t border-[var(--aa-border)]">
                            {item.thinkingSummary}
                          </div>
                        </motion.div>
                      )}
                    </AnimatePresence>
                  </div>
                )}

                {/* Tool Calls & Diffs */}
                {item.toolCalls && item.toolCalls.length > 0 && (
                  <div className="space-y-2">
                    {item.toolCalls.map((tc) => (
                      <ToolCallCard
                        key={tc.id}
                        tool={tc}
                        expanded={Boolean(expandedTools[tc.id])}
                        onToggle={() =>
                          setExpandedTools((prev) => ({
                            ...prev,
                            [tc.id]: !prev[tc.id],
                          }))
                        }
                        onCopy={(text, label) => {
                          navigator.clipboard?.writeText(text).catch(() => {});
                          onNotify(`已复制${label}`);
                        }}
                      />
                    ))}
                  </div>
                )}

                {/* Assistant Markdown Body */}
                <div className="text-[14px] leading-[1.65] text-[var(--aa-ink-soft)] whitespace-pre-line">
                  <FormattedReplyText text={item.content} />
                </div>

                {/* Copy Reply Action */}
                <div className="flex items-center gap-3 pt-0.5">
                  <button
                    type="button"
                    onClick={() => {
                      navigator.clipboard?.writeText(item.content).catch(() => {});
                      onNotify('已复制回复内容');
                    }}
                    className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--aa-faint)] hover:text-[var(--aa-ink)] transition-colors py-1"
                  >
                    <Copy className="w-3.5 h-3.5" />
                    <span>复制回复</span>
                  </button>
                </div>

                {/* High-Signal Approval Card */}
                {item.approval && (
                  <ApprovalCard
                    approval={item.approval}
                    onResolve={(res) => onResolveApproval(session.id, item.approval!.id, res)}
                    onCopyCommand={(cmd) => {
                      navigator.clipboard?.writeText(cmd).catch(() => {});
                      onNotify('已复制待审批命令');
                    }}
                  />
                )}
              </motion.div>
            ),
          )
        )}

        {/* Live Running Indicator */}
        {session.status === 'running' && (
          <div className="flex items-center gap-2 text-[12px] text-[var(--aa-muted)] pt-1">
            <span
              className="w-2 h-2 rounded-full bg-[var(--aa-signal-live)] animate-pulse"
              aria-hidden="true"
            />
            <span>{runtimeDisplayName(session.runtime)} 正在处理中… 点击右下角方形按钮可随时中断</span>
          </div>
        )}
      </div>

      {/* Compact Auto-Grow Composer */}
      <div className="shrink-0 px-3 pb-3 pt-2 aa-pb-safe bg-[var(--aa-canvas)]">
        <div className="relative rounded-[20px] aa-surface-card px-3 py-2.5 space-y-2 transition-colors focus-within:border-[var(--aa-border-strong)]">
          {/* Pending Attachments (Clickable Preview + Remove) */}
          <AnimatePresence initial={false}>
            {pendingAttachments.length > 0 && (
              <motion.div
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: 'auto', opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={SPRING_ACCORDION}
                className="flex items-center gap-2 overflow-x-auto pb-1 aa-scroll"
              >
                {pendingAttachments.map((att) => (
                  <div
                    key={att.id}
                    className="inline-flex items-center gap-1 pl-2.5 pr-1 py-1 rounded-xl bg-[var(--aa-subtle)] text-[12px] font-medium text-[var(--aa-ink)] shrink-0"
                  >
                    <button
                      type="button"
                      onClick={() => setPreviewAttachment(att)}
                      className="inline-flex items-center gap-1.5 min-w-0 hover:underline underline-offset-2"
                    >
                      {att.isImage ? (
                        <ImageIcon className="w-3.5 h-3.5 text-[var(--aa-muted)] shrink-0" />
                      ) : (
                        <FileCode2 className="w-3.5 h-3.5 text-[var(--aa-muted)] shrink-0" />
                      )}
                      <span className="max-w-[110px] truncate">{att.name}</span>
                    </button>
                    <button
                      type="button"
                      aria-label={`移除附件 ${att.name}`}
                      onClick={() =>
                        setPendingAttachments((prev) => prev.filter((p) => p.id !== att.id))
                      }
                      className="flex items-center justify-center w-6 h-6 rounded-full hover:bg-[var(--aa-border)]"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  </div>
                ))}
              </motion.div>
            )}
          </AnimatePresence>

          {/* Compact Single-Line Auto-Grow Textarea */}
          <textarea
            ref={textareaRef}
            rows={1}
            value={draft}
            disabled={!deviceOnline}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey) {
                e.preventDefault();
                if (hasSendableInput) handlePrimaryAction();
              }
            }}
            placeholder={
              deviceOnline
                ? `给 ${runtimeDisplayName(session.runtime)} 发消息…`
                : '设备已离线，暂时不能聊天。'
            }
            aria-label="输入消息"
            className="w-full resize-none bg-transparent text-[14.5px] leading-[1.45] text-[var(--aa-ink)] placeholder:text-[var(--aa-faint)] focus:outline-none disabled:opacity-50 max-h-[120px] py-0.5"
          />

          {/* Composer Bottom Action Bar */}
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 min-w-0">
              <motion.button
                type="button"
                whileTap={{ scale: 0.92 }}
                onClick={() => setAttachMenuOpen((v) => !v)}
                aria-label="添加附件"
                aria-expanded={attachMenuOpen}
                className="flex items-center justify-center w-9 h-9 rounded-full bg-[var(--aa-subtle)] text-[var(--aa-ink-soft)] hover:text-[var(--aa-ink)] transition-colors shrink-0"
              >
                <motion.span
                  animate={{ rotate: attachMenuOpen ? 45 : 0 }}
                  transition={SPRING_SNAPPY}
                >
                  <Plus className="w-4 h-4" />
                </motion.span>
              </motion.button>

              {/* Model & Reasoning Effort Selector — Distinct Cpu Icon */}
              <motion.button
                type="button"
                whileTap={{ scale: 0.96 }}
                onClick={() => {
                  setSettingsPage('model');
                  setSettingsOpen(true);
                }}
                aria-label="切换模型与推理强度"
                className="inline-flex items-center gap-1.5 h-9 px-3 rounded-full bg-[var(--aa-subtle)] hover:bg-[var(--aa-border)]/70 text-[12px] font-semibold text-[var(--aa-ink-soft)] transition-colors min-w-0"
              >
                <Cpu className="w-3.5 h-3.5 text-[var(--aa-ink)] shrink-0" />
                <span className="truncate">
                  {modelLabel} · {effortLabel}
                </span>
              </motion.button>
            </div>

            {/* Working Stop/Interrupt OR Send Button */}
            <motion.button
              type="button"
              whileTap={{ scale: 0.92 }}
              onClick={handlePrimaryAction}
              disabled={!deviceOnline || (!isStopMode && !hasSendableInput)}
              aria-label={isStopMode ? '停止当前运行' : '发送消息'}
              className={`flex items-center justify-center w-9 h-9 rounded-full shrink-0 transition-colors ${
                isStopMode
                  ? 'bg-[var(--aa-signal-danger)] text-white hover:opacity-90'
                  : 'aa-accent-button disabled:opacity-35 disabled:shadow-none'
              }`}
            >
              {isStopMode ? (
                <Square className="w-3.5 h-3.5 fill-current" />
              ) : (
                <ArrowUp className="w-4 h-4 stroke-[2.5]" />
              )}
            </motion.button>
          </div>

          {/* Attachment Popover */}
          <AnimatePresence>
            {attachMenuOpen && (
              <motion.div
                initial={{ opacity: 0, scale: 0.92, y: 8 }}
                animate={{ opacity: 1, scale: 1, y: 0 }}
                exit={{ opacity: 0, scale: 0.94, y: 6 }}
                transition={SPRING_SNAPPY}
                className="absolute left-2 bottom-[58px] z-20 w-44 rounded-2xl bg-[var(--aa-surface-elevated)] border border-[var(--aa-border-strong)] p-1.5 shadow-2xl space-y-0.5"
              >
                <button
                  type="button"
                  onClick={() => addMockAttachment('camera')}
                  className="w-full flex items-center gap-2.5 px-3 min-h-[42px] rounded-xl text-[12.5px] font-semibold text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
                >
                  <Camera className="w-4 h-4 text-[var(--aa-muted)]" />
                  <span>拍照</span>
                </button>
                <button
                  type="button"
                  onClick={() => addMockAttachment('photo')}
                  className="w-full flex items-center gap-2.5 px-3 min-h-[42px] rounded-xl text-[12.5px] font-semibold text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
                >
                  <ImageIcon className="w-4 h-4 text-[var(--aa-muted)]" />
                  <span>照片</span>
                </button>
                <button
                  type="button"
                  onClick={() => addMockAttachment('file')}
                  className="w-full flex items-center gap-2.5 px-3 min-h-[42px] rounded-xl text-[12.5px] font-semibold text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
                >
                  <Paperclip className="w-4 h-4 text-[var(--aa-muted)]" />
                  <span>文件</span>
                </button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>

      {/* 2-Page Runtime Settings Bottom Sheet */}
      <AnimatePresence>
        {settingsOpen && (
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label={settingsPage === 'model' ? '选择模型' : '模式与推理强度'}
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.18 }}
            className="absolute inset-0 z-30 flex flex-col justify-end bg-black/52 backdrop-blur-[3px]"
          >
            <button
              type="button"
              aria-label="关闭模型面板"
              onClick={() => setSettingsOpen(false)}
              className="flex-1 w-full cursor-default"
            />
            <motion.div
              initial={{ y: '100%' }}
              animate={{ y: 0 }}
              exit={{ y: '100%' }}
              transition={SPRING_SHEET}
              className="max-h-[82%] flex flex-col rounded-t-[28px] bg-[var(--aa-surface-elevated)] border-t border-[var(--aa-border-strong)] shadow-2xl overflow-hidden aa-pb-safe"
            >
              <div className="shrink-0 px-4 pt-3 pb-3 border-b border-[var(--aa-border)]">
                <div className="w-10 h-1 rounded-full bg-[var(--aa-border-strong)] mx-auto mb-3" />
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1">
                    {settingsPage === 'mode' && (
                      <button
                        type="button"
                        onClick={() => setSettingsPage('model')}
                        aria-label="返回选择模型"
                        className="flex items-center justify-center w-10 h-10 -ml-1 rounded-full hover:bg-[var(--aa-subtle)]"
                      >
                        <ChevronLeft className="w-4 h-4" />
                      </button>
                    )}
                    <h2 className="text-[15px] font-semibold text-[var(--aa-ink)]">
                      {settingsPage === 'model' ? '选择模型' : '模式与推理强度'}
                    </h2>
                  </div>
                  <button
                    type="button"
                    onClick={() => setSettingsOpen(false)}
                    aria-label="完成"
                    className="px-3 min-h-[38px] rounded-lg text-[13px] font-semibold text-[var(--aa-ink)] hover:bg-[var(--aa-accent-soft)] transition-colors"
                  >
                    完成
                  </button>
                </div>
              </div>

              <div className="flex-1 overflow-y-auto aa-scroll p-4 space-y-4">
                {settingsPage === 'model' ? (
                  <>
                    {(['Gemini', 'Claude'] as const).map((groupName) => (
                      <div key={groupName} className="space-y-1.5">
                        <p className="text-[11.5px] font-semibold text-[var(--aa-muted)] px-1">
                          {groupName}
                        </p>
                        <div className="space-y-1">
                          {MODEL_CATALOG.filter((m) => m.group === groupName).map((model) => {
                            const selected = model.id === session.modelId;
                            return (
                              <button
                                key={model.id}
                                type="button"
                                onClick={() => {
                                  const validEffort = model.efforts.some(
                                    (e) => e.id === session.effortId,
                                  )
                                    ? session.effortId
                                    : model.efforts[model.efforts.length - 1].id;
                                  onUpdateRuntimeSettings(session.id, {
                                    modelId: model.id,
                                    effortId: validEffort,
                                  });
                                }}
                                className={`w-full flex items-center justify-between px-3.5 min-h-[46px] rounded-xl text-left transition-colors ${
                                  selected
                                    ? 'bg-[var(--aa-accent-soft)] text-[var(--aa-ink)] border border-[var(--aa-ink)]/30'
                                    : 'hover:bg-[var(--aa-subtle)] text-[var(--aa-ink)] border border-transparent'
                                }`}
                              >
                                <span className="text-[14px] font-semibold">{model.label}</span>
                                {selected && <Check className="w-4 h-4 shrink-0" />}
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    ))}

                    <div className="pt-2 border-t border-[var(--aa-border)]">
                      <button
                        type="button"
                        onClick={() => setSettingsPage('mode')}
                        className="w-full flex items-center justify-between px-3.5 py-3 rounded-xl bg-[var(--aa-subtle)]/75 hover:bg-[var(--aa-subtle)] transition-colors"
                      >
                        <div className="text-left">
                          <p className="text-[13.5px] font-semibold text-[var(--aa-ink)]">
                            模式与推理强度
                          </p>
                          <p className="text-[12px] text-[var(--aa-muted)] mt-0.5">
                            {permissionLabel} · {effortLabel}
                          </p>
                        </div>
                        <ChevronRight className="w-4 h-4 text-[var(--aa-faint)]" />
                      </button>
                    </div>
                  </>
                ) : (
                  <>
                    <div className="space-y-2">
                      <p className="text-[12px] font-semibold text-[var(--aa-muted)] px-1">
                        权限模式
                      </p>
                      <div className="space-y-1.5">
                        {PERMISSION_CATALOG.map((perm) => {
                          const selected = perm.id === session.permissionId;
                          return (
                            <button
                              key={perm.id}
                              type="button"
                              onClick={() =>
                                onUpdateRuntimeSettings(session.id, { permissionId: perm.id })
                              }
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
                              {selected && (
                                <Check className="w-4 h-4 text-[var(--aa-ink)] shrink-0 mt-0.5" />
                              )}
                            </button>
                          );
                        })}
                      </div>
                    </div>

                    <div className="space-y-2 pt-2 border-t border-[var(--aa-border)]">
                      <p className="text-[12px] font-semibold text-[var(--aa-muted)] px-1">
                        {currentModel.label} 的推理强度
                      </p>
                      <div className="grid grid-flow-col auto-cols-fr gap-1 p-1 rounded-xl aa-recess">
                        {currentModel.efforts.map((eff) => {
                          const selected = eff.id === session.effortId;
                          return (
                            <button
                              key={eff.id}
                              type="button"
                              onClick={() =>
                                onUpdateRuntimeSettings(session.id, { effortId: eff.id })
                              }
                              className={`relative min-h-[40px] rounded-[8px] text-[12.5px] font-semibold transition-colors ${
                                selected
                                  ? 'text-[var(--aa-accent-ink)]'
                                  : 'text-[var(--aa-muted)] hover:text-[var(--aa-ink)]'
                              }`}
                            >
                              {selected && (
                                <motion.span
                                  layoutId="session-effort-pill"
                                  transition={SPRING_SNAPPY}
                                  className="absolute inset-0 rounded-[8px] aa-accent-button"
                                />
                              )}
                              <span className="relative z-10">{eff.label}</span>
                            </button>
                          );
                        })}
                      </div>
                      <p className="text-[12px] text-[var(--aa-muted)] px-1">
                        {
                          currentModel.efforts.find((e) => e.id === session.effortId)
                            ?.description
                        }
                      </p>
                    </div>
                  </>
                )}
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Session Project Files Drawer — Strict Per-Project Files + Cite to Chat */}
      <AnimatePresence>
        {filesOpen && (
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label="项目文件浏览"
            initial={{ x: '100%' }}
            animate={{ x: 0 }}
            exit={{ x: '100%' }}
            transition={SPRING_SHEET}
            className="absolute inset-0 z-30 flex flex-col bg-[var(--aa-canvas)]"
          >
            <div className="shrink-0 aa-pt-safe flex items-center justify-between min-h-[54px] px-2.5 border-b border-[var(--aa-border)]">
              <div className="flex items-center gap-1 min-w-0">
                <button
                  type="button"
                  onClick={() => (previewFile ? setPreviewFile(null) : setFilesOpen(false))}
                  aria-label={previewFile ? '返回文件列表' : '关闭文件列表'}
                  className="flex items-center justify-center w-11 h-11 rounded-full hover:bg-[var(--aa-subtle)] shrink-0"
                >
                  <ChevronLeft className="w-5 h-5" />
                </button>
                <div className="min-w-0">
                  <p className="text-[14px] font-semibold text-[var(--aa-ink)] truncate">
                    {previewFile ? previewFile.name : `${project?.name ?? '项目'} 文件`}
                  </p>
                  <p className="text-[11px] font-mono text-[var(--aa-muted)] truncate">
                    {previewFile ? previewFile.path : project?.workspacePath}
                  </p>
                </div>
              </div>
              <button
                type="button"
                onClick={() => setFilesOpen(false)}
                aria-label="关闭文件浏览"
                className="flex items-center justify-center w-11 h-11 rounded-full text-[var(--aa-muted)] hover:bg-[var(--aa-subtle)] shrink-0"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <div className="flex-1 overflow-y-auto aa-scroll p-4 aa-pb-safe">
              {previewFile ? (
                <div className="space-y-3">
                  <div className="flex items-center justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => citeFileToComposer(previewFile)}
                      className="inline-flex items-center gap-1.5 min-h-[38px] px-3.5 rounded-xl aa-accent-button text-[12.5px] font-semibold whitespace-nowrap"
                    >
                      <AtSign className="w-3.5 h-3.5" />
                      <span>引用到对话</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        navigator.clipboard?.writeText(previewFile.preview ?? '').catch(() => {});
                        onNotify('已复制文件内容');
                      }}
                      className="inline-flex items-center gap-1.5 min-h-[38px] px-3 rounded-xl bg-[var(--aa-subtle)] text-[12px] font-medium text-[var(--aa-ink)] hover:bg-[var(--aa-border)] transition-colors whitespace-nowrap"
                    >
                      <Copy className="w-3.5 h-3.5" />
                      <span>复制代码</span>
                    </button>
                  </div>
                  <pre className="rounded-2xl aa-surface-card p-4 text-[12px] font-mono leading-relaxed text-[var(--aa-ink-soft)] overflow-x-auto aa-scroll">
                    <code>{previewFile.preview}</code>
                  </pre>
                </div>
              ) : projectFiles.length === 0 ? (
                <div className="rounded-2xl aa-surface-card p-8 text-center space-y-2">
                  <FolderOpen className="w-6 h-6 text-[var(--aa-faint)] mx-auto" />
                  <p className="text-[14px] font-semibold text-[var(--aa-ink)]">
                    当前目录暂无已索引文件
                  </p>
                  <p className="text-[12px] font-mono text-[var(--aa-muted)] break-all">
                    {project?.workspacePath ?? '未绑定目录'}
                  </p>
                  <p className="text-[12px] text-[var(--aa-muted)] pt-1">
                    可在对话中直接让 Agent 扫描或列出该工作区下的文件。
                  </p>
                </div>
              ) : (
                <div className="rounded-2xl aa-surface-card divide-y divide-[var(--aa-border)]/70 overflow-hidden">
                  {projectFiles.map((file) => (
                    <div
                      key={file.path}
                      className="flex items-center gap-1 pr-2 hover:bg-[var(--aa-accent-soft)]/45 transition-colors"
                    >
                      <button
                        type="button"
                        onClick={() => setPreviewFile(file)}
                        className="flex-1 flex items-center gap-3 min-w-0 pl-4 pr-2 py-3.5 text-left"
                      >
                        <FileCode2 className="w-4 h-4 text-[var(--aa-ink-soft)] shrink-0" />
                        <div className="min-w-0">
                          <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                            {file.name}
                          </p>
                          <p className="text-[11px] font-mono text-[var(--aa-muted)] truncate">
                            {file.sizeLabel} · {file.language}
                          </p>
                        </div>
                      </button>
                      <button
                        type="button"
                        onClick={() => citeFileToComposer(file)}
                        aria-label={`引用 ${file.name} 到对话`}
                        title="引用到对话"
                        className="flex items-center justify-center w-10 h-10 rounded-full text-[var(--aa-muted)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-subtle)] transition-colors shrink-0"
                      >
                        <AtSign className="w-4 h-4" />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Attachment Preview Modal */}
      <AnimatePresence>
        {previewAttachment && (
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label={`附件预览 ${previewAttachment.name}`}
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            onClick={() => setPreviewAttachment(null)}
            className="absolute inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-[2px] p-5"
          >
            <motion.div
              initial={{ opacity: 0, scale: 0.96, y: 8 }}
              animate={{ opacity: 1, scale: 1, y: 0 }}
              exit={{ opacity: 0, scale: 0.96, y: 6 }}
              transition={SPRING_SNAPPY}
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-[330px] rounded-2xl bg-[var(--aa-surface-elevated)] border border-[var(--aa-border-strong)] p-5 space-y-4 shadow-2xl"
            >
              <div className="flex items-start justify-between gap-2">
                <div className="flex items-center gap-2.5 min-w-0">
                  <span className="flex items-center justify-center w-9 h-9 rounded-xl bg-[var(--aa-subtle)] text-[var(--aa-ink)] shrink-0">
                    {previewAttachment.isImage ? (
                      <ImageIcon className="w-4 h-4" />
                    ) : (
                      <FileCode2 className="w-4 h-4" />
                    )}
                  </span>
                  <div className="min-w-0">
                    <p className="text-[13.5px] font-semibold text-[var(--aa-ink)] truncate">
                      {previewAttachment.name}
                    </p>
                    <p className="text-[11.5px] font-mono text-[var(--aa-muted)]">
                      {formatFileSize(previewAttachment.sizeBytes)} ·{' '}
                      {previewAttachment.isImage ? '图片附件' : '日志文件'}
                    </p>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => setPreviewAttachment(null)}
                  aria-label="关闭附件预览"
                  className="flex items-center justify-center w-9 h-9 -mr-1.5 -mt-1 rounded-full text-[var(--aa-muted)] hover:bg-[var(--aa-subtle)]"
                >
                  <X className="w-4 h-4" />
                </button>
              </div>

              <div className="rounded-xl bg-[var(--aa-well)] border border-[var(--aa-border)] p-3.5 font-mono text-[11.5px] text-[var(--aa-ink-soft)] leading-relaxed whitespace-pre-wrap overflow-x-auto max-h-[180px] aa-scroll">
                {previewAttachment.previewText ??
                  '附件已随本条消息同步至工作机临时目录，Agent 可直接读取分析。'}
              </div>

              <button
                type="button"
                onClick={() => setPreviewAttachment(null)}
                className="w-full min-h-[42px] rounded-xl aa-accent-button text-[13px] font-semibold"
              >
                关闭
              </button>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

function ToolCallCard({
  tool,
  expanded,
  onToggle,
  onCopy,
}: {
  tool: TimelineToolCall;
  expanded: boolean;
  onToggle: () => void;
  onCopy: (text: string, label: string) => void;
}) {
  const copyPayload =
    tool.command ??
    tool.output ??
    (tool.diffLines ? tool.diffLines.map((l) => l.text).join('\n') : '');

  return (
    <div className="rounded-2xl aa-surface-card overflow-hidden">
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={expanded}
        className="w-full flex items-center justify-between gap-2 px-3.5 min-h-[42px] text-left hover:bg-[var(--aa-accent-soft)]/45 transition-colors"
      >
        <span className="flex items-center gap-2 min-w-0 text-[12.5px] font-semibold text-[var(--aa-ink-soft)]">
          {tool.kind === 'edit' ? (
            <FileCode2 className="w-3.5 h-3.5 text-[var(--aa-ink)] shrink-0" />
          ) : (
            <Terminal className="w-3.5 h-3.5 text-[var(--aa-ink)] shrink-0" />
          )}
          <span className="truncate">{tool.title}</span>
        </span>
        <span className="flex items-center gap-1.5 shrink-0 text-[11px] font-mono tabular-nums text-[var(--aa-faint)]">
          <span>{tool.durationLabel}</span>
          <motion.span animate={{ rotate: expanded ? 180 : 0 }} transition={SPRING_SNAPPY}>
            <ChevronDown className="w-3.5 h-3.5" />
          </motion.span>
        </span>
      </button>

      <AnimatePresence initial={false}>
        {expanded && (
          <motion.div
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: 'auto', opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={SPRING_ACCORDION}
            className="overflow-hidden"
          >
            <div className="border-t border-[var(--aa-border)]/70 p-3 space-y-2 bg-[var(--aa-well)]/70">
              {tool.command && (
                <div className="flex items-center justify-between gap-2 rounded-xl bg-[var(--aa-subtle)] px-3 py-2">
                  <code className="font-mono text-[11.5px] text-[var(--aa-ink)] overflow-x-auto whitespace-pre aa-scroll flex-1">
                    $ {tool.command}
                  </code>
                  <button
                    type="button"
                    onClick={() => onCopy(tool.command!, '命令')}
                    aria-label="复制命令"
                    className="flex items-center justify-center w-7 h-7 rounded-lg text-[var(--aa-muted)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-border)] shrink-0"
                  >
                    <Copy className="w-3.5 h-3.5" />
                  </button>
                </div>
              )}
              {tool.output && (
                <div className="relative group">
                  <pre className="text-[11.5px] font-mono text-[var(--aa-muted)] whitespace-pre overflow-x-auto leading-relaxed px-1 aa-scroll">
                    {tool.output}
                  </pre>
                </div>
              )}
              {tool.diffLines && (
                <div className="space-y-1.5">
                  <div className="rounded-xl border border-[var(--aa-border)] overflow-x-auto aa-scroll font-mono text-[11px] leading-relaxed bg-[var(--aa-surface)]">
                    <div className="min-w-max">
                      {tool.diffLines.map((line, i) => (
                        <div
                          key={i}
                          className={`px-2.5 py-0.5 whitespace-pre ${
                            line.type === 'add'
                              ? 'bg-emerald-500/12 text-emerald-800 dark:text-emerald-300'
                              : line.type === 'del'
                                ? 'bg-red-500/12 text-red-800 dark:text-red-300'
                                : 'text-[var(--aa-muted)]'
                          }`}
                        >
                          <span className="inline-block w-5 select-none opacity-45 tabular-nums">
                            {i + 1}
                          </span>
                          {line.type === 'add' ? '+ ' : line.type === 'del' ? '- ' : '  '}
                          {line.text}
                        </div>
                      ))}
                    </div>
                  </div>
                  {copyPayload && (
                    <div className="flex justify-end">
                      <button
                        type="button"
                        onClick={() => onCopy(copyPayload, '变更代码')}
                        className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--aa-muted)] hover:text-[var(--aa-ink)] px-2 py-0.5 rounded-md"
                      >
                        <Copy className="w-3 h-3" />
                        <span>复制代码片段</span>
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

function ApprovalCard({
  approval,
  onResolve,
  onCopyCommand,
}: {
  approval: TimelineApproval;
  onResolve: (resolution: Exclude<TimelineApproval['resolution'], 'pending'>) => void;
  onCopyCommand: (command: string) => void;
}) {
  const isPending = approval.resolution === 'pending';

  return (
    <motion.div
      layout
      transition={SPRING_ACCORDION}
      className={`rounded-2xl p-4 space-y-3 ${
        isPending ? 'aa-approval-surface' : 'aa-surface-card'
      }`}
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <ShieldAlert
            className={`w-4 h-4 shrink-0 ${
              isPending
                ? 'text-[var(--aa-signal-warm)]'
                : approval.resolution === 'denied'
                  ? 'text-[var(--aa-signal-danger)]'
                  : 'text-[var(--aa-signal-live)]'
            }`}
          />
          <span className="text-[13px] font-semibold text-[var(--aa-ink)] leading-snug">
            {approval.title}
          </span>
        </div>
        <span
          className={`text-[11.5px] font-semibold whitespace-nowrap shrink-0 ${
            isPending
              ? 'text-[var(--aa-signal-warm)]'
              : approval.resolution === 'denied'
                ? 'text-[var(--aa-signal-danger)]'
                : 'text-[var(--aa-signal-live)]'
          }`}
        >
          {isPending
            ? '等待批准'
            : approval.resolution === 'denied'
              ? '已拒绝'
              : approval.resolution === 'approved_session'
                ? '本会话已批准'
                : '已批准'}
        </span>
      </div>

      <div className="flex items-center justify-between gap-2 rounded-xl bg-[var(--aa-surface)]/90 border border-[var(--aa-border)] px-3 py-2">
        <code className="font-mono text-[11.5px] text-[var(--aa-ink)] overflow-x-auto whitespace-pre aa-scroll flex-1">
          $ {approval.command}
        </code>
        <button
          type="button"
          onClick={() => onCopyCommand(approval.command)}
          aria-label="复制待审批命令"
          className="flex items-center justify-center w-7 h-7 rounded-lg text-[var(--aa-muted)] hover:text-[var(--aa-ink)] hover:bg-[var(--aa-subtle)] shrink-0"
        >
          <Copy className="w-3.5 h-3.5" />
        </button>
      </div>

      <p className="text-[12px] text-[var(--aa-muted)] leading-snug">
        <FormattedReplyText text={approval.riskSummary} />
      </p>

      <AnimatePresence initial={false}>
        {isPending && (
          <motion.div
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: 'auto', opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={SPRING_ACCORDION}
            className="overflow-hidden"
          >
            <div className="flex items-center gap-2 pt-0.5">
              <motion.button
                type="button"
                whileTap={{ scale: 0.96 }}
                onClick={() => onResolve('approved')}
                className="flex-1 min-h-[42px] rounded-xl aa-accent-button text-[12.5px] font-semibold whitespace-nowrap"
              >
                批准
              </motion.button>
              <motion.button
                type="button"
                whileTap={{ scale: 0.96 }}
                onClick={() => onResolve('approved_session')}
                className="px-3 min-h-[42px] rounded-xl bg-[var(--aa-surface)] border border-[var(--aa-border-strong)] hover:bg-[var(--aa-subtle)] text-[var(--aa-ink)] text-[12.5px] font-semibold whitespace-nowrap transition-colors"
              >
                本会话内批准
              </motion.button>
              <motion.button
                type="button"
                whileTap={{ scale: 0.96 }}
                onClick={() => onResolve('denied')}
                className="px-3.5 min-h-[42px] rounded-xl bg-[var(--aa-signal-danger-soft)] hover:opacity-90 text-[var(--aa-signal-danger)] text-[12.5px] font-semibold whitespace-nowrap transition-opacity"
              >
                拒绝
              </motion.button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </motion.div>
  );
}

function FormattedReplyText({ text }: { text: string }) {
  const parts = text.split(/(\*\*[^*]+\*\*|`[^`]+`)/g);
  return (
    <>
      {parts.map((part, idx) => {
        if (part.startsWith('**') && part.endsWith('**')) {
          return (
            <strong key={idx} className="font-semibold text-[var(--aa-ink)]">
              {part.slice(2, -2)}
            </strong>
          );
        }
        if (part.startsWith('`') && part.endsWith('`')) {
          return (
            <code
              key={idx}
              className="px-1.5 py-0.5 rounded-md bg-[var(--aa-subtle)] font-mono text-[12px] text-[var(--aa-ink)]"
            >
              {part.slice(1, -1)}
            </code>
          );
        }
        return <React.Fragment key={idx}>{part}</React.Fragment>;
      })}
    </>
  );
}
