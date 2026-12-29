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
