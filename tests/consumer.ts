// Copied into a temporary project to check the installed declarations and runtime.
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { readFileSync, unlinkSync } from 'node:fs'
import { basename, dirname } from 'node:path'
import { runInNewContext } from 'node:vm'
import { pack, executable, type BuildOptions, type BuildResult } from 'rustroller'

assert.equal(createRequire(import.meta.url)('rustroller').pack, pack)
assert.equal(basename(dirname(executable)), process.platform + '-' + process.arch)

const page = readFileSync('index.html')
const source = readFileSync('game.js')
const archive = readFileSync('packed.zip')
const options: BuildOptions = { memory: 32, threads: 1, optimization: 2 }
const { html, zip, stats }: BuildResult = await pack(page, options)

assert.equal(html, readFileSync('preview.html', 'utf8'))
assert.deepEqual(zip, archive)
assert.equal(stats.memoryMiB, 32)
assert.equal(stats.fastDecode, false)
assert.equal(stats.zipLimit, null)
assert.equal(stats.overLimitBytes, 0)
assert.equal(stats.warning, undefined)
assert.equal(stats.threads, 1)
assert.equal(stats.probes, 0)

unlinkSync('rustroller.json')
const fresh = await pack(page, { memory: 32, threads: 2, optimization: 1 })
assert.ok(fresh.stats.probes > 0)
assert.ok(fresh.stats.candidates > 0)
assert.equal(fresh.stats.finalists, fresh.stats.candidates)
assert.equal(fresh.stats.tableBytes, 38 << 20)
const rebuilt = await pack(page, { memory: 32 })
assert.equal(rebuilt.stats.probes, 0)
assert.deepEqual(rebuilt.zip, fresh.zip)

const params = readFileSync('rustroller.json')
const automatic = await pack(page, { fastDecode: true })
assert.equal(automatic.stats.zipLimit, 13_312)
assert.equal(automatic.stats.fastDecode, true)
assert.equal(automatic.stats.memoryMiB, 32)
assert.equal(automatic.stats.overLimitBytes, 0)
assert.equal(automatic.stats.warning, undefined)
const exact = await pack(page, { fastDecode: automatic.zip.length })
assert.equal(exact.stats.zipLimit, automatic.zip.length)
assert.equal(exact.stats.overLimitBytes, 0)
assert.deepEqual(exact.zip, automatic.zip)

const regular = await pack(page, { memory: 256 })
const fast = await pack(page, { memory: 256, fastDecode: true })
assert.equal(fast.stats.fastDecode, true)
assert.equal(fast.stats.memoryMiB, 256)
assert.equal(fast.stats.zipLimit, null)
assert.equal(fast.stats.contextBytes, regular.stats.contextBytes)
assert.equal(fast.stats.probes, 0)
const over = await pack(page, { memory: 256, fastDecode: fast.zip.length - 1 })
assert.deepEqual(over.zip, fast.zip)
assert.equal(over.stats.zipLimit, fast.zip.length - 1)
assert.equal(over.stats.overLimitBytes, 1)
assert.ok(over.stats.warning)
assert.deepEqual(readFileSync('rustroller.json'), params)
assert.deepEqual((await pack(page, { memory: 32, fastDecode: false })).zip, fresh.zip)

unlinkSync('rustroller.json')
const thorough = await pack(page, { memory: 32, threads: 2, optimization: 2 })
assert.equal(thorough.stats.candidates, 1)
assert.ok(thorough.stats.probes > 0)

const prefix = '<body><script>', suffix = '</script>'
const inline = prefix + source.toString() + suffix
const replay = await pack(inline, { memory: 32, optimization: 'infinite' })
assert.equal(replay.stats.probes, 0)
assert.deepEqual(replay.zip, thorough.zip)

unlinkSync('rustroller.json')
const stopped = await pack(page, {
  memory: 32, fastDecode: true, threads: 2, optimization: 'infinite',
  finish: AbortSignal.timeout(150), signal: AbortSignal.timeout(10_000)
})
assert.ok(stopped.stats.probes > 0)
assert.equal(stopped.stats.candidates, 1)
assert.equal(stopped.stats.fastDecode, true)
assert.deepEqual((await pack(page, { memory: 32, fastDecode: true })).zip, stopped.zip)

const defaults = await pack('<title>🚀</title>' + inline)
assert.ok(defaults.html.startsWith('<title>🚀</title>'))
assert.equal(defaults.stats.memoryMiB, 512)
for (const lone of ['\uD800', '\uDC00']) {
  await assert.rejects(pack(inline + lone), /Unpaired surrogate/)
}

const globals = {}
runInNewContext(replay.html.slice(prefix.length, -suffix.length), globals)
assert.deepEqual(globals, { example: 42 })

await assert.rejects(pack(page, { signal: AbortSignal.abort() }), { name: 'AbortError' })
for (const memory of [0, 31, 2049, 8192]) {
  await assert.rejects(pack(page, { memory }), /decoder memory between 32 and 2048/)
}
for (const fastDecode of [0, -1, 2.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1]) {
  await assert.rejects(pack(page, { fastDecode }), /fastDecode/)
}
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
// @ts-expect-error The fast decoder option must be a boolean or a number.
await assert.rejects(pack(page, { fastDecode: 'false' }), /fastDecode/)
// @ts-expect-error Numeric optimization levels must be numbers.
await assert.rejects(pack(page, { optimization: '2' }), /optimization/)
// @ts-expect-error Optimization levels start at 1.
await assert.rejects(pack(page, { optimization: 0 }), /optimization/)
// @ts-expect-error Unknown optimization level.
await assert.rejects(pack(page, { optimization: 3 }), /optimization/)
