const input = document.querySelector<HTMLTextAreaElement>('#input')!
const output = document.querySelector<HTMLTextAreaElement>('#output')!
const memory = document.querySelector<HTMLInputElement>('#memory')!
const settings = document.querySelector<HTMLTextAreaElement>('#settings')!
const pack = document.querySelector<HTMLButtonElement>('#pack')!
const example = document.querySelector<HTMLButtonElement>('#example')!
const reuse = document.querySelector<HTMLButtonElement>('#reuse')!
const clear = document.querySelector<HTMLButtonElement>('#clear')!
const copy = document.querySelector<HTMLButtonElement>('#copy')!
const download = document.querySelector<HTMLAnchorElement>('#download')!
const message = document.querySelector('#status')!
const error = document.querySelector('#error')!

let worker: Worker | undefined
let timer: number
let lastSettings = ''

function size(value: string | Blob) {
  const bytes = typeof value === 'string' ? new TextEncoder().encode(value).length : value.size
  return bytes.toLocaleString('en-GB') + (bytes === 1 ? ' byte' : ' bytes')
}

function reset() {
  if (download.href) URL.revokeObjectURL(download.href)
  download.removeAttribute('href')
  download.ariaDisabled = 'true'
  output.value = message.textContent = error.textContent = ''
  document.querySelector('#input-size')!.textContent = size(input.value)
  document.querySelector('#output-size')!.textContent = size(output.value)
  copy.disabled = true
  copy.querySelector('span')!.textContent = 'Copy'
  example.disabled = !!input.value
}

function stop() {
  worker?.terminate()
  worker = undefined
  clearInterval(timer)
  pack.querySelector('span')!.textContent = 'Pack HTML'
  pack.classList.add('primary')
  input.readOnly = settings.readOnly = memory.readOnly = false
  clear.disabled = false
  reuse.disabled = !lastSettings
  message.textContent = ''
}

function start() {
  reset()
  if (!input.reportValidity()) return
  if (!memory.validity.valid) {
    document.querySelector('details')!.open = true
    memory.reportValidity()
    return
  }

  worker = new Worker('worker.js')
  const started = performance.now()
  const elapsed = () => ((performance.now() - started) / 1000).toFixed(1) + ' s'
  message.textContent = 'Packing…'
  const clock = document.createElement('span')
  clock.ariaHidden = 'true'
  message.append(clock)
  timer = window.setInterval(() => { clock.textContent = ' ' + elapsed() }, 500)
  input.readOnly = settings.readOnly = memory.readOnly = true
  clear.disabled = reuse.disabled = true
  pack.querySelector('span')!.textContent = 'Cancel'
  pack.classList.remove('primary')
  worker.onerror = () => {
    stop()
    error.textContent = 'Could not run Rustroller. Reload the page and try again.'
  }
  worker.onmessage = ({ data }) => {
    stop()
    if (data.error) {
      error.textContent = data.error
      return
    }
    output.value = data.html
    document.querySelector('#output-size')!.textContent = size(data.html)
    copy.disabled = false
    lastSettings = JSON.stringify(data.settings)
    reuse.disabled = false
    download.href = URL.createObjectURL(data.zip)
    download.ariaDisabled = 'false'
    message.textContent = 'ZIP: ' + size(data.zip) + '\nPacked in ' + elapsed()
    download.scrollIntoView({ block: 'nearest' })
  }
  worker.postMessage({ html: input.value, memoryMB: memory.valueAsNumber || undefined, settings: settings.value })
}

for (const field of [input, memory, settings]) field.oninput = reset

reuse.onclick = () => {
  settings.value = lastSettings
  reset()
}

clear.onclick = () => {
  settings.value = ''
  reset()
}

example.onclick = () => {
  input.value = `<!doctype html>
<body style="background:#222;color:#fc1">
<h1 id="title">Hello, Rustroller!</h1>
<script>
  const title = document.getElementById('title')
  title.onclick = () => {
    title.textContent += '!'
  }
</script>`
  reset()
  input.focus()
}

copy.onclick = async () => {
  try {
    await navigator.clipboard.writeText(output.value)
    copy.querySelector('span')!.textContent = 'Copied!'
  } catch {
    output.select()
    message.textContent = 'Copy the selected HTML manually.'
  }
}

pack.onclick = () => worker ? stop() : start()
pack.disabled = false
reset()
