// Copied into a temporary project to check the installed declarations and runtime.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { readFileSync, unlinkSync } from 'node:fs'
import { basename, dirname } from 'node:path'
import { runInNewContext } from 'node:vm'
import { pack, executable } from 'rustroller'

function checkParameters() {
  const text = readFileSync('rustroller.json', 'utf8')
  const parameters = JSON.parse(text)
  assert.equal(text.trimEnd(), JSON.stringify(parameters, null, 2))
  assert.ok(!('maxMemoryMB' in parameters))
  assert.ok(!('contextBits' in parameters))
}

assert.equal(createRequire(import.meta.url)('rustroller').pack, pack)
assert.equal(basename(dirname(executable)), process.platform + '-' + process.arch)

const page = readFileSync('index.html')
const source = readFileSync('game.js')
const archive = readFileSync('packed.zip')
checkParameters()
const { html, zip, stats } = await pack(page, { memory: 8, threads: 1 })

assert.equal(html, readFileSync('preview.html', 'utf8'))
assert.deepEqual(zip, archive)
assert.equal(stats.zipBytes, zip.length)
assert.ok(stats.contextBytes > 0)
assert.equal(stats.scorer, 'rust')
assert.equal(stats.encoder, 'rust')
assert.equal(stats.memoryMB, 8)
assert.equal(stats.threads, 1)
assert.equal(stats.probes, 0)
assert.equal(stats.candidates, 1)

unlinkSync('rustroller.json')
const fresh = await pack(page, { memory: 7, threads: 2 })
const prefix = '<body><script>', suffix = '</script>'
assert.ok(fresh.html.startsWith(prefix) && fresh.html.endsWith(suffix))
assert.ok(fresh.stats.probes > 0)
assert.equal(fresh.stats.memoryMB, 7)
assert.ok(fresh.stats.contextBytes <= 7_000_000)
assert.ok([100, 200, 500, 1000, 2000].includes(fresh.stats.selectedIterations))
assert.equal(fresh.stats.keptFirst, fresh.stats.selectedIterations === 100)
checkParameters()

const replay = await pack(prefix + source.toString() + suffix, { memory: 7 })
assert.equal(replay.stats.probes, 0)
assert.deepEqual(replay.zip, fresh.zip)

const { stats: defaults } = await pack(page)
assert.equal(defaults.memoryMB, 1024)
assert.ok(defaults.contextBytes > 7_000_000)
assert.equal(defaults.probes, 0)

const globals = {}
runInNewContext(replay.html.slice(prefix.length, -suffix.length), globals)
assert.deepEqual(globals, { example: 42 })

await assert.rejects(pack(page, { signal: AbortSignal.abort() }), { name: 'AbortError' })
await assert.rejects(pack(page, { memory: 0 }), /--memory requires/)
await assert.rejects(pack(page, { threads: 257 }), /threads/)
await assert.rejects(pack('<body>'), /script/i)

assert.deepEqual(readFileSync('index.html'), page)
assert.deepEqual(readFileSync('game.js'), source)
assert.deepEqual(readFileSync('packed.zip'), archive)

// @ts-expect-error HTML must be a string or UTF-8 bytes.
await assert.rejects(pack(42), TypeError)
// @ts-expect-error The second argument must be an options object.
await assert.rejects(pack(page, 42), TypeError)
// @ts-expect-error The thread count must be a number.
await assert.rejects(pack(page, { threads: '2' }), TypeError)
