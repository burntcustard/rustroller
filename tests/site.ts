import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { chromium } from 'playwright-core'
import { readPage } from '../benchmark/fixtures.ts'
import { metadata } from '../tools/cargo.ts'

const browser = await chromium.launch({ executablePath: process.env.CHROMIUM })
try {
  // Serve only the Pages artifact, at the same subpath as the live site.
  const site = 'https://rustroller.test/rustroller/'
  const page = await browser.newPage({ offline: true })
  await page.route(site + '**', route => {
    const file = new URL(route.request().url()).pathname.slice('/rustroller/'.length)
    return route.fulfill({ path: join(import.meta.dirname, '../target/site', file || 'index.html') })
  })
  await page.goto(site)

  const input = page.locator('#input')
  const memory = page.locator('#memory')
  const params = page.getByLabel('Compression parameters')
  const pack = page.locator('#pack')
  const download = page.locator('#download')
  const version = 'v' + metadata().crate.version
  assert.equal(await page.locator('h1 + #version').innerText(), version)
  assert.ok(await memory.isVisible())
  assert.ok(await params.isVisible())

  const bottom = (element: Element) => element.getBoundingClientRect().bottom
  assert.equal(await input.evaluate(bottom), await params.evaluate(bottom))

  async function dropHtml(text: string) {
    const buffer = Buffer.from(text)
    await input.drop({ files: { name: 'index.html', mimeType: 'text/html', buffer } })
    await page.waitForFunction(expected => document.querySelector<HTMLTextAreaElement>('#input')!.value === expected, text)
    assert.equal(await page.locator('#input-size').innerText(), buffer.length + ' bytes')
  }

  async function packAndDownload() {
    await pack.click()
    await page.locator('#download[href]').waitFor()
    const pending = page.waitForEvent('download')
    await download.click()
    const zip = await pending
    assert.equal(zip.suggestedFilename(), 'packed.zip')
    return readFileSync(await zip.path())
  }

  await input.fill('<script src="game.js"></script>')
  await pack.click()
  await page.locator('#error').filter({ hasText: /inline|src/i }).waitFor()

  const html = '<button onclick="this.textContent=answer">Go</button><script>const answer="🚀"</script>'
  await input.fill(html)
  await memory.fill('16')
  const zip = await packAndDownload()
  const packed = readPage(zip).toString()
  assert.notEqual(packed, html)

  const game = await browser.newPage({ offline: true })
  await game.setContent(packed)
  const button = game.locator('button')
  await button.click()
  assert.equal(await button.textContent(), '🚀')

  const generated = await params.inputValue()
  const parsed = JSON.parse(generated)
  assert.equal(generated, JSON.stringify(parsed, null, 2))
  assert.ok(!Object.keys(parsed).some(key => /memory/i.test(key)))
  assert.ok(!('contextBits' in parsed))
  assert.equal(await memory.inputValue(), '16')
  assert.deepEqual(await packAndDownload(), zip)
  await memory.fill('')
  const defaultZip = await packAndDownload()
  assert.notDeepEqual(defaultZip, zip)
  assert.equal(await params.inputValue(), generated)
  assert.deepEqual(await packAndDownload(), defaultZip)
  await memory.fill('16')
  assert.deepEqual(await packAndDownload(), zip)

  await dropHtml('<!doctype html>\n' + html + '\n')
  assert.equal(await download.getAttribute('href'), null)
  await params.fill('null')
  await pack.click()
  await page.locator('#error').filter({ hasText: 'rustroller.json' }).waitFor()
  assert.equal(await params.inputValue(), 'null')
  await page.getByRole('button', { name: 'Use previous', exact: true }).click()
  assert.equal(await params.inputValue(), generated)
  await page.getByRole('button', { name: 'Clear', exact: true }).click()
  assert.equal(await params.inputValue(), '')
  await pack.click()
  await pack.filter({ hasText: /cancel/i }).click()
  assert.equal(await params.inputValue(), '')
  assert.equal(await input.isEditable(), true)
  assert.equal(await download.getAttribute('href'), null)

  // Opening the source file directly uses the local worker bundle.
  await page.goto(pathToFileURL(join(import.meta.dirname, '../site/index.html')).href)
  await dropHtml(html)
  await memory.fill('16')
  assert.deepEqual(await packAndDownload(), zip)
  assert.equal(await page.locator('h1 + #version').innerText(), version)
} finally {
  await browser.close()
}
