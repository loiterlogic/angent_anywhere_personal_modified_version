import type { Readable, Writable } from 'node:stream'
import type { RuntimeLogQuery } from '../../contracts/logs.js'
import type { LogPage } from '../generated/connector-logs.js'

export const RUST_CONTROL_PROTOCOL = 'stdio-json-v1'
const MAX_LINE_BYTES = 8 * 1024 * 1024
const EVENT_HISTORY = 1000

export interface RustReadyInfo {
  kind: 'connector.ready'
  version: 2
  protocol: typeof RUST_CONTROL_PROTOCOL
  instanceId: string
  pid: number
  configPath?: string
  runtimePath?: string
  logsPath?: string
}

export interface RustEvent {
  seq: number
  kind: 'state' | 'pairing'
  state?: Record<string, unknown>
  pairing?: Record<string, unknown>
}

export class RustControlError extends Error {
  constructor(readonly code: string, message: string) {
    super(message)
    this.name = 'RustControlError'
  }
}

export interface RustControlClientOptions {
  onEvent?: (event: RustEvent) => void
  onProtocolError?: (message: string) => void
  maxLineBytes?: number
}

/**
 * Line-delimited JSON control channel for `aa-connector rpc`.
 *
 * The child process writes one ready line and then only JSON responses/events.
 * Keeping this channel on stdin/stdout avoids a local socket or MeshCall router
 * while preserving the ConnectorProcess control surface.
 */
export class RustControlClient {
  readonly ready: Promise<RustReadyInfo>
  private resolveReady!: (info: RustReadyInfo) => void
  private rejectReady!: (error: Error) => void
  private readonly pending = new Map<string, {
    resolve: (value: unknown) => void
    reject: (error: Error) => void
    timer: ReturnType<typeof setTimeout>
  }>()
  private readonly listeners = new Set<(event: RustEvent) => void>()
  private readonly history: RustEvent[] = []
  private readonly maxLineBytes: number
  private buffer = ''
  private sequence = 0
  private closed = false
  private readonly onProtocolError: (message: string) => void

  constructor(
    readable: Readable,
    private readonly writable: Writable,
    options: RustControlClientOptions = {},
  ) {
    this.maxLineBytes = options.maxLineBytes ?? MAX_LINE_BYTES
    this.onProtocolError = options.onProtocolError ?? (() => undefined)
    this.ready = new Promise<RustReadyInfo>((resolve, reject) => {
      this.resolveReady = resolve
      this.rejectReady = reject
    })
    // Prevent an unhandled rejection if callers await with their own timeout.
    this.ready.catch(() => undefined)
    if (options.onEvent) this.listeners.add(options.onEvent)
    readable.on('data', (chunk: Buffer | string) => this.receive(chunk))
    readable.on('error', error => this.fail(error))
    readable.on('end', () => this.fail(new Error('Connector 控制通道已关闭。')))
    readable.on('close', () => this.fail(new Error('Connector 控制通道已关闭。')))
    writable.on('error', error => this.fail(error))
  }

  private receive(chunk: Buffer | string): void {
    this.buffer += typeof chunk === 'string' ? chunk : chunk.toString('utf8')
    if (Buffer.byteLength(this.buffer, 'utf8') > this.maxLineBytes) {
      this.fail(new Error('Connector 控制消息过大。'))
      return
    }
    let newline = this.buffer.indexOf('\n')
    while (newline >= 0) {
      const line = this.buffer.slice(0, newline).replace(/\r$/, '')
      this.buffer = this.buffer.slice(newline + 1)
      if (line.trim()) this.handleLine(line)
      if (this.closed) return
      newline = this.buffer.indexOf('\n')
    }
  }

  private handleLine(line: string): void {
    let value: Record<string, unknown>
    try {
      const parsed: unknown = JSON.parse(line)
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error('not an object')
      value = parsed as Record<string, unknown>
    } catch {
      this.onProtocolError('Connector 返回了无法解析的控制消息。')
      this.fail(new Error('Connector 返回了无法解析的控制消息。'))
      return
    }
    if (value.kind === 'connector.ready') {
      if (value.version !== 2 || value.protocol !== RUST_CONTROL_PROTOCOL
        || typeof value.instanceId !== 'string' || !Number.isSafeInteger(value.pid)) {
        const error = new Error('Connector 控制协议版本不匹配。')
        this.onProtocolError(error.message)
        this.rejectReady(error)
        this.fail(error)
        return
      }
      this.resolveReady(value as unknown as RustReadyInfo)
      return
    }
    if (value.type === 'response') {
      const id = typeof value.id === 'string' ? value.id : ''
      const pending = this.pending.get(id)
      if (!pending) return
      this.pending.delete(id)
      clearTimeout(pending.timer)
      if (value.ok === true) {
        pending.resolve(value.result)
      } else {
        const error = value.error as { code?: unknown; message?: unknown } | undefined
        const code = typeof error?.code === 'string' ? error.code : 'connector_error'
        const message = typeof error?.message === 'string' ? error.message : 'Connector 操作失败。'
        pending.reject(new RustControlError(code, message))
      }
      return
    }
    if (value.type === 'event') {
      if (typeof value.seq !== 'number' || (value.kind !== 'state' && value.kind !== 'pairing')) {
        this.onProtocolError('Connector 事件格式无效。')
        return
      }
      const event: RustEvent = {
        seq: value.seq,
        kind: value.kind,
        ...(value.state && typeof value.state === 'object' ? { state: value.state as Record<string, unknown> } : {}),
        ...(value.pairing && typeof value.pairing === 'object' ? { pairing: value.pairing as Record<string, unknown> } : {}),
      }
      this.history.push(event)
      if (this.history.length > EVENT_HISTORY) this.history.splice(0, this.history.length - EVENT_HISTORY)
      for (const listener of this.listeners) {
        try { listener(event) } catch { /* event consumers cannot break control */ }
      }
      return
    }
    this.onProtocolError('Connector 返回了未知的控制消息。')
  }

  private fail(error: Error): void {
    if (this.closed) return
    this.closed = true
    this.rejectReady(error)
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer)
      pending.reject(error)
    }
    this.pending.clear()
  }

  request<T = unknown>(
    method: string,
    params: unknown = null,
    options: { timeoutMs?: number } = {},
  ): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Connector 控制通道已关闭。'))
    const id = String(++this.sequence)
    return new Promise<T>((resolve, reject) => {
      const timeoutMs = options.timeoutMs ?? 30_000
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new RustControlError('deadline_exceeded', `Connector 操作超时：${method}`))
      }, timeoutMs)
      timer.unref?.()
      this.pending.set(id, {
        resolve: value => resolve(value as T),
        reject,
        timer,
      })
      try {
        this.writable.write(`${JSON.stringify({ id, method, params })}\n`)
      } catch (error) {
        clearTimeout(timer)
        this.pending.delete(id)
        reject(error instanceof Error ? error : new Error(String(error)))
      }
    })
  }

  onEvent(listener: (event: RustEvent) => void): () => void {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  eventsSince(since: number | null): RustEvent[] {
    return since === null ? [...this.history] : this.history.filter(event => event.seq > since)
  }

  readLogs(query?: RuntimeLogQuery): Promise<LogPage> {
    return this.request<LogPage>('readLogs', { query: query ?? {} }, { timeoutMs: 5_000 })
  }

  async close(): Promise<void> {
    if (this.closed) return
    try { await this.request('shutdown', null, { timeoutMs: 3_000 }) } catch { /* already closing */ }
    this.fail(new Error('Connector 控制通道已关闭。'))
  }
}

export function stateFromEvent(event: RustEvent): Record<string, unknown> | null {
  return event.kind === 'state' && event.state ? event.state : null
}
