// Estimate layout changes and split-width headroom for the two saved Unicorn models.
// Run with node benchmark/intermediate.ts. See src/params.rs and src/render.rs.
// The estimates exclude the cost of encoding a different decoder.

import { readFileSync } from 'node:fs'

type Params = {
  contextSelectors: number[]
  sparseSelectors: number[]
  wordModel: boolean
  modelMaxCount: number
  pairSuccessor: boolean
  surprise: boolean
}

const DEFAULT_MEMORY_MB = 1024
const MAX_AUTO_MEMORY_MB = 2048
const SUCCESSOR_BITS = 22

const ilog2 = (n: bigint) => n.toString(2).length - 1
const divCeil = (a: bigint, b: bigint) => (a + b - 1n) / b

function roundUp(n: bigint, exp: number): [bigint, number, bigint] {
  const step = 10n ** BigInt(exp)
  const mant = divCeil(n, step)
  return [mant, exp, mant * step]
}

function roundedContexts(n: bigint): [bigint, number, bigint] {
  if (n === 0n) return [0n, 0, 0n]
  const exp = Math.max(0, String(n).length - 2) // n.ilog10() - 1, saturating
  const [mant, , len] = roundUp(n, exp)
  return mant % 10n === 0n ? [mant / 10n, exp + 1, len] : [mant, exp, len]
}

function columnsOf(p: Params) {
  if (!p.contextSelectors.length || !p.pairSuccessor) throw new Error('Expected Unicorn model with explicit selectors and pair successors')
  return p.contextSelectors.length + p.sparseSelectors.length + Number(p.wordModel)
}

const entryBytes = (p: Params) => (p.modelMaxCount <= 63 ? 2n : 4n)
const capacity = (p: Params, mb: number) => BigInt(mb) * 1_000_000n / entryBytes(p)

function allocation(p: Params, mb: number, n: bigint) {
  const rounded = roundedContexts(n)
  if (rounded[2] <= capacity(p, mb)) return rounded
  const tighter = roundUp(n, Math.max(0, rounded[1] - 1))
  return tighter[2] <= capacity(p, mb) ? tighter : [n, 0, n]
}
const smallTable = (p: Params, cells: bigint) => cells * entryBytes(p) <= 512n << 20n

function compactWidth(p: Params, mb: number, n: number) {
  if (!p.pairSuccessor || !p.surprise || entryBytes(p) !== 2n) return null
  const perColumn = capacity(p, mb) / BigInt(n)
  if (n >= 17 && n <= 30 && perColumn >= 1n << 26n) return 26
  if (mb > DEFAULT_MEMORY_MB && perColumn >= 1n << 25n && n <= 32) return 24
  const bits = perColumn >= 1n << BigInt(SUCCESSOR_BITS + 2) ? SUCCESSOR_BITS + 1
    : perColumn >= 1n << BigInt(SUCCESSOR_BITS + 1) ? SUCCESSOR_BITS : null
  if (bits === null) return null
  return smallTable(p, BigInt(n) << BigInt(bits)) ? bits : null
}

function contextWidth(p: Params, mb: number, n: number) {
  // Auto width only (context_bits == 0 in choices()).
  const addressBits = Math.min(26, Number(ilog2((1n << 30n) / BigInt(n))))
  const memoryBits = Number(ilog2(capacity(p, mb) / BigInt(n)))
  return Math.min(addressBits, memoryBits)
}

function resolve(p: Params, mb: number, n: number, sourceLen: number) {
  let bits = contextWidth(p, mb, n)
  const compact = compactWidth(p, mb, n)
  if (compact === null) return bits
  if (sourceLen <= (1 << SUCCESSOR_BITS) / 32) {
    if (bits >= compact || (compact === 26 && bits === 25)) bits = compact
  } else if (bits === compact) {
    bits = contextWidth(p, mb, n) // reset and resolve again: same value
  }
  return bits
}

function tableLayout(p: Params, mb: number, n: number, bits: number) {
  const cells = BigInt(n) << BigInt(bits)
  const compact = compactWidth(p, mb, n) === bits
  const direct = compact || smallTable(p, cells)
  const prefix = compact ? bits : SUCCESSOR_BITS
  const successors = prefix > 0 ? 1n << BigInt(prefix) : 0n
  const required = cells + successors + (direct ? 0n : 64n)
  const alloc = allocation(p, mb, required)
  return { bits, compact, direct, prefix, required, allocLen: alloc[2].toString() }
}
const key = (l: ReturnType<typeof tableLayout>) => `${l.bits}/${l.compact}/${l.direct}/${l.prefix}/${l.allocLen}`

function enumerate(p: Params, sourceLen: number) {
  const n = columnsOf(p)
  const seen = []
  let previous = null
  for (let mb = 32; mb <= MAX_AUTO_MEMORY_MB; mb++) {
    const bits = resolve(p, mb, n, sourceLen)
    const layout = tableLayout(p, mb, n, bits)
    if (previous !== key(layout)) {
      seen.push({ mb, layout, rangeEnd: mb })
      previous = key(layout)
    } else {
      seen[seen.length - 1].rangeEnd = mb
      if ((mb & (mb - 1)) === 0 && !((seen[seen.length - 1].mb & (seen[seen.length - 1].mb - 1)) === 0)) {
        seen[seen.length - 1].mb = mb // prefer power-of-two representative, as choices() does
      }
    }
  }
  return { n, seen }
}

function splitWidthHeadroom(p: Params, mb: number, n: number, sourceLen: number) {
  // k columns at bits+1, the rest at bits: cells = (n + k) * 2^bits <= capacity.
  // Exact cells only; successor storage and allocation rounding are ignored,
  // so this is an upper bound on what a split-width layout could use.
  const bits = resolve(p, mb, n, sourceLen)
  const room = capacity(p, mb) / (1n << BigInt(bits))
  const k = Math.max(0, Math.min(n, Number(room) - n))
  return { bits, k, growthPct: (100 * k / n).toFixed(1) }
}

function droppedColumnGain(p: Params, mb: number, n: number, sourceLen: number) {
  return resolve(p, mb, n - 1, sourceLen) > resolve(p, mb, n, sourceLen)
}

for (const file of ['optimized.json', 'optimized-fast.json']) {
  const p: Params = JSON.parse(readFileSync(new URL(`./unicorn-mining-co/${file}`, import.meta.url), 'utf8'))
  console.log(`\n== ${file}: ${columnsOf(p)} columns, ${entryBytes(p)}-byte entries ==`)
  for (const sourceLen of [131072, 200000]) {
    const { n, seen } = enumerate(p, sourceLen)
    console.log(`source_len=${sourceLen}: ${seen.length} distinct layouts over 32..=${MAX_AUTO_MEMORY_MB} MB`)
    for (const s of seen) {
      const l = s.layout
      console.log(`  rep ${String(s.mb).padStart(4)} MB  bits=${l.bits} compact=${l.compact} direct=${l.direct} prefix=${l.prefix} alloc=${l.allocLen}`)
    }
    const mid = seen.filter((s) => s.rangeEnd >= 256 && s.mb <= 1024)
    const dup = 1024 - 256 + 1 - mid.length
    console.log(`  256..=1024 MB: ${mid.length} layouts, ${dup} MB budgets duplicate a neighbouring layout`)
    console.log('  split-width headroom (upper bound, exact cells):')
    for (const mb of [256, 384, 512, 640, 768, 896, 1024]) {
      const h = splitWidthHeadroom(p, mb, n, sourceLen)
      console.log(`    ${mb} MB: bits=${h.bits}, up to ${h.k}/${n} columns could take bits+1 (+${h.growthPct}% cells)`)
    }
    const windows = []
    for (let mb = 256; mb <= 1024; mb++) if (droppedColumnGain(p, mb, n, sourceLen)) windows.push(mb)
    console.log(`  dropping one column gains a bit for ${windows.length} MB in 256..=1024: ${windows.join(',') || 'none'}`)
  }
}
