import { access } from 'node:fs/promises'
import { constants } from 'node:fs'
import { join } from 'node:path'
import { spawn } from 'node:child_process'
import type { ResolvedConfig } from '../config.js'

/**
 * Python runtime worker launched by the Rust connector.
 *
 * Runtime adapters are still implemented in Python (`connector/worker.py`).
 * The Rust binary owns the server transport and spawns this worker as a
 * managed child process. The plugin only has to point it at an interpreter
 * that can import the bundled `connector` package.
 */
export interface WorkerLaunch {
  program: string
  args: string[]
  env: Record<string, string>
  cwd: string
}

export interface WorkerEnvironment {
  sourceDir: string
  interpreter: string
  launch: WorkerLaunch
}

async function executable(path: string): Promise<boolean> {
  try {
    await access(path, constants.X_OK)
    return true
  } catch {
    return false
  }
}

async function exists(path: string): Promise<boolean> {
  try {
    await access(path, constants.R_OK)
    return true
  } catch {
    return false
  }
}

export function workerSourceDir(config: ResolvedConfig): string {
  return join(config.connectorSourceDir, 'connector')
}

/** Interpreter candidates, most specific first. */
export async function findWorkerInterpreter(
  config: ResolvedConfig,
  override = process.env['AA_CONNECTOR_WORKER_PYTHON'],
): Promise<string | null> {
  const candidates: string[] = []
  if (override) candidates.push(override)
  const venvDirs = [join(config.stateRoot, 'connector-worker-venv'), join(config.stateRoot, 'connector-venv')]
  for (const dir of venvDirs) {
    candidates.push(join(dir, 'bin', 'python'), join(dir, 'bin', 'python3'), join(dir, 'Scripts', 'python.exe'))
  }
  candidates.push('/usr/bin/python3', '/usr/local/bin/python3')
  for (const candidate of candidates) {
    if (await executable(candidate)) return candidate
  }
  return null
}

export async function resolveWorkerEnvironment(config: ResolvedConfig): Promise<WorkerEnvironment | null> {
  const sourceDir = workerSourceDir(config)
  if (!(await exists(join(sourceDir, 'worker.py')))) return null
  const interpreter = await findWorkerInterpreter(config)
  if (!interpreter) return null
  const launch: WorkerLaunch = {
    program: interpreter,
    args: ['-m', 'connector.worker'],
    env: {
      PYTHONPATH: config.connectorSourceDir,
      PYTHONUNBUFFERED: '1',
    },
    cwd: config.connectorSourceDir,
  }
  return { sourceDir, interpreter: launch.program, launch }
}

/** Create the worker virtual environment from the bundled connector project. */
export async function prepareWorkerPython(
  config: ResolvedConfig,
  uvPath: string,
  env: NodeJS.ProcessEnv = process.env,
  timeoutMs = 600_000,
): Promise<WorkerEnvironment | null> {
  const sourceDir = workerSourceDir(config)
  if (!(await exists(join(sourceDir, 'worker.py')))) return null
  const pyproject = join(config.connectorSourceDir, 'pyproject.toml')
  if (!(await exists(pyproject))) return null
  const existing = await resolveWorkerEnvironment(config)
  if (existing) return existing
  const venv = join(config.stateRoot, 'connector-worker-venv')
  await runCommand(uvPath, ['sync', '--project', config.connectorSourceDir], {
    ...env,
    UV_PROJECT_ENVIRONMENT: venv,
  }, timeoutMs)
  return await resolveWorkerEnvironment(config)
}

/** Resolve the worker, preparing its uv environment when one is still needed. */
export async function ensureWorkerEnvironment(
  config: ResolvedConfig,
  uvPath: string,
): Promise<WorkerEnvironment | null> {
  const existing = await resolveWorkerEnvironment(config)
  if (existing) return existing
  if (!uvPath) return null
  try {
    return await prepareWorkerPython(config, uvPath)
  } catch {
    return null
  }
}

function runCommand(command: string, args: string[], env: NodeJS.ProcessEnv, timeoutMs: number): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { env, stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true })
    let stderr = ''
    child.stderr?.on('data', (chunk: Buffer) => { stderr += chunk.toString('utf8').slice(-4000) })
    const timer = setTimeout(() => { child.kill(); reject(new Error('准备 Python 运行环境超时。')) }, timeoutMs)
    child.once('error', error => { clearTimeout(timer); reject(error) })
    child.once('exit', code => {
      clearTimeout(timer)
      if (code === 0) resolve()
      else reject(new Error(`准备 Python 运行环境失败（exit ${code}）：${stderr.trim()}`))
    })
  })
}
