// Exercise real emitted decoders against syntax that a game build may not use.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { runInNewContext } from 'node:vm'
import { gameScript, readScript } from '../benchmark/fixtures.ts'
import { validate } from '../benchmark/validate.ts'
import { buildCLI } from '../tools/cargo.ts'

const exe = buildCLI()

const dictionary = (length: number, value: number) =>
  'const items=[' + Array.from({ length }, (_, i) => `({object${i}:${value}}).object${i}`).join(',') + ']'

const cases = {
  legacy: '<!--\nlet x=4;<!-- ignored\n --> ignored\nx-->1',
  digit: '`' + String.fromCharCode(...Array.from({ length: 47 }, (_, i) => i + 1)) + '`;let abc=true,def=true,ghi=true;abc+def+ghi',
  newline: 'let x\n/a  b/.test(x)',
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
  const html = '<body>' + gameScript
  writeFileSync(join(cwd, 'index.html'), html)

  const pack = (input: string) => {
    writeFileSync(join(cwd, 'input.js'), input)
    return readScript(html, execFileSync(exe, ['index.html', '--memory=1'], { cwd, stdio: 'pipe' }))
  }

  writeParams({ numAbbreviations: 110, wordModel: true, mixerBias: true })
  for (const [name, input] of Object.entries(cases)) validate(name, input, pack(input))

  // Successors must remember the decoded byte even without the word or quote models.
  const numbers = 'let x=1;x+=x+1;x+=x+2;x+=x+1'
  const strings = 'let s="abc";s+="abd";s+="abc";s+=s'
  for (const [name, params, input] of [
    ['byte successor', { byteSuccessor: true, lag3Pairs: true, history: 2 }, numbers],
    ['cached second byte', { history: 2, dynamicModels: 0 }, strings + ';s+="abc"'.repeat(500)],
    ['cached third byte', { lag3Pairs: true, history: 3, precision: 14, dynamicModels: 0 }, numbers],
    ['pair weights', { lag3Pairs: true, history: 2, transitionModel: true, precision: 17, pairSuccessor: true }, strings],
    ['pair successor', { pairSuccessor: true, transitionModel: true, dynamicModels: 0 }, strings],
    ['minimum rANS precision', { precision: 1, wordModel: true, pairSuccessor: true }, strings],
    // With eight columns, 2^11 points at the shared weights in row 256.
    ['mixer scratch space', { precision: 10, history: 0, sparseSelectors: [0, 1, 2, 3, 6, 7, 13, 21] }, numbers + ';x++'.repeat(256)],
    ['packed counts', { precision: 8, modelMaxCount: 63, surprise: true, byteSuccessor: true }, numbers + ';x++'.repeat(256)],
    ['wider counts', { modelMaxCount: 64, surprise: true, history: 3, classModels: true, wordModel: true }, strings + ';s+="abc"'.repeat(256)],
    ['maximum count and precision', { precision: 21, modelMaxCount: 32767, history: 31, pairSuccessor: true }, strings],
    // Without rounding, native Rust and V8 disagree on the second byte's rANS mass.
    ['probability rounding', {
      precision: 21, recipLearningRate: 314605, pairRecipLearningRate: 3042066829, sparseSelectors: [0], numAbbreviations: 0
    }, 'aa=123456789;globalThis.result=aa+42'],
    ['nested delimiters', {
      classModels: true, wordModel: true, byteSuccessor: true, pairSuccessor: true, transitionModel: true,
      lag3Pairs: true, history: 3, numAbbreviations: 0, sparseSelectors: [0, 3, 513, 1 << 30]
    }, 'let a=[{x:[1,2]}];' + 'if(a[0].x[0]){a.push({x:[a[0].x[1],"]]})("]})};'.repeat(40)],
    ['class models', { classModels: true, mixerBias: true, surprise: true }, strings]
  ] as const) {
    writeParams(params)
    validate(name, input, pack(input))
  }

  // Five columns force string selectors for single-digit lags. Mask 513
  // includes lag 10, forcing array selectors for the same predictor layouts.
  const formats = { string: [0, 1, 3, 7, 257], array: [0, 1, 3, 7, 513] }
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

  // Cycle through every property group, with both selector encodings. The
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
      validate('custom ' + format + ' ' + start, custom, pack(custom))
    }
    validate('edited ' + format, cases.literals, pack(cases.literals))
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
} finally {
  rmSync(cwd, { recursive: true, force: true })
}
