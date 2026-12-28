#!/usr/bin/env node
import { spawn } from 'node:child_process'
import { executable } from './index.js'

const child = spawn(executable, process.argv.slice(2), { stdio: 'inherit' })
child.on('error', error => {
  console.error('Could not start Rustroller for ' + process.platform + '-' + process.arch + '. ' + error.message)
  process.exitCode = 1
})

// Windows delivers console Ctrl+C to both processes. Calling kill('SIGINT')
// there would terminate the child before it could save the best ZIP.
process.once('SIGINT', () => {
  if (process.platform !== 'win32') child.kill('SIGINT')
})
process.once('SIGTERM', () => child.kill('SIGTERM'))

child.on('exit', (code, signal) => {
  process.exitCode = code ?? (signal === 'SIGINT' ? 130 : signal === 'SIGTERM' ? 143 : 1)
})
