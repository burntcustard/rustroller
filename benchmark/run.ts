// Build once, time fresh CLI processes and validate the games outside the timer.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { availableParallelism, cpus, hostname, tmpdir } from 'node:os'
import { join } from 'node:path'
import { parseArgs } from 'node:util'
import type { PackResult } from '../npm/index.ts'
import { buildCLI, root } from '../tools/cargo.ts'
import { games, readFixture, readPage, readScript, sha256 } from './fixtures.ts'
import { checkBrowser, loadSnapshot, validate, type Output, type Results } from './validate.ts'

const string = { type: 'string' } as const
const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    runs: string, threads: string, memory: string,
    save: string, compare: string, browser: { type: 'boolean' }, help: { type: 'boolean', short: 'h' }
  }
})

if (values.help) {
  console.log(`Usage: npm run benchmark -- [${games.join(' ')}] [--runs 3]
  [--threads 8] [--memory 1024] [--browser]
  [--save NAME] [--compare NAME]

Snapshots stay in target/benchmark/.`)
  process.exit(0)
}

const directory = join(root, 'target/benchmark')

function snapshot(name: string) {
  assert.match(name, /^[a-zA-Z0-9][a-zA-Z0-9_-]*$/, 'Use a snapshot name, not a path')
  return join(directory, name + '.json')
}

const save = values.save === undefined ? undefined : snapshot(values.save)
if (save) assert(!existsSync(save), 'Snapshot already exists, choose another name: ' + save)

const runs = Number(values.runs ?? 3)
assert(Number.isSafeInteger(runs) && runs > 0, 'Expected a positive whole number of runs')
assert.equal(new Set(positionals).size, positionals.length, 'Duplicate game')
const cases = (positionals.length ? positionals : games).map(game => ({ ...readFixture(game), times: [] as number[] }))

const args = ['index.html', '--threads', values.threads ?? '8', '--memory', values.memory ?? '1024']
const config = {
  runs, args, inputs: cases.map(({ game, hash }) => [game, hash]),
  host: hostname(), cpu: cpus()[0]?.model ?? null, cores: availableParallelism(), platform: process.platform, arch: process.arch
}
const before = values.compare === undefined ? undefined : loadSnapshot(snapshot(values.compare), config)
const exe = buildCLI()

function trial(test: { title: string, html: string, source: string }) {
  // An empty working directory starts a fresh search without saved parameters.
  const cwd = mkdtempSync(join(tmpdir(), 'rustroller-'))
  try {
    writeFileSync(join(cwd, 'input.js'), test.source)
    writeFileSync(join(cwd, 'index.html'), test.html)

    const start = performance.now()
    const result = spawnSync(exe, args, { cwd })
    const ms = performance.now() - start
    if (result.error) throw result.error
    assert.equal(result.status, 0, test.title + ' failed: ' + (result.stderr.toString() || result.signal))

    const stats: PackResult['stats'] = JSON.parse(result.stderr.toString())
    const zip = readFileSync(join(cwd, 'packed.zip'))
    const page = readPage(zip)
    assert(page.equals(result.stdout), test.title + ' ZIP and HTML differ')
    assert.equal(stats.zipBytes, zip.length)
    assert(stats.probes > 0, test.title + ' skipped the parameter search')
    assert.equal(stats.candidates, 132)
    assert.equal(stats.memoryMB, Number(values.memory ?? 1024))
    assert(stats.contextBytes > 0 && stats.contextBytes <= stats.memoryMB * 1_000_000)

    const output = { zipBytes: zip.length, zipHash: sha256(zip), htmlHash: sha256(page), contextBytes: stats.contextBytes }
    return { ms, page, output }
  } finally {
    rmSync(cwd, { recursive: true, force: true })
  }
}

const pages = new Map<string, Buffer>()
const outputs: Record<string, Output> = {}
for (let run = 0; run < runs; run++) {
  for (let i = 0; i < cases.length; i++) {
    const test = cases[(i + run) % cases.length]
    const { game, title } = test
    const { ms, page, output } = trial(test)
    test.times.push(ms)

    if (run === 0) {
      pages.set(title, page)
      outputs[game] = output
    } else {
      assert.deepEqual(output, outputs[game], title + ' produced inconsistent output')
    }
    console.log(`[${run + 1}/${runs}] ${title}  ${output.zipBytes} bytes  ${ms.toFixed(0)} ms`)
  }
}

const results: Results = {}
for (const { game, title, source, html, times } of cases) {
  validate(title, source, readScript(html, pages.get(title)!))
  times.sort((a, b) => a - b)
  const ms = (times[Math.floor((runs - 1) / 2)] + times[Math.floor(runs / 2)]) / 2
  results[game] = { ...outputs[game], ms }
}

console.log('Verified ZIPs and decoded scripts')
if (values.browser) {
  const { page } = trial({
    title: 'Deferred handler',
    html: '<script defer data-value="ready" src="input.js"></script><button onclick="launch()">Go</button>',
    source: 'const value=document.currentScript.dataset.value,button=document.querySelector("button"),launch=()=>button.textContent=value'
  })
  await checkBrowser(pages, page)
  console.log('Verified offline Chromium startup and deferred button handler')
}

function signed(n: number) {
  return (n > 0 ? '+' : '') + n
}

if (before) console.log('Changes relative to ' + values.compare)
console.table(cases.map(({ game, title }) => {
  const row = results[game]
  const old = before?.[game]
  return {
    game: title, 'ZIP bytes': row.zipBytes, 'median ms': Math.round(row.ms), 'context MB': row.contextBytes / 1e6,
    ...old && {
      'Δ bytes': signed(row.zipBytes - old.zipBytes),
      'Δ time': signed(Number(((row.ms / old.ms - 1) * 100).toFixed(1))) + '%',
      'Δ MB': signed((row.contextBytes - old.contextBytes) / 1e6),
      output: row.htmlHash !== old.htmlHash ? 'HTML changed' : row.zipHash !== old.zipHash ? 'ZIP changed' : 'identical'
    }
  }
}))

if (save) {
  mkdirSync(directory, { recursive: true })
  writeFileSync(save, JSON.stringify({ config, results }, null, 2) + '\n', { flag: 'wx' })
  console.log('Saved ' + save)
}
