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
  /** Worker thread limit per call. The default of 0 selects up to 16 automatically. */
  threads?: number
  /** Positive whole-number context budget in decimal MB for this build. Defaults to 1024. */
  memory?: number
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
    candidates: number
    /** Nominal byte length of the two browser context arrays. */
    contextBytes: number
    memoryMB: number
    /** Microseconds spent on the final Zopfli pass. */
    finishMicros: number
    /** Budget that produced the chosen stream. */
    selectedIterations: number
    /** Thread count for the compression pass that produced the winning ZIP. */
    threads: number
    probes: number
    finalists: number
    ansOffset: number
    /** True when the 100-iteration result produced the winning ZIP. */
    keptFirst: boolean
    encoder: 'rust'
    scorer: 'rust'
  }
}

function run(args: string[], source: string | Uint8Array, cwd: string, signal?: AbortSignal) {
  return new Promise<Omit<BuildResult, 'zip'>>((resolve, reject) => {
    const child = execFile(executable, args, {
      cwd, signal, windowsHide: true, encoding: 'utf8', maxBuffer: 128 * 1024 * 1024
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
    child.stdin?.end(source)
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

  const { threads, memory, signal } = options
  const args: string[] = []
  for (const [name, value] of Object.entries({ threads, memory })) {
    if (value === undefined) continue
    if (!Number.isSafeInteger(value)) throw new TypeError('Expected an integer for ' + name)
    args.push('--' + name, String(value))
  }

  const cwd = process.cwd()
  const temp = await mkdtemp(resolve(tmpdir(), 'rustroller-'))
  try {
    const archive = join(temp, 'packed.zip')
    const result = await run(['-', '-o', archive, ...args], html, cwd, signal)
    const zip = await readFile(archive)
    if (result.stats.zipBytes !== zip.length) throw new Error('Rustroller ZIP length mismatch')
    return { ...result, zip }
  } finally {
    await rm(temp, { force: true, recursive: true })
  }
}
