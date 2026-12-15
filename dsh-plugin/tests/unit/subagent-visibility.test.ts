import assert from 'node:assert/strict'
import { test } from 'node:test'

import { NativeSessionSource } from '../../src/host/dsh-runtime/sessions/source.ts'

/**
 * A child conversation is published for its parent and never for the list: the
 * App reaches it through the parent, so a stale or orphaned child must be
 * dropped instead of surfacing as a chat of its own.
 */
function source(visible: string[] = ['parent']) {
  const sessions = new Map<string, { header: { id: string, origin?: string, createdAt: number, isSeeded: boolean, version: number } }>()
  const ctx = {
    sessions: { get: (id: string) => sessions.get(id) },
    workspaceRegistry: { archivedSessionIds: [] as string[] },
    sessionQuery: {},
    get: () => undefined,
  }
  const created = new NativeSessionSource(ctx as never)
  for (const id of visible) created.records.set(id, { header: { id, createdAt: 1, isSeeded: false, version: 4 }, live: false, persisted: true } as never)
  return { created, sessions }
}

test('a remembered child is not a top-level candidate', () => {
  const { created } = source()
  created.rememberChild('child', 'parent', 'research', true)
  assert.equal(created.childContinuable('child'), true)
  assert.deepEqual(created.childCandidates(), ['child'])
  assert.equal(created.isChild('child'), true)
  assert.equal(created.childParent('child'), 'parent')
  assert.equal(created.childName('child'), 'research')
  // The top-level candidate list keeps only real chats.
  assert.deepEqual(created.candidates(), ['parent'])
})

test('a child of a hidden parent is not readable', async () => {
  const { created } = source([])
  created.rememberChild('child', 'parent', null, false)
  assert.equal(await created.childReadable('child'), false)
})

test('an orphaned child forgets its parent link', async () => {
  const { created } = source()
  created.rememberChild('child', 'parent', null, false)
  assert.equal(await created.childReadable('child'), false)
  created.forgetChild('child')
  assert.equal(created.isChild('child'), false)
  assert.equal(created.childParent('child'), undefined)
  assert.equal(created.childContinuable('child'), false)
})
