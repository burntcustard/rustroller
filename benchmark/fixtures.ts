import assert from 'node:assert/strict'
import { crc32, inflateRawSync } from 'node:zlib'
import { download, sha256 } from './download.ts'

// These are the exact pre-packing builds used for the charts, including the
// adaptations described in the benchmark guide. Keep their input hashes stable.
const revision = '08e2b930ff3671f77988a6bd963823c31f6d0eba'
const fixtures: Record<string, { title: string, js: string, html: string, license?: string }> = {
  'unicorn-mining-co': {
    title: 'Unicorn Mining Co',
    js: '58afd65ec6c787690206500bb2818770d8514b566e5bf7fc12885aa1240d572f',
    html: '1523f33fd5ab02155f011129e9b5b5a6d4e3c4195915fb313b37b1ffba68b5b7'
  },
  'tiny-yurts': {
    title: 'Tiny Yurts',
    js: 'f88a7979e684836afe80b8580a2a5304e72e04c9cb3cb1f54d876f30033592e1',
    html: '8739bdcbf0c2e8ed52b0a61ac909aa9257672e41090fec32344f15c7099cf0f1'
  },
  dioretsa: {
    title: '20461 Dioretsa',
    js: 'acee522876feff4b71ee6607702fb8356269823176d58e344150bee501b9811e',
    html: '56db3fec0aa9f07b5aa4062a38efa3420bc307b0023c2983ca7ced3804b24c94'
  },
  dante: {
    title: 'Dante',
    js: 'e54c4d735b84353e270f06321e084d405ddff8dd2d690f0b50922fb524792c42',
    html: '699abc858492b072a2a3a13fe5373745fd928dedb9040e5c395253372dfb54b5',
    license: 'bdb1af348142b0e47a484005ae3c49a916d2f7c54d28cfe0751a763fcff9532d'
  },
  '13th-floor': {
    title: '13th Floor',
    js: '24353bf3459cb7df510a5ddf8ee246443f8ae469c66a69719f8f6747b6e67f14',
    html: '3e56ac56c294407ef07e33168b383f5673e6d984b13decdb72df13167dc01f39',
    license: 'c8f06f360fe0cb57a1d21240dd8c09b725dadb9ae4f088a31e205bd3cde6cc79'
  },
  'spectral-horn': {
    title: 'Spectral Horn',
    js: 'd0800f2ccfa92f4b37bcfa2ae0767b5bda776c5d1d552ce127b185f5e7ea6c21',
    html: '3e56ac56c294407ef07e33168b383f5673e6d984b13decdb72df13167dc01f39',
    license: 'e67c2ed80839d3b7dcf50ebb0da7907240b5a9a063906aaf2845e68fe3442de4'
  }
}

export const benchmarkIds = Object.keys(fixtures)
export const scriptReference = ' src="input.js"></script>'
export const scriptTag = '<script' + scriptReference

export async function readFixture(id: string) {
  assert.ok(benchmarkIds.includes(id), 'Unknown input: ' + id)

  const fixture = fixtures[id]
  const base = `https://raw.githubusercontent.com/burntcustard/rustroller/${revision}/benchmark/${id}/`
  const read = async (file: string, digest: string) => (await download(id + '/' + file, base + file, digest)).toString()
  const [source, html] = await Promise.all([
    read('input.js', fixture.js),
    read('index.html', fixture.html),
    fixture.license && read('LICENSE', fixture.license)
  ])
  return { id, title: fixture.title, source, html, hash: sha256(JSON.stringify([source, html])) }
}

// Only the external script reference and its body may change. Preserve
// attributes such as type="module" from the competition entries.
export function readScript(html: string, page: Buffer) {
  const parts = html.split(scriptReference)
  assert.equal(parts.length, 2, 'Expected one input.js reference')
  assert.match(parts[0], /<script\b[^>]*$/i)

  const prefix = parts[0] + '>'
  const suffix = '</script>' + parts[1]
  const output = page.toString()
  assert(output.startsWith(prefix) && output.endsWith(suffix), 'HTML outside the script changed')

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
