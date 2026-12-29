# Rustroller

Rustroller packs HTML and JavaScript into a tiny ZIP file for competitions like [Js13kGames](https://Js13kGames.com/). It is a heavily  modified port of [Roadroller+, a custom fork](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) of the original [Roadroller](https://github.com/lifthrasiir/roadroller) by [Kang Seonghoon](https://github.com/lifthrasiir), plus a [heavily modified](vendor/zopfli/README.md#how-it-works) version of [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and other [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors).

Rustroller integrates [Zopfli](vendor/zopfli/README.md#how-it-works) into its search so it can compare complete ZIP files, including the decoder. Across [six Js13kGames entries](#benchmarks), the default settings produced [15% smaller ZIP files](#zip-size), [204% faster build times](#build-time) and [18% shorter decode times](#decode-time) on average compared with Roadroller.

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
  -OO                   Infinite search (Ctrl+C saves the best ZIP and parameters)
  -s, --scores <file>   Write search parameters, ZIP sizes and winners as JSON
  -t, --threads <n>     Limit worker threads used for compression (1–256)
                        Default: 0 (use up to 16 based on available CPUs)
  -V, --version         Print the Rustroller version and exit
```

Use `-` to read HTML from stdin or `--` before a filename starting with a dash.

The first build saves compression parameters in `rustroller.json` beside the HTML file or in the working directory when reading from stdin. **All levels reuse saved parameters.** To search again, delete the file, leave it blank or replace its contents with `{}`.

The default `-O1` search compares several ways to prepare and predict the script. The longer searches refine the strongest models and compare the best refinement with the opening winner using both finished ZIPs.

On the [six benchmark inputs](benchmark/README.md#search-levels), fresh builds averaged 970 ms at `-O1` and 19.71 s at `-O2`. For a given input, `-O1` tries a fixed set of candidates. At `-O2`, Rustroller checks elapsed time between batches. These are targets for small scripts on the benchmark machine. Larger inputs and slower machines can take longer.

`-OO` runs an infinite search. Press **Ctrl+C** once to finish the current batch and save the smallest ZIP found and its compression parameters.

The CLI sends the finished HTML to stdout unless saved separately, and a JSON build summary to stderr. Use `--scores scores.json` for a detailed report. The `rounds` array lists the search rounds used at the chosen level. The `proposals`, `contexts` and `predictors` rounds estimate ZIP bytes. Longer searches add a `refine` round. Its two finalists report their finished ZIP sizes. Other entries show the scores used to select them, before the final Huffman search. Long searches periodically discard older contenders to limit memory use. Each round’s `winner` is the zero-based index into both `params` and `sizes`. Rebuilds with saved parameters have an empty `rounds` array.

For faster decoding, try `--memory 256`. Pass the [memory budget](#choosing-a-memory-budget) on every build. Rustroller recalculates the context width even when reusing saved parameters.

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
| `optimization` | `1` | Choose `1` for `-O1`, `2` for `-O2` or `'infinite'` for `-OO`. |
| `threads` | `0` | Limit compression threads to 1–256. The default selects up to 16 automatically. |
| `finish` | None | Pass an `AbortSignal` to finish an infinite search and return the best build. For example, `finish: AbortSignal.timeout(60_000)` requests a stop after one minute. |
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

Set `BuildOptions.optimization` to `Optimization::Fast` (default), `Optimization::Thorough` or `Optimization::Infinite`. The two longer searches require a native build. To finish an infinite search, clone `options.stop` before packing and call `stop.store(true, std::sync::atomic::Ordering::Relaxed)` from another thread. The web client uses the fast search.

## Benchmarks

We compared Rustroller, Roadroller and Roadroller+ on an Intel Core Ultra X7 358H. For the [six Js13kGames entries](benchmark/README.md#examples), we used each tool’s default settings and took the median of five runs per game.

### ZIP size versus build time

Each point shows the build time and finished ZIP size for Unicorn Mining Co. Roadroller and Roadroller+ used [10 advzip iterations](benchmark/README.md#roadroller-comparisons) after each search and 8,000 for Optimized rebuilds.

![ZIP size and build time for Unicorn Mining Co. The linear time axis skips 25–155 s and 165–295 s. Rustroller produced 11,847 bytes in 1.06 s at -O1, 11,814 bytes in 19.68 s at -O2 and 11,813 bytes in 300 s at -OO. The Optimized rebuild produced 11,811 bytes in 0.13 s.](benchmark/unicorn-mining-co.svg)

### ZIP size

ZIP size counts every byte in the finished archive, including the HTML, the packed game, the JavaScript decoder and the ZIP headers.

Rustroller predicts characters from patterns such as repeated words and nested brackets. It also orders the decoder’s predictor list to give Zopfli longer matches. Rustroller’s ZIPs were [13.4–18.8% smaller than Roadroller’s](benchmark/README.md#zip-size-by-packer).

![Median ZIP sizes in bytes for six Js13kGames entries. Rustroller’s ZIPs ranged from 9,262 to 11,847 bytes. It produced the smallest ZIP for every game, followed by Roadroller+ and Roadroller.](benchmark/zip-size.svg)

### Build time

Build time includes searching for compression parameters from scratch and writing the final ZIP. For Roadroller and Roadroller+, we used JSZip followed by [10 advzip iterations](benchmark/README.md#roadroller-comparisons). Rustroller’s [custom Zopfli](vendor/zopfli/README.md#how-it-works) used four searches of 24 iterations per distinct decoder during ZIP scoring. It reused the best parse to tune the winning page’s Huffman trees and write the ZIP.

Rustroller shared predictions across candidate models and used prediction errors to choose new byte histories. Each decoder search served 257 versions of the game data. Rustroller scored those versions in parallel and wrote the winning stream. Across the six games, Rustroller achieved [172–285% faster build times](benchmark/README.md#build-time-by-packer) than Roadroller.

![Median build times in milliseconds for six Js13kGames entries. Rustroller took 885–1,057 ms, Roadroller took 2,443–3,880 ms and Roadroller+ took 4,979–8,291 ms.](benchmark/build-time.svg)

### Decode time

Decode time measures how long the browser takes to reconstruct the game’s JavaScript from the packed HTML. Timing starts when the decoder runs and stops just before the game code begins executing.

![Median decode times in milliseconds for six Js13kGames entries in Chromium. Rustroller took 342–482 ms and was fastest on all six games.](benchmark/decode-time.svg)

## Choosing a memory budget

`--memory` sets an upper limit for the decoder’s context table in decimal MB. The default is 1,024 MB. For scripts up to 128 KiB, Rustroller can use a smaller table with [direct indexing](benchmark/README.md#direct-indexing-and-block-mapping). Larger budgets can give each predictor more slots, reducing collisions at the cost of more memory and longer decode times. Each ZIP includes only the code for the chosen layout.

![Average decode time rose from 384 ms at 1,024 MB to 437 ms at 2,048 MB and 539 ms at 4,096 MB. Reducing the context budget from 1,024 to 32 MB cut average decode time from 384 to 246 ms and added 124 bytes per ZIP. Peak renderer memory averaged 447 MB at the default and 216 MB at 32 MB.](benchmark/memory.svg)

## How Rustroller differs from Roadroller

### Input and output

Roadroller normally produces packed JavaScript for a separate compression step. Rustroller reads one HTML file, packs its inline or local JavaScript and compresses the resulting page into a ZIP.

### JavaScript preprocessing

Rustroller makes repeated patterns easier to predict. It uses double quotes for simple strings, adds a space before destructuring patterns such as `const {x}=obj` and wraps unambiguous single-line return expressions in parentheses, as in `return(x+y)`.

### Decoder

Both tools keep decoder variables inside a function by default. Roadroller offers `--dirty` to allow globals. Rustroller always keeps those variables local so they stay out of the game’s scope.

### Prediction

Rustroller tracks words, punctuation and nested expressions. For example, it remembers the byte before a call’s opening parenthesis while predicting the arguments. At the closing parenthesis it restores the outer punctuation history and remembers which call just ended. Other predictors use character classes and the last byte seen after one, two or three bytes of matching history. A confident mistake lowers the effective observation count more than a near miss, so the predictor can adapt quickly. The mixer learns how much to trust each predictor as it decodes the program. At all levels it can combine up to three byte histories using the same table of weights.

### Parameter search

All levels measure the savings from a small dictionary to choose two or three initial layouts. Rustroller then compares dictionary sizes and quote handling, tries different ways to track punctuation and enclosing brackets, and tunes the mixer. It uses prediction errors to choose which predictors to replace. Longer searches revisit the dictionary, learning rates and predictor order as the winning model changes.

### ZIP scoring

When the decoder and payload compress separately, Rustroller compares up to 19 layouts with 257 rANS terminal states each at `-O1`. Whole-page compression uses up to seven layouts with 33 states each. Its [custom Zopfli](vendor/zopfli/README.md) searches each decoder with four different seeds and shares the resulting parses across terminal states. It adds the bit counts for the decoder, game data and closing HTML before rounding to bytes. Longer searches screen models with five or nine terminal states. When different predictor orders make identical predictions, Rustroller can compare 2,048 terminal states once for all those orders.

For pages with a separate payload, the [final encoder](vendor/zopfli/README.md#final-zip-pass) tunes the decoder’s Huffman tree and checks whether the payload costs fewer bits using only literals. It writes one stream and verifies that it expands to exactly the selected HTML. Longer searches encode both the opening winner and the best refinement, keeping the opening ZIP on a tie. Rebuilds use the same encoder.

In `--scores`, `screen` shows first-checkpoint sizes at `-O1`. The winning size in `release` includes any final savings. Other entries retain their search sizes. `selectedIterations` reports the original winning checkpoint (24, 48, 72 or 96). `keptFirst` is true when the first checkpoint wins.

### Memory

Roadroller’s default context budget is 150 MiB. Rustroller defaults to 1,024 MB (decimal) for the decoder’s context table. Each entry normally holds a ten-bit prediction and a six-bit count. Zero represents equal odds with no observations, so the browser can use the table immediately. Mixer weights, the game and the block directory for large tables use additional memory. The decoder uses spare cells for successor tables when possible and reserves extra space for them when needed.

## Development

### Local setup and tests

Install [Rust](https://rust-lang.org/tools/install/), [Cargo](https://doc.rust-lang.org/cargo/getting-started/installation.html) and [Node.js](https://nodejs.org/en/download), then run these commands from the repository root.

```sh
cargo build --release --locked
npm ci
npm test
```

`npm test` checks TypeScript types, runs the Rust tests and verifies the decoder against JavaScript edge cases and the six benchmark inputs. The first run downloads the inputs to Git-ignored `target/fixtures/` and checks their SHA-256 hashes. Later runs reuse the verified files.

Use `npm run benchmark` to [measure ZIP size and build time](benchmark/README.md) or `npm run test:compatibility` to [check browser compatibility](benchmark/README.md#browser-compatibility). The compatibility suite builds 25 games at `-O1`, extracts each ZIP and tests an interaction in offline Chromium.

For Rust formatting and lint checks, run `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.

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

## AI usage

Most of Rustroller’s code was written, ported from JavaScript, or optimised, by AI. A human has at least reviewed every line of code generated by a large language model. AI also generated the comparison graphs from measured ZIP sizes, build times and decode times.

## Credits and licenses

[Kang Seonghoon](https://github.com/lifthrasiir) created [Roadroller](https://github.com/lifthrasiir/roadroller). Rustroller is based on [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) and includes a port of Simon Lydell’s [js-tokens](https://github.com/lydell/js-tokens). Rustroller, Roadroller, Roadroller+ and js-tokens use the [MIT license](LICENSE.txt). The generated decoder is in the public domain.

Rustroller uses a customized [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors). [Jyrki Alakuijala, Lode Vandevenne and contributors](https://github.com/google/zopfli/blob/master/CONTRIBUTORS) developed [Google’s original Zopfli](https://github.com/google/zopfli). See the [Apache 2.0 license](vendor/zopfli/COPYING) and [change notice](vendor/zopfli/NOTICE).
