import { useEffect, useRef, useState } from 'react'
import { Modal, Toast } from '@deepseek-ai/dsh-client-ui-primitives'
import { AlarmClock, ChevronRight } from 'lucide-react'
import type { UsageTranslate } from './format.js'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageRankItem, UsageSession } from '../../../contracts/usage.js'
import { byTokens, count, money, percent, timeText, tokens } from './format.js'
import { useSessionUsage, useToday } from './store.js'
import { readoutOf, UsageReadout } from './preview.js'
import { cx, Kpi } from './ui.js'
import css from './usage.module.css'

/**
 * Today's totals for the sidebar foot: one compact readout beside the Settings
 * trigger, and the detail behind a click. The three surfaces in a session share
 * one read per fact, so a failed read dims the readout instead of removing it.
 */
export function SidebarUsage({ host, t, wide }: { host: OnboardingHostApi; t: UsageTranslate; wide?: boolean }) {
  const { snapshot, error } = useToday(host)
  const [open, setOpen] = useState(false)
  const [expanded, setExpanded] = useState(false)
  if (snapshot === null) return null
  const { settings, report, at } = snapshot
  const readout = readoutOf(settings.display, report, t)
  if (readout === null) return null
  const timeZone = settings.display.timeZone
  const totals = report.totals
  const peak = report.peak.find(entry => entry.nextAt !== null) ?? null
  // The dialog is small, so the tail folds into one row exactly as the rankings
  // do; a hard cut would drop models from today's spend without saying so.
  const models = byTokens(report.rankings.models)
  const rest = models.slice(5)
  const restTokens = rest.reduce((value, model) => value + model.tokens, 0)
  const restCost = rest.reduce((value, model) => value + Number(model.costCny), 0)
  const top = models.slice(0, 5)
  const modelRow = (model: UsageRankItem, child: boolean) => <tr key={model.key} className={child ? css.rankChildRow : undefined}>
    <td title={model.key}>{model.key}</td>
    <td className={css.num}>{tokens(model.tokens)}</td>
    <td className={`${css.num} ${css.quiet}`}>{money(model.costCny)}</td>
  </tr>
  return <>
    <UsageReadout readout={readout} wide={wide !== false} stale={error !== null} open={open} onClick={() => { setOpen(true) }} t={t} />
    <Modal open={open} onClose={() => { setOpen(false) }} title={t('今日用量')} closeLabel={t('关闭')}
      className={`${css.dialog} ${css.sessionDialog}`} contentClassName={cx(css.sessionContent)}>
      <div className={css.dialogKpis}>
        <Kpi label={t('Token')} value={tokens(totals.tokens)} />
        <Kpi label={t('调用')} value={count(totals.calls)} />
        <Kpi label={t('缓存命中率')} value={percent(report.cacheHitRate)} />
        <Kpi label={t('花费')} value={money(totals.costCny)} quiet />
      </div>
      {models.length === 0 ? null : <table className={css.table}>
        <thead><tr><th>{t('模型')}</th><th className={css.num}>{t('Token')}</th><th className={`${css.num} ${css.quiet}`}>{t('花费')}</th></tr></thead>
        <tbody>
          {top.map(model => modelRow(model, false))}
          {rest.length === 0 ? null : <>
            <tr className={css.rankOtherRow}>
              <td>
                <button type="button" className={css.rowButton} aria-expanded={expanded}
                  onClick={() => { setExpanded(!expanded) }}>
                  <ChevronRight size={12} className={css.chevron} aria-hidden="true" />{t('其他')} · {rest.length}
                </button>
              </td>
              <td className={css.num}>{tokens(restTokens)}</td>
              <td className={`${css.num} ${css.quiet}`}>{money(String(restCost))}</td>
            </tr>
            {expanded ? rest.map(model => modelRow(model, true)) : null}
          </>}
        </tbody>
      </table>}
      {peak === null || peak.nextAt === null ? null : <p className={css.dialogNote}>
        {peak.nextPeriod === 'peak' ? t('峰价') : t('谷价')} {timeText(peak.nextAt, timeZone)} · {peak.model}
      </p>}
      <p className={css.dialogNote} role={error === null ? undefined : 'alert'}>
        {error === null ? t('最后更新 {time}', { time: timeText(new Date(at).toISOString(), timeZone) }) : `${error} · ${t('以下数据读取于 {time}', { time: timeText(new Date(at).toISOString(), timeZone) })}`}
      </p>
    </Modal>
  </>
}

/**
 * The composer strip keeps one thing the host status line does not show: the
 * cache hit rate. The amount lives in the sidebar, so it is not repeated here;
 * the per-turn breakdown opens in the dialog.
 */
export function ComposerCost({ host, t, sessionId }: { host: OnboardingHostApi; t: UsageTranslate; sessionId?: string | null }) {
  const { snapshot } = useToday(host)
  const [open, setOpen] = useState(false)
  const active = snapshot?.settings.display.composer === true && Boolean(sessionId)
  const { session, error } = useSessionUsage(host, sessionId ?? null, active)
  // Nothing to say before the session's first recorded call; a dash here would
  // repeat the host's own status line with a value it cannot know yet.
  if (!active || session === null) return null
  return <>
    <button type="button" className={css.strip} data-stale={error !== null ? 'true' : 'false'}
      title={error ?? t('本会话用量')} aria-label={t('本会话用量')} aria-haspopup="dialog" aria-expanded={open}
      onClick={() => { setOpen(true) }}>
      <span className={css.stripCost}>{tokens(session.totals.tokens)}</span>
      <span>token</span>
      {session.cacheHitRate === null ? null : <><span className={css.stripSep} aria-hidden="true">·</span><span>{t('缓存')} {percent(session.cacheHitRate)}</span></>}
    </button>
    <SessionDialog open={open} onClose={() => { setOpen(false) }} session={session} timeZone={snapshot.settings.display.timeZone} t={t} />
  </>
}

function SessionDialog({ open, onClose, session, timeZone, t }: {
  open: boolean; onClose: () => void; session: UsageSession; timeZone: string; t: UsageTranslate
}) {
  const totals = session.totals
  return <Modal open={open} onClose={onClose} title={t('本会话用量')} closeLabel={t('关闭')}
    className={`${css.dialog} ${css.sessionDialog}`} contentClassName={cx(css.sessionContent)}>
    <div className={css.dialogKpis}>
      <Kpi label={t('Token')} value={tokens(totals.tokens)} />
      <Kpi label={t('调用')} value={count(totals.calls)} />
      <Kpi label={t('缓存命中率')} value={percent(session.cacheHitRate)} />
      <Kpi label={t('花费')} value={money(totals.costCny)} quiet />
    </div>
    {session.turns.length === 0 ? <p className={css.empty}>{t('这个会话还没有产生用量。')}</p> : <div className={css.tableWrap}>
      <table className={css.table}>
        <thead><tr>
          <th>{t('轮次')}</th><th className={css.num}>{t('Token')}</th><th className={css.num}>{t('输入')}</th><th className={css.num}>{t('缓存')}
          </th><th className={css.num}>{t('输出')}</th><th className={`${css.num} ${css.quiet}`}>{t('花费')}</th>
        </tr></thead>
        <tbody>
          {session.turns.map(turn => <tr key={turn.turnId}>
            <td>{turn.turnId}</td>
            <td className={css.num}>{tokens(turn.tokens)}</td>
            <td className={css.num}>{tokens(turn.inputTokens)}</td>
            <td className={css.num}>{tokens((turn.cacheReadTokens ?? 0) + (turn.cacheWriteTokens ?? 0))}</td>
            <td className={css.num}>{tokens(turn.outputTokens)}</td>
            <td className={`${css.num} ${css.quiet}`}>{money(turn.costCny)}</td>
          </tr>)}
        </tbody>
        <tfoot><tr className={css.totalRow}>
          <td>{t('合计')}</td>
          <td className={css.num}>{tokens(totals.tokens)}</td>
          <td className={css.num}>{tokens(totals.inputTokens)}</td>
          <td className={css.num}>{tokens((totals.cacheReadTokens ?? 0) + (totals.cacheWriteTokens ?? 0))}</td>
          <td className={css.num}>{tokens(totals.outputTokens)}</td>
          <td className={`${css.num} ${css.quiet}`}>{money(totals.costCny)}</td>
        </tr></tfoot>
      </table>
    </div>}
    <p className={css.dialogNote}>{t('最后更新 {time}', { time: timeText(new Date().toISOString(), timeZone) })}</p>
  </Modal>
}

/** One completed turn's cost, appended below the reply. */
export function TurnCost({ host, t, sessionId, turn: location }: {
  host: OnboardingHostApi; t: UsageTranslate; sessionId?: string | null; turn?: { turn: number }
}) {
  // The Connector records the DSH turn number as `turnId`, so the owner's turn
  // number addresses this session's usage row directly.
  const turnId = location === undefined ? null : String(location.turn)
  const { snapshot } = useToday(host)
  const active = snapshot?.settings.display.turnCost === true && Boolean(sessionId)
  const { session } = useSessionUsage(host, sessionId ?? null, active)
  if (!active || turnId === null || session === null) return null
  const turn = session.turns.find(entry => entry.turnId === turnId)
  if (turn === undefined) return null
  // Tokens are the measurement; the amount is a derived convenience.
  return <span className={css.turn} title={`${t('本轮')} · ${t('输入')} ${tokens(turn.inputTokens)} · ${t('缓存')} ${tokens((turn.cacheReadTokens ?? 0) + (turn.cacheWriteTokens ?? 0))} · ${t('输出')} ${tokens(turn.outputTokens)}`}>
    <span>{tokens(turn.tokens)}</span>
    <span className={css.turnCost}>{money(turn.costCny)}</span>
  </span>
}

/**
 * Peak/off-peak reminder: one banner per switch, timed from the Server's next
 * switch. It re-reads through the shared reader, so enabling it in settings
 * schedules the next switch without a reload.
 */
export function PeakReminder({ host, t }: { host: OnboardingHostApi; t: UsageTranslate }) {
  const { snapshot } = useToday(host)
  const [text, setText] = useState<string | null>(null)
  const fired = useRef<string | null>(null)
  const reminders = snapshot?.settings.display.reminders
  const next = snapshot?.report.peak.find(entry => entry.nextAt !== null)
  const nextAt = next?.nextAt ?? null
  const nextPeriod = next?.nextPeriod ?? null
  useEffect(() => {
    if (reminders === undefined || !reminders.enabled || nextAt === null) return
    if (!reminders.popup && !reminders.notification) return
    // The same switch stays in the report for a while after it passes; remind once.
    if (fired.current === nextAt) return
    const wait = new Date(nextAt).getTime() - reminders.minutesBefore * 60_000 - Date.now()
    if (wait < -300_000) return
    const timer = setTimeout(() => {
      fired.current = nextAt
      const message = nextPeriod === 'peak' ? t('即将进入峰价时段') : t('即将进入谷价时段')
      if (reminders.popup) setText(message)
      if (reminders.notification && typeof Notification !== 'undefined' && Notification.permission === 'granted') {
        new Notification(t('用量提醒'), { body: message })
      }
    }, Math.max(0, wait))
    return () => { clearTimeout(timer) }
  }, [t, reminders, nextAt, nextPeriod])
  if (text === null) return null
  // A banner the host already styles and dismisses on its own, so a reminder
  // never sits on screen waiting for a click.
  return <Toast key={text} text={text} icon={<AlarmClock size={16} />} holdMs={10_000} onDone={() => { setText(null) }} />
}
