import type {
  UsageDisplay, UsageExportFile, UsageExportFormat, UsageFilters, UsageGroup, UsageImportFormat,
  UsageImportResult, UsagePrice, UsagePriceVersion, UsageReport, UsageSession, UsageSettings,
} from '../../contracts/usage.js'

/** Usage reads and writes travel with the account token the Host already holds. */
export interface UsageCredentials {
  baseUrl: string
  token: string
}

const MAX_IMPORT_BYTES = 32 * 1024 * 1024
const REQUEST_TIMEOUT_MS = 20_000

export class UsageError extends Error {
  constructor(readonly status: number, message: string) {
    super(message)
  }
}

function query(filters: UsageFilters | undefined): string {
  const params = new URLSearchParams()
  if (!filters) return ''
  for (const [key, value] of Object.entries(filters)) {
    if (value === undefined) continue
    for (const item of Array.isArray(value) ? value : [value]) params.append(key, String(item))
  }
  const text = params.toString()
  return text ? `?${text}` : ''
}

function messageOf(payload: unknown, status: number): string {
  const detail = (payload as { detail?: unknown } | null)?.detail
  if (typeof detail === 'string' && detail) return detail
  if (status === 401) return '登录已失效，请重新登录。'
  return `服务请求失败（HTTP ${status}），请重试。`
}

export class UsageApi {
  constructor(private readonly credentials: UsageCredentials, private readonly fetcher: typeof fetch = fetch) {}

  private async request<T>(path: string, init: RequestInit = {}, timeoutMs = REQUEST_TIMEOUT_MS): Promise<T> {
    const timeout = AbortSignal.timeout(timeoutMs)
    let response: Response
    try {
      response = await this.fetcher(`${this.credentials.baseUrl}/api/v2${path}`, {
        ...init,
        redirect: 'error',
        headers: { ...(init.headers ?? {}), Authorization: `Bearer ${this.credentials.token}` },
        signal: timeout,
      })
    } catch (error) {
      if (timeout.aborted) throw new Error('连接服务器超时，请检查地址和网络后重试。', { cause: error })
      throw new Error('无法连接服务器，请检查地址和网络后重试。', { cause: error })
    }
    if (!response.ok) {
      const payload = await response.json().catch(() => null)
      throw new UsageError(response.status, messageOf(payload, response.status))
    }
    if (response.status === 204) return undefined as T
    // A Server without the usage API answers unknown /api paths with its login
    // page, so a non-JSON body means "this backend is too old", not a parse bug.
    if (!(response.headers.get('content-type') ?? '').includes('json')) {
      throw new UsageError(0, '服务器尚未提供用量接口，请先升级 Server。')
    }
    return await response.json() as T
  }

  report(filters?: UsageFilters): Promise<UsageReport> {
    return this.request(`/usage/report${query(filters)}`)
  }

  session(tool: string, sessionId: string): Promise<UsageSession> {
    const params = new URLSearchParams({ tool, sessionId })
    return this.request(`/usage/session?${params.toString()}`)
  }

  settings(): Promise<UsageSettings> {
    return this.request('/usage/settings')
  }

  savePrice(price: UsagePrice): Promise<UsagePriceVersion> {
    return this.request('/usage/price', {
      method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(price),
    })
  }

  saveDisplay(display: UsageDisplay): Promise<UsageDisplay> {
    return this.request('/usage/display', {
      method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(display),
    })
  }

  saveChannel(channel: { key: string; group: string | null; deleted: boolean }): Promise<unknown> {
    return this.request('/usage/channel', {
      method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(channel),
    })
  }

  saveGroup(group: UsageGroup): Promise<unknown> {
    return this.request('/usage/group', {
      method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(group),
    })
  }

  async exportFile(format: UsageExportFormat, filters?: UsageFilters): Promise<UsageExportFile> {
    const params = new URLSearchParams(query(filters).replace(/^\?/, ''))
    params.set('format', format)
    const timeout = AbortSignal.timeout(60_000)
    const response = await this.fetcher(`${this.credentials.baseUrl}/api/v2/usage/export?${params.toString()}`, {
      redirect: 'error',
      headers: { Authorization: `Bearer ${this.credentials.token}` },
      signal: timeout,
    })
    if (!response.ok) throw new UsageError(response.status, messageOf(await response.json().catch(() => null), response.status))
    const buffer = Buffer.from(await response.arrayBuffer())
    const disposition = response.headers.get('content-disposition') ?? ''
    const name = /filename="?([^";]+)"?/.exec(disposition)?.[1]
      ?? `usage-${format}-${new Date().toISOString().slice(0, 10)}.${format === 'json' ? 'json' : 'csv'}`
    return {
      name: name.replace(/[\\/:*?"<>|]/g, '_').slice(0, 120),
      contentType: response.headers.get('content-type') ?? 'application/octet-stream',
      base64: buffer.toString('base64'),
    }
  }

  /** The raw snapshot body is forwarded untouched; the Server validates and converts it. */
  importSnapshot(format: UsageImportFormat, body: string, timeZone: string): Promise<UsageImportResult> {
    if (Buffer.byteLength(body, 'utf8') > MAX_IMPORT_BYTES) throw new Error('导入文件超过 32 MiB，请拆分后再导入。')
    const params = new URLSearchParams({ timeZone })
    return this.request(`/usage/import/${format}?${params.toString()}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body,
    }, 120_000)
  }
}
