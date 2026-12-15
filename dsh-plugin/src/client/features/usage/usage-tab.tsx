import { Fragment, useState } from 'react'
import { Button, Tag } from '@deepseek-ai/dsh-client-ui-primitives'
import { ChevronDown, ChevronRight, Upload } from 'lucide-react'
import type { UsageTranslate } from './format.js'
import type { UsageExportFormat, UsageImportFormat, UsageReport, UsageReportDay, UsageTool } from '../../../contracts/usage.js'
import { count, download, money, projectName, shortId, tokens } from './format.js'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageState } from './state.js'
import { Choice } from '../../components/choice.js'
import { HeatLegend, Heatmap, heatView } from './chart.js'
import { Group } from './ui.js'
import css from './usage.module.css'

/** Days shown before the table asks whether the rest is wanted. */
const PAGE = 14
const MAX_IMPORT_BYTES = 32 * 1024 * 1024

/** The usage tab: when the spend happened, which days were expensive, and which sessions paid for it. */
export function UsageTab({ report, host, state, onPickSession, t }: {
  report: UsageReport
  host: OnboardingHostApi
  state: UsageState
  onPickSession: (project: string, tool: UsageTool) => void
  t: UsageTranslate
}) {
  const period = state.filters.period ?? '7d'
  const view = heatView(period)
  const hourly = view === 'today-hour'
  const subtitle = hourly ? t('今天 · 每小时')
    : period === '7d' ? t('7 天 · 工作日 × 小时')
      : period === '30d' ? t('30 天 · 每日 × 时段')
        : period === '90d' ? t('90 天 · 每日')
          : period === 'all' ? t('全部 · 每日') : t('自定义范围 · 每日')
  return <>
    {view === null ? null : <Group title={hourly ? t('每小时用量') : t('热力图')} aside={<><span>{subtitle}</span>{hourly ? null : <HeatLegend t={t} />}</>}>
      <Heatmap report={report} period={period} t={t} />
    </Group>}
    <DayTable report={report} t={t} />
    <LargestSessions report={report} onPick={onPickSession} t={t} />
    <Exports host={host} state={state} t={t} />
  </>
}

/** Four columns fit the panel; the token breakdown moves into the row's own expansion. */
function DayTable({ report, t }: { report: UsageReport, t: UsageTranslate }) {
  const [open, setOpen] = useState<string | null>(null)
  const [all, setAll] = useState(false)
  if (report.days.length === 0) return <Group title={t('日账单')}><p className={css.empty}>{t('这段时间没有用量。')}</p></Group>
  const days = [...report.days].reverse()
  const visible = all ? days : days.slice(0, PAGE)
  return <Group title={t('日账单')} aside={<>{days.length} {t('天')} · {tokens(report.totals.tokens)} {t('Token')}</>}>
    <div className={css.tableWrap}>
      <table className={css.table}>
        <thead><tr>
          <th>{t('日期')}</th><th className={css.num}>{t('Token')}</th>
          <th className={css.num}>{t('调用')}</th><th className={`${css.num} ${css.quiet}`}>{t('花费')}</th>
        </tr></thead>
        <tbody>
          {visible.map(day => <Fragment key={day.date}>
            <tr>
              <td>
                <button type="button" className={css.rowButton} aria-expanded={open === day.date}
                  onClick={() => { setOpen(open === day.date ? null : day.date) }}>
                  <ChevronRight size={12} className={css.chevron} aria-hidden="true" />{day.date}
                </button>
              </td>
              <td className={css.num}>{tokens(day.tokens)}</td>
              <td className={css.num}>{count(day.calls)}</td>
              <td className={`${css.num} ${css.quiet}`}>{money(day.costCny)}</td>
            </tr>
            {open === day.date ? <tr className={css.detailRow}><td colSpan={4}><DayDetail day={day} t={t} /></td></tr> : null}
          </Fragment>)}
        </tbody>
        <tfoot><tr className={css.totalRow}>
          <td>{t('合计')}</td>
          <td className={css.num}>{tokens(report.totals.tokens)}</td>
          <td className={css.num}>{count(report.totals.calls)}</td>
          <td className={`${css.num} ${css.quiet}`}>{money(report.totals.costCny)}</td>
        </tr></tfoot>
      </table>
    </div>
    {all || days.length <= PAGE ? null : <div className={css.moreRow}>
      <Button variant="ghost" size="sm" onClick={() => { setAll(true) }}>{t('显示全部 {count} 天', { count: String(days.length) })}</Button>
    </div>}
  </Group>
}

function DayDetail({ day, t }: { day: UsageReportDay, t: UsageTranslate }) {
  const entries = [
    { label: t('输入'), value: tokens(day.inputTokens) },
    { label: t('缓存读'), value: tokens(day.cacheReadTokens) },
    { label: t('缓存写'), value: tokens(day.cacheWriteTokens) },
    { label: t('输出'), value: tokens(day.outputTokens) },
    { label: t('推理'), value: day.reasoningTokens === null ? '—' : tokens(day.reasoningTokens) },
    { label: t('回复'), value: count(day.replies) },
  ]
  return <div className={css.detailGrid}>
    {entries.map(entry => <div key={entry.label} className={css.detailItem}>
      <span>{entry.label}</span><b>{entry.value}</b>
    </div>)}
  </div>
}

/** A project name and a tool tag identify a session; the UUID alone does not. */
function LargestSessions({ report, onPick, t }: {
  report: UsageReport
  onPick: (project: string, tool: UsageTool) => void
  t: UsageTranslate
}) {
  if (report.largestSessions.length === 0) return null
  return <Group title={t('Token 最多的会话')} aside={t('点击按项目与工具筛选')}>
    <div className={css.sessions}>
      {[...report.largestSessions].sort((left, right) => right.tokens - left.tokens).map(session => <button key={`${session.tool}:${session.sessionId}`} type="button"
        className={css.sessionRow} disabled={session.project === null}
        title={session.project ?? session.sessionId}
        onClick={() => { if (session.project !== null) onPick(session.project, session.tool) }}>
        <span>
          <span className={css.sessionTitle}>{session.project === null ? t('未关联项目') : projectName(session.project)}</span>
          <span className={css.sessionMeta}>
            <Tag tone="neutral">{session.tool}</Tag>
            <span title={session.sessionId}>{shortId(session.sessionId)}</span>
            <span>{count(session.calls)} {t('调用')}</span>
          </span>
        </span>
        <span className={css.sessionCost}><b>{tokens(session.tokens)}</b><small>{money(session.costCny)}</small></span>
      </button>)}
    </div>
  </Group>
}

function Exports({ host, state, t }: { host: OnboardingHostApi, state: UsageState, t: UsageTranslate }) {
  const [open, setOpen] = useState(false)
  const [format, setFormat] = useState<UsageImportFormat>('dsh-ledger')
  const [result, setResult] = useState<{ text: string; notices: string[] } | null>(null)
  const formats: { id: UsageExportFormat, label: string }[] = [
    { id: 'summary-csv', label: t('CSV 汇总') },
    { id: 'calls-csv', label: t('CSV 调用明细') },
    { id: 'json', label: t('JSON') },
  ]
  const importFormats = [
    { id: 'dsh-ledger', label: t('dsh-cost-meter 账本') },
    { id: 'splitrail', label: t('Splitrail 快照') },
    { id: 'synthetic', label: t('合成基线') },
  ]
  const importSnapshot = async (file: File) => {
    setResult(null)
    // The Host rejects anything larger; reading it first would only stall the panel.
    if (file.size > MAX_IMPORT_BYTES) { state.setNotice(t('导入文件超过 32 MiB，请拆分后再导入。')); return }
    const body = await file.text()
    const imported = await state.runResult(() => host.usageImport({
      format, body, timeZone: state.settings?.display.timeZone ?? 'Asia/Shanghai',
    }))
    if (imported === null) return
    setResult({
      text: t('已导入 {name}：新增 {inserted} 条，共 {records} 条。', {
        name: file.name, inserted: String(imported.inserted), records: String(imported.records),
      }),
      notices: imported.notices,
    })
  }
  return <div className={css.disclosure}>
    <button type="button" className={css.disclosureHead} aria-expanded={open} onClick={() => { setOpen(!open) }}>
      <span>
        <span className={css.disclosureTitle}>{t('导入与导出')}</span>
        <span className={css.disclosureDesc}>{t('CSV 汇总 / 调用明细 / JSON；导入按事件幂等')}</span>
      </span>
      <ChevronDown size={14} className={open ? `${css.chevron} ${css.chevronOpen}` : css.chevron} aria-hidden="true" />
    </button>
    {open ? <div className={css.disclosureBody}>
      <div className={css.row}>
        {formats.map(entry => <Button key={entry.id} variant="outline" size="sm" disabled={state.busy}
          onClick={() => { void state.run(async () => { download(await host.usageExport({ format: entry.id, filters: state.filters })) }) }}>
          {entry.label}
        </Button>)}
      </div>
      <div className={css.row}>
        <Choice label={t('导入格式')} value={format} options={importFormats} disabled={state.busy}
          onChange={id => { setFormat(id as UsageImportFormat) }} />
        <label className={css.fileButton}>
          <Upload size={14} aria-hidden="true" />{t('导入文件')}
          <input type="file" accept="application/json,.json" hidden disabled={state.busy}
            onChange={event => {
              const file = event.target.files?.[0]
              event.target.value = ''
              if (file) void importSnapshot(file)
            }} />
        </label>
      </div>
      <p className={css.hint}>{t('重复导入同一份文件不会重复计数。')}</p>
      {result === null ? null : <>
        <p className={`${css.status} ${css.statusOk}`} role="status">{result.text}</p>
        {result.notices.length === 0 ? null : <ul className={css.notices}>
          {result.notices.map((notice, index) => <li key={index}>{notice}</li>)}
        </ul>}
      </>}
    </div> : null}
  </div>
}
