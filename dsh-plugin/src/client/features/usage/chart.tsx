import { Fragment, useState } from 'react'
import type { UsageTranslate } from './format.js'
import type { UsagePeriod, UsageReport, UsageReportDay, UsageReportDayHour, UsageTotals } from '../../../contracts/usage.js'
import { count, dayText, money, tokens, weekdayShort } from './format.js'
import css from './usage.module.css'

const DAY_MS = 86_400_000
const ZERO_TOTALS: UsageTotals = {
  inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0, reasoningTokens: 0,
  replies: 0, calls: 0, toolCalls: 0, fileReads: 0, fileEdits: 0, shellCommands: 0, tokens: 0, costCny: '0',
}

export interface TrendPoint { key: string; label: string; tokens: number; cost: number; calls: number; title: string }
export interface TrendSeries { points: TrendPoint[]; weekly: boolean }

function parseDay(text: string): number {
  const [year, month, day] = text.split('-').map(Number)
  return Date.UTC(year ?? 1970, (month ?? 1) - 1, day ?? 1)
}

const formatDay = (ms: number): string => new Date(ms).toISOString().slice(0, 10)

/**
 * A calendar-true series. The Server reports only days that have records, so a
 * gap day would otherwise sit between its neighbours and make a quiet day look
 * like a busy one. Long ranges fold into weeks so every bar stays readable.
 */
export function trendSeries(report: UsageReport, t: UsageTranslate): TrendSeries {
  const byDate = new Map(report.days.map(day => [day.date, day]))
  const days: UsageReportDay[] = []
  const start = report.fromDate === null ? null : parseDay(report.fromDate)
  const end = report.toDate === null ? null : parseDay(report.toDate)
  if (start !== null && end !== null && Number.isFinite(start) && Number.isFinite(end) && end >= start && end - start <= 3660 * DAY_MS) {
    for (let ms = start; ms <= end; ms += DAY_MS) {
      const date = formatDay(ms)
      days.push(byDate.get(date) ?? { ...ZERO_TOTALS, date })
    }
  } else days.push(...report.days)
  const weekly = days.length > 31
  const buckets = new Map<number, { tokens: number; cost: number; calls: number }>()
  for (const day of days) {
    const ms = parseDay(day.date)
    const key = weekly ? ms - ((new Date(ms).getUTCDay() + 6) % 7) * DAY_MS : ms
    const bucket = buckets.get(key) ?? { tokens: 0, cost: 0, calls: 0 }
    bucket.tokens += day.tokens ?? 0
    bucket.cost += Number(day.costCny) || 0
    bucket.calls += day.calls ?? 0
    buckets.set(key, bucket)
  }
  const points = [...buckets.entries()].sort(([left], [right]) => left - right).map(([ms, bucket]) => {
    const date = formatDay(ms)
    const label = dayText(date)
    return {
      key: date, label, tokens: bucket.tokens, cost: bucket.cost, calls: bucket.calls,
      title: `${weekly ? `${label} ${t('起')}` : date} · ${tokens(bucket.tokens)} ${t('Token')} · ${money(bucket.cost)} · ${count(bucket.calls)} ${t('调用')}`,
    }
  })
  return { points, weekly }
}

export function Trend({ series, t }: { series: TrendSeries; t: UsageTranslate }) {
  const { points, weekly } = series
  if (points.length === 0) return null
  const max = points.reduce((value, point) => Math.max(value, point.tokens), 0)
  const peak = points.reduce((best, point) => point.tokens > best.tokens ? point : best, points[0]!)
  return <div>
    <div className={css.trend} style={{ maxWidth: points.length * 32 }} role="img" aria-label={weekly ? t('每周 Token') : t('每日 Token')}>
      {points.map(point => <span key={point.key} className={point === peak ? `${css.trendBar} ${css.trendPeak}` : css.trendBar}
        style={{ height: `${max > 0 ? Math.max(2, point.tokens / max * 100) : 2}%` }} title={point.title} />)}
    </div>
    <div className={css.axis}>
      <span>{points[0]!.label}</span>
      {points.length > 2 ? <span>{t('最高 {date} · {value}', { date: peak.label, value: tokens(peak.tokens) })}</span> : null}
      {points.length > 1 ? <span>{points.at(-1)!.label}</span> : null}
    </div>
  </div>
}

/** Five steps of one ink: a small spend stays visibly different from an empty hour. */
const LEVELS = [14, 30, 50, 75, 100]

function level(value: number, max: number): number {
  return value <= 0 || max <= 0 ? 0 : Math.min(5, Math.max(1, Math.ceil(value / max * 5)))
}

const paint = (step: number): string => `color-mix(in srgb, var(--dsw-alias-label-primary) ${String(LEVELS[step - 1] ?? 0)}%, transparent)`

export function HeatLegend({ t }: { t: UsageTranslate }) {
  return <span className={css.legend} aria-hidden="true">
    {t('少')}
    {LEVELS.map(opacity => <span key={opacity} className={css.legendCell} style={{ background: `color-mix(in srgb, var(--dsw-alias-label-primary) ${String(opacity)}%, transparent)` }} />)}
    {t('多')}
  </span>
}

type HeatView = 'today-hour' | 'weekday-hour' | 'day-band' | 'calendar'

/** The heatmap answers a different question in each period; today is its own 24 hours. */
export function heatView(period: UsagePeriod | undefined): HeatView | null {
  switch (period) {
    case 'today': return 'today-hour'
    case '7d': return 'weekday-hour'
    case '30d': return 'day-band'
    case '90d': case 'all': case 'custom': return 'calendar'
    default: return 'weekday-hour'
  }
}

/** Seven day-parts: night, three morning, three afternoon and evening blocks. */
const BANDS: { start: number; end: number; label: string }[] = [
  { start: 0, end: 6, label: '0–6' },
  { start: 6, end: 9, label: '6–9' },
  { start: 9, end: 12, label: '9–12' },
  { start: 12, end: 15, label: '12–15' },
  { start: 15, end: 18, label: '15–18' },
  { start: 18, end: 21, label: '18–21' },
  { start: 21, end: 24, label: '21–24' },
]

/** Every calendar day of the reported range, including quiet days. */
function calendarDays(report: UsageReport): string[] {
  const byDate = new Map(report.days.map(day => [day.date, day]))
  const start = report.fromDate === null ? null : parseDay(report.fromDate)
  const end = report.toDate === null ? null : parseDay(report.toDate)
  if (start === null || end === null || !Number.isFinite(start) || !Number.isFinite(end) || end < start) return report.days.map(day => day.date)
  const days: string[] = []
  for (let ms = start; ms <= end && days.length < 400; ms += DAY_MS) days.push(formatDay(ms))
  void byDate
  return days
}

const weekdayIndex = (date: string): number => (new Date(parseDay(date)).getUTCDay() + 6) % 7
const monthLabel = (date: string): string => `${Number(date.slice(5, 7))}月`

interface HeatCell { tokens: number; cost: number; title: string }

interface HeatGridProps {
  rows: number
  columns: number
  rowLabels: string[]
  columnLabels: string[]
  cell: (column: number, row: number) => HeatCell | null
  ariaLabel: string
}

/** One horizontally draggable grid: the row gutter stays put while the days scroll. */
function HeatGrid({ rows, columns, rowLabels, columnLabels, cell, ariaLabel }: HeatGridProps) {
  const [selected, setSelected] = useState<{ column: number; row: number } | null>(null)
  let max = 0
  for (let column = 0; column < columns; column += 1) {
    for (let row = 0; row < rows; row += 1) max = Math.max(max, cell(column, row)?.tokens ?? 0)
  }
  const current = selected === null ? null : cell(selected.column, selected.row)
  return <div className={css.heatWrap}>
    <div className={css.heatScroll}>
      <div className={css.heatGrid} style={{ gridTemplateColumns: `22px repeat(${columns}, minmax(14px, 1fr))` }} role="img" aria-label={ariaLabel}>
        <span />
        {Array.from({ length: columns }, (_, column) => <span key={column} className={css.heatCol}>{columnLabels[column] ?? ''}</span>)}
        {Array.from({ length: rows }, (_, row) => <Fragment key={row}>
          <span className={css.heatDay}>{rowLabels[row] ?? ''}</span>
          {Array.from({ length: columns }, (_, column) => {
            const value = cell(column, row)
            const step = level(value?.tokens ?? 0, max)
            const active = selected?.column === column && selected.row === row
            return <button key={column} type="button" className={active ? `${css.heatCell} ${css.heatCellActive}` : css.heatCell}
              tabIndex={-1} aria-label={value?.title ?? undefined} title={value?.title ?? undefined}
              style={step > 0 ? { background: paint(step) } : undefined}
              onClick={() => setSelected({ column, row })} />
          })}
        </Fragment>)}
      </div>
    </div>
    <div className={css.heatReadout} role="status">
      {current === null ? '点按或拖动选择一个格子' : `${current.title} · ${tokens(current.tokens)} Token · ${money(current.cost)}`}
    </div>
  </div>
}

export function Heatmap({ report, period, t }: { report: UsageReport; period?: UsagePeriod, t: UsageTranslate }) {
  const view = heatView(period)
  if (view === null) return null
  if (view === 'today-hour') return <TodayHours report={report} t={t} />
  const days = calendarDays(report)
  if (view === 'weekday-hour') {
    const cells = new Map<string, { tokens: number; cost: number }>()
    for (const hour of report.hours) cells.set(`${hour.weekday}:${hour.hour}`, { tokens: hour.tokens ?? 0, cost: Number(hour.costCny) || 0 })
    if (report.hours.length === 0) return null
    return <HeatGrid
      rows={7}
      columns={24}
      rowLabels={[0, 1, 2, 3, 4, 5, 6].map(weekdayShort)}
      columnLabels={Array.from({ length: 24 }, (_, hour) => hour % 3 === 0 ? String(hour).padStart(2, '0') : '')}
      ariaLabel={t('工作日 × 小时 · 按 Token')}
      cell={(column, row) => {
        const value = cells.get(`${row}:${column}`)
        return {
          tokens: value?.tokens ?? 0,
          cost: value?.cost ?? 0,
          title: `${t('周')}${weekdayShort(row)} ${String(column).padStart(2, '0')}:00`,
        }
      }}
    />
  }
  if (view === 'day-band') {
    const dayHours = report.dayHours ?? []
    if (dayHours.length === 0) return null
    const byDate = new Map<string, UsageReportDayHour[]>()
    for (const hour of dayHours) {
      const list = byDate.get(hour.date) ?? []
      list.push(hour)
      byDate.set(hour.date, list)
    }
    const columns = days.length === 0 ? [] : days
    // Usage that has a date but no hour cannot sit in a band: it gets its own row.
    const whole = new Map((report.dayOnly ?? []).map(day => [day.date, day]))
    const rowLabels = whole.size > 0 ? [...BANDS.map(band => band.label), t('全天')] : BANDS.map(band => band.label)
    return <>
      <HeatGrid
        rows={rowLabels.length}
        columns={columns.length}
        rowLabels={rowLabels}
        columnLabels={columns.map((date, index) => index % 5 === 0 ? dayText(date) : '')}
        ariaLabel={t('每日 × 时段 · 按 Token')}
        cell={(column, row) => {
          const date = columns[column]
          if (date === undefined) return null
          if (row === BANDS.length) {
            const day = whole.get(date)
            return { tokens: day?.tokens ?? 0, cost: Number(day?.costCny ?? 0) || 0, title: `${date} ${t('全天')}` }
          }
          const band = BANDS[row]!
          let tokensValue = 0, cost = 0
          for (const hour of byDate.get(date) ?? []) {
            if (hour.hour >= band.start && hour.hour < band.end) {
              tokensValue += hour.tokens ?? 0
              cost += Number(hour.costCny) || 0
            }
          }
          return { tokens: tokensValue, cost, title: `${date} ${band.label}` }
        }}
      />
      <p className={css.hint}>{whole.size > 0
        ? t('七个时段仅计有小时粒度的记录；“全天”一行是只有日期、没有小时的用量。')
        : t('仅计有小时粒度的记录；按天汇总的历史不计入本图。')}</p>    </>
  }
  if (days.length === 0) return null
  const byDate = new Map(report.days.map(day => [day.date, day]))
  const firstWeekday = weekdayIndex(days[0]!)
  const firstMonday = parseDay(days[0]!) - firstWeekday * DAY_MS
  const last = parseDay(days.at(-1)!)
  const weeks = Math.floor((last - firstMonday) / DAY_MS / 7) + 1
  const columnLabels = Array.from({ length: weeks }, (_, week) => {
    const monday = formatDay(firstMonday + week * 7 * DAY_MS)
    return week === 0 || monday.slice(8, 10) <= '07' ? monthLabel(monday) : ''
  })
  return <HeatGrid
    rows={7}
    columns={weeks}
    rowLabels={[0, 1, 2, 3, 4, 5, 6].map(weekdayShort)}
    columnLabels={columnLabels}
    ariaLabel={t('每日 Token')}
    cell={(column, row) => {
      const date = formatDay(firstMonday + (column * 7 + row) * DAY_MS)
      const day = byDate.get(date)
      return {
        tokens: day?.tokens ?? 0,
        cost: Number(day?.costCny ?? 0) || 0,
        title: `${date} ${t('周')}${weekdayShort(row)}`,
      }
    }}
  />
}

const HOURS = 24
const TICKS = [0, 6, 12, 18, 24]

const hourLabel = (hour: number): string => `${String(hour).padStart(2, '0')}:00–${String(hour + 1).padStart(2, '0')}:00`

/**
 * Today is one day, so it gets one row of 24 bars: the hours of the report's
 * last day, from the hourly records only. A square-root scale keeps a quiet
 * hour visible beside the busiest one.
 */
function TodayHours({ report, t }: { report: UsageReport, t: UsageTranslate }) {
  const [selected, setSelected] = useState<number | null>(null)
  const date = report.toDate
  if (date === null) return null
  const hours = Array.from({ length: HOURS }, () => ({ tokens: 0, cost: 0 }))
  for (const hour of report.dayHours ?? []) {
    if (hour.date !== date || !Number.isInteger(hour.hour) || hour.hour < 0 || hour.hour >= HOURS) continue
    const cell = hours[hour.hour]!
    cell.tokens += hour.tokens ?? 0
    cell.cost += Number(hour.costCny) || 0
  }
  const max = hours.reduce((value, hour) => Math.max(value, hour.tokens), 0)
  const undated = (report.dayOnly ?? []).find(day => day.date === date)
  const current = selected === null ? null : { ...hours[selected]!, label: hourLabel(selected) }
  return <div className={css.hours}>
    <div className={css.hourBars} role="group" aria-label={t('今日每小时 Token')}>
      {hours.map((hour, index) => {
        const title = `${hourLabel(index)} · ${tokens(hour.tokens)} Token · ${money(hour.cost)}`
        // A non-zero hour keeps a minimum height, so a quiet hour is still a bar.
        const height = hour.tokens <= 0 || max <= 0 ? 0 : Math.max(4, Math.sqrt(hour.tokens / max) * 100)
        return <button key={index} type="button" data-hour={index} className={selected === index ? `${css.hourBar} ${css.hourBarActive}` : css.hourBar}
          aria-label={title} title={title} onClick={() => { setSelected(index) }}
          onMouseEnter={() => { setSelected(index) }} onFocus={() => { setSelected(index) }}>
          <span className={css.hourFill} style={{ height: `${height}%` }} />
        </button>
      })}
    </div>
    <div className={css.hourTicks} aria-hidden="true">
      {TICKS.map(hour => <span key={hour} style={hour === 0 || hour === HOURS ? undefined : { left: `${hour / HOURS * 100}%` }}>{hour}</span>)}
    </div>
    <div className={css.heatReadout} role="status">
      {current === null ? t('悬停或点按查看某个小时') : `${date} ${current.label} · ${tokens(current.tokens)} Token · ${money(current.cost)}`}
    </div>
    {undated ? <p className={css.hint}>{t('另有 {tokens} 未分时', { tokens: tokens(undated.tokens) })}</p> : null}
  </div>
}
