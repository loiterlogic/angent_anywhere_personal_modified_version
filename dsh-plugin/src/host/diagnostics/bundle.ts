import { createHash, randomUUID } from 'node:crypto'
import { mkdir, open, readFile, rename, rm, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { gzip } from 'node:zlib'
import { readConnectorLogs } from '../connector/logs.js'

const gzipAsync = promisify(gzip)
const MAX_LOG_ENTRIES = 200
const MAX_LOG_LINE_CHARS = 4000

const SECRET_KEY = /password|passwd|secret|token|authorization|cookie|credential|api[_-]?key|private[_-]?key/i

export function redactDiagnosticText(text: string): string {
  return text
    .replace(/\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]+/gi, '$1 [REDACTED]')
    .replace(/((?:authorization|password|passwd|secret|(?:access[_-]?|refresh[_-]?|connector[_-]?|auth[_-]?)?token|api[_-]?key)["']?\s*[:=]\s*["']?)[^\s,"'}\]]+/gi, '$1[REDACTED]')
    .replace(/(https?:\/\/)[^\s/@:]+:[^\s/@]+@/gi, '$1[REDACTED]@')
    .replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, '[EMAIL]')
    .replace(/\bmk_[A-Za-z0-9_-]{8,}/g, '[REDACTED]')
}

export function redactDiagnosticValue(value: unknown, depth = 0): unknown {
  if (depth > 8) return '[TRUNCATED]'
  if (typeof value === 'string') return redactDiagnosticText(value)
  if (Array.isArray(value)) return value.slice(0, 500).map(item => redactDiagnosticValue(item, depth + 1))
  if (value && typeof value === 'object') {
    const result: Record<string, unknown> = {}
    for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
      result[key] = SECRET_KEY.test(key) ? '[REDACTED]' : redactDiagnosticValue(entry, depth + 1)
    }
    return result
  }
  return value
}

async function readOnboardingLog(stateRoot: string): Promise<unknown[]> {
  let text: string
  try {
    text = await readFile(join(stateRoot, 'logs', 'onboarding.jsonl'), 'utf8')
  } catch {
    return []
  }
  const lines = text.split(/\r?\n/).filter(Boolean).slice(-MAX_LOG_ENTRIES)
  return lines.map(line => {
    const safe = line.length > MAX_LOG_LINE_CHARS ? `${line.slice(0, MAX_LOG_LINE_CHARS)}…` : line
    try {
      return JSON.parse(safe) as unknown
    } catch {
      return { unparsed: safe }
    }
  })
}

async function stateFileSummary(stateRoot: string): Promise<Record<string, { present: boolean; bytes?: number }>> {
  const files = [
    'settings.json',
    'account.json',
    'bindings',
    'connector/connector.json',
    'connector/state.db',
    'connector-bin/current.json',
    'logs/onboarding.jsonl',
  ]
  const summary: Record<string, { present: boolean; bytes?: number }> = {}
  for (const file of files) {
    const path = join(stateRoot, file)
    try {
      const info = await stat(path)
      summary[file] = info.isDirectory() ? { present: true } : { present: true, bytes: info.size }
    } catch {
      summary[file] = { present: false }
    }
  }
  return summary
}

export interface DiagnosticsExportOptions {
  stateRoot: string
  pluginVersion: string
  snapshot?: unknown
  binary?: { version: string; sha256: string; installedAt: string } | null
  runtimeLogs?: unknown
  generatedAt?: Date
}

export interface DiagnosticsExportSummary {
  path: string
  sha256: string
  bytes: number
  generatedAt: string
}

/**
 * Writes a redacted, bounded diagnostics archive. Credentials, tokens, emails
 * and credential-like values are removed before compression; state files are
 * represented by presence/size only, never by content.
 */
export async function exportDiagnosticsBundle(options: DiagnosticsExportOptions): Promise<DiagnosticsExportSummary> {
  const generatedAt = (options.generatedAt ?? new Date()).toISOString()
  const onboarding = await readOnboardingLog(options.stateRoot)
  const connectorLogs = await readConnectorLogs(join(options.stateRoot, 'logs'), {}).catch(() => null)
  const bundle = redactDiagnosticValue({
    schemaVersion: 1,
    generatedAt,
    pluginVersion: options.pluginVersion,
    platform: { platform: process.platform, arch: process.arch, node: process.version },
    connector: {
      binary: options.binary ? { ...options.binary } : null,
      running: Boolean((options.snapshot as { connectorRunning?: unknown } | undefined)?.connectorRunning),
      snapshot: options.snapshot ?? null,
    },
    stateFiles: await stateFileSummary(options.stateRoot),
    onboardingLog: onboarding,
    connectorLogs,
    runtimeLogs: options.runtimeLogs ?? null,
  })
  const json = JSON.stringify(bundle)
  const compressed = await gzipAsync(Buffer.from(json, 'utf8'), { level: 9 })
  const digest = createHash('sha256').update(compressed).digest('hex')
  const directory = join(options.stateRoot, 'diagnostics')
  await mkdir(directory, { recursive: true, mode: 0o700 })
  const stamp = generatedAt.replace(/[:.]/g, '-')
  const path = join(directory, `aa-diagnostics-${stamp}.json.gz`)
  const temporary = `${path}.${randomUUID()}.tmp`
  const file = await open(temporary, 'wx', 0o600)
  try {
    try {
      await file.writeFile(compressed)
      await file.sync()
    } finally {
      await file.close()
    }
    await rename(temporary, path)
  } finally {
    await rm(temporary, { force: true }).catch(() => undefined)
  }
  return { path, sha256: digest, bytes: compressed.length, generatedAt }
}
