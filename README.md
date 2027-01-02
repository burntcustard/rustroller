# Rustroller

Rustroller packs HTML and JavaScript into a tiny ZIP file for competitions like [Js13kGames](https://Js13kGames.com/). It is a heavily modified port of [Roadroller+, a fork](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) of the original [Roadroller](https://github.com/lifthrasiir/roadroller) by [Kang Seonghoon](https://github.com/lifthrasiir), plus a modified version of [zopfli-rs](https://github.com/zopfli-rs/zopfli).

Rustroller searches parameter combinations [11.3× as fast](benchmark/README.md#parameter-search-speed) as Roadroller, and builds [up to 11.5× faster with saved parameters](benchmark/README.md#build-times-with-saved-parameters). Compared to Roadroller followed by 10 advzip iterations, Rustroller can produce [16% smaller ZIP files](#zip-size) and cut [decode times by up to 68%](#decode-time).

## Usage

The simplest way to use Rustroller is to use the CLI to pack an HTML file that contains an inline or local script.

```sh
npx rustroller index.html
```

Rustroller writes **`packed.zip`** in the working directory. It contains a single `index.html` with the packed JavaScript inline. Use `-o release.zip` to change the archive name or `-o preview.html` to save a browser preview alongside `packed.zip`.

The [web client](https://burnt.io/rustroller/) accepts HTML with a single inline script. For build scripts, use the [JavaScript API](#javascript-api) or [Rust API](#rust-api).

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

Rustroller replaces the reference with the packed script. It skips data blocks such as JSON and never downloads scripts. Multiple scripts must be bundled into one before packing.

For best results, minify the JavaScript first with a tool such as [Terser](https://terser.org/) or [Closure Compiler](https://developers.google.com/closure/compiler). The bundle must run without static imports, exports, `import.meta` or top-level `await`.

<details>
<summary>How Rustroller handles <code>defer</code>, <code>async</code> and inline event handlers</summary>

For scripts without `type="module"`, Rustroller uses a new `<script>` element when the HTML has inline event handlers or the local script uses `defer`. This keeps top-level declarations visible to handlers and preserves `document.currentScript.dataset` during execution.

Inlining removes the original `src` and `defer` attributes and changes the script text. Deferred scripts still run after parsing. Rustroller rejects `async` on external scripts without `type="module"`.

</details>

### CLI options

```text
rustroller index.html [options]

  -f, --fast-decode [B] Set a ZIP target in bytes for faster decoding (default 13,312)
                        With -m, force the fast decoder and omit the default limit
  -h, --help            Show usage and options, then exit
  -m, --memory <MiB>    Set the decoder memory target in MiB (32–2048, default 512)
  -o, --output <file>   Set the archive path if the filename ends in .zip
                        Otherwise, save a copy of the finished HTML to this file
  -O1, -01              Quick parameter search (~1s, default)
  -O2, -02              Thorough parameter search (~20s)
  -OO                   Infinite search (Ctrl+C saves the best ZIP and parameters)
  -s, --scores <file>   Write search parameters, ZIP sizes and winners as JSON
  -t, --threads <n>     Limit worker threads used for compression (1–256)
                        Default: 0 (one thread per logical CPU)
  -V, --version         Print the Rustroller version and exit
```

The first build saves compression parameters in `rustroller.json` beside the HTML file or in the working directory when reading from stdin. **All search levels reuse saved parameters.** To search again, delete the file, empty it, or replace its contents with `{}`.

Use `-` to read HTML from stdin or `--` before a filename starting with a dash. The CLI writes a JSON build summary to stderr and the packed HTML to stdout unless the HTML is saved separately.

#### Faster decoding with `--fast-decode`

With `--fast-decode`, Rustroller automatically uses spare bytes in the ZIP budget for faster decoding.

```sh
npx rustroller index.html --fast-decode
```

When the input HTML and JavaScript compress well below the ZIP limit, Rustroller prioritises decode speed. As the code grows and the ZIP approaches the limit (default 13,312 B), `--fast-decode` automatically trades speed for better compression.

The [benchmarks](benchmark/README.md#automatic-selection) vary the ZIP limit and average the results across six inputs. Without `--fast-decode`, the ZIPs are below the limit by the amounts shown in the first column and decode in 566 ms on average.

| Bytes below ZIP limit | Extra bytes used by `-f` | Decode time with `-f` |
| ---: | ---: | ---: |
| 2,627 B | 178 B | 270 ms (296 ms saved) |
| 100 B | 88 B | 328 ms (238 ms saved) |
| 65 B | 62 B | 413 ms (153 ms saved) |
| 15 B | 11 B | 517 ms (49 ms saved) |

To set a different [ZIP limit](#fast-decoding-and-memory-target), pass the total number of bytes, for example `--fast-decode 11000`.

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
console.log(stats.zipBytes, stats.tableBytes)
```

`pack(page, options?)` accepts HTML as a well-formed string or a UTF-8 `Uint8Array`. It resolves local scripts from the working directory and automatically saves and reuses `rustroller.json` there. Calls in the same directory share parameters. The promise resolves to the packed HTML, ZIP and build statistics. The calling script controls where the HTML and ZIP are saved.

| JavaScript option | [CLI equivalent](#cli-options) |
| --- | --- |
| `memory` | `--memory` |
| `fastDecode: true` or `fastDecode: 11000` | `--fast-decode` or `--fast-decode 11000` |
| `optimization: 1`, `2` or `'infinite'` | `-O1`, `-O2` or `-OO` |
| `threads` | `--threads` |

Pass an `AbortSignal` to `finish` to end an infinite search and return the best build. For example, `finish: AbortSignal.timeout(60_000)` requests the best build after one minute.

Pass an `AbortSignal` to `signal` to cancel the call and reject the promise.

`stats.fastDecode` and `stats.memoryMiB` report the selected decoder and target. `stats.tableBytes` gives the actual array size in bytes. `stats.contextBytes` gives the rounded size of the prediction cells. If the ZIP exceeds `stats.zipLimit`, the result includes `stats.warning` and `stats.overLimitBytes`.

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

| Rust option (`BuildOptions`) | [CLI equivalent](#cli-options) |
| --- | --- |
| `max_memory_mib: Some(64)` | `--memory 64` |
| `fast_decode: true` | `--fast-decode` |
| `zip_limit: Some(11000)` | `--fast-decode 11000` |
| `optimization: Optimization::Quick`, `Thorough` or `Infinite` | `-O1`, `-O2` or `-OO` |
| `threads` | `--threads` |

Setting `zip_limit` enables fast decoding on its own. With `max_memory_mib` set, only an explicit `zip_limit` applies.

The two longer searches require a native build. To finish either early and return the best build, clone `options.stop` before packing and call `stop.store(true, std::sync::atomic::Ordering::Relaxed)` from another thread.

## Benchmarks

The benchmarks compare Rustroller, Roadroller and Roadroller+ on Linux with an AMD Ryzen 7 5800X3D and 32 GB of RAM. Results for each of the [six Js13kGames entries](benchmark/README.md#examples) use the median of five fresh builds per tool with default settings. Open circles show Rustroller with `--fast-decode`.

### ZIP size versus build time

Each point shows a Unicorn Mining Co build. Roadroller and Roadroller+ use [10 advzip iterations](benchmark/README.md#roadroller-comparisons) after each search and 8,000 for Optimized rebuilds.

![ZIP size and build time for Unicorn Mining Co on a Ryzen 7 5800X3D. The linear time axis skips 35–180 s and 190–295 s. Rustroller produced 11,767 bytes in 0.82 s at -O1, 11,761 bytes in 19.73 s at -O2 and 11,760 bytes in 300 s at -OO. With --fast-decode it produced 11,942 bytes in 0.76 s at -O1, 11,919 bytes in 19.72 s at -O2 and 11,904 bytes in 300 s at -OO. Optimized rebuilds produced 11,760 bytes in 0.06 s by default and 11,904 bytes in 0.04 s with --fast-decode.](benchmark/unicorn-mining-co.svg)

### ZIP size

ZIP size includes the HTML, packed script, decoder and ZIP headers. With default settings, Rustroller’s ZIPs are [13.4–19% smaller than Roadroller’s](benchmark/README.md#zip-size-by-packer) across the six games. Enabling `--fast-decode` adds **178 bytes** per ZIP on average for faster decoding.

![ZIP sizes in bytes for 6 Js13kGames entries. Roadroller squares span 10,900–14,124 bytes and Roadroller+ diamonds span 10,545–13,653 bytes. Rustroller ranges from 9,215–11,767 bytes by default (filled circles) and 9,377–11,942 bytes with --fast-decode (open circles). The lowest value in each row is bold.](benchmark/zip-size.svg)

### Build time

Build time includes a fresh search and ZIP creation. Rustroller’s default and `--fast-decode` builds average [381% faster build times](benchmark/README.md#build-time-by-packer) than Roadroller.

![Build times in milliseconds for 6 Js13kGames entries. Roadroller squares span 3,048–4,890 ms and Roadroller+ diamonds span 6,215–10,052 ms. Rustroller rings show the mean of the five-run medians with and without --fast-decode, ranging from 575–959 ms. The two modes differ by 52 ms on average. The lowest value in each row is bold.](benchmark/build-time.svg)

### Decode time

Decode time measures how long the browser takes to reconstruct the JavaScript before the game starts running.

Average decode time across [six example games](benchmark/README.md#fast-decoding) is **565 ms** by default and **269 ms** with **`--fast-decode`** enabled.

![Chrome decode times in milliseconds for 6 Js13kGames entries. Roadroller squares span 574–950 ms and Roadroller+ diamonds span 723–1,071 ms. Rustroller ranges from 505–711 ms by default (filled circles) and 224–342 ms with --fast-decode (open circles). The lowest value in each row is bold.](benchmark/decode-time.svg)

## Fast decoding and memory target

With **`--fast-decode`**, Rustroller tries both the fast and regular decoders at memory targets from 32 to 2,048 MiB, starting with the [fastest estimated combinations](benchmark/README.md#automatic-selection). It keeps the first ZIP that fits the target. If none fits, it writes the smallest ZIP it found and reports the excess in bytes.

The shaded line shows six-game averages as the ZIP target gets tighter. All six games use the fast decoder at 13,312 B. At the tightest target, all six use the regular decoder.

![ZIP size versus decode time for six games on the Ryzen 7 5800X3D. The 512 MiB default averages 10,685 B and 566 ms. Automatic --fast-decode ranges from 10,682 B and 603 ms at the tightest target to 10,863 B and 270 ms at the 13,312 B target. Positions are rounded to the nearest 10 ms and 10 B.](benchmark/memory.svg)

Use `-m` to [target a decoder array size](benchmark/README.md#choosing-a-memory-target) from **32 to 2,048 MiB** (default **512 MiB**). Rustroller picks the closest available size including successor storage and padding, so the array can be larger or smaller than requested. The array stays below 2 GiB. Total browser memory varies.

Use `-m 64` for the regular decoder or `-f -m 64` for the fast decoder. With `-m`, only an explicit ZIP target can trigger a size warning.

Pass these options on each build, even when reusing `rustroller.json`. Check `fastDecode` and `memoryMiB` in the CLI JSON summary or the JavaScript API’s `stats` to see which settings Rustroller used.

## How Rustroller differs from Roadroller

### HTML input and ZIP output

Roadroller normally produces packed JavaScript that you put back into the page and compress separately. Rustroller reads an HTML file, packs its inline or local script and writes a ZIP containing the finished page. This lets Rustroller include the surrounding HTML in every ZIP comparison.

### JavaScript preprocessing

Rustroller gives common JavaScript patterns a consistent spelling so the predictor sees the same sequence of bytes more often. For example, it uses double quotes for simple strings, adds a space before destructuring patterns such as `const {x}=obj` and wraps unambiguous single-line return expressions in parentheses, as in `return(x+y)`.

### Dictionary compression

Both packers replace repeated words with single-byte markers. Rustroller also looks for frequent punctuation pairs such as `=>` and `&&`. It tries assigning similar markers to words used in similar places. For example, if `width` and `height` often follow `canvas.`, giving their markers the same first few bits makes those bits easier to predict after `canvas.`.

### Predicting JavaScript

Roadroller predicts bits using patterns in previously decoded bytes. Rustroller also tracks words, punctuation and nested expressions. In `draw(x, color(r,g,b), y)`, the commas inside `color` belong to a different argument list from the commas inside `draw`. When the inner call ends, Rustroller restores the outer punctuation history and remembers which call just ended.

### Parameter search

Roadroller tunes settings such as the number of abbreviations, the learning rate and which earlier bytes to use for prediction. Rustroller tests combinations of byte histories and JavaScript patterns, sharing predictions between candidates that need the same calculations. At `-O2` and `-OO`, it uses prediction errors to identify which predictors to replace and tests combinations of promising changes.

### Choosing the smallest ZIP

Roadroller estimates how large the packed JavaScript will be after compression. Rustroller uses estimates to narrow the search, then compares complete ZIPs using its [custom Zopfli encoder](crates/zopfli/README.md#how-it-works). A shorter packed script can lose if its decoder compresses poorly. For a typical game, Rustroller compresses the decoder once and reuses that work to compare 257 ways of encoding the same game data at `-O1`.

### Decoder variables

Both tools keep decoder variables inside a function by default. Roadroller offers `--dirty` to allow global variables. Rustroller always keeps decoder variables local so they cannot overwrite variables in the game.

### Decoder memory and speed

Roadroller defaults to a 150 MiB budget for prediction contexts. Rustroller’s default [memory target](#fast-decoding-and-memory-target) is 512 MiB for the whole prediction array, including successor storage and padding. With `--fast-decode`, Rustroller starts with the fast decoder at 32 MiB and tries other memory targets and both decoders if the ZIP is too large. As the code grows and the ZIP approaches the size limit (13,312 bytes by default), Rustroller gradually trades decode speed for better compression.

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

The build creates a tarball for the current platform in `dist/`. The tests install and run it offline with npx, npm and pnpm.

The npm package supports x64 and ARM64 on macOS, Linux (glibc 2.28+) and Windows. The x64 binaries require a CPU that supports `x86-64-v3`.

## AI usage

Most of Rustroller’s code was written, ported from JavaScript, or optimised, by AI. A human has at least reviewed every line of code generated by a large language model. AI also generated the comparison graphs from measured ZIP sizes, build times and decode times.

## Credits and licenses

[Kang Seonghoon](https://github.com/lifthrasiir) created [Roadroller](https://github.com/lifthrasiir/roadroller). Rustroller is based on [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) and includes a port of Simon Lydell’s [js-tokens](https://github.com/lydell/js-tokens). Rustroller, Roadroller, Roadroller+ and js-tokens use the [MIT license](LICENSE.txt). The generated decoder is in the public domain.

Rustroller uses a customized [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors). [Jyrki Alakuijala, Lode Vandevenne and contributors](https://github.com/google/zopfli/blob/master/CONTRIBUTORS) developed [Google’s original Zopfli](https://github.com/google/zopfli). See the [Apache 2.0 license](crates/zopfli/COPYING) and [change notice](crates/zopfli/NOTICE).
