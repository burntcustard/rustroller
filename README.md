# Rustroller

Rustroller packs HTML and JavaScript into a tiny ZIP file for competitions like [js13kGames](https://js13kgames.com/). It’s a heavily modified Rust port of [Roadroller](https://github.com/lifthrasiir/roadroller) by [Kang Seonghoon](https://github.com/lifthrasiir). With default settings, Rustroller produced smaller ZIPs in less time than Roadroller on [all six benchmark games](#default-builds).

Rustroller builds on **Roadroller+**, a [custom fork of Roadroller](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) made for [Unicorn Mining Co](https://js13kgames.com/2026/games/unicorn-mining-co) in js13kGames 2026. That Roadroller fork added a hierarchical mixer that learns from byte pairs. It can also refine predictions with secondary symbol estimation (SSE) and use Zopfli to score complete HTML pages during parameter search.

## Usage

The simplest way to use Rustroller is to use the CLI to pack an HTML file with one inline or local script.

```sh
npx rustroller index.html
```

Rustroller writes **`packed.zip`** in the working directory. It contains a single `index.html` with the packed JavaScript inline. Use `-o release.zip` to change the archive name or `-o preview.html` to save a browser preview alongside `packed.zip`.

Use the [JavaScript API](#javascript-api) to run Rustroller from a build script. Or use the [web client](https://burnt.io/rustroller/) if your HTML has a single inline script.

### Input HTML

All three options accept HTML with one inline script.

```html
<body><script>document.body.textContent = "Hello, Rustroller!"</script>
```

The CLI and JavaScript API also accept a reference to a local script.

```html
<body><canvas id="c"></canvas><script src="game.min.js"></script>
```

The CLI resolves `game.min.js` relative to the HTML file’s directory. The JavaScript API and the CLI when reading from stdin use the working directory instead. In either case, the script must be in that directory or a subdirectory.

Rustroller replaces the reference with the packed script. It skips data blocks such as JSON and never downloads scripts. If you have several scripts, bundle them into one first.

For best results, minify your JavaScript first. The bundle must run without static imports, exports, `import.meta` or top-level `await`. The inline decoder normally uses `eval`, which some content security policies block.

For scripts without `type="module"`, Rustroller uses a new `<script>` element when the HTML has inline event handlers or the local script uses `defer`. This keeps top-level declarations visible to handlers and preserves `document.currentScript.dataset` during execution.

Inlining removes the original `src` and `defer` attributes and changes the script text. Deferred scripts still run after parsing. Rustroller rejects `async` on external scripts without `type="module"`.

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

Use `-` to read HTML from stdin or `--` before a filename starting with a dash.

The first build saves compression parameters in `rustroller.json` beside the HTML file or in the working directory when reading from stdin. Later builds in that directory reuse them. To search again, delete the file, leave it blank or replace its contents with `{}`.

The CLI sends the finished HTML to stdout unless saved separately, and a JSON build summary to stderr. Use `--scores scores.json` for a detailed report. During a fresh search, each round’s `winner` is the zero-based index into both `params` and `sizes` (bytes). Rebuilds with saved parameters skip the search and have an empty `rounds` array.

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

`pack(page, options?)` accepts HTML as a well-formed string or a UTF-8 `Uint8Array`. It resolves local scripts from the working directory and automatically saves and reuses `rustroller.json` there. Calls in the same directory share parameters. The promise resolves to the packed HTML, ZIP and build statistics. Your script chooses where to save the HTML and ZIP.

| Option | Default | Effect |
| --- | --- | --- |
| `memory` | `1024` | Set the context budget in whole decimal MB for this build. `stats.contextBytes` gives the size of the two arrays. |
| `threads` | `0` | Limit compression threads to 1–256. The default selects up to 16 automatically. |
| `signal` | None | Pass an `AbortSignal` to cancel the call. |

For CommonJS, use `const { pack } = require('rustroller')`. The package also exports `executable`, the absolute path to the CLI.

## Benchmarks

### Search and rebuild times

![ZIP size & build time for Unicorn Mining Co. Rustroller produced a 12,710-byte ZIP in 1.32 s on the first build and 0.15 s with saved parameters.](benchmark/unicorn-mining-co.svg)

Roadroller and Roadroller+ used [10 advzip iterations](benchmark/README.md#roadroller-comparisons) (8,000 for Optimized). Rustroller’s Optimized build used one Zopfli pass with 2,000 iterations. Open-ended `-OO` searches with Roadroller and Roadroller+ were stopped after five minutes.

### Default builds

![Median ZIP sizes and build times for Roadroller, Roadroller+ and Rustroller on Unicorn Mining Co (2026 entry), Tiny Yurts (2023 entry), 20461 Dioretsa (2019 entry), Dante (2022 winner), 13th Floor (2024 winner) and Spectral Horn (2026 winner).](benchmark/comparison.svg)

Across these games, Rustroller produced **7.7–12.2% smaller ZIPs** in **55–63% less time** than Roadroller. We compared the medians of five fresh builds per tool and game on an Intel Core Ultra X7 358H with the [same minified inputs](benchmark/README.md#examples). Build times include ZIP creation. For these default builds, Roadroller and Roadroller+ used JSZip followed by [10 advzip iterations](benchmark/README.md#roadroller-comparisons), while Rustroller used its built-in Zopfli.

## Differences to Roadroller

- **Input and output** — Roadroller normally produces packed JavaScript for a separate compression step. Rustroller reads one HTML file, packs its inline or local JavaScript and compresses the resulting page into a ZIP.
- **Decoder** — Both tools keep decoder variables inside a function by default. Roadroller offers `--dirty` to allow globals. Rustroller always keeps those variables local so they stay out of the game’s scope.
- **Prediction** — Rustroller can group characters by class, track runs of letters and distinguish words after a dot, as in `player.score`. It also models what follows a byte or byte pair. The mixer can learn separate weights for all three pairs among the last three bytes and reuse that history across all seven bits of the next byte.
- **Parameter search** — Up to eight deterministic rounds tune predictors, byte histories, learning rates, precision, counts and abbreviations. Rustroller tries predictors individually and in combinations. If the leading model uses character classes, the final round tries denser histories alongside changes to learning rates and confidence. Otherwise it tries more predictor combinations. Rustroller tests `surprise` both before choosing histories and when tuning counts. With `surprise` on, even a correct but uncertain prediction can lower a context’s observation count, making it adapt faster.
- **ZIP scoring** — Rustroller ranks complete pages by ZIP size using one iteration of [customized Zopfli](vendor/zopfli/README.md). It keeps up to four distinct pages and tests 33 rANS terminal states per page, scoring up to 132 candidates at 100 iterations each. The first candidate and all candidates tied for the smallest ZIP advance to 2,000 iterations. Rustroller keeps the smallest ZIP across both passes. Saved builds skip the search and compare checkpoints within one 2,000-iteration pass.
- **Memory** — Roadroller’s default context budget is 150 MiB. Rustroller defaults to 1,024 MB (decimal) for the decoder’s two context arrays. During packing, Rustroller uses 32-entry pages for sparse context tables and shares a log-odds table across predictions.

## Development

In Rust, `pack_html` resolves local scripts from the working directory and leaves parameter storage to the caller. It searches by default and returns the chosen `CompressionParams` in `BuildResult.params`. Pass them back in `BuildOptions` to skip the search on the next build.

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

CI builds one release tarball for x64 and ARM64 on macOS, Linux (glibc 2.28+) and Windows. The x64 binaries require a CPU that supports `x86-64-v3`.

CI cross-compiles both macOS binaries on Linux with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) and tests the tarball on Linux and Windows. After CI passes on `main`, the separate **macOS** workflow tests the same tarball and runs the native test suite on Intel and Apple Silicon Macs. Publishing can proceed even if either Mac runner is unavailable or its tests fail.

### Publishing to npm

Merging into `main` builds and tests the package. Publishing is manual. For a new release, bump the version in `Cargo.toml`, run `cargo check` and include the updated `Cargo.lock` in the PR.

For the first release, sign in to the GitHub CLI and npm, then run `npm run release` from the exact commit pushed to `main`. Use `npm run release -- --dry-run` to preview the package.

Once npm trusted publishing is configured, select **Actions → Publish to npm → Run workflow** on `main`, or run `gh workflow run publish.yml --ref main`. Both release paths wait for CI on that commit and publish the exact tarball it tested.

## AI policy

Most of Rustroller’s code was written, ported from JavaScript, or optimised, by AI. A human has at least reviewed every line of code generated by a large language model. AI also generated the comparison graphs from measured build times and ZIP sizes.

## Credits and licenses

[Kang Seonghoon](https://github.com/lifthrasiir) created [Roadroller](https://github.com/lifthrasiir/roadroller). Rustroller is based on [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0) and includes a port of Simon Lydell’s [js-tokens](https://github.com/lydell/js-tokens). Rustroller, Roadroller, Roadroller+ and js-tokens use the [MIT license](LICENSE.txt). The generated decoder is in the public domain.

Rustroller uses a customized [zopfli-rs](https://github.com/zopfli-rs/zopfli) by [Carol Nichols](https://github.com/carols10cents) and [contributors](https://github.com/zopfli-rs/zopfli/graphs/contributors). [Jyrki Alakuijala, Lode Vandevenne and contributors](https://github.com/google/zopfli/blob/master/CONTRIBUTORS) developed [Google’s original Zopfli](https://github.com/google/zopfli). See the [Apache 2.0 license](vendor/zopfli/COPYING) and [change notice](vendor/zopfli/NOTICE).

The npm package includes `LICENSE.txt` and `THIRD_PARTY_NOTICES.txt`.
