// These checks execute locally built decoders. Use trusted inputs only.
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { constants, createContext, runInContext } from 'node:vm'
import { parse } from 'acorn'
import type { CDPSession } from 'playwright-core'
import { readFixture, readScript } from './fixtures.ts'

export type Output = { zipBytes: number, zipHash: string, htmlHash: string, contextBytes: number }

export type Results = Record<string, Output & { ms: number }>

export function loadSnapshot(path: string, config: { inputs: string[][] }): Results {
  assert(existsSync(path), 'No local snapshot at ' + path)
  const saved = JSON.parse(readFileSync(path, 'utf8'))
  assert.deepEqual(saved.config, config, 'Use the same machine, inputs and benchmark options as ' + path)

  for (const [game] of config.inputs) {
    const row = saved.results?.[game]
    assert(row && Number.isFinite(row.ms) && row.ms > 0 &&
      Number.isSafeInteger(row.zipBytes) && row.zipBytes > 0 &&
      Number.isSafeInteger(row.contextBytes) && row.contextBytes > 0 &&
      /^[a-f0-9]{64}$/.test(row.zipHash) && /^[a-f0-9]{64}$/.test(row.htmlHash), 'Invalid snapshot entry for ' + game)
  }
  return saved.results
}

// Tags can inspect a template's raw spelling. Ordinary strings only expose their value.
function normalized(text: string) {
  const tagged = new Set<object>()
  return JSON.stringify(parse(text, { ecmaVersion: 'latest' }), function (key, value) {
    if (value?.type === 'TaggedTemplateExpression') {
      for (const part of value.quasi.quasis) tagged.add(part.value)
    }
    if (key === 'start' || key === 'end' || (key === 'raw' && !this.regex && !tagged.has(this))) return
    if (typeof value === 'bigint' || (typeof value === 'number' && !Number.isFinite(value))) {
      return { [typeof value]: String(value) }
    }
    return value
  })
}

export function validate(game: string, source: string, packed: string) {
  // Capture the unpacked source before the game runs.
  const calls: unknown[] = []
  const context = createContext(constants.DONT_CONTEXTIFY)
  context.TextDecoder = TextDecoder
  context.eval = (code: unknown) => { calls.push(code) }
  runInContext(packed, context, { filename: game, timeout: 60_000 })

  assert.ok(calls.length === 1 && typeof calls[0] === 'string', game + ' expected one eval string')
  assert.ok(normalized(calls[0]) === normalized(source), game + ' decoded syntax tree differs')
}

export function median(times: number[]) {
  const sorted = times.toSorted((a, b) => a - b)
  return (sorted[Math.floor((sorted.length - 1) / 2)] + sorted[Math.floor(sorted.length / 2)]) / 2
}

export function mean(values: number[]) {
  return values.reduce((sum, value) => sum + value, 0) / values.length
}

// Time a separate copy so the interaction checks still exercise the exact ZIP.
// Keep eval direct and return its argument unchanged after recording the time.
function instrument(game: string, page: Buffer) {
  const code = readScript(readFixture(game).html, page)
  assert.ok(code.startsWith('eval(') && code.endsWith(')'))
  return page.toString().replace(code, () =>
    'performance.mark("decode");eval((s=>(performance.mark("game"),s))' + code.slice(4) + ')')
}

// Only one page is open. Include the game and browser overhead in the
// renderer's resident high-water mark, separate from the exact context bytes.
async function rendererPeak(session: CDPSession) {
  const { processInfo } = await session.send('SystemInfo.getProcessInfo')
  let peak = 0
  for (const { type, id } of processInfo) {
    if (type !== 'renderer') continue
    try {
      const status = readFileSync(`/proc/${id}/status`, 'utf8')
      const match = /^VmHWM:\s+(\d+) kB/m.exec(status)
      if (match) peak = Math.max(peak, Number(match[1]) * 1024 / 1_000_000)
    } catch {
      // A renderer may exit or procfs may be unavailable.
    }
  }
  return peak
}

export async function checkBrowser(pages: Map<string, Buffer>, interactive: Buffer, runs: number) {
  const { chromium } = await import('playwright-core')
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    args: ['--disable-dev-shm-usage', '--disable-gpu']
  })

  try {
    const example = await browser.newPage({ offline: true })
    await example.setContent(interactive.toString())
    const button = example.locator('button')
    await button.click({ timeout: 5000 })
    assert.equal(await button.textContent(), 'ready', 'Deferred script or inline handler failed')
    await example.close()

    const open = async (body: Buffer | string) => {
      const page = await browser.newPage({ viewport: { width: 960, height: 600 }, offline: true })
      page.setDefaultTimeout(10_000)
      const errors: string[] = []
      page.on('pageerror', error => errors.push(error.message))
      if (typeof body === 'string') {
        // Start counting frames at load, before the driver regains control.
        await page.addInitScript(() => {
          addEventListener('load', () => requestAnimationFrame(() =>
            requestAnimationFrame(() => performance.mark('frame'))), { once: true })
        })
      }
      // Serve from memory with an origin so games can use localStorage.
      const url = 'https://rustroller.test/'
      await page.route(url, route => route.fulfill({ body, contentType: 'text/html; charset=utf-8' }))
      await page.goto(url, { timeout: 60_000 })
      return { page, errors }
    }

    for (const [game, body] of pages) {
      const { page, errors } = await open(body)
      try {
        // The WebGL games expose their state through the menu and health bar.
        if (game === 'dante') {
          const play = page.getByText('Play', { exact: true })
          await play.click()
          await play.waitFor({ state: 'hidden' })
          await page.keyboard.press('Escape')
          await play.waitFor()
        } else if (game === '13th-floor') {
          await page.getByText('Click to Start', { exact: true }).click()
          await page.locator('#tmpl').getByText('♥').waitFor({ timeout: 20_000 })
        } else {
          await page.waitForFunction(() => document.querySelector('svg path') ||
            [...document.querySelectorAll('canvas')].some(canvas => {
              const { width, height } = canvas
              return width && height && canvas.getContext('2d')?.getImageData(0, 0, width, height).data.some(v => v)
            }), null, { polling: 100 })
        }

        if (game === 'spectral-horn') {
          await page.getByRole('button', { name: /PLAY/ }).click()
          await page.locator('select').selectOption('1')
          assert.equal(await page.locator('footer b').textContent(), '2. Prismatic Party')
        }
      } catch (error) {
        errors.push(String(error))
      } finally {
        await page.close()
      }
      assert.ok(!errors.length, game + ' browser startup failed\n' + errors.join('\n'))
    }

    const session = process.platform === 'linux' ? await browser.newBrowserCDPSession() : undefined
    const cases = Array.from(pages, ([game, html]) => ({
      game, body: instrument(game, html), decode: [] as number[], paint: [] as number[],
      frame: [] as number[], peaks: [] as number[]
    }))
    for (let run = 0; run < runs; run++) {
      for (let i = 0; i < cases.length; i++) {
        const test = cases[(run + i) % cases.length]
        const { page, errors } = await open(test.body)
        const frame = await page.waitForFunction(() => performance.getEntriesByName('frame')[0]?.startTime)
        test.frame.push(await frame.jsonValue())
        test.decode.push(await page.evaluate(() => {
          const start = performance.getEntriesByName('decode')[0].startTime
          const end = performance.getEntriesByName('game')[0].startTime
          return end - start
        }))
        if (session) {
          const peak = await rendererPeak(session)
          if (peak) test.peaks.push(peak)
        }
        // Chromium can publish the paint timestamp after the frame callback.
        const paint = await page.waitForFunction(() =>
          performance.getEntriesByName('first-contentful-paint')[0]?.startTime)
        test.paint.push(await paint.jsonValue())
        await page.close()
        assert.ok(!errors.length, test.game + ' timed startup failed\n' + errors.join('\n'))
      }
    }
    const rows = cases.map(({ game, decode, paint, frame, peaks }) => ({
      game, decode: median(decode), paint: median(paint), frame: median(frame),
      peak: peaks.length === runs ? median(peaks) : undefined
    }))
    if (rows.length > 1) {
      const peaks = rows.flatMap(row => row.peak ?? [])
      rows.push({
        game: 'Mean per game', decode: mean(rows.map(row => row.decode)), paint: mean(rows.map(row => row.paint)),
        frame: mean(rows.map(row => row.frame)), peak: peaks.length === rows.length ? mean(peaks) : undefined
      })
    }
    console.log('Chromium ' + browser.version() + ' startup medians')
    console.table(rows.map(({ game, decode, paint, frame, peak }) => ({
      game, 'decode ms': Math.round(decode), 'first contentful paint ms': Math.round(paint),
      'second frame after load ms': Math.round(frame),
      ...(peak !== undefined && { 'peak renderer MB': Math.round(peak) })
    })))
  } finally {
    await browser.close()
  }
}
