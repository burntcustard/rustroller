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
const html = readFileSync(join(root, 'site/index.html'), 'utf8')
writeFileSync(join(out, 'index.html'), html.replace('{{version}}', crate.version))
for (const file of ['style.css', 'roller.svg']) copyFileSync(join(root, 'site', file), join(out, file))
copyFileSync(join(root, 'target', target, 'release/rustroller_web.wasm'), join(out, 'rustroller.wasm'))
writeFileSync(join(out, 'licenses.txt'), readFileSync(join(root, 'LICENSE.txt'), 'utf8') + '\n' + notices(dependencies))
