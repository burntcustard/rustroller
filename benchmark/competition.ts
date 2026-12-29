import assert from 'node:assert/strict'
import type { Browser } from 'playwright-core'
import { download } from './download.ts'
import { readFixture, scriptReference } from './fixtures.ts'

// Overall standings and license review are in the benchmark guide. Four entries
// already have a pinned pre-packing build in the chart set.
type Entry = [year: number, rank: number, id: string, htmlHash?: string, images?: Record<string, string>]

export const entries: Entry[] = [
  [2022, 1, 'dante'],
  [2022, 3, 'norman-the-necromancer', '8090d4c70fa11beb91486c8b9f2ec02c7bff0b669179414035b2e2069b8b7589', {
    './sprites.png': 'fdca34f1ee9575ac6bd1dbf894a3eeffa0ec40c0ebf3ee31dc03b764a1290dc9'
  }],
  [2022, 4, 'soul-jumper', '5259e186ec70234cc8bbf002cbd8b40f4bdbd7a4cef37c2d28ae49ae9c2f81ec', {
    'atlas.png': 'c7b67e2b9f37a83697724be945c8df2b871fd6ecc6a6d0fa3412a468af4a183d'
  }],
  [2022, 5, 'the-neatness', '22315c28efc277f36c546ae048b78ad0abf430ebd00378f7b2ebfe28e496c92e'],
  [2022, 6, 'charon-jr', '500a134eb3eb8019ec14646678a90ad77ac4004a2cab46f5a5c54f3806f9cdfa'],
  [2023, 2, 'merlin-vs-alfonso', '395cc0b7ef71f6f718ac915d8fc48c69b48dfd629c59bf61a28d0605a2f48297'],
  [2023, 3, 'casual-crusade', 'e1c346e3f8970695d94ad3b2b9c98e9d0cc102245e4818e4be22932b2a99bcf8'],
  [2023, 4, 'tiny-yurts'],
  [2023, 5, 'upyri', 'dfe264f779d3faa3316241e2d2357d9bef02f7b5d49c8062a964f7413482f0a4'],
  [2023, 6, 'castle-escape-2023', 'd5c125ac410f06085f5b795257f2caf12002659424d80dd5bb56633570bd094e'],
  [2024, 1, '13th-floor'],
  [2024, 2, 'coup-ahoo', 'f2e60d3804d4f02b56511b97ffce508d4f247ee62799066496c38082b402a4a0'],
  [2024, 3, 'ghosted', '386656aa19153b4fec7ae84f04c1dbbe99d0a2924d90f00185c1bfce0f59465e', {
    'f.png': '17fd846e88ee24c0f1cede997c00edd63b733ce0d9bbaab0804994e16bdd447c',
    'g.png': '5b1bc80fc981f106946e3de2b90eacf1a81e97465d5f588382a18d0b2027046a'
  }],
  [2024, 4, '13-steps-to-escape', '063f81f9e5baefe81497a77da17a1ed5bfe34db036b0126d81f0d1034693b68b'],
  [2024, 5, 'the-way-of-the-dodo', 'd0f6065cd785b47d3eece18e42484fd662bde8386c42228d0154c2464071be0a', {
    'tiles.png': 'ffdbc26c5b07fa9966ce80b80c8dcb0f7bd77378bccb960923e92bf1c51b7617'
  }],
  [2025, 2, 'cat-survivors', 'd707e232d010487a49bec02e1d4de5c236ab42edceb03e8718624fff6d46ca75'],
  [2025, 3, 'witchcat', 'a82cf696dc519b07201f95abcc78349ca60bbfaaaa9ff96ef364fc0d2f3e8afa'],
  [2025, 6, 'catculus', '957721938d35b85af4c637ad53e339651c03ee909895d650bba206ed5c145fc0'],
  [2025, 7, 'non-mewtonian-cat', 'a3e1cb133cb154608311f1d90187dc499e626cd3e9ef8424e6654626d9cd3962'],
  [2025, 8, 'whiskers-witch-adventure', '2ba1c9436f1441bf90511300564031af92658e802db3d742d9f3b74012c71dae'],
  [2026, 1, 'spectral-horn'],
  [2026, 2, 'panzercorn', '1e5022065f6036f51d04875eff58b721de3c4c0878bf85e7a3d839db9061f196'],
  [2026, 3, 'huecorn', '5f0d0894ec34561e39ee7dcde19356b49ee13e4d1ff51dd38e5665e85fadb5bc'],
  [2026, 4, 'gjallarhorn', '89a3d06946bb2f746d56254feca3151712455a59da915eae390116f20f34864a', {
    'sprites.png': '04caf0081291685cab0f7a9f6f02b476a19ea15918e4cc79b2d1ac12633cbb47'
  }],
  [2026, 5, 'prismhoof', 'c895b0d492bec84e34c5b65cf5de184c01d01ea09af8184625bb8885047b5c45']
]

// Run just the submission's existing decoder in offline Chromium. This avoids
// measuring Rustroller on an already packed payload or running downloaded scripts in Node.
async function unpackRoadroller(browser: Browser, source: string) {
  assert(source.startsWith('eval(') && source.endsWith(')'))
  const page = await browser.newPage({ offline: true })
  try {
    const decoded = await page.evaluate<string>(source.slice(4))
    assert(typeof decoded === 'string' && decoded.length > source.length)
    return decoded
  } finally {
    await page.close()
  }
}

export async function competitionInput(browser: Browser, entry: Entry) {
  const [, , id, htmlHash, images] = entry
  if (!htmlHash) return readFixture(id)

  const get = (file: string, hash: string) =>
    download(id + '/' + file, 'https://play.js13kgames.com/' + id + '/' + file, hash)
  const original = (await get('index.html', htmlHash)).toString()
  const match = /^(.*?<script\b[^>]*)>(.*?)<\/script>(.*)$/is.exec(original)
  assert(match, id + ' expected an inline script')
  let html = match[1] + scriptReference + match[3]
  let source = match[2]
  for (const [path, hash] of Object.entries(images ?? {})) {
    const png = await get(path.replace(/^\.\//, ''), hash)
    assert(source.includes('"' + path + '"'))
    source = source.replace('"' + path + '"', '"data:image/png;base64,' + png.toString('base64') + '"')
  }

  // Use the browser's fallback fonts instead of requesting two remote fonts.
  if (id === 'castle-escape-2023') html = html.replace(/@font-face\{[^}]*\}/g, '')
  if (id === 'panzercorn') source = await unpackRoadroller(browser, source)
  if (id === 'gjallarhorn') {
    // Omit the external MIDI fetch and its click-to-play loop. Keep the
    // module's top-level awaits inside an async function for direct eval.
    source = source.replace(/await fetch\("ragnarok\.mid"\).*?(?=,z=0)/, '[]')
      .replace(/addEventListener\("click",function .*?\},\{once:!0\}\);/, '')
    assert(!source.includes('ragnarok.mid'))
    source = '(async()=>{' + source + '})()'
  }
  return { id, title: id, source, html }
}
