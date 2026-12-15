/** Wire shapes of the Agents Anywhere usage API; see docs/api/model-usage.md. */

export type UsageTool = 'codex' | 'antigravity' | 'dsh' | 'raccoon'
export type UsagePeriod = 'today' | '7d' | '30d' | '90d' | 'all' | 'custom'
export type UsagePricePeriod = 'base' | 'peak'
export type UsageSidebarLayout = 'icons' | 'combined' | 'simple' | 'standard' | 'compact'
export type UsageWidgetKey = 'today' | 'models' | 'peak'
export type UsageReminderPosition = 'top-right' | 'top-left' | 'bottom-right' | 'bottom-left' | 'top-center'
export type UsageExportFormat = 'summary-csv' | 'calls-csv' | 'json'
export type UsageImportFormat = 'dsh-ledger' | 'splitrail' | 'synthetic'

export interface UsageTotals {
  inputTokens: number | null
  outputTokens: number | null
  cacheReadTokens: number | null
  cacheWriteTokens: number | null
  reasoningTokens: number | null
  replies: number | null
  calls: number | null
  toolCalls: number | null
  fileReads: number | null
  fileEdits: number | null
  shellCommands: number | null
  tokens: number
  costCny: string
}

export interface UsageReportDay extends UsageTotals { date: string }
export interface UsageReportHour extends UsageTotals { weekday: number; hour: number }
export interface UsageReportDayHour extends UsageTotals { date: string; hour: number }
export interface UsageRankItem extends UsageTotals { key: string; color: number | null }
export interface UsageLargestSession extends UsageTotals { tool: UsageTool; sessionId: string; project: string | null }
export interface UsageOption { key: string; deleted: boolean }
export interface UsageOptions {
  tools: UsageOption[]
  models: UsageOption[]
  projects: UsageOption[]
  channels: UsageOption[]
  groups: UsageOption[]
}
export interface UsagePeakStatus {
  model: string
  period: UsagePricePeriod
  nextAt: string | null
  nextPeriod: UsagePricePeriod | null
}

export interface UsageReport {
  timeZone: string
  fromDate: string | null
  toDate: string | null
  totals: UsageTotals
  averageCostCny: string | null
  cacheHitRate: number | null
  days: UsageReportDay[]
  hours: UsageReportHour[]
  dayHours: UsageReportDayHour[]
  /** Usage that has a date but no hour; the Server cannot place it in `dayHours`. */
  dayOnly: UsageReportDay[]
  rankings: { models: UsageRankItem[]; tools: UsageRankItem[]; projects: UsageRankItem[] }
  largestSessions: UsageLargestSession[]
  options: UsageOptions
  peak: UsagePeakStatus[]
}

export interface UsageTurn extends UsageTotals { turnId: string }

export interface UsageSession {
  display: UsageDisplay
  totals: UsageTotals
  cacheHitRate: number | null
  turns: UsageTurn[]
}

export interface UsageRates { input: string; output: string; cacheRead: string; cacheWrite: string }

export interface UsageWindow { weekdays: number[]; startMinute: number; endMinute: number }

export interface UsagePeak { rates: UsageRates; timeZone: string; windows: UsageWindow[] }

export interface UsagePrice { model: string; rates: UsageRates; peak: UsagePeak | null }

export interface UsagePriceVersion {
  id: string
  effectiveAt: string
  rates: UsageRates
  peak: UsagePeak | null
}

export interface UsageModelPrice { model: string; versions: UsagePriceVersion[] }

export interface UsageWidget { key: UsageWidgetKey; enabled: boolean }

export interface UsageReminders {
  enabled: boolean
  minutesBefore: number
  popup: boolean
  notification: boolean
  position: UsageReminderPosition
}

export interface UsageDisplay {
  timeZone: string
  sidebarLayout: UsageSidebarLayout
  widgets: UsageWidget[]
  composer: boolean
  turnCost: boolean
  reminders: UsageReminders
}

export interface UsageChannel { key: string; group: string | null; deleted: boolean }
export interface UsageGroup { key: string; deleted: boolean }

export interface UsageSettings {
  display: UsageDisplay
  prices: UsageModelPrice[]
  channels: UsageChannel[]
  groups: UsageGroup[]
}

export interface UsageFilters {
  period?: UsagePeriod
  fromDate?: string | undefined
  toDate?: string | undefined
  timeZone?: string
  tool?: UsageTool[] | undefined
  model?: string[] | undefined
  project?: string[] | undefined
  channel?: string[] | undefined
  group?: string[] | undefined
}

export interface UsageImportResult {
  inserted: number
  records: number
  notices: string[]
}

/** A downloaded export; the Host keeps bytes base64 so the Client can save them. */
export interface UsageExportFile {
  name: string
  contentType: string
  base64: string
}
