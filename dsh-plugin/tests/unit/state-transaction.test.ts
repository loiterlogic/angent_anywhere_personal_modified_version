import assert from 'node:assert/strict'
import { mkdtemp, mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

import { hasCode } from '../../src/host/storage/files.ts'
import { recoverStateTransactions, runStateTransaction } from '../../src/host/storage/transaction.ts'

async function readOrNull(path: string): Promise<string | null> {
  try { return await readFile(path, 'utf8') } catch (error) {
    if (hasCode(error, 'ENOENT')) return null
    throw error
  }
}

test('grouped credential edits apply together and leave no journal', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aa-state-tx-'))
  try {
    await writeFile(join(root, 'account.json'), '{"old":true}\n')
    await writeFile(join(root, 'settings.json'), '{"apiBaseUrl":"https://old.test"}\n')
    await runStateTransaction(root, [
      { path: 'account.json', content: null },
      { path: 'settings.json', content: '{"apiBaseUrl":"https://new.test"}\n' },
    ])
    assert.equal(await readOrNull(join(root, 'account.json')), null)
    assert.equal(await readOrNull(join(root, 'settings.json')), '{"apiBaseUrl":"https://new.test"}\n')
    const transactions = await readdir(join(root, '.state-transactions')).catch(() => [])
    assert.deepEqual(transactions, [])
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test('a failure halfway restores every file and removes the journal', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aa-state-tx-'))
  try {
    await writeFile(join(root, 'account.json'), 'old-account')
    await writeFile(join(root, 'settings.json'), 'old-settings')
    await assert.rejects(
      runStateTransaction(root, [
        { path: 'settings.json', content: 'new-settings' },
        { path: 'account.json', content: 'new-account' },
      ], {
        beforeApply: index => {
          if (index === 1) throw new Error('injected crash')
        },
      }),
      /injected crash/,
    )
    assert.equal(await readOrNull(join(root, 'settings.json')), 'old-settings')
    assert.equal(await readOrNull(join(root, 'account.json')), 'old-account')
    const transactions = await readdir(join(root, '.state-transactions')).catch(() => [])
    assert.deepEqual(transactions, [])
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test('an interrupted transaction journal is rolled back on the next startup', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aa-state-tx-'))
  try {
    await writeFile(join(root, 'account.json'), 'partially-written')
    await writeFile(join(root, 'settings.json'), 'new-but-uncommitted')
    const directory = join(root, '.state-transactions', 'interrupted')
    await mkdir(directory, { recursive: true })
    await writeFile(join(directory, 'before-0'), 'original-account')
    await writeFile(join(directory, 'journal.json'), JSON.stringify({
      schemaVersion: 1,
      id: 'interrupted',
      startedAt: '2026-12-15T00:00:00.000Z',
      operations: [
        { path: 'account.json', existed: true, backup: 'before-0' },
        { path: 'settings.json', existed: false, backup: null },
      ],
    }))
    assert.equal(await recoverStateTransactions(root), 1)
    assert.equal(await readOrNull(join(root, 'account.json')), 'original-account')
    assert.equal(await readOrNull(join(root, 'settings.json')), null)
    assert.deepEqual(await readdir(join(root, '.state-transactions')), [])
    // The journal is consumed once.
    assert.equal(await recoverStateTransactions(root), 0)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test('absolute, traversal and duplicate mutation paths are rejected before writing', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aa-state-tx-'))
  try {
    for (const mutation of [
      { path: '../outside.json', content: 'x' },
      { path: '/etc/passwd', content: 'x' },
    ]) {
      await assert.rejects(
        runStateTransaction(root, [mutation]),
        (error: unknown) => (error as { code?: string }).code === 'STATE_TRANSACTION_INVALID_PATH',
      )
    }
    await assert.rejects(
      runStateTransaction(root, [
        { path: 'settings.json', content: 'a' },
        { path: 'settings.json', content: 'b' },
      ]),
      (error: unknown) => (error as { code?: string }).code === 'STATE_TRANSACTION_DUPLICATE',
    )
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
