// Exercise real emitted decoders against syntax that a game build may not use.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { runInNewContext } from 'node:vm'
import { gameScript, readPage, readScript } from '../benchmark/fixtures.ts'
import { validate } from '../benchmark/validate.ts'
import { buildCLI } from '../tools/cargo.ts'

const exe = buildCLI()

const dictionary = (length: number, value: number) =>
  'const items=[' + Array.from({ length }, (_, i) => `({object${i}:${value}}).object${i}`).join(',') + ']'

const cases = {
  legacy: '<!--\nlet x=4;<!-- ignored\n --> ignored\nx-->1',
  digit: '`' + String.fromCharCode(...Array.from({ length: 47 }, (_, i) => i + 1)) + '`;let abc=true,def=true,ghi=true;abc+def+ghi',
  boundaries: 'let a=1,b=2;[a+ ++b,a- --b,0 in [42],123 .toString(),/a/i instanceof RegExp];function f(){return/*\n*/42}',
  context: 'for(let c of /a +b/.source)c;"0" in /a +b/.exec("a b");class A{#x=3;get(){return this.#x/2}}',
  literals: 'let café=1n,𝔘=café;[String.raw`☕${𝔘}\0abcd🚀\\``,/π\'/u.source,1e999]',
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
    ['cached third byte', { lag3Pairs: true, history: 3, precision: 14, dynamicModels: 0 }, numbers],
    ['pair weights', { lag3Pairs: true, history: 2, transitionModel: true, precision: 17, pairSuccessor: true }, strings],
    ['pair successor', { pairSuccessor: true, transitionModel: true, dynamicModels: 0 }, strings],
    ['class models', { classModels: true, mixerBias: true, missCap: 2, surprise: true }, strings]
  ] as const) {
    writeParams(params)
    validate(name, input, pack(input))
  }

  // Five columns force string selectors for single-digit lags. Mask 513
  // includes lag 10, forcing array selectors for the same predictor layouts.
  const formats = { string: [0, 1, 3, 7, 257], array: [0, 1, 3, 7, 513] }
  const models = ['classModels', 'byteSuccessor', 'pairSuccessor', 'wordModel']
  const words = 'let ab="ABabAB",ac="ABacAB";ab+=ac;ac+=ab;ab+=ac;({aZ9:ab}).aZ9+"09:@AZ[]_`az{}"'
  for (let mask = 0; mask < 2 ** models.length; mask++) {
    const enabled = models.filter((_, i) => mask & (1 << i))
    const params = Object.fromEntries(models.map(model => [model, enabled.includes(model)]))
    for (const [format, sparseSelectors] of Object.entries(formats)) {
      writeParams({ ...params, sparseSelectors })
      validate([format, ...enabled].join(' '), words, pack(words))
    }
  }

  // Exercise long lags, a named canvas, a lexical binding and a dynamic global lookup.
  writeParams({
    sparseSelectors: [0, 1, 513], wordModel: true, mixerBias: true, classModels: true,
    byteSuccessor: true, pairSuccessor: true, transitionModel: true, lag3Pairs: true
  })
  const page = { c: { width: 7 }, key: 'j', j: 13, u: 2, v: 3 }
  const code = pack('globalThis.answer=c.width*g;globalThis.other=globalThis[key]+u*v')
  runInNewContext('"use strict";const g=6;' + code, page)
  assert.deepEqual(page, { c: { width: 7 }, key: 'j', j: 13, u: 2, v: 3, answer: 42, other: 19 })

  for (const [input, changed] of [['String.raw`☕`', 'String.raw`\\u2615`'], ['1e999', 'null']]) {
    assert.throws(() => validate('changed', input, 'eval(' + JSON.stringify(changed) + ')'), /syntax tree/)
  }

  const zip = readFileSync(join(cwd, 'packed.zip'))
  const central = zip.length - 78
  for (const fields of [[6, central + 8], [26, central + 28], [central + 42]]) {
    const invalid = Buffer.from(zip)
    for (const offset of fields) invalid.writeUInt16LE(1, offset)
    assert.throws(() => readPage(invalid))
  }

  // Count one extra byte in both ZIP headers, leaving the DEFLATE stream unchanged.
  const padded = Buffer.concat([zip.subarray(0, central), Buffer.alloc(1), zip.subarray(central)])
  const directory = central + 1
  padded.writeUInt32LE(directory, padded.length - 6)
  padded.writeUInt32LE(directory - 40, 18)
  padded.writeUInt32LE(directory - 40, directory + 20)
  assert.throws(() => readPage(padded))
} finally {
  rmSync(cwd, { recursive: true, force: true })
}
