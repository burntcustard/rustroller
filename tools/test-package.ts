// Run only against a trusted, locally built tarball. All three package
// consumers install in fresh directories without network access.
import assert from 'node:assert/strict'
import { execFileSync, execSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { metadata, root } from './cargo.ts'

function selectArchive() {
  const args = process.argv.slice(2)
  if (args.length === 1) return resolve(args[0])

  const prefix = join(root, 'dist', 'rustroller-' + metadata().crate.version + '-')
  const paths = [prefix + process.platform + '-' + process.arch + '.tgz', prefix + 'multi.tgz'].filter(existsSync)
  if (args.length || paths.length !== 1) throw new Error('Specify one archive with npm run test:package -- <archive.tgz>')
  return paths[0]
}

const archive = selectArchive()
console.log('Testing ' + archive)

const tmp = mkdtempSync(join(tmpdir(), 'rustroller clients-'))
const env = {
  ...process.env,
  npm_config_offline: 'true',
  npm_config_cache: join(tmp, 'npm-cache'),
  npm_config_ignore_scripts: 'true',
  npm_config_update_notifier: 'false'
}

const script = 'globalThis.example=6*7'
const build = 'rustroller index.html --memory 8 --threads 2 -o preview.html'

try {
  let expected: Buffer | undefined
  for (const client of ['npx', 'npm', 'pnpm']) {
    const cwd = join(tmp, client)
    mkdirSync(cwd)
    const put = (name: string, text: string) => writeFileSync(join(cwd, name), text)
    const run = (command: string) => execSync(command, { cwd, env, encoding: 'utf8', stdio: 'pipe' })
    copyFileSync(archive, join(cwd, 'kit.tgz'))
    put('package.json', JSON.stringify({ name: 'demo-game', private: true, type: 'module', scripts: { build } }))

    if (client === 'npx') {
      put('index.html', `<body><script>${script}</script>`)
      run('npx --offline --yes --package=./kit.tgz ' + build)
      assert.ok(!existsSync(join(cwd, 'node_modules')))
    } else {
      put('game.js', script)
      put('index.html', '<body><script src="game.js"></script>')
      run(client === 'npm'
        ? 'npm install --offline -D --ignore-scripts --no-fund --no-audit ./kit.tgz'
        : 'pnpm add --offline -D --ignore-scripts --store-dir=../pnpm-store ./kit.tgz')
      run(client + ' run build')
    }

    const zip = readFileSync(join(cwd, 'packed.zip'))
    if (expected) assert.deepEqual(zip, expected)
    else assert.equal(zip.toString('ascii', 0, 2), 'PK')
    expected ??= zip

    if (client === 'pnpm') {
      const manifest = JSON.parse(readFileSync(join(cwd, 'node_modules/rustroller/package.json'), 'utf8'))
      assert.equal(run('pnpm exec rustroller --version').trim(), manifest.version)
      assert.match(run('pnpm exec rustroller --help'), /rustroller index\.html \[options\]/)

      copyFileSync(join(root, 'tests/consumer.ts'), join(cwd, 'check.ts'))
      execFileSync(process.execPath, [
        join(root, 'node_modules/typescript/bin/tsc'), '--ignoreConfig', '--module', 'NodeNext',
        '--target', 'ES2022', '--types', 'node', '--strict', '--noEmit', join(cwd, 'check.ts')
      ], { cwd: root, env, stdio: 'inherit' })
      execFileSync(process.execPath, ['check.ts'], { cwd, env, stdio: 'inherit' })
    }
    console.log(client + ' passed (' + zip.length + ' bytes)')
  }
} finally {
  rmSync(tmp, { recursive: true, force: true })
}
