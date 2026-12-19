import type { BridgeStatus } from './bridge-status.js'
import type { ConnectorAction, ConnectorFolder, ConnectorManagement, ConnectorSettings } from './connector.js'
import type { MobileLoginSnapshot } from './mobile.js'
import type { UsageDisplay, UsageExportFile, UsageExportFormat, UsageFilters, UsageGroup, UsageImportFormat, UsageImportResult, UsagePrice, UsagePriceVersion, UsageReport, UsageSession, UsageSettings } from './usage.js'
import type { ConnectorLogPage, ConnectorLogQuery, BridgeLogSnapshot, RuntimeLogPage, RuntimeLogQuery, StartupFailureDiagnostic } from './logs.js'

// The Connector bridge protocol stays in contracts/dsh-bridge.
export const HOST_NAMESPACE = 'agentsAnywhereOnboarding'
export const OAUTH_CLIENT_ID = 'agents-anywhere-dsh-plugin'
export type FlowStage = 'idle' | 'authorizing' | 'pairing' | 'starting' | 'ready' | 'error'

export interface DiagnosticsExportSummary {
  path: string
  sha256: string
  bytes: number
  generatedAt: string
}

export interface ConnectionSettings {
  apiBaseUrl: string
}

export interface LoginRequest { serverUrl: string }
export type DeviceRecoveryAction = 'check' | 'reconnect' | 'recreate'
export interface DeviceRecovery {
  connectorId: string
  status: 'checking' | 'deleted' | 'disconnected' | 'unavailable' | 'login_required'
  message: string
}

export interface AccountProfile {
  userId: string
  displayName: string
  email?: string | null
  avatar?: string | null
}

/** Public snapshots never contain account or Connector credentials. */
export interface OnboardingSnapshot {
  bridge?: BridgeStatus
  ownership?: { status: 'owned' | 'conflict' | 'error'; message?: string | undefined } | null
  settings: ConnectionSettings
  stage: FlowStage
  message: string
  account: AccountProfile | null
  /** The account token has expired; the Connector may still run on its device credential. */
  accountExpired?: boolean
  connectorId: string | null
  connectorRunning: boolean
  deviceRecovery: DeviceRecovery | null
  flowId: string | null
  connector: ConnectorManagement
}

export interface UsageHostApi {
  usageReport(filters?: UsageFilters): Promise<UsageReport>
  usageSession(query: { tool: string, sessionId: string }): Promise<UsageSession>
  usageSettings(): Promise<UsageSettings>
  usageSavePrice(price: UsagePrice): Promise<UsagePriceVersion>
  usageSaveDisplay(display: UsageDisplay): Promise<UsageDisplay>
  usageSaveChannel(channel: { key: string, group: string | null, deleted: boolean }): Promise<unknown>
  usageSaveGroup(group: UsageGroup): Promise<unknown>
  usageExport(request: { format: UsageExportFormat, filters?: UsageFilters }): Promise<UsageExportFile>
  usageImport(request: { format: UsageImportFormat, body: string, timeZone: string }): Promise<UsageImportResult>
}

export interface OnboardingHostApi extends UsageHostApi {
  restartBridge(): Promise<BridgeStatus>
  readRuntimeLogs(query?: RuntimeLogQuery): Promise<RuntimeLogPage>
  readBridgeLogs(): Promise<BridgeLogSnapshot>
  readConnectorLogs(query?: ConnectorLogQuery): Promise<ConnectorLogPage>
  readStartupDiagnostics(): Promise<StartupFailureDiagnostic[]>
  /** Writes a redacted diagnostics bundle and returns its path, digest and size. */
  exportDiagnostics(): Promise<DiagnosticsExportSummary>
  inspect(): Promise<OnboardingSnapshot>
  /** No input resumes the currently configured account; explicit input selects a login target. */
  begin(input?: LoginRequest): Promise<{ url: string }>
  cancel(): Promise<null>
  logout(): Promise<null>
  recoverDevice(action: DeviceRecoveryAction): Promise<null>
  controlConnector(action: ConnectorAction): Promise<null>
  /** Stops the Connector, mirrors the bundled payload again and starts it. */
  reloadConnector(): Promise<null>
  saveConnectorSettings(settings: ConnectorSettings): Promise<null>
  openConnectorFolder(folder: ConnectorFolder): Promise<null>
  resetConnector(forceLocal: boolean): Promise<null>
  resetConnectorEnvironment(): Promise<null>
  rollbackConnectorBinary(): Promise<null>
  createMobileLogin(): Promise<MobileLoginSnapshot>
  inspectMobileLogin(id: string): Promise<MobileLoginSnapshot>
  confirmMobileLogin(id: string, approved: boolean): Promise<MobileLoginSnapshot>
}
