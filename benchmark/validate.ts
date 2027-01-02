// These checks execute locally built decoders. Use trusted inputs only.
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { constants, createContext, runInContext } from 'node:vm'
import { parse } from 'acorn'
import type { Browser, CDPSession } from 'playwright-core'
import { readScript } from './fixtures.ts'
import { interact } from './interactions.ts'

export type Output = { zipBytes: number, zipHash: string, htmlHash: string, tableBytes: number }

export type Results = Record<string, Output & { ms: number }>

export function loadSnapshot(path: string, config: { inputs: string[][] }): Results {
  assert(existsSync(path), 'No local snapshot at ' + path)
  const saved = JSON.parse(readFileSync(path, 'utf8'))
  assert.deepEqual(saved.config, config, 'Use the same machine, inputs and benchmark options as ' + path)

  for (const [id] of config.inputs) {
    const row = saved.results?.[id]
    assert(row?.tableBytes !== undefined, 'Missing tableBytes for ' + id + ' in ' + path +
      '. Regenerate the snapshot with --save under a fresh name.')
    assert(row && Number.isFinite(row.ms) && row.ms > 0 &&
      Number.isSafeInteger(row.zipBytes) && row.zipBytes > 0 &&
      Number.isSafeInteger(row.tableBytes) && row.tableBytes > 0 &&
      /^[a-f0-9]{64}$/.test(row.zipHash) && /^[a-f0-9]{64}$/.test(row.htmlHash), 'Invalid snapshot entry for ' + id)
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

export function validate(id: string, source: string, packed: string) {
  // Capture the unpacked source before the script runs.
  const calls: unknown[] = []
  const context = createContext(constants.DONT_CONTEXTIFY)
  context.TextDecoder = TextDecoder
  context.eval = (code: unknown) => { calls.push(code) }
  runInContext(packed, context, { filename: id, timeout: 60_000 })

  assert.ok(calls.length === 1 && typeof calls[0] === 'string', id + ' expected one eval string')
  checkSource(id, source, calls[0])
}

export function checkSource(id: string, source: string, decoded: string) {
  assert.ok(normalized(decoded) === normalized(source), id + ' decoded syntax tree differs')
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
function instrument(html: string, page: Buffer) {
  const code = readScript(html, page)
  assert.ok(code.startsWith('eval(') && code.endsWith(')'))
  return page.toString().replace(code, () =>
    'performance.mark("decode");eval((s=>(performance.mark("decoded"),s))' + code.slice(4) + ')')
}

// Only one page is open. Include the page and browser overhead in the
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

async function openPage(browser: Browser, body: Buffer | string) {
  const page = await browser.newPage({ viewport: { width: 960, height: 600 }, offline: true })
  page.setDefaultTimeout(10_000)
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  page.on('requestfailed', request => {
    if (/^https?:/.test(request.url())) errors.push('Missing offline resource ' + request.url())
  })
  if (typeof body === 'string') {
    // Start counting frames at load, before the driver regains control.
    await page.addInitScript(() => {
      addEventListener('load', () => requestAnimationFrame(() =>
        requestAnimationFrame(() => performance.mark('frame'))), { once: true })
    })
  }
  // Serve from memory with an origin so pages can use localStorage.
  const url = 'https://rustroller.test/'
  await page.route(url, route => route.fulfill({ body, contentType: 'text/html; charset=utf-8' }))
  try {
    await page.goto(url, { timeout: 60_000 })
  } catch (error) {
    await page.close()
    throw error
  }
  return { page, errors }
}

export async function checkInteraction(browser: Browser, id: string, body: Buffer) {
  const { page, errors } = await openPage(browser, body)
  try {
    await interact(id, page)
  } catch (error) {
    errors.push(String(error))
  } finally {
    await page.close()
  }
  assert.ok(!errors.length, id + ' browser check failed\n' + errors.join('\n'))
}

export async function checkBrowser(pages: Map<string, { html: string, page: Buffer }>, interactive: Buffer, runs: number) {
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

    for (const [id, { page }] of pages) await checkInteraction(browser, id, page)

    const session = process.platform === 'linux' ? await browser.newBrowserCDPSession() : undefined
    const cases = Array.from(pages, ([id, { html, page }]) => ({
      id, body: instrument(html, page), decode: [] as number[], paint: [] as number[],
      frame: [] as number[], peaks: [] as number[]
    }))
    for (let run = 0; run < runs; run++) {
      for (let i = 0; i < cases.length; i++) {
        const test = cases[(run + i) % cases.length]
        const { page, errors } = await openPage(browser, test.body)
        const frame = await page.waitForFunction(() => performance.getEntriesByName('frame')[0]?.startTime)
        test.frame.push(await frame.jsonValue())
        test.decode.push(await page.evaluate(() => {
          const start = performance.getEntriesByName('decode')[0].startTime
          const end = performance.getEntriesByName('decoded')[0].startTime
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
        assert.ok(!errors.length, test.id + ' timed startup failed\n' + errors.join('\n'))
      }
    }
    const rows = cases.map(({ id, decode, paint, frame, peaks }) => ({
      id, decode: median(decode), paint: median(paint), frame: median(frame),
      peak: peaks.length === runs ? median(peaks) : undefined
    }))
    if (rows.length > 1) {
      const peaks = rows.flatMap(row => row.peak ?? [])
      rows.push({
        id: 'Mean per input', decode: mean(rows.map(row => row.decode)), paint: mean(rows.map(row => row.paint)),
        frame: mean(rows.map(row => row.frame)), peak: peaks.length === rows.length ? mean(peaks) : undefined
      })
    }
    console.log('Chromium ' + browser.version() + ' startup medians')
    console.table(rows.map(({ id, decode, paint, frame, peak }) => ({
      input: id, 'decode ms': Math.round(decode), 'first contentful paint ms': Math.round(paint),
      'second frame after load ms': Math.round(frame),
      ...(peak !== undefined && { 'peak renderer MB': Math.round(peak) })
    })))
    return rows.slice(0, pages.size)
  } finally {
    await browser.close()
  }
}
