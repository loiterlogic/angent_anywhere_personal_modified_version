import { useId, useState } from 'react'
import type { UsageTranslate } from './format.js'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageTool } from '../../../contracts/usage.js'
import { useUsage } from './state.js'
import { Overview } from './overview.js'
import { UsageTab } from './usage-tab.js'
import { PricesEditor } from './prices.js'
import { DisplayEditor } from './display-editor.js'
import { ScopeBar } from './filters.js'
import { UsageTabs } from './controls.js'
import { readPref, writePref } from './prefs.js'
import { count, money, timeText } from './format.js'
import css from './usage.module.css'

const TABS = [
  { value: 'overview', label: '概览' },
  { value: 'usage', label: '用量' },
  { value: 'prices', label: '定价' },
  { value: 'display', label: '显示' },
] as const
type Tab = typeof TABS[number]['value']
const TAB_VALUES = TABS.map(tab => tab.value)

/**
 * The single usage entry: settings → 用量与费用. Scope sticks to the top, the
 * four tabs split by question rather than by data shape, and each tab leads
 * with the answer before its detail.
 */
export function UsageSection({ host, t }: { host: OnboardingHostApi, t: UsageTranslate }) {
  const state = useUsage(host, true)
  // The settings shell remounts the section on open; the last tab is a view
  // preference, so it is remembered, and the period with it.
  const [tab, setTab] = useTab()
  const id = useId()
  const { report, base, settings } = state
  if (report === null || settings === null) return <section className={css.section}>
    <div className={css.body}>
      {state.error === null
        ? <p className={css.loading} role="status">{t('正在读取用量…')}</p>
        : <>
          <p className={css.error} role="alert">{state.error}</p>
          <div><button type="button" className={css.retry} onClick={() => void state.reload()}>{t('重试')}</button></div>
        </>}
    </div>
  </section>
  // One row at a time per dimension; selecting the pressed row again clears it.
  const pick = (key: 'model' | 'tool' | 'project', value: string) => {
    const current = state.filters[key] ?? []
    const next = current.includes(value) ? [] : [value]
    state.setFilters({ ...state.filters, [key]: next.length === 0 ? undefined : next })
  }
  // A costly session is the closest the report gets to one session: its own
  // project and tool together.
  const pickSession = (project: string, tool: UsageTool) => {
    state.setFilters({ ...state.filters, project: [project], tool: [tool] })
  }
  const stale = state.error !== null
  return <section className={css.section} aria-busy={state.loading}>
    <ScopeBar filters={state.filters} report={report} refreshing={state.refreshing}
      onChange={filters => {
        if (filters.period !== undefined) writePref('agents-anywhere.usage.period', filters.period)
        state.setFilters(filters)
      }} onReload={() => void state.reload()} t={t} />
    <UsageTabs items={TABS} value={tab} onChange={setTab} label={t('用量与费用')} />
    {stale ? <div className={css.banner}><p className={css.error} role="alert">
      {state.error} · {t('以下数据读取于 {time}', { time: state.updatedAt === null ? '—' : timeText(new Date(state.updatedAt).toISOString(), settings.display.timeZone) })}
    </p></div> : null}
    {state.actionError === null ? null : <div className={css.banner}><p className={css.error} role="alert">{state.actionError}</p></div>}
    {state.notice === null ? null : <div className={css.banner}><p className={css.notice} role="status">{state.notice}</p></div>}
    <div id={`${id}-panel`} role="tabpanel" aria-labelledby={`${id}-${tab}`} className={css.body}>
      {tab === 'overview' ? <Overview report={report} base={base ?? report} filters={state.filters} onPick={pick} t={t} /> : null}
      {tab === 'usage' ? <UsageTab report={report} host={host} state={state} onPickSession={pickSession} t={t} /> : null}
      {tab === 'prices' ? <PricesEditor host={host} t={t} state={state} /> : null}
      {tab === 'display' ? <DisplayEditor host={host} t={t} state={state} /> : null}
    </div>
    <p className={css.foot}>
      {state.updatedAt === null ? '' : t('最后更新 {time}', { time: timeText(new Date(state.updatedAt).toISOString(), settings.display.timeZone) })}
      {' · '}{count(report.totals.tokens)} {t('Token')} · {money(report.totals.costCny)} · {count(report.totals.calls)} {t('调用')}
    </p>
  </section>
}

function useTab(): [Tab, (tab: Tab) => void] {
  const [tab, setTab] = useState<Tab>(() => readPref('agents-anywhere.usage.tab', TAB_VALUES, 'overview'))
  return [tab, (next: Tab) => {
    writePref('agents-anywhere.usage.tab', next)
    setTab(next)
  }]
}
