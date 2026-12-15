import { useState } from 'react'
import type { UsageTranslate } from './format.js'
import type { UsageFilters, UsageRankItem, UsageReport } from '../../../contracts/usage.js'
import { byTokens, count, money, percent, projectName, tokens } from './format.js'
import { DimensionSwitch } from './filters.js'
import { Trend, trendSeries } from './chart.js'
import { Group } from './ui.js'
import css from './usage.module.css'

type Dimension = 'model' | 'project' | 'tool'

/** How many keys a ranking shows before the rest is folded into one row. */
const TOP = 5

/**
 * Tokens are the measurement this view leads with: the headline is the period's
 * token total, the rows say what it is made of, and the amount follows as a
 * derived fact. Everything below the headline is detail.
 */
export function Overview({ report, base, filters, onPick, t }: {
  report: UsageReport
  /** The same period without the ranking filters, so the ranking stays whole while one row is selected. */
  base: UsageReport
  filters: UsageFilters
  onPick: (key: Dimension, value: string) => void
  t: UsageTranslate
}) {
  const series = trendSeries(report, t)
  return <>
    <Hero report={report} t={t} />
    {series.points.length === 0 ? null
      : <Group title={series.weekly ? t('每周 Token') : t('每日 Token')}><Trend series={series} t={t} /></Group>}
    <StatRows report={report} t={t} />
    <Rankings base={base} filters={filters} onPick={onPick} t={t} />
  </>
}

function Hero({ report, t }: { report: UsageReport, t: UsageTranslate }) {
  const totals = report.totals
  const range = report.fromDate === null || report.toDate === null ? t('全部时间')
    : report.fromDate === report.toDate ? report.fromDate : `${report.fromDate} – ${report.toDate}`
  return <div className={css.hero}>
    <span className={css.heroLabel}>{t('Token')} · {range}</span>
    <div className={css.heroValue}>{count(totals.tokens)}</div>
    <span className={css.heroMeta}>
      {money(totals.costCny)} · {count(totals.calls)} {t('调用')} · {t('缓存命中率')} {percent(report.cacheHitRate)}
    </span>
  </div>
}

function StatRows({ report, t }: { report: UsageReport, t: UsageTranslate }) {
  const totals = report.totals
  const cache = (totals.cacheReadTokens ?? 0) + (totals.cacheWriteTokens ?? 0)
  const calls = totals.calls ?? 0
  const replies = totals.replies ?? 0
  const toolDetail = totals.fileReads === null && totals.fileEdits === null && totals.shellCommands === null ? '' : [
    totals.fileReads === null ? null : `${t('读文件')} ${count(totals.fileReads)}`,
    totals.fileEdits === null ? null : `${t('改文件')} ${count(totals.fileEdits)}`,
    totals.shellCommands === null ? null : `${t('命令')} ${count(totals.shellCommands)}`,
  ].filter(part => part !== null).join(' · ')
  return <div className={css.stats}>
    <StatRow label={t('输入')} value={tokens(totals.inputTokens)} detail=""
      note={totals.reasoningTokens === null ? null : `${t('推理')} ${tokens(totals.reasoningTokens)}`} />
    <StatRow label={t('输出')} value={tokens(totals.outputTokens)} detail="" note={null} />
    <StatRow label={t('缓存')} value={`${t('读')} ${tokens(totals.cacheReadTokens)}`}
      detail={`${t('写')} ${tokens(totals.cacheWriteTokens)}`}
      note={cache === 0 ? null : `${t('命中')} ${percent(report.cacheHitRate)}`} />
    <StatRow label={t('工具调用')} value={count(totals.toolCalls)} detail={toolDetail} note={null} />
    <StatRow label={t('回复')} value={count(totals.replies)}
      detail={replies === 0 ? '' : `${t('平均 {count} 次调用 / 轮', { count: (calls / replies).toFixed(1) })}`} note={null} />
    <StatRow label={t('花费')} value={money(totals.costCny)}
      detail={report.averageCostCny === null ? '' : `${t('单次均价')} ${money(report.averageCostCny)}`} note={null} quiet />
  </div>
}

function StatRow({ label, value, detail, note, quiet = false }: {
  label: string, value: string, detail: string, note: string | null; quiet?: boolean
}) {
  return <div className={quiet ? `${css.statRow} ${css.quiet}` : css.statRow}>
    <span className={css.statKey}>{label}</span>
    <span className={css.statValue}>{value}{detail === '' ? null : <span className={css.statDetail}>{detail}</span>}</span>
    {note === null ? <span /> : <span className={css.statNote}>{note}</span>}
  </div>
}

function Rankings({ base, filters, onPick, t }: {
  base: UsageReport
  filters: UsageFilters
  onPick: (key: Dimension, value: string) => void
  t: UsageTranslate
}) {
  const [dimension, setDimension] = useState<Dimension>('model')
  const [expanded, setExpanded] = useState(false)
  const items = byTokens(dimension === 'model' ? base.rankings.models
    : dimension === 'project' ? base.rankings.projects : base.rankings.tools)
  const chosen = dimension === 'model' ? filters.model ?? []
    : dimension === 'project' ? filters.project ?? [] : filters.tool ?? []
  const max = items.reduce((value, item) => Math.max(value, item.tokens), 0)
  const top = items.slice(0, TOP)
  const rest = items.slice(TOP)
  const restTokens = rest.reduce((value, item) => value + item.tokens, 0)
  const restCost = rest.reduce((value, item) => value + Number(item.costCny), 0)
  const width = (value: number) => `${max > 0 ? Math.max(1, value / max * 100) : 0}%`
  return <Group title={t('排行')} aside={<DimensionSwitch value={dimension} onChange={setDimension} t={t} />}>
    {items.length === 0 ? <p className={css.empty}>{t('这段时间没有用量。')}</p> : <div className={css.rank}>
      {top.map(item => <RankRow key={item.key} item={item} dimension={dimension} selected={chosen.includes(item.key)}
        child={false} width={width(item.tokens)} onPick={onPick} t={t} />)}
      {rest.length > 0 ? <>
        <button type="button" className={`${css.rankRow} ${css.rankOther}`} aria-expanded={expanded}
          onClick={() => { setExpanded(!expanded) }} title={`${t('其他')} · ${tokens(restTokens)} ${t('Token')} · ${money(String(restCost))}`}>
          <span className={css.rankName}>{t('其他')} · {rest.length}</span>
          <span className={css.rankTrack}><span className={css.rankFill} style={{ width: width(restTokens) }} /></span>
          <span className={css.rankValue}><b>{tokens(restTokens)}</b><small>{money(String(restCost))}</small></span>
        </button>
        {expanded ? rest.map(item => <RankRow key={item.key} item={item} dimension={dimension} selected={chosen.includes(item.key)}
          child width={width(item.tokens)} onPick={onPick} t={t} />) : null}
      </> : null}
    </div>}
  </Group>
}

function RankRow({ item, dimension, selected, child, width, onPick, t }: {
  item: UsageRankItem
  dimension: Dimension
  selected: boolean
  child: boolean
  width: string
  onPick: (key: Dimension, value: string) => void
  t: UsageTranslate
}) {
  return <button type="button" className={child ? `${css.rankRow} ${css.rankChild}` : css.rankRow}
    aria-pressed={selected} onClick={() => { onPick(dimension, item.key) }}
    title={`${item.key} · ${tokens(item.tokens)} ${t('Token')} · ${money(item.costCny)} · ${count(item.calls)} ${t('调用')}`}>
    <span className={css.rankName}>{dimension === 'project' ? projectName(item.key) : item.key}</span>
    <span className={css.rankTrack}><span className={css.rankFill} style={{ width }} /></span>
    <span className={css.rankValue}><b>{tokens(item.tokens)}</b><small>{money(item.costCny)}</small></span>
  </button>
}
