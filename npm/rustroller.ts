#!/usr/bin/env node
import { spawn } from 'node:child_process'
import { executable } from './index.js'

const child = spawn(executable, process.argv.slice(2), { stdio: 'inherit' })
child.on('error', error => {
  console.error('Could not start Rustroller for ' + process.platform + '-' + process.arch + '. ' + error.message)
  process.exitCode = 1
})

for (const sig of ['SIGINT', 'SIGTERM'] as const) {
  process.once(sig, () => child.kill(sig))
}

child.on('exit', (code, signal) => {
  process.exitCode = code ?? (signal === 'SIGINT' ? 130 : signal === 'SIGTERM' ? 143 : 1)
})
