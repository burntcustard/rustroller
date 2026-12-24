# Rustroller

Rustroller packs HTML and JavaScript into a tiny ZIP file for competitions like [js13kGames](https://js13kgames.com/). It’s a heavily modified Rust port of [Roadroller](https://github.com/lifthrasiir/roadroller) by [Kang Seonghoon](https://github.com/lifthrasiir), with improved compression and faster parameter optimization.

Rustroller builds on **Roadroller+**, our name for the [custom fork of Roadroller](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) made for [Unicorn Mining Co](https://js13kgames.com/2026/games/unicorn-mining-co) in js13kGames 2026. Roadroller+ added a hierarchical mixer that learns from byte pairs. It can also refine predictions with secondary symbol estimation (SSE) and use Zopfli to score complete HTML pages during parameter search.

## Usage

[Try Rustroller in your browser](https://burnt.io/rustroller/). Paste HTML or drag an HTML file into **Input HTML**. The page should contain one inline script. Click **Pack HTML**, then download `packed.zip`. The WebAssembly build runs locally in a single worker.

Set the decoder memory limit under **Build options**. To reuse a previous build’s parameters, paste the contents of `rustroller.json` into **Compression parameters**. Leave the field blank to search automatically. Rustroller fills it after a successful build so the next build reuses those parameters. **Clear parameters** to search again.

The CLI also supports local `<script src>` files.

```sh
npx rustroller index.html
```

Rustroller writes **`packed.zip`** in the working directory. It contains a single `index.html` with the packed JavaScript inline. Your source files stay untouched. Use `-o release.zip` to change the archive name or `-o preview.html` to save a copy of the page you can open in a browser.

For example, `index.html` can reference a local JavaScript file.

```html
<body><canvas id="c"></canvas><script src="game.min.js"></script>
```

Rustroller reads `game.min.js` relative to the HTML file and replaces the reference with the packed script. Inline JavaScript works with the same command.

```html
<body><script>document.body.textContent = "Hello, Rustroller!"</script>
```

Use a relative path within the HTML file’s directory or a subdirectory. Rustroller skips data blocks such as JSON and never downloads scripts. If you have several scripts, bundle them into one first.

The first build saves compression parameters in `rustroller.json` beside the HTML file. Later builds in that directory reuse them. To search again, delete the file or replace its contents with `{}`.

To run Rustroller from a build script, use the [JavaScript API](#javascript-api).

## CLI options

```text
rustroller index.html [options]

  -h, --help            Show usage and options, then exit
  -m, --memory <MB>     Limit total memory for the decoder’s two context arrays
                        Default: 1024 MB (decimal)
  -o, --output <file>   Set the archive path if the filename ends in .zip
                        Otherwise, save a copy of the finished HTML to this file
  -s, --scores <file>   Write search parameters, ZIP sizes and winners as JSON
  -t, --threads <n>     Limit worker threads used for compression (1–256)
                        Default: 0 (use up to 16 based on available CPUs)
  -V, --version         Print the Rustroller version and exit
```

For best results, minify your JavaScript first. The bundle must run without static imports, exports, `import.meta` or top-level `await`. The inline decoder normally uses `eval`, which some content security policies block.

For classic scripts, Rustroller uses a fresh script element when the HTML has inline event handlers or the local script uses `defer`. This keeps top-level declarations visible to handlers and preserves `document.currentScript.dataset` during execution. Inlining removes the original `src` and changes the script text. Deferred scripts run after parsing. Rustroller rejects `async` on classic external scripts.

Use `-` to read HTML from stdin or `--` before a filename starting with a dash. With stdin, Rustroller resolves script paths and `rustroller.json` from the working directory. A blank parameter file or `{}` also triggers a fresh search.

The CLI sends the finished HTML to stdout unless saved separately, and a JSON build summary to stderr. For a detailed search report, use `--scores scores.json`. In each search round, `winner` is the zero-based index into both `params` and `sizes` (bytes).

Set `--memory` for builds that need a different limit. Rustroller recalculates the decoder’s context width for the current budget, even when reusing parameters.

## JavaScript API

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

`pack(page, options?)` accepts HTML as a well-formed string or a UTF-8 `Uint8Array`. It resolves local scripts from the working directory and automatically saves and reuses `rustroller.json` there. Calls in the same directory share parameters. The promise returns the packed HTML, ZIP and build statistics in memory. Your script chooses whether to write the HTML and ZIP.

| Option | Default | Effect |
| --- | --- | --- |
| `memory` | `1024` | Set the context budget in whole decimal MB for this build. `stats.contextBytes` gives the size of the two arrays. |
| `threads` | `0` | Limit compression threads to 1–256. The default selects up to 16 automatically. |
| `signal` | None | Pass an `AbortSignal` to cancel the call. |

For CommonJS, use `const { pack } = require('rustroller')`. The package also exports `executable`, the absolute path to the CLI.

## Benchmarks

### Search and rebuild times

![ZIP size & build time for Unicorn Mining Co. Rustroller produced a 12,710-byte ZIP in 1.29 s on the first build and 0.17 s with saved parameters.](benchmark/unicorn-mining-co.svg)

### Default builds

![Median ZIP sizes and build times for Roadroller, Roadroller+ and Rustroller on Unicorn Mining Co (2026 entry), Tiny Yurts (2023 entry), 20461 Dioretsa (2019 entry), Dante (2022 winner), 13th Floor (2024 winner) and Spectral Horn (2026 winner).](benchmark/comparison.svg)

Across these games, Rustroller produced **7.7–12.2% smaller ZIPs** in **54–62% less time** than Roadroller. All three tools ran on an Intel Core Ultra X7 358H with the [same minified inputs](benchmark/README.md#examples). Build times include ZIP creation. Roadroller and Roadroller+ used JSZip followed by [10 advzip iterations](benchmark/README.md#roadroller-comparisons), while Rustroller used its built-in Zopfli.

## Differences to Roadroller

- **Input and output** — Rustroller reads one HTML file, packs its inline or local JavaScript and compresses the resulting page into a ZIP.
- **Decoder** — Temporary variables stay inside a function. The game runs outside it and can access named elements and global variables.
- **Prediction** — Rustroller models words, property names, character classes and the bytes that usually follow a byte or a pair of bytes. The mixer can learn separate weights for each pair among the last three bytes. The decoder reads those bytes once per character and reuses them across all seven bits.
- **Parameter search** — Up to eight deterministic rounds tune predictors, byte histories, learning rates, precision, counts and abbreviations. Rustroller tries predictors individually and in combinations. The last round tries denser histories together with changes to learning rates and confidence, or another set of predictor changes around a simpler decoder. Rustroller checks `surprise` both before choosing histories and when tuning counts. With `surprise` on, even a correct but uncertain prediction can reduce the model’s confidence.
- **ZIP scoring** — Rustroller takes the four distinct pages with the smallest ZIPs from the initial search and tests 33 rANS terminal states per model. It scores all 132 pages with 100 iterations of [customized Zopfli](vendor/zopfli/README.md), then runs 2,000 iterations on the first candidate and all tied winners. It keeps the smallest ZIP across both passes. Saved parameters need just one 2,000-iteration pass.
- **Memory** — Roadroller defaults to 150 MiB and Rustroller to 1024 MB. During packing, Rustroller allocates contexts in 32-entry pages and shares a log-odds table across predictions.

## Development

In Rust, `pack_html` searches for compression parameters by default. It returns the chosen `CompressionParams` in `BuildResult.params`. Pass them back in `BuildOptions` to skip the search on the next build.

```rust
use rustroller::{BuildOptions, pack_html};

let mut options = BuildOptions::default();
let result = pack_html(page, &options)?;
options.params = Some(result.params);
let rebuilt = pack_html(page, &options)?;
```

Install [Rust](https://rust-lang.org/tools/install/), [Cargo](https://doc.rust-lang.org/cargo/getting-started/installation.html) and [Node.js](https://nodejs.org/en/download), then run these commands from the repository root.

```sh
cargo build --release --locked
npm ci
npm test
```

`npm test` checks TypeScript types, runs the Rust tests and verifies the decoder against JavaScript edge cases and all six games. For Rust formatting and lint checks, run `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.

See the [benchmark guide](benchmark/README.md) to compare local builds.

### Browser site

After `npm ci`, build and test the Pages site from the repository root.

```sh
rustup target add wasm32-unknown-unknown
npm run site
npx playwright-core install chromium --only-shell
npm run test:site
```

To preview the site after building, open `site/index.html` directly or serve `target/site/` over HTTP. The browser test uses Chromium to pack HTML, download the ZIP and run an event handler in the extracted page. Set `CHROMIUM` to use an existing browser executable.

The GitHub Pages workflow tests pull requests and deploys the tested site on pushes to `main`. The project inherits the account’s `burnt.io` domain.

### Building and testing the npm package

Install [pnpm](https://pnpm.io/installation) for the tests, then run these commands from the repository root.

```sh
npm run package
npm run test:package
```

The build creates a tarball for your platform in `dist/`. The tests install and run it offline with npx, npm and pnpm.

CI builds and tests one release tarball for x64 and ARM64 on macOS, Linux (glibc 2.28+) and Windows. The x64 binaries require a CPU that supports `x86-64-v3`.

### Publishing to npm

Merging into `main` builds and tests the package. Publishing is manual. For a new release, bump the version in `Cargo.toml`, run `cargo check` and include the updated `Cargo.lock` in the PR.

When ready, select **Actions → Publish to npm → Run workflow** on `main`, or run `gh workflow run publish.yml --ref main`. The workflow waits for CI on that commit and publishes the same tarball that passed all six platform checks.

## AI policy

Most of Rustroller’s code was written, ported from JavaScript, or optimised, by AI. A human has at least reviewed every line of code generated by a large language model. AI also generated the comparison graphs from measured build times and ZIP sizes.

## Credits and licenses

[Kang Seonghoon](https://github.com/lifthrasiir) created [Roadroller](https://github.com/lifthrasiir/roadroller). Rustroller is based on [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) and includes a port of Simon Lydell’s [js-tokens](https://github.com/lydell/js-tokens). Rustroller, Roadroller, Roadroller+ and js-tokens use the [MIT license](LICENSE.txt). The generated decoder is in the public domain.

Rustroller uses a customized [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors). [Jyrki Alakuijala, Lode Vandevenne and contributors](https://github.com/google/zopfli/blob/master/CONTRIBUTORS) developed [Google’s original Zopfli](https://github.com/google/zopfli). See the [Apache 2.0 license](vendor/zopfli/COPYING) and [change notice](vendor/zopfli/NOTICE).

The npm package includes `LICENSE.txt` and `THIRD_PARTY_NOTICES.txt`.
