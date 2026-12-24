import { execFileSync } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'
import { dirname, join } from 'node:path'

export const root = dirname(import.meta.dirname)

function cargo(...args: string[]) {
  return execFileSync('cargo', args, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] })
}

// Cargo may build in a custom target directory or under a target triple.
export function buildCLI(): string {
  const log = cargo('build', '--release', '--locked', '--bin', 'rustroller', '--message-format=json-render-diagnostics')
  const binary = log.trim().split('\n').map(line => JSON.parse(line))
    .find(msg => msg.reason === 'compiler-artifact' && msg.target.name === 'rustroller' && msg.executable)
  if (!binary) throw new Error('No Rustroller executable reported by Cargo')
  return binary.executable
}

interface CargoPackage {
  id: string
  name: string
  version: string
  license: string
  manifest_path: string
}

export function metadata() {
  const { packages, resolve }: { packages: CargoPackage[], resolve: { root: string } } =
    JSON.parse(cargo('metadata', '--locked', '--format-version', '1'))
  const crate = packages.find(pkg => pkg.id === resolve.root)
  if (!crate) throw new Error('Missing root Cargo package')
  return { crate, dependencies: packages.filter(pkg => pkg !== crate && pkg.name !== 'rustroller-web') }
}

export function notices(dependencies: CargoPackage[]) {
  const notices: string[] = []
  for (const pkg of dependencies) {
    const dir = dirname(pkg.manifest_path)
    const names = readdirSync(dir).filter(f => /^(LICENSE|UNLICENSE|COPYING|NOTICE|CONTRIBUTORS)/i.test(f)).sort()
    if (!names.length) throw new Error('Check notices for ' + pkg.name)
    notices.push(pkg.name + ' ' + pkg.version + ' (' + pkg.license + ')')
    for (const f of names) notices.push(f, readFileSync(join(dir, f), 'utf8'))
  }
  return notices.join('\n\n')
}
