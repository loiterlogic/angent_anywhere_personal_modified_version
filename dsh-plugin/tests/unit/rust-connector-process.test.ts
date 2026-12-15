import assert from 'node:assert/strict'
import { mkdtemp, rm, stat } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'

import { DEFAULT_CONNECTOR_SETTINGS } from '../../src/contracts/connector.ts'
import { SourceConnector } from '../../src/host/connector/process.ts'
import { resolveWorkerEnvironment } from '../../src/host/connector/python-worker.ts'

test('SourceConnector prepares and drives the packaged Rust binary over stdio', async () => {
  const stateRoot = await mkdtemp(join(tmpdir(), 'aa-rust-process-'))
  const connector = new SourceConnector({
    stateRoot,
    connectorSourceDir: stateRoot,
    connectorBinaryRoot: fileURLToPath(new URL('../../lib/', import.meta.url)),
    apiBaseUrl: 'http://127.0.0.1:9',
    uvPath: 'uv',
  }, undefined, () => ({ ...DEFAULT_CONNECTOR_SETTINGS }), 5_000)
  try {
    await connector.prepare()
    const info = connector.binaryInfo!()
    assert.ok(info)
    assert.equal(info.version, '2.6.0')
    assert.equal(info.contractVersion, 1)
    const executable = await stat(info.path)
    assert.ok(executable.isFile())

    const controller = new AbortController()
    await connector.start({
      installationId: 'install-1',
      connectorId: 'conn_test',
      connectorToken: 'token-1',
      name: 'test-device',
    }, 'http://127.0.0.1:9', controller.signal)
    assert.equal(connector.running, true)
    await connector.assertHealthy()
    assert.equal(connector.hasRuntimeLogs?.(), true)
    const logs = await connector.readRuntimeLogs?.({ limit: 20 })
    assert.equal(logs?.available, true)
    assert.ok((logs?.items.length ?? 0) >= 1)
  } finally {
    await connector.stop()
    assert.equal(connector.running, false)
    await rm(stateRoot, { recursive: true, force: true })
  }
})

test('worker launch environment points at the bundled connector package', async () => {
  const root = fileURLToPath(new URL('../../', import.meta.url))
  const environment = await resolveWorkerEnvironment({
    stateRoot: root,
    connectorSourceDir: join(root, 'lib/bundled-connector'),
    connectorBinaryRoot: join(root, 'lib'),
    apiBaseUrl: 'http://127.0.0.1:9',
    uvPath: 'uv',
  })
  assert.ok(environment, 'bundled worker source and an interpreter must resolve')
  assert.deepEqual(environment.launch.args, ['-m', 'connector.worker'])
  assert.ok(environment.launch.env['PYTHONPATH']?.endsWith('bundled-connector'))
})
