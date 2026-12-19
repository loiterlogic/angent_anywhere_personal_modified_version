import { homedir, userInfo } from 'node:os'
import { isAbsolute, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import z from '@deepseek-ai/schemastery'
import type { ConnectionSettings } from '../contracts/index.js'
import { normalizeServerOrigin } from './account/server.js'

const DEFAULT_API_BASE_URL = 'https://34-180-83-53.sslip.io'

export interface Config {
  dshHome?: string
  apiBaseUrl?: string
  stateRoot?: string
  connectorBinaryRoot?: string
  connectorBinaryManifestUrl?: string
}

export const Config: z<Config> = z.object({
  dshHome: z.string(),
  apiBaseUrl: z.string().default(DEFAULT_API_BASE_URL),
  stateRoot: z.string(),
  connectorBinaryRoot: z.string(),
  connectorBinaryManifestUrl: z.string(),
})

export interface ResolvedConfig extends ConnectionSettings {
  dshHome?: string
  stateRoot: string
  legacyStateRoot?: string
  connectorBinaryRoot: string
  connectorBinaryManifestUrl?: string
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

export function resolveConfig(config: Config): ResolvedConfig {
  if (config.dshHome !== undefined && !isAbsolute(config.dshHome)) throw new Error('DSH_HOME 必须是绝对路径。')
  const root = stateRoot(config)
  const connectorBinaryRoot = config.connectorBinaryRoot ?? process.env['AA_CONNECTOR_BINARY_ROOT'] ?? fileURLToPath(new URL('./', import.meta.url))
  const connectorBinaryManifestUrl = config.connectorBinaryManifestUrl ?? process.env['AA_CONNECTOR_BINARY_MANIFEST_URL']
  if (!isAbsolute(root) || !isAbsolute(connectorBinaryRoot)) throw new Error('数据目录和 Connector 目录必须是绝对路径。')
  return {
    ...(config.dshHome !== undefined ? { dshHome: config.dshHome } : {}),
    stateRoot: root,
    ...(config.stateRoot === undefined ? { legacyStateRoot: join(userInfo().homedir, '.agentsanywhere', 'dsh-bridge-next') } : {}),
    connectorBinaryRoot,
    ...(connectorBinaryManifestUrl ? { connectorBinaryManifestUrl } : {}),
    apiBaseUrl: normalizeServerOrigin(config.apiBaseUrl ?? DEFAULT_API_BASE_URL),
  }
}
