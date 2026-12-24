import assert from 'node:assert/strict'
import { hash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { crc32, inflateRawSync } from 'node:zlib'

const titles: Record<string, string> = {
  'unicorn-mining-co': 'Unicorn Mining Co',
  'tiny-yurts': 'Tiny Yurts',
  dioretsa: '20461 Dioretsa',
  dante: 'Dante',
  '13th-floor': '13th Floor',
  'spectral-horn': 'Spectral Horn'
}

export const games = Object.keys(titles)
export const gameScript = '<script src="input.js"></script>'

export const sha256 = (bytes: string | Uint8Array) => hash('sha256', bytes)

export function readFixture(game: string) {
  assert.ok(games.includes(game), 'Unknown game: ' + game)

  const read = (file: string) => readFileSync(join(import.meta.dirname, game, file), 'utf8')
  const source = read('input.js')
  const html = read('index.html')
  return { game, title: titles[game], source, html, hash: sha256(JSON.stringify([source, html])) }
}

// All fixtures use the same external script. Only this tag may change.
export function readScript(html: string, page: Buffer) {
  const parts = html.split(gameScript)
  assert.equal(parts.length, 2, 'Expected one ' + gameScript)

  const prefix = parts[0] + '<script>'
  const suffix = '</script>' + parts[1]
  const output = page.toString()
  assert(output.startsWith(prefix) && output.endsWith(suffix), 'HTML outside the game script changed')

  const packed = output.slice(prefix.length, -suffix.length)
  assert(!/<\/script[\t\n\f\r />]/i.test(packed), 'Script ends prematurely')
  return packed
}

// Rustroller's ZIP32 contains one DEFLATE stream and no extra fields or comments.
export function readPage(zip: Buffer) {
  const end = zip.length - 22
  assert.ok(zip.length >= 118)
  assert.equal(zip.readUInt32LE(end), 0x06054b50)
  assert.equal(zip.readUInt32LE(end + 4), 0) // both disk numbers
  assert.equal(zip.readUInt16LE(end + 8), 1)
  assert.equal(zip.readUInt16LE(end + 10), 1)
  const central = end - 56
  assert.equal(zip.readUInt32LE(end + 12), 56)
  assert.equal(zip.readUInt32LE(end + 16), central)
  assert.equal(zip.readUInt16LE(end + 20), 0)

  assert.equal(zip.readUInt32LE(central), 0x02014b50)
  assert.equal(zip.readUInt16LE(central + 4), 20)
  // No entry comment, disk number, attributes or local header offset.
  assert.deepEqual(zip.subarray(central + 32, central + 46), Buffer.alloc(14))
  assert.equal(zip.toString('utf8', central + 46, end), 'index.html')

  assert.equal(zip.readUInt32LE(0), 0x04034b50)
  // The local header and central directory must agree on the CRC, sizes and flags.
  assert.deepEqual(zip.subarray(4, 30), zip.subarray(central + 6, central + 32))
  assert.equal(zip.readUInt16LE(4), 20)
  assert.equal(zip.readUInt16LE(6), 0)
  assert.equal(zip.readUInt16LE(8), 8)
  assert.equal(zip.readUInt16LE(26), 10)
  assert.equal(zip.readUInt16LE(28), 0)
  assert.equal(zip.toString('utf8', 30, 40), 'index.html')
  assert.equal(zip.readUInt32LE(18), central - 40)

  const length = zip.readUInt32LE(22)
  const page = inflateRawSync(zip.subarray(40, central), { rejectGarbageAfterEnd: true, maxOutputLength: length })
  assert.equal(page.length, length)
  assert.equal(crc32(page), zip.readUInt32LE(14))
  return page
}
