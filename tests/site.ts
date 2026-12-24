import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright-core'
import { readPage } from '../benchmark/fixtures.ts'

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
  const output = page.locator('#output')
  const pack = page.locator('#pack')
  const download = page.locator('#download')
  await input.fill('<script src="game.js"></script>')
  await pack.click()
  await page.locator('#error').filter({ hasText: /inline|src/i }).waitFor()

  const html = '<button onclick="this.textContent=answer">Go</button><script>const answer="🚀"</script>'
  await input.fill(html)
  await page.locator('details:has(#memory) > summary').click()
  await page.locator('#memory').fill('16')
  await pack.click()
  await page.locator('#download[href]').waitFor()
  const pending = page.waitForEvent('download')
  await download.click()
  const zip = await pending
  assert.equal(zip.suggestedFilename(), 'game.zip')
  const packed = readPage(readFileSync(await zip.path())).toString()
  assert.equal(await output.inputValue(), packed)
  assert.notEqual(packed, html)

  const game = await browser.newPage({ offline: true })
  await game.setContent(packed)
  const button = game.locator('button')
  await button.click()
  assert.equal(await button.textContent(), '🚀')

  await page.locator('#reuse').click()
  const settings = page.locator('#settings')
  assert.equal(JSON.parse(await settings.inputValue()).maxMemoryMB, 16)
  await pack.click()
  await page.locator('#download[href]').waitFor()
  assert.equal(await output.inputValue(), packed)

  await input.fill(html + ' ')
  assert.equal(await output.inputValue(), '')
  assert.equal(await download.getAttribute('href'), null)
  await settings.fill('null')
  await pack.click()
  await page.locator('#error').filter({ hasText: 'rustroller.json' }).waitFor()
  await page.locator('#clear').click()
  assert.equal(await settings.inputValue(), '')
  await pack.click()
  await pack.filter({ hasText: /cancel/i }).click()
  assert.equal(await input.isEditable(), true)
  assert.equal(await download.getAttribute('href'), null)
} finally {
  await browser.close()
}
