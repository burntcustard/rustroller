// Build once, time fresh CLI processes and validate the games outside the timer.
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { availableParallelism, cpus, hostname, tmpdir } from 'node:os'
import { join } from 'node:path'
import { parseArgs, promisify } from 'node:util'
import type { BuildResult } from '../npm/index.ts'
import { buildCLI, root } from '../tools/cargo.ts'
import { games, readFixture, readPage, readScript, sha256 } from './fixtures.ts'
import { checkBrowser, loadSnapshot, mean, median, validate, type Results } from './validate.ts'

const string = { type: 'string' } as const
const { values, positionals } = parseArgs({
  args: process.argv.slice(2).map(arg => arg.replace(/^-0([12])$/, '-O$1')),
  allowPositionals: true,
  options: {
    runs: string, threads: string, memory: string, optimization: { ...string, short: 'O', multiple: true },
    save: string, compare: string, browser: { type: 'boolean' }, help: { type: 'boolean', short: 'h' }
  }
})

if (values.help) {
  console.log(`Usage: npm run benchmark -- [${games.join(' ')}] [-O1 | -O2 | -OO] [--runs N]
  [--threads 8] [--memory 1024] [--browser]
  [--save NAME] [--compare NAME]

The default is three runs for -O1 and one for -O2 or -OO.
The benchmark stops each -OO search after five minutes.
The aliases -01 and -02 also work.
Repeated -O1 builds must match. Timed searches use the output nearest the median build time.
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

const [level = '1', duplicate] = values.optimization ?? []
assert(duplicate === undefined, 'Duplicate optimization level')
assert(['1', '2', 'O'].includes(level), 'Expected -O1, -O2 or -OO')
const runs = Number(values.runs ?? (level === '1' ? 3 : 1))
assert(Number.isSafeInteger(runs) && runs > 0, 'Expected a positive whole number of runs')
assert.equal(new Set(positionals).size, positionals.length, 'Duplicate game')
type Trial = Awaited<ReturnType<typeof trial>>
const cases = (positionals.length ? positionals : games).map(game => ({ ...readFixture(game), builds: [] as Trial[] }))

function buildArgs(optimization: string) {
  const args = ['index.html', '--threads', values.threads ?? '8', '--memory', values.memory ?? '1024']
  if (optimization !== '1') args.push('-O' + optimization)
  return args
}

const config = {
  runs, args: buildArgs(level), inputs: cases.map(({ game, hash }) => [game, hash]),
  host: hostname(), cpu: cpus()[0]?.model ?? null, cores: availableParallelism(), platform: process.platform, arch: process.arch
}
const before = values.compare === undefined ? undefined : loadSnapshot(snapshot(values.compare), config)
const exe = buildCLI()
const run = promisify(execFile)

async function trial(test: { title: string, html: string, source: string }, optimization: string) {
  const flags = buildArgs(optimization)
  // An empty working directory starts a fresh search without saved parameters.
  const cwd = mkdtempSync(join(tmpdir(), 'rustroller-'))
  let timer: NodeJS.Timeout | undefined
  try {
    writeFileSync(join(cwd, 'input.js'), test.source)
    writeFileSync(join(cwd, 'index.html'), test.html)

    const start = performance.now()
    const env = { ...process.env }
    // The game comes from a file, so the entire stdin pipe is available for the stop request.
    if (optimization === 'O') env.RUSTROLLER_STDIN_BYTES = '0'
    const job = run(exe, flags, { cwd, env, encoding: 'buffer' })
    if (optimization === 'O') timer = setTimeout(() => job.child.stdin?.end(), 300_000)
    const result = await job
    const ms = performance.now() - start

    const stats: BuildResult['stats'] = JSON.parse(result.stderr.toString())
    const zip = readFileSync(join(cwd, 'packed.zip'))
    const page = readPage(zip)
    assert(page.equals(result.stdout), test.title + ' ZIP and HTML differ')
    assert.equal(stats.zipBytes, zip.length)
    assert(stats.probes > 0, test.title + ' skipped the parameter search')
    // The games share decoder blocks across offsets. The deferred
    // handler needs whole-page compression for each offset.
    const offsets = 'game' in test ? 257 : 33
    assert.equal(stats.candidates, optimization === '1' ? 4 * offsets : 1, test.title + ' unexpected candidate count')
    assert.equal(stats.memoryMB, Number(values.memory ?? 1024))
    assert(stats.contextBytes > 0 && stats.contextBytes <= stats.memoryMB * 1_000_000)

    const output = { zipBytes: zip.length, zipHash: sha256(zip), htmlHash: sha256(page), contextBytes: stats.contextBytes }
    return { ms, page, output }
  } finally {
    clearTimeout(timer)
    rmSync(cwd, { recursive: true, force: true })
  }
}

for (let run = 0; run < runs; run++) {
  for (let i = 0; i < cases.length; i++) {
    const test = cases[(i + run) % cases.length]
    const { title, builds } = test
    const build = await trial(test, level)
    const { ms, output } = build
    if (level === '1' && run > 0) assert.deepEqual(output, builds[0].output, title + ' produced inconsistent output')
    builds.push(build)
    console.log(`[${run + 1}/${runs}] ${title}  ${output.zipBytes} bytes  ${ms.toFixed(0)} ms`)
  }
}

const pages = new Map<string, Buffer>()
const results: Results = {}
for (const { game, title, source, html, builds } of cases) {
  // A timed search can fit another batch. Check every distinct page and
  // pair the reported ZIP with the run used for browser measurements.
  for (const page of new Map(builds.map(b => [b.output.htmlHash, b.page])).values()) {
    validate(title, source, readScript(html, page))
  }
  builds.sort((a, b) => a.ms - b.ms)
  const { page, output } = builds[Math.floor((runs - 1) / 2)]
  pages.set(game, page)
  results[game] = { ...output, ms: median(builds.map(b => b.ms)) }
}

console.log('Verified ZIPs and decoded scripts')
if (values.browser) {
  // This fixture checks the handler only. Don't spend a second search budget on it.
  const { page } = await trial({
    title: 'Deferred handler',
    html: '<script defer data-value="ready" src="input.js"></script><button onclick="launch()">Go</button>',
    source: 'const value=document.currentScript.dataset.value,button=document.querySelector("button"),launch=()=>button.textContent=value'
  }, '1')
  await checkBrowser(pages, page, runs)
  console.log('Verified offline Chromium startup and deferred button handler')
}

function signed(n: number) {
  return (n > 0 ? '+' : '') + n
}

function average(data: Results) {
  const value = (key: 'zipBytes' | 'ms' | 'contextBytes') => mean(cases.map(c => data[c.game][key]))
  return { zipBytes: value('zipBytes'), ms: value('ms'), contextBytes: value('contextBytes') }
}

function report(title: string, game?: string) {
  const row = game ? results[game] : average(results)
  const old = before && (game ? before[game] : average(before))
  const round = (n: number) => game ? n : Number(n.toFixed(1))
  let output = ''
  if (before && game) {
    const { htmlHash, zipHash } = before[game]
    output = results[game].htmlHash !== htmlHash ? 'HTML changed' : results[game].zipHash !== zipHash ? 'ZIP changed' : 'identical'
  }
  return {
    game: title, 'ZIP bytes': round(row.zipBytes), 'median ms': Math.round(row.ms),
    'context MB': round(row.contextBytes / 1e6),
    ...old && {
      'Δ bytes': signed(round(row.zipBytes - old.zipBytes)),
      'Δ time': signed(Number(((row.ms / old.ms - 1) * 100).toFixed(1))) + '%',
      'Δ MB': signed(round((row.contextBytes - old.contextBytes) / 1e6)),
      output
    }
  }
}

if (before) console.log('Changes relative to ' + values.compare)
const rows = cases.map(({ game, title }) => report(title, game))
if (cases.length > 1) rows.push(report('Mean per game'))
console.table(rows)

if (save) {
  mkdirSync(directory, { recursive: true })
  writeFileSync(save, JSON.stringify({ config, results }, null, 2) + '\n', { flag: 'wx' })
  console.log('Saved ' + save)
}
