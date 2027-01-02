import { execFile } from 'node:child_process'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { isUint8Array } from 'node:util/types'

const target = process.platform + '-' + process.arch
// npm cannot express per-target libc versions.
const libc: string | undefined = require('./package.json').rustrollerLibc?.[target]
if (libc) {
  const [family, minimum] = libc.split(' ')
  const report = process.report.getReport() as { header: { glibcVersionRuntime?: string }, sharedObjects: string[] }
  const version = report.header.glibcVersionRuntime
  const actual = version ? 'glibc' :
    report.sharedObjects.some(path => path.includes('musl-')) ? 'musl' : 'unknown'
  if (actual !== family || (minimum && version && version.localeCompare(minimum, 'en', { numeric: true }) < 0)) {
    throw new Error(`Rustroller for ${target} requires ${libc}${minimum ? '+' : ''}, detected ${actual} ${version ?? ''}`.trim())
  }
}

/** Absolute path to the binary for direct subprocess use. */
export const executable = join(__dirname, 'native', target, process.platform === 'win32' ? 'rustroller.exe' : 'rustroller')

/** Controls for one build. Compression parameters are saved in rustroller.json. */
export interface BuildOptions {
  /** Worker thread limit per call. The default of 0 allows one thread per logical CPU. */
  threads?: number
  /** Target for the whole prediction array in MiB (32–2048). Defaults to 512, or automatic selection with fastDecode. */
  memory?: number
  /**
   * Use false for the regular decoder (default). Use true to target 13,312 ZIP bytes
   * or pass a custom byte target. Setting memory forces the fast decoder when enabled.
   * Only a numeric target applies with an explicit memory target.
   */
  fastDecode?: boolean | number
  /** Fresh search level. 1 is quick (default), 2 is thorough and 'infinite' searches until stopped. */
  optimization?: 1 | 2 | 'infinite'
  /** Trigger this signal to finish an infinite search and resolve with the best build. */
  finish?: AbortSignal
  /** Cancel the call and reject the promise. */
  signal?: AbortSignal
}

/** Output of a successful build. */
export interface BuildResult {
  /** The complete index.html stored in the ZIP. */
  html: string
  /** A single index.html ZIP, ready to write to disk. */
  zip: Uint8Array

  stats: {
    zipBytes: number
    scriptBytes: number
    /** Reported ZIP candidates. Extended searches and rebuilds report the winner only. */
    candidates: number
    /** Rounded size of prediction cells in bytes, excluding successor storage and layout padding. */
    contextBytes: number
    /** Allocated prediction array including successor storage and padding. */
    tableBytes: number
    /** Selected target for the whole prediction array in MiB, including successor storage and padding. */
    memoryMiB: number
    /** Whether the packed HTML uses the fast decoder. */
    fastDecode: boolean
    /** ZIP target in bytes, or null when no target applies. */
    zipLimit: number | null
    /** Bytes over the ZIP target, or zero when the ZIP fits or no target applies. */
    overLimitBytes: number
    /** Present when the ZIP exceeds the target. The result still contains the complete ZIP. */
    warning?: string
    /** Microseconds spent scoring offsets and writing the ZIP in the winning pass. */
    finishMicros: number
    /** Winning Zopfli checkpoint, including cumulative work across seeded searches. */
    selectedIterations: number
    /** Thread count for the compression pass that produced the winning ZIP. */
    threads: number
    /** Retained entries in the search rounds, including verified refinements. Zero for a rebuild. */
    probes: number
    /** Reported candidates that received the full ZIP search. */
    finalists: number
    ansOffset: number
    /** True when the first 24-iteration search won before final Huffman fitting. */
    keptFirst: boolean
    encoder: 'rust'
    scorer: 'rust'
  }
}

function run(args: string[], source: string | Uint8Array, cwd: string, { optimization, signal, finish }: BuildOptions) {
  return new Promise<Omit<BuildResult, 'zip'>>((resolve, reject) => {
    // Keep the pipe open after the HTML so closing it can finish a search on every platform.
    const env = { ...process.env }
    if (optimization === 'infinite') env.RUSTROLLER_STDIN_BYTES = String(Buffer.byteLength(source))
    const child = execFile(executable, args, {
      cwd, env, signal, windowsHide: true, encoding: 'utf8', maxBuffer: 128 * 1024 * 1024
    }, (err, stdout, stderr) => {
      if (err) return reject(err)
      try {
        resolve({ html: stdout, stats: JSON.parse(stderr) })
      } catch (cause) {
        reject(new Error('Expected a JSON summary from Rustroller. ' + stderr.slice(0, 512), { cause }))
      }
    })

    // A bad flag can make the native process close stdin before reading.
    // Preserve the diagnostic in stderr in that case.
    child.stdin?.on('error', (error: NodeJS.ErrnoException) => {
      if (error.code !== 'EPIPE') reject(error)
    })
    if (optimization === 'infinite' && !finish?.aborted) {
      child.stdin?.write(source)
      const stop = () => child.stdin?.end()
      finish?.addEventListener('abort', stop, { once: true })
      child.once('close', () => finish?.removeEventListener('abort', stop))
    } else {
      child.stdin?.end(source)
    }
  })
}

/**
 * Pack HTML with one inline or local script. Relative script paths and
 * rustroller.json use the caller's working directory.
 */
export async function pack(html: string | Uint8Array, options: BuildOptions = {}): Promise<BuildResult> {
  if (typeof html !== 'string' && !isUint8Array(html)) throw new TypeError('Expected HTML source')
  if (!options || typeof options !== 'object' || Array.isArray(options) || ArrayBuffer.isView(options)) {
    throw new TypeError('Expected an options object')
  }
  // UTF-8 encoding silently replaces unpaired surrogates with U+FFFD.
  if (typeof html === 'string' && !html.isWellFormed()) throw new TypeError('Unpaired surrogate in HTML source')

  const { threads, memory, fastDecode = false, optimization, signal, finish } = options
  if (finish !== undefined && !(finish instanceof AbortSignal)) throw new TypeError('Expected an AbortSignal for finish')
  const args: string[] = []
  if (fastDecode === true) {
    args.push('--fast-decode')
  } else if (fastDecode !== false) {
    if (!Number.isSafeInteger(fastDecode) || fastDecode < 1) {
      throw new TypeError('Expected a boolean or positive integer for fastDecode')
    }
    args.push('--fast-decode', String(fastDecode))
  }
  if (optimization !== undefined) {
    if (optimization !== 1 && optimization !== 2 && optimization !== 'infinite') {
      throw new TypeError("Expected 1, 2 or 'infinite' for optimization")
    }
    args.push(optimization === 'infinite' ? '-OO' : '-O' + optimization)
  }
  for (const [name, value] of Object.entries({ threads, memory })) {
    if (value === undefined) continue
    if (!Number.isSafeInteger(value)) throw new TypeError('Expected an integer for ' + name)
    if (name === 'memory' && (value < 32 || value > 2048)) {
      throw new TypeError('Expected decoder memory between 32 and 2048 MiB')
    }
    args.push('--' + name, String(value))
  }

  const cwd = process.cwd()
  const temp = await mkdtemp(resolve(tmpdir(), 'rustroller-'))
  try {
    const archive = join(temp, 'packed.zip')
    const result = await run(['-', '-o', archive, ...args], html, cwd, { optimization, signal, finish })
    const zip = await readFile(archive)
    if (result.stats.zipBytes !== zip.length) throw new Error('Rustroller ZIP length mismatch')
    return { ...result, zip }
  } finally {
    await rm(temp, { force: true, recursive: true })
  }
}
