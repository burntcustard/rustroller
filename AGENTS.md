# Working on Rustroller

Optimise for a working page in the smallest complete ZIP. A shorter rANS payload can compress worse. Preserve output bytes and speed during refactors. Report intentional trade-offs for each input.

Avoid “we” in the README. Describe what Rustroller does and what the benchmarks show directly.

Never use bullet points or middle dots as separators. Use whitespace between chart values such as ZIP size and build time.

Always display byte counts as whole numbers, including averages and differences. Calculate with full precision, then round to the nearest byte for display, with ties away from zero.

For durations over 100 seconds, round to the nearest whole second for display.

Use at most two decimal places on graphs, including labels, descriptions and alt text. Omit trailing decimal zeros in graphs and benchmark results. Write `0.7 s` and `18 s` instead of `0.70 s` and `18.00 s`.

Calculate medians, averages and differences at full precision, then round each final value for display. Use those same rounded values to position points and draw connecting lines. For example, all points labeled 300 s must share the same x-coordinate on a build time axis.

## Terminology

Use these terms consistently in the UI, CLI help, documentation and code comments.

- **Build options** (`BuildOptions`) are controls the user sets for a build, such as the decoder memory target or the number of compression threads.
- **Compression parameters** (`CompressionParams`) are values Rustroller tunes automatically, such as learning rates and context selectors. The CLI and npm API save them in `rustroller.json` for faster rebuilds.
- **Build result** (`BuildResult`) contains the packed HTML and ZIP. In Rust, pass `result.params` back through `options.params` to reuse the chosen compression parameters.
- Use **Roadroller** for [Kang Seonghoon’s original project](https://github.com/lifthrasiir/roadroller) and **Roadroller+** for [the version built for Js13kGames 2026](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0).
- Use **options** and **parameters** when the context is clear. Use `BuildOptions` and `BuildResult` in both Rust and TypeScript. Name values `options`, `result` and `params`. Keep the per-build memory target and derived context width out of `rustroller.json`.

## Design choices

- Prefer measured defaults over extra modes or flags. Search automatically when `rustroller.json` is missing, blank or `{}`. All levels reuse saved parameters otherwise. Keep the optimization level out of `rustroller.json`.
- Compression parameters need no backwards compatibility between releases before v1.0.0 or across major versions. Do not add aliases, migrations or fallback logic for obsolete parameters in those cases. Keep rebuilds working with parameters saved by the current version.
- The CLI resolves scripts and parameters beside the HTML. Stdin and the npm API use the working directory. Even `pack()` can write parameters there. Experiment in temporary directories.
- Keep compression in Rust and tooling in TypeScript. Node.js runs the tools directly. Prefer low-level dependencies and keep npm runtime dependencies at zero.
- Do not specify Node.js versions in the README or any other documentation.
- Assume developers and users are on the latest version of Chrome or Firefox and that sites hosting packed pages allow `eval`. Leave browser support requirements, JavaScript feature compatibility notes and Content Security Policy warnings out of user documentation. Document input restrictions that affect what Rustroller can pack.
- Separate functions with blank lines. Explain constraints, remove commented-out code and extend existing tests before adding new ones.

## Code that must stay in sync

- On success, `npm/index.ts` expects HTML on stdout and one JSON summary on stderr. Keep CLI help and README options aligned.
- Keep `model.rs` and `rans.rs` bit-for-bit consistent with the decoder in `render.rs`, including selector order and rounding. If the payload alphabet or delimiters change, check that `crates/zopfli/src/deflate.rs` still recognises the payload.
- When changing compression parameters, review `CompressionParams::can_reuse`. Check that shared predictions give the same result as computing them from scratch.
- Use estimates to choose trials. Compare complete ZIPs to choose the winner. For a fixed set of trials, thread count must not affect the result.
- Drive exploration by candidate count. Keep `-OO` running until stopped, then return the smallest verified ZIP. The five-minute cutoff belongs in the benchmark runner.

## Checking changes

For an explicit README chart refresh, run `npm run benchmark -- dante --update-charts` with the requested input IDs, or omit the IDs for all six. This runs five trials per mode with automatic thread count, verifies Chromium interactions, saves both snapshots with browser medians and updates the three Js13kGames SVGs and README alt text. Check the diff. Comparison prose and benchmark tables remain separate.

Run `npm ci` once, then `npm test`. See [Development](README.md#development) for Rust checks. The suite runs each benchmark input once and compares syntax trees with Acorn. For HTML or decoder changes, run `npm run benchmark -- --browser` and check affected interactions manually. A painted canvas cannot verify event handlers.

Whenever a change could affect performance or ZIP size, rerun the benchmarks for all six inputs and update the README charts, their alt text, the comparison figures and the tables in `benchmark/README.md` in the same change. Compare on the same machine with identical inputs and options. Choose a fresh snapshot name.

Describe build speed comparisons as “X% faster build times”. Calculate X as `(baseline time / Rustroller time - 1) × 100`. For the overall comparison, use the two mean build times.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser --save before
# Make the change
npm run benchmark -- --runs 5 --threads 0 --browser --compare before
```

[Benchmarks](benchmark/README.md) use fresh directories and default to eight threads. Build snapshots stay in ignored `target/benchmark/`. Keep the browser tables separately. All charts use the same five-run medians for the CLI defaults (`--threads 0`). For Unicorn Mining Co, also time five fresh `-O2` builds and one five-minute `-OO` search. For the Optimized point, time five rebuilds in the same directory using the [best saved parameters](benchmark/unicorn-mining-co/optimized.json) from `-OO` or a longer search. Keep that file in sync with the chart. Verify that each ZIP is byte-identical to the build that supplied the parameters and use the median rebuild time.

## Distribution and charts

- Keep shared npm metadata in the root `package.json`. `npm/package.json` sets the CommonJS boundary and distribution files. `tools/package.ts` copies public fields, the Cargo version and the root README. Keep linked assets in the staging list.
- Verify with `npm run package` and `npm run test:package`. CI tests one tarball on x64 and ARM64 across Linux and Windows. The separate macOS workflow tests that tarball on both architectures after CI passes on `main`. npm checks OS and CPU independently, so include every combination.
- Publishing is manual. `publish.yml` uses npm trusted publishing and downloads the `npm-package` artifact from the successful `ci.yml` push for the exact `main` commit. Keep publishing permissions out of CI.
- For the first release, use `npm run release` locally with GitHub CLI and npm signed in. Add the `npm` GitHub environment restricted to `main`. Just before the next release, run `npm trust github --file=publish.yml --env=npm --allow-publish` from the root. [npm requires a first trusted publish within two days](https://docs.npmjs.com/trusted-publishers/).
- Use measured results. Package Roadroller and Roadroller+ outputs with JSZip and 10 advzip iterations. Use 8,000 iterations for their Optimized points. Rustroller creates its own ZIP.
- Keep the SVGs 1,216 px wide with 24 px margins. Match header and legend positions across the Js13kGames charts. Use consistent text colors and grid lines, 38 px titles, 24 px legends, 20 px subtitles and axis titles, and 18 px labels. Preview the charts together at README width.
- Keep the Unicorn Mining Co time axis linear with labeled gaps for long intervals without data. Give every visible second the same width.
- Keep separate Js13kGames charts in `benchmark/zip-size.svg`, `benchmark/build-time.svg` and `benchmark/decode-time.svg`. Show ZIP sizes in bytes and both times in milliseconds.
- For `benchmark/memory.svg`, halve the decoder memory target from 2,048 to 32 MiB. At each setting, use fresh `-O1` builds and average the medians across all six inputs for decode time, peak renderer memory and ZIP size difference in bytes from the 512 MiB default.
- Use the same markers in every plot and legend so readers can distinguish tools without color. Use blue squares for Roadroller (`#415aa6`), yellow diamonds for Roadroller+ (`#EECC33`) and orange circles for Rustroller (`#D34516`), in that order.
