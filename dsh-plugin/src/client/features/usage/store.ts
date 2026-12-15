import { useCallback, useEffect, useSyncExternalStore } from 'react'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { UsageReport, UsageSession, UsageSettings } from '../../../contracts/usage.js'

/**
 * One shared read per fact for every ambient surface. The sidebar rows, the
 * composer strip, each turn's cost and the peak reminder used to poll the same
 * endpoints separately; the Host is the only store and each aggregate costs a
 * round trip, so one reader with one timer keeps the surfaces consistent.
 * A failed read keeps the last good answer and reports the failure instead of
 * making the rows disappear.
 */

export interface TodaySnapshot { settings: UsageSettings; report: UsageReport; at: number }
export interface TodayState { snapshot: TodaySnapshot | null; error: string | null; loading: boolean }
export interface SessionState { session: UsageSession | null; error: string | null; loading: boolean }

const TODAY_INTERVAL_MS = 60_000
const SESSION_INTERVAL_MS = 30_000
const EMPTY_TODAY: TodayState = { snapshot: null, error: null, loading: false }
const EMPTY_SESSION: SessionState = { session: null, error: null, loading: false }

let today: TodayState = EMPTY_TODAY
let todayHost: OnboardingHostApi | null = null
let todayReading: Promise<void> | null = null
let todayAgain = false
let todayTimer: ReturnType<typeof setTimeout> | null = null
let todayRefs = 0
const todayListeners = new Set<() => void>()

function publishToday(next: TodayState): void {
  today = next
  for (const listener of todayListeners) listener()
}

function scheduleToday(): void {
  if (todayTimer !== null || todayRefs === 0) return
  todayTimer = setTimeout(() => {
    todayTimer = null
    if (todayHost !== null) void readToday(todayHost)
  }, TODAY_INTERVAL_MS)
}

async function readToday(host: OnboardingHostApi): Promise<void> {
  if (todayReading !== null) return todayReading
  publishToday({ ...today, loading: true })
  todayReading = (async () => {
    try {
      const [settings, report] = await Promise.all([host.usageSettings(), host.usageReport({ period: 'today' })])
      publishToday({ snapshot: { settings, report, at: Date.now() }, error: null, loading: false })
    } catch (cause) {
      publishToday({ ...today, loading: false, error: cause instanceof Error ? cause.message : '读取今日用量失败。' })
    } finally {
      todayReading = null
      if (todayAgain) { todayAgain = false; void readToday(host) } else scheduleToday()
    }
  })()
  return todayReading
}

/** Re-read today after a write or when the window comes back; a read in flight is followed by one more. */
export function refreshToday(host: OnboardingHostApi): void {
  if (todayReading !== null) { todayAgain = true; return }
  void readToday(host)
}

function subscribeToday(listener: () => void): () => void {
  todayListeners.add(listener)
  return () => { todayListeners.delete(listener) }
}

const getToday = (): TodayState => today

/** Today's report and the display settings, read once for every ambient surface. */
export function useToday(host: OnboardingHostApi): TodayState {
  useEffect(() => {
    todayHost = host
    todayRefs += 1
    if (today.snapshot === null) void readToday(host)
    const view = document.defaultView
    const onReturn = () => { if (!document.hidden) refreshToday(host) }
    document.addEventListener('visibilitychange', onReturn)
    view?.addEventListener('focus', onReturn)
    scheduleToday()
    return () => {
      todayRefs -= 1
      document.removeEventListener('visibilitychange', onReturn)
      view?.removeEventListener('focus', onReturn)
      if (todayRefs === 0 && todayTimer !== null) { clearTimeout(todayTimer); todayTimer = null }
    }
  }, [host])
  return useSyncExternalStore(subscribeToday, getToday, getToday)
}

interface SessionEntry {
  state: SessionState
  refs: number
  timer: ReturnType<typeof setTimeout> | null
  reading: Promise<void> | null
  listeners: Set<() => void>
}

const sessionEntries = new Map<string, SessionEntry>()

function entryFor(key: string): SessionEntry {
  const existing = sessionEntries.get(key)
  if (existing !== undefined) return existing
  const entry: SessionEntry = { state: EMPTY_SESSION, refs: 0, timer: null, reading: null, listeners: new Set() }
  sessionEntries.set(key, entry)
  return entry
}

function publishSession(entry: SessionEntry, next: SessionState): void {
  entry.state = next
  for (const listener of entry.listeners) listener()
}

function readSession(key: string, host: OnboardingHostApi, sessionId: string): Promise<void> {
  const entry = entryFor(key)
  if (entry.reading !== null) return entry.reading
  publishSession(entry, { ...entry.state, loading: true })
  entry.reading = (async () => {
    try {
      const session = await host.usageSession({ tool: 'dsh', sessionId })
      publishSession(entry, { session, error: null, loading: false })
    } catch (cause) {
      publishSession(entry, { ...entry.state, loading: false, error: cause instanceof Error ? cause.message : '读取会话用量失败。' })
    } finally {
      entry.reading = null
      if (entry.refs === 0) { sessionEntries.delete(key); return }
      if (entry.timer === null) {
        entry.timer = setTimeout(() => {
          entry.timer = null
          if (entry.refs > 0) void readSession(key, host, sessionId)
        }, SESSION_INTERVAL_MS)
      }
    }
  })()
  return entry.reading
}

/**
 * One session's own totals. A DSH session is recorded by the Connector under
 * the same native id, so every strip in the session shares one read and one
 * timer, and nothing is read while no surface is mounted.
 */
export function useSessionUsage(host: OnboardingHostApi, sessionId: string | null, active: boolean): SessionState {
  const key = sessionId === null || !active ? null : `dsh:${sessionId}`
  const subscribe = useCallback((listener: () => void) => {
    if (key === null) return () => undefined
    const entry = entryFor(key)
    entry.listeners.add(listener)
    return () => { entry.listeners.delete(listener) }
  }, [key])
  const snapshot = useCallback(() => (key === null ? EMPTY_SESSION : entryFor(key).state), [key])
  const state = useSyncExternalStore(subscribe, snapshot, snapshot)
  useEffect(() => {
    if (key === null || sessionId === null) return
    const entry = entryFor(key)
    entry.refs += 1
    if (entry.state.session === null && entry.reading === null) void readSession(key, host, sessionId)
    return () => {
      entry.refs -= 1
      if (entry.refs > 0) return
      if (entry.timer !== null) { clearTimeout(entry.timer); entry.timer = null }
      if (entry.reading === null) sessionEntries.delete(key)
    }
  }, [key, host, sessionId])
  return state
}
