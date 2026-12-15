import assert from 'node:assert/strict'
import { access, readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'
import { checkClient } from './check-client.ts'
import { checkComponentStyles } from './check-component-styles.ts'

interface Manifest {
  name: string
  icon?: string
  exports: Record<string, string | { types: string; default: string }>
  dsh: {
    bundle: { patch: string }
    client: { platform: string }
  }
}

const root = new URL('../', import.meta.url)
const manifest = JSON.parse(await readFile(new URL('package.json', root), 'utf8')) as Manifest

assert.ok(manifest.icon, 'package.json must declare icon')
await access(new URL(manifest.icon, root))

for (const target of Object.values(manifest.exports)) {
  for (const file of typeof target === 'string' ? [target] : [target.types, target.default]) {
    if (file.includes('*')) continue
    await access(new URL(file, root))
  }
}
await access(new URL(manifest.dsh.bundle.patch, root))
for (const language of ['zh', 'en']) {
  const locale = JSON.parse(await readFile(new URL(`locale/${language}.json`, root), 'utf8')) as { meta: { title: string; description: string; detail?: string } }
  assert.ok(locale.meta.title && locale.meta.description, 'Official plugin details require localized package metadata')
  assert.ok(locale.meta.detail, `locale/${language}.json must declare meta.detail`)
  const detailUrl = new URL(locale.meta.detail, root)
  const detailMarkdown = await readFile(detailUrl, 'utf8')
  const imageMatch = detailMarkdown.match(/!\[[^\]]*\]\(([^)]+)\)/)
  assert.ok(imageMatch?.[1], `${locale.meta.detail} must reference a preview image`)
  await access(new URL(imageMatch[1], detailUrl))
}
assert.equal(manifest.dsh.client.platform, 'web')

const hostEntry = manifest.exports['.']
const clientEntry = manifest.exports['./client']
assert.ok(hostEntry && typeof hostEntry !== 'string')
assert.ok(clientEntry && typeof clientEntry !== 'string')

for (const [entry, expectedExports] of [
  [hostEntry, ['apply', 'Config', 'name']],
  [clientEntry, ['apply', 'inject']],
] as const) {
  const file = fileURLToPath(new URL(entry.types, root))
  const program = ts.createProgram([file], {
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2023,
    module: ts.ModuleKind.NodeNext,
    moduleResolution: ts.ModuleResolutionKind.NodeNext,
  })
  const diagnostics = ts.getPreEmitDiagnostics(program)
  assert.equal(diagnostics.length, 0, diagnostics.map(item => ts.flattenDiagnosticMessageText(item.messageText, '\n')).join('\n'))
  const source = program.getSourceFile(file)
  assert.ok(source)
  const checker = program.getTypeChecker()
  const module = checker.getSymbolAtLocation(source)
  assert.ok(module)
  const exportedNames = new Set(checker.getExportsOfModule(module).map(symbol => symbol.name))
  for (const name of expectedExports) assert.ok(exportedNames.has(name), `${entry.types} does not export ${name}`)
}

const host: unknown = await import(new URL(hostEntry.default, root).href)
assert.ok(host && typeof host === 'object' && 'apply' in host && typeof host.apply === 'function')

const clientSource = await readFile(new URL(clientEntry.default, root), 'utf8')
await checkClient(clientSource, manifest.name)
await checkComponentStyles(root)
const binaryManifest = JSON.parse(await readFile(new URL('lib/connector-binary-manifest.json', root), 'utf8')) as {
  schemaVersion?: number
  connectorVersion?: string
  contractVersion?: number
  platforms?: Record<string, { path?: string; sha256?: string; size?: number }>
}
assert.equal(binaryManifest.schemaVersion, 1)
assert.ok(binaryManifest.connectorVersion)
assert.ok(Number.isSafeInteger(binaryManifest.contractVersion))
const platformEntry = binaryManifest.platforms?.[`${process.platform}-${process.arch}`]
assert.ok(platformEntry?.path, 'binary manifest must include the current platform')
assert.match(platformEntry.sha256 ?? '', /^[a-f0-9]{64}$/)
const binaryFile = new URL(`lib/${platformEntry.path}`, root)
await access(binaryFile)
const { createHash } = await import('node:crypto')
assert.equal(createHash('sha256').update(await readFile(binaryFile)).digest('hex'), platformEntry.sha256)
await access(new URL('lib/bundled-connector/connector/worker.py', root))

const allowedClientImports = new Set(['@deepseek-ai/cordis', 'react', 'react/jsx-runtime', '@deepseek-ai/dsh-client-ui-primitives'])
for (const match of clientSource.matchAll(/\brequire\(["']([^"']+)["']\)/g)) {
  assert.ok(allowedClientImports.has(match[1]!), `Unexpected client runtime import: ${match[1]}`)
}

console.log('构建产物检查通过：Host、侧边栏入口与官方弹窗交互、注册与释放、CSS 热更新契约、官方组件样式覆盖、类型声明和 Rust Connector 二进制。')
