import assert from 'node:assert/strict'
import { hash, randomUUID } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { root } from '../tools/cargo.ts'

export const sha256 = (bytes: string | Uint8Array) => hash('sha256', bytes)

// Only pinned inputs may reach the decoder checks or the browser, even on a cache hit.
export async function download(path: string, url: string, digest: string): Promise<Buffer> {
  assert.match(path, /^(?:[\w-]+\/)*[\w-][\w.-]*$/)
  const file = join(root, 'target/fixtures', path)
  if (existsSync(file)) {
    const cached = readFileSync(file)
    if (sha256(cached) === digest) return cached
  }

  const response = await fetch(url, { signal: AbortSignal.timeout(30_000) })
    .catch(cause => { throw new Error('Could not download ' + url, { cause }) })
  if (!response.ok) throw new Error('HTTP ' + response.status + ' downloading ' + url)
  const bytes = Buffer.from(await response.arrayBuffer())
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
