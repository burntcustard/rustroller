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
| `-O1`, `-O2`, `-OO` | Select the fast (default), thorough or infinite search. The benchmark stops `-OO` after five minutes per game. The aliases `-01` and `-02` also work. |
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

The six ZIPs totaled **64,376 bytes** with the CLI defaults on an Intel Core Ultra X7 358H running Linux. We rotated the game order over five fresh builds per game and timed five more builds using each game’s saved compression parameters.

| Game | ZIP bytes | Fresh build (ms) | Rebuild (ms) |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 11,867 | 944 | 61 |
| Tiny Yurts | 10,891 | 1,215 | 81 |
| 20461 Dioretsa | 9,281 | 807 | 61 |
| Dante | 10,542 | 815 | 60 |
| 13th Floor | 11,156 | 1,005 | 71 |
| Spectral Horn | 10,639 | 789 | 54 |
| **Mean per game** | **10,729.3** | **929** | **64** |

Single-threaded builds and builds with automatic threading produced identical ZIPs, HTML and saved compression parameters for all six games.

With automatic threading, the CLI’s peak resident memory during a rebuild averaged 55 MB. We measured the CLI separately with GNU `time` on Linux, taking the median of three rebuilds per game. With saved parameters, up to four workers predict different columns in parallel. Each needs its own working table.

We rotated the game order over five offline launches per game in headless Chromium 160.0.8195.19 at 960 × 600. We added timing marks to a copy of the HTML extracted from each ZIP. First paint means first contentful paint. The last column includes the game and browser renderer.

| Game | Decode (ms) | First paint (ms) | Second frame (ms) | Contexts (MB) | Peak renderer (MB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 368 | 1,092 | 1,101 | 1,020 | 634 |
| Tiny Yurts | 472 | 516 | 513 | 1,020 | 603 |
| 20461 Dioretsa | 348 | 372 | 369 | 1,020 | 534 |
| Dante | 343 | 424 | 628 | 1,020 | 597 |
| 13th Floor | 415 | 520 | 520 | 1,020 | 576 |
| Spectral Horn | 357 | 432 | 440 | 1,020 | 582 |
| **Mean per game** | **384** | **559** | **595** | **1,020** | **588** |

The decoder packs a prediction and count into each zero-initialized entry. It writes only to entries it uses, so the entire context table need not be resident during startup. We used these six games to tune the predictors and choose the six sets of byte histories for the default search. Some sets came from longer searches on these games. Results on other scripts, browsers and hardware will vary.

### Search levels

`-O1`, `-O2` and `-OO` share the initial dictionary and context comparisons. At `-O1`, Rustroller tests 45 variations of the leading model, including changes to the mixer history and dictionary. It tries 257 rANS terminal states for each of up to four finalists when the decoder and game data compress separately. Whole-page compression uses 33 states.

The longer searches branch from up to two different pages that use the same quote model. They compare nine predictor layouts at two base counts per page and retain up to ten promising combinations. Each batch explores changes to the dictionary, byte histories or learning rates. The search can pair one candidate’s dictionary with another’s predictors. It checks five terminal states per model and verifies improvements by building the complete ZIP. Its predictor estimates use bits to break ties between rounded byte sizes.

`-O2` targets 20 seconds including the initial comparisons. It runs up to 96 batches. It sets aside time for one more batch, or two when some estimates tie the best ZIP size. It uses that time to test 32 predictor orders for the winner and as many ties as time allows, then tune the mixer if time remains. A smaller ZIP clears the list of pending ties.

`-OO` searches until you press Ctrl+C. If at least half of the first 96 batches produce a candidate worth verifying, Rustroller gives those models 192 more batches. It then explores a different set of models from the initial context comparison. This second search keeps up to 20 models, tries nine terminal states per model and can change several dictionary entries at once. It can explore a larger ZIP without discarding the smallest ZIP found so far.

The mixer learns how much to trust each predictor as it decodes a byte. At `-O1`, it combines the bits decoded so far with one byte history. When time allows, the longer searches try each of the other histories alongside that one, then try pairs from the best six. They compare the original choice and the six best candidates from each pass using 129 terminal states per candidate. The decoder reuses the histories and the same table of weights. Zopfli compresses the repeated lookup code along with the rest of the decoder.

During the second search, Rustroller tests 16 predictor orders for each new record or verified tie. It keeps the best ZIP with the tuned mixer separately, so a larger initial ZIP can still lead to a smaller one after tuning. Every 4,096 new candidates, it tests new orders for both winners. For the tuned mixer, every other pass also tries nearby learning rates. Reordering can change floating-point rounding, so both longer searches mix the predictions again for each order. When they match exactly, all orders share one search over 2,048 terminal states. Otherwise each order gets 33 states.

Rustroller remembers the current and previous groups of 65,536 candidates. After the first group, if the local ZIP has gone 16,384 candidates without shrinking, it redirects half the structured history batches and some history combinations to tuning counts and learning rates. A local improvement restores the original mix.

Once the mixer has tried every single lag change, it can change two lags or switch history groups. In these extra mixer trials and the wider numerical searches, the chance of drawing a setting from the full range starts at 1 in 256 and doubles every 32,768 new candidates, up to 1 in 8. These decisions use the number of candidates tried in the second search, so faster machines reach them sooner.

For comparison with Roadroller and Roadroller+, the benchmark requests a stop after five minutes. Finishing the current batch can take the build slightly past that time.

We timed one fresh build per game at each longer level, with five runs for Unicorn Mining Co at `-O2`. Its five ZIPs were identical. The table uses their median time. The last column shows the extra savings from `-OO` over `-O2`.

| Game | `-O1` bytes | `-O2` bytes | `-O2` build | `-OO` bytes | `-OO` build | Extra bytes saved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,867 | 11,836 | 19.76 s | 11,823 | 300.16 s | 13 |
| Tiny Yurts | 10,891 | 10,855 | 19.5 s | 10,808 | 300.32 s | 47 |
| 20461 Dioretsa | 9,281 | 9,219 | 17.25 s | 9,206 | 300.11 s | 13 |
| Dante | 10,542 | 10,522 | 18.09 s | 10,511 | 300.11 s | 11 |
| 13th Floor | 11,156 | 11,135 | 19.6 s | 11,128 | 300.39 s | 7 |
| Spectral Horn | 10,639 | 10,627 | 17.7 s | 10,621 | 300.33 s | 6 |
| **Mean per game** | **10,729.3** | **10,699.0** | **18.65 s** | **10,682.8** | **300.24 s** | **16.2** |
| **Total** | **64,376** | **64,194** | | **64,097** | | **97** |

We opened each level’s packed page five times in offline Chromium at 1,024 MB. These five launches reused the same build, including for the five-minute search. Peak memory includes the renderer and game.

At `-O1` and after five minutes of `-OO`, Rustroller decoded every game faster than [Roadroller at its default settings](#decode-time-by-packer). At `-O2`, it was faster on four games. Decoding took 7 ms longer on 13th Floor and 11 ms longer on Spectral Horn.

| Game | `-O1` decode | `-O2` decode | `-OO` decode | `-O1` peak | `-O2` peak | `-OO` peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 368 ms | 420 ms | 418 ms | 634 MB | 674 MB | 669 MB |
| Tiny Yurts | 472 ms | 513 ms | 513 ms | 603 MB | 589 MB | 587 MB |
| 20461 Dioretsa | 348 ms | 396 ms | 376 ms | 534 MB | 548 MB | 533 MB |
| Dante | 343 ms | 382 ms | 376 ms | 597 MB | 598 MB | 586 MB |
| 13th Floor | 415 ms | 476 ms | 462 ms | 576 MB | 602 MB | 586 MB |
| Spectral Horn | 357 ms | 395 ms | 376 ms | 582 MB | 587 MB | 551 MB |
| **Mean per game** | **384 ms** | **430 ms** | **420 ms** | **588 MB** | **600 MB** | **585 MB** |

#### Longer `-OO` searches

One fresh 15-minute search per game saved another 12 bytes in total compared with the five-minute searches. Five rebuilds with the [saved Unicorn Mining Co parameters](unicorn-mining-co/optimized.json) reproduced the 11,818-byte ZIP in a median of 84 ms.

| Game | ZIP bytes at 5 minutes | ZIP bytes at 15 minutes | Extra bytes saved |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 11,823 | 11,818 | 5 |
| Tiny Yurts | 10,808 | 10,802 | 6 |
| 20461 Dioretsa | 9,206 | 9,205 | 1 |
| Dante | 10,511 | 10,511 | 0 |
| 13th Floor | 11,128 | 11,128 | 0 |
| Spectral Horn | 10,621 | 10,621 | 0 |
| **Mean per game** | **10,682.8** | **10,680.8** | **2.0** |
| **Total** | **64,097** | **64,085** | **12** |

### Choosing a memory budget

Use `--memory` on every build, or set `memory` in the JavaScript API. The default 1,024 MB produced the smallest total ZIP size across the games. At 256 MB the extra cost ranged from 15 to 53 bytes. At 128 MB it ranged from 23 to 70 bytes.

We ran five fresh `-O1` builds per game at each setting. Each game’s median has equal weight in the averages. The context table is the decoder’s allocation. Peak renderer memory includes the game and only counts resident pages. The ZIP difference is relative to 1,024 MB.

| Budget (MB) | Contexts (MB) | Total ZIP bytes | Extra bytes per game | Build (ms) | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 1,020 | 64,376 | 0 | 929 | 384 | 559 | 588 |
| 512 | 504 | 64,477 | 16.8 | 1,130 | 331 | 502 | 447 |
| 500 | 500 | 64,511 | 22.5 | 1,089 | 320 | 493 | 430 |
| 256 | 252 | 64,520 | 24 | 1,007 | 281 | 455 | 337 |
| 250 | 244 | 64,561 | 30.8 | 965 | 273 | 445 | 330 |
| 128 | 126 | 64,600 | 37.3 | 881 | 258 | 430 | 274 |
| 64 | 64 | 64,808 | 72 | 811 | 234 | 407 | 222 |
| 32 | 32 | 65,149 | 128.8 | 793 | 224 | 393 | 215 |
| 16 | 15.8 | 65,723 | 224.5 | 783 | 218 | 387 | 205 |
| 8 | 8 | 66,608 | 372 | 775 | 210 | 383 | 200 |
| 1 | 1 | 71,268 | 1,148.7 | 769 | 203 | 374 | 198 |

The number of contexts per predictor grows in powers of two. A fresh search can drop one predictor to double the available contexts for the remaining predictors. A rebuild keeps the saved predictors and adjusts the width of their tables. To tune for a new budget, start a fresh search by clearing `rustroller.json`.

#### ZIP bytes by game and memory budget

| Game | 1,024 MB | 512 MB | 500 MB | 256 MB | 250 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,867 | 11,872 | 11,880 | 11,882 | 11,891 | 11,898 | 11,932 | 11,991 |
| Tiny Yurts | 10,891 | 10,902 | 10,913 | 10,913 | 10,924 | 10,933 | 10,987 | 11,058 |
| 20461 Dioretsa | 9,281 | 9,289 | 9,294 | 9,297 | 9,302 | 9,304 | 9,331 | 9,381 |
| Dante | 10,542 | 10,556 | 10,559 | 10,561 | 10,568 | 10,570 | 10,596 | 10,643 |
| 13th Floor | 11,156 | 11,206 | 11,212 | 11,209 | 11,217 | 11,226 | 11,262 | 11,323 |
| Spectral Horn | 10,639 | 10,652 | 10,653 | 10,658 | 10,659 | 10,669 | 10,700 | 10,753 |
| **Total** | **64,376** | **64,477** | **64,511** | **64,520** | **64,561** | **64,600** | **64,808** | **65,149** |

We checked ZIP extraction with Info-ZIP, Python’s `zipfile` and libarchive at 1,024, 500 and 250 MB. Five rebuilds per game averaged 64, 78 and 70 ms respectively.

#### Rebuilds with saved `-OO` parameters

You can try a smaller budget without repeating the five-minute search. We rebuilt each game using its 1,024 MB `rustroller.json` and timed five Chromium launches per game at each budget. We measured all four budgets in rotation, including a new set of launches at 1,024 MB.

| Budget (MB) | Total ZIP bytes | Extra bytes per game | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 64,097 | 0 | 420 | 592 | 585 |
| 512 | 64,187 | 15 | 362 | 535 | 444 |
| 256 | 64,226 | 21.5 | 318 | 489 | 339 |
| 128 | 64,301 | 34 | 290 | 462 | 275 |

## Roadroller comparisons

For [Roadroller](https://www.npmjs.com/package/roadroller/v/2.1.0) and [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0), we inserted the packed script into the HTML, created a ZIP with JSZip at DEFLATE level 9 and ran `advzip -z -4 -i 10 packed.zip` (AdvanceCOMP 2.1). We used the same ZIP steps for the original script without packing. The Optimized builds of Roadroller and Roadroller+ used saved parameters and 8,000 advzip iterations, matching [Unicorn Mining Co’s release build](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L297-L311). Rustroller created its own ZIP.

In the Unicorn Mining Co chart, each optimization level for Roadroller and Roadroller+ combines one recorded CLI run (Node.js seed 1) with the median of five ZIP runs on its exact output. Roadroller+ used [Unicorn Mining Co’s build options](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L130-L148), including decoder globals, SSE, a 2,000 MB memory limit and Zopfli scoring of the wrapped HTML during search.

We rotated between the three Optimized pages in Chromium for five runs per tool. Median decode time was 465 ms for Roadroller, 1,378 ms for Roadroller+ and 423 ms for Rustroller.

The three Js13kGames charts and the tables below show medians from five fresh builds per tool and game. Each packer used its default build options without saved compression parameters. Roadroller and Roadroller+ used Node.js seeds 1–5. Rustroller used automatic threading with rotating game order. We averaged the six game medians before rounding times to the nearest millisecond.

All charts share the same Rustroller `-O1` measurements. For Unicorn Mining Co at `-OO`, we sent Roadroller and Roadroller+ a stop signal at 300 seconds. Finishing the search and creating the ZIP brought their build times to 300.32 s and 300.61 s respectively. Rustroller creates ZIPs during its search. Its Optimized point uses the median of five rebuilds with the parameters from the 15-minute `-OO` search. To reproduce the point, copy [optimized.json](unicorn-mining-co/optimized.json) to `rustroller.json` beside the game in a fresh directory.

To reproduce Rustroller’s five-run medians with the `x86-64-v3` build and automatic threading, run this command on the same machine.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser
```

### ZIP size by packer

| Game | Roadroller (bytes) | Roadroller+ (bytes) | Rustroller (bytes) |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 14,124 | 13,653 | 11,867 |
| Tiny Yurts | 13,360 | 12,841 | 10,891 |
| 20461 Dioretsa | 10,900 | 10,545 | 9,281 |
| Dante | 12,167 | 11,862 | 10,542 |
| 13th Floor | 13,161 | 12,762 | 11,156 |
| Spectral Horn | 12,295 | 11,959 | 10,639 |
| **Mean per game** | **12,667.8** | **12,270.3** | **10,729.3** |

### Build time by packer

Build times include ZIP creation and recompression.

| Game | Roadroller | Roadroller+ | Rustroller |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 3,009 ms | 5,958 ms | 944 ms |
| Tiny Yurts | 3,880 ms | 8,291 ms | 1,215 ms |
| 20461 Dioretsa | 2,530 ms | 5,020 ms | 807 ms |
| Dante | 2,797 ms | 5,566 ms | 815 ms |
| 13th Floor | 3,008 ms | 5,805 ms | 1,005 ms |
| Spectral Horn | 2,443 ms | 4,979 ms | 789 ms |
| **Mean per game** | **2,945 ms** | **5,937 ms** | **929 ms** |

### Decode time by packer

We extracted the HTML from each default ZIP and opened it once in a fresh offline Chromium page. We rotated the games and tools over five rounds in the same browser session. Rustroller produced five identical ZIPs per game. We timed each decoder from the start of the packed script until it passed the reconstructed source to `eval`. This excludes ZIP extraction, game execution and painting.

| Game | Roadroller | Roadroller+ | Rustroller |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 464 ms | 661 ms | 368 ms |
| Tiny Yurts | 639 ms | 806 ms | 472 ms |
| 20461 Dioretsa | 413 ms | 541 ms | 348 ms |
| Dante | 465 ms | 609 ms | 343 ms |
| 13th Floor | 469 ms | 622 ms | 415 ms |
| Spectral Horn | 384 ms | 541 ms | 357 ms |
| **Mean per game** | **472 ms** | **630 ms** | **384 ms** |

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
