// Build once, time fresh CLI processes and validate the outputs outside the timer.
import assert from 'node:assert/strict'
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { availableParallelism, cpus, hostname } from 'node:os'
import { join } from 'node:path'
import { parseArgs } from 'node:util'
import { buildCLI, root } from '../tools/cargo.ts'
import { benchmarkArgs, benchmarkDecoder, decoderOptions, freshBuild, type Input } from './build.ts'
import { benchmarkIds, readFixture, readScript } from './fixtures.ts'
import { checkBrowser, loadSnapshot, mean, median, validate, type Results } from './validate.ts'

const string = { type: 'string' } as const
const { values, positionals } = parseArgs({
  args: benchmarkArgs().map(arg => arg.replace(/^-0([12])$/, '-O$1')),
  allowPositionals: true,
  options: {
    ...decoderOptions, optimization: { ...string, short: 'O', multiple: true },
    runs: string, threads: string, save: string, compare: string,
    'update-charts': { type: 'boolean' }, browser: { type: 'boolean' }, help: { type: 'boolean', short: 'h' }
  }
})

if (values.help) {
  console.log(`Usage: npm run benchmark -- [${benchmarkIds.join(' ')}] [-O1 | -O2 | -OO] [--runs N]
  [--threads 8] [-m MB | --memory MB] [-f [B] | --fast-decode [B]] [--browser]
  [--save NAME] [--compare NAME]
Or: npm run benchmark -- [inputs...] --update-charts (five runs per mode in Chromium)

The default is three runs for -O1 and one for -O2 or -OO.
The benchmark stops each -OO search after five minutes.
The aliases -01 and -02 also work.
Use --fast-decode to choose the decoder and memory budget for a ZIP target in bytes (default 13,312).
With -m, --fast-decode forces the fast decoder at that budget. Regular builds default to 1,024 MB.
Repeated -O1 builds must match. Timed searches use the output nearest the median build time.
Inputs are downloaded once to target/fixtures/. Snapshots stay in target/benchmark/.`)
  process.exit(0)
}

if (values['update-charts']) {
  assert.equal(Object.keys(values).length, 1, 'Use --update-charts with input names only')
  const { updateCharts } = await import('./charts.ts')
  await updateCharts(positionals)
  process.exit(0)
}

const directory = join(root, 'target/benchmark')
const decoder = benchmarkDecoder(values)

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
assert.equal(new Set(positionals).size, positionals.length, 'Duplicate input')
type Trial = Awaited<ReturnType<typeof trial>>
const selected = positionals.length ? positionals : benchmarkIds
// Avoid a burst of simultaneous downloads on fresh CI runners. Each game
// already fetches its script, HTML and license in parallel.
const fixtures = []
for (const id of selected) fixtures.push(await readFixture(id))
const cases = fixtures.map(test => ({ ...test, builds: [] as Trial[] }))

function buildArgs(optimization: string) {
  const args = ['index.html', '--threads', values.threads ?? '8', ...decoder.flags]
  if (optimization !== '1') args.push('-O' + optimization)
  return args
}

const config = {
  runs, args: buildArgs(level), inputs: cases.map(({ id, hash }) => [id, hash]),
  host: hostname(), cpu: cpus()[0]?.model ?? null, cores: availableParallelism(), platform: process.platform, arch: process.arch
}
const before = values.compare === undefined ? undefined : loadSnapshot(snapshot(values.compare), config)
const exe = buildCLI()

async function trial(test: Input, optimization: string) {
  const build = await freshBuild(exe, test, buildArgs(optimization))
  const { stats } = build
  // An automatic build can return a single ZIP rebuilt at another budget.
  if (optimization === '1' && !(decoder.auto && stats.candidates === 1)) {
    // Every opening layout reaches ZIP scoring. For the chart inputs we
    // can also reuse the compressed decoder while varying terminal states.
    const split = 'id' in test
    // The games have four grouped orders and twelve mixer refinements.
    // Up to four local orders and eight marker permutations can also qualify.
    const layouts = stats.candidates / (split ? 257 : 33) - (split ? 20 : 4)
    assert(Number.isInteger(layouts) && layouts >= 2 && layouts <= (split ? 15 : 3),
      test.title + ' unexpected candidate count')
  } else {
    assert.equal(stats.candidates, 1, test.title + ' unexpected candidate count')
  }
  const output = decoder.auto ? { ...build.output, fastDecode: stats.fastDecode, memoryMB: stats.memoryMB } : build.output
  return { ...build, output, choice: decoder.report(stats) }
}

for (let run = 0; run < runs; run++) {
  for (let i = 0; i < cases.length; i++) {
    const test = cases[(i + run) % cases.length]
    const { title, builds } = test
    const build = await trial(test, level)
    const { ms, output } = build
    if (level === '1' && run > 0) assert.deepEqual(output, builds[0].output, title + ' produced inconsistent output')
    builds.push(build)
    console.log(`[${run + 1}/${runs}] ${title}  ${output.zipBytes} bytes  ${ms.toFixed(0)} ms${build.choice}`)
  }
}

const pages = new Map<string, { html: string, page: Buffer }>()
const results: Results = {}
for (const { id, title, source, html, builds } of cases) {
  // A timed search can fit another batch. Check every distinct page and
  // pair the reported ZIP with the run used for browser measurements.
  for (const page of new Map(builds.map(b => [b.output.htmlHash, b.page])).values()) {
    validate(title, source, readScript(html, page))
  }
  builds.sort((a, b) => a.ms - b.ms)
  const { page, output } = builds[Math.floor((runs - 1) / 2)]
  pages.set(id, { html, page })
  results[id] = { ...output, ms: median(builds.map(b => b.ms)) }
}

console.log('Verified ZIPs and decoded scripts')
let browser: Awaited<ReturnType<typeof checkBrowser>> | undefined
if (values.browser) {
  // This fixture checks the handler only. Don't spend a second search budget on it.
  const { page } = await trial({
    title: 'Deferred handler',
    html: '<script defer data-value="ready" src="input.js"></script><button onclick="launch()">Go</button>',
    source: 'const value=document.currentScript.dataset.value,button=document.querySelector("button"),launch=()=>button.textContent=value'
  }, '1')
  browser = await checkBrowser(pages, page, runs)
  console.log('Verified offline Chromium startup and deferred button handler')
}

function signed(n: number) {
  return (n > 0 ? '+' : '') + n
}

function average(data: Results) {
  const value = (key: 'zipBytes' | 'ms' | 'contextBytes') => mean(cases.map(c => data[c.id][key]))
  return { zipBytes: value('zipBytes'), ms: value('ms'), contextBytes: value('contextBytes') }
}

function report(title: string, id?: string) {
  const row = id ? results[id] : average(results)
  const old = before && (id ? before[id] : average(before))
  const wholeBytes = (n: number) => Number(n.toFixed(0))
  const megabytes = (bytes: number) => id ? bytes / 1e6 : Number((bytes / 1e6).toFixed(1))
  let output = ''
  if (before && id) {
    const { htmlHash, zipHash } = before[id]
    output = results[id].htmlHash !== htmlHash ? 'HTML changed' : results[id].zipHash !== zipHash ? 'ZIP changed' : 'identical'
  }
  return {
    input: title, 'ZIP bytes': wholeBytes(row.zipBytes), 'median ms': Math.round(row.ms),
    'context MB': megabytes(row.contextBytes),
    ...old && {
      'Δ bytes': signed(wholeBytes(row.zipBytes - old.zipBytes)),
      'Δ time': signed(Number(((row.ms / old.ms - 1) * 100).toFixed(1))) + '%',
      'Δ MB': signed(megabytes(row.contextBytes - old.contextBytes)),
      output
    }
  }
}

if (before) console.log('Changes relative to ' + values.compare)
const rows = cases.map(({ id, title }) => report(title, id))
if (cases.length > 1) rows.push(report('Mean per input'))
console.table(rows)

if (save) {
  mkdirSync(directory, { recursive: true })
  writeFileSync(save, JSON.stringify({ config, results, browser }, null, 2) + '\n', { flag: 'wx' })
  console.log('Saved ' + save)
}
