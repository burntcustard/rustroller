# Local benchmarks

With [Rust, Cargo and Node.js](../README.md#local-setup-and-tests) installed, run `npm ci` once from the repository root. Use `npm run benchmark` for fresh results. To compare a change on the same machine, save a baseline first.

```sh
npm run benchmark -- --save before
# Make your changes
npm run benchmark -- --compare before
```

The comparison table shows changes in ZIP bytes, median build time and the decoder’s context table size. It flags changed HTML or ZIP bytes even when the size matches. Negative values mean smaller or faster builds. When you select multiple games, the build and browser tables give each game’s median equal weight in the mean. Use the same machine, fixtures, options and run count. Repeat close results on an idle machine.

## Benchmark options

The release CLI runs in a fresh temporary directory for each build, so it searches from scratch without touching your saved parameters. Timings include writing the ZIP and parameters but exclude compilation and validation.

| Argument | Effect |
| --- | --- |
| `unicorn-mining-co`, `tiny-yurts`, `dioretsa`, `dante`, `13th-floor`, `spectral-horn` | Select one or more games. Omit to run all six. |
| `-O1`, `-O2`, `-OO` | Select the fast (default), thorough or five-minute search. The aliases `-01` and `-02` also work. |
| `--runs N` | Build each game N times, rotating the order, and report the median. With `--browser`, also time N launches per game. Defaults to three runs at `-O1` and one at `-O2` or `-OO`. |
| `--threads N` | Limit worker threads per build. Benchmarks default to eight for consistency. Use `0` for the CLI’s automatic limit. |
| `--memory MB` | Set the browser decoder’s context budget in decimal MB (default 1024). |
| `--browser` | Check offline startup and interactions in Chromium, then measure decoding, first contentful paint, the second frame after load and, on Linux, peak renderer memory. |
| `--save NAME` | Save a new build snapshot in Git-ignored `target/benchmark/`. Browser measurements print separately. Choose a fresh name each time. `cargo clean` removes snapshots. |
| `--compare NAME` | Show changes relative to a saved snapshot. Combine with `--save` to keep the new results too. |
| `-h`, `--help` | Show usage and exit. |

```sh
npm run benchmark -- unicorn-mining-co --runs 1
npm run benchmark -- unicorn-mining-co --threads 0 -O2
npm run benchmark -- unicorn-mining-co --threads 0 -OO
npm run benchmark -- tiny-yurts dioretsa --threads 4
npm run benchmark -- --runs 5 --threads 0 --browser
npm run benchmark -- --runs 5 --threads 0 --browser --memory 256
npm run benchmark -- dante 13th-floor spectral-horn --runs 1 --browser
npm run benchmark -- --help
```

Every build checks ZIP structure, CRC, extracted HTML and decoder memory. For each game it captures the JavaScript passed to `eval` and compares its syntax tree with the input using Acorn. Repeated runs require identical HTML, ZIP hashes and memory use. Timed searches can finish different numbers of batches, so use separate runs to compare those results if the hashes differ.

Only use trusted examples. For browser checks, point `CHROMIUM` at your executable or install the shell with `npx playwright-core install chromium --only-shell`, then run `npm run benchmark -- --runs 1 --browser`. Browser checks run outside the timed builds. The deferred button example always uses `-O1` and only checks correctness.

The interaction checks use the exact pages from the ZIPs. They start and pause Dante, start 13th Floor, select a level in Spectral Horn and exercise a deferred button handler. For timings the benchmark opens a separate copy in a fresh offline page for each run. It marks the start of the decoder and the instant it passes the reconstructed script to `eval`. Both paint and frame times start at navigation. First contentful paint can include a title or a menu. The page starts counting animation frames in its load handler and records the second callback, giving the game a chance to draw. Neither measure guarantees that the game will respond to input yet.

On Linux the benchmark reads the largest renderer `VmHWM` from `/proc` after the second frame, with one page open. This resident memory peak includes the browser renderer and the game. The context table size reported by the CLI is the exact allocation for the decoder’s prediction and count data alone. Both measurements use decimal MB.

## Rustroller 0.9.0 results

The six ZIPs totaled **65,071 bytes** with the CLI defaults on an Intel Core Ultra X7 358H running Linux. We rotated the game order over five fresh builds per game and timed five more builds using each game’s saved compression parameters.

| Game | ZIP bytes | Fresh build (ms) | Rebuild (ms) |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 12,009 | 573 | 69 |
| Tiny Yurts | 10,998 | 652 | 84 |
| 20461 Dioretsa | 9,374 | 462 | 58 |
| Dante | 10,641 | 470 | 58 |
| 13th Floor | 11,282 | 572 | 75 |
| Spectral Horn | 10,767 | 466 | 60 |
| **Mean per game** | **10,845.2** | **533** | **67** |

Single-threaded builds and builds with automatic threading produced identical ZIPs, HTML and saved compression parameters for all six games.

With automatic threading, the CLI’s peak resident memory during a rebuild averaged 68 MB. We measured the CLI separately with GNU `time` on Linux, taking the median of three rebuilds per game. With saved parameters, up to four workers predict different columns in parallel. Each needs its own working table.

We rotated the game order over five offline launches per game in headless Chromium 160.0.8195.19 at 960 × 600. We added timing marks to a copy of the HTML extracted from each ZIP. First paint means first contentful paint. The last column includes the game and browser renderer.

| Game | Decode (ms) | First paint (ms) | Second frame (ms) | Contexts (MB) | Peak renderer (MB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 357 | 1,080 | 1,091 | 1,020 | 647 |
| Tiny Yurts | 457 | 500 | 501 | 1,020 | 590 |
| 20461 Dioretsa | 323 | 340 | 344 | 1,020 | 515 |
| Dante | 328 | 404 | 618 | 1,020 | 587 |
| 13th Floor | 401 | 504 | 506 | 1,020 | 574 |
| Spectral Horn | 332 | 408 | 414 | 1,020 | 581 |
| **Mean per game** | **367** | **539** | **579** | **1,020** | **582** |

The decoder packs a prediction and count into each zero-initialized entry. It writes only to entries it uses, so the entire context table need not be resident during startup. We used these six games to tune the predictors and search. Results on other scripts, browsers and hardware will vary.

### Search levels

Both `-O2` and `-OO` start with the complete `-O1` ZIP. They use prediction errors to choose which byte histories to replace. A predictor can combine the current word, nearby punctuation, enclosing brackets and bytes that followed similar text earlier in the script. The search also changes which words get a dictionary entry and which marker each word gets. Rustroller keeps a change only when it produces a smaller complete ZIP.

`-O2` runs up to 48 batches with an 18-second budget to leave room to finish within 20 seconds. `-OO` continues for up to five minutes. It tries larger groups of dictionary edits, more widely spaced learning rates and new byte histories for the mixer. If the best ZIP uses no dictionary, the search spends fewer batches on abbreviations. Both levels check the elapsed time between batches and include the initial build. Larger inputs and slower machines can take longer.

We timed one fresh build per game at each longer level, with five runs for Unicorn Mining Co at `-O2`. Its five ZIPs were identical. The table uses their median time. The last column shows the extra savings from `-OO` over `-O2`.

| Game | `-O1` bytes | `-O2` bytes | `-O2` build | `-OO` bytes | Extra bytes saved |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 12,009 | 11,957 | 15.95 s | 11,912 | 45 |
| Tiny Yurts | 10,998 | 10,947 | 17.37 s | 10,907 | 40 |
| 20461 Dioretsa | 9,374 | 9,335 | 13.21 s | 9,292 | 43 |
| Dante | 10,641 | 10,619 | 13.99 s | 10,604 | 15 |
| 13th Floor | 11,282 | 11,255 | 16.69 s | 11,245 | 10 |
| Spectral Horn | 10,767 | 10,728 | 12.62 s | 10,714 | 14 |
| **Mean per game** | **10,845.2** | **10,806.8** | **14.97 s** | **10,779** | **27.8** |
| **Total** | **65,071** | **64,841** | | **64,674** | **167** |

The five-minute search for Unicorn Mining Co took 299.53 seconds. Five rebuilds using its saved parameters reproduced the same ZIP, with a median time of 74 ms.

We opened each level’s packed page five times in offline Chromium at 1,024 MB. These five launches reused the same build, including for the five-minute search. Peak memory includes the renderer and game. All three levels decoded each game faster than [Roadroller at its default settings](#decode-time-by-packer). The Optimized rebuilds used the saved `-OO` parameters and produced exactly the same HTML as `-OO`, so they share its decode times.

| Game | `-O1` decode | `-O2` decode | `-OO` decode | `-O1` peak | `-O2` peak | `-OO` peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 357 ms | 345 ms | 350 ms | 647 MB | 614 MB | 625 MB |
| Tiny Yurts | 457 ms | 446 ms | 457 ms | 590 MB | 580 MB | 586 MB |
| 20461 Dioretsa | 323 ms | 341 ms | 322 ms | 515 MB | 549 MB | 505 MB |
| Dante | 328 ms | 333 ms | 335 ms | 587 MB | 583 MB | 577 MB |
| 13th Floor | 401 ms | 406 ms | 415 ms | 574 MB | 598 MB | 603 MB |
| Spectral Horn | 332 ms | 345 ms | 346 ms | 581 MB | 584 MB | 585 MB |
| **Mean per game** | **367 ms** | **369 ms** | **371 ms** | **582 MB** | **585 MB** | **580 MB** |

### Choosing a memory budget

Use `--memory` on every build, or set `memory` in the JavaScript API. The default 1,024 MB produced the smallest ZIP on each game. At 256 MB the extra cost ranged from 13 to 28 bytes. At 128 MB it ranged from 21 to 45 bytes.

We ran five fresh `-O1` builds per game at each setting. Each game’s median has equal weight in the averages. The context table is the decoder’s allocation. Peak renderer memory includes the game and only counts resident pages. The ZIP difference is relative to 1,024 MB.

| Budget (MB) | Contexts (MB) | Total ZIP bytes | Extra bytes per game | Build (ms) | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 1,020 | 65,071 | 0 | 533 | 367 | 539 | 582 |
| 512 | 504 | 65,137 | 11 | 712 | 315 | 485 | 444 |
| 500 | 500 | 65,160 | 14.8 | 679 | 303 | 473 | 428 |
| 256 | 252 | 65,183 | 18.7 | 730 | 271 | 443 | 338 |
| 250 | 244 | 65,206 | 22.5 | 683 | 261 | 431 | 330 |
| 128 | 126 | 65,250 | 29.8 | 672 | 239 | 410 | 274 |
| 64 | 64 | 65,465 | 65.7 | 646 | 215 | 387 | 221 |
| 32 | 32 | 65,741 | 111.7 | 640 | 209 | 381 | 214 |
| 16 | 15.8 | 66,333 | 210.3 | 622 | 199 | 371 | 204 |
| 8 | 8 | 67,208 | 356.2 | 629 | 199 | 371 | 199 |
| 1 | 1 | 71,704 | 1,105.5 | 618 | 185 | 356 | 195 |

The number of contexts per predictor grows in powers of two. A fresh search can drop one predictor to double the available contexts for the remaining predictors. A rebuild keeps the saved predictors and adjusts the width of their tables. To tune for a new budget, start a fresh search by clearing `rustroller.json`.

#### ZIP bytes by game and memory budget

| Game | 1,024 MB | 512 MB | 500 MB | 256 MB | 250 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 12,009 | 12,013 | 12,016 | 12,022 | 12,027 | 12,032 | 12,064 | 12,109 |
| Tiny Yurts | 10,998 | 11,014 | 11,027 | 11,026 | 11,036 | 11,043 | 11,095 | 11,162 |
| 20461 Dioretsa | 9,374 | 9,383 | 9,385 | 9,389 | 9,395 | 9,402 | 9,429 | 9,468 |
| Dante | 10,641 | 10,649 | 10,651 | 10,656 | 10,658 | 10,662 | 10,690 | 10,736 |
| 13th Floor | 11,282 | 11,298 | 11,300 | 11,305 | 11,305 | 11,321 | 11,370 | 11,410 |
| Spectral Horn | 10,767 | 10,780 | 10,781 | 10,785 | 10,785 | 10,790 | 10,817 | 10,856 |
| **Total** | **65,071** | **65,137** | **65,160** | **65,183** | **65,206** | **65,250** | **65,465** | **65,741** |

We checked ZIP extraction with Info-ZIP, Python’s `zipfile` and libarchive at 1,024, 500 and 250 MB. Five rebuilds per game averaged 67, 72 and 74 ms respectively.

#### Rebuilds with saved `-OO` parameters

You can try a smaller budget without repeating the five-minute search. We reused each game’s 1,024 MB `rustroller.json` at four budgets and rotated the builds over five more Chromium launches per game. The 1,024 MB row is the reference for this separate run.

| Budget (MB) | Total ZIP bytes | Extra bytes per game | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 64,674 | 0 | 367 | 541 | 579 |
| 512 | 64,759 | 14.2 | 309 | 479 | 437 |
| 256 | 64,805 | 21.8 | 266 | 436 | 332 |
| 128 | 64,899 | 37.5 | 242 | 414 | 271 |

## Roadroller comparisons

For [Roadroller](https://www.npmjs.com/package/roadroller/v/2.1.0) and [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0), we inserted the packed script into the HTML, created a ZIP with JSZip at DEFLATE level 9 and ran `advzip -z -4 -i 10 packed.zip` (AdvanceCOMP 2.1). We used the same ZIP steps for the original script without packing. The Optimized builds of Roadroller and Roadroller+ used saved parameters and 8,000 advzip iterations, matching [Unicorn Mining Co’s release build](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L297-L311). Rustroller created its own ZIP.

In the Unicorn Mining Co chart, each optimization level for Roadroller and Roadroller+ combines one recorded CLI run (Node.js seed 1) with the median of five ZIP runs on its exact output. Roadroller+ used [Unicorn Mining Co’s build options](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L130-L148), including decoder globals, SSE, a 2,000 MB memory limit and Zopfli scoring of the wrapped HTML during search.

We also timed the three Optimized pages from that chart in rotation. Over five Chromium launches each, median decode time was 464 ms for Roadroller, 1,378 ms for Roadroller+ and 346 ms for Rustroller.

The three Js13kGames charts and the tables below show medians from five fresh builds per tool and game. Each packer used its default build options without saved compression parameters. Roadroller and Roadroller+ used Node.js seeds 1–5. Rustroller used automatic threading with rotating game order. We averaged the six game medians before rounding times to the nearest millisecond.

All charts share the same Rustroller `-O1` measurements. In the Unicorn Mining Co chart each tool had a five-minute budget for `-OO`. Rustroller’s Optimized point uses the median of five rebuilds in the same directory with the `rustroller.json` from `-OO`.

To reproduce Rustroller’s five-run medians with the `x86-64-v3` build and automatic threading, run this command on the same machine.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser
```

### ZIP size by packer

| Game | Roadroller (bytes) | Roadroller+ (bytes) | Rustroller (bytes) |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 14,124 | 13,653 | 12,009 |
| Tiny Yurts | 13,360 | 12,841 | 10,998 |
| 20461 Dioretsa | 10,900 | 10,545 | 9,374 |
| Dante | 12,167 | 11,862 | 10,641 |
| 13th Floor | 13,161 | 12,762 | 11,282 |
| Spectral Horn | 12,295 | 11,959 | 10,767 |
| **Mean per game** | **12,667.8** | **12,270.3** | **10,845.2** |

### Build time by packer

Build times include ZIP creation and recompression.

| Game | Roadroller | Roadroller+ | Rustroller |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 3,009 ms | 5,958 ms | 573 ms |
| Tiny Yurts | 3,880 ms | 8,291 ms | 652 ms |
| 20461 Dioretsa | 2,530 ms | 5,020 ms | 462 ms |
| Dante | 2,797 ms | 5,566 ms | 470 ms |
| 13th Floor | 3,008 ms | 5,805 ms | 572 ms |
| Spectral Horn | 2,443 ms | 4,979 ms | 466 ms |
| **Mean per game** | **2,945 ms** | **5,937 ms** | **533 ms** |

### Decode time by packer

We extracted the HTML from each default ZIP and opened it once in a fresh offline Chromium page. We rotated the game order over five rounds. We measured Rustroller separately from Roadroller and Roadroller+ on the same machine. Rustroller produced five identical ZIPs per game. We timed each decoder from the start of the packed script until it passed the reconstructed source to `eval`. This excludes ZIP extraction, game execution and painting.

| Game | Roadroller | Roadroller+ | Rustroller |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 459 ms | 657 ms | 357 ms |
| Tiny Yurts | 639 ms | 797 ms | 457 ms |
| 20461 Dioretsa | 405 ms | 544 ms | 323 ms |
| Dante | 460 ms | 615 ms | 328 ms |
| 13th Floor | 480 ms | 625 ms | 401 ms |
| Spectral Horn | 393 ms | 552 ms | 332 ms |
| **Mean per game** | **473 ms** | **632 ms** | **367 ms** |

## Examples

Each game has an `index.html` that loads its minified `input.js` with `<script src="input.js"></script>`. The benchmark runs `rustroller index.html` on a temporary copy of both files.

| Example | Source of the two files |
|---|---|
| [Unicorn Mining Co](unicorn-mining-co/) | [Search build](https://github.com/burntcustard/unicorn-mining-co/tree/ff08937991bb036a15b62ff2c6c7b0398f950486) outputs `dist/minified.js` and `dist/roadroller-wrapper.html`. Replace the packing script tag with the one above. The [competition parameters](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/roadroller-args.js) are for Roadroller+. |
| [Tiny Yurts](tiny-yurts/) | [Vite plugin](https://github.com/burntcustard/tiny-yurts/tree/ba6423b477e9d46699f032f16cf89487a98a3e20) writes `dist/minified.js`. Use the HTML before packing and replace the inline script with the external script tag. |
| [20461 Dioretsa](dioretsa/) | [Build](https://github.com/burntcustard/20461-dioretsa/tree/b6cac7b4fd55685eae3ed7bddd930c8ccb01fe07) outputs `dist/main.min.js`. Append the external script tag to `src/index.html`. |

### Js13kGames overall winners

These MIT-licensed examples use the competition repositories at the authors’ submission revisions. Each directory includes the original license. We stopped the builds before Roadroller and omitted music. The benchmarks use the adapted inputs, so ZIP sizes can differ from the submitted games.

| Winner | Source and preparation |
|---|---|
| [Dante](dante/) ([2022](https://Js13kGames.com/2022/games/dante)) | [Salvatore Previti’s submission](https://github.com/Js13kGames/dante/tree/a3b10a9c3e2ac3950ae432f8f8e4c501b19b938e). Omit the music module and controls and skip intermediate dprint formatting. Use the minified script just before `new Packer` in `dev/builder/steps/js-roadroller.ts`. Keep the HTML shell and replace its inline script with the external script tag. |
| [13th Floor](13th-floor/) ([2024](https://Js13kGames.com/2024/games/13th-floor)) | [Robert Louie’s submission](https://github.com/Js13kGames/13th-floor/tree/55dd631334247cbd5e176ed9a314f6c5460832f3). Remove the song, its instruments and playback calls. Use the checked-in shaders and run Vite and Closure Compiler in advanced mode. Keep `dist/output.js` including the `document.write` prefix. |
| [Spectral Horn](spectral-horn/) ([2026](https://Js13kGames.com/2026/games/spectral-horn)) | [Filip Paulů’s submission](https://github.com/Js13kGames/spectral-horn/tree/dc14d414a576cf4e59c410b509b87771107cd3f2). Omit the audio module, calls and controls. Use `combinedJs` from `build.ts`, which writes the minified page and runs the esbuild and Terser bundle. |
