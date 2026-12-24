import { execFileSync } from 'node:child_process'
import { copyFileSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { metadata, notices, root } from './cargo.ts'

const target = 'wasm32-unknown-unknown'
execFileSync('cargo', ['build', '--release', '--locked', '-p', 'rustroller-web', '--target', target, '--target-dir', 'target'], {
  cwd: root, stdio: 'inherit'
})

const { crate, dependencies } = metadata()
const out = join(root, 'target/site')
const version = ' v' + crate.version
const html = readFileSync(join(root, 'site/index.html'), 'utf8').replace('<!--version-->', version)
writeFileSync(join(out, 'index.html'), html.replaceAll('../target/site/', ''))
copyFileSync(join(root, 'site/style.css'), join(out, 'style.css'))
writeFileSync(join(out, 'licenses.txt'), readFileSync(join(root, 'LICENSE.txt'), 'utf8') + '\n' + notices(dependencies))
const wasm = join(root, 'target', target, 'release/rustroller_web.wasm')
copyFileSync(wasm, join(out, 'rustroller.wasm'))

// File URLs can't fetch sibling Wasm files or start workers from disk.
// Keep this local fallback outside the Pages artifact.
const worker = readFileSync(join(out, 'worker.js'), 'utf8')
const local = worker.replace('rustroller.wasm', 'data:application/wasm;base64,' + readFileSync(wasm, 'base64'))
writeFileSync(join(root, 'target/local.js'), `startLocal(${JSON.stringify(local)}, ${JSON.stringify(version)})\n`)
