import type { UsageDisplay, UsageExportFile, UsageExportFormat, UsageFilters, UsageGroup, UsageImportFormat, UsageImportResult, UsagePrice, UsagePriceVersion, UsageReport, UsageSession, UsageSettings } from '../../contracts/usage.js'
import type { OnboardingManager } from '../onboarding/manager.js'
import { UsageApi } from './api.js'

/** Usage traffic shares the Connector's account: the Host reads it, the Client never sees the token. */
export class UsageGateway {
  constructor(private readonly credentials: () => { baseUrl: string; token: string }) {}

  private api(): UsageApi {
    const { baseUrl, token } = this.credentials()
    return new UsageApi({ baseUrl, token })
  }

  report(filters?: UsageFilters): Promise<UsageReport> { return this.api().report(filters) }
  session(tool: string, sessionId: string): Promise<UsageSession> { return this.api().session(tool, sessionId) }
  settings(): Promise<UsageSettings> { return this.api().settings() }
  savePrice(price: UsagePrice): Promise<UsagePriceVersion> { return this.api().savePrice(price) }
  saveDisplay(display: UsageDisplay): Promise<UsageDisplay> { return this.api().saveDisplay(display) }
  saveChannel(channel: { key: string; group: string | null; deleted: boolean }): Promise<unknown> { return this.api().saveChannel(channel) }
  saveGroup(group: UsageGroup): Promise<unknown> { return this.api().saveGroup(group) }
  exportFile(format: UsageExportFormat, filters?: UsageFilters): Promise<UsageExportFile> { return this.api().exportFile(format, filters) }
  importSnapshot(format: UsageImportFormat, body: string, timeZone: string): Promise<UsageImportResult> { return this.api().importSnapshot(format, body, timeZone) }
}

export function usageGateway(manager: OnboardingManager): UsageGateway {
  return new UsageGateway(() => manager.usageCredentials())
}
