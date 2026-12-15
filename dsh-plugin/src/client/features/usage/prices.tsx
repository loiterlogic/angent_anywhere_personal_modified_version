import { useState } from 'react'
import { Button, Input, Pill, Switch, Tag } from '@deepseek-ai/dsh-client-ui-primitives'
import { Plus, Search, Trash } from 'lucide-react'
import type { UsageTranslate } from './format.js'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageModelPrice, UsagePeak, UsagePrice, UsageRates, UsageWindow } from '../../../contracts/usage.js'
import type { UsageState } from './state.js'
import { isMinute, minuteText, parseMinute } from './format.js'
import { cx, Group } from './ui.js'
import css from './usage.module.css'

const RATE_FIELDS = [
  { key: 'input', label: '输入' },
  { key: 'output', label: '输出' },
  { key: 'cacheRead', label: '缓存读' },
  { key: 'cacheWrite', label: '缓存写' },
] as const

const EMPTY: UsageRates = { input: '0', output: '0', cacheRead: '0', cacheWrite: '0' }
const NEW_WINDOW: UsageWindow = { weekdays: [0, 1, 2, 3, 4], startMinute: 540, endMinute: 720 }
const WEEKDAYS = ['一', '二', '三', '四', '五', '六', '日']

interface Draft {
  rates: UsageRates
  peak: UsagePeak | null
  /** Every window the Server stored, edited as text so an invalid time is shown, not guessed. */
  windows: { from: string; to: string }[]
}

function draftOf(entry: UsageModelPrice): Draft {
  const peak = entry.versions[0]?.peak ?? null
  return {
    rates: entry.versions[0]?.rates ?? EMPTY,
    peak,
    windows: peak === null ? [] : peak.windows.map(window => ({ from: minuteText(window.startMinute), to: minuteText(window.endMinute) })),
  }
}

/** An entry with no version, or one whose four rates are all zero, cannot produce cost. */
function isAnomaly(entry: UsageModelPrice): boolean {
  const latest = entry.versions[0]
  if (latest === undefined) return true
  return Object.values(latest.rates).every(rate => Number(rate) === 0)
}

function problemOf(draft: Draft, t: UsageTranslate): string | null {
  if (draft.peak === null) return null
  const invalid = draft.windows.some(window => !isMinute(window.from) || !isMinute(window.to)
    || parseMinute(window.from, 0) === parseMinute(window.to, 0))
  return invalid ? t('峰段时间格式应为 HH:MM，且开始与结束不能相同') : null
}

/**
 * Every model starts at zero and is priced by hand. The list leads with the
 * question worth asking — is anything still unpriced? — then one compact line
 * per model. A draft survives collapsing the editor, so an accidental click
 * never discards typed rates.
 */
export function PricesEditor({ host, t, state }: { host: OnboardingHostApi, t: UsageTranslate, state: UsageState }) {
  const prices = state.settings?.prices ?? []
  const [query, setQuery] = useState('')
  const [onlyAnomaly, setOnlyAnomaly] = useState(false)
  const [open, setOpen] = useState<string | null>(null)
  const [drafts, setDrafts] = useState<Record<string, Draft>>({})
  const [saved, setSaved] = useState<Record<string, string>>({})
  const priced = prices.filter(entry => !isAnomaly(entry)).length
  const anomalies = prices.length - priced
  const trimmed = query.trim().toLowerCase()
  const visible = prices.filter(entry => {
    if (onlyAnomaly && !isAnomaly(entry)) return false
    return trimmed === '' || entry.model.toLowerCase().includes(trimmed)
  })
  const change = (model: string, draft: Draft) => {
    setDrafts(current => ({ ...current, [model]: draft }))
    setSaved(current => {
      if (!(model in current)) return current
      const next = { ...current }
      delete next[model]
      return next
    })
  }
  const discard = (model: string) => {
    setDrafts(current => {
      if (!(model in current)) return current
      const next = { ...current }
      delete next[model]
      return next
    })
  }
  const save = async (entry: UsageModelPrice) => {
    const draft = drafts[entry.model] ?? draftOf(entry)
    const peak = draft.peak
    // Windows the editor does not show are never dropped: the Server may hold several.
    const windows: UsageWindow[] = peak === null ? [] : draft.windows.map((window, index) => ({
      weekdays: peak.windows[index]?.weekdays ?? NEW_WINDOW.weekdays,
      startMinute: parseMinute(window.from, -1),
      endMinute: parseMinute(window.to, -1),
    }))
    const payload: UsagePrice = {
      model: entry.model,
      rates: draft.rates,
      peak: peak === null ? null : { rates: peak.rates, timeZone: peak.timeZone, windows },
    }
    const version = await state.runResult(() => host.usageSavePrice(payload))
    if (version === null) return
    discard(entry.model)
    setSaved(current => ({ ...current, [entry.model]: t('已保存 · {time}', { time: new Date(version.effectiveAt).toLocaleTimeString('zh-CN') }) }))
  }
  return <div className={css.group}>
    <Group title={t('模型定价')} aside={<>
      {t('{total} 个模型 · 已定价 {priced}', { total: String(prices.length), priced: String(priced) })}
      {anomalies > 0 ? <> · <span className={css.priceWarn}>{t('异常 {count}', { count: String(anomalies) })}</span></> : null}
    </>}>
      <div className={css.row}>
        <Input className={cx(css.searchInput)} icon={<Search size={14} />} value={query}
          placeholder={t('搜索模型…')} aria-label={t('搜索模型')}
          onChange={event => { setQuery(event.target.value) }} />
        <Pill active={onlyAnomaly} aria-pressed={onlyAnomaly} onClick={() => { setOnlyAnomaly(!onlyAnomaly) }}>{t('只看异常')}</Pill>
      </div>
      <p className={css.hint}>{t('单价按人民币每百万 Token。修改只影响之后产生的费用；第一次定价会为这个模型此前未计价的用量补算一次。')}</p>
      {prices.length === 0 ? <p className={css.empty}>{t('还没有产生用量的模型。')}</p> : null}
      {prices.length > 0 && visible.length === 0 ? <p className={css.empty}>{t('无匹配项')}</p> : null}
      <div>
        {visible.map(entry => {
          const draft = drafts[entry.model] ?? draftOf(entry)
          const dirty = JSON.stringify(draft) !== JSON.stringify(draftOf(entry))
          return <PriceRow key={entry.model} entry={entry} draft={draft} dirty={dirty} saved={saved[entry.model]}
            open={open === entry.model} busy={state.busy} t={t}
            onToggle={() => { setOpen(open === entry.model ? null : entry.model) }}
            onChange={next => { change(entry.model, next) }}
            onDiscard={() => { discard(entry.model) }}
            onSave={() => { void save(entry) }} />
        })}
      </div>
    </Group>
  </div>
}

function PriceRow({ entry, draft, dirty, saved, open, busy, t, onToggle, onChange, onDiscard, onSave }: {
  entry: UsageModelPrice
  draft: Draft
  dirty: boolean
  saved: string | undefined
  open: boolean
  busy: boolean
  t: UsageTranslate
  onToggle: () => void
  onChange: (draft: Draft) => void
  onDiscard: () => void
  onSave: () => void
}) {
  const latest = entry.versions[0]
  const anomaly = isAnomaly(entry)
  const problem = problemOf(draft, t)
  const editRate = (rates: UsageRates, key: keyof UsageRates, value: string): UsageRates | null => {
    if (!/^\d*(?:\.\d*)?$/.test(value)) return null
    return { ...rates, [key]: value === '' ? '0' : value }
  }
  const togglePeak = (enabled: boolean) => {
    onChange(enabled
      ? { rates: draft.rates, peak: { rates: { ...draft.rates }, timeZone: 'Asia/Shanghai', windows: [NEW_WINDOW] }, windows: [{ from: minuteText(NEW_WINDOW.startMinute), to: minuteText(NEW_WINDOW.endMinute) }] }
      : { ...draft, peak: null, windows: [] })
  }
  const editWindow = (index: number, field: 'from' | 'to', value: string) => {
    onChange({ ...draft, windows: draft.windows.map((window, at) => at === index ? { ...window, [field]: value } : window) })
  }
  const peak = draft.peak
  return <>
    <div className={open ? `${css.priceRow} ${css.priceRowOpen}` : css.priceRow}>
      <button type="button" className={css.priceMain} aria-expanded={open} onClick={onToggle} title={entry.model}>
        <span className={css.priceName}>{entry.model}</span>
        {latest === undefined
          ? <span className={css.priceWarn}>{t('尚未定价 · 用量按 ¥0 计入')}</span>
          : anomaly
            ? <span className={css.priceWarn}>{t('单价全为 0 · 用量按 ¥0 计入')}</span>
            : <span className={css.priceRates}>
              <span>{t('入')} <b>{shortRate(latest.rates.input)}</b></span>
              <span>{t('出')} <b>{shortRate(latest.rates.output)}</b></span>
              <span>{t('缓读')} <b>{shortRate(latest.rates.cacheRead)}</b></span>
              <span>{t('缓写')} <b>{shortRate(latest.rates.cacheWrite)}</b></span>
              {latest.peak === null ? null : <span>{t('含峰谷价')}</span>}
            </span>}
        {dirty ? <Tag tone="warning">{t('未保存')}</Tag> : null}
      </button>
      <Button variant="outline" size="sm" aria-expanded={open} onClick={onToggle}>
        {open ? t('收起') : latest === undefined || anomaly ? t('定价') : t('编辑')}
      </Button>
    </div>
    {open ? <div className={css.editor}>
      <div className={css.grid4}>
        {RATE_FIELDS.map(field => <label key={field.key} className={css.field}>
          <span className={css.fieldLabel}>{t(field.label)}</span>
          <Input className={cx(css.rateInput)} inputMode="decimal" value={draft.rates[field.key]}
            aria-label={`${entry.model} ${t(field.label)}`}
            onChange={event => {
              const next = editRate(draft.rates, field.key, event.target.value)
              if (next !== null) onChange({ ...draft, rates: next })
            }} />
        </label>)}
      </div>
      <div className={css.switchRow}>
        <span>
          <span className={css.switchText}>{t('启用峰谷价')}</span>
          <span className={css.switchDesc}>{t('峰段按峰价计费，其余时间按平价')}</span>
        </span>
        <Switch checked={peak !== null} label={t('启用峰谷价')} onChange={togglePeak} />
      </div>
      {peak === null ? null : <>
        <div className={css.grid4}>
          {RATE_FIELDS.map(field => <label key={field.key} className={css.field}>
            <span className={css.fieldLabel}>{t('峰价')} {t(field.label)}</span>
            <Input className={cx(css.rateInput)} inputMode="decimal" value={peak.rates[field.key]}
              aria-label={`${entry.model} ${t('峰价')} ${t(field.label)}`}
              onChange={event => {
                const next = editRate(peak.rates, field.key, event.target.value)
                if (next !== null) onChange({ ...draft, peak: { ...peak, rates: next } })
              }} />
          </label>)}
        </div>
        <div className={css.windows}>
          {draft.windows.map((window, index) => <div key={index} className={css.windowRow}>
            <Input className={cx(css.timeInput)} value={window.from} aria-label={`${t('峰段开始')} ${String(index + 1)}`}
              aria-invalid={!isMinute(window.from)} onChange={event => { editWindow(index, 'from', event.target.value) }} />
            <span className={css.dateSep} aria-hidden="true">→</span>
            <Input className={cx(css.timeInput)} value={window.to} aria-label={`${t('峰段结束')} ${String(index + 1)}`}
              aria-invalid={!isMinute(window.to)} onChange={event => { editWindow(index, 'to', event.target.value) }} />
            <span className={css.windowDays}>
              {(peak.windows[index]?.weekdays ?? NEW_WINDOW.weekdays).map(day => WEEKDAYS[day]).join(' ')} · {peak.timeZone}
            </span>
            {draft.windows.length > 1 ? <Button variant="ghost" size="sm" icon={<Trash size={14} />} aria-label={t('删除峰段')}
              onClick={() => { onChange({ ...draft, windows: draft.windows.filter((_, at) => at !== index) }) }} /> : null}
          </div>)}
          <div>
            <Button variant="ghost" size="sm" icon={<Plus size={14} />} onClick={() => {
              onChange({ ...draft, windows: [...draft.windows, { from: minuteText(NEW_WINDOW.startMinute), to: minuteText(NEW_WINDOW.endMinute) }] })
            }}>{t('添加峰段')}</Button>
          </div>
        </div>
      </>}
      {problem === null ? null : <p className={css.error} role="alert">{problem}</p>}
      <div className={css.editorActions}>
        <p className={saved === undefined ? css.status : `${css.status} ${css.statusOk}`} role="status">
          {saved ?? (latest === undefined ? t('首次定价会补算历史') : t('已有 {count} 个价格版本', { count: String(entry.versions.length) }))}
        </p>
        <div className={css.row}>
          {dirty ? <Button variant="ghost" size="sm" disabled={busy} onClick={onDiscard}>{t('放弃更改')}</Button> : null}
          <Button variant="primary" size="sm" disabled={busy || !dirty || problem !== null} onClick={onSave}>
            {busy ? t('正在保存…') : t('保存')}
          </Button>
        </div>
      </div>
    </div> : null}
  </>
}

/** Two decimals keep the four columns aligned; a smaller nonzero rate shows as
 * two significant digits instead of a row of zeros. */
function shortRate(rate: string): string {
  const value = Number(rate)
  if (!Number.isFinite(value) || value === 0) return '0'
  if (value >= 0.01) return value.toFixed(2)
  return Number(value.toPrecision(2)).toString()
}
