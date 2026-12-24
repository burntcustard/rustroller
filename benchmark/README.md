# Local benchmarks

With Rust, Cargo and Node.js 26+ installed, run `npm ci` once from the repository root. Use `npm run benchmark` for fresh results. To compare a change on the same machine, save a baseline first.

```sh
npm run benchmark -- --save before
# Make your changes
npm run benchmark -- --compare before
```

The table shows changes in ZIP bytes, median wall time and decoder memory. Negative values mean smaller or faster builds. It also flags changed HTML or ZIP bytes even when the size matches. Use the same machine, fixtures, options and run count. Repeat close results on an idle machine.

## Benchmark options

The release CLI runs in a fresh temporary directory for each build, so it searches from scratch without touching your saved parameters. Timings include writing the ZIP and parameters but exclude compilation and validation.

| Argument | Effect |
| --- | --- |
| `unicorn-mining-co`, `tiny-yurts`, `dioretsa` | Select one or more games. Omit to run all three. |
| `--runs N` | Run each case N times, rotating the order. Report the median of three runs by default. |
| `--threads N` | Limit worker threads per build. Benchmarks default to eight for consistency. Use `0` for the CLI’s automatic limit. |
| `--memory MB` | Set the browser decoder’s context budget in decimal MB (default 1024). |
| `--browser` | Check offline rendering in Chromium and click a button wired to a deferred script. |
| `--save NAME` | Save a new snapshot in Git-ignored `target/benchmark/`. Choose a fresh name each time. `cargo clean` removes snapshots. |
| `--compare NAME` | Show changes relative to a saved snapshot. Combine with `--save` to keep the new results too. |
| `-h`, `--help` | Show usage and exit. |

```sh
npm run benchmark -- unicorn-mining-co --runs 1
npm run benchmark -- tiny-yurts dioretsa --threads 4
npm run benchmark -- --help
```

Every build checks ZIP structure, CRC, extracted HTML and decoder memory. With two or more runs, the benchmark also compares HTML and ZIP hashes and memory use across builds. For each game it captures the JavaScript passed to `eval` and compares its syntax tree with the input using Acorn.

Only use trusted examples. For browser checks, point `CHROMIUM` at your executable or install the shell with `npx playwright-core install chromium --only-shell`, then run `npm run benchmark -- --runs 1 --browser`. The browser checks run outside the timed builds.

## Roadroller comparisons

For [Roadroller](https://www.npmjs.com/package/roadroller/v/2.1.0) and the [Roadroller fork](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0), we inserted the packed script into the HTML, created a ZIP with JSZip at DEFLATE level 9 and ran `advzip -z -4 -i 10 packed.zip` (AdvanceCOMP 2.1). We used the same ZIP steps for the original script without packing. The two Optimized Roadroller builds used saved parameters and 8,000 advzip iterations, matching [Unicorn Mining Co’s release build](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L297-L311). Rustroller created its own ZIP.

In the first chart, each Roadroller optimization level combines one recorded CLI run (Node.js seed 1) with the median of five ZIP runs on its exact output. The fork used [Unicorn Mining Co’s build options](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L130-L148), including decoder globals, SSE, a 2,000 MB memory limit and Zopfli scoring of the wrapped HTML during search.

The three-game chart shows median ZIP sizes and build times from five fresh builds per tool and game, rotating the order. Each packer used its default build options without saved compression parameters. Both Roadroller versions used Node.js seeds 1–5. Timings include ZIP creation and recompression.

Both charts use the same fresh Rustroller measurements. We rotated the current build with two earlier builds to limit the effect of changes in machine speed. The Optimized point for Unicorn Mining Co uses the median of five more builds in the same directory with the generated `rustroller.json`. Each rebuild skipped the search and produced a byte-identical ZIP.

To reproduce Rustroller’s five-run medians with the `x86-64-v3` build and automatic threading, run this command on the same machine.

```sh
npm run benchmark -- --runs 5 --threads 0
```

## Examples

Each game has an `index.html` that loads its minified `input.js` with `<script src="input.js"></script>`. The benchmark runs `rustroller index.html` on a temporary copy of both files.

| Example | Source of the two files |
|---|---|
| [Unicorn Mining Co](unicorn-mining-co/) | [Search build](https://github.com/burntcustard/unicorn-mining-co/tree/ff08937991bb036a15b62ff2c6c7b0398f950486) outputs `dist/minified.js` and `dist/roadroller-wrapper.html`. Replace the packing script tag with the one above. The [competition parameters](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/roadroller-args.js) are for the Roadroller fork. |
| [Tiny Yurts](tiny-yurts/) | [Vite plugin](https://github.com/burntcustard/tiny-yurts/tree/ba6423b477e9d46699f032f16cf89487a98a3e20) writes `dist/minified.js`. Use the HTML before packing and replace the inline script with the external script tag. |
| [20461 Dioretsa](dioretsa/) | [Build](https://github.com/burntcustard/20461-dioretsa/tree/b6cac7b4fd55685eae3ed7bddd930c8ccb01fe07) outputs `dist/main.min.js`. Append the external script tag to `src/index.html`. |
