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
| `-O1`, `-O2`, `-OO` | Select the fast (default), thorough or open-ended search. The benchmark stops `-OO` after five minutes per game. The aliases `-01` and `-02` also work. |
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

Every build checks ZIP structure, CRC, extracted HTML and decoder memory. For each distinct page the benchmark captures the JavaScript passed to `eval` and compares its syntax tree with the input using Acorn. Repeated `-O1` builds must produce identical results. Timed searches can finish different numbers of batches. The reported ZIP and browser measurements use the run with the median build time, or the faster of the two middle runs for an even count.

Only use trusted examples. For browser checks, point `CHROMIUM` at your executable or install the shell with `npx playwright-core install chromium --only-shell`, then run `npm run benchmark -- --runs 1 --browser`. Browser checks run outside the timed builds. The deferred button example always uses `-O1` and only checks correctness.

The interaction checks use the exact pages from the ZIPs. They start and pause Dante, start 13th Floor, select a level in Spectral Horn and exercise a deferred button handler. For timings the benchmark opens a separate copy in a fresh offline page for each run. It marks the start of the decoder and the instant it passes the reconstructed script to `eval`. Both paint and frame times start at navigation. First contentful paint can include a title or a menu. The page starts counting animation frames in its load handler and records the second callback, giving the game a chance to draw. Neither measure guarantees that the game will respond to input yet.

On Linux the benchmark reads the largest renderer `VmHWM` from `/proc` after the second frame, with one page open. This resident memory peak includes the browser renderer and the game. The context table size reported by the CLI is the exact allocation for the decoder’s prediction and count data alone. Both measurements use decimal MB.

## Rustroller 0.9.0 results

The six ZIPs totaled **64,478 bytes** with the CLI defaults on an Intel Core Ultra X7 358H running Linux. We rotated the game order over five fresh builds per game and timed five more builds using each game’s saved compression parameters.

| Game | ZIP bytes | Fresh build (ms) | Rebuild (ms) |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 11,893 | 1,008 | 69 |
| Tiny Yurts | 10,908 | 1,280 | 86 |
| 20461 Dioretsa | 9,303 | 881 | 64 |
| Dante | 10,553 | 843 | 62 |
| 13th Floor | 11,169 | 1,068 | 78 |
| Spectral Horn | 10,652 | 862 | 65 |
| **Mean per game** | **10,746.3** | **990** | **71** |

Single-threaded builds and builds with automatic threading produced identical ZIPs, HTML and saved compression parameters for all six games.

With automatic threading, the CLI’s peak resident memory during a rebuild averaged 69 MB. We measured the CLI separately with GNU `time` on Linux, taking the median of three rebuilds per game. With saved parameters, up to four workers predict different columns in parallel. Each needs its own working table.

We rotated the game order over five offline launches per game in headless Chromium 160.0.8195.19 at 960 × 600. We added timing marks to a copy of the HTML extracted from each ZIP. First paint means first contentful paint. The last column includes the game and browser renderer.

| Game | Decode (ms) | First paint (ms) | Second frame (ms) | Contexts (MB) | Peak renderer (MB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 371 | 1,100 | 1,108 | 1,020 | 636 |
| Tiny Yurts | 468 | 508 | 503 | 1,020 | 600 |
| 20461 Dioretsa | 347 | 364 | 372 | 1,020 | 524 |
| Dante | 346 | 424 | 640 | 1,020 | 598 |
| 13th Floor | 409 | 516 | 516 | 1,020 | 576 |
| Spectral Horn | 352 | 428 | 440 | 1,020 | 581 |
| **Mean per game** | **382** | **557** | **596** | **1,020** | **586** |

The decoder packs a prediction and count into each zero-initialized entry. It writes only to entries it uses, so the entire context table need not be resident during startup. We used these six games to tune the predictors and choose the six sets of byte histories for the default search. Some sets came from longer searches on these games. Results on other scripts, browsers and hardware will vary.

### Search levels

`-O1`, `-O2` and `-OO` share the initial dictionary and context comparisons. At `-O1`, Rustroller tests 45 variations of the leading model, including changes to the mixer history and dictionary. It tries 257 rANS terminal states for each of up to four finalists when the decoder and game data compress separately. Whole-page compression uses 33 states.

The longer searches branch from up to two different pages that use the same quote model. They compare nine predictor layouts at two base counts per page and retain up to ten promising combinations. Each batch explores changes to the dictionary, byte histories or learning rates. The search can pair one candidate’s dictionary with another’s predictors. It checks five terminal states per model and verifies improvements by building the complete ZIP. Its predictor estimates use bits to break ties between rounded byte sizes.

`-O2` targets 20 seconds including the initial comparisons. It runs up to 96 batches. It sets aside time for one more batch, or two when some estimates tie the best ZIP size. It uses that time to test 32 predictor orders for the winner and as many ties as time allows, then tune the mixer if time remains. A smaller ZIP clears the list of pending ties.

`-OO` searches until you press Ctrl+C. If at least half of the first 96 batches produce a candidate worth verifying, Rustroller gives those models 192 more batches. It then explores a different set of models from the initial context comparison. This second search keeps up to 20 models, tries nine terminal states per model and can change several dictionary entries at once. It can explore a larger ZIP without discarding the smallest ZIP found so far.

The mixer learns how much to trust each predictor as it decodes a byte. At `-O1`, it combines the bits decoded so far with one byte history. Both longer searches try each of the other histories alongside that one, then try pairs from the best six. They compare the original choice and the six best candidates from each pass using 129 terminal states per candidate. The decoder reuses the histories and the same table of weights. Zopfli compresses the repeated lookup code along with the rest of the decoder.

During the second search, Rustroller tests 16 predictor orders for each new record or verified tie. It keeps the best ZIP with the tuned mixer separately, so a larger initial ZIP can still lead to a smaller one after tuning. Every 4,096 new candidates, it tests new orders for both winners. For the tuned mixer, every other pass also tries nearby learning rates. Reordering can change floating-point rounding, so both longer searches mix the predictions again for each order. When they match exactly, all orders share one search over 2,048 terminal states. Otherwise each order gets 33 states.

Rustroller remembers the current and previous groups of 65,536 candidates. After the first group, if the local ZIP has gone 16,384 candidates without shrinking, it redirects half the structured history batches and some history combinations to tuning counts and learning rates. A local improvement restores the original mix.

Once the mixer has tried every single lag change, it can change two lags or switch history groups. In these extra mixer trials and the wider numerical searches, the chance of drawing a setting from the full range starts at 1 in 256 and doubles every 32,768 new candidates, up to 1 in 8. These decisions use the number of candidates tried in the second search, so faster machines reach them sooner.

For comparison with Roadroller and Roadroller+, the benchmark requests a stop after five minutes. Finishing the current batch can take the build slightly past that time.

We timed one fresh build per game at each longer level, with five runs for Unicorn Mining Co at `-O2`. Its five ZIPs were identical. The table uses their median time. The last column shows the extra savings from `-OO` over `-O2`.

| Game | `-O1` bytes | `-O2` bytes | `-O2` build | `-OO` bytes | `-OO` build | Extra bytes saved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,893 | 11,851 | 19.61 s | 11,846 | 300.22 s | 5 |
| Tiny Yurts | 10,908 | 10,892 | 19.6 s | 10,857 | 300.49 s | 35 |
| 20461 Dioretsa | 9,303 | 9,256 | 17.7 s | 9,229 | 300.13 s | 27 |
| Dante | 10,553 | 10,542 | 17.23 s | 10,533 | 300.21 s | 9 |
| 13th Floor | 11,169 | 11,156 | 19.47 s | 11,153 | 300.18 s | 3 |
| Spectral Horn | 10,652 | 10,648 | 17.71 s | 10,646 | 300.13 s | 2 |
| **Mean per game** | **10,746.3** | **10,724.2** | **18.55 s** | **10,710.7** | **300.23 s** | **13.5** |
| **Total** | **64,478** | **64,345** | | **64,264** | | **81** |

We opened each level’s packed page five times in offline Chromium at 1,024 MB. These five launches reused the same build, including for the five-minute search. Peak memory includes the renderer and game. All three levels decoded each game faster than [Roadroller at its default settings](#decode-time-by-packer).

| Game | `-O1` decode | `-O2` decode | `-OO` decode | `-O1` peak | `-O2` peak | `-OO` peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 371 ms | 377 ms | 372 ms | 636 MB | 656 MB | 657 MB |
| Tiny Yurts | 468 ms | 462 ms | 469 ms | 600 MB | 592 MB | 601 MB |
| 20461 Dioretsa | 347 ms | 351 ms | 344 ms | 524 MB | 527 MB | 525 MB |
| Dante | 346 ms | 343 ms | 347 ms | 598 MB | 597 MB | 593 MB |
| 13th Floor | 409 ms | 424 ms | 413 ms | 576 MB | 603 MB | 582 MB |
| Spectral Horn | 352 ms | 364 ms | 350 ms | 581 MB | 586 MB | 589 MB |
| **Mean per game** | **382 ms** | **387 ms** | **382 ms** | **586 MB** | **594 MB** | **591 MB** |

#### Longer `-OO` searches

One fresh 15-minute search per game saved another 35 bytes in total compared with the five-minute searches. Five rebuilds with the [saved Unicorn Mining Co parameters](unicorn-mining-co/optimized.json) reproduced the 11,834-byte ZIP in a median of 66 ms.

| Game | ZIP bytes at 5 minutes | ZIP bytes at 15 minutes | Extra bytes saved |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 11,846 | 11,834 | 12 |
| Tiny Yurts | 10,857 | 10,841 | 16 |
| 20461 Dioretsa | 9,229 | 9,226 | 3 |
| Dante | 10,533 | 10,532 | 1 |
| 13th Floor | 11,153 | 11,150 | 3 |
| Spectral Horn | 10,646 | 10,646 | 0 |
| **Mean per game** | **10,710.7** | **10,704.8** | **5.8** |
| **Total** | **64,264** | **64,229** | **35** |

### Choosing a memory budget

Use `--memory` on every build, or set `memory` in the JavaScript API. The default 1,024 MB produced the smallest total ZIP size across the games. At 256 MB the extra cost ranged from 15 to 56 bytes. At 128 MB it ranged from 26 to 67 bytes.

We ran five fresh `-O1` builds per game at each setting. Each game’s median has equal weight in the averages. The context table is the decoder’s allocation. Peak renderer memory includes the game and only counts resident pages. The ZIP difference is relative to 1,024 MB.

| Budget (MB) | Contexts (MB) | Total ZIP bytes | Extra bytes per game | Build (ms) | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 1,020 | 64,478 | 0 | 990 | 382 | 557 | 586 |
| 512 | 504 | 64,570 | 15.3 | 952 | 328 | 500 | 445 |
| 500 | 500 | 64,610 | 22 | 907 | 314 | 485 | 429 |
| 256 | 252 | 64,639 | 26.8 | 999 | 280 | 452 | 336 |
| 250 | 244 | 64,673 | 32.5 | 952 | 268 | 441 | 328 |
| 128 | 126 | 64,706 | 38 | 869 | 254 | 425 | 274 |
| 64 | 64 | 64,926 | 74.7 | 810 | 233 | 404 | 223 |
| 32 | 32 | 65,252 | 129 | 793 | 219 | 390 | 216 |
| 16 | 15.8 | 65,849 | 228.5 | 773 | 214 | 385 | 205 |
| 8 | 8 | 66,741 | 377.2 | 768 | 210 | 380 | 201 |
| 1 | 1 | 71,355 | 1,146.2 | 757 | 206 | 375 | 198 |

The number of contexts per predictor grows in powers of two. A fresh search can drop one predictor to double the available contexts for the remaining predictors. A rebuild keeps the saved predictors and adjusts the width of their tables. To tune for a new budget, start a fresh search by clearing `rustroller.json`.

#### ZIP bytes by game and memory budget

| Game | 1,024 MB | 512 MB | 500 MB | 256 MB | 250 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,893 | 11,899 | 11,904 | 11,908 | 11,916 | 11,923 | 11,961 | 12,019 |
| Tiny Yurts | 10,908 | 10,920 | 10,930 | 10,932 | 10,942 | 10,953 | 11,008 | 11,085 |
| 20461 Dioretsa | 9,303 | 9,307 | 9,320 | 9,322 | 9,331 | 9,332 | 9,361 | 9,404 |
| Dante | 10,553 | 10,565 | 10,565 | 10,572 | 10,576 | 10,579 | 10,607 | 10,653 |
| 13th Floor | 11,169 | 11,214 | 11,223 | 11,225 | 11,225 | 11,236 | 11,276 | 11,334 |
| Spectral Horn | 10,652 | 10,665 | 10,668 | 10,680 | 10,683 | 10,683 | 10,713 | 10,757 |
| **Total** | **64,478** | **64,570** | **64,610** | **64,639** | **64,673** | **64,706** | **64,926** | **65,252** |

We checked ZIP extraction with Info-ZIP, Python’s `zipfile` and libarchive at 1,024, 500 and 250 MB. Five rebuilds per game averaged 71, 74 and 72 ms respectively.

#### Rebuilds with saved `-OO` parameters

You can try a smaller budget without repeating the five-minute search. We rebuilt each game using its 1,024 MB `rustroller.json` and timed five Chromium launches per game at each budget. We measured all four budgets in rotation, including a new set of launches at 1,024 MB.

| Budget (MB) | Total ZIP bytes | Extra bytes per game | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 64,264 | 0 | 382 | 555 | 591 |
| 512 | 64,360 | 16 | 325 | 495 | 445 |
| 256 | 64,412 | 24.7 | 280 | 451 | 337 |
| 128 | 64,475 | 35.2 | 253 | 424 | 274 |

## Roadroller comparisons

For [Roadroller](https://www.npmjs.com/package/roadroller/v/2.1.0) and [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0), we inserted the packed script into the HTML, created a ZIP with JSZip at DEFLATE level 9 and ran `advzip -z -4 -i 10 packed.zip` (AdvanceCOMP 2.1). We used the same ZIP steps for the original script without packing. The Optimized builds of Roadroller and Roadroller+ used saved parameters and 8,000 advzip iterations, matching [Unicorn Mining Co’s release build](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L297-L311). Rustroller created its own ZIP.

In the Unicorn Mining Co chart, each optimization level for Roadroller and Roadroller+ combines one recorded CLI run (Node.js seed 1) with the median of five ZIP runs on its exact output. Roadroller+ used [Unicorn Mining Co’s build options](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L130-L148), including decoder globals, SSE, a 2,000 MB memory limit and Zopfli scoring of the wrapped HTML during search.

We rotated between the three Optimized pages in Chromium for five runs per tool. Median decode time was 459 ms for Roadroller, 1,381 ms for Roadroller+ and 377 ms for Rustroller.

The three Js13kGames charts and the tables below show medians from five fresh builds per tool and game. Each packer used its default build options without saved compression parameters. Roadroller and Roadroller+ used Node.js seeds 1–5. Rustroller used automatic threading with rotating game order. We averaged the six game medians before rounding times to the nearest millisecond.

All charts share the same Rustroller `-O1` measurements. For Unicorn Mining Co at `-OO`, we sent Roadroller and Roadroller+ a stop signal at 300 seconds. Finishing the search and creating the ZIP brought their build times to 300.32 s and 300.61 s respectively. Rustroller creates ZIPs during its search. Its Optimized point uses the median of five rebuilds with the parameters from the 15-minute `-OO` search. To reproduce the point, copy [optimized.json](unicorn-mining-co/optimized.json) to `rustroller.json` beside the game in a fresh directory.

To reproduce Rustroller’s five-run medians with the `x86-64-v3` build and automatic threading, run this command on the same machine.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser
```

### ZIP size by packer

| Game | Roadroller (bytes) | Roadroller+ (bytes) | Rustroller (bytes) |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 14,124 | 13,653 | 11,893 |
| Tiny Yurts | 13,360 | 12,841 | 10,908 |
| 20461 Dioretsa | 10,900 | 10,545 | 9,303 |
| Dante | 12,167 | 11,862 | 10,553 |
| 13th Floor | 13,161 | 12,762 | 11,169 |
| Spectral Horn | 12,295 | 11,959 | 10,652 |
| **Mean per game** | **12,667.8** | **12,270.3** | **10,746.3** |

### Build time by packer

Build times include ZIP creation and recompression.

| Game | Roadroller | Roadroller+ | Rustroller |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 3,009 ms | 5,958 ms | 1,008 ms |
| Tiny Yurts | 3,880 ms | 8,291 ms | 1,280 ms |
| 20461 Dioretsa | 2,530 ms | 5,020 ms | 881 ms |
| Dante | 2,797 ms | 5,566 ms | 843 ms |
| 13th Floor | 3,008 ms | 5,805 ms | 1,068 ms |
| Spectral Horn | 2,443 ms | 4,979 ms | 862 ms |
| **Mean per game** | **2,945 ms** | **5,937 ms** | **990 ms** |

### Decode time by packer

We extracted the HTML from each default ZIP and opened it once in a fresh offline Chromium page. We rotated the games and tools over five rounds in the same browser session. Rustroller produced five identical ZIPs per game. We timed each decoder from the start of the packed script until it passed the reconstructed source to `eval`. This excludes ZIP extraction, game execution and painting.

| Game | Roadroller | Roadroller+ | Rustroller |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 461 ms | 670 ms | 371 ms |
| Tiny Yurts | 643 ms | 818 ms | 468 ms |
| 20461 Dioretsa | 411 ms | 546 ms | 347 ms |
| Dante | 468 ms | 614 ms | 346 ms |
| 13th Floor | 474 ms | 634 ms | 409 ms |
| Spectral Horn | 390 ms | 554 ms | 352 ms |
| **Mean per game** | **474 ms** | **639 ms** | **382 ms** |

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
