import assert from 'node:assert/strict'
import { test } from 'node:test'

import { sessionId } from '../../src/host/dsh-runtime/identity.ts'
import { NativeRuntime } from '../../src/host/dsh-runtime/native.ts'
import { RuntimeRouter } from '../../src/host/dsh-runtime/router.ts'
import { NativeSessionSource } from '../../src/host/dsh-runtime/sessions/source.ts'

/**
 * DSH's own subagent control surface is the only way to write to a child:
 * `native.send` refuses every subagent session, so a follow-up has to reach
 * `ctx.subagents.prompt`, and only a continuable child may take one.
 */
interface CatalogEntry { id: string, name?: string, mode: 'one-shot' | 'continuable' | 'unknown' | 'external' }

function runtime(catalog: CatalogEntry[], subagents: unknown) {
  const ctx = {
    sessions: { get: () => undefined },
    workspaceRegistry: { archivedSessionIds: [] as string[] },
    sessionQuery: {
      observeSession: async () => ({ projections: { values: { subagentCatalog: catalog } }, [Symbol.dispose]() {} }),
    },
    get: (key: string) => key === 'subagents' ? subagents : key === 'sessionQuery' ? ctx.sessionQuery : undefined,
  }
  // The real constructor wires every native service; these tests need only the subagent paths.
  const native = Object.create(NativeRuntime.prototype) as NativeRuntime
  const source = new NativeSessionSource(ctx as never)
  Object.assign(native, { ctx, source, planning: { service: () => undefined }, configuration: { canSelectModel: false },
    diagnostics: { log: () => {}, measure: async (_name: string, _details: unknown, run: () => Promise<unknown>) => run() } })
  return { native, source }
}

async function remember(native: NativeRuntime, source: NativeSessionSource) {
  const children = await native.subagentChildren('parent')
  for (const child of children) source.rememberChild(child.id, 'parent', child.name, child.mode === 'continuable')
  return children
}

function router(native: NativeRuntime) {
  const query = { listSessions: async () => [], readSession: async () => { throw new Error('unused') }, readTitleSnapshots: async () => [] }
  return new RuntimeRouter({ native, query: query as never, status: () => undefined }, 'ns')
}

function send(native: NativeRuntime, content = '继续', clientMessageId = 'client-1') {
  return router(native).request('startTurn', { sessionId: sessionId('ns', 'child'), externalSessionId: 'child', content, clientMessageId },
    new AbortController().signal)
}

test('the catalog mode decides which children can continue', async () => {
  const { native, source } = runtime([
    { id: 'continuable', name: 'research', mode: 'continuable' },
    { id: 'one-shot', mode: 'one-shot' },
    { id: 'unknown', mode: 'unknown' },
    { id: 'external', name: 'remote', mode: 'external' },
  ], { prompt: async () => ({ messageId: 'message-1' }) })
  const children = await remember(native, source)
  assert.deepEqual(children, [
    { id: 'continuable', name: 'research', mode: 'continuable' },
    { id: 'one-shot', name: null, mode: 'one-shot' },
    { id: 'unknown', name: null, mode: 'unknown' },
  ])
  assert.equal(native.childContinuable('continuable'), true)
  assert.equal(native.childContinuable('one-shot'), false)
  assert.equal(native.childContinuable('unknown'), false)
  assert.equal(native.childContinuable('external'), false)
})

test('a continuable child stays read-only without DSH subagent control', () => {
  const { native, source } = runtime([], undefined)
  source.rememberChild('child', 'parent', null, true)
  assert.equal(native.childContinuable('child'), false)
})

test('a continuable child takes its follow-up through subagent control', async () => {
  const prompts: { request: unknown, signal: AbortSignal }[] = []
  const { native, source } = runtime([{ id: 'child', name: 'research', mode: 'continuable' }], {
    prompt: async (request: unknown, signal: AbortSignal) => { prompts.push({ request, signal }); return { messageId: 'message-1' } },
  })
  await remember(native, source)
  const signal = new AbortController().signal
  const result = await router(native).request('startTurn',
    { sessionId: sessionId('ns', 'child'), externalSessionId: 'child', content: '继续', clientMessageId: 'client-1' }, signal)
  assert.deepEqual(result, { accepted: true, sessionId: sessionId('ns', 'child'), externalSessionId: 'child' })
  assert.equal(prompts.length, 1)
  assert.deepEqual(prompts[0]!.request, { requestId: 'client-1', childSessionId: 'child', delivery: 'queue', content: [{ type: 'text', text: '继续' }] })
  assert.equal(prompts[0]!.signal, signal)
})

test('a one-shot or unknown child is refused without a prompt', async () => {
  for (const mode of ['one-shot', 'unknown'] as const) {
    const prompts: unknown[] = []
    const { native, source } = runtime([{ id: 'child', mode }], {
      prompt: async (request: unknown) => { prompts.push(request); return { messageId: 'message-1' } },
    })
    await remember(native, source)
    const result = await send(native) as { ok: boolean, code: string, message: string,
      result: { sessionId: string, externalSessionId: string, sourceState: { availability: string } } }
    assert.equal(result.ok, false)
    assert.equal(result.code, 'SUBAGENT_NOT_RESUMABLE')
    assert.equal(result.message, '这个子智能体不支持继续对话。')
    assert.equal(result.result.sessionId, sessionId('ns', 'child'))
    assert.equal(result.result.externalSessionId, 'child')
    assert.equal(typeof result.result.sourceState.availability, 'string')
    assert.equal(prompts.length, 0)
  }
})

test('an empty follow-up never reaches the child', async () => {
  const prompts: unknown[] = []
  const { native, source } = runtime([{ id: 'child', mode: 'continuable' }], {
    prompt: async (request: unknown) => { prompts.push(request); return { messageId: 'message-1' } },
  })
  await remember(native, source)
  const result = await send(native, '   ', 'client-1') as { ok: boolean, code: string }
  assert.equal(result.ok, false)
  assert.equal(result.code, 'INVALID_PARAMS')
  assert.equal(prompts.length, 0)
})

test('DSH refusals become the message failure the App shows', async () => {
  for (const [code, expected, message] of [
    ['subagent/not-resumable', 'SUBAGENT_NOT_RESUMABLE', '这个子智能体不支持继续对话。'],
    ['subagent/unauthorized', 'SUBAGENT_UNAUTHORIZED', '无法确认该子智能体属于当前对话。'],
    ['subagent/delivery-unavailable', 'SUBAGENT_BUSY', '子智能体暂时无法接收消息，请稍后重试。'],
    ['gateway/internal', 'SUBAGENT_PROMPT_FAILED', '给子智能体发送消息失败。'],
  ] as const) {
    const { native, source } = runtime([{ id: 'child', mode: 'continuable' }], {
      prompt: async () => { throw Object.assign(new Error('refused'), { isDSHRemoteError: true, code }) },
    })
    await remember(native, source)
    const result = await send(native) as { ok: boolean, code: string, message: string }
    assert.equal(result.ok, false)
    assert.equal(result.code, expected)
    assert.equal(result.message, message)
  }
})

test('only a continuable child is writable, and only for messages and interrupt', async () => {
  const { native, source } = runtime([{ id: 'child', mode: 'continuable' }], { prompt: async () => ({ messageId: 'message-1' }) })
  await remember(native, source)
  const platformId = sessionId('ns', 'child')
  const enabled = (result: { capabilities: { capabilityId: string, available: boolean }[] }, id: string) =>
    result.capabilities.find(item => item.capabilityId === id)?.available
  const writable = await native.capabilities(platformId, 'child' as never)
  assert.equal(enabled(writable, 'session.send_message'), true)
  assert.equal(enabled(writable, 'session.interrupt'), true)
  assert.equal(enabled(writable, 'runtime.attachment'), false)
  assert.equal(enabled(writable, 'catalog.model'), false)
  assert.equal(enabled(writable, 'catalog.effort'), false)
  assert.equal(enabled(writable, 'catalog.permission'), false)
  assert.equal(enabled(writable, 'session.commands'), false)
  assert.equal(writable.metadata.readOnly, false)
  source.rememberChild('child', 'parent', null, false)
  const readOnly = await native.capabilities(platformId, 'child' as never)
  assert.equal(enabled(readOnly, 'session.send_message'), false)
  assert.equal(enabled(readOnly, 'session.interrupt'), false)
  assert.equal(readOnly.metadata.readOnly, true)
})
