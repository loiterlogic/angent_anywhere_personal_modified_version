import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { access, chmod, copyFile, cp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { constants } from 'node:fs'
import { basename, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const repoRoot = fileURLToPath(new URL('../../', import.meta.url))
const targetRoot = fileURLToPath(new URL('../lib/', import.meta.url))
const platform = `${process.platform}-${process.arch}`
const executable = process.platform === 'win32' ? 'aa-connector.exe' : 'aa-connector'
const candidates = [
  process.env['AA_CONNECTOR_BINARY'],
  join(repoRoot, 'rust', 'target', 'release', executable),
  join(repoRoot, 'rust', 'target', 'debug', executable),
].filter((value): value is string => Boolean(value))

let source: string | null = null
for (const candidate of candidates) {
  try {
    await access(candidate, constants.R_OK)
    source = candidate
    break
  } catch { /* try the next candidate */ }
}
if (!source) {
  throw new Error(`未找到 aa-connector 二进制。请先运行 cargo build -p aa-connector --release，或设置 AA_CONNECTOR_BINARY。`)
}

let versionOutput: { version?: unknown; contractVersion?: unknown }
try {
  versionOutput = JSON.parse(execFileSync(source, ['version'], { encoding: 'utf8', timeout: 10_000 })) as typeof versionOutput
} catch (error) {
  throw new Error(`无法读取 Connector 二进制版本：${error instanceof Error ? error.message : String(error)}`)
}
if (typeof versionOutput.version !== 'string' || !Number.isSafeInteger(versionOutput.contractVersion)) {
  throw new Error('Connector 二进制 version 输出无效。')
}
const binaryDirectory = join(targetRoot, 'connector-bin', platform)
await mkdir(binaryDirectory, { recursive: true, mode: 0o700 })
const destination = join(binaryDirectory, executable)
await copyFile(source, destination)
await chmod(destination, 0o755)
const bytes = await readFile(destination)
const manifest = {
  schemaVersion: 1,
  connectorVersion: versionOutput.version,
  contractVersion: versionOutput.contractVersion,
  platforms: {
    [platform]: {
      path: `connector-bin/${platform}/${executable}`,
      sha256: createHash('sha256').update(bytes).digest('hex'),
      size: bytes.byteLength,
    },
  },
}
await mkdir(targetRoot, { recursive: true })
await writeFile(join(targetRoot, 'connector-binary-manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`)

// The runtime adapters still live in Python and run as a managed worker
// (`connector/connector/worker.py`) under the Rust connector. Copy the
// connector package next to the binary so the plugin can launch it with the
// configured or discovered Python interpreter.
const workerRoot = join(targetRoot, 'bundled-connector')
await rm(workerRoot, { recursive: true, force: true })
await cp(join(repoRoot, 'connector', 'pyproject.toml'), join(workerRoot, 'pyproject.toml'))
await cp(join(repoRoot, 'connector', 'README.md'), join(workerRoot, 'README.md'))
await cp(join(repoRoot, 'connector', 'connector'), join(workerRoot, 'connector'), {
  recursive: true,
  filter: (src) => {
    const name = basename(src)
    return !['__pycache__', '.venv', 'node_modules', 'tests', '.pytest_cache', '.ruff_cache', 'uv.lock'].includes(name)
      && !name.endsWith('.pyc') && !name.endsWith('.pyo')
  },
})
console.log(`已打包 Rust Connector 二进制 ${versionOutput.version}（${platform}），并复制 Python worker 源码。`)
