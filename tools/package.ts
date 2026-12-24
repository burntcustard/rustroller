// Build the native CLI and create a release archive entirely in a temporary
// staging area. --binary can be repeated to assemble a multi-target archive.
import { execFileSync, execSync } from 'node:child_process'
import { mkdirSync, copyFileSync, chmodSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import project from '../package.json' with { type: 'json' }
import template from '../npm/package.json' with { type: 'json' }
import { buildCLI, metadata, root } from './cargo.ts'

const src = join(root, 'npm')
const { values } = parseArgs({ options: {
  binary: { type: 'string', multiple: true },
  'out-dir': { type: 'string' }
} })
const outDir = values['out-dir'] ? resolve(values['out-dir']) : join(root, 'dist')
const { crate, dependencies } = metadata()

// Read the Cargo marker instead of executing foreign binaries on the packaging host.
const nodeNames: Record<string, string> = {
  windows: 'win32', macos: 'darwin', solaris: 'sunos', illumos: 'sunos', x86_64: 'x64', x86: 'ia32',
  aarch64: 'arm64', powerpc64: 'ppc64', loongarch64: 'loong64'
}

function validateBinary(file: string, target: string) {
  const image = readFileSync(file)
  const text = image.toString('latin1')
  const info = /rustroller-bin:([^:\s]+):(\w+):(\w+):(\w*);/.exec(text)
  if (!info) throw new Error('Missing Rustroller build marker in ' + file)

  const [, version, os, arch, abi] = info
  const actual = (nodeNames[os] ?? os) + '-' + (nodeNames[arch] ?? arch)
  if (actual !== target || version !== crate.version) {
    throw new Error(`Expected ${target} ${crate.version}, found ${actual} ${version} in ${file}`)
  }

  // Both Mac CPUs use the same thin Mach-O magic. Check cputype and
  // MH_EXECUTE too, since an unlinked object can also contain the marker.
  if (os === 'macos') {
    const cpu = arch === 'aarch64' ? 0x0100000c : 0x01000007
    if (image.readUInt32LE(0) !== 0xfeedfacf || image.readUInt32LE(4) !== cpu || image.readUInt32LE(12) !== 2) {
      throw new Error(`Expected a thin ${target} Mach-O executable in ${file}`)
    }
  }
  if ((os === 'linux' && image.toString('latin1', 0, 4) !== '\x7fELF') ||
      (os === 'windows' && image.toString('ascii', 0, 2) !== 'MZ')) {
    throw new Error(`Invalid ${target} executable header in ${file}`)
  }

  if (os !== 'linux' || abi === 'static') return
  if (abi === 'musl') return text.includes('/ld-musl-') ? 'musl' : undefined
  if (abi !== 'gnu') throw new Error('Unsupported Linux ABI in ' + file)

  // Use the binary's ELF symbol versions, not the packaging host's libc.
  const versions = Array.from(text.matchAll(/\0GLIBC_(\d+(?:\.\d+)+)(?=\0)/g), m => m[1])
  const floor = versions.sort((a, b) => a.localeCompare(b, 'en', { numeric: true })).at(-1)
  if (!floor) throw new Error('Cannot determine the glibc version for ' + file)
  return 'glibc ' + floor
}

const binaries = new Map<string, string>()
if (values.binary) {
  for (const spec of values.binary) {
    const pair = /^([a-z0-9]+-[a-z0-9]+)=(.+)$/.exec(spec)
    if (!pair || binaries.has(pair[1])) throw new Error('Expected one --binary platform-arch=path per Node target')
    binaries.set(pair[1], resolve(pair[2]))
  }
} else {
  const binary = buildCLI()
  if (execFileSync(binary, ['--version'], { encoding: 'utf8' }).trim() !== crate.version) {
    throw new Error('Native CLI version differs from Cargo.toml')
  }
  binaries.set(process.platform + '-' + process.arch, binary)
}

const targets = [...binaries.keys()].sort()
if (process.platform === 'win32' && targets.some(t => !t.startsWith('win32-'))) {
  throw new Error('Assemble Unix packages on Linux or macOS to preserve executable permissions')
}

const linux: Record<string, string> = {}
for (const [target, file] of binaries) {
  const libc = validateBinary(file, target)
  if (libc) linux[target] = libc
}

// npm's libc filter applies to all targets and cannot specify a version.
const libraries = Object.values(linux).map(value => value.split(' ')[0])
const uniform = libraries.length === targets.length && new Set(libraries).size === 1

// Copy only public metadata from the development package. The nested
// manifest defines the CommonJS boundary for both TypeScript and Node.
const { private: _, ...entryPoints } = template
const manifest = {
  name: project.name,
  version: crate.version,
  description: project.description,
  homepage: project.homepage,
  bugs: project.bugs,
  repository: project.repository,
  author: project.author,
  contributors: project.contributors,
  license: project.license,
  engines: project.engines,
  ...entryPoints,
  os: [...new Set(targets.map(t => t.split('-')[0]))],
  cpu: [...new Set(targets.map(t => t.split('-')[1]))],
  ...(uniform && { libc: [libraries[0]] }),
  ...(libraries.length && { rustrollerLibc: linux })
}

// npm tests os and cpu independently, so every combination must run.
for (const os of manifest.os) {
  for (const cpu of manifest.cpu) {
    const target = os + '-' + cpu
    if (!binaries.has(target)) throw new Error('Missing --binary ' + target + '=path for the listed platforms and architectures')
  }
}

const label = targets.length === 1 ? targets[0] : 'multi'
const filename = manifest.name + '-' + manifest.version + '-' + label + '.tgz'

const notices: string[] = []
for (const pkg of dependencies) {
  const dir = dirname(pkg.manifest_path)
  const names = readdirSync(dir).filter(f => /^(LICENSE|UNLICENSE|COPYING|NOTICE|CONTRIBUTORS)/i.test(f)).sort()
  if (!names.length) throw new Error('Check notices for ' + pkg.name)
  notices.push(pkg.name + ' ' + pkg.version + ' (' + pkg.license + ')')
  for (const f of names) notices.push(f, readFileSync(join(dir, f), 'utf8'))
}

const stage = mkdtempSync(join(tmpdir(), 'rustroller-pack-'))
try {
  // Emit CommonJS and declarations directly into the tarball staging area.
  execFileSync(process.execPath, [
    join(root, 'node_modules/typescript/bin/tsc'), '--ignoreConfig', '--module', 'NodeNext',
    '--target', 'ES2024', '--types', 'node', '--strict', '--declaration',
    '--rootDir', src, '--outDir', stage, 'npm/rustroller.ts'
  ], { cwd: root, stdio: ['ignore', 'inherit', 'inherit'] })
  chmodSync(join(stage, manifest.bin.rustroller), 0o755)

  copyFileSync(join(root, 'LICENSE.txt'), join(stage, 'LICENSE.txt'))
  const readme = readFileSync(join(root, 'README.md'), 'utf8')
  const platforms = targets.map(t => linux[t] ? t + ' with ' + linux[t] + (linux[t] === 'musl' ? '' : '+') : t)
  writeFileSync(join(stage, 'README.md'), readme + '\nThis build includes ' + platforms.join(', ') + '.\n')

  // Ship the README’s linked files at their original relative paths.
  for (const file of [
    'benchmark/README.md', 'benchmark/comparison.svg', 'benchmark/unicorn-mining-co.svg',
    'vendor/zopfli/README.md', 'vendor/zopfli/CONTRIBUTORS', 'vendor/zopfli/COPYING', 'vendor/zopfli/NOTICE'
  ]) {
    const destination = join(stage, file)
    mkdirSync(dirname(destination), { recursive: true })
    if (file === 'benchmark/README.md') {
      // The example game directories are only available in the repository.
      const guide = readFileSync(join(root, file), 'utf8')
      writeFileSync(destination, guide.replace(/\[([^\]\n]+)\]\([\w-]+\/\)/g, '$1'))
    } else {
      copyFileSync(join(root, file), destination)
    }
    manifest.files.push(file)
  }

  writeFileSync(join(stage, 'THIRD_PARTY_NOTICES.txt'), notices.join('\n\n'))
  writeFileSync(join(stage, 'package.json'), JSON.stringify(manifest, null, 2) + '\n')

  for (const [target, file] of binaries) {
    const dir = join(stage, 'native', target)
    const exe = join(dir, target.startsWith('win32-') ? manifest.name + '.exe' : manifest.name)
    mkdirSync(dir, { recursive: true })
    copyFileSync(file, exe)
    chmodSync(exe, 0o755)
  }

  // Fixed command so npm.cmd works on Windows too. Never invoke publish.
  const packed = execSync('npm pack --json --ignore-scripts', { cwd: stage, encoding: 'utf8' })
  // npm 12 keys results by package name. Earlier versions return an array.
  const [result] = Object.values<{ filename: string }>(JSON.parse(packed))
  mkdirSync(outDir, { recursive: true })
  copyFileSync(join(stage, result.filename), join(outDir, filename))
  console.log(join(outDir, filename))
} finally {
  rmSync(stage, { recursive: true, force: true })
}
