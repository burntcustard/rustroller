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
  writeFileSync(join(cwd, 'rustroller.json'), '{"contextBits":10,"numAbbreviations":110,"sse":true,"compactDecoder":true}')
  const html = '<body>' + gameScript
  writeFileSync(join(cwd, 'index.html'), html)

  const pack = (input: string) => {
    writeFileSync(join(cwd, 'input.js'), input)
    return readScript(html, execFileSync(exe, ['index.html'], { cwd, stdio: 'pipe' }))
  }

  for (const [name, input] of Object.entries(cases)) validate(name, input, pack(input))

  // Exercise long lags, a named canvas, a lexical binding and a dynamic global lookup.
  writeFileSync(join(cwd, 'rustroller.json'), JSON.stringify({
    contextBits: 10, sparseSelectors: [0, 1, 513], sse: true, extendedContexts: true
  }))
  const page = { c: { width: 7 }, key: 'j', j: 13 }
  const code = pack('globalThis.answer=c.width*g;globalThis.other=globalThis[key]')
  runInNewContext('"use strict";const g=6;' + code, page)
  assert.deepEqual(page, { c: { width: 7 }, key: 'j', j: 13, answer: 42, other: 13 })

  for (const [input, changed] of [['String.raw`☕`', 'String.raw`\\u2615`'], ['1e999', 'null']]) {
    assert.throws(() => validate('changed', input, 'eval(' + JSON.stringify(changed) + ')'), /syntax tree/)
  }

  const zip = readFileSync(join(cwd, 'game.zip'))
  const central = zip.length - 78
  for (const fields of [[6, central + 8], [26, central + 28], [central + 42]]) {
    const invalid = Buffer.from(zip)
    for (const offset of fields) invalid.writeUInt16LE(1, offset)
    assert.throws(() => readPage(invalid))
  }
} finally {
  rmSync(cwd, { recursive: true, force: true })
}
