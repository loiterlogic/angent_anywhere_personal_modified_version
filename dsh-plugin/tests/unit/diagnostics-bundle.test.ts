import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { gunzipSync } from 'node:zlib'

import { exportDiagnosticsBundle, redactDiagnosticText, redactDiagnosticValue } from '../../src/host/diagnostics/bundle.ts'

test('redacts credential-shaped values without destroying structure', () => {
  const text = redactDiagnosticText('Authorization: Bearer secret-token alice@example.com password=hunter2 mk_abcdefghijkl')
  assert.equal(text.includes('secret-token'), false)
  assert.equal(text.includes('alice@example.com'), false)
  assert.equal(text.includes('hunter2'), false)
  assert.equal(text.includes('mk_abcdefghijkl'), false)
  const value = redactDiagnosticValue({ token: 'abc', nested: { connectorToken: 'x', note: 'Bearer y' }, keep: 42 })
  assert.deepEqual(value, {
    token: '[REDACTED]',
    nested: { connectorToken: '[REDACTED]', note: 'Bearer [REDACTED]' },
    keep: 42,
  })
})

test('exports a bounded, redacted gzip bundle with presence-only state files', async () => {
  const stateRoot = await mkdtemp(join(tmpdir(), 'aa-diagnostics-'))
  try {
    await mkdir(join(stateRoot, 'logs'), { recursive: true })
    await writeFile(join(stateRoot, 'settings.json'), '{"apiBaseUrl":"https://example.test"}')
    await writeFile(join(stateRoot, 'account.json'), '{"accessToken":"must-not-leak"}')
    await writeFile(join(stateRoot, 'logs', 'onboarding.jsonl'), [
      JSON.stringify({ time: '2026-12-15T00:00:00Z', level: 'info', message: 'connector.starting',
        details: JSON.stringify({ connectorToken: 'connector-secret', email: 'alice@example.com', apiBaseUrl: 'https://example.test' }) }),
      JSON.stringify({ time: '2026-12-15T00:00:01Z', level: 'warn', message: 'Authorization: Bearer bearer-secret' }),
      'not-json password=raw-secret',
    ].join('\n') + '\n')
    await writeFile(join(stateRoot, 'logs', 'connector-output.json'), JSON.stringify([
      { id: 1, time: '2026-12-15T00:00:00Z', text: 'starting with token=connector-secret' },
    ]))
    const summary = await exportDiagnosticsBundle({
      stateRoot,
      pluginVersion: '2.5.0',
      generatedAt: new Date('2026-12-15T00:00:00.000Z'),
      snapshot: {
        connectorRunning: true,
        account: { userId: 'user-1', email: 'alice@example.com' },
        settings: { apiBaseUrl: 'https://example.test' },
        secretToken: 'top-secret',
      },
      binary: { version: '2.6.0', sha256: 'a'.repeat(64), installedAt: '2026-12-15T00:00:00.000Z' },
    })
    const compressed = await readFile(summary.path)
    assert.equal(summary.bytes, compressed.length)
    assert.equal(summary.sha256, createHash('sha256').update(compressed).digest('hex'))
    const text = gunzipSync(compressed).toString('utf8')
    for (const secret of ['must-not-leak', 'connector-secret', 'bearer-secret', 'raw-secret', 'alice@example.com', 'top-secret', 'hunter2']) {
      assert.equal(text.includes(secret), false, `leaked ${secret}`)
    }
    const bundle = JSON.parse(text) as Record<string, any>
    assert.equal(bundle.pluginVersion, '2.5.0')
    assert.equal(bundle.connector.binary.version, '2.6.0')
    assert.equal(bundle.connector.running, true)
    assert.equal(bundle.stateFiles['settings.json'].present, true)
    assert.equal(bundle.stateFiles['account.json'].present, true)
    assert.equal(JSON.stringify(bundle.stateFiles).includes('must-not-leak'), false)
    assert.equal(bundle.onboardingLog.length, 3)
    assert.equal(bundle.connectorLogs.entries[0].text.includes('connector-secret'), false)
    assert.equal(Object.keys(bundle.stateFiles).some(key => key.startsWith('/') || key.includes('..')), false)
  } finally {
    await rm(stateRoot, { recursive: true, force: true })
  }
})
