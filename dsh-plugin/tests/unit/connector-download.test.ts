import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { createServer } from 'node:http'
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'

import {
  CONNECTOR_BINARY_MANIFEST_NAME,
  currentConnectorBinary,
  downloadConnectorBinary,
  ensureConnectorBinary,
  installConnectorBinary,
  platformKey,
  rollbackConnectorBinary,
} from '../../src/host/connector/binary.ts'

const platform = platformKey('linux', 'x64')

function manifestFor(version: string, content: string, contractVersion = 1) {
  const digest = createHash('sha256').update(content).digest('hex')
  return {
    schemaVersion: 1,
    connectorVersion: version,
    contractVersion,
    platforms: { [platform]: { path: 'bin/linux-x64/aa-connector', sha256: digest, size: Buffer.byteLength(content) } },
  }
}

function serve(manifest: ReturnType<typeof manifestFor>, binaries: Record<string, string>) {
  const server = createServer((request, response) => {
    if (request.url === '/releases/connector-binary-manifest.json') {
      response.writeHead(200, { 'content-type': 'application/json' })
      response.end(JSON.stringify(manifest))
      return
    }
    const key = request.url?.replace('/releases/', '') ?? ''
    const binary = binaries[key]
    if (binary !== undefined) {
      response.writeHead(200, { 'content-type': 'application/octet-stream' })
      response.end(binary)
      return
    }
    response.writeHead(404)
    response.end('missing')
  })
  return new Promise<{ url: string; close: () => Promise<void> }>(resolve => {
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      if (!address || typeof address === 'string') throw new Error('no port')
      resolve({
        url: `http://127.0.0.1:${address.port}`,
        close: () => new Promise<void>((done, reject) => server.close(error => error ? reject(error) : done())),
      })
    })
  })
}

test('downloads, verifies, installs and rolls back a remote binary', async () => {
  const stateRoot = await mkdtemp(join(tmpdir(), 'aa-connector-download-'))
  const first = '#!/bin/sh\necho remote-v1\n'
  const second = '#!/bin/sh\necho remote-v2\n'
  const firstServer = await serve(manifestFor('2.5.0', first), { 'bin/linux-x64/aa-connector': first })
  let secondServer: Awaited<ReturnType<typeof serve>> | null = null
  try {
    const downloaded = await downloadConnectorBinary({
      manifestUrl: `${firstServer.url}/releases/${CONNECTOR_BINARY_MANIFEST_NAME}`,
      stateRoot,
      platform,
    })
    assert.equal(downloaded.binary.version, '2.5.0')
    assert.equal(downloaded.binary.contractVersion, 1)
    assert.equal(await readFile(downloaded.binary.path, 'utf8'), first)
    assert.equal((await currentConnectorBinary(stateRoot))?.path, downloaded.binary.path)

    secondServer = await serve(manifestFor('2.6.0', second), { 'bin/linux-x64/aa-connector': second })
    const next = await downloadConnectorBinary({
      manifestUrl: `${secondServer.url}/releases/${CONNECTOR_BINARY_MANIFEST_NAME}`,
      stateRoot,
      platform,
    })
    assert.equal(next.binary.version, '2.6.0')
    assert.equal(await readFile(next.binary.path, 'utf8'), second)

    const rolledBack = await rollbackConnectorBinary(stateRoot)
    assert.equal(rolledBack.version, '2.5.0')
    assert.equal(await readFile(rolledBack.path, 'utf8'), first)
  } finally {
    await firstServer.close()
    if (secondServer) await secondServer.close()
    await rm(stateRoot, { recursive: true, force: true })
  }
})

test('remote download checksum mismatch leaves the current binary untouched', async () => {
  const stateRoot = await mkdtemp(join(tmpdir(), 'aa-connector-download-'))
  const first = 'original-binary'
  const firstManifest = manifestFor('2.5.0', first)
  const server = await serve(firstManifest, { 'bin/linux-x64/aa-connector': first })
  try {
    const installed = await downloadConnectorBinary({
      manifestUrl: `${server.url}/releases/${CONNECTOR_BINARY_MANIFEST_NAME}`,
      stateRoot,
      platform,
    })
    const badManifest = manifestFor('2.6.0', 'expected-content')
    const badServer = await serve(badManifest, { 'bin/linux-x64/aa-connector': 'tampered-content' })
    try {
      await assert.rejects(
        downloadConnectorBinary({
          manifestUrl: `${badServer.url}/releases/${CONNECTOR_BINARY_MANIFEST_NAME}`,
          stateRoot,
          platform,
        }),
        (error: unknown) => (error as { code?: string }).code === 'CONNECTOR_BINARY_CHECKSUM_MISMATCH',
      )
    } finally {
      await badServer.close()
    }
    assert.equal((await currentConnectorBinary(stateRoot))?.path, installed.binary.path)
  } finally {
    await server.close()
    await rm(stateRoot, { recursive: true, force: true })
  }
})

test('ensureConnectorBinary prefers installed, then bundled, then downloads', async () => {
  const stateRoot = await mkdtemp(join(tmpdir(), 'aa-connector-ensure-'))
  const localRoot = await mkdtemp(join(tmpdir(), 'aa-connector-local-'))
  const content = 'bundled-binary'
  const manifest = manifestFor('2.6.0', content)
  try {
    await mkdir(join(localRoot, 'bin', 'linux-x64'), { recursive: true })
    await writeFile(join(localRoot, 'bin', 'linux-x64', 'aa-connector'), content)
    await writeFile(join(localRoot, CONNECTOR_BINARY_MANIFEST_NAME), JSON.stringify(manifest))

    const bundled = await ensureConnectorBinary({
      stateRoot,
      pluginVersion: '2.5.0',
      expectedContractVersion: 1,
      localRoot,
      platform,
    })
    assert.equal(bundled.source, 'bundled')
    assert.equal(bundled.binary.version, '2.6.0')

    const installed = await ensureConnectorBinary({
      stateRoot,
      pluginVersion: '2.5.0',
      expectedContractVersion: 1,
      localRoot,
      platform,
    })
    assert.equal(installed.source, 'installed')

    // An installed binary from a different contract is rejected rather than silently used.
    const incompatible = await ensureConnectorBinary({
      stateRoot,
      pluginVersion: '2.5.0',
      expectedContractVersion: 2,
      localRoot,
      platform,
    }).catch(error => error as { code?: string })
    assert.equal(incompatible.code, 'CONNECTOR_BINARY_UNAVAILABLE')

    const downloadState = await mkdtemp(join(tmpdir(), 'aa-connector-download-state-'))
    const server = await serve(manifest, { 'bin/linux-x64/aa-connector': content })
    try {
      const downloaded = await ensureConnectorBinary({
        stateRoot: downloadState,
        pluginVersion: '2.5.0',
        expectedContractVersion: 1,
        manifestUrl: `${server.url}/releases/${CONNECTOR_BINARY_MANIFEST_NAME}`,
        platform,
      })
      assert.equal(downloaded.source, 'download')
      assert.equal(downloaded.binary.version, '2.6.0')
    } finally {
      await server.close()
      await rm(downloadState, { recursive: true, force: true })
    }
  } finally {
    await rm(localRoot, { recursive: true, force: true })
    await rm(stateRoot, { recursive: true, force: true })
  }
})

test('bundled install keeps contract version for compatibility checks', async () => {
  const localRoot = await mkdtemp(join(tmpdir(), 'aa-connector-local-'))
  const stateRoot = await mkdtemp(join(tmpdir(), 'aa-connector-state-'))
  try {
    await mkdir(join(localRoot, 'bin', 'linux-x64'), { recursive: true })
    await writeFile(join(localRoot, 'bin', 'linux-x64', 'aa-connector'), 'contract-v2')
    await writeFile(join(localRoot, CONNECTOR_BINARY_MANIFEST_NAME), JSON.stringify(manifestFor('2.6.0', 'contract-v2', 2)))
    const installed = await installConnectorBinary({ sourceRoot: localRoot, stateRoot, platform })
    assert.equal(installed.contractVersion, 2)
    assert.equal((await currentConnectorBinary(stateRoot))?.contractVersion, 2)
  } finally {
    await rm(localRoot, { recursive: true, force: true })
    await rm(stateRoot, { recursive: true, force: true })
  }
})
