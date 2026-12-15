import { createHash, randomUUID } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { chmod, copyFile, mkdir, open, readdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { basename, join, relative, resolve, sep } from 'node:path'
import { hasCode, readJson, writeJson } from '../storage/files.js'

export const CONNECTOR_BINARY_MANIFEST_NAME = 'connector-binary-manifest.json'
export const CONNECTOR_BINARY_DIR = 'connector-bin'
const CURRENT_NAME = 'current.json'
const PREVIOUS_NAME = 'previous.json'
const DEFAULT_TIMEOUT_MS = 60_000
const MAX_MANIFEST_BYTES = 1024 * 1024
const MAX_BINARY_BYTES = 64 * 1024 * 1024

export interface ConnectorBinaryManifestEntry {
  /** Relative path inside the plugin package. Absolute paths and traversal are rejected. */
  path: string
  sha256: string
  size?: number
  /** Optional absolute/relative download URL for remote installation. */
  url?: string
}

export interface ConnectorBinaryManifest {
  schemaVersion: 1
  connectorVersion: string
  /** Wire/control contract the binary implements. A mismatch is never silently ignored. */
  contractVersion: number
  platforms: Record<string, ConnectorBinaryManifestEntry>
}

export interface InstalledConnectorBinary {
  version: string
  /** Absolute path to the verified executable. */
  path: string
  sha256: string
  installedAt: string
  contractVersion: number
}

interface BinaryPointer {
  schemaVersion: 1
  version: string
  /** Relative to stateRoot so moving the data directory does not break the pointer. */
  path: string
  sha256: string
  installedAt: string
  contractVersion: number
}

export interface ConnectorBinaryResolution {
  manifest: ConnectorBinaryManifest
  entry: ConnectorBinaryManifestEntry
  path: string
}

function binaryError(code: string, message: string): Error & { code: string } {
  return Object.assign(new Error(message), { code })
}

export function platformKey(platform = process.platform, arch = process.arch): string {
  return `${platform}-${arch}`
}

function safeRelativePath(value: string): boolean {
  if (!value || value.includes('\0') || /^[a-zA-Z]:/.test(value) || value.startsWith('/') || value.startsWith('\\')) return false
  return value.split(/[\\/]+/).every(part => part !== '' && part !== '.' && part !== '..')
}

export function validateConnectorBinaryManifest(value: unknown): ConnectorBinaryManifest {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制清单格式无效。')
  }
  const root = value as Record<string, unknown>
  if (root.schemaVersion !== 1) throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制清单版本不受支持。')
  if (typeof root.connectorVersion !== 'string' || !/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(root.connectorVersion)) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制版本无效。')
  }
  if (!Number.isSafeInteger(root.contractVersion) || (root.contractVersion as number) <= 0) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 协议版本无效。')
  }
  if (!root.platforms || typeof root.platforms !== 'object' || Array.isArray(root.platforms)) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制清单缺少平台表。')
  }
  const platforms: Record<string, ConnectorBinaryManifestEntry> = {}
  for (const [key, raw] of Object.entries(root.platforms as Record<string, unknown>)) {
    if (!/^[a-z0-9-]+$/.test(key) || !raw || typeof raw !== 'object' || Array.isArray(raw)) {
      throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', `平台条目无效：${key}`)
    }
    const entry = raw as Record<string, unknown>
    if (typeof entry.path !== 'string' || !safeRelativePath(entry.path)) {
      throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', `平台 ${key} 的二进制路径无效。`)
    }
    if (typeof entry.sha256 !== 'string' || !/^[a-f0-9]{64}$/i.test(entry.sha256)) {
      throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', `平台 ${key} 的校验和无效。`)
    }
    if (entry.size !== undefined && (!Number.isSafeInteger(entry.size) || (entry.size as number) < 0)) {
      throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', `平台 ${key} 的大小无效。`)
    }
    if (entry.url !== undefined) {
      if (typeof entry.url !== 'string' || !/^https?:\/\//i.test(entry.url)) {
        throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', `平台 ${key} 的下载地址无效。`)
      }
    }
    platforms[key] = {
      path: entry.path,
      sha256: entry.sha256.toLowerCase(),
      ...(entry.size === undefined ? {} : { size: entry.size as number }),
      ...(entry.url === undefined ? {} : { url: entry.url }),
    }
  }
  return {
    schemaVersion: 1,
    connectorVersion: root.connectorVersion,
    contractVersion: root.contractVersion as number,
    platforms,
  }
}

export async function readConnectorBinaryManifest(root: string): Promise<ConnectorBinaryManifest> {
  const path = join(root, CONNECTOR_BINARY_MANIFEST_NAME)
  const value = await readJson<unknown>(path)
  if (value === null) throw binaryError('CONNECTOR_BINARY_MANIFEST_MISSING', `未找到 Connector 二进制清单：${path}`)
  return validateConnectorBinaryManifest(value)
}

/** Resolve the bundled binary entry for one platform without executing or copying it. */
export async function resolveBundledConnectorBinary(
  root: string,
  platform = platformKey(),
): Promise<ConnectorBinaryResolution> {
  const manifest = await readConnectorBinaryManifest(root)
  const entry = manifest.platforms[platform]
  if (!entry) throw binaryError('CONNECTOR_BINARY_UNSUPPORTED_PLATFORM', `当前平台没有打包的 Connector 二进制：${platform}`)
  const path = resolve(root, entry.path)
  if (relative(resolve(root), path).startsWith(`..${sep}`) || resolve(root) === path) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制路径超出插件目录。')
  }
  return { manifest, entry, path }
}

export function sha256File(path: string): Promise<string> {
  return new Promise((resolveDigest, reject) => {
    const hash = createHash('sha256')
    const stream = createReadStream(path)
    stream.on('data', chunk => hash.update(chunk))
    stream.on('error', reject)
    stream.on('end', () => resolveDigest(hash.digest('hex')))
  })
}

function validatePointer(value: unknown): BinaryPointer | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const record = value as Record<string, unknown>
  if (record.schemaVersion !== 1 || typeof record.version !== 'string' || !record.version
    || typeof record.path !== 'string' || !safeRelativePath(record.path)
    || typeof record.sha256 !== 'string' || !/^[a-f0-9]{64}$/i.test(record.sha256)
    || typeof record.installedAt !== 'string') return null
  return {
    schemaVersion: 1,
    version: record.version,
    path: record.path,
    sha256: record.sha256.toLowerCase(),
    installedAt: record.installedAt,
    contractVersion: Number.isSafeInteger(record.contractVersion) ? record.contractVersion as number : 1,
  }
}

async function readPointer(stateRoot: string, name: string): Promise<BinaryPointer | null> {
  return validatePointer(await readJson<unknown>(join(stateRoot, CONNECTOR_BINARY_DIR, name)))
}

function resolvePointer(stateRoot: string, pointer: BinaryPointer): { path: string; validPath: boolean } {
  const binaryRoot = resolve(stateRoot)
  const path = resolve(stateRoot, pointer.path)
  const rel = relative(binaryRoot, path)
  return { path, validPath: rel !== '' && !rel.startsWith(`..${sep}`) && !rel.startsWith('..') }
}

async function verifyExisting(stateRoot: string, pointer: BinaryPointer): Promise<InstalledConnectorBinary | null> {
  const resolved = resolvePointer(stateRoot, pointer)
  if (!resolved.validPath) return null
  try {
    const file = await stat(resolved.path)
    if (!file.isFile() || await sha256File(resolved.path) !== pointer.sha256) return null
  } catch {
    return null
  }
  return {
    version: pointer.version,
    path: resolved.path,
    sha256: pointer.sha256,
    installedAt: pointer.installedAt,
    contractVersion: pointer.contractVersion,
  }
}

export interface InstallConnectorBinaryOptions {
  sourceRoot: string
  stateRoot: string
  platform?: string
  now?: Date
}

interface VerifiedBinaryFile {
  manifest: ConnectorBinaryManifest
  stateRoot: string
  platform: string
  sourceFile: string
  targetName: string
  digest: string
  now?: Date
}

async function publishVerifiedBinary(options: VerifiedBinaryFile): Promise<InstalledConnectorBinary> {
  const { manifest, stateRoot, sourceFile, targetName, digest } = options
  const entry = manifest.platforms[options.platform]
  if (!entry) {
    throw binaryError('CONNECTOR_BINARY_UNSUPPORTED_PLATFORM', `当前平台没有打包的 Connector 二进制：${options.platform}`)
  }
  const binaryRoot = join(stateRoot, CONNECTOR_BINARY_DIR)
  await mkdir(binaryRoot, { recursive: true, mode: 0o700 })
  const version = manifest.connectorVersion.replace(/[^A-Za-z0-9._+-]/g, '_')
  const targetDir = join(binaryRoot, version)
  const targetPath = join(targetDir, targetName)
  const existing = await readPointer(stateRoot, CURRENT_NAME)
  const existingResolved = existing ? await verifyExisting(stateRoot, existing) : null
  if (!existingResolved || existingResolved.path !== targetPath || existingResolved.sha256 !== digest) {
    const stagingDir = `${targetDir}.partial-${randomUUID()}`
    await mkdir(stagingDir, { recursive: true, mode: 0o700 })
    const stagedPath = join(stagingDir, targetName)
    try {
      await copyFile(sourceFile, stagedPath)
      await chmod(stagedPath, 0o755)
      const handle = await open(stagedPath, 'r+')
      try { await handle.sync() } finally { await handle.close() }
      if (await sha256File(stagedPath) !== entry.sha256) {
        throw binaryError('CONNECTOR_BINARY_CHECKSUM_MISMATCH', '安装后的 Connector 二进制校验失败。')
      }
      let retired: string | null = null
      try {
        const currentTarget = await stat(targetDir)
        if (currentTarget.isDirectory()) {
          retired = `${targetDir}.retired-${randomUUID()}`
          await rename(targetDir, retired)
        }
      } catch (error) {
        if (!hasCode(error, 'ENOENT')) throw error
      }
      try {
        await rename(stagingDir, targetDir)
      } catch (error) {
        if (retired) await rename(retired, targetDir).catch(() => undefined)
        throw error
      }
      if (retired) await rm(retired, { recursive: true, force: true }).catch(() => undefined)
    } finally {
      await rm(stagingDir, { recursive: true, force: true }).catch(() => undefined)
    }
  }

  if (existing && existing.path !== relative(stateRoot, targetPath)) {
    const previous = await readPointer(stateRoot, PREVIOUS_NAME)
    const previousValid = await verifyExisting(stateRoot, existing)
    if (previousValid) {
      await writeJson(join(binaryRoot, PREVIOUS_NAME), existing)
    } else if (previous === null) {
      await rm(join(binaryRoot, PREVIOUS_NAME), { force: true })
    }
  }
  const installedAt = (options.now ?? new Date()).toISOString()
  const pointer: BinaryPointer = {
    schemaVersion: 1,
    version,
    path: relative(stateRoot, targetPath).split(sep).join('/'),
    sha256: digest,
    installedAt,
    contractVersion: manifest.contractVersion,
  }
  await writeJson(join(binaryRoot, CURRENT_NAME), pointer)
  return { version, path: targetPath, sha256: digest, installedAt, contractVersion: manifest.contractVersion }
}

/**
 * Verifies the bundled binary, publishes it into a versioned directory with a
 * same-filesystem rename, and advances the pointer only after a full fsync +
 * digest check. A bad manifest or checksum never touches the current version.
 */
export async function installConnectorBinary(options: InstallConnectorBinaryOptions): Promise<InstalledConnectorBinary> {
  const { sourceRoot, stateRoot } = options
  const platform = options.platform ?? platformKey()
  const manifest = await readConnectorBinaryManifest(sourceRoot)
  const entry = manifest.platforms[platform]
  if (!entry) throw binaryError('CONNECTOR_BINARY_UNSUPPORTED_PLATFORM', `当前平台没有打包的 Connector 二进制：${platform}`)
  const sourcePath = resolve(sourceRoot, entry.path)
  const sourceRel = relative(resolve(sourceRoot), sourcePath)
  if (sourceRel === '' || sourceRel.startsWith(`..${sep}`) || sourceRel.startsWith('..')) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制路径超出插件目录。')
  }
  const sourceStat = await stat(sourcePath)
  if (!sourceStat.isFile()) throw binaryError('CONNECTOR_BINARY_MISSING', `未找到 Connector 二进制：${sourcePath}`)
  if (entry.size !== undefined && sourceStat.size !== entry.size) {
    throw binaryError('CONNECTOR_BINARY_CHECKSUM_MISMATCH', 'Connector 二进制大小与清单不一致。')
  }
  const digest = await sha256File(sourcePath)
  if (digest !== entry.sha256) {
    throw binaryError('CONNECTOR_BINARY_CHECKSUM_MISMATCH', 'Connector 二进制校验和与清单不一致。')
  }
  return publishVerifiedBinary({
    manifest,
    stateRoot,
    platform,
    sourceFile: sourcePath,
    targetName: basename(entry.path),
    digest,
    ...(options.now === undefined ? {} : { now: options.now }),
  })
}

async function installDownloadedBinary(
  manifest: ConnectorBinaryManifest,
  platform: string,
  filePath: string,
  stateRoot: string,
  digest: string,
  now?: Date,
): Promise<InstalledConnectorBinary> {
  const entry = manifest.platforms[platform]
  if (!entry) throw binaryError('CONNECTOR_BINARY_UNSUPPORTED_PLATFORM', `当前平台没有打包的 Connector 二进制：${platform}`)
  return publishVerifiedBinary({
    manifest,
    stateRoot,
    platform,
    sourceFile: filePath,
    targetName: basename(entry.path),
    digest,
    ...(now === undefined ? {} : { now }),
  })
}

export interface DownloadConnectorBinaryOptions {
  manifestUrl: string
  stateRoot: string
  platform?: string
  fetchImpl?: typeof fetch
  timeoutMs?: number
  maxBinaryBytes?: number
  now?: Date
}

async function fetchWithTimeout(
  url: string,
  fetchImpl: typeof fetch,
  timeoutMs: number,
  accept: string,
): Promise<Response> {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), timeoutMs)
  try {
    return await fetchImpl(url, {
      signal: controller.signal,
      headers: { accept },
      redirect: 'follow',
    })
  } catch (error) {
    if (controller.signal.aborted) {
      throw binaryError('CONNECTOR_BINARY_DOWNLOAD_TIMEOUT', `下载超时：${url}`)
    }
    throw binaryError('CONNECTOR_BINARY_DOWNLOAD_FAILED', `下载失败：${error instanceof Error ? error.message : String(error)}`)
  } finally {
    clearTimeout(timer)
  }
}

/**
 * Downloads a manifest + platform binary, verifies size and SHA-256 before
 * publishing it atomically; a failed download never replaces the current binary.
 */
export async function downloadConnectorBinary(
  options: DownloadConnectorBinaryOptions,
): Promise<{ binary: InstalledConnectorBinary; manifest: ConnectorBinaryManifest }> {
  const platform = options.platform ?? platformKey()
  const fetchImpl = options.fetchImpl ?? fetch
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS
  const maxBinaryBytes = options.maxBinaryBytes ?? MAX_BINARY_BYTES
  const manifestResponse = await fetchWithTimeout(
    options.manifestUrl,
    fetchImpl,
    timeoutMs,
    'application/json',
  )
  if (!manifestResponse.ok) {
    throw binaryError('CONNECTOR_BINARY_DOWNLOAD_FAILED', `二进制清单下载失败：HTTP ${manifestResponse.status}`)
  }
  const manifestBytes = new Uint8Array(await manifestResponse.arrayBuffer())
  if (manifestBytes.byteLength > MAX_MANIFEST_BYTES) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制清单过大。')
  }
  let rawManifest: unknown
  try {
    rawManifest = JSON.parse(new TextDecoder().decode(manifestBytes))
  } catch {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', 'Connector 二进制清单无法解析。')
  }
  const manifest = validateConnectorBinaryManifest(rawManifest)
  const entry = manifest.platforms[platform]
  if (!entry) throw binaryError('CONNECTOR_BINARY_UNSUPPORTED_PLATFORM', `当前平台没有可用的 Connector 二进制：${platform}`)
  const binaryUrl = entry.url
    ? new URL(entry.url, options.manifestUrl).toString()
    : new URL(entry.path, options.manifestUrl).toString()
  if (!/^https?:\/\//i.test(binaryUrl)) {
    throw binaryError('CONNECTOR_BINARY_MANIFEST_INVALID', `二进制下载地址无效：${binaryUrl}`)
  }
  const binaryResponse = await fetchWithTimeout(binaryUrl, fetchImpl, timeoutMs, 'application/octet-stream')
  if (!binaryResponse.ok) {
    throw binaryError('CONNECTOR_BINARY_DOWNLOAD_FAILED', `二进制下载失败：HTTP ${binaryResponse.status}`)
  }
  const declaredLength = Number(binaryResponse.headers.get('content-length') ?? Number.NaN)
  if (Number.isFinite(declaredLength) && declaredLength > maxBinaryBytes) {
    throw binaryError('CONNECTOR_BINARY_TOO_LARGE', `Connector 二进制超过大小上限：${declaredLength}`)
  }
  const bytes = new Uint8Array(await binaryResponse.arrayBuffer())
  if (bytes.byteLength > maxBinaryBytes) {
    throw binaryError('CONNECTOR_BINARY_TOO_LARGE', `Connector 二进制超过大小上限：${bytes.byteLength}`)
  }
  if (entry.size !== undefined && bytes.byteLength !== entry.size) {
    throw binaryError('CONNECTOR_BINARY_CHECKSUM_MISMATCH', 'Connector 二进制大小与清单不一致。')
  }
  const digest = createHash('sha256').update(bytes).digest('hex')
  if (digest !== entry.sha256) {
    throw binaryError('CONNECTOR_BINARY_CHECKSUM_MISMATCH', 'Connector 二进制校验和与清单不一致。')
  }
  const temporary = join(options.stateRoot, `.connector-download-${randomUUID()}.bin`)
  await mkdir(options.stateRoot, { recursive: true, mode: 0o700 })
  try {
    await writeFile(temporary, bytes, { mode: 0o600 })
    const binary = await installDownloadedBinary(
      manifest,
      platform,
      temporary,
      options.stateRoot,
      digest,
      options.now,
    )
    return { binary, manifest }
  } finally {
    await rm(temporary, { force: true }).catch(() => undefined)
  }
}

export interface EnsureConnectorBinaryOptions {
  stateRoot: string
  pluginVersion: string
  expectedContractVersion: number
  localRoot?: string
  manifestUrl?: string
  platform?: string
  fetchImpl?: typeof fetch
  now?: Date
  forceInstall?: boolean
}

export interface EnsuredConnectorBinary {
  binary: InstalledConnectorBinary
  source: 'installed' | 'bundled' | 'download'
}

function checkCompatibility(
  pluginVersion: string,
  binary: InstalledConnectorBinary,
  expectedContractVersion: number,
): void {
  const compatibility = connectorCompatibility(
    pluginVersion,
    binary.version,
    binary.contractVersion,
    expectedContractVersion,
  )
  if (!compatibility.compatible) {
    throw binaryError(
      'CONNECTOR_BINARY_INCOMPATIBLE',
      compatibility.reason ?? 'Connector 二进制与插件版本不兼容。',
    )
  }
}

/**
 * Resolves a usable Connector binary: verified installed binary first, then a
 * bundled manifest, then a remote manifest download. Incompatible versions are
 * never used silently; when everything fails the reason is surfaced to the UI.
 */
export async function ensureConnectorBinary(
  options: EnsureConnectorBinaryOptions,
): Promise<EnsuredConnectorBinary> {
  const platform = options.platform ?? platformKey()
  const failures: string[] = []
  if (!options.forceInstall) {
    const installed = await currentConnectorBinary(options.stateRoot)
    if (installed) {
      try {
        checkCompatibility(options.pluginVersion, installed, options.expectedContractVersion)
        return { binary: installed, source: 'installed' }
      } catch (error) {
        failures.push(error instanceof Error ? error.message : String(error))
      }
    }
  }
  if (options.localRoot) {
    try {
      const manifest = await readConnectorBinaryManifest(options.localRoot)
      const entry = manifest.platforms[platform]
      if (entry && options.localRoot) {
        const manifestCompatibility = connectorCompatibility(
          options.pluginVersion,
          manifest.connectorVersion,
          manifest.contractVersion,
          options.expectedContractVersion,
        )
        if (!manifestCompatibility.compatible) {
          throw binaryError('CONNECTOR_BINARY_INCOMPATIBLE', manifestCompatibility.reason ?? 'Connector 二进制版本不兼容。')
        }
        const binary = await installConnectorBinary({
          sourceRoot: options.localRoot,
          stateRoot: options.stateRoot,
          platform,
          ...(options.now === undefined ? {} : { now: options.now }),
        })
        return { binary, source: 'bundled' }
      }
      if (!entry) failures.push(`当前平台没有打包的 Connector 二进制：${platform}`)
    } catch (error) {
      if ((error as { code?: string }).code !== 'CONNECTOR_BINARY_MANIFEST_MISSING') {
        failures.push(error instanceof Error ? error.message : String(error))
      }
    }
  }
  if (options.manifestUrl) {
    try {
      const downloaded = await downloadConnectorBinary({
        manifestUrl: options.manifestUrl,
        stateRoot: options.stateRoot,
        platform,
        ...(options.fetchImpl === undefined ? {} : { fetchImpl: options.fetchImpl }),
        ...(options.now === undefined ? {} : { now: options.now }),
      })
      checkCompatibility(options.pluginVersion, downloaded.binary, options.expectedContractVersion)
      return { binary: downloaded.binary, source: 'download' }
    } catch (error) {
      failures.push(error instanceof Error ? error.message : String(error))
    }
  }
  throw binaryError(
    'CONNECTOR_BINARY_UNAVAILABLE',
    failures.length > 0
      ? `无法准备 Connector 二进制：${failures.join('；')}`
      : '未找到可用的 Connector 二进制，请检查插件打包或配置 AA_CONNECTOR_BINARY_MANIFEST_URL。',
  )
}

/** Returns the verified current binary, or null when absent/corrupt. Never executes it. */
export async function currentConnectorBinary(stateRoot: string): Promise<InstalledConnectorBinary | null> {
  const pointer = await readPointer(stateRoot, CURRENT_NAME)
  if (!pointer) return null
  return verifyExisting(stateRoot, pointer)
}

/** Swaps current and previous pointers after re-verifying the rollback target. */
export async function rollbackConnectorBinary(stateRoot: string): Promise<InstalledConnectorBinary> {
  const current = await readPointer(stateRoot, CURRENT_NAME)
  const previous = await readPointer(stateRoot, PREVIOUS_NAME)
  if (!previous) throw binaryError('CONNECTOR_BINARY_NO_PREVIOUS', '没有可回滚的上一版 Connector 二进制。')
  const verifiedPrevious = await verifyExisting(stateRoot, previous)
  if (!verifiedPrevious) throw binaryError('CONNECTOR_BINARY_CORRUPT', '上一版 Connector 二进制缺失或校验失败，无法回滚。')
  const binaryRoot = join(stateRoot, CONNECTOR_BINARY_DIR)
  if (current) await writeJson(join(binaryRoot, PREVIOUS_NAME), current)
  else await rm(join(binaryRoot, PREVIOUS_NAME), { force: true })
  await writeJson(join(binaryRoot, CURRENT_NAME), previous)
  return verifiedPrevious
}

/** Keeps version directories for current and previous; older versions are disposable. */
export async function pruneConnectorBinaries(stateRoot: string): Promise<void> {
  const binaryRoot = join(stateRoot, CONNECTOR_BINARY_DIR)
  const keep = new Set<string>()
  for (const name of [CURRENT_NAME, PREVIOUS_NAME]) {
    const pointer = await readPointer(stateRoot, name)
    if (!pointer) continue
    const first = pointer.path.split('/')[1]
    if (first) keep.add(first)
  }
  let entries: string[]
  try { entries = await readdir(binaryRoot) } catch { return }
  for (const entry of entries) {
    if (entry.startsWith('.') || keep.has(entry)) continue
    const path = join(binaryRoot, entry)
    const info = await stat(path).catch(() => null)
    if (info?.isDirectory() || entry.includes('.partial-') || entry.includes('.retired-')) {
      await rm(path, { recursive: true, force: true }).catch(() => undefined)
    }
  }
}

export interface ConnectorCompatibility {
  compatible: boolean
  reason?: string
}

function numericParts(version: string): [number, number, number] | null {
  const match = /^(\d+)\.(\d+)\.(\d+)/.exec(version)
  if (!match) return null
  return [Number(match[1]), Number(match[2]), Number(match[3])]
}

/** Same major, N/N-1 minor, same control contract. Never silently downgrade across majors. */
export function connectorCompatibility(
  pluginVersion: string,
  binaryVersion: string,
  contractVersion: number,
  expectedContractVersion: number,
): ConnectorCompatibility {
  if (contractVersion !== expectedContractVersion) {
    return {
      compatible: false,
      reason: `Connector 控制协议不匹配：需要 ${expectedContractVersion}，二进制为 ${contractVersion}。请更新插件或 Connector 二进制。`,
    }
  }
  const plugin = numericParts(pluginVersion)
  const binary = numericParts(binaryVersion)
  if (!plugin || !binary) return { compatible: false, reason: 'Connector 或插件版本格式无效。' }
  if (plugin[0] !== binary[0] || Math.abs(plugin[1] - binary[1]) > 1) {
    return {
      compatible: false,
      reason: `Connector 版本 ${binaryVersion} 与插件版本 ${pluginVersion} 不兼容，请重新构建并安装匹配的二进制。`,
    }
  }
  return { compatible: true }
}

export function describeBinaryState(stateRoot: string): Promise<{
  current: InstalledConnectorBinary | null
  previous: InstalledConnectorBinary | null
  directory: string
}> {
  return Promise.all([currentConnectorBinary(stateRoot), readPointer(stateRoot, PREVIOUS_NAME).then(pointer =>
    pointer ? verifyExisting(stateRoot, pointer) : null)]).then(([current, previous]) => ({
    current,
    previous,
    directory: join(stateRoot, CONNECTOR_BINARY_DIR),
  }))
}
