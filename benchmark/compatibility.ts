// Exercise one fresh -O1 ZIP per input, separately from the six chart benchmarks.
import assert from 'node:assert/strict'
import { parseArgs } from 'node:util'
import { chromium, type Browser } from 'playwright-core'
import { buildCLI } from '../tools/cargo.ts'
import { benchmarkArgs, benchmarkDecoder, freshBuild } from './build.ts'
import { competitionInput, entries } from './competition.ts'
import { readScript } from './fixtures.ts'
import { checkInteraction, checkSource } from './validate.ts'

// Capture either decoder handoff in a separate blank page. Inline event
// handlers make Rustroller install a classic script instead of using eval.
async function decode(browser: Browser, packed: string) {
  const page = await browser.newPage({ offline: true })
  try {
    await page.setContent(`<script>
      function capture(source) { performance.mark("decoded", {detail: source}) }
      document.currentScript.replaceWith = script => capture(script.text)
      performance.mark("start");
      ${packed.replace(/^eval\(/, 'capture(')}
    </script>`)
    return await page.evaluate(() => {
      const marks = performance.getEntriesByName('decoded') as PerformanceMark[]
      if (marks.length !== 1 || typeof marks[0].detail !== 'string') throw Error('Expected one decoded script')
      const ms = marks[0].startTime - performance.getEntriesByName('start')[0].startTime
      return { source: marks[0].detail as string, ms }
    })
  } finally {
    await page.close()
  }
}

const { positionals: selected, values } = parseArgs({
  args: benchmarkArgs(),
  options: { 'fast-decode': { type: 'string' }, memory: { type: 'string', short: 'm' } },
  allowPositionals: true
})
const decoder = benchmarkDecoder(values)
const flags = ['index.html', '-O1', ...decoder.flags]
const cases = selected.length ? entries.filter(([, , id]) => selected.includes(id)) : entries
if (selected.length) assert.equal(cases.length, selected.length, 'Unknown or duplicate input')
const exe = buildCLI()
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM,
  // Some pages start Web Audio before showing their menus.
  args: ['--disable-dev-shm-usage', '--disable-gpu', '--mute-audio', '--autoplay-policy=no-user-gesture-required']
})
let passed = 0
try {
  console.log('Chromium ' + browser.version() + ' offline  ' + flags.slice(1).join(' '))
  for (const entry of cases) {
    const [year, rank, id] = entry
    const name = year + ' #' + rank + ' ' + id
    try {
      const input = await competitionInput(browser, entry)
      const build = await freshBuild(exe, input, flags)
      const choice = decoder.report(build.stats)
      const decoded = await decode(browser, readScript(input.html, build.page))
      checkSource(id, input.source, decoded.source)

      await checkInteraction(browser, id, build.page)
      console.log(`PASS ${name}  ${build.output.zipBytes} bytes  build ${build.ms.toFixed(0)} ms` +
        `  decode ${decoded.ms.toFixed(0)} ms${choice}`)
      passed++
    } catch (error) {
      console.error('FAIL ' + name, error instanceof Error ? error.message : error)
      process.exitCode = 1
    }
  }
} finally {
  await browser.close()
}
console.log(`${passed}/${cases.length} passed ZIP extraction, decoded source and browser interaction checks`)
