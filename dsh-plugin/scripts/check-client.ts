import assert from 'node:assert/strict'

/** Lightweight smoke check for the personal self-hosted plugin client. */
export async function checkClient(source: string, packageId: string): Promise<void> {
  assert.ok(source.includes(packageId), 'Built client must reference its package id')
  assert.ok(source.includes('连接服务器'), 'Built client must expose the self-hosted server form')
  for (const removed of ['登录 Agents Anywhere Cloud', 'openDesktop', 'web.agents-anywhere.com', '打开 Agents Anywhere']) {
    assert.ok(!source.includes(removed), `Built client must not contain removed desktop/cloud path: ${removed}`)
  }
}
