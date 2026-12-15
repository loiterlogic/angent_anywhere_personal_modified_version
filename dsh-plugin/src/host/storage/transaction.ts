import { randomUUID } from 'node:crypto'
import { chmod, copyFile, mkdir, open, readdir, readFile, rename, rm, stat } from 'node:fs/promises'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { hasCode, readJson, writeJson } from './files.js'

const TRANSACTION_ROOT = '.state-transactions'

export interface StateMutation {
  /** Path relative to the state root. Absolute paths and traversal are rejected. */
  path: string
  /** File content, or null to delete the file inside the transaction. */
  content: string | null
}

interface JournalOperation {
  path: string
  existed: boolean
  backup: string | null
}

interface StateJournal {
  schemaVersion: 1
  id: string
  startedAt: string
  operations: JournalOperation[]
}

export interface StateTransactionOptions {
  /** Test seam; called before each mutation is applied. */
  beforeApply?: (index: number, path: string) => Promise<void> | void
  now?: () => Date
}

function transactionError(code: string, message: string): Error & { code: string } {
  return Object.assign(new Error(message), { code })
}

function normalizeRelative(root: string, path: string): string {
  if (!path || path.includes('\0') || path.startsWith('/') || path.startsWith('\\') || /^[a-zA-Z]:/.test(path)) {
    throw transactionError('STATE_TRANSACTION_INVALID_PATH', `状态文件路径无效：${path}`)
  }
  const absoluteRoot = resolve(root)
  const absolute = resolve(absoluteRoot, path)
  const rel = relative(absoluteRoot, absolute)
  if (!rel || rel === '..' || rel.startsWith(`..${sep}`) || rel.startsWith('..')) {
    throw transactionError('STATE_TRANSACTION_INVALID_PATH', `状态文件路径超出数据目录：${path}`)
  }
  return rel.split(sep).join('/')
}

function validateJournal(value: unknown): StateJournal {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw transactionError('STATE_TRANSACTION_JOURNAL_INVALID', '状态事务日志格式无效。')
  }
  const root = value as Record<string, unknown>
  if (root.schemaVersion !== 1 || typeof root.id !== 'string' || typeof root.startedAt !== 'string'
    || !Array.isArray(root.operations)) {
    throw transactionError('STATE_TRANSACTION_JOURNAL_INVALID', '状态事务日志版本无效。')
  }
  const operations: JournalOperation[] = root.operations.map(raw => {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
      throw transactionError('STATE_TRANSACTION_JOURNAL_INVALID', '状态事务日志操作无效。')
    }
    const entry = raw as Record<string, unknown>
    if (typeof entry.path !== 'string' || typeof entry.existed !== 'boolean'
      || (entry.backup !== null && (typeof entry.backup !== 'string' || entry.backup.includes('/') || entry.backup.includes('\\') || entry.backup === '..'))) {
      throw transactionError('STATE_TRANSACTION_JOURNAL_INVALID', '状态事务日志备份记录无效。')
    }
    return { path: entry.path, existed: entry.existed, backup: entry.backup }
  })
  return { schemaVersion: 1, id: root.id, startedAt: root.startedAt, operations }
}

async function writeAtomic(path: string, content: string): Promise<void> {
  await mkdir(dirname(path), { recursive: true, mode: 0o700 })
  const temporary = `${path}.${randomUUID()}.tmp`
  const file = await open(temporary, 'wx', 0o600)
  try {
    try {
      await file.writeFile(content)
      await file.sync()
    } finally {
      await file.close()
    }
    await rename(temporary, path)
  } finally {
    await rm(temporary, { force: true }).catch(() => undefined)
  }
}

async function copyAtomic(source: string, target: string): Promise<void> {
  await mkdir(dirname(target), { recursive: true, mode: 0o700 })
  const temporary = `${target}.${randomUUID()}.tmp`
  try {
    await copyFile(source, temporary)
    await chmod(temporary, 0o600)
    const handle = await open(temporary, 'r+')
    try { await handle.sync() } finally { await handle.close() }
    await rename(temporary, target)
  } finally {
    await rm(temporary, { force: true }).catch(() => undefined)
  }
}

async function rollbackJournal(root: string, directory: string, journal: StateJournal): Promise<void> {
  for (const operation of [...journal.operations].reverse()) {
    const target = resolve(root, operation.path)
    if (operation.existed && operation.backup) {
      await copyAtomic(join(directory, operation.backup), target)
    } else {
      await rm(target, { force: true })
    }
  }
  await rm(directory, { recursive: true, force: true })
}

/**
 * Applies a group of credential/state file edits under one recoverable journal.
 *
 * POSIX has no multi-file atomic rename, so the transaction backs up every
 * touched file first, writes a durable intent journal, then applies mutations.
 * A crash mid-apply is rolled back by recoverStateTransactions() on the next
 * manager load; a normal failure restores the backups before rethrowing.
 */
export async function runStateTransaction(
  root: string,
  mutations: readonly StateMutation[],
  options: StateTransactionOptions = {},
): Promise<void> {
  if (mutations.length === 0) return
  const seen = new Set<string>()
  const normalized = mutations.map(mutation => {
    const path = normalizeRelative(root, mutation.path)
    if (seen.has(path)) throw transactionError('STATE_TRANSACTION_DUPLICATE', `状态事务重复操作：${path}`)
    seen.add(path)
    return { path, content: mutation.content }
  })
  const transactionRoot = join(root, TRANSACTION_ROOT)
  await mkdir(transactionRoot, { recursive: true, mode: 0o700 })
  const id = randomUUID()
  const directory = join(transactionRoot, id)
  await mkdir(directory, { recursive: true, mode: 0o700 })
  const operations: JournalOperation[] = []
  try {
    for (let index = 0; index < normalized.length; index++) {
      const mutation = normalized[index]!
      const target = resolve(root, mutation.path)
      let info: Awaited<ReturnType<typeof stat>> | null = null
      try {
        info = await stat(target)
      } catch (error) {
        if (!hasCode(error, 'ENOENT')) throw error
      }
      if (info && !info.isFile()) {
        throw transactionError('STATE_TRANSACTION_TARGET_INVALID', `状态文件不是普通文件：${mutation.path}`)
      }
      if (info) {
        const backup = `before-${index}`
        await copyFile(target, join(directory, backup))
        await chmod(join(directory, backup), 0o600)
        operations.push({ path: mutation.path, existed: true, backup })
      } else {
        operations.push({ path: mutation.path, existed: false, backup: null })
      }
    }
    const journal: StateJournal = {
      schemaVersion: 1,
      id,
      startedAt: (options.now?.() ?? new Date()).toISOString(),
      operations,
    }
    await writeJson(join(directory, 'journal.json'), journal)
    for (let index = 0; index < normalized.length; index++) {
      const mutation = normalized[index]!
      await options.beforeApply?.(index, mutation.path)
      const target = resolve(root, mutation.path)
      if (mutation.content === null) {
        await rm(target, { force: true })
      } else {
        await writeAtomic(target, mutation.content)
      }
    }
    await rm(directory, { recursive: true, force: true })
  } catch (error) {
    try {
      const journal = await readJson<unknown>(join(directory, 'journal.json'))
      if (journal !== null) await rollbackJournal(root, directory, validateJournal(journal))
      else await rm(directory, { recursive: true, force: true })
    } catch {
      // A failed rollback leaves the journal for recoverStateTransactions() at startup.
    }
    throw error
  }
}

/**
 * Rolls back any transaction interrupted by a crash before the manager reads
 * account/settings/bindings. Missing or unreadable journals fail closed.
 */
export async function recoverStateTransactions(root: string): Promise<number> {
  const transactionRoot = join(root, TRANSACTION_ROOT)
  let entries: string[]
  try {
    entries = await readdir(transactionRoot)
  } catch (error) {
    if (hasCode(error, 'ENOENT')) return 0
    throw error
  }
  let recovered = 0
  for (const entry of entries.sort()) {
    const directory = join(transactionRoot, entry)
    const info = await stat(directory).catch(() => null)
    if (!info?.isDirectory()) continue
    const journalPath = join(directory, 'journal.json')
    const raw = await readFile(journalPath, 'utf8').catch(error => {
      if (hasCode(error, 'ENOENT')) return null
      throw error
    })
    if (raw === null) {
      await rm(directory, { recursive: true, force: true })
      continue
    }
    let parsed: unknown
    try {
      parsed = JSON.parse(raw)
    } catch {
      throw transactionError('STATE_TRANSACTION_JOURNAL_INVALID', '状态事务日志无法解析，已停止以保护凭据。')
    }
    const journal = validateJournal(parsed)
    for (const operation of journal.operations) {
      normalizeRelative(root, operation.path)
      if (operation.backup && !/^before-\d+$/.test(operation.backup)) {
        throw transactionError('STATE_TRANSACTION_JOURNAL_INVALID', '状态事务备份文件名无效。')
      }
    }
    await rollbackJournal(root, directory, journal)
    recovered++
  }
  return recovered
}
