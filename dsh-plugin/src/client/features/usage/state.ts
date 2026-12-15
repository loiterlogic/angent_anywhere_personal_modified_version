import { useCallback, useEffect, useRef, useState } from 'react'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageFilters, UsageReport, UsageSettings } from '../../../contracts/usage.js'
import { readPref } from './prefs.js'
import { refreshToday } from './store.js'

export interface UsageState {
  settings: UsageSettings | null
  report: UsageReport | null
  /** The same period without the ranking filters, so a ranking stays whole while one row is selected. */
  base: UsageReport | null
  /** The first read for the current filter set; nothing is shown yet. */
  loading: boolean
  /** A read is in flight while an earlier answer is on screen. */
  refreshing: boolean
  /** When the answer on screen was read, so a stale cache never claims to be current. */
  updatedAt: number | null
  error: string | null
  filters: UsageFilters
  setFilters: (filters: UsageFilters) => void
  reload: () => Promise<void>
  run: (action: () => Promise<unknown>) => Promise<boolean>
  runResult: <T>(action: () => Promise<T>) => Promise<T | null>
  busy: boolean
  actionError: string | null
  notice: string | null
  setNotice: (notice: string | null) => void
}

const PERIODS = ['today', '7d', '30d', '90d', 'all'] as const

/**
 * Last-good reads per filter set. The panel remounts whenever the settings
 * section is reopened, and a fresh aggregate over the whole account takes
 * seconds; showing the previous answer first makes reopening instant.
 */
const reportCache = new Map<string, { report: UsageReport, base: UsageReport, settings: UsageSettings, at: number }>()

function cacheKey(filters: UsageFilters): string {
  const parts = Object.entries(filters)
    .filter(([, value]) => value !== undefined)
    .map(([key, value]) => `${key}=${Array.isArray(value) ? value.slice().sort().join(',') : String(value)}`)
    .sort()
  return parts.join('&')
}

/** The three ranking dimensions; narrowing on one of them must not collapse its own list. */
function narrowed(filters: UsageFilters): boolean {
  return (filters.model?.length ?? 0) > 0 || (filters.tool?.length ?? 0) > 0 || (filters.project?.length ?? 0) > 0
}

function withoutRankingFilters(filters: UsageFilters): UsageFilters {
  return {
    ...(filters.period !== undefined ? { period: filters.period } : {}),
    ...(filters.fromDate !== undefined ? { fromDate: filters.fromDate } : {}),
    ...(filters.toDate !== undefined ? { toDate: filters.toDate } : {}),
    ...(filters.timeZone !== undefined ? { timeZone: filters.timeZone } : {}),
    ...(filters.channel !== undefined ? { channel: filters.channel } : {}),
    ...(filters.group !== undefined ? { group: filters.group } : {}),
  }
}

/**
 * One shared reader for the settings section and the ambient surfaces: the
 * Server is the only store, so every surface re-reads it after a write.
 */
export function useUsage(host: OnboardingHostApi, active: boolean): UsageState {
  const [settings, setSettings] = useState<UsageSettings | null>(null)
  const [report, setReport] = useState<UsageReport | null>(null)
  const [base, setBase] = useState<UsageReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [refreshing, setRefreshing] = useState(false)
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [filters, setFilters] = useState<UsageFilters>(() => ({ period: readPref('agents-anywhere.usage.period', PERIODS, '7d') }))
  const [busy, setBusy] = useState(false)
  const [actionError, setActionError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const request = useRef(0)
  const filtersRef = useRef(filters)
  filtersRef.current = filters

  const load = useCallback(async () => {
    const id = ++request.current
    const current = filtersRef.current
    const key = cacheKey(current)
    // Show the last answer for this filter set while the new one is in flight.
    const cached = reportCache.get(key)
    if (cached !== undefined) {
      setReport(cached.report); setBase(cached.base); setSettings(cached.settings); setUpdatedAt(cached.at)
    }
    setLoading(cached === undefined)
    setRefreshing(true)
    try {
      const [nextSettings, nextReport, narrowedBase] = await Promise.all([
        host.usageSettings(),
        host.usageReport(current),
        narrowed(current) ? host.usageReport(withoutRankingFilters(current)).catch(() => null) : Promise.resolve(null),
      ])
      if (id !== request.current) return
      const nextBase = narrowedBase ?? nextReport
      const at = Date.now()
      setSettings(nextSettings)
      setReport(nextReport)
      setBase(nextBase)
      setUpdatedAt(at)
      reportCache.set(key, { report: nextReport, base: nextBase, settings: nextSettings, at })
      setError(null)
    } catch (cause) {
      if (id === request.current) setError(cause instanceof Error ? cause.message : '读取用量失败。')
    } finally {
      if (id === request.current) { setLoading(false); setRefreshing(false) }
    }
  }, [host])

  // A new filter set is a new read; the initial mount reads once through it.
  useEffect(() => { if (active) void load() }, [active, filters, load])

  useEffect(() => {
    if (!active) return
    // The Connector pushes new facts on its own schedule; a slow poll keeps the
    // panel close to the Server without a subscription protocol.
    const timer = setInterval(() => { if (!document.hidden) void load() }, 60_000)
    const visible = () => { if (!document.hidden) void load() }
    document.addEventListener('visibilitychange', visible)
    return () => { clearInterval(timer); document.removeEventListener('visibilitychange', visible); request.current++ }
  }, [active, load])

  const perform = async <T,>(action: () => Promise<T>): Promise<{ ok: boolean, value: T | null }> => {
    setBusy(true); setActionError(null); setNotice(null)
    // A price or display change makes every cached answer stale.
    reportCache.clear()
    try {
      const value = await action()
      await load()
      // The ambient surfaces read today's totals from their own shared reader.
      refreshToday(host)
      return { ok: true, value }
    } catch (cause) {
      setActionError(cause instanceof Error ? cause.message : '操作失败，请重试。')
      return { ok: false, value: null }
    } finally { setBusy(false) }
  }

  return {
    settings, report, base, loading, refreshing, updatedAt, error, filters, setFilters, reload: load,
    run: async action => (await perform(action)).ok,
    runResult: async action => (await perform(action)).value,
    busy, actionError, notice, setNotice,
  }
}
