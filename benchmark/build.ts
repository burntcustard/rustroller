import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import type { BuildResult } from '../npm/index.ts'
import { sha256 } from './download.ts'
import { readPage } from './fixtures.ts'

const run = promisify(execFile)

export type Input = { title: string, html: string, source: string }

export const decoderOptions = {
  memory: { type: 'string', short: 'm' },
  'fast-decode': { type: 'string' }
} as const

// parseArgs requires a value for string options. Reserve the empty value for
// a bare --fast-decode and consume the next argument only if it is numeric.
export function benchmarkArgs() {
  const args = process.argv.slice(2)
  let seen = false
  for (let i = 0; i < args.length && args[i] !== '--'; i++) {
    args[i] = args[i].replace(/^-m=/, '--memory=')
    const match = /^(?:-f|--fast-decode)(?:=(.*))?$/.exec(args[i])
    if (!match) continue
    assert(!seen, 'Duplicate --fast-decode')
    seen = true
    let limit: string | undefined = match[1]
    if (limit === undefined && /^\d+$/.test(args[i + 1])) limit = args.splice(i + 1, 1)[0]
    if (limit !== undefined) {
      assert(/^\d+$/.test(limit) && Number.isSafeInteger(Number(limit)) && Number(limit) > 0,
        'Expected a positive whole number of ZIP bytes')
    }
    args[i] = '--fast-decode=' + (limit === undefined ? '' : Number(limit))
  }
  return args
}

export function benchmarkDecoder({ memory, 'fast-decode': target }: { memory?: string, 'fast-decode'?: string }) {
  const enabled = target !== undefined
  const auto = enabled && memory === undefined
  const limit = target ? Number(target) : auto ? 13_312 : null
  // Supplying even the default memory budget forces a fixed decoder.
  const flags = auto ? [] : ['--memory', memory ?? '1024']
  if (enabled) flags.push(target ? '--fast-decode=' + target : '--fast-decode')

  function report(stats: BuildResult['stats']) {
    if (auto) {
      assert.equal(typeof stats.fastDecode, 'boolean')
      assert(Number.isInteger(stats.memoryMB) && stats.memoryMB >= 32 && stats.memoryMB <= 4096)
    } else {
      assert.equal(stats.memoryMB, Number(memory ?? 1024))
      assert.equal(stats.fastDecode, enabled)
    }
    assert.equal(stats.zipLimit, limit)
    const excess = limit === null ? 0 : Math.max(0, stats.zipBytes - limit)
    assert.equal(stats.overLimitBytes, excess)
    assert.equal(Boolean(stats.warning), excess > 0)
    const mode = stats.fastDecode ? 'fast' : 'regular'
    return (auto ? `  ${mode} decoder  ${stats.memoryMB} MB` : '') + (stats.warning ? '  ' + stats.warning : '')
  }

  return { auto, flags, report }
}

export async function freshBuild(exe: string, test: Input, flags: string[]) {
  const infinite = flags.includes('-OO')
  // An empty working directory starts a fresh search without saved parameters.
  const cwd = mkdtempSync(join(tmpdir(), 'rustroller-'))
  let timer: NodeJS.Timeout | undefined
  try {
    writeFileSync(join(cwd, 'input.js'), test.source)
    writeFileSync(join(cwd, 'index.html'), test.html)

    const start = performance.now()
    const env = { ...process.env }
    // The input comes from a file, so the entire stdin pipe is available for the stop request.
    if (infinite) env.RUSTROLLER_STDIN_BYTES = '0'
    const job = run(exe, flags, { cwd, env, encoding: 'buffer' })
    if (infinite) timer = setTimeout(() => job.child.stdin?.end(), 300_000)
    const result = await job
    const ms = performance.now() - start

    const stats: BuildResult['stats'] = JSON.parse(result.stderr.toString())
    const zip = readFileSync(join(cwd, 'packed.zip'))
    const page = readPage(zip)
    assert(page.equals(result.stdout), test.title + ' ZIP and HTML differ')
    assert.equal(stats.zipBytes, zip.length)
    assert(stats.probes > 0, test.title + ' skipped the parameter search')
    assert(stats.contextBytes > 0 && stats.contextBytes <= stats.memoryMB * 1_000_000)

    const output = { zipBytes: zip.length, zipHash: sha256(zip), htmlHash: sha256(page), contextBytes: stats.contextBytes }
    return { ms, page, output, stats }
  } finally {
    clearTimeout(timer)
    rmSync(cwd, { recursive: true, force: true })
  }
}
