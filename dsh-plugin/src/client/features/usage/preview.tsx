import type { ReactNode } from 'react'
import { AlarmClock, Binary, Cpu, Settings } from 'lucide-react'
import type { UsageTranslate } from './format.js'
import type { UsageDisplay, UsageReport } from '../../../contracts/usage.js'
import { byTokens, count, money, percent, timeText, tokens } from './format.js'
import css from './usage.module.css'

/**
 * What the sidebar foot shows. The foot is a row of actions beside the Settings
 * trigger, so it carries one compact readout rather than three stacked rows:
 * the first enabled widget wins the row, and the click opens the rest.
 */
export interface Readout {
  key: 'today' | 'models' | 'peak'
  icon: ReactNode
  value: string
  /** A short trailing figure: the unit of the value, or the model's own tokens. */
  unit?: string
  title: string
}

export function readoutOf(display: UsageDisplay, report: UsageReport, t: UsageTranslate): Readout | null {
  const enabled = (key: 'today' | 'models' | 'peak') =>
    display.widgets.some(widget => widget.key === key && widget.enabled)
  const totals = report.totals
  if (enabled('today')) {
    return {
      key: 'today', icon: <Binary size={16} strokeWidth={1.6} />, value: tokens(totals.tokens), unit: t('Token'),
      title: [`${tokens(totals.tokens)} ${t('Token')}`, money(totals.costCny), count(totals.calls) === '—' ? null : `${count(totals.calls)} ${t('调用')}`,
        `${t('缓存命中率')} ${percent(report.cacheHitRate)}`].filter(part => part !== null).join(' · '),
    }
  }
  const model = byTokens(report.rankings.models)[0]
  if (enabled('models') && model !== undefined) {
    return {
      key: 'models', icon: <Cpu size={16} strokeWidth={1.6} />, value: model.key, unit: tokens(model.tokens),
      title: `${t('今日 Token 最多的模型')} · ${tokens(model.tokens)} ${t('Token')} · ${money(model.costCny)}`,
    }
  }
  const peak = report.peak.find(entry => entry.nextAt !== null)
  if (enabled('peak') && peak !== undefined && peak.nextAt !== null) {
    const label = peak.nextPeriod === 'peak' ? t('峰价') : t('谷价')
    const time = timeText(peak.nextAt, display.timeZone)
    return { key: 'peak', icon: <AlarmClock size={16} strokeWidth={1.6} />, value: `${label} ${time}`, title: `${peak.model} · ${label} ${time}` }
  }
  return null
}

/** The foot readout itself; the preview and the live sidebar render the same element. */
export function UsageReadout({ readout, wide, stale, open, onClick, t, preview = false }: {
  readout: Readout
  wide: boolean
  stale: boolean
  open: boolean
  onClick: () => void
  t: UsageTranslate
  preview?: boolean
}) {
  return <button type="button" className={css.readout} data-wide={wide ? 'true' : 'false'} data-stale={stale ? 'true' : 'false'}
    disabled={preview} title={readout.title} aria-label={`${t('今日用量')} · ${readout.title}`} aria-haspopup={preview ? undefined : 'dialog'}
    aria-expanded={preview ? undefined : open} onClick={onClick}>
    <span className={css.footIcon} aria-hidden="true">{readout.icon}</span>
    {wide ? <><span className={css.readoutValue}>{readout.value}</span>
      {readout.unit === undefined ? null : <span className={css.readoutUnit}>{readout.unit}</span>}</> : null}
  </button>
}

/**
 * A preview of the sidebar foot at its real width, with its real neighbours, so
 * a widget choice is visible before it is saved. It renders the same readout
 * the footer does, from today's own report, and never calls the Host.
 */
export function DisplayPreview({ display, report, t }: {
  display: UsageDisplay
  report: UsageReport | null
  t: UsageTranslate
}) {
  const readout = report === null ? null : readoutOf(display, report, t)
  return <div className={css.preview} aria-label={t('侧栏预览')}>
    <div className={css.previewFoot}>
      {report === null
        ? <span className={css.previewRow}>{t('正在读取用量…')}</span>
        : readout === null
          ? <span className={css.previewRow}>{t('不显示任何用量')}</span>
          : <UsageReadout readout={readout} wide stale={false} open={false} onClick={() => undefined} t={t} preview />}
    </div>
    <div className={css.previewDivider} />
    <div className={css.previewRow}><span className={css.footIcon} aria-hidden="true"><Settings size={16} strokeWidth={1.6} /></span>{t('设置')}</div>
  </div>
}
