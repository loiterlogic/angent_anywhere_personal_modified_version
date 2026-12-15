import { useId, useState } from 'react'
import { Button, Input, Pill, SegmentedControl, Tag } from '@deepseek-ai/dsh-client-ui-primitives'
import { RefreshCw, Search, SlidersHorizontal, X } from 'lucide-react'
import type { UsageTranslate } from './format.js'
import type { UsageFilters, UsagePeriod, UsageReport } from '../../../contracts/usage.js'
import { projectName } from './format.js'
import { cx } from './ui.js'
import css from './usage.module.css'

export const PERIODS: { id: UsagePeriod; label: string }[] = [
  { id: 'today', label: '今天' },
  { id: '7d', label: '近 7 天' },
  { id: '30d', label: '近 30 天' },
  { id: '90d', label: '近 90 天' },
  { id: 'all', label: '全部时间' },
  { id: 'custom', label: '自定义' },
]

type Dimension = 'tool' | 'model' | 'project' | 'channel' | 'group'

const DIMENSIONS: { key: Dimension; label: string; options: keyof UsageReport['options'] }[] = [
  { key: 'tool', label: '工具', options: 'tools' },
  { key: 'model', label: '模型', options: 'models' },
  { key: 'project', label: '项目', options: 'projects' },
  { key: 'channel', label: '渠道', options: 'channels' },
  { key: 'group', label: '分组', options: 'groups' },
]

const MAX_CUSTOM_DAYS = 366

/** Every dimension holds a list; one selection per field is a toggle, across fields it is AND. */
function selected(filters: UsageFilters, key: Dimension): readonly string[] {
  // A filter set stored before a dimension existed carries no key for it.
  return filters[key] ?? []
}

export function selectedCount(filters: UsageFilters): number {
  return DIMENSIONS.reduce((total, dimension) => total + selected(filters, dimension.key).length, 0)
}

interface ActiveEntry { key: Dimension; value: string }

function activeEntries(filters: UsageFilters): ActiveEntry[] {
  return DIMENSIONS.flatMap(dimension => selected(filters, dimension.key).map(value => ({ key: dimension.key, value })))
}

/** Why a custom range cannot be read yet; the caller localizes the returned key. */
function rangeProblem(from: string, to: string): string | null {
  if (from === '' || to === '') return '请选择开始和结束日期'
  if (from > to) return '开始日期不能晚于结束日期'
  const days = (Date.parse(to) - Date.parse(from)) / 86_400_000
  return Number.isFinite(days) && days >= MAX_CUSTOM_DAYS ? '最多可选择 366 天' : null
}

/**
 * The scope bar: period, the filter disclosure, and the active-filter line.
 * A custom range is only requested once both dates are valid, so choosing
 * 「自定义」 never fires a request the Server would reject.
 */
export function ScopeBar({ filters, report, refreshing, onChange, onReload, t }: {
  filters: UsageFilters
  report: UsageReport
  refreshing: boolean
  onChange: (filters: UsageFilters) => void
  onReload: () => void
  t: UsageTranslate
}) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [draft, setDraft] = useState<{ from: string; to: string } | null>(null)
  const panelId = useId()
  const periodId = useId()
  const count = selectedCount(filters)
  const active = activeEntries(filters)
  const custom = filters.period === 'custom' || draft !== null
  const range = draft ?? { from: filters.fromDate ?? '', to: filters.toDate ?? '' }
  const problem = custom ? rangeProblem(range.from, range.to) : null
  const toggle = (key: Dimension, value: string) => {
    const current = selected(filters, key)
    const next = current.includes(value) ? current.filter(item => item !== value) : [...current, value]
    onChange({ ...filters, [key]: next.length === 0 ? undefined : next })
  }
  // A period change keeps every dimension filter. The Server rejects dates sent
  // with a non-custom period, so they travel only with a custom range.
  const withPeriod = (period: UsagePeriod, range?: { from: string; to: string }): UsageFilters => {
    const next: UsageFilters = { ...filters, period }
    if (period === 'custom' && range !== undefined) { next.fromDate = range.from; next.toDate = range.to }
    else { delete next.fromDate; delete next.toDate }
    return next
  }
  const applyRange = (from: string, to: string) => {
    setDraft({ from, to })
    if (rangeProblem(from, to) === null) onChange(withPeriod('custom', { from, to }))
  }
  const pick = (period: string) => {
    if (period !== 'custom') { setDraft(null); onChange(withPeriod(period as UsagePeriod)); return }
    applyRange(report.fromDate ?? '', report.toDate ?? '')
  }
  const clearAll = () => {
    const next = withPeriod(filters.period ?? '7d')
    for (const dimension of DIMENSIONS) delete next[dimension.key]
    if (next.period !== 'custom') setDraft(null)
    onChange(next)
  }
  return <div className={css.scope}>
    <div className={css.bar}>
      <SegmentedControl id={periodId} value={custom ? 'custom' : filters.period ?? '7d'} label={t('周期')} onChange={pick}
        options={PERIODS.map(period => ({ value: period.id, label: t(period.label) }))} />
      <div className={css.barActions}>
        <Button variant="outline" size="sm" className={cx(css.filterButton)} icon={<SlidersHorizontal size={14} />}
          aria-expanded={open} aria-controls={panelId} onClick={() => { setOpen(!open) }}>
          {t('筛选')}
          {count > 0 ? <Tag tone="solid">{count}</Tag> : null}
        </Button>
        <Button variant="ghost" size="sm" className={cx(css.refresh)} data-busy={refreshing ? 'true' : 'false'}
          icon={<RefreshCw size={14} />} aria-label={t('刷新')} title={t('刷新')} disabled={refreshing} onClick={onReload} />
      </div>
    </div>
    {custom ? <div className={css.dates}>
      <Input type="date" className={cx(css.dateInput)} aria-label={t('开始日期')} value={range.from}
        onChange={event => { applyRange(event.target.value, range.to) }} />
      <span className={css.dateSep} aria-hidden="true">{t('至')}</span>
      <Input type="date" className={cx(css.dateInput)} aria-label={t('结束日期')} value={range.to}
        onChange={event => { applyRange(range.from, event.target.value) }} />
      {problem === null ? null : <p className={css.dateProblem} role="alert">{t(problem)}</p>}
    </div> : null}
    {open ? <FilterPanel id={panelId} report={report} filters={filters} query={query} onQuery={setQuery} onToggle={toggle} t={t} /> : null}
    {active.length > 0 ? <div className={css.activeRow}>
      {active.map(entry => <span key={`${entry.key}:${entry.value}`} className={css.chip} title={entry.value}>
        <span className={css.chipName}>{entry.key === 'project' ? projectName(entry.value) : entry.value}</span>
        <button type="button" className={css.chipX} aria-label={`${t('移除筛选')} ${entry.value}`}
          onClick={() => { toggle(entry.key, entry.value) }}><X size={12} aria-hidden="true" /></button>
      </span>)}
      <button type="button" className={css.clearAll} onClick={clearAll}>{t('清除全部')}</button>
    </div> : null}
  </div>
}

function FilterPanel({ id, report, filters, query, onQuery, onToggle, t }: {
  id: string
  report: UsageReport
  filters: UsageFilters
  query: string
  onQuery: (query: string) => void
  onToggle: (key: Dimension, value: string) => void
  t: UsageTranslate
}) {
  const trimmed = query.trim().toLowerCase()
  const groups = DIMENSIONS.flatMap(dimension => {
    const options = report.options[dimension.options] ?? []
    if (options.length === 0) return []
    const matching = trimmed === '' ? options : options.filter(option => option.key.toLowerCase().includes(trimmed))
    return [{ dimension, matching }]
  })
  return <div className={css.filterPanel} id={id}>
    <Input className={cx(css.filterSearch)} icon={<Search size={14} />} value={query} placeholder={t('搜索模型、项目或渠道…')}
      aria-label={t('搜索筛选')} onChange={event => { onQuery(event.target.value) }} />
    {groups.length === 0 ? <p className={css.hint}>{t('暂无可筛选的维度')}</p> : null}
    {groups.map(({ dimension, matching }) => <div key={dimension.key} className={css.filterGroup}>
      <span className={css.filterLabel}>{t(dimension.label)}</span>
      {matching.length === 0 ? <span className={css.hint}>{t('无匹配项')}</span> : <div className={css.filterList}>
        {matching.map(option => {
          const pressed = selected(filters, dimension.key).includes(option.key)
          return <Pill key={option.key} active={pressed} aria-pressed={pressed} title={option.key}
            className={cx(css.option, option.deleted && css.optionDeleted)}
            onClick={() => { onToggle(dimension.key, option.key) }}>
            {dimension.key === 'project' ? projectName(option.key) : option.key}
          </Pill>
        })}
      </div>}
    </div>)}
  </div>
}

/** The ranking switches between three lists instead of stacking all three. */
export function DimensionSwitch({ value, onChange, t }: {
  value: 'model' | 'project' | 'tool'
  onChange: (value: 'model' | 'project' | 'tool') => void
  t: UsageTranslate
}) {
  const id = useId()
  return <SegmentedControl id={id} value={value} label={t('排行维度')} onChange={onChange}
    options={[{ value: 'model', label: t('模型') }, { value: 'project', label: t('项目') }, { value: 'tool', label: t('工具') }]} />
}
