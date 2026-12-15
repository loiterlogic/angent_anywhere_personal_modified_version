import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

import {
  CONNECTOR_BINARY_MANIFEST_NAME,
  connectorCompatibility,
  currentConnectorBinary,
  installConnectorBinary,
  platformKey,
  readConnectorBinaryManifest,
  rollbackConnectorBinary,
  validateConnectorBinaryManifest,
} from '../../src/host/connector/binary.ts'

const platform = platformKey('linux', 'x64')

async function fixture(version: string, content: string, options: { contractVersion?: number; path?: string } = {}) {
  const root = await mkdtemp(join(tmpdir(), 'aa-connector-binary-'))
  const binaryPath = options.path ?? 'bin/linux-x64/aa-connector'
  await mkdir(join(root, 'bin', 'linux-x64'), { recursive: true })
  const absolute = join(root, binaryPath)
  await writeFile(absolute, content, { mode: 0o644 })
  const digest = createHash('sha256').update(content).digest('hex')
  const manifest = {
    schemaVersion: 1,
    connectorVersion: version,
    contractVersion: options.contractVersion ?? 1,
    platforms: { [platform]: { path: binaryPath, sha256: digest, size: Buffer.byteLength(content) } },
  }
  await writeFile(join(root, CONNECTOR_BINARY_MANIFEST_NAME), JSON.stringify(manifest, null, 2))
  return { root, digest, absolute }
}

test('installs, verifies, keeps the previous binary and rolls back', async () => {
  const source = await mkdtemp(join(tmpdir(), 'aa-connector-source-'))
  const state = await mkdtemp(join(tmpdir(), 'aa-connector-state-'))
  try {
    const v1 = await fixture('2.5.0', '#!/bin/sh\necho v1\n')
    const installed1 = await installConnectorBinary({ sourceRoot: v1.root, stateRoot: state, platform })
    assert.equal(installed1.version, '2.5.0')
    assert.equal(installed1.sha256, v1.digest)
    assert.equal(await readFile(installed1.path, 'utf8'), '#!/bin/sh\necho v1\n')
    assert.equal((await currentConnectorBinary(state))?.path, installed1.path)

    await rm(source, { recursive: true, force: true })
    await mkdir(join(source, 'bin', 'linux-x64'), { recursive: true })
    await writeFile(join(source, 'bin', 'linux-x64', 'aa-connector'), '#!/bin/sh\necho v2\n', { mode: 0o644 })
    const v2Digest = createHash('sha256').update('#!/bin/sh\necho v2\n').digest('hex')
    await writeFile(join(source, CONNECTOR_BINARY_MANIFEST_NAME), JSON.stringify({
      schemaVersion: 1,
      connectorVersion: '2.6.0',
      contractVersion: 1,
      platforms: { [platform]: { path: 'bin/linux-x64/aa-connector', sha256: v2Digest } },
    }))
    const installed2 = await installConnectorBinary({ sourceRoot: source, stateRoot: state, platform })
    assert.equal(installed2.version, '2.6.0')
    assert.equal((await currentConnectorBinary(state))?.version, '2.6.0')

    const rolledBack = await rollbackConnectorBinary(state)
    assert.equal(rolledBack.version, '2.5.0')
    assert.equal(rolledBack.sha256, v1.digest)
    assert.equal((await currentConnectorBinary(state))?.version, '2.5.0')
  } finally {
    await rm(source, { recursive: true, force: true })
    await rm(state, { recursive: true, force: true })
  }
})

test('a bad checksum or manifest never replaces the current binary', async () => {
  const good = await fixture('2.5.0', 'good-binary')
  const state = await mkdtemp(join(tmpdir(), 'aa-connector-state-'))
  const bad = await mkdtemp(join(tmpdir(), 'aa-connector-bad-'))
  try {
    const installed = await installConnectorBinary({ sourceRoot: good.root, stateRoot: state, platform })
    await mkdir(join(bad, 'bin', 'linux-x64'), { recursive: true })
    await writeFile(join(bad, 'bin', 'linux-x64', 'aa-connector'), 'tampered')
    await writeFile(join(bad, CONNECTOR_BINARY_MANIFEST_NAME), JSON.stringify({
      schemaVersion: 1,
      connectorVersion: '2.6.0',
      contractVersion: 1,
      platforms: { [platform]: { path: 'bin/linux-x64/aa-connector', sha256: '0'.repeat(64) } },
    }))
    await assert.rejects(
      installConnectorBinary({ sourceRoot: bad, stateRoot: state, platform }),
      (error: unknown) => (error as { code?: string }).code === 'CONNECTOR_BINARY_CHECKSUM_MISMATCH',
    )
    assert.equal((await currentConnectorBinary(state))?.path, installed.path)

    assert.throws(
      () => validateConnectorBinaryManifest({
        schemaVersion: 1,
        connectorVersion: '1.0.0',
        contractVersion: 1,
        platforms: { [platform]: { path: '../escape', sha256: 'a'.repeat(64) } },
      }),
      (error: unknown) => (error as { code?: string }).code === 'CONNECTOR_BINARY_MANIFEST_INVALID',
    )
    await assert.rejects(
      installConnectorBinary({ sourceRoot: good.root, stateRoot: state, platform: 'linux-arm64' }),
      (error: unknown) => (error as { code?: string }).code === 'CONNECTOR_BINARY_UNSUPPORTED_PLATFORM',
    )
    await assert.doesNotReject(readConnectorBinaryManifest(good.root))
  } finally {
    await rm(good.root, { recursive: true, force: true })
    await rm(bad, { recursive: true, force: true })
    await rm(state, { recursive: true, force: true })
  }
})

test('corrupt installed binary is reported as unavailable and rollback refuses it', async () => {
  const source = await fixture('2.5.0', 'binary-one')
  const state = await mkdtemp(join(tmpdir(), 'aa-connector-state-'))
  try {
    const installed = await installConnectorBinary({ sourceRoot: source.root, stateRoot: state, platform })
    await writeFile(installed.path, 'corrupted')
    assert.equal(await currentConnectorBinary(state), null)
    await assert.rejects(
      rollbackConnectorBinary(state),
      (error: unknown) => (error as { code?: string }).code === 'CONNECTOR_BINARY_NO_PREVIOUS',
    )
  } finally {
    await rm(source.root, { recursive: true, force: true })
    await rm(state, { recursive: true, force: true })
  }
})

test('compatibility requires the same contract, major and N/N-1 minor', () => {
  assert.deepEqual(connectorCompatibility('2.5.0', '2.6.0', 1, 1), { compatible: true })
  assert.equal(connectorCompatibility('2.5.0', '2.4.0', 1, 1).compatible, true)
  assert.equal(connectorCompatibility('2.5.0', '2.3.0', 1, 1).compatible, false)
  assert.equal(connectorCompatibility('2.5.0', '3.0.0', 1, 1).compatible, false)
  assert.equal(connectorCompatibility('2.5.0', '2.6.0', 2, 1).compatible, false)
  assert.equal(connectorCompatibility('bad', '2.6.0', 1, 1).compatible, false)
})
