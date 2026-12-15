import { useEffect, useState } from 'react'
import { Button, SegmentedControl, Switch } from '@deepseek-ai/dsh-client-ui-primitives'
import { ChevronDown } from 'lucide-react'
import type { UsageTranslate } from './format.js'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageDisplay, UsageReport, UsageWidgetKey } from '../../../contracts/usage.js'
import type { UsageState } from './state.js'
import { money, percent, tokens } from './format.js'
import { useToday } from './store.js'
import { DisplayPreview } from './preview.js'
import { Choice, SettingRow } from './controls.js'
import { Group } from './ui.js'
import css from './usage.module.css'

const TIME_ZONES = ['Asia/Shanghai', 'Asia/Tokyo', 'UTC', 'Europe/London', 'America/New_York', 'America/Los_Angeles']

const WIDGETS: { key: UsageWidgetKey; label: string; desc: string }[] = [
  { key: 'today', label: '显示今日 Token', desc: '侧栏底部显示今日 Token，点击看明细' },
  { key: 'models', label: '显示 Token 最多的模型', desc: '今日 Token 关闭时，由 Token 最多的模型占这一行' },
  { key: 'peak', label: '显示峰谷时段', desc: '前两项都关闭时，显示下一次切换时间' },
]

const LEADS = [5, 10, 30] as const

/**
 * Display settings only expose choices this build actually honours: what the
 * sidebar readout shows, the two in-session surfaces, and the peak reminder.
 * Each switch moves the preview at once and the saved answer follows, so the
 * control never lags behind the state it reports.
 */
export function DisplayEditor({ host, t, state }: { host: OnboardingHostApi; t: UsageTranslate; state: UsageState }) {
  const stored = state.settings?.display
  // The foot and the session surfaces read today's report, so the preview shows that and not the period in scope.
  const { snapshot } = useToday(host)
  const today = snapshot?.report ?? null
  const [local, setLocal] = useState<UsageDisplay | null>(null)
  const [advanced, setAdvanced] = useState(false)
  useEffect(() => { setLocal(stored ?? null) }, [stored])
  const display = local ?? stored
  if (display === undefined) return <p className={css.loading} role="status">{t('正在读取用量…')}</p>
  const patch = (changes: Partial<UsageDisplay>) => {
    const next = { ...display, ...changes }
    setLocal(next)
    void state.run(() => host.usageSaveDisplay(next))
  }
  const widget = (key: UsageWidgetKey) => display.widgets.some(entry => entry.key === key && entry.enabled)
  const setWidget = (key: UsageWidgetKey, on: boolean) => {
    const known = display.widgets.some(entry => entry.key === key)
    patch({
      widgets: known
        ? display.widgets.map(entry => entry.key === key ? { ...entry, enabled: on } : entry)
        : [...display.widgets, { key, enabled: on }],
    })
  }
  const setNotification = async (on: boolean) => {
    if (!on) { patch({ reminders: { ...display.reminders, notification: false } }); return }
    if (typeof Notification === 'undefined') { state.setNotice(t('当前环境不支持系统通知。')); return }
    // Permission can only be asked for from the click that turns the switch on.
    const permission = Notification.permission === 'granted' ? 'granted' : await Notification.requestPermission()
    if (permission !== 'granted') { state.setNotice(t('系统通知未获授权，请在系统或浏览器设置中允许通知。')); return }
    patch({ reminders: { ...display.reminders, notification: true } })
  }
  const zones = TIME_ZONES.includes(display.timeZone) ? TIME_ZONES : [display.timeZone, ...TIME_ZONES]
  return <>
    <Group title={t('侧栏底部')} aside={t('真实尺寸预览')}>
      <DisplayPreview display={display} report={today} t={t} />
      {WIDGETS.map(entry => <SettingRow key={entry.key} label={t(entry.label)} desc={t(entry.desc)}
        control={<Switch checked={widget(entry.key)} label={t(entry.label)} disabled={state.busy}
          onChange={on => { setWidget(entry.key, on) }} />} />)}
    </Group>

    <Group title={t('会话内')}>
      <ComposerPreview report={today} composer={display.composer} t={t} />
      <SettingRow label={t('输入框费用条')} desc={t('显示本会话 Token 与缓存命中率，点击看每轮明细')}
        control={<Switch checked={display.composer} label={t('输入框费用条')} disabled={state.busy}
          onChange={on => { patch({ composer: on }) }} />} />
      <TurnPreview report={today} turnCost={display.turnCost} t={t} />
      <SettingRow label={t('每轮回复费用')} desc={t('在每轮回复下方显示本轮 Token 与花费')}
        control={<Switch checked={display.turnCost} label={t('每轮回复费用')} disabled={state.busy}
          onChange={on => { patch({ turnCost: on }) }} />} />
    </Group>

    <Group title={t('峰谷切换提醒')}>
      <SettingRow label={t('切换前提醒')} desc={t('只在该模型启用峰谷价时出现')}
        control={<Switch checked={display.reminders.enabled} label={t('切换前提醒')} disabled={state.busy}
          onChange={on => { patch({ reminders: { ...display.reminders, enabled: on } }) }} />} />
      {display.reminders.enabled ? <>
        <SettingRow label={t('提前分钟')} desc={t('切换前多久提醒')}
          control={<SegmentedControl id="agents-anywhere-reminder-lead" value={String(display.reminders.minutesBefore)}
            label={t('提前分钟')} disabled={state.busy}
            options={LEADS.map(minutes => ({ value: String(minutes), label: String(minutes) }))}
            onChange={value => { patch({ reminders: { ...display.reminders, minutesBefore: Number(value) } }) }} />} />
        <SettingRow label={t('同时发送系统通知')} desc={t('除顶部横幅外，再发一条系统通知')}
          control={<Switch checked={display.reminders.notification} label={t('同时发送系统通知')} disabled={state.busy}
            onChange={on => { void setNotification(on) }} />} />
      </> : null}
    </Group>

    <div className={css.disclosure}>
      <button type="button" className={css.disclosureHead} aria-expanded={advanced} onClick={() => { setAdvanced(!advanced) }}>
        <span>
          <span className={css.disclosureTitle}>{t('高级')}</span>
          <span className={css.disclosureDesc}>{display.timeZone} · {t('渠道与分组')}</span>
        </span>
        <ChevronDown size={14} className={advanced ? `${css.chevron} ${css.chevronOpen}` : css.chevron} aria-hidden="true" />
      </button>
      {advanced ? <div className={css.disclosureBody}>
        <SettingRow label={t('时区')} desc={t('决定“今日”和峰谷时段的起止')}
          control={<Choice label={t('时区')} value={display.timeZone} disabled={state.busy}
            options={zones.map(zone => ({ id: zone, label: zone }))}
            onChange={zone => { patch({ timeZone: zone }) }} />} />
        <Channels host={host} t={t} state={state} />
      </div> : null}
    </div>
  </>
}

function ComposerPreview({ report, composer, t }: { report: UsageReport | null; composer: boolean; t: UsageTranslate }) {
  return <div className={css.composerPreview}>
    <div className={css.composerInput}>{t('发消息或创建任务，/ 调用指令，@ 文件或对话')}</div>
    <div className={css.composerTail}>
      {composer ? <span className={css.strip}>
        <span className={css.stripCost}>{report === null ? '—' : tokens(report.totals.tokens)}</span><span>token</span>
        <span className={css.stripSep} aria-hidden="true">·</span><span>{t('缓存')} {percent(report?.cacheHitRate)}</span>
      </span> : null}
    </div>
  </div>
}

function TurnPreview({ report, turnCost, t }: { report: UsageReport | null; turnCost: boolean; t: UsageTranslate }) {
  if (!turnCost) return null
  return <p className={css.turn}>
    <span>{t('本轮')} {report === null ? '—' : tokens(report.totals.tokens)}</span>
    <span className={css.turnCost}>{report === null ? '—' : money(report.totals.costCny)}</span>
  </p>
}

/** A deleted name stays as a filter; removal therefore asks once, in place. */
function Channels({ host, t, state }: { host: OnboardingHostApi; t: UsageTranslate; state: UsageState }) {
  const [confirming, setConfirming] = useState<string | null>(null)
  const channels = state.settings?.channels ?? []
  const groups = state.settings?.groups ?? []
  if (channels.length === 0 && groups.length === 0) return <p className={css.empty}>{t('暂无渠道与分组。')}</p>
  const row = (key: string, label: string, deleted: boolean, setDeleted: (deleted: boolean) => void) => <div key={key} className={css.switchRow}>
    <span>
      <span className={css.switchText}>{label}</span>
      <span className={css.switchDesc}>{deleted ? t('已删除 · 历史记录仍可筛选') : t('删除后名称保留，历史记录仍可筛选')}</span>
    </span>
    {deleted
      ? <Button variant="ghost" size="sm" disabled={state.busy} onClick={() => { setDeleted(false) }}>{t('恢复')}</Button>
      : confirming !== key
        ? <Button variant="ghost" size="sm" disabled={state.busy} onClick={() => { setConfirming(key) }}>{t('删除')}</Button>
        : <span className={css.row}>
          <Button variant="ghost" size="sm" disabled={state.busy} onClick={() => { setConfirming(null) }}>{t('取消')}</Button>
          <Button variant="primary" size="sm" disabled={state.busy} onClick={() => { setConfirming(null); setDeleted(true) }}>{t('确认删除')}</Button>
        </span>}
  </div>
  return <div>
    {channels.map(channel => row(`channel:${channel.key}`, channel.group === null ? channel.key : `${channel.key} · ${channel.group}`,
      channel.deleted, deleted => { void state.run(() => host.usageSaveChannel({ ...channel, deleted })) }))}
    {groups.map(group => row(`group:${group.key}`, group.key, group.deleted,
      deleted => { void state.run(() => host.usageSaveGroup({ ...group, deleted })) }))}
  </div>
}
