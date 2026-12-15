import { spawn, type ChildProcessWithoutNullStreams, type SpawnOptionsWithoutStdio } from 'node:child_process'
import { createRequire } from 'node:module'
import { mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import type { ResolvedConfig } from '../config.js'
import type { BoundDevice } from '../account/binding.js'
import { writeJson } from '../storage/files.js'
import { DEFAULT_CONNECTOR_SETTINGS, type ConnectorSettings } from '../../contracts/connector.js'
import type { RuntimeLogPage, RuntimeLogQuery } from '../../contracts/logs.js'
import { RuntimeDiagnostics } from '../dsh-runtime/diagnostics.js'
import { RpcLogOutput } from '../dsh-runtime/log-output.js'
import { toRuntimeLogPage } from '../dsh-runtime/log-reader.js'
import { ConnectorLogs } from './logs.js'
import { ensureConnectorBinary, type InstalledConnectorBinary } from './binary.js'
import { ensureWorkerEnvironment, resolveWorkerEnvironment, type WorkerLaunch } from './python-worker.js'
import { RustControlClient, RustControlError, type RustEvent } from './rust-control.js'

const PLUGIN_VERSION = (() => {
  try {
    return String(createRequire(import.meta.url)('@agents-anywhere/dsh-bridge-next/package.json').version) || '0.0.0'
  } catch {
    return '0.0.0'
  }
})()
const EXPECTED_CONTRACT_VERSION = 1
const FIRST_REQUEST_TIMEOUT = 120_000

type ConnectorLauncher = (command: string, args: string[], options: SpawnOptionsWithoutStdio) => ChildProcessWithoutNullStreams
type CachePruner = (command: string) => Promise<unknown>

export interface ConnectorProcess {
  readonly running: boolean
  readonly lastError?: string | null
  readonly logsPath?: string | null
  onState(listener: (state: ConnectorState) => void): () => void
  prepare(settings?: ConnectorSettings): Promise<void>
  start(binding: BoundDevice, apiBaseUrl: string, signal: AbortSignal): Promise<void>
  stop(): Promise<void>
  /** Stops the Connector and re-resolves/reinstalls the binary. */
  resetEnvironment(): Promise<void>
  /** Drops the cached binary selection so the next prepare() resolves again. */
  invalidateProject(): void
  assertHealthy(): Promise<void>
  hasRuntimeLogs?(): boolean
  resolveLogsPath?(): Promise<string | null>
  readRuntimeLogs?(query?: RuntimeLogQuery): Promise<RuntimeLogPage>
  binaryInfo?(): { path: string; version: string; contractVersion: number; source?: string } | null
}

export interface ConnectorState { running: boolean; authFailed: boolean; logsPath?: string | null }
export class ConnectorCredentialError extends Error {
  constructor() { super('本机设备连接已失效，请在插件中恢复连接。') }
}

export class ConnectorOwnershipError extends Error {
  readonly code = 'connector_already_running'
  constructor() { super('当前已有其他 Connector 在运行，请先结束对应的 Connector 进程，然后重试。') }
}

/** The Rust control RPC reports a lost ownership race with the MeshCall-compatible code. */
function connectorFailure(error: unknown): unknown {
  return error instanceof RustControlError && error.code === 'connector_already_running'
    ? new ConnectorOwnershipError()
    : error
}

/** Owns only the child it spawns; DSH Agent operations are served by the plugin runtime. */
export class SourceConnector implements ConnectorProcess {
  private child: ChildProcessWithoutNullStreams | null = null
  private control: RustControlClient | null = null
  private cachedLogsPath: string | null
  private readonly logs: ConnectorLogs
  private readonly logOutput: RpcLogOutput
  private readonly diagnostics: RuntimeDiagnostics
  private binary: InstalledConnectorBinary | null = null
  private failure: Error | null = null
  private stopping: Promise<void> | null = null
  private state: ConnectorState = { running: false, authFailed: false }
  private listeners = new Set<(state: ConnectorState) => void>()

  constructor(
    private readonly config: ResolvedConfig,
    private readonly launch: ConnectorLauncher = spawn,
    private readonly settings: () => ConnectorSettings = () => DEFAULT_CONNECTOR_SETTINGS,
    private readonly firstRequestTimeoutMs = FIRST_REQUEST_TIMEOUT,
    _prune: CachePruner = async () => undefined,
    diagnostics?: RuntimeDiagnostics,
    logOutput?: RpcLogOutput,
  ) {
    this.cachedLogsPath = join(config.stateRoot, 'logs')
    this.logs = new ConnectorLogs(this.cachedLogsPath)
    this.logOutput = logOutput ?? new RpcLogOutput(512, 'plugin')
    this.diagnostics = diagnostics ?? new RuntimeDiagnostics(this.logOutput, {}, 'dsh-plugin')
  }

  private get alive(): boolean { return this.child !== null && this.child.exitCode === null && this.child.signalCode === null }
  get running(): boolean { return this.alive && this.state.running && !this.state.authFailed }
  get lastError(): string | null { return this.failure?.message ?? null }
  get logsPath(): string | null { return this.cachedLogsPath }
  hasRuntimeLogs(): boolean { return this.control !== null }
  binaryInfo?(): { path: string; version: string; contractVersion: number; source?: string } | null {
    return this.binary
      ? {
        path: this.binary.path,
        version: this.binary.version,
        contractVersion: this.binary.contractVersion,
      }
      : null
  }

  onState(listener: (state: ConnectorState) => void): () => void {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  async resolveLogsPath(): Promise<string | null> {
    if (this.cachedLogsPath) return this.cachedLogsPath
    if (!this.control) return null
    try {
      const paths = await this.control.request<{ logsPath?: unknown }>('getPaths', null, { timeoutMs: 3_000 })
      if (typeof paths.logsPath === 'string' && paths.logsPath) this.cachedLogsPath = paths.logsPath
    } catch {
      /* Control channel may be closing or still handshaking. */
    }
    return this.cachedLogsPath
  }

  async readRuntimeLogs(query?: RuntimeLogQuery): Promise<RuntimeLogPage> {
    const client = this.control
    if (!client) {
      return {
        available: false,
        items: [],
        firstSeq: null,
        lastSeq: null,
        total: 0,
        hasMoreBefore: false,
        hasMoreAfter: false,
        logsPath: this.cachedLogsPath,
        updatedAt: new Date().toISOString(),
      }
    }
    const page = await client.readLogs(query)
    return toRuntimeLogPage(page, true, this.cachedLogsPath)
  }

  private updateState(value: Record<string, unknown>): void {
    const running = value.running
    const authFailed = value.authFailed
    if (typeof running !== 'boolean' || typeof authFailed !== 'boolean') return
    const lastError = typeof value.lastError === 'string' && value.lastError ? value.lastError : null
    if (!running && !authFailed && lastError && !this.stopping) {
      const invalidState = /^(invalid|unsupported) connector sync state file:/.test(lastError)
      const code = invalidState ? 'CONNECTOR_SYNC_STATE_INVALID' : 'CONNECTOR_RUNTIME_FAILED'
      if ((this.failure as (Error & { code?: string }) | null)?.code !== code) {
        this.failure = Object.assign(new Error(invalidState
          ? 'Connector 同步状态文件无效，请查看启动前诊断。'
          : 'Connector 运行失败，请查看启动前诊断。'), { code })
        this.logs.output(`[connector] ${lastError}\n`)
        this.diagnostics.log('error', 'connector.runtime_failed', {}, this.failure)
      }
    }
    if (running === this.state.running && authFailed === this.state.authFailed) return
    this.state = { running, authFailed }
    this.logs.record(authFailed ? 'auth_failed' : running ? 'running' : 'stopped')
    this.diagnostics.log(authFailed ? 'warn' : 'info', 'connector.state_changed', {
      running,
      authFailed,
    })
    for (const listener of this.listeners) listener({ ...this.state })
  }

  private async installBinary(force = false): Promise<InstalledConnectorBinary> {
    const ensured = await ensureConnectorBinary({
      stateRoot: this.config.stateRoot,
      pluginVersion: PLUGIN_VERSION,
      expectedContractVersion: EXPECTED_CONTRACT_VERSION,
      localRoot: this.config.connectorBinaryRoot,
      ...(this.config.connectorBinaryManifestUrl ? { manifestUrl: this.config.connectorBinaryManifestUrl } : {}),
      ...(force ? { forceInstall: true } : {}),
    })
    this.binary = ensured.binary
    this.diagnostics.log('info', 'connector.binary_ready', {
      version: ensured.binary.version,
      source: ensured.source,
    })
    return ensured.binary
  }

  private worker: WorkerLaunch | null = null

  async prepare(_settings = this.settings()): Promise<void> {
    await this.installBinary()
    const environment = await ensureWorkerEnvironment(this.config, this.config.uvPath)
    this.worker = environment?.launch ?? null
    this.diagnostics.log('info', 'connector.worker_resolved', {
      resolved: this.worker !== null,
      interpreter: this.worker?.program,
    })
  }

  async start(binding: BoundDevice, apiBaseUrl: string, signal: AbortSignal): Promise<void> {
    if (this.stopping) await this.stopping
    if (this.running) return
    if (this.alive) await this.stop()
    signal.throwIfAborted()
    const binary = this.binary ?? await this.installBinary()
    const dataDir = join(this.config.stateRoot, 'connector')
    const configPath = join(dataDir, 'connector.json')
    const settings = this.settings()
    await mkdir(dataDir, { recursive: true, mode: 0o700 })
    const worker = this.worker ?? (await resolveWorkerEnvironment(this.config))?.launch ?? null
    this.worker = worker
    await writeJson(configPath, {
      serverUrl: apiBaseUrl,
      connectorId: binding.connectorId,
      connectorToken: binding.connectorToken,
      statePath: join(dataDir, `${binding.connectorId}.sqlite3`),
      heartbeatSeconds: 20,
      reconnectSeconds: 3,
      syncIntervalSeconds: settings.syncIntervalSeconds,
      syncExistingOnConnect: true,
      ...(settings.connectorProxy && settings.connectorProxy !== 'direct' ? { proxy: settings.connectorProxy } : {}),
      ...(worker ? { worker } : {}),
    })
    signal.throwIfAborted()
    this.failure = null
    this.updateState({ running: false, authFailed: false, lastError: null })
    await this.logs.startSession([binding.connectorToken])
    this.logs.record('starting')
    this.diagnostics.log('info', 'connector.starting', { connectorId: binding.connectorId, apiBaseUrl })
    const environment: NodeJS.ProcessEnv = {
      ...process.env,
      AA_CONNECTOR_OWNER_KIND: 'dsh-plugin',
      AA_CONNECTOR_LOG_DIR: this.cachedLogsPath ?? join(this.config.stateRoot, 'logs'),
      ...(typeof process.env['NO_PROXY'] === 'string' ? { NO_PROXY: process.env['NO_PROXY'].replaceAll('[::1]', '::1') } : {}),
      ...(typeof process.env['no_proxy'] === 'string' ? { no_proxy: process.env['no_proxy'].replaceAll('[::1]', '::1') } : {}),
      ...(this.config.dshHome ? { DSH_HOME: this.config.dshHome } : {}),
      ...(settings.connectorProxy && settings.connectorProxy !== 'direct' ? { AA_CONNECTOR_PROXY: settings.connectorProxy } : {}),
    }
    const child = this.launch(binary.path, ['rpc', '--config', configPath], {
      cwd: dataDir,
      windowsHide: true,
      detached: process.platform !== 'win32',
      env: environment,
    })
    signal.throwIfAborted()
    this.child = child
    child.stderr.setEncoding('utf8')
    child.stderr.on('data', (chunk: string) => { this.logs.output(chunk) })
    child.stdin.on('error', () => { if (this.child === child) this.fail(new Error('Connector 输入连接已关闭。')) })
    child.on('error', () => { if (this.child === child) this.fail(new Error('Connector 进程启动失败，请检查二进制文件。')) })
    child.on('close', (code) => {
      this.logs.finish()
      this.logs.record(`exited (${code ?? 'signal'})`)
      this.diagnostics.log(this.stopping ? 'info' : 'warn', 'connector.exited', { exitCode: code ?? 'signal' })
      void this.logs.flush().catch(() => undefined)
      if (this.child === child) {
        this.child = null
        this.releaseControl()
        this.fail(new Error(`Connector 已退出（${code ?? '终止'}）。请在日志页切换到 Connector 查看原因。`), !this.stopping)
      }
    })
    const abort = () => { void this.stop() }
    signal.addEventListener('abort', abort, { once: true })
    try {
      signal.throwIfAborted()
      this.connect(child)
      await this.waitReady(signal)
      const control = this.requireControl()
      this.updateState(await control.request<Record<string, unknown>>('getState', null, { timeoutMs: this.firstRequestTimeoutMs }))
      signal.throwIfAborted()
      this.updateState(await control.request<Record<string, unknown>>('start', null, { timeoutMs: this.firstRequestTimeoutMs }))
      signal.throwIfAborted()
      this.diagnostics.log('info', 'connector.control_connected', { binaryVersion: binary.version })
    } catch (error) {
      await this.stop()
      throw connectorFailure(error)
    } finally {
      signal.removeEventListener('abort', abort)
    }
  }

  private connect(child: ChildProcessWithoutNullStreams): void {
    this.releaseControl()
    const client = new RustControlClient(child.stdout, child.stdin, {
      onEvent: event => this.handleEvent(event),
      onProtocolError: message => { if (this.child === child) this.fail(new Error(message)) },
    })
    this.control = client
  }

  private async waitReady(signal: AbortSignal): Promise<void> {
    const client = this.requireControl()
    const ready = await new Promise<{ logsPath?: string; configPath?: string; runtimePath?: string }>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('Connector 控制通道启动超时。')), Math.min(this.firstRequestTimeoutMs, 30_000))
      timer.unref?.()
      const abort = () => {
        clearTimeout(timer)
        reject(signal.reason instanceof Error ? signal.reason : new Error('Connector 启动已取消。'))
      }
      signal.addEventListener('abort', abort, { once: true })
      client.ready.then(value => {
        clearTimeout(timer)
        signal.removeEventListener('abort', abort)
        resolve(value)
      }, error => {
        clearTimeout(timer)
        signal.removeEventListener('abort', abort)
        reject(error)
      })
    })
    if (ready.logsPath) this.cachedLogsPath = ready.logsPath
    else if (ready.runtimePath) {
      const candidate = join(ready.runtimePath, '..', 'logs')
      if (candidate) this.cachedLogsPath = candidate
    }
  }

  private handleEvent(event: RustEvent): void {
    if (event.kind === 'state' && event.state) this.updateState(event.state)
  }

  async assertHealthy(): Promise<void> {
    if (this.state.authFailed) throw new ConnectorCredentialError()
    if (this.failure) throw this.failure
    let state: Record<string, unknown>
    try {
      state = await this.requireControl().request('getState', null, { timeoutMs: 15_000 })
    } catch (error) {
      if (error instanceof RustControlError && error.code === 'deadline_exceeded') return
      throw error
    }
    this.updateState(state)
    if (state.authFailed === true) throw new ConnectorCredentialError()
    if (this.failure) throw this.failure
    if (state.running !== true) throw new Error('Connector 尚未运行，请返回插件重试。')
  }

  stop(): Promise<void> {
    if (this.stopping) return this.stopping
    this.stopping = this.stopChild().finally(async () => { await this.logs.flush(); this.failure = null; this.stopping = null })
    return this.stopping
  }

  async resetEnvironment(): Promise<void> {
    await this.stop()
    this.binary = null
    await this.installBinary(true)
    this.diagnostics.log('info', 'connector.environment_reset', {})
  }

  invalidateProject(): void {
    this.binary = null
    this.diagnostics.log('info', 'connector.binary_invalidated', {})
  }

  private async stopChild(): Promise<void> {
    const child = this.child
    const client = this.control
    if (client) {
      try { await client.close() } catch { /* Child may not have finished starting. */ }
    }
    if (!child) { this.releaseControl(); return }
    try { child.stdin.end() } catch { /* already closed */ }
    const ended = new Promise<void>((resolve) => {
      if (child.exitCode !== null || child.signalCode !== null) resolve()
      else child.once('close', () => resolve())
    })
    await Promise.race([ended, delay(1_500)])
    if (child.exitCode === null && child.signalCode === null) await this.terminate(child, false)
    await Promise.race([ended, delay(3_000)])
    if (child.exitCode === null && child.signalCode === null) await this.terminate(child, true)
    await ended
    if (this.child === child) this.child = null
    this.releaseControl()
  }

  private async terminate(child: ChildProcessWithoutNullStreams, force: boolean): Promise<void> {
    if (!child.pid) return
    if (process.platform === 'win32') {
      if (force) { try { await import('node:child_process').then(({ execFile }) => new Promise<void>((resolve) => execFile('taskkill', ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true, timeout: 5000 }, () => resolve()))) } catch { /* Already exited. */ } }
      else child.kill()
    } else {
      try { process.kill(-child.pid, force ? 'SIGKILL' : 'SIGTERM') } catch { /* Owned process group already exited. */ }
    }
  }

  private requireControl(): RustControlClient {
    if (!this.control) throw this.failure ?? new Error('Connector 未启动。')
    return this.control
  }

  private releaseControl(): void {
    this.control = null
    this.logOutput.connect(undefined)
  }

  private fail(error: Error, report = true): void {
    this.failure = error
    if (report) {
      this.logs.record('process_error')
      this.diagnostics.log('error', 'connector.process_failed', {}, error)
    }
    this.updateState({ ...this.state, running: false, authFailed: this.state.authFailed, lastError: null })
    const client = this.control
    if (client) {
      // The client owns pending promises and rejects them on stream close.
    }
  }
}

