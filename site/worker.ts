interface Rustroller extends WebAssembly.Exports {
  memory: WebAssembly.Memory
  input(length: number): number
  pack(): number
  output(): number
  output_len(): number
}

self.onmessage = async ({ data }) => {
  try {
    const { instance } = await WebAssembly.instantiateStreaming(fetch('rustroller.wasm'))
    const wasm = instance.exports as Rustroller
    const request = new TextEncoder().encode(JSON.stringify(data))
    // Both calls can grow memory, so take a fresh view after each one.
    const pointer = wasm.input(request.length)
    new Uint8Array(wasm.memory.buffer, pointer, request.length).set(request)
    const length = wasm.pack()
    const bytes = new Uint8Array(wasm.memory.buffer, wasm.output(), wasm.output_len())
    const result = JSON.parse(new TextDecoder().decode(bytes.subarray(0, length)))
    if (!result.error) result.zip = new Blob([bytes.subarray(length)], { type: 'application/zip' })
    self.postMessage(result)
  } catch (error) {
    self.postMessage({ error: 'Rustroller could not finish. ' + error })
  }
}
