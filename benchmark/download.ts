import assert from 'node:assert/strict'
import { hash, randomUUID } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { setTimeout } from 'node:timers/promises'
import { root } from '../tools/cargo.ts'

export const sha256 = (bytes: string | Uint8Array) => hash('sha256', bytes)

// Retry-After can be a delay in seconds or an HTTP date. Back off when
// the fixture host doesn't specify when its rate limit resets.
function retryDelay(response: Response, attempt: number) {
  const after = response.headers.get('Retry-After') ?? ''
  if (/^\d+$/.test(after)) return Number(after) * 1000
  const time = Date.parse(after)
  return Number.isNaN(time) ? 1000 * 4 ** attempt : Math.max(0, time - Date.now())
}

async function fetchBytes(url: string) {
  for (let attempt = 0; ; attempt++) {
    const response = await fetch(url, { signal: AbortSignal.timeout(30_000) })
      .catch(cause => { throw new Error('Could not download ' + url, { cause }) })
    if (response.ok) return Buffer.from(await response.arrayBuffer())

    await response.body?.cancel()
    const error = new Error('HTTP ' + response.status + ' downloading ' + url)
    if (response.status !== 429 || attempt === 3) throw error
    const delay = retryDelay(response, attempt)
    if (delay > 60_000) throw error
    await setTimeout(delay)
  }
}

// Only pinned inputs may reach the decoder checks or the browser, even on a cache hit.
export async function download(path: string, url: string, digest: string): Promise<Buffer> {
  assert.match(path, /^(?:[\w-]+\/)*[\w-][\w.-]*$/)
  const file = join(root, 'target/fixtures', path)
  if (existsSync(file)) {
    const cached = readFileSync(file)
    if (sha256(cached) === digest) return cached
  }

  const bytes = await fetchBytes(url)
  assert.equal(sha256(bytes), digest, 'SHA-256 mismatch for ' + url)

  // Publish only complete files when multiple benchmarks share the cache.
  mkdirSync(dirname(file), { recursive: true })
  const temporary = file + '.' + randomUUID()
  try {
    writeFileSync(temporary, bytes)
    renameSync(temporary, file)
  } finally {
    rmSync(temporary, { force: true })
  }
  return bytes
}
