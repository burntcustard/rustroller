const input = document.querySelector<HTMLTextAreaElement>('#input')!
const memory = document.querySelector<HTMLInputElement>('#memory')!
const settings = document.querySelector<HTMLTextAreaElement>('#settings')!
const pack = document.querySelector<HTMLButtonElement>('#pack')!
const example = document.querySelector<HTMLButtonElement>('#example')!
const reuse = document.querySelector<HTMLButtonElement>('#reuse')!
const clear = document.querySelector<HTMLButtonElement>('#clear')!
const download = document.querySelector<HTMLAnchorElement>('#download')!
const message = document.querySelector('#status')!
const error = document.querySelector('#error')!

let workerURL = 'worker.js'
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
  message.textContent = error.textContent = ''
  document.querySelector('#input-size')!.textContent = size(input.value)
  example.disabled = !!input.value
}

function stop() {
  worker?.terminate()
  worker = undefined
  clearInterval(timer)
  pack.textContent = 'Pack HTML'
  pack.classList.add('primary')
  input.readOnly = settings.readOnly = memory.readOnly = false
  clear.disabled = false
  reuse.disabled = !lastSettings
  message.textContent = ''
}

function start() {
  reset()
  if (!input.reportValidity() || !memory.reportValidity()) return

  worker = new Worker(workerURL)
  const started = performance.now()
  const elapsed = () => ((performance.now() - started) / 1000).toFixed(1) + ' s'
  message.textContent = 'Packing…'
  const clock = document.createElement('span')
  clock.ariaHidden = 'true'
  message.append(clock)
  timer = window.setInterval(() => { clock.textContent = ' ' + elapsed() }, 500)
  input.readOnly = settings.readOnly = memory.readOnly = true
  clear.disabled = reuse.disabled = true
  pack.textContent = 'Cancel'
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

input.ondragover = event => {
  if (!event.dataTransfer?.types.includes('Files')) return
  event.preventDefault()
  event.dataTransfer.dropEffect = input.readOnly ? 'none' : 'copy'
  input.classList.toggle('dragging', !input.readOnly)
}

input.ondragleave = () => input.classList.remove('dragging')

input.ondrop = async event => {
  input.classList.remove('dragging')
  const files = event.dataTransfer?.files
  if (!files?.length) return
  event.preventDefault()
  if (input.readOnly || pack.disabled) return

  const file = files[0]
  if (files.length !== 1 || !(file.type === 'text/html' || /\.html?$/i.test(file.name))) {
    error.textContent = 'Drop one HTML file into Input HTML.'
    return
  }

  input.readOnly = pack.disabled = example.disabled = true
  try {
    input.value = await file.text()
    reset()
    input.focus()
  } catch {
    error.textContent = 'Could not read ' + file.name + '.'
  } finally {
    input.readOnly = pack.disabled = false
    example.disabled = !!input.value
  }
}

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

pack.onclick = () => worker ? stop() : start()
reset()

function startLocal(source: string, version: string) {
  document.querySelector('footer a')!.textContent = 'Rustroller' + version
  workerURL = URL.createObjectURL(new Blob([source], { type: 'text/javascript' }))
  pack.disabled = false
}

if (location.protocol === 'file:') {
  const script = document.createElement('script')
  script.src = new URL('../local.js', (document.currentScript as HTMLScriptElement).src).href
  script.onerror = () => { error.textContent = 'Run npm run site to build the local packer.' }
  document.head.append(script)
} else {
  pack.disabled = false
}
