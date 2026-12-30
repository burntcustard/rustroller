# Rustroller

Rustroller packs HTML and JavaScript into a tiny ZIP file for competitions like [Js13kGames](https://Js13kGames.com/). It is a heavily modified port of [Roadroller+, a custom fork](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) of the original [Roadroller](https://github.com/lifthrasiir/roadroller) by [Kang Seonghoon](https://github.com/lifthrasiir), plus a modified version of [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and other [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors).

Rustroller integrates [Zopfli](vendor/zopfli/README.md#how-it-works) into its search so it can compare complete ZIP files. Across [six Js13kGames entries](#benchmarks), the default settings produced [15% smaller ZIP files](#zip-size), [222% faster build times](#build-time) and [21% shorter decode times](#decode-time) on average compared with Roadroller.

## Usage

The simplest way to use Rustroller is to use the CLI to pack an HTML file with one inline or local script.

```sh
npx rustroller index.html
```

Rustroller writes **`packed.zip`** in the working directory. It contains a single `index.html` with the packed JavaScript inline. Use `-o release.zip` to change the archive name or `-o preview.html` to save a browser preview alongside `packed.zip`.

For build scripts, use the [JavaScript API](#javascript-api) or [Rust API](#rust-api). You can also use the [web client](https://burnt.io/rustroller/) if your HTML has a single inline script.

### HTML and JavaScript requirements

Rustroller accepts HTML with one inline script.

```html
<body><script>document.body.textContent = "Hello, Rustroller!"</script>
```

The CLI and both APIs also accept a reference to a local script.

```html
<body><canvas id="c"></canvas><script src="game.min.js"></script>
```

The CLI resolves `game.min.js` relative to the HTML file’s directory. Both APIs and the CLI when reading from stdin use the working directory instead. In either case, the script must be in that directory or a subdirectory.

Rustroller replaces the reference with the packed script. It skips data blocks such as JSON and never downloads scripts. If you have several scripts, bundle them into one first.

For best results, minify your JavaScript first with a tool such as [Terser](https://terser.org/) or [Closure Compiler](https://developers.google.com/closure/compiler). The bundle must run without static imports, exports, `import.meta` or top-level `await`.

The packed page requires a browser that supports logical OR assignment (`||=`, ES2021). The decoder normally runs your code with `eval`, which a Content Security Policy can block.

For scripts without `type="module"`, Rustroller uses a new `<script>` element when the HTML has inline event handlers or the local script uses `defer`. This keeps top-level declarations visible to handlers and preserves `document.currentScript.dataset` during execution.

Inlining removes the original `src` and `defer` attributes and changes the script text. Deferred scripts still run after parsing. Rustroller rejects `async` on external scripts without `type="module"`.

### CLI options

```text
rustroller index.html [options]

  -f, --fast-decode [B] Set a ZIP target in bytes for faster decoding (default 13,312)
                        With -m, force the fast decoder and omit the default limit
                        Write the ZIP and warn if it exceeds the limit
  -h, --help            Show usage and options, then exit
  -m, --memory <MB>     Limit space for prediction cells (default 1024 decimal MB)
                        Successor storage and padding can make the array larger
  -o, --output <file>   Set the archive path if the filename ends in .zip
                        Otherwise, save a copy of the finished HTML to this file
  -O1, -01              Fast parameter search (default, targets under 1 second)
  -O2, -02              Thorough parameter search (targets under 20 seconds)
  -OO                   Infinite search (Ctrl+C saves the best ZIP and parameters)
  -s, --scores <file>   Write search parameters, ZIP sizes and winners as JSON
  -t, --threads <n>     Limit worker threads used for compression (1–256)
                        Default: 0 (use up to 16 based on available CPUs)
  -V, --version         Print the Rustroller version and exit
```

For a longer search, use `-O2` or let `-OO` run until you press **Ctrl+C**. For [faster decoding](#fast-decoding-and-memory-budget), try `npx rustroller index.html --fast-decode`.

The first build saves compression parameters in `rustroller.json` beside the HTML file or in the working directory when reading from stdin. **All search levels reuse saved parameters.** To search again, delete the file, empty it or replace its contents with `{}`.

Use `-` to read HTML from stdin or `--` before a filename starting with a dash. The CLI writes a JSON build summary to stderr and the packed HTML to stdout unless you save it separately.

### JavaScript API

Install Rustroller as a development dependency. In TypeScript, `pack()` accepts `BuildOptions` as its optional second argument and returns a `Promise<BuildResult>`.

```sh
npm install --save-dev rustroller
```

```js
import { pack } from 'rustroller'
import { readFile, writeFile } from 'node:fs/promises'

const page = await readFile('index.html')
const { html, zip, stats } = await pack(page)
await writeFile('preview.html', html)
await writeFile('packed.zip', zip)
console.log(stats.zipBytes, stats.contextBytes)
```

`pack(page, options?)` accepts HTML as a well-formed string or a UTF-8 `Uint8Array`. It resolves local scripts from the working directory and automatically saves and reuses `rustroller.json` there. Calls in the same directory share parameters. The promise resolves to the packed HTML, ZIP and build statistics. Your script chooses where to save the HTML and ZIP.

| Option | Default | Effect |
| --- | --- | --- |
| `memory` | `1024` or automatic with `fastDecode` | Set the [prediction cell budget](#fast-decoding-and-memory-budget) in whole decimal MB. An explicit value fixes the budget. |
| `fastDecode` | `false` | Use `true` to target 13,312 ZIP bytes or a positive whole number for a custom target. With `memory` set, this forces the fast decoder and only a numeric target applies. |
| `optimization` | `1` | Choose `1` for `-O1`, `2` for `-O2` or `'infinite'` for `-OO`. |
| `threads` | `0` | Limit compression threads to 1–256. The default selects up to 16 automatically. |
| `finish` | None | Pass an `AbortSignal` to finish an infinite search and return the best build. For example, `finish: AbortSignal.timeout(60_000)` requests a stop after one minute. |
| `signal` | None | Pass an `AbortSignal` to cancel the call. |

`stats.fastDecode` and `stats.memoryMB` report the selected decoder and budget. `stats.contextBytes` gives the rounded size of the prediction cells. If the ZIP exceeds `stats.zipLimit`, the result includes `stats.warning` and `stats.overLimitBytes`.

### Rust API

`pack_html` leaves parameter storage to the caller. It searches by default and returns the chosen `CompressionParams` in `BuildResult.params`. Pass them back in `BuildOptions` to skip the search on the next build.

```rust
use rustroller::{BuildOptions, pack_html};

fn main() -> Result<(), String> {
    let page = "<script>console.log('Hello, Rustroller!')</script>";
    let mut options = BuildOptions::default();
    let result = pack_html(page, &options)?;
    options.params = Some(result.params);
    let rebuilt = pack_html(page, &options)?;
    println!("{} bytes", rebuilt.zip.len());
    Ok(())
}
```

Set `options.fast_decode = true` to target 13,312 bytes or set `options.zip_limit = Some(11000)` for a custom target. To fix the memory budget, set `options.max_memory_mb` as well. These options work with any search level and with saved compression parameters.

Set `BuildOptions.optimization` to `Optimization::Fast` (default), `Optimization::Thorough` or `Optimization::Infinite`. The two longer searches require a native build. To finish an infinite search, clone `options.stop` before packing and call `stop.store(true, std::sync::atomic::Ordering::Relaxed)` from another thread. The web client uses the fast search.

## Benchmarks

We compared Rustroller, Roadroller and Roadroller+ on an Intel Core Ultra X7 358H laptop in performance mode. For the [six Js13kGames entries](benchmark/README.md#examples), we took the median of five runs per game with each tool’s defaults. Open circles labeled `-f` show Rustroller with `--fast-decode`.

### ZIP size versus build time

Each point shows a Unicorn Mining Co build. Roadroller and Roadroller+ used [10 advzip iterations](benchmark/README.md#roadroller-comparisons) after each search and 8,000 for Optimized rebuilds.

![ZIP size and build time for Unicorn Mining Co. The linear time axis skips 25–135 s and 145–295 s. Rustroller produced 11,847 bytes in 0.84 s at -O1, 11,824 bytes in 19.67 s at -O2 and 11,807 bytes in 300 s at -OO. With `--fast-decode` it produced 12,027 bytes in 0.97 s, 11,983 bytes in 19.68 s and 11,936 bytes in 300 s, respectively. Optimized rebuilds produced 11,805 bytes in 0.08 s by default and 11,935 bytes in 0.07 s with `--fast-decode`.](benchmark/unicorn-mining-co.svg)

### ZIP size

ZIP size includes the HTML, packed script, decoder and ZIP headers. With default settings, Rustroller’s ZIPs were [13.4–18.8% smaller than Roadroller’s](benchmark/README.md#zip-size-by-packer) across the six games. Enabling `--fast-decode` (`-f`) added **179 bytes** per ZIP on average in exchange for faster decode time.

![Median ZIP sizes in bytes for six Js13kGames entries. Rustroller’s ZIPs ranged from 9,260 to 11,847 bytes. With `--fast-decode` they ranged from 9,421 to 12,027 bytes. Both settings produced smaller ZIPs than Roadroller+ and Roadroller on all six games.](benchmark/zip-size.svg)

### Build time

Build time includes a fresh search and ZIP creation. Rustroller achieved [203% faster build times](benchmark/README.md#build-time-by-packer) than Roadroller on average across runs with and without `--fast-decode`.

![Build times for six Js13kGames entries. Rustroller averaged 767–907 ms per game across the five-run medians with and without `--fast-decode`. The two timing sessions differed by 98 ms on average. Roadroller took 2,109–3,385 ms and Roadroller+ took 4,384–7,166 ms.](benchmark/build-time.svg)

### Decode time

Decode time measures how long the browser takes to reconstruct the JavaScript before the game starts running.

Average decode time across [six example games](benchmark/README.md#fast-decoding) was **367 ms** by default and **167 ms** with **`--fast-decode`** (`-f`) enabled.

![Median decode times in milliseconds for six Js13kGames entries in Chromium. Rustroller took 320–457 ms by default and 133–225 ms with `--fast-decode`. Both settings beat Roadroller and Roadroller+ on every game.](benchmark/decode-time.svg)

## Fast decoding and memory budget

With **`--fast-decode`**, Rustroller chooses the decoder and memory budget it expects will decode your game fastest while keeping the ZIP within your size target.

The optional number after `--fast-decode` sets the target in bytes. For example, `--fast-decode 11000` aims for a complete ZIP of **11,000 bytes or fewer**. Without a number, the target is **13,312 bytes**. If no ZIP fits, Rustroller writes the smallest one it found and reports the excess in bytes.

**`-m 64 --fast-decode`** forces the fast decoder at 64 MB. Only an explicit ZIP target can trigger a warning in this case. Pass these options on each build, even when reusing `rustroller.json`.

The default memory budget is 1,024 MB. With `--fast-decode`, Rustroller selected 32 MB for [all six games](benchmark/README.md#choosing-a-memory-budget). It can also choose budgets between the points shown.

![Average ZIP size versus decode time at eight memory budgets. The regular decoder averaged 10,711 bytes and 367 ms at 1,024 MB. At 32 MB the fast decoder averaged 10,890 bytes and 167 ms. Labels include mean peak renderer memory in parentheses.](benchmark/memory.svg)

## How Rustroller differs from Roadroller

Roadroller produces packed JavaScript for a separate compression step. Rustroller packs the script into the HTML and uses [Zopfli](vendor/zopfli/README.md#how-it-works) to compare complete ZIPs. A shorter packed script can produce a larger ZIP if its decoder compresses poorly.

Rustroller makes common JavaScript patterns more consistent and uses clues such as repeated words and matching brackets to predict the next byte. Prediction errors guide the search for better compression parameters.

The decoder always keeps its variables local to avoid conflicts with the game’s code. Its default [memory budget](#fast-decoding-and-memory-budget) is 1,024 MB. Roadroller’s is 150 MiB.

## Development

### Local setup and tests

Install [Rust](https://rust-lang.org/tools/install/), [Cargo](https://doc.rust-lang.org/cargo/getting-started/installation.html) and [Node.js](https://nodejs.org/en/download), then run these commands from the repository root.

```sh
cargo build --release --locked
npm ci
npm test
```

`npm test` checks TypeScript types, runs the Rust tests and verifies the decoder on JavaScript edge cases and six games. The first run downloads the games to `target/fixtures/` and verifies their hashes.

Use `npm run benchmark` to [measure ZIP size and build time](benchmark/README.md) or `npm run test:compatibility` to [test 25 games in Chromium](benchmark/README.md#browser-compatibility).

For Rust formatting and lint checks, run `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.

### Web client

After `npm ci`, build and test the web client from the repository root.

```sh
rustup target add wasm32-unknown-unknown
npm run site
npx playwright-core install chromium --only-shell
npm run test:site
```

To preview the site, open `site/index.html` or serve `target/site/` over HTTP. Set `CHROMIUM` to use an existing browser executable for the tests.

### npm package

Install [pnpm](https://pnpm.io/installation) for the tests, then run these commands from the repository root.

```sh
npm run package
npm run test:package
```

The build creates a tarball for your platform in `dist/`. The tests install and run it offline with npx, npm and pnpm.

The npm package supports x64 and ARM64 on macOS, Linux (glibc 2.28+) and Windows. The x64 binaries require a CPU that supports `x86-64-v3`.

## AI usage

Most of Rustroller’s code was written, ported from JavaScript, or optimised, by AI. A human has at least reviewed every line of code generated by a large language model. AI also generated the comparison graphs from measured ZIP sizes, build times and decode times.

## Credits and licenses

[Kang Seonghoon](https://github.com/lifthrasiir) created [Roadroller](https://github.com/lifthrasiir/roadroller). Rustroller is based on [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) and includes a port of Simon Lydell’s [js-tokens](https://github.com/lydell/js-tokens). Rustroller, Roadroller, Roadroller+ and js-tokens use the [MIT license](LICENSE.txt). The generated decoder is in the public domain.

Rustroller uses a customized [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors). [Jyrki Alakuijala, Lode Vandevenne and contributors](https://github.com/google/zopfli/blob/master/CONTRIBUTORS) developed [Google’s original Zopfli](https://github.com/google/zopfli). See the [Apache 2.0 license](vendor/zopfli/COPYING) and [change notice](vendor/zopfli/NOTICE).
