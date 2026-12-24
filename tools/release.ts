// Publish the tarball that passed CI, including on the first npm release.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline/promises'
import { parseArgs } from 'node:util'
import project from '../package.json' with { type: 'json' }
import { metadata } from './cargo.ts'

const { values } = parseArgs({ options: { 'dry-run': { type: 'boolean' } } })
const npm = process.env.npm_execpath
if (!npm || !process.env.npm_config_user_agent?.startsWith('npm/')) throw new Error('Run this with npm run release')

const repo = new URL(project.repository.url).pathname.slice(1).replace(/\.git$/, '')
const commit = execFileSync('git', ['rev-parse', '--verify', 'HEAD'], { encoding: 'utf8' }).trim()
const run = ['run', '--repo', repo]
const id = execFileSync('gh', [...run, 'list', '--workflow', 'ci.yml', '--event', 'push',
  '--branch', 'main', '--commit', commit, '--limit', '1', '--json', 'databaseId',
  '--jq', '.[0].databaseId // empty'], { encoding: 'utf8' }).trim()
if (!id) throw new Error(`No CI run for ${commit} on ${repo}'s main branch. Push to main first.`)

console.log(`https://github.com/${repo}/actions/runs/${id}`)
execFileSync('gh', [...run, 'watch', id, '--exit-status'], { stdio: 'inherit' })

const { version } = metadata().crate
const dir = mkdtempSync(join(tmpdir(), 'rustroller-release-'))
try {
  execFileSync('gh', [...run, 'download', id, '--name', 'npm-package', '--dir', dir], { stdio: 'inherit' })
  const archive = join(dir, `${project.name}-${version}-multi.tgz`)
  const publish = [npm, 'publish', archive, '--registry=https://registry.npmjs.org/', '--access=public', '--ignore-scripts']
  const result = JSON.parse(execFileSync(process.execPath, [...publish, '--dry-run', '--json'], { encoding: 'utf8' }))
  const pkg = result[project.name] ?? result
  if (pkg.name !== project.name || pkg.version !== version) throw new Error('Unexpected npm package or version')

  const paths = new Set(pkg.files.map(({ path }: { path: string }) => path))
  for (const os of ['darwin', 'linux', 'win32']) {
    for (const cpu of ['arm64', 'x64']) {
      const binary = `native/${os}-${cpu}/${project.name}${os === 'win32' ? '.exe' : ''}`
      if (!paths.has(binary)) throw new Error('Missing ' + binary)
    }
  }

  console.log(`${pkg.id} from ${commit} (${pkg.size} bytes, six platforms)`)
  let confirmed = false
  if (process.stdin.isTTY && process.stdout.isTTY && !values['dry-run'] && !process.env.npm_config_dry_run) {
    const prompt = createInterface({ input: process.stdin, output: process.stdout })
    const answer = await prompt.question(`Publish ${pkg.id} publicly on npm? [y/N] `)
    prompt.close()
    confirmed = /^y(es)?$/i.test(answer.trim())
  }
  if (confirmed) execFileSync(process.execPath, publish, { stdio: 'inherit' })
  else console.log('Preview only. Nothing published.')
} finally {
  rmSync(dir, { recursive: true, force: true })
}
