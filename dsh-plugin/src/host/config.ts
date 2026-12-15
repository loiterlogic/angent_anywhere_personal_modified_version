import { readFileSync } from 'node:fs'
import { homedir, userInfo } from 'node:os'
import { isAbsolute, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import z from '@deepseek-ai/schemastery'
import { CLOUD_API_BASE_URL, type ConnectionSettings } from '../contracts/index.js'
import { normalizeServerOrigin } from './account/server.js'

export interface Config {
  dshHome?: string
  apiBaseUrl?: string
  stateRoot?: string
  connectorSourceDir?: string
  connectorBinaryRoot?: string
  connectorBinaryManifestUrl?: string
  uvPath?: string
}

export const Config: z<Config> = z.object({
  dshHome: z.string(),
  apiBaseUrl: z.string().default(CLOUD_API_BASE_URL),
  stateRoot: z.string(),
  connectorSourceDir: z.string(),
  connectorBinaryRoot: z.string(),
  connectorBinaryManifestUrl: z.string(),
  uvPath: z.string(),
})

export interface ResolvedConfig extends ConnectionSettings {
  dshHome?: string
  stateRoot: string
  legacyStateRoot?: string
  connectorSourceDir: string
  connectorBinaryRoot: string
  connectorBinaryManifestUrl?: string
  uvPath: string
}

export function stateRoot(config: Config): string {
  return config.stateRoot ?? join(userInfo().homedir, '.agents-anywhere', 'dsh-bridge-next')
}

/** Fixed per-user rendezvous with the Connector; DSH_HOME and stateRoot do not move it. */
export function bridgeDirectory(): string {
  return join(userInfo().homedir, '.agents-anywhere', 'dsh-bridge')
}

/**
 * Where plugins before 2.0.3 published the endpoint. Connectors before 2.0.3 look only here, so
 * the bridge mirrors its endpoint to this directory; it is resolved exactly as those plugins did.
 */
export function legacyBridgeDirectory(config: Config): string | undefined {
  const home = config.dshHome ?? process.env['DSH_HOME'] ?? join(homedir(), '.dsh')
  return isAbsolute(home) ? join(home, 'agents-anywhere', 'bridge') : undefined
}

/** Read `<dir>/pyproject.toml`'s project version, or undefined when it is not a Connector project. */
function connectorVersion(dir: string): string | undefined {
  try {
    const text = readFileSync(join(dir, 'pyproject.toml'), 'utf8')
    const project = /^\[project\]$/m.exec(text)
    const version = /^version\s*=\s*"([^"]+)"/m.exec(project === null ? '' : text.slice(project.index))
    return version?.[1]
  } catch { return undefined }
}

/** Numeric dotted comparison; a non-numeric part counts as 0 so "2.4.0" beats "2.2.0". */
function newerVersion(candidate: string, current: string | undefined): boolean {
  if (current === undefined) return true
  const parts = (value: string) => value.split('.').map(part => Number.parseInt(part, 10) || 0)
  const left = parts(candidate)
  const right = parts(current)
  for (let index = 0; index < Math.max(left.length, right.length); index += 1) {
    const a = left[index] ?? 0
    const b = right[index] ?? 0
    if (a !== b) return a > b
  }
  return false
}

export function resolveConfig(config: Config): ResolvedConfig {
  if (config.dshHome !== undefined && !isAbsolute(config.dshHome)) throw new Error('DSH_HOME 必须是绝对路径。')
  const root = stateRoot(config)
  const own = fileURLToPath(new URL('./bundled-connector/', import.meta.url))
  // DSH rewrites `connectorSourceDir` to the installation's copy on every start,
  // and that copy stays at whatever the shipped plugin carried. This plugin
  // packages the repository Connector, so its own copy wins whenever it is newer;
  // an explicitly configured path still wins over both.
  const configured = config.connectorSourceDir
  const connectorSourceDir = configured !== undefined && configured !== own
    && !newerVersion(connectorVersion(own) ?? '0', connectorVersion(configured))
    ? configured
    : own
  const connectorBinaryRoot = config.connectorBinaryRoot ?? process.env['AA_CONNECTOR_BINARY_ROOT'] ?? fileURLToPath(new URL('./', import.meta.url))
  const connectorBinaryManifestUrl = config.connectorBinaryManifestUrl ?? process.env['AA_CONNECTOR_BINARY_MANIFEST_URL']
  if (!isAbsolute(root) || !isAbsolute(connectorSourceDir) || !isAbsolute(connectorBinaryRoot)) throw new Error('数据目录和 Connector 目录必须是绝对路径。')
  return {
    ...(config.dshHome !== undefined ? { dshHome: config.dshHome } : {}),
    stateRoot: root,
    ...(config.stateRoot === undefined ? { legacyStateRoot: join(userInfo().homedir, '.agentsanywhere', 'dsh-bridge-next') } : {}),
    connectorSourceDir,
    connectorBinaryRoot,
    ...(connectorBinaryManifestUrl ? { connectorBinaryManifestUrl } : {}),
    apiBaseUrl: normalizeServerOrigin(config.apiBaseUrl ?? CLOUD_API_BASE_URL),
    uvPath: config.uvPath ?? process.env['UV_PATH'] ?? 'uv',
  }
}
