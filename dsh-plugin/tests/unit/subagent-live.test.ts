import assert from 'node:assert/strict'
import { test } from 'node:test'

import { sessionId } from '../../src/host/dsh-runtime/identity.ts'
import { SyncFeed } from '../../src/host/dsh-runtime/sync.ts'

/**
 * A child is never visible on its own. The feed has to reach it through its
 * parent: a published child streams, and a child created while the parent
 * runs is discovered from the parent's catalog on its first change.
 */
const PARENT = 'parent'
const CHILD = 'child'

interface Notification { method: string, params: Record<string, unknown> }
interface Capture { sessionId: string, meta: Record<string, unknown> }
interface Internals {
  published: Map<string, string>
  projections: Map<string, unknown>
  run(): Promise<void>
  changes(changes: unknown[], reconcileNow: boolean): Promise<boolean>
}

function harness(options: { catalog?: { id: string, name: string | null, mode: string }[], checkpoints?: boolean } = {}) {
  const { catalog = [], checkpoints = false } = options
  const children = new Map<string, { parent: string, name: string | null, continuable: boolean }>()
  const notifications: Notification[] = []
  const captures: Capture[] = []
  const logs: string[] = []
  const saved = new Map<string, unknown>()
  // The inventory callback has finished; ending it here skips the feed's endless loop.
  const done = new Error('inventory finished')
  const native = {
    diagnostics: { log: (_level: string, event: string) => { logs.push(event) },
      measure: async (_name: string, _details: unknown, run: () => Promise<unknown>) => run() },
    watch: () => () => {},
    visible: async (id: string) => id === PARENT,
    isChild: (id: string) => children.has(id),
    childReadable: async () => true,
    childParent: (id: string) => children.get(id)?.parent,
    parentOf: (id: string) => id === CHILD ? PARENT : undefined,
    subagentChildren: async (parent: string) => parent === PARENT ? catalog : [],
    read: async (id: string) => ({ session: { id, cwd: null, createdAt: 1 }, events: [] }),
    source: {
      state: async () => ({ availability: 'available', reason: null, observedAt: new Date(0).toISOString() }),
      rememberChild: (id: string, parent: string, name: string | null, continuable: boolean) => { children.set(id, { parent, name, continuable }) },
      childName: (id: string) => children.get(id)?.name ?? null,
      forgetChild: (id: string) => { children.delete(id) },
      release: () => {},
      markReadFailed: () => {},
    },
    inventory: async (_signal: AbortSignal, visit?: (entry: { header: { id: string } }) => Promise<void>) => {
      await visit?.({ header: { id: PARENT } })
      throw done
    },
    candidates: () => [PARENT, ...children.keys()],
    stateFacts: async () => ({ configuration: {} }),
    status: () => undefined,
    questions: { notices: () => [], waiting: () => false },
    approvals: { notices: () => [], waiting: () => false },
    attachments: { readReceipts: async () => ({}) },
    ctx: { sessions: { get: () => undefined }, get: () => undefined },
  }
  const transport = {
    ingestBatch: async (batch: { operations: { kind: string, notifications?: Notification[] }[] }) => {
      for (const operation of batch.operations) if (operation.kind === 'notifications') notifications.push(...operation.notifications ?? [])
    },
    loadCheckpoint: async (id: string) => checkpoints ? (saved.get(id) as Record<string, unknown> | null) ?? null : null,
    saveCheckpoint: async (id: string, checkpoint: unknown) => { saved.set(id, checkpoint) },
    deleteCheckpoint: async () => {},
    ingestSnapshot: async (request: { sessionId: string, meta: Record<string, unknown> }) => {
      captures.push({ sessionId: request.sessionId, meta: request.meta })
      return { accepted: true }
    },
  }
  const feed = (id: string, durable: boolean) => new SyncFeed(native as never, 'ns', id, transport as never, () => {}, durable)
  return { native, transport, notifications, captures, logs, saved, children, done, feed }
}

const internals = (feed: SyncFeed) => feed as unknown as Internals

test('a live event for a published child streams its timeline', async () => {
  const { children, notifications, feed } = harness()
  children.set(CHILD, { parent: PARENT, name: 'research', continuable: true })
  const state = internals(feed('sub-live', false))
  const platformId = sessionId('ns', CHILD)
  const item = { id: 'item-1', sessionId: platformId, type: 'message', status: 'done', orderSeq: 1, revision: 1,
    contentHash: 'hash', role: 'assistant', turnId: null, content: {}, source: {} }
  state.published.set(CHILD, platformId)
  state.projections.set(CHILD, { throughSeq: 0, apply() {}, drain: () => ({ items: [item], removed: [] }) })
  const event = { type: 'agent/message', seq: 1, time: 1, data: {} }
  await state.changes([{ type: 'event', id: CHILD, event }], false)
  const upserts = notifications.filter(notification => notification.method === 'timeline.itemUpsert')
  assert.equal(upserts.length, 1)
  assert.equal(upserts[0]!.params.externalSessionId, CHILD)
  assert.equal(upserts[0]!.params.sessionId, platformId)
  // A session that is neither published nor a child of one stays dropped.
  await state.changes([{ type: 'event', id: 'stranger', event }], false)
  assert.equal(notifications.filter(notification => notification.method === 'timeline.itemUpsert').length, 1)
})

test('a parent restored from a checkpoint still publishes its children during inventory', async () => {
  const catalog = [{ id: CHILD, name: 'research', mode: 'one-shot' }]
  const first = harness({ catalog })
  await internals(first.feed('sub-first', true)).run().catch(error => { assert.equal(error, first.done) })
  assert.ok(first.saved.has(PARENT), 'the first pass commits the parent checkpoint')
  assert.equal(first.captures.filter(capture => capture.sessionId === sessionId('ns', CHILD)).length, 1)

  const second = harness({ catalog, checkpoints: true })
  second.saved.set(PARENT, first.saved.get(PARENT))
  await internals(second.feed('sub-second', true)).run().catch(error => { assert.equal(error, second.done) })
  assert.equal(second.captures.some(capture => capture.sessionId === sessionId('ns', PARENT)), false, 'the parent is restored, not captured again')
  assert.equal(second.captures.filter(capture => capture.sessionId === sessionId('ns', CHILD)).length, 1, 'inventory publishes the child')
  assert.deepEqual(second.children.get(CHILD), { parent: PARENT, name: 'research', continuable: false })
  assert.equal(second.logs.includes('sync.session_failed'), false)
})

test('a child created after the baseline is published on its first event', async () => {
  const { children, captures, feed } = harness({ catalog: [{ id: CHILD, name: 'research', mode: 'continuable' }] })
  const state = internals(feed('sub-new', false))
  state.published.set(PARENT, sessionId('ns', PARENT))
  const event = { type: 'agent/message', seq: 1, time: 1, data: {} }
  await state.changes([{ type: 'event', id: CHILD, event }], false)
  assert.deepEqual(children.get(CHILD), { parent: PARENT, name: 'research', continuable: true })
  assert.equal(captures.filter(capture => capture.sessionId === sessionId('ns', CHILD)).length, 1)
  assert.equal(state.published.get(CHILD), sessionId('ns', CHILD))
  assert.deepEqual(captures[0]!.meta.metadata, { subagent: true, parentSession: PARENT })
})
