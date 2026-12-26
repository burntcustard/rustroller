# Rustroller

Rustroller packs HTML and JavaScript into a tiny ZIP file for competitions like [Js13kGames](https://Js13kGames.com/). It’s a heavily modified Rust port of [Roadroller](https://github.com/lifthrasiir/roadroller) by [Kang Seonghoon](https://github.com/lifthrasiir). With default settings, Rustroller produced smaller ZIPs in less time than Roadroller on [all six benchmark games](#zip-size).

Rustroller builds on **Roadroller+**, a [custom fork of Roadroller](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) made for [Unicorn Mining Co](https://Js13kGames.com/2026/games/unicorn-mining-co) in Js13kGames 2026. That Roadroller fork added a hierarchical mixer that learns from byte pairs. It can also refine predictions with secondary symbol estimation (SSE) and use Zopfli to score complete HTML pages during parameter search.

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

For best results, minify your JavaScript first. The bundle must run without static imports, exports, `import.meta` or top-level `await`. The inline decoder uses logical OR assignment (`||=`, ES2021). It normally uses `eval`, which some content security policies block.

For scripts without `type="module"`, Rustroller uses a new `<script>` element when the HTML has inline event handlers or the local script uses `defer`. This keeps top-level declarations visible to handlers and preserves `document.currentScript.dataset` during execution.

Inlining removes the original `src` and `defer` attributes and changes the script text. Deferred scripts still run after parsing. Rustroller rejects `async` on external scripts without `type="module"`.

### CLI options

```text
rustroller index.html [options]

  -h, --help            Show usage and options, then exit
  -m, --memory <MB>     Limit total memory for the decoder’s context table
                        Default: 1024 MB (decimal)
  -o, --output <file>   Set the archive path if the filename ends in .zip
                        Otherwise, save a copy of the finished HTML to this file
  -O1, -01              Fast parameter search (default, targets under 1 second)
  -O2, -02              Thorough parameter search (targets under 20 seconds)
  -OO                   Search for up to 5 minutes
  -s, --scores <file>   Write search parameters, ZIP sizes and winners as JSON
  -t, --threads <n>     Limit worker threads used for compression (1–256)
                        Default: 0 (use up to 16 based on available CPUs)
  -V, --version         Print the Rustroller version and exit
```

Use `-` to read HTML from stdin or `--` before a filename starting with a dash.

The first build saves compression parameters in `rustroller.json` beside the HTML file or in the working directory when reading from stdin. **All levels reuse saved parameters.** To search again at a different level, delete the file, leave it blank or replace its contents with `{}`.

Both longer searches start with the `-O1` ZIP and keep it unless they find a smaller one. The time targets are for [games around 13 KB](benchmark/README.md#search-levels). Rustroller checks the time between batches, so the input and hardware affect how much work fits and when the build finishes.

The CLI sends the finished HTML to stdout unless saved separately, and a JSON build summary to stderr. Use `--scores scores.json` for a detailed report. Every fresh search runs `proposals`, `contexts` and `predictors`. Longer searches add a `refine` round with the fast result and each contender rebuilt as a complete ZIP. Each round’s `winner` is the zero-based index into both `params` and `sizes` (bytes). Rebuilds with saved parameters have an empty `rounds` array.

For faster decoding, try [`--memory 256`](#choosing-a-memory-budget). Pass the budget on every build. Rustroller recalculates the context width even when reusing saved parameters.

When upgrading to 0.9.0, clear `rustroller.json` before the first build. The predictor now adjusts to the size of each error, so `missCap` is no longer a valid parameter.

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
| `memory` | `1024` | Set the context budget in whole decimal MB for this build. `stats.contextBytes` gives the size of the context table. |
| `optimization` | `1` | Choose `1` for `-O1`, `2` for `-O2` or `'max'` for `-OO`. |
| `threads` | `0` | Limit compression threads to 1–256. The default selects up to 16 automatically. |
| `signal` | None | Pass an `AbortSignal` to cancel the call. |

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

Set `BuildOptions.optimization` to `Optimization::Fast` (default), `Optimization::Thorough` or `Optimization::Max`. The timed searches require a native build. The web client uses the fast search.

When updating Rust callers to 0.9.0, add `optimization` to explicit `BuildOptions` initializers. In `CompressionParams` initializers, remove `miss_cap` and use empty vectors for the new `context_selectors` and `dictionary_order` fields. Remove the `Abbreviations`, `Confidence`, `Neighbours` and `Tune` variants from matches on `Phase`.

## Benchmarks

We compared Rustroller, Roadroller and Roadroller+ on an Intel Core Ultra X7 358H. For the [six Js13kGames entries](benchmark/README.md#examples), we used each tool’s default settings and took the median of five runs per game.

### ZIP size versus build time

Each point shows the build time and finished ZIP size for one build of Unicorn Mining Co. All three tools had five minutes for `-OO`. Roadroller and Roadroller+ used [10 advzip iterations](benchmark/README.md#roadroller-comparisons) after each search and 8,000 for Optimized rebuilds.

Rustroller’s `-OO` search saved 97 bytes over `-O1`. The Optimized rebuild reused the `-OO` parameters and took 0.07 s.

![ZIP size and build time for Unicorn Mining Co. The linear time axis skips 25–155 s and 165–295 s. Rustroller produced 12,009 bytes in 0.57 s at -O1, 11,957 bytes in 15.95 s at -O2 and 11,912 bytes in 300 s at -OO. Rebuilding the smallest ZIP took 0.07 s.](benchmark/unicorn-mining-co.svg)

### ZIP size

ZIP size counts every byte in the finished archive, including the HTML, the packed game, the JavaScript decoder and the ZIP headers.

Rustroller uses patterns in the code, such as repeated words and nested brackets, to predict which characters come next. It compares complete ZIPs because a slightly longer script can compress better. Rustroller produced the smallest ZIP for every game, [12.4–17.7% smaller than Roadroller’s](benchmark/README.md#zip-size-by-packer).

![Median ZIP sizes in bytes for six Js13kGames entries. Rustroller produced the smallest ZIP for every game, followed by Roadroller+ and Roadroller.](benchmark/zip-size.svg)

### Build time

Build time includes searching for compression parameters from scratch and writing the final ZIP. For Roadroller and Roadroller+, we used JSZip followed by [10 advzip iterations](benchmark/README.md#roadroller-comparisons). Rustroller’s [custom Zopfli](vendor/zopfli/README.md#how-it-works) screened candidates at 100 iterations each and used 2,000 iterations per finalist.

The iteration counts aren’t directly comparable. For each finalist, Rustroller compressed the game data once during the final pass and ran eight searches of 250 iterations on the much shorter decoder. Rustroller also reused predictions across candidates and tested them in parallel, taking [81–83% less time to build](benchmark/README.md#build-time-by-packer) than Roadroller.

![Median build times in milliseconds for six Js13kGames entries. Rustroller took 462–652 ms, Roadroller took 2,443–3,880 ms and Roadroller+ took 4,979–8,291 ms.](benchmark/build-time.svg)

### Decode time

Decode time measures how long the browser takes to reconstruct the game’s JavaScript from the packed HTML. Timing starts when the decoder runs and stops just before the game code begins executing.

Rustroller stores each prediction and its observation count together and caches the results of common calculations. It was fastest on all six games in Chromium. [Average decode time](benchmark/README.md#decode-time-by-packer) was 367 ms for Rustroller, 473 ms for Roadroller and 632 ms for Roadroller+.

![Median decode times in milliseconds for six Js13kGames entries in Chromium. Rustroller decoded every game fastest, followed by Roadroller and Roadroller+.](benchmark/decode-time.svg)

## Choosing a memory budget

`--memory` limits the decoder’s context table in decimal MB. Smaller tables touch fewer memory pages during decoding, but more predictions have to share entries. This can increase ZIP size.

For the smallest ZIPs, start with the default of 1,024 MB. For [faster startup](benchmark/README.md#choosing-a-memory-budget), `--memory 256` saved 96 ms on average for 19 extra bytes per game.

![Rustroller at six context budgets. Reducing the budget from 1,024 to 256 MB cut average decode time from 367 to 271 ms and peak renderer memory from 582 to 338 MB.](benchmark/memory.svg)

## How Rustroller differs from Roadroller

- **Input and output** — Roadroller normally produces packed JavaScript for a separate compression step. Rustroller reads one HTML file, packs its inline or local JavaScript and compresses the resulting page into a ZIP.
- **Decoder** — Both tools keep decoder variables inside a function by default. Roadroller offers `--dirty` to allow globals. Rustroller always keeps those variables local so they stay out of the game’s scope.
- **Prediction** — Rustroller tracks words, punctuation and nested expressions. For example, it remembers the byte before a call’s opening parenthesis while predicting the arguments. At the closing parenthesis it restores the outer punctuation history and remembers which call just ended. Other predictors use character classes and the last byte seen after one, two or three bytes of matching history. A confident mistake lowers the effective observation count more than a near miss, so the predictor can adapt quickly. The mixer learns how much to trust each predictor as it decodes the program.
- **Parameter search** — Rustroller tests four dictionary sizes with and without a separate model for quoted text. It pairs three sets of byte histories with 13 ways to track patterns such as punctuation and enclosing brackets. It then tunes the mixer’s history, learning rates, observation counts and the order of the predictors in the decoder. Longer searches use prediction errors to choose which predictors to replace. They also test which words to abbreviate and which single-byte marker to assign to each word.
- **ZIP scoring** — Rustroller ranks complete pages by ZIP size using one iteration of [customized Zopfli](vendor/zopfli/README.md). It keeps up to four distinct pages and encodes 33 rANS terminal states per page in batches, scoring up to 132 candidates at 100 iterations each. The first candidate and all candidates tied for the smallest ZIP advance to 2,000 iterations. Rustroller keeps the smallest ZIP across both passes. Saved builds skip parameter search and use the same 2,000-iteration budget. For typical games, Zopfli splits this budget into eight independently seeded searches on the decoder and compresses the payload once. The reported `selectedIterations` identifies the winning checkpoint across those searches. A value of 100 sets `keptFirst` even when the final pass refined that checkpoint’s Huffman tree.
- **Memory** — Roadroller’s default context budget is 150 MiB. Rustroller defaults to 1,024 MB (decimal) for the decoder’s context table. Each entry normally holds a ten-bit prediction and a six-bit count. Zero represents equal odds with no observations, so the browser can use the table immediately. Mixer weights, the prediction cache and the game itself use additional memory.

## Development

### Local setup and tests

Install [Rust](https://rust-lang.org/tools/install/), [Cargo](https://doc.rust-lang.org/cargo/getting-started/installation.html) and [Node.js](https://nodejs.org/en/download) (24.x from 24.19.0, or 26.5.0 and later), then run these commands from the repository root.

```sh
cargo build --release --locked
npm ci
npm test
```

`npm test` checks TypeScript types, runs the Rust tests and verifies the decoder against JavaScript edge cases and all six games. For Rust formatting and lint checks, run `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.

See the [benchmark guide](benchmark/README.md) to compare local builds.

### Web client

After `npm ci`, build and test the Pages site from the repository root.

```sh
rustup target add wasm32-unknown-unknown
npm run site
npx playwright-core install chromium --only-shell
npm run test:site
```

To preview the site after building, open `site/index.html` directly or serve `target/site/` over HTTP. The browser test uses Chromium to pack HTML, download the ZIP and run an event handler in the extracted page. Set `CHROMIUM` to use an existing browser executable.

The GitHub Pages workflow tests pull requests and deploys the tested site on pushes to `main`. The project inherits the account’s `burnt.io` domain.

### npm package

Install [pnpm](https://pnpm.io/installation) for the tests, then run these commands from the repository root.

```sh
npm run package
npm run test:package
```

The build creates a tarball for your platform in `dist/`. The tests install and run it offline with npx, npm and pnpm.

CI builds one release tarball for x64 and ARM64 on macOS, Linux (glibc 2.28+) and Windows. The x64 binaries require a CPU that supports `x86-64-v3`.

CI cross-compiles both macOS binaries on Linux with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) and tests the tarball on Linux and Windows. After CI passes on `main`, the separate **macOS** workflow tests the same tarball and runs the native test suite on Intel and Apple Silicon Macs. Publishing can proceed even if either Mac runner is unavailable or its tests fail.

### Publishing to npm

Merging into `main` builds and tests the package. Publishing is manual. For a new release, bump the version in `Cargo.toml`, run `cargo check` and include the updated `Cargo.lock` in the PR.

For the first release, sign in to the GitHub CLI and npm, then run `npm run release` from the exact commit pushed to `main`. Use `npm run release -- --dry-run` to preview the package.

Once npm trusted publishing is configured, select **Actions → Publish to npm → Run workflow** on `main`, or run `gh workflow run publish.yml --ref main`. Both release paths wait for CI on that commit and publish the exact tarball it tested.

## Use of AI

Most of Rustroller’s code was written, ported from JavaScript, or optimised, by AI. A human has at least reviewed every line of code generated by a large language model. AI also generated the comparison graphs from measured ZIP sizes, build times and decode times.

## Credits and licenses

[Kang Seonghoon](https://github.com/lifthrasiir) created [Roadroller](https://github.com/lifthrasiir/roadroller). Rustroller is based on [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) and includes a port of Simon Lydell’s [js-tokens](https://github.com/lydell/js-tokens). Rustroller, Roadroller, Roadroller+ and js-tokens use the [MIT license](LICENSE.txt). The generated decoder is in the public domain.

Rustroller uses a customized [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors). [Jyrki Alakuijala, Lode Vandevenne and contributors](https://github.com/google/zopfli/blob/master/CONTRIBUTORS) developed [Google’s original Zopfli](https://github.com/google/zopfli). See the [Apache 2.0 license](vendor/zopfli/COPYING) and [change notice](vendor/zopfli/NOTICE).

The npm package includes `LICENSE.txt` and `THIRD_PARTY_NOTICES.txt`.
