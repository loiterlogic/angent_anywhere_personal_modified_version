/** Money and token rendering shared by every usage surface. */

/** Usage copy is looked up dynamically (period, widget and rate labels), so the
 * call site is typed loosely and the catalog still decides what exists. */
export type UsageTranslate = (key: string, params?: Record<string, string>) => string

const MONEY = new Intl.NumberFormat('zh-CN', { minimumFractionDigits: 2, maximumFractionDigits: 2 })
const INTEGER = new Intl.NumberFormat('zh-CN')
const UNITS = [{ base: 1e9, suffix: 'B' }, { base: 1e6, suffix: 'M' }, { base: 1e3, suffix: 'K' }] as const

/** CNY only: the Server keeps every amount as a decimal string. The sign leads
 * the currency mark, so a refund reads `-¥1.00` rather than `¥-1.00`. */
export function money(value: string | number | null | undefined): string {
  const amount = Number(value ?? 0)
  if (!Number.isFinite(amount)) return '¥0.00'
  const sign = amount < 0 ? '-' : ''
  const absolute = Math.abs(amount)
  if (absolute !== 0 && absolute < 0.01) return `${sign}¥${absolute.toFixed(4)}`
  return `${sign}¥${MONEY.format(absolute)}`
}

export function tokens(value: number | null | undefined): string {
  const count = Number(value ?? 0)
  if (!Number.isFinite(count)) return '0'
  const sign = count < 0 ? '-' : ''
  const absolute = Math.abs(count)
  if (absolute < 1000) return `${sign}${String(Math.round(absolute))}`
  for (let index = 0; index < UNITS.length; index += 1) {
    const { base, suffix } = UNITS[index]!
    if (absolute < base) continue
    const scaled = absolute / base
    const text = scaled.toFixed(scaled >= 100 ? 0 : scaled >= 10 ? 1 : 2)
    // 999,999 rounds to 1000K at K's own precision; the next unit says it properly.
    if (Number(text) >= 1000 && index > 0) continue
    return `${sign}${text}${suffix}`
  }
  return `${sign}${String(Math.round(absolute))}`
}

export function percent(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—'
  return `${(value * 100).toFixed(1)}%`
}

export function count(value: number | null | undefined): string {
  if (value === null || value === undefined) return '—'
  return INTEGER.format(value)
}

/** `2026-12-10` reads as `12-10` wherever the year is already implied. */
export function dayText(date: string): string {
  return date.slice(5)
}

export function timeText(iso: string | null, timeZone: string): string {
  if (!iso) return '—'
  try {
    return new Intl.DateTimeFormat('zh-CN', { timeZone, hour: '2-digit', minute: '2-digit', hour12: false }).format(new Date(iso))
  } catch { return '—' }
}

const WEEKDAYS = ['一', '二', '三', '四', '五', '六', '日']

/** Heatmap gutters have no room for the 周 prefix; 一二三四五六日 read fine. */
export function weekdayShort(weekday: number): string {
  return WEEKDAYS[weekday] ?? String(weekday)
}

/** The wire stores minutes from midnight; a rate editor must show 09:00. */
export function minuteText(minute: number): string {
  const safe = Math.max(0, Math.min(1440, Math.round(minute)))
  const hours = Math.floor(safe / 60)
  return `${String(hours).padStart(2, '0')}:${String(safe % 60).padStart(2, '0')}`
}

/** Whether a field holds a time of day; the editor shows the problem instead of guessing. */
export function isMinute(text: string): boolean {
  const match = /^(\d{1,2}):(\d{2})$/.exec(text.trim())
  if (match === null) return false
  return Number(match[2]) <= 59 && Number(match[1]) * 60 + Number(match[2]) <= 1440
}

/** Parse HH:MM back into minutes; an unparseable field keeps the given value. */
export function parseMinute(text: string, fallback: number): number {
  if (!isMinute(text)) return fallback
  const [hours, minutes] = text.trim().split(':').map(Number)
  return hours! * 60 + minutes!
}

/** A project path is unreadable in a name column; its last segment is not. */
export function projectName(path: string | null): string {
  if (path === null || path === '') return '—'
  const parts = path.replace(/\/+$/, '').split('/')
  return parts[parts.length - 1] ?? path
}

/** Session ids are UUIDs or native ids; the first segment is enough to tell them apart. */
export function shortId(id: string): string {
  return id.length <= 12 ? id : `${id.slice(0, 10)}…`
}

/** Token-first order for a ranking: tokens are the measurement, cost only breaks a tie. */
export function byTokens<T extends { key: string; tokens: number; costCny: string }>(items: readonly T[]): T[] {
  return [...items].sort((left, right) => right.tokens - left.tokens
    || Number(right.costCny) - Number(left.costCny)
    || left.key.localeCompare(right.key))
}

export function download(file: { name: string, contentType: string, base64: string }): void {
  const bytes = Uint8Array.from(atob(file.base64), character => character.charCodeAt(0))
  const url = URL.createObjectURL(new Blob([bytes], { type: file.contentType }))
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = file.name
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}
