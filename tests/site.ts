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
  const fastDecode = page.getByRole('checkbox', { name: 'Fast decode' })
  const zipLimit = page.getByLabel('ZIP target (bytes)')
  const status = page.locator('#status')
  const params = page.getByLabel('Compression parameters')
  const pack = page.locator('#pack')
  const download = page.locator('#download')
  const version = 'v' + metadata().crate.version
  assert.equal(await page.locator('#version').innerText(), version)

  async function dropHtml(text: string) {
    const buffer = Buffer.from(text)
    await input.drop({ files: { name: 'index.html', mimeType: 'text/html', buffer } })
    await page.waitForFunction(expected => document.querySelector<HTMLTextAreaElement>('#input')!.value === expected, text)
    assert.equal(await page.locator('#input-size').innerText(), buffer.length + ' bytes')
  }

  async function packAndDownload() {
    await pack.click()
    const pending = page.waitForEvent('download')
    await page.locator('#download[href]').click()
    const zip = await pending
    assert.equal(zip.suggestedFilename(), 'packed.zip')
    return readFileSync(await zip.path())
  }

  await input.fill('<script src="game.js"></script>')
  await pack.click()
  await page.locator('#error').filter({ hasText: /inline|src/i }).waitFor()

  const html = '<button onclick="this.textContent=answer">Go</button><script>const answer="🚀"</script>'
  await input.fill(html)
  for (const value of ['31', '2049']) {
    await memory.fill(value)
    assert.equal(await memory.evaluate((field: HTMLInputElement) => field.checkValidity()), false)
  }
  await memory.fill('32')
  assert.equal(await fastDecode.isChecked(), false)
  assert.equal(await zipLimit.isVisible(), false)
  const zip = await packAndDownload()
  assert.match(await status.innerText(), /Regular decoder, 32 MiB target/)
  const game = await browser.newPage({ offline: true })

  async function checkButton(bytes: Buffer) {
    await game.goto('about:blank')
    await game.setContent(readPage(bytes).toString())
    const button = game.locator('button')
    await button.click()
    assert.equal(await button.textContent(), '🚀')
  }

  await checkButton(zip)
  const generated = await params.inputValue()
  assert.ok(generated)
  await memory.fill('')
  const defaultZip = await packAndDownload()
  assert.notDeepEqual(defaultZip, zip)
  assert.equal(await params.inputValue(), generated)
  await fastDecode.check()
  assert.equal(await memory.getAttribute('placeholder'), 'Auto')
  assert.equal(await zipLimit.getAttribute('placeholder'), '13312')
  assert.equal(await download.getAttribute('href'), null)
  const fastZip = await packAndDownload()
  assert.match(await status.innerText(), /Fast decoder, 32 MiB target/)
  assert.notDeepEqual(fastZip, defaultZip)
  await checkButton(fastZip)
  assert.equal(await params.inputValue(), generated)
  await memory.fill('32')
  assert.equal(await zipLimit.getAttribute('placeholder'), 'None')
  assert.deepEqual(await packAndDownload(), fastZip)
  await memory.fill('256')
  const fixedZip = await packAndDownload()
  assert.notDeepEqual(fixedZip, fastZip)
  await zipLimit.fill(String(fixedZip.length - 1))
  assert.equal(await download.getAttribute('href'), null)
  assert.deepEqual(await packAndDownload(), fixedZip)
  assert.match(await status.innerText(), /Fast decoder, 256 MiB target/)
  assert.match(await status.innerText(), /1 byte over the ZIP target/)
  await fastDecode.uncheck()
  assert.equal(await zipLimit.isVisible(), false)
  assert.equal(await memory.getAttribute('placeholder'), '512')
  assert.equal(await memory.inputValue(), '256')
  await memory.fill('')
  assert.deepEqual(await packAndDownload(), defaultZip)
  assert.doesNotMatch(await status.innerText(), /over the ZIP target/)
  await memory.fill('32')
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
  assert.equal(await download.getAttribute('href'), null)

  // A one-ULP difference in atanh used to corrupt this script in Chromium.
  await input.fill('<script>AA=123456789;document.title=AA+42</script>')
  await params.fill(JSON.stringify({
    precision: 21, recipLearningRate: 34, pairRecipLearningRate: 97287, modelRecipBaseCount: 10,
    lag3Pairs: true, sparseSelectors: Array.from({ length: 22 }, (_, i) => 2 * i), numAbbreviations: 0
  }))
  await game.setContent(readPage(await packAndDownload()).toString())
  assert.equal(await game.title(), '123456831')

  // Opening the source file directly uses the local worker bundle.
  await page.goto(pathToFileURL(join(import.meta.dirname, '../site/index.html')).href)
  await dropHtml(html)
  await memory.fill('32')
  assert.deepEqual(await packAndDownload(), zip)
  assert.equal(await page.locator('#version').innerText(), version)
} finally {
  await browser.close()
}
