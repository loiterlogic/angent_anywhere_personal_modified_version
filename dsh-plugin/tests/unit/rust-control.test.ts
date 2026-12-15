import assert from 'node:assert/strict'
import { PassThrough } from 'node:stream'
import { test } from 'node:test'

import { RustControlClient, RustControlError, stateFromEvent } from '../../src/host/connector/rust-control.ts'

async function clientSetup() {
  const readable = new PassThrough()
  const writable = new PassThrough()
  const events: unknown[] = []
  const sent: string[] = []
  writable.setEncoding('utf8')
  writable.on('data', chunk => sent.push(...String(chunk).split('\n').filter(Boolean)))
  const client = new RustControlClient(readable, writable, { onEvent: event => events.push(event) })
  return { readable, writable, client, events, sent }
}

test('ready line, request/response and state events share one stdio channel', async () => {
  const { readable, client, events, sent } = await clientSetup()
  readable.write(`${JSON.stringify({ kind: 'connector.ready', version: 2, protocol: 'stdio-json-v1', instanceId: 'rust-1', pid: 42, logsPath: '/tmp/logs' })}\n`)
  const ready = await client.ready
  assert.equal(ready.version, 2)
  assert.equal(ready.protocol, 'stdio-json-v1')
  assert.equal(ready.logsPath, '/tmp/logs')

  const pending = client.request<{ running: boolean }>('getState', null)
  const request = JSON.parse(sent.at(-1)!) as { id: string; method: string }
  assert.equal(request.method, 'getState')
  readable.write(`${JSON.stringify({ type: 'response', id: request.id, ok: true, result: { running: true } })}\n`)
  assert.deepEqual(await pending, { running: true })

  readable.write(`${JSON.stringify({ type: 'event', seq: 7, kind: 'state', state: { running: true, authFailed: false } })}\n`)
  assert.equal(events.length, 1)
  assert.equal(stateFromEvent(events[0] as never)?.running, true)
  assert.equal(client.eventsSince(6).length, 1)
  assert.equal(client.eventsSince(7).length, 0)
})

test('error responses reject with their code and protocol mismatches fail ready', async () => {
  const { readable, client, sent } = await clientSetup()
  readable.write(`${JSON.stringify({ kind: 'connector.ready', version: 2, protocol: 'stdio-json-v1', instanceId: 'rust-2', pid: 43 })}\n`)
  await client.ready
  const pending = client.request('stop', null)
  const request = JSON.parse(sent.at(-1)!) as { id: string }
  readable.write(`${JSON.stringify({ type: 'response', id: request.id, ok: false, error: { code: 'connector_already_running', message: 'busy' } })}\n`)
  await assert.rejects(pending, (error: unknown) => error instanceof RustControlError && error.code === 'connector_already_running')

  const second = await clientSetup()
  second.readable.write(`${JSON.stringify({ kind: 'connector.ready', version: 1, protocol: 'meshcall', instanceId: 'x', pid: 1 })}\n`)
  await assert.rejects(second.client.ready, /控制协议/)
})

test('rejects malformed messages and closes pending requests with the stream', async () => {
  const { readable, client } = await clientSetup()
  readable.write(`${JSON.stringify({ kind: 'connector.ready', version: 2, protocol: 'stdio-json-v1', instanceId: 'rust-3', pid: 44 })}\n`)
  await client.ready
  const pending = client.request('getState', null)
  readable.write('not-json\n')
  await assert.rejects(pending, /无法解析|控制通道已关闭/)
})
