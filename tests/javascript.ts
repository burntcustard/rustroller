// Exercise real emitted decoders against syntax that the benchmark inputs may not use.
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { mock } from 'node:test'
import { runInNewContext } from 'node:vm'
import { entries } from '../benchmark/competition.ts'
import { download, sha256 } from '../benchmark/download.ts'
import { readFixture, readPage, readScript, scriptTag } from '../benchmark/fixtures.ts'
import { validate } from '../benchmark/validate.ts'
import { buildCLI, root } from '../tools/cargo.ts'

// Check that the compatibility suite covers five unique entries per year.
assert.equal(new Set(entries.map(([, , id]) => id)).size, 25)
const years = Map.groupBy(entries, ([year]) => year)
assert.equal(years.size, 5)
for (const submissions of years.values()) {
  assert.equal(submissions.length, 5)
  const ranks = submissions.map(([, rank]) => rank)
  assert(ranks.every((rank, i) => rank > (ranks[i - 1] ?? 0) && rank <= 10))
}

// Simulate rate limiting on a cold cache without contacting the fixture host.
const cacheKey = 'test-' + randomUUID()
const cached = join(root, 'target/fixtures', cacheKey)
const requests = mock.method(globalThis, 'fetch').mock
try {
  const digest = sha256('original')
  const get = (value: string) => download(cacheKey, 'data:,' + value, digest)
  const limited = async () => new Response(null, { status: 429, headers: { 'Retry-After': '0' } })
  requests.mockImplementationOnce(limited)
  assert.equal((await get('original')).toString(), 'original')
  assert.equal((await get('changed')).toString(), 'original')
  assert.equal(requests.callCount(), 2)

  writeFileSync(cached, 'corrupt')
  requests.resetCalls()
  requests.mockImplementationOnce(async () => new Response(null, { status: 404 }))
  await assert.rejects(get('original'), /HTTP 404/)
  await assert.rejects(get('changed'), /SHA-256 mismatch/)
  assert.equal(requests.callCount(), 2)
  assert.equal((await get('original')).toString(), 'original')

  rmSync(cached)
  requests.resetCalls()
  requests.mockImplementation(limited)
  await assert.rejects(get('original'), /HTTP 429/)
  assert.equal(requests.callCount(), 4)
} finally {
  requests.restore()
  rmSync(cached, { force: true })
}

const exe = buildCLI()

const dictionary = (length: number, value: number) =>
  'const items=[' + Array.from({ length }, (_, i) => `({object${i}:${value}}).object${i}`).join(',') + ']'

const cases = {
  legacy: '<!--\nlet x=4;<!-- ignored\n --> ignored\nx-->1',
  increments: 'let x=6;x++/2;x/*\n*/++x;x--/2',
  digit: '`' + String.fromCharCode(...Array.from({ length: 47 }, (_, i) => i + 1)) + '`;let abc=true,def=true,ghi=true;abc+def+ghi',
  newline: 'let x\n/a  b/.test(x)',
  division: 'var await=6;var n=await/(3/2);"import";n',
  regex: 'function f(){} /import.meta/.test("x");async function g(){await /import.meta/.test("x")}',
  parameters: 'async function outer(){function inner(await,x=await/2){return x}return inner(6)}',
  generatorParameters: 'function* outer(){function inner(yield,x=yield/2){return x}return inner(6)}',
  arrowEnd: 'async function f(){let g=()=>0\nawait /import.meta/.test("x")}',
  nestedArrows: 'function* f(){const g=()=>()=>0/*\n*/yield /import.meta/.test("x")}',
  keywordMethod: 'const o={async catch(){await /import.meta/.test("x")}}',
  methodParameters: 'async function f(){return {switch(await,x=await/2){return await/2+x}}}',
  context: 'for(let c of /a +b/.source)c;"0" in /a +b/.exec("a b");class A{#x=3;get(){return this.#x/2}}',
  literals: 'let café=1n,𝔘=café;[String.raw`☕${𝔘}\0abcd🚀\\``,/π\'/u.source,1e999]',
  overlaps: 'let asteroid="asteroid",asteroidCount=1;String.raw`asteroidCount }}} \u{1f680} asteroid`;/asteroid/.test(asteroid)',
  controls: 'const foo=`' + String.fromCharCode(0, 1, 2, 3, 4, 5, 6, 7, 8, 9) + '`;foo',
  positive: dictionary(57, 0),
  negated: dictionary(110, -1),
  large: '"' + 'a'.repeat(65_000) + '"'
}

const cwd = mkdtempSync(join(tmpdir(), 'rustroller-js-'))
try {
  const writeParams = (params: object) => writeFileSync(join(cwd, 'rustroller.json'), JSON.stringify(params))
  const html = '<body>' + scriptTag
  writeFileSync(join(cwd, 'index.html'), html)

  const pack = (input: string, memory = 1, ...flags: string[]) => {
    writeFileSync(join(cwd, 'input.js'), input)
    return readScript(html, execFileSync(exe, ['index.html', '--memory=' + memory, ...flags], { cwd, stdio: 'pipe' }))
  }

  writeParams({ numAbbreviations: 110, wordModel: true, mixerBias: true })
  for (const [name, input] of Object.entries(cases)) validate(name, input, pack(input))

  // Acorn rejects a regex immediately after yield in a generator method.
  const generator = 'const o={*switch(){yield /import.meta/}};o.switch().next().value.source'
  assert.equal(runInNewContext(pack(generator)), 'import.meta')

  // Pair ranks must expand before JavaScript sees the operators, even
  // when the same sequences also occur in strings or templates.
  const operators = 'let item={key:3},total=0;' + 'total+=item?.key??0;'.repeat(8) + 'total+"??"+`?.`'
  writeParams({ dictionaryOrder: [0, 128, 129, 1, 130, 131] })
  const mixed = pack(operators)
  validate('word and operator dictionary', operators, mixed)
  assert.equal(runInNewContext(mixed), '24???.')

  const extended = 'let n=0;' + 'n+=Math.PI===3?1:2;'.repeat(8) + 'n'
  writeParams({ dictionaryOrder: [132, 133, 134, 135] })
  const expanded = pack(extended)
  validate('extended word and operator markers', extended, expanded)
  assert.equal(runInNewContext(expanded), 16)

  // Successors must remember the decoded byte even without the word or quote models.
  const numbers = 'let x=1;x+=x+1;x+=x+2;x+=x+1'
  const strings = 'let s="abc";s+="abd";s+="abc";s+=s'
  for (const [name, params, input] of [
    ['byte successor', { byteSuccessor: true, lag3Pairs: true, history: 2 }, numbers],
    ['cached second byte', { history: 2, dynamicModels: 0 }, strings + ';s+="abc"'.repeat(500)],
    ['cached third byte', { lag3Pairs: true, history: 3, precision: 14, dynamicModels: 0 }, numbers],
    ['pair weights', { lag3Pairs: true, history: 2, transitionModel: true, precision: 17, pairSuccessor: true }, strings],
    ['pair successor', { pairSuccessor: true, transitionModel: true, dynamicModels: 0 }, strings],
    ['minimum rANS precision', { precision: 1, wordModel: true, pairSuccessor: true, surprise: true }, strings],
    // With eight columns, 2^11 points at the shared weights in row 256.
    ['mixer scratch space', { precision: 10, history: 0, sparseSelectors: [0, 1, 2, 3, 6, 7, 13, 21] }, numbers + ';x++'.repeat(256)],
    ['packed counts', { precision: 8, modelMaxCount: 63, surprise: true, byteSuccessor: true }, numbers + ';x++'.repeat(256)],
    // Wide states cannot index the 16-bit update cache in the successor table.
    ['wider counts', {
      modelMaxCount: 64, surprise: true, history: 3, classModels: true, wordModel: true, pairSuccessor: true
    }, strings + ';s+="abc"'.repeat(256)],
    ['maximum count and precision', { precision: 21, modelMaxCount: 32767, history: 31, pairSuccessor: true }, strings],
    // Without rounding, native Rust and V8 disagree on the second byte's rANS mass.
    ['probability rounding', {
      precision: 21, recipLearningRate: 314605, pairRecipLearningRate: 3042066829, sparseSelectors: [0], numAbbreviations: 0
    }, 'aa=123456789;globalThis.result=aa+42'],
    // Exercise every lag, consecutive empty histories and a lookup without named properties.
    ['all byte lags', { sparseSelectors: [0, 0, 0x7fff_ffff, 1 << 30] }, strings + ';s+="abc"'.repeat(100)],
    ['nested delimiters', {
      classModels: true, wordModel: true, byteSuccessor: true, pairSuccessor: true, transitionModel: true,
      lag3Pairs: true, history: 3, numAbbreviations: 0, sparseSelectors: [0, 3, 513, 1 << 30]
    }, 'let a=[{x:[1,2]}];' + 'if(a[0].x[0]){a.push({x:[a[0].x[1],"]]})("]})};'.repeat(40)],
    ['class models', { classModels: true, mixerBias: true, surprise: true }, strings]
  ] as const) {
    writeParams(params)
    validate(name, input, pack(input))
    validate('fast ' + name, input, pack(input, 1, '--fast-decode'))
  }

  // Sixteen 23-bit columns of 32-bit cells fill exactly 512 MiB.
  // The byte successor needs 256 more cells. Only the mapped layout
  // with a seventeenth column must also reserve an empty block.
  for (const [columns, memory, length] of [
    [16, 537, '524289<<8'], [17, 571, 17 * 2 ** 23 + 256 + 64]
  ] as const) {
    const sparseSelectors = Array.from({ length: columns - 1 }, (_, i) => i)
    writeParams({ byteSuccessor: true, modelMaxCount: 64, sparseSelectors })
    const script = pack(strings, memory)
    assert(script.includes(`new Int32Array(${length})`))
    validate('wide ' + memory, strings, script)
  }

  // Mask 257 stops at lag 9. Mask 513 includes lag 10, so the decoder
  // must read character codes for all lags in the same selector string.
  const formats = { digits: [0, 1, 3, 7, 257], extended: [0, 1, 3, 7, 513] }
  const models = ['classModels', 'byteSuccessor', 'pairSuccessor', 'wordModel']
  const words = 'let ab="ABabAB",ac="ABacAB";ab+=ac;ac+=ab;ab+=ac;({aZ9:ab}).aZ9+"09:@AZ[]_`az{}"+' +
    '"aZ9abc.ABC_0abc.abC.ABC_Az9Abc".repeat(2)'
  for (let mask = 0; mask < 2 ** models.length; mask++) {
    const enabled = models.filter((_, i) => mask & (1 << i))
    const params = Object.fromEntries(models.map(model => [model, enabled.includes(model)]))
    for (const [format, sparseSelectors] of Object.entries(formats)) {
      writeParams({ ...params, sparseSelectors })
      validate([format, ...enabled].join(' '), words, pack(words))
    }
  }

  // Cycle through every property group, with both lag lookups. The
  // first eight columns fold raw bytes to classes. Exercise each mixer
  // width, including two transitions updating the same row.
  const custom = cases.overlaps + ';' + words
  for (const [format, sparseSelectors] of Object.entries(formats)) {
    for (let start = 0; start < 30; start += 9) {
      const contextSelectors = Array.from({ length: 17 }, (_, i) => {
        const group = i < 8 ? 64 + (i + start / 9) % 9 : (i - 8 + start) % 30
        return group * 512 + [0, 1, 3, 31, 511][i % 5]
      })
      const transitionSelectors = [[], [5], [0, 0], [1, 8, 0]][start / 9]
      writeParams({
        contextSelectors, sparseSelectors: [...sparseSelectors, 2, 6, 10, 15, 25, 42, 50],
        transitionSelectors, surprise: true, dictionaryOrder: [2, 1, 8, 0], history: 3, transitionModel: true,
        classModels: true, wordModel: true, byteSuccessor: true, pairSuccessor: true, precision: 14
      })
      // Revisit the highest three-byte successor with different next
      // bytes. Exercise both indexing layouts with the same parameters.
      const input = start === 27 ? custom + ';ab+="\x7f\x7f\x7f0\x7f\x7f\x7fA"'.repeat(64) : custom
      validate('custom ' + format + ' ' + start, input, pack(input))
      validate('fast ' + format + ' ' + start, input, pack(input, 1024, '--fast-decode'))
      if (start === 27) {
        // The successor prefix fills one 22-bit column at 512 MB. Wider
        // layouts pad it to a full column, up to the signed shift limit.
        for (const [memory, length] of [
          [512, '14e7'], [1006, '14e7'], [1007, '27e7'], [1024, '27e7'],
          [2013, '27e7'], [2014, '53e7'], [2048, '53e7'], [4026, '53e7'],
          [4027, '31<<26'], [4096, '31<<26']
        ] as const) {
          for (const flags of [[], ['--fast-decode']]) {
            const compact = pack(input, memory, ...flags)
            assert(compact.includes(`new Int16Array(${length})`))
            validate(['compact', memory, format, ...flags].join(' '), input, compact)
          }
        }

        // Grow the source past the compact threshold without changing
        // the token stream or the saved compression parameters.
        const large = input.padEnd((1 << 17) + 1)
        // The 2^22 successor cells span eight columns, one column or
        // half a column. Only the last budget fits the rounded length.
        for (const [memory, length] of [
          [32, '38<<19'], [256, '31<<22'], [511, '61<<22'], [512, '256e6']
        ] as const) {
          const direct = pack(large, memory)
          assert(direct.includes(`new Int16Array(${length})`))
          validate('direct ' + memory + ' ' + format, large, direct)
        }

        // Both budgets fit 30 columns of 24-bit contexts. The default's
        // rounding leaves room for the successors and the reserved block.
        // The payload and the rest of the decoder must match.
        const tight = pack(large, 1007)
        const roomy = pack(large, 1024)
        const allocation = /new Int16Array\((\d+(?:e\d+)?)\)/
        assert.equal(Number(allocation.exec(tight)?.[1]), 30 * 2 ** 24 + 2 ** 22 + 64)
        assert.equal(Number(allocation.exec(roomy)?.[1]), 510_000_000)
        assert.equal(tight.replace(allocation, ''), roomy.replace(allocation, ''))
        validate('tight ' + format, large, tight)
        validate('roomy ' + format, large, roomy)
      }
    }
    validate('edited ' + format, cases.literals, pack(cases.literals))
  }

  // 33 columns exceed the direct layout even at 23 bits. Keep all 24
  // bits in the mapped layout, including when the source is short.
  writeParams({ pairSuccessor: true, surprise: true, sparseSelectors: Array.from({ length: 30 }, (_, i) => i) })
  for (const flags of [[], ['--fast-decode']]) {
    const mapped = pack(strings, 2048, ...flags)
    assert(mapped.includes('new Int16Array(56e7)'))
    validate(['33 mapped columns', ...flags].join(' '), strings, mapped)
  }

  // Exercise long lags, a named canvas, a lexical binding and a dynamic global lookup.
  writeParams({
    sparseSelectors: [0, 1, 513], wordModel: true, mixerBias: true, classModels: true,
    byteSuccessor: true, pairSuccessor: true, transitionModel: true, lag3Pairs: true
  })
  const page = { c: { width: 7 }, key: 'j', j: 13, u: 2, v: 3, k: 4, q: 5, L: 1, z: 7 }
  const code = pack('globalThis.answer=c.width*g;globalThis.other=globalThis[key]+u*v+k*q+L+z')
  runInNewContext('"use strict";const g=6;' + code, page)
  assert.deepEqual(page, { c: { width: 7 }, key: 'j', j: 13, u: 2, v: 3, k: 4, q: 5, L: 1, z: 7, answer: 42, other: 47 })

  for (const [input, changed] of [['String.raw`☕`', 'String.raw`\\u2615`'], ['1e999', 'null']]) {
    assert.throws(() => validate('changed', input, 'eval(' + JSON.stringify(changed) + ')'), /syntax tree/)
  }

  // Rebuilding with the best saved parameters must reproduce the exact
  // page, ZIP and score from the Optimized benchmark.
  const game = await readFixture('unicorn-mining-co')
  writeFileSync(join(cwd, 'index.html'), game.html)
  writeFileSync(join(cwd, 'input.js'), game.source)
  copyFileSync(join(root, 'benchmark', game.id, 'optimized.json'), join(cwd, 'rustroller.json'))
  const rebuild = spawnSync(exe, ['index.html', '--memory=1024', '--scores=scores.json'], { cwd })
  assert.equal(rebuild.status, 0, rebuild.stderr.toString())
  const stats = JSON.parse(rebuild.stderr.toString())
  assert.equal(stats.probes, 0)
  const packed = rebuild.stdout
  const zip = readFileSync(join(cwd, 'packed.zip'))
  assert.deepEqual(readPage(zip), packed)
  assert.equal(sha256(packed), '6dc1a4f9eb0399c3f56c0f85c5c0bb334bb08522efdd65d0da7359982a02ff54')
  assert.equal(zip.length, 11760)
  assert.equal(sha256(zip), '653d63f8d2f4e2621ee7317d38ddbd1bdba8b95917f965c079de3def8aec9f59')
  const scores = JSON.parse(readFileSync(join(cwd, 'scores.json'), 'utf8'))
  assert.deepEqual(scores.sizes, [zip.length])
  assert.deepEqual(scores.release.sizes, scores.sizes)

  const fast = execFileSync(exe, ['--fast-decode', '--memory=1024', 'index.html'], { cwd, stdio: 'pipe' })
  assert(!fast.equals(packed))
  assert.deepEqual(readPage(readFileSync(join(cwd, 'packed.zip'))), fast)
  validate('fast ' + game.id, game.source, readScript(game.html, fast))

  // The regular decoder is still available when the target leaves no room
  // for the extra bytes in the fast decoder.
  const tight = execFileSync(exe, ['index.html', '-f', String(zip.length)], { cwd, stdio: 'pipe' })
  const tightZip = readFileSync(join(cwd, 'packed.zip'))
  assert(tightZip.length <= zip.length)
  assert.deepEqual(readPage(tightZip), tight)
  validate('tight ' + game.id, game.source, readScript(game.html, tight))

  copyFileSync(join(root, 'benchmark', game.id, 'optimized-fast.json'), join(cwd, 'rustroller.json'))
  const optimizedFast = execFileSync(exe, ['index.html', '-f'], { cwd, stdio: 'pipe' })
  const optimizedFastZip = readFileSync(join(cwd, 'packed.zip'))
  assert.equal(sha256(optimizedFast), 'c94e420263c6cd43c0805baecdc06a8152546f531d2487b62723f0232e65f0c6')
  assert.equal(optimizedFastZip.length, 11904)
  assert.equal(sha256(optimizedFastZip), '709d77b60ef63a6d6cdfdbdeb23adfa7e736012efef4eac3027ef3f5fe387809')
  assert.deepEqual(readPage(optimizedFastZip), optimizedFast)
  validate('optimized fast ' + game.id, game.source, readScript(game.html, optimizedFast))
} finally {
  rmSync(cwd, { recursive: true, force: true })
}
