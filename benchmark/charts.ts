import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { execFileSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { root as repo } from '../tools/cargo.ts'
import { benchmarkIds, readFixture } from './fixtures.ts'
import type { Results } from './validate.ts'

type Files = Record<string, string>
const charts = ['zip-size', 'build-time', 'decode-time']
const names = ['README.md', ...charts.map((kind) => 'benchmark/' + kind + '.svg')]

const fmt = (n: number) => n.toLocaleString('en-US'),
  coord = (x: number) => String(Math.round(x * 100) / 100)

function update(svg: string, kind: string, title: string, fresh: number[], difference: string) {
  const lines = svg.split('\n')
  const i = lines.findIndex((s) => s.includes('>' + title + '</text>') && s.includes('class="game"'))
  const build = kind === 'build-time',
    zip = kind === 'zip-size'
  const values = (s: string) =>
    Array.from(s.matchAll(/>([\d,]+)<\/text>/g), (m) => Number(m[1].replaceAll(',', '')))
  const old = values(lines[i + 3] || '')
  assert(
    i > 0 &&
      old.length === fresh.length + 2 &&
      lines[i + 1].includes('class="range"') &&
      lines[i + 3].includes('class="values"'),
    'Unrecognised chart format for ' + kind
  )
  const ticks = values(lines[lines.findIndex((x) => x.includes('class="ticks"')) + 1])
  const pos = (n: number) => 230 + (930 * (n - ticks[0])) / (ticks.at(-1)! - ticks[0])
  const nums = [...old.slice(0, 2), ...fresh],
    xs = nums.map(pos)
  assert(
    xs.every((x) => x >= 230 && x <= 1160) && fresh.every((n) => Number.isInteger(n) && n > 0),
    'Measurement outside chart scale'
  )
  const labels = [...xs],
    order = xs.map((_, k) => k).sort((a, b) => xs[a] - xs[b])
  const gap = zip ? 70 : 48
  for (let pass = 0; pass < 40; pass++)
    for (let k = 1; k < order.length; k++) {
      const a = order[k - 1],
        b = order[k],
        shift = Math.max(0, (gap - labels[b] + labels[a]) / 2)
      labels[a] -= shift
      labels[b] += shift
    }
  const offset = Math.max(0, 222 - Math.min(...labels)) - Math.max(0, Math.max(...labels) - 1160)
  for (let k = 0; k < labels.length; k++) labels[k] += offset
  assert(
    order.every((j, k) => !k || labels[j] - labels[order[k - 1]] >= gap - 0.01),
    'Crowded labels need manual layout'
  )
  lines[i + 1] = '    <path class="range" d="M' + coord(Math.min(...xs)) + ' 0H' + coord(Math.max(...xs)) + '"/>'
  let j = 0
  lines[i + 2] = lines[i + 2].replace(/ x="([\d.]+)"/g, (_, x) => {
    assert(Math.abs(pos(old[j]) - Number(x)) < 0.02, 'Axis or marker order changed')
    return ' x="' + coord(xs[j++]) + '"'
  })
  assert(j === nums.length, 'Unexpected markers')
  lines[i + 3] =
    lines[i + 3].split('<text')[0] +
    nums
      .map(
        (n, k) =>
          '<text x="' +
          coord(labels[k]) +
          '" y="31"' +
          (n === Math.min(...nums) ? ' class="best"' : '') +
          '>' +
          fmt(n) +
          '</text>'
      )
      .join('') +
    '</g>'
  const rows = lines.filter((x) => x.includes('class="values"')).map(values)
  assert(rows.length === benchmarkIds.length, 'Game count mismatch')
  const span = (k: number) => {
    const v = rows.map((r) => r[k])
    return fmt(Math.min(...v)) + '–' + fmt(Math.max(...v))
  }
  const unit = zip ? ' bytes' : ' ms'
  const ranges = `Roadroller squares span ${span(0)}${unit} and Roadroller+ diamonds span ${span(1)}${unit}.`
  const summary = build
    ? `Rustroller rings show the mean of the five-run medians with and without --fast-decode, ranging from ${span(2)} ms. The two modes differ by ${difference} ms on average.`
    : `Rustroller ranges from ${span(2)}${unit} by default (filled circles) and ${span(3)}${unit} with --fast-decode (open circles).`
  const metric = zip ? 'ZIP sizes in bytes' : build ? 'Build times in milliseconds' : 'Chrome decode times in milliseconds'
  const description = `${metric} for ${rows.length} Js13kGames entries. ${ranges} ${summary} The lowest value in each row is bold.`
  let result = lines.join('\n').replace(/<desc id="desc">.*?<\/desc>/, `<desc id="desc">${description}</desc>`)
  if (build) {
    const footnote = ` They differed by ${difference} ms on average.`
    result = result.replace(/(<\/tspan>\.)(?: They differed by [\d,]+ ms on average\.)?(?=<\/text>)/, '$1' + footnote)
    assert(result.includes(footnote), 'Missing build-time footnote')
  }
  assert(result.includes(description), 'Missing chart description')
  return { result, description }
}
function read(name: string) {
  const file = path.join(repo, name)
  assert(fs.realpathSync(file) === file, 'Refusing redirected path')
  return fs.readFileSync(file, 'utf8')
}
function commitFiles(before: Files, after: Files) {
  const staged: { name: string; tmp: string; dest: string }[] = [],
    done: typeof staged = []
  try {
    for (const name of names) {
      if (before[name] === after[name]) continue
      const dest = path.join(repo, name),
        tmp = dest + '.tmp-' + randomUUID()
      fs.writeFileSync(tmp, after[name], { flag: 'wx', mode: fs.statSync(dest).mode })
      staged.push({ name, tmp, dest })
    }
    for (const name of names) assert(read(name) === before[name], 'Concurrent edits detected')
    for (const f of staged) {
      assert(read(f.name) === before[f.name], 'Concurrent edit to ' + f.name)
      fs.renameSync(f.tmp, f.dest)
      done.push(f)
    }
    for (const name of names) assert(read(name) === after[name], 'Verification failed for ' + name)
  } catch (e) {
    for (const { name, dest } of done) if (read(name) === after[name]) fs.writeFileSync(dest, before[name])
    throw e
  } finally {
    for (const f of staged) fs.rmSync(f.tmp, { force: true })
  }
  return done.map((f) => f.name)
}

function measure(ids: string[], fast: boolean) {
  const name = 'charts-' + randomUUID()
  const args = ['benchmark/run.ts', ...ids, '--threads', '0', '--runs', '5', '--browser', '--save', name]
  if (fast) args.push('--fast-decode')
  const env = { ...process.env }
  if (!env.CHROMIUM && fs.existsSync('/usr/bin/google-chrome')) env.CHROMIUM = '/usr/bin/google-chrome'
  execFileSync(process.execPath, args, { cwd: repo, stdio: 'inherit', env })
  const snapshot: { results: Results; browser: { id: string; decode: number }[]; config: { inputs: string[][] } } =
    JSON.parse(read('target/benchmark/' + name + '.json'))
  return snapshot
}

export async function updateCharts(inputs: string[]) {
  const ids = inputs.length ? inputs : benchmarkIds
  assert.equal(new Set(ids).size, ids.length, 'Duplicate input')
  const fixtures = []
  for (const id of ids) fixtures.push(await readFixture(id))
  const before = Object.fromEntries(names.map((name) => [name, read(name)]))
  const after = { ...before }
  const regular = measure(ids, false)
  const fast = measure(ids, true)
  for (const snapshot of [regular, fast]) {
    assert.deepEqual(
      snapshot.config.inputs,
      fixtures.map(({ id, hash }) => [id, hash])
    )
  }
  // Keep the timer's nanosecond precision for partial chart refreshes.
  const buildChart = 'benchmark/build-time.svg'
  const metadata = /<metadata id="build-differences-ns">(.*?)<\/metadata>/
  const previous = after[buildChart].match(metadata)
  const differences: Record<string, number> = previous ? JSON.parse(previous[1]) : {}
  for (const id of ids) {
    const ms = Math.abs(regular.results[id].ms - fast.results[id].ms)
    differences[id] = Math.round(ms * 1e6)
  }
  const sum = benchmarkIds.reduce((total, id) => total + differences[id], 0)
  assert(Number.isFinite(sum), 'Refresh all games to initialize build-time differences')
  const difference = fmt(Math.round(sum / benchmarkIds.length / 1e6))
  const saved = `<metadata id="build-differences-ns">${JSON.stringify(differences)}</metadata>`
  after[buildChart] = previous
    ? after[buildChart].replace(metadata, saved)
    : after[buildChart].replace('<style>', saved + '\n  <style>')
  for (const { id, title } of fixtures) {
    const a = regular.results[id],
      b = fast.results[id]
    const decode = [regular, fast].map((s) => Math.round(s.browser.find((row) => row.id === id)!.decode))
    const data = [[a.zipBytes, b.zipBytes], [Math.round((a.ms + b.ms) / 2)], decode]
    for (const [i, kind] of charts.entries()) {
      const name = 'benchmark/' + kind + '.svg'
      const { result, description } = update(after[name], kind, title, data[i], difference)
      after[name] = result
      const links = after['README.md']
        .split('\n')
        .filter((line) => line.startsWith('![') && line.endsWith('](' + name + ')'))
      assert.equal(links.length, 1, 'Expected one README link to ' + name)
      after['README.md'] = after['README.md'].replace(links[0], '![' + description + '](' + name + ')')
    }
  }
  console.log('Updated charts', commitFiles(before, after))
}
