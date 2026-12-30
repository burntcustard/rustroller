# Local benchmarks

With [Rust, Cargo and Node.js](../README.md#local-setup-and-tests) installed, run `npm ci` once from the repository root. Use `npm run benchmark` to measure ZIP size and build time on the six chart inputs. Use `npm run test:compatibility` to [check browser compatibility](#browser-compatibility) across 25 games. To compare a change on the same machine, save a baseline first.

```sh
npm run benchmark -- --save before
# Make your changes
npm run benchmark -- --compare before
```

The first run downloads only the selected inputs into Git-ignored `target/fixtures/`. Both suites and `npm test` share this cache. Every use verifies SHA-256. A missing or damaged file triggers a new download, and an unexpected download fails the check. After the first run the same inputs work offline. Remove `target/fixtures/` to clear just the inputs. `cargo clean` also clears benchmark snapshots.

The comparison table shows changes in ZIP bytes, median build time and the rounded size of prediction cells. It flags changed HTML or ZIP bytes even when the size matches. Negative values mean smaller or faster builds. When you select multiple inputs, the build and browser tables give each input’s median equal weight in the mean. We calculate differences and ratios before rounding byte counts to the nearest whole byte. Use the same machine, inputs, options and run count. Repeat close results on an idle machine.

## Benchmark options

The release CLI runs in a fresh temporary directory for each build, so it searches from scratch without touching your saved parameters. Timings include writing the ZIP and parameters but exclude downloads, compilation and validation.

| Argument | Effect |
| --- | --- |
| `unicorn-mining-co`, `tiny-yurts`, `dioretsa`, `dante`, `13th-floor`, `spectral-horn` | Select one or more inputs. Omit to run all six. |
| `-O1`, `-O2`, `-OO` | Select the fast (default), thorough or infinite search. The benchmark stops `-OO` after five minutes per input. The aliases `-01` and `-02` also work. |
| `--runs N` | Build each input N times, rotating the order, and report the median. With `--browser`, also time N launches per input. Defaults to three runs at `-O1` and one at `-O2` or `-OO`. |
| `--threads N` | Limit worker threads per build. Benchmarks default to eight for consistency. Use `0` for the CLI’s automatic limit. |
| `-m MB`, `--memory MB` | Set the budget for the decoder’s prediction cells in decimal MB (default 1,024 without `--fast-decode`). |
| `--fast-decode [B]`, `-f [B]` | Choose a decoder and memory budget for faster decoding within a ZIP target in bytes (default 13,312). With `-m`, force the fast decoder at that budget. Only an explicit target applies. |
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
npm run benchmark -- --runs 5 --threads 0 --browser --fast-decode
npm run benchmark -- --runs 5 --threads 0 --browser --fast-decode 11000
npm run benchmark -- --runs 5 --threads 0 --browser --fast-decode -m 64
npm run benchmark -- --runs 5 --threads 0 --browser --memory 256
npm run benchmark -- dante 13th-floor spectral-horn --runs 1 --browser
npm run benchmark -- --help
```

Every build checks ZIP structure, CRC, extracted HTML and decoder memory. For each distinct page the benchmark captures the JavaScript passed to `eval` and compares its syntax tree with the input using Acorn. Repeated `-O1` builds must produce identical results. Timed searches can finish different numbers of batches. The reported ZIP and browser measurements use the run with the median build time, or the faster of the two middle runs for an even count.

Only use trusted inputs. For browser checks, point `CHROMIUM` at your executable or install the shell with `npx playwright-core install chromium --only-shell`, then run `npm run benchmark -- --runs 1 --browser`. Browser checks run outside the timed builds. The deferred button example always uses `-O1` and only checks correctness.

The interaction checks use the exact pages from the ZIPs. They launch the ship in Unicorn Mining Co, start Tiny Yurts, move the 20461 Dioretsa menu cursor, start and pause Dante, start 13th Floor and select a level in Spectral Horn. A separate fixture checks a deferred button handler. For timings the benchmark opens a separate copy in a fresh offline page for each run. It marks the start of the decoder and the instant it passes the reconstructed script to `eval`. Both paint and frame times start at navigation. First contentful paint can include a title or a menu. The page starts counting animation frames in its load handler and records the second callback, giving the game a chance to draw. Neither measure guarantees that the game will respond to input yet.

On Linux the benchmark reads the largest renderer `VmHWM` from `/proc` after the second frame, with one page open. This resident memory peak includes the browser renderer and the game. The context column shows the rounded size of prediction cells (`contextBytes`). [Successor storage and padding](#direct-indexing-and-block-mapping) can extend the array beyond the budget. Mixer weights and the optional block directory use additional memory. Both measurements use decimal MB.

## Rustroller 0.10.0 results

The six ZIPs totaled **64,264 bytes** with the CLI defaults. We used a Linux laptop with an Intel Core Ultra X7 358H in performance mode. We timed five fresh builds per game and five rebuilds with each game’s saved compression parameters. We averaged the six game medians before rounding.

### Fast decoding

With `--fast-decode`, all six games fit the 13,312-byte target on the first try with the fast decoder at 32 MB. Their ZIPs totaled **65,338 bytes**. Compared with the regular decoder at 1,024 MB, decoding took **200 ms less** on average for **179 extra bytes** per ZIP, or **1.12 ms saved per extra byte**.

The fast decoder reads numeric history keys and calculates mixer row offsets once per bit. Both loops over the predictors reuse those offsets. At a fixed budget with the same compression parameters, both decoders reconstruct the same payload. Fresh searches can select different parameters because Rustroller scores the decoder as part of the complete ZIP.

For a tighter limit such as `--fast-decode 11000`, Rustroller tries distinct table layouts with both decoders. It estimates their order from the [eight measured budgets](#choosing-a-memory-budget), interpolating between them. It checks complete ZIPs with the same compression parameters. If none fit on a fresh build, it also tries parameters tuned for the regular decoder at 1,024 MB. Extra trials can increase build time. With saved parameters it skips both parameter searches.

For example, a fresh `-O1` build of Unicorn Mining Co with `--fast-decode 11978` selected the fast decoder at 72 MB. With `--fast-decode 11900` it selected the regular decoder at 135 MB. Both hit their targets exactly. Single-threaded rebuilds with the saved parameters reproduced both ZIPs byte for byte.

We measured five launches per game in offline Chromium 160.0.8195.19 and calculated time saved from the unrounded medians.

| Game | Extra bytes | Regular (ms) | `-f` (ms) | Saved (ms) |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | +180 | 367.9 | 152.3 | 215.6 |
| Tiny Yurts | +231 | 457.0 | 225.3 | 231.7 |
| 20461 Dioretsa | +161 | 319.9 | 158.6 | 161.3 |
| Dante | +155 | 332.0 | 133.1 | 198.9 |
| 13th Floor | +194 | 400.4 | 183.2 | 217.2 |
| Spectral Horn | +153 | 326.4 | 149.9 | 176.5 |
| **Mean per game** | **+179** | **367.3** | **167.1** | **200.2** |

To isolate the decoder change, use `--fast-decode -m 1024`. At this fixed budget, the fast decoder saved 89 ms for 54 extra bytes per game. At 64 MB, it saved 78 ms for 53 extra bytes compared with the regular decoder at 64 MB.

Without `--fast-decode`, all six ZIPs and HTML files matched the [baseline](https://github.com/burntcustard/rustroller/commit/295c5479aa6158bfb599167da027bdf6dadf532b) byte for byte. You can change the decoder and memory budget while reusing the saved compression parameters.

### Earlier ZIP selection comparison

Rustroller now compares [finished block sizes](../vendor/zopfli/README.md#final-zip-pass) when choosing a page. The [previous search](https://github.com/burntcustard/rustroller/commit/091ff9027f32dd07bdf444f9ec20c28c7db0e382) chose a page before fitting the final decoder tree and testing a literal-only payload. The new search saved 7 bytes across the six games. The changes below compare five-run medians on the same machine with identical inputs and options.

| Game | ZIP bytes | Change (bytes) | Fresh build (ms) | Change (ms) | Rebuild (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,847 | 0 | 848 | -81 | 78 |
| Tiny Yurts | 10,854 | 0 | 817 | -51 | 90 |
| 20461 Dioretsa | 9,260 | -2 | 767 | -67 | 74 |
| Dante | 10,532 | -4 | 776 | -80 | 75 |
| 13th Floor | 11,144 | -1 | 832 | -66 | 90 |
| Spectral Horn | 10,627 | 0 | 740 | -60 | 77 |
| **Mean per game** | **10,711** | **-1** | **797** | **-67** | **81** |

A fresh single-threaded build and all five rebuilds matched the default ZIP, HTML and saved compression parameters byte for byte.

We measured 8% faster build times on average (864 ms before and 797 ms after). Timings vary with machine load. Each decoder’s final block is shared across its terminal states, and payloads reuse cached Huffman header costs.

Unicorn Mining Co produced a byte-identical ZIP. Tiny Yurts and Spectral Horn changed their HTML but kept the same ZIP sizes. The other three games produced smaller ZIPs.

We timed five offline launches per game in Chromium 160.0.8195.19. First paint measures first contentful paint. The context column shows the rounded size of prediction cells. Peak renderer memory includes the game and browser overhead.

| Game | Decode (ms) | First paint (ms) | Second frame (ms) | Contexts (MB) | Peak renderer (MB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 361 | 1,064 | 1,071 | 520 | 514 |
| Tiny Yurts | 463 | 500 | 495 | 520 | 432 |
| 20461 Dioretsa | 326 | 340 | 340 | 520 | 398 |
| Dante | 338 | 412 | 607 | 520 | 469 |
| 13th Floor | 396 | 496 | 496 | 520 | 429 |
| Spectral Horn | 328 | 408 | 423 | 520 | 439 |
| **Mean per game** | **369** | **537** | **572** | **520** | **447** |

### Earlier rebuilds with custom selectors

Fresh searches use lags 1–9. Before the change to ZIP selection, we replaced the largest mask in each game’s saved `sparseSelectors` with `513` (lags 10 and 1). The previous decoder rebuilt a nested array for every column of every byte. The new decoder reads a single string, using one character per lag. The payloads matched byte for byte.

We alternated the two versions in offline Chromium for five runs each, timed decoding up to the handoff to `eval` and checked the decoded syntax trees. The new pages passed all six interaction checks.

| Game | Previous ZIP (bytes) | New ZIP (bytes) | Previous decode (ms) | New decode (ms) |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,892 | 11,867 | 413 | 345 |
| Tiny Yurts | 10,900 | 10,876 | 549 | 450 |
| 20461 Dioretsa | 9,307 | 9,279 | 380 | 319 |
| Dante | 10,575 | 10,550 | 380 | 318 |
| 13th Floor | 11,188 | 11,165 | 469 | 388 |
| Spectral Horn | 10,668 | 10,644 | 374 | 322 |
| **Mean per game** | **10,755** | **10,730** | **428** | **357** |

The old decoder also used arrays for four or fewer columns. With only `{"sparseSelectors":[0,1,3,7]}` in `rustroller.json`, the Unicorn Mining Co ZIP was 14,633 bytes with the old decoder and 14,638 bytes with the new one. Median decode time was 47 ms with the old decoder and 46 ms with the new one.

### Search levels

In this earlier comparison, we used automatic threading and the default 1,024 MB context budget. At `-O1` we ran five fresh builds per game. At `-O2` we ran five for Unicorn Mining Co and one for each other game. We measured the `-O1` defaults alongside the fast decoder at all eight budgets. The `-O2` results come from earlier runs on the same machine. Build times include writing the ZIP and compression parameters. We checked the decoded syntax tree of every distinct output, replayed the saved parameters from each reported build and tested interactions on all 12 extracted pages.

| Game | `-O1` bytes | `-O1` ms | `-O2` bytes | `-O2` ms |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,847 | 1,017 | 11,826 | 19,681 |
| Tiny Yurts | 10,854 | 947 | 10,824 | 19,543 |
| 20461 Dioretsa | 9,260 | 937 | 9,198 | 19,681 |
| Dante | 10,532 | 956 | 10,513 | 19,733 |
| 13th Floor | 11,144 | 1,042 | 11,125 | 19,616 |
| Spectral Horn | 10,627 | 890 | 10,622 | 19,693 |
| **Mean per game** | **10,711** | **965** | **10,685** | **19,658** |

The longer `-O2` search saved 156 bytes in total over `-O1`. The number of batches completed at `-O2` can vary. Unicorn Mining Co ranged from 11,824 to 11,826 bytes, with 11,826 bytes in the median-time run. Rebuilding each of the ten results with its saved parameters reproduced its ZIP byte for byte.

Compared with the previous timed search, the six `-O2` ZIPs were 17 bytes larger in total. Unicorn Mining Co was 12 bytes larger, Tiny Yurts 6 bytes larger, 20461 Dioretsa 3 bytes larger and Spectral Horn 2 bytes larger. Dante was 4 bytes smaller and 13th Floor 2 bytes smaller. Scoring the finished blocks changes which models the search explores within its time budget.

The slowest of 30 fresh `-O1` builds took 1,113 ms. The slowest of ten `-O2` builds took 19,801 ms. Time depends on input size, machine and load.

#### Decode time at the default memory budget

In the earlier memory comparison we rotated all eight Rustroller `-O1` memory budgets, the default `-O2` build, Roadroller and Roadroller+ in one offline Chromium session. Each version ran five times per input. The first three time columns are medians. The last two compare the extremes across the ten default-budget Rustroller launches and five Roadroller launches for each game.

| Game | Roadroller | `-O1` | `-O2` | Slowest Rustroller run | Fastest Roadroller run |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 454 ms | 361 ms | 366 ms | 374 ms | 444 ms |
| Tiny Yurts | 627 ms | 463 ms | 468 ms | 471 ms | 608 ms |
| 20461 Dioretsa | 399 ms | 326 ms | 312 ms | 331 ms | 395 ms |
| Dante | 463 ms | 338 ms | 328 ms | 343 ms | 448 ms |
| 13th Floor | 460 ms | 396 ms | 399 ms | 409 ms | 449 ms |
| Spectral Horn | 375 ms | 328 ms | 312 ms | 334 ms | 360 ms |
| **Mean per game** | **463 ms** | **369 ms** | **364 ms** | **377 ms** | **451 ms** |

Both Rustroller levels had lower median decode times than Roadroller on every input. Even the slowest Rustroller run on each input beat the fastest Roadroller run on that input. Timings vary by browser, hardware and input.

#### Decoder trade-offs

In that comparison, the default 1,024 MB budget gave each predictor twice as many slots as 512 MB on all six inputs. With fewer collisions, the six ZIPs were 52 bytes smaller in total. Average peak renderer memory was 340 MB at the 512 MB budget and 447 MB at the 1,024 MB budget. Times are medians of five launches per game in the same Chromium session.

| Game | 512 MB ZIP (bytes) | 1,024 MB ZIP (bytes) | Change (bytes) | 512 MB decode (ms) | 1,024 MB decode (ms) | Change (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,857 | 11,847 | -10 | 319.3 | 360.8 | +41.5 |
| Tiny Yurts | 10,864 | 10,854 | -10 | 414.6 | 462.7 | +48.1 |
| 20461 Dioretsa | 9,265 | 9,260 | -5 | 290.4 | 326.0 | +35.6 |
| Dante | 10,544 | 10,532 | -12 | 288.7 | 338.3 | +49.6 |
| 13th Floor | 11,152 | 11,144 | -8 | 343.2 | 395.8 | +52.6 |
| Spectral Horn | 10,634 | 10,627 | -7 | 284.9 | 328.3 | +43.4 |
| **Mean** | **10,719** | **10,711** | **-9** | **323.5** | **368.6** | **+45.1** |

Before adding the final ZIP pass we also tested a 24-bit table with direct indexing at 1,024 MB. In a separate five-round comparison, it saved another 51 bytes across the six ZIPs but increased average decode time from 390 to 453 ms. Unicorn Mining Co saved just 2 bytes for an extra 71 ms. Spectral Horn took 418 ms with 24 bits, 346 ms with 23 bits and 389 ms with Roadroller. We kept 23 bits so all six games stayed faster than Roadroller in these tests.

To evaluate a change, compare it with lowering the existing decoder’s memory budget. Run `npm run benchmark -- --runs 5 --threads 0 --browser --memory 1024` on both versions. Repeat with `4096`, `2048`, `512`, `256`, `128`, `64` and `32`. Keep the browser tables separately.

Use the earlier decoder at 1,024 MB as the baseline. Divide the reduction in median decode time by the increase in complete ZIP bytes. For the six-input result, divide the mean time saved by the mean increase in ZIP size before rounding. Check Unicorn Mining Co separately. Report any size reductions directly.

#### How the search grows

Every level starts by measuring how much a ten-word dictionary shortens the normalized script. If it saves at least 15% and more words are available, Rustroller tries two long dictionaries. Below 6.25% it compares two layouts without a dictionary. Otherwise it tries three layouts with different dictionary and quote settings. We tuned the opening layouts and byte histories on the six chart inputs. Results on other scripts can differ.

All the opening layouts stay in contention. Rustroller compares dictionary sizes, quote handling and six sets of byte histories. A strong dictionary saving lets it skip the most expensive unabridged trials. When the leading opening layout has more than 40,000 prepared bytes, the search tries every context layout with its byte histories and limits the remaining families to the plain pair successor. It defers dictionary permutations to the longer search. Models with the same prediction rules can share predictions even when their mixer histories differ.

The predictor round tests nine layouts for each combination of dictionary and probability settings, up to 45 models in total. The search carries forward up to four distinct pages with the best estimates. When it can compress the decoder separately, Rustroller also tests each of 16 additional mixer histories. It keeps the three most promising histories and all three pairs. Prediction errors guide the next trials, which replace individual byte histories, combine independent changes on shorter inputs and try different predictor orders. The six best estimates from this step also reach ZIP scoring.

Rustroller renders each finalist’s decoder once. Only the payload changes across terminal states. When the payload compresses separately, Rustroller scores the opening layouts and later finalists across 257 terminal states each, up to 4,883 candidates. Scores include the decoder, payload, closing HTML and ZIP overhead. Whole-page compression uses up to seven finalists and 33 states each.

Rustroller fits the best dynamic decoder parse once and compares it with fixed and stored blocks. It prices each payload with and without matches before choosing the winning page. At `-O2` and `-OO`, every entry in the `refine` round reports a verified ZIP size. The opening result appears last and wins ties.

At `-O2` and `-OO`, Rustroller retains the `-O1` winner and uses its underlying model and other promising estimates to start the next search. It keeps the quote mode fixed so dictionary entries refer to the same words. It explores changes to the dictionary, histories, observation counts and learning rates. Five terminal states per trial help to rank models before scoring all four Zopfli checkpoints.

The `-O2` budget includes all earlier rounds. Rustroller measures batch times to reserve time for ties, mixer tuning, predictor orders and nearby learning rates. A longer search can keep the previous winner even when none of the new trials improve it.

`-OO` runs until stopped. If at least half of the first 96 batches produce a candidate worth scoring at all four checkpoints, Rustroller gives this population another 192 batches. It then starts another population from the earlier model with simpler mixer histories. This second search keeps up to 20 models, tries nine terminal states per model and can change several dictionary entries at once. It can explore a larger ZIP without discarding the smallest ZIP found so far.

When time allows, the longer searches try every other history, including the sparse histories and final word predictor, then try pairs from the best six. They compare the original choice and the six best candidates from each pass using 129 terminal states per candidate. Zopfli compresses the repeated lookup code along with the rest of the decoder.

During the second search, Rustroller tests 16 predictor orders for each new record or tied score. It keeps the best ZIP with the tuned mixer separately, so a larger initial ZIP can still lead to a smaller one after tuning. Every 4,096 new candidates, it tests new orders for both winners. For the tuned mixer, every other pass also tries nearby learning rates. Reordering can change floating-point rounding, so both longer searches mix the predictions again for each order. When they match exactly, all orders share one search over 2,048 terminal states. Otherwise each order gets 33 states.

Rustroller remembers the current and previous groups of 65,536 candidates. After the first group, if the local ZIP has gone 16,384 candidates without shrinking, it redirects half the structured history batches and some history combinations to tuning counts and learning rates. A local improvement restores the original mix.

Once the mixer has tried every single lag change, it can change two lags or switch history groups. In these extra mixer trials and the wider numerical searches, the chance of drawing a setting from the full range starts at 1 in 256 and doubles every 32,768 new candidates, up to 1 in 8. These decisions use the number of candidates tried in the second search, so faster machines reach them sooner.

For comparison with Roadroller and Roadroller+, the benchmark requests a stop after five minutes. Finishing the current batch can take the build slightly past that time.

#### Unicorn Mining Co optimized builds

We ran separate 20-minute searches with and without `--fast-decode`. In each mode, five rebuilds with the saved compression parameters reproduced the 20-minute ZIP byte for byte. The chart shows the median rebuild time as Optimized.

| Rustroller | Five-minute `-OO` (bytes) | Optimized (bytes) | Rebuild (ms) | Saved parameters |
| --- | ---: | ---: | ---: | --- |
| Default | 11,807 | 11,805 | 79 | [optimized.json](unicorn-mining-co/optimized.json) |
| `--fast-decode` | 11,936 | 11,935 | 69 | [optimized-fast.json](unicorn-mining-co/optimized-fast.json) |

With `--fast-decode`, Rustroller selected 32 MB at every search level. In a separate test with `--fast-decode -m 1024` and the default build’s saved parameters, five rebuilds produced an 11,863-byte ZIP in a median of 82 ms.

Rebuilding with the earlier saved parameters still produced the original 11,811-byte ZIP. The new search saved another 4 bytes.

#### Earlier long searches

The following comparison uses the earlier search at both durations.

One fresh 15-minute search per game saved another 12 bytes in total compared with the five-minute searches.

| Game | ZIP bytes at 5 minutes | ZIP bytes at 15 minutes | Extra bytes saved |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 11,823 | 11,818 | 5 |
| Tiny Yurts | 10,808 | 10,802 | 6 |
| 20461 Dioretsa | 9,206 | 9,205 | 1 |
| Dante | 10,511 | 10,511 | 0 |
| 13th Floor | 11,128 | 11,128 | 0 |
| Spectral Horn | 10,621 | 10,621 | 0 |
| **Mean per game** | **10,683** | **10,681** | **2** |
| **Total** | **64,097** | **64,085** | **12** |

### Choosing a memory budget

Use `--memory` on every build, or set `memory` in the JavaScript API. The [ZIP size vs decode time chart](memory.svg) compares the regular decoder (filled circles) and [`--fast-decode`](#fast-decoding) (open circles) at eight memory budgets. The regular decoder defaults to 1,024 MB. With `--fast-decode`, Rustroller selected 32 MB for every game in this comparison.

We rotated the game order and budgets in performance mode. We kept the regular decoder’s five-run medians and reran all eight fast decoder settings on the same machine. Each combination used five fresh `-O1` builds with automatic threading and five launches in offline Chromium. The 32 MB fast results come from `--fast-decode` without a memory override. We forced the other fast budgets with `-m`. All 48 fast ZIPs and HTML files matched their earlier fixed-budget versions byte for byte.

The number in parentheses shows mean peak renderer memory across both modes at that budget. At each budget the two means differed by less than 0.6%. At 4,096 MB the gap and the average run-to-run range per game both rounded to 2.4 MB. At every other budget the gap was smaller than that budget’s average range. We calculated that range by subtracting the lowest peak from the highest across five launches for each game and mode, then averaging the 12 ranges.

The table shows the average of the six game medians, except for total ZIP bytes. ZIP differences are per game relative to the regular decoder at 1,024 MB. The contexts column reports the rounded size of the prediction cells. Peak renderer memory counts resident pages and includes the game.

| Budget (MB) | Decoder | Contexts (MB) | Total ZIP bytes | Bytes per ZIP vs default | Build (ms) | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4,096 | Regular | 4,040 | 64,206 | -10 | 979 | 511 | 684 | 855 |
| 4,096 | Fast | 4,040 | 64,525 | +44 | 865 | 424 | 590 | 852 |
| 2,048 | Regular | 1,020 | 64,216 | -8 | 988 | 423 | 591 | 590 |
| 2,048 | Fast | 1,020 | 64,534 | +45 | 885 | 335 | 502 | 592 |
| 1,024 | Regular | 520 | 64,264 | 0 | 965 | 367 | 535 | 447 |
| 1,024 | Fast | 520 | 64,589 | +54 | 883 | 278 | 443 | 448 |
| 512 | Regular | 260 | 64,316 | +9 | 964 | 328 | 495 | 339 |
| 512 | Fast | 260 | 64,645 | +64 | 835 | 245 | 408 | 338 |
| 256 | Regular | 252 | 64,383 | +20 | 974 | 296 | 463 | 339 |
| 256 | Fast | 252 | 64,707 | +74 | 851 | 225 | 389 | 340 |
| 128 | Regular | 126 | 64,479 | +36 | 980 | 271 | 439 | 274 |
| 128 | Fast | 126 | 64,804 | +90 | 873 | 194 | 359 | 274 |
| 64 | Regular | 64 | 64,682 | +70 | 935 | 254 | 424 | 221 |
| 64 | Fast | 64 | 65,001 | +123 | 825 | 176 | 341 | 222 |
| 32 | Regular | 32 | 65,013 | +125 | 921 | 243 | 411 | 216 |
| 32 | Fast | 32 | 65,338 | +179 | 836 | 167 | 333 | 217 |

With the regular decoder, going from 1,024 to 256 MB saved 70.9 ms for 20 extra bytes per ZIP on average, or 3.57 ms per extra byte. With the fast decoder, the same change saved 53.8 ms for 20 extra bytes per ZIP.

With the fast decoder, raising the budget from 1,024 to 4,096 MB saved 11 bytes per game and added 145.2 ms. Lowering it from 64 to 32 MB cost 56 bytes per game and reduced average decode time from 176.4 to 167.1 ms.

The number of contexts per predictor grows in powers of two. A fresh search can drop one predictor to double the available contexts for the remaining predictors. A rebuild keeps the saved predictors and adjusts the width of their tables. To tune for a new budget, start a fresh search by clearing `rustroller.json`.

#### ZIP bytes by game and memory budget

Regular decoder

| Game | 4,096 MB | 2,048 MB | 1,024 MB | 512 MB | 256 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,843 | 11,843 | 11,847 | 11,857 | 11,868 | 11,891 | 11,920 | 11,975 |
| Tiny Yurts | 10,843 | 10,846 | 10,854 | 10,864 | 10,876 | 10,895 | 10,949 | 11,030 |
| 20461 Dioretsa | 9,251 | 9,261 | 9,260 | 9,265 | 9,276 | 9,294 | 9,321 | 9,365 |
| Dante | 10,524 | 10,524 | 10,532 | 10,544 | 10,555 | 10,564 | 10,589 | 10,633 |
| 13th Floor | 11,128 | 11,128 | 11,144 | 11,152 | 11,163 | 11,179 | 11,219 | 11,285 |
| Spectral Horn | 10,617 | 10,614 | 10,627 | 10,634 | 10,645 | 10,656 | 10,684 | 10,725 |
| **Total** | **64,206** | **64,216** | **64,264** | **64,316** | **64,383** | **64,479** | **64,682** | **65,013** |

Compared with the previous search, 20 of the 48 regular ZIPs were smaller, 23 were the same size and 5 were larger. Unicorn Mining Co was 6 bytes larger at 32 MB. Dante was 1 byte larger at 512 MB. 13th Floor was 4 bytes larger at 4,096 MB. Spectral Horn was 2 bytes larger at 4,096 MB and 1 byte larger at 128 MB.

Fast decoder at each budget (`--fast-decode -m MB`)

| Game | 4,096 MB | 2,048 MB | 1,024 MB | 512 MB | 256 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,897 | 11,897 | 11,902 | 11,913 | 11,923 | 11,944 | 11,975 | 12,027 |
| Tiny Yurts | 10,898 | 10,902 | 10,910 | 10,921 | 10,932 | 10,951 | 11,005 | 11,085 |
| 20461 Dioretsa | 9,304 | 9,313 | 9,317 | 9,326 | 9,332 | 9,350 | 9,371 | 9,421 |
| Dante | 10,575 | 10,572 | 10,582 | 10,592 | 10,603 | 10,615 | 10,640 | 10,687 |
| 13th Floor | 11,180 | 11,182 | 11,199 | 11,206 | 11,216 | 11,233 | 11,271 | 11,338 |
| Spectral Horn | 10,671 | 10,668 | 10,679 | 10,687 | 10,701 | 10,711 | 10,739 | 10,780 |
| **Total** | **64,525** | **64,534** | **64,589** | **64,645** | **64,707** | **64,804** | **65,001** | **65,338** |

#### Decode time at higher memory budgets

Median decode times in milliseconds. Each pair shows the regular decoder followed by the fast decoder at the same budget.

| Game | 1,024 MB | Fast 1,024 MB | 2,048 MB | Fast 2,048 MB | 4,096 MB | Fast 4,096 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 367.9 | 258.4 | 415.4 | 312.7 | 494.8 | 393.9 |
| Tiny Yurts | 457.0 | 347.8 | 534.2 | 430.4 | 641.3 | 545.9 |
| 20461 Dioretsa | 319.9 | 259.9 | 372.4 | 308.3 | 464.6 | 389.8 |
| Dante | 332.0 | 242.0 | 382.9 | 282.1 | 452.3 | 366.3 |
| 13th Floor | 400.4 | 306.1 | 452.1 | 368.1 | 541.7 | 453.4 |
| Spectral Horn | 326.4 | 256.4 | 383.1 | 307.6 | 470.5 | 392.6 |
| **Mean per game** | **367.3** | **278.4** | **423.3** | **334.9** | **510.9** | **423.6** |

#### Direct indexing and block mapping

For scripts up to 128 KiB, Rustroller can use direct indexing with 16-bit states, pair successors and surprise updates. On these six inputs the search chose 30 prediction columns. Each column had 22 address bits at 512 MB, 23 at 1,024 MB, 24 at 2,048 MB and 26 at 4,096 MB. Each extra bit doubles the slots available to that predictor. Fewer collisions can make the ZIP smaller, but writes spread across more memory pages.

In the earlier 30-column layout experiment, before the final ZIP pass, the smallest 25-bit variant totaled 64,226 bytes, one byte more than the 24-bit layout. At 26 bits the decoder uses `-1>>>6` to keep the low 26 bits of each hash. The array length must fit a signed 32-bit integer because the decoder uses a JavaScript left shift. With 30 prediction columns and one successor column, its array length is `31<<26`. One more column would set the sign bit.

A leading marker and three seven-bit characters give the successor keys 22 bits. The decoder reserves a full column for them so it can add one to the column index without a separate offset. In an earlier comparison, this saved 17 bytes across the default ZIPs and 13 bytes at 4,096 MB compared with the same layouts using an unpadded 22-bit offset.

The context budget covers predictions. Including successor storage and padding, the decoder reserves 280, 540, 1,060 and 4,161 MB respectively at the four budgets above. Only pages the decoder touches need physical memory. At 4,096 MB, peak renderer memory averaged 855 MB including the game. Use a smaller budget on devices that cannot reserve the full array.

These four layouts omit the update cache to keep the ZIP small. Tighter budgets keep the cache for faster decoding. Other layouts use direct indexing up to 512 MiB of prediction cells before padding. Larger tables in those layouts use blocks of 64 cells. This includes the 30-column model on scripts over 128 KiB at 1,024 MB and above. With 33 columns at 2,048 MB, even 23-bit columns exceed the direct indexing threshold. Rustroller keeps all 24 bits and uses block mapping.

Mapping costs a directory lookup per prediction but keeps writes close together. In earlier tests to isolate that lookup, we decoded identical Unicorn Mining Co payloads with and without mapping, with the update cache disabled in both. At 1,024 MB, mapping reduced minor page faults from 207,685 to 67,404. At 32 MB, the reduction was only 22,495 to 21,161. At 1,024 MB mapping cut median decode time from 443 to 358 ms. At 32 MB it increased from 279 to 297 ms. These diagnostics used three launches per layout and stopped before the game ran.

A second cost came from calculating the same prediction updates repeatedly. In a three-run test on Unicorn Mining Co and Dante at 32 MB, adding an update cache to direct indexing reduced the mean of the two median decode times from 259 to 222 ms with identical compression parameters. With the usual 16-bit states, the decoder can store these results in a gap between the pair and triple successor keys. This needs no extra allocation. The mixer, rANS decoder and update formula are shared.

<details>
<summary>Earlier 512 MB layout experiment</summary>

We previously switched from block mapping to direct indexing with an update cache at 512 MB. In that experiment the best ZIPs used 23-bit contexts. With 30 columns of predictors and the successor cells included, rounding within the budget shortened the array length from `255852544` to `256e6`.

Holding the 512 MB compression parameters and payloads fixed, direct indexing saved 93 bytes across the six ZIPs. With fresh searches it saved 87 bytes, taking the total from 44 bytes above 256 MB to 43 bytes below it. Each 512 MB ZIP was smaller than its 256 MB counterpart.

We rotated four builds through five offline Chromium launches per input. The two 512 MB versions averaged 348.8 ms before and 352.2 ms after the change. In the same session, the 1,024 MB builds averaged 362.9 ms and the 256 MB builds averaged 301.4 ms. Unicorn Mining Co at 512 MB beat the previous 1,024 MB layout by 3 bytes and 12.2 ms.

Direct indexing spread writes over more pages. At the 512 MB budget, mean peak renderer memory was 276 MB with block mapping and 447 MB with direct indexing. In a separate test using the same payload, the median number of minor page faults before Unicorn Mining Co ran was 55,255 with block mapping and 136,732 with direct indexing.

| Game | ZIP bytes mapped | ZIP bytes direct | Change (bytes) | Mapped (ms) | Direct (ms) | Peak change (MB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,876 | 11,861 | -15 | 349.0 | 342.8 | +150.5 |
| Tiny Yurts | 10,883 | 10,866 | -17 | 451.6 | 439.2 | +180.6 |
| 20461 Dioretsa | 9,291 | 9,280 | -11 | 302.0 | 322.1 | +168.8 |
| Dante | 10,565 | 10,548 | -17 | 294.9 | 315.4 | +165.4 |
| 13th Floor | 11,173 | 11,158 | -15 | 381.7 | 369.7 | +181.8 |
| Spectral Horn | 10,652 | 10,640 | -12 | 313.7 | 323.9 | +178.5 |

</details>

**Earlier experiments with smaller budgets**

Before the final ZIP pass, we rotated three versions through five offline Chromium launches for each of the six inputs at each budget of 256 MB or less. The original decoder used direct indexing and an update cache. The mapped version used the large-table layout at every budget. The current decoder used direct indexing and the compact cache at these four budgets. The versions searched independently, so their compression parameters could differ. The ZIP columns show changes in bytes per input. Peak memory includes the game.

| Budget (MB) | Original (ms) | Mapped (ms) | Current (ms) | ZIP bytes vs original | ZIP bytes vs mapped | Peak MB vs mapped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 | 317.6 | 340.8 | 302.9 | -2 | -14 | +78.9 |
| 128 | 290.2 | 338.1 | 273.4 | +1 | -13 | +29.8 |
| 64 | 276.7 | 323.3 | 259.3 | +1 | -16 | +10.6 |
| 32 | 263.2 | 311.2 | 248.9 | -2 | -17 | +2.6 |

Direct indexing increased peak renderer memory by 79 MB at 256 MB compared with block mapping. It stayed within 3 MB of the original decoder at all four budgets on average.

Changes per input below compare the current decoder with the original at the same budget. Negative values indicate a smaller ZIP or faster decoding.

| Game | 256 MB bytes | 256 MB ms | 128 MB bytes | 128 MB ms | 64 MB bytes | 64 MB ms | 32 MB bytes | 32 MB ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | -3 | -7.6 | +2 | -12.4 | +1 | -18.4 | -5 | -17.0 |
| Tiny Yurts | -1 | -12.7 | 0 | -17.5 | +1 | -22.5 | 0 | -20.0 |
| 20461 Dioretsa | +1 | -14.2 | +1 | -9.5 | +4 | -15.4 | +5 | +3.4 |
| Dante | -2 | -19.3 | -1 | -21.9 | +1 | -14.1 | -1 | -8.5 |
| 13th Floor | -2 | -24.9 | 0 | -20.1 | -1 | -24.2 | -1 | -29.5 |
| Spectral Horn | -2 | -9.0 | +1 | -19.4 | -1 | -10.0 | -9 | -14.3 |

The only slower median was 20461 Dioretsa at 32 MB. We repeated that comparison with the same two ZIPs over 15 additional rounds, alternating launch order. The current decoder was faster in 13 rounds. Its median was 226.7 ms against 238.9 ms for the original. The table retains the first five runs.

<details>
<summary>Earlier search and decoder, including intermediate budgets and saved builds</summary>

These historical tables use the earlier search and the original decoder throughout.

| Budget (MB) | Contexts (MB) | Total ZIP bytes | Extra bytes per game | Build (ms) | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 1,020 | 64,299 | 0 | 804 | 427 | 600 | 590 |
| 512 | 504 | 64,399 | 17 | 1,003 | 369 | 547 | 449 |
| 500 | 500 | 64,442 | 24 | 884 | 350 | 523 | 432 |
| 256 | 252 | 64,441 | 24 | 992 | 320 | 491 | 340 |
| 250 | 244 | 64,487 | 31 | 1,127 | 310 | 485 | 332 |
| 128 | 126 | 64,528 | 38 | 1,026 | 292 | 463 | 276 |
| 64 | 64 | 64,715 | 69 | 1,007 | 276 | 449 | 224 |
| 32 | 32 | 65,053 | 126 | 1,011 | 256 | 428 | 218 |
| 16 | 15.8 | 65,613 | 219 | 1,015 | 254 | 425 | 207 |
| 8 | 8 | 66,446 | 358 | 973 | 248 | 421 | 202 |
| 1 | 1 | 70,959 | 1,110 | 1,040 | 244 | 415 | 199 |

| Game | 1,024 MB | 512 MB | 500 MB | 256 MB | 250 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,858 | 11,862 | 11,878 | 11,874 | 11,881 | 11,892 | 11,923 | 11,978 |
| Tiny Yurts | 10,862 | 10,871 | 10,883 | 10,883 | 10,895 | 10,905 | 10,954 | 11,030 |
| 20461 Dioretsa | 9,272 | 9,281 | 9,284 | 9,284 | 9,291 | 9,295 | 9,319 | 9,366 |
| Dante | 10,538 | 10,554 | 10,554 | 10,558 | 10,564 | 10,567 | 10,590 | 10,637 |
| 13th Floor | 11,140 | 11,192 | 11,200 | 11,193 | 11,206 | 11,212 | 11,242 | 11,303 |
| Spectral Horn | 10,629 | 10,639 | 10,643 | 10,649 | 10,650 | 10,657 | 10,687 | 10,739 |
| **Total** | **64,299** | **64,399** | **64,442** | **64,441** | **64,487** | **64,528** | **64,715** | **65,053** |

We checked ZIP extraction with Info-ZIP, Python’s `zipfile` and libarchive at 1,024, 500 and 250 MB. Five rebuilds per game averaged 77, 88 and 88 ms respectively.

#### Rebuilds with saved `-OO` parameters

You can try a smaller budget without repeating the five-minute search. We rebuilt each game using its 1,024 MB `rustroller.json` and timed five Chromium launches per game at each budget. We measured all four budgets in rotation, including a new set of launches at 1,024 MB.

| Budget (MB) | Total ZIP bytes | Extra bytes per game | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 64,097 | 0 | 420 | 592 | 585 |
| 512 | 64,187 | 15 | 362 | 535 | 444 |
| 256 | 64,226 | 22 | 318 | 489 | 339 |
| 128 | 64,301 | 34 | 290 | 462 | 275 |

</details>

## Roadroller comparisons

For [Roadroller](https://www.npmjs.com/package/roadroller/v/2.1.0) and [Roadroller+](https://github.com/burntcustard/roadroller/tree/85f46f296b122648d997a7c015306164153916d0), we inserted the packed script into the HTML, created a ZIP with JSZip at DEFLATE level 9 and ran `advzip -z -4 -i 10 packed.zip` (AdvanceCOMP 2.1). We used the same ZIP steps for the original script without packing. The Optimized builds of Roadroller and Roadroller+ used saved parameters and 8,000 advzip iterations, matching [Unicorn Mining Co’s release build](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L297-L311). Rustroller created its own ZIP.

In the Unicorn Mining Co chart, each fresh search for Roadroller and Roadroller+ combines one CLI run (Node.js seed 1) with the median of five ZIP runs on that output. For Optimized we timed five complete rebuilds with saved parameters and used the median. Roadroller+ used [Unicorn Mining Co’s build options](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/vite-js13k.js#L130-L148), including decoder globals, SSE, a 2,000 MB memory limit and Zopfli scoring of the wrapped HTML during search.

The three Js13kGames charts and the tables below show medians from five fresh builds per tool and game. We used each packer’s defaults and measured Rustroller a second time with `--fast-decode`. All builds started without saved compression parameters. We reused the earlier Roadroller and Roadroller+ measurements from the same laptop. Roadroller and Roadroller+ used Node.js seeds 1–5. Rustroller used automatic threading. We rotated the game order and averaged the six game medians before rounding times to the nearest millisecond.

The Unicorn Mining Co chart uses the [build timings](#build-time-by-packer) for Rustroller’s `-O1` points, 839 ms by default and 974 ms with `--fast-decode`. Each `-O1` and `-O2` point for Rustroller uses the median build time from five fresh builds and the ZIP size from that run. To reproduce either Optimized point, copy the [corresponding saved parameters](#unicorn-mining-co-optimized-builds) to `rustroller.json` beside the game in a fresh directory and build with the same options.

At `-OO`, we sent Roadroller and Roadroller+ a stop signal at 300 seconds. Finishing the search and creating the ZIP brought their build times to 300 s and 301 s respectively. Rustroller includes the ZIP overhead during search and retains the smallest verified ZIP until stopped.

To repeat the full benchmark and the thorough Unicorn Mining Co timing, use the `x86-64-v3` build with automatic threading on the same machine.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser
npm run benchmark -- unicorn-mining-co -O2 --runs 5 --threads 0
```

### ZIP size by packer

| Game | Roadroller (bytes) | Roadroller+ (bytes) | Rustroller (bytes) | `-f` (bytes) |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 14,124 | 13,653 | 11,847 | 12,027 |
| Tiny Yurts | 13,360 | 12,841 | 10,854 | 11,085 |
| 20461 Dioretsa | 10,900 | 10,545 | 9,260 | 9,421 |
| Dante | 12,167 | 11,862 | 10,532 | 10,687 |
| 13th Floor | 13,161 | 12,762 | 11,144 | 11,338 |
| Spectral Horn | 12,295 | 11,959 | 10,627 | 10,780 |
| **Mean per game** | **12,668** | **12,270** | **10,711** | **10,890** |

### Build time by packer

Build times include ZIP creation and recompression. We ran all three packers on the same laptop in performance mode, one build at a time. The laptop ran on battery power when we updated the Rustroller CLI timings. We kept the earlier decode measurements because the HTML and ZIP hashes matched for all six games in both `-O1` modes.

For the build time chart, we ran five fresh Rustroller builds per game with the defaults and five in a separate round with `--fast-decode`. We averaged the two medians before rounding. The absolute difference between the medians averaged 98 ms per game. Individual Rustroller builds took 701 to 979 ms. The [memory comparison](#choosing-a-memory-budget) and [search level comparison](#search-levels) used separate timing sessions.

| Game | Roadroller | Roadroller+ | Rustroller | Rustroller `-f` | Rustroller average |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 2,532 ms | 5,097 ms | 839 ms | 974 ms | 907 ms |
| Tiny Yurts | 3,385 ms | 7,166 ms | 806 ms | 934 ms | 870 ms |
| 20461 Dioretsa | 2,173 ms | 4,384 ms | 750 ms | 785 ms | 767 ms |
| Dante | 2,425 ms | 4,926 ms | 780 ms | 858 ms | 819 ms |
| 13th Floor | 2,538 ms | 5,050 ms | 821 ms | 929 ms | 875 ms |
| Spectral Horn | 2,109 ms | 4,398 ms | 719 ms | 827 ms | 773 ms |
| **Mean per game** | **2,527 ms** | **5,170 ms** | **786 ms** | **884 ms** | **835 ms** |

We also compared the refactor that reuses each decoder with the [previous build](https://github.com/burntcustard/rustroller/commit/53780d27975493bcbcc973285a355675c4799096). We alternated the two binaries for ten pairs of fresh builds per game in each mode. The mean of the 12 medians went from 928 ms to 922 ms. That 6 ms difference was smaller than the variation between runs. Every pair produced byte-identical HTML and ZIP files.

### Decode time by packer

Rustroller used the default `-O1` search. We timed one launch per build for all three packers in fresh offline Chromium tabs. Timing starts when the decoder runs and stops when it passes the source to `eval`. ZIP extraction, execution of the reconstructed code and painting are excluded.

| Game | Roadroller | Roadroller+ | Rustroller | `-f` |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 454 ms | 648 ms | 368 ms | 152 ms |
| Tiny Yurts | 627 ms | 771 ms | 457 ms | 225 ms |
| 20461 Dioretsa | 399 ms | 515 ms | 320 ms | 159 ms |
| Dante | 463 ms | 586 ms | 332 ms | 133 ms |
| 13th Floor | 460 ms | 603 ms | 400 ms | 183 ms |
| Spectral Horn | 375 ms | 528 ms | 326 ms | 150 ms |
| **Mean per game** | **463 ms** | **609 ms** | **367 ms** | **167 ms** |

## Examples

The six chart inputs come from a [pinned snapshot of the prepared files](https://github.com/burntcustard/rustroller/tree/08e2b930ff3671f77988a6bd963823c31f6d0eba/benchmark). This keeps the original bytes and snapshot comparisons reproducible without tracking game code in the working tree. Each cached game has an `index.html` that loads its minified `input.js` with `<script src="input.js"></script>`. The benchmark runs `rustroller index.html` on a temporary copy of both files.

| Example | Source of the two files |
|---|---|
| Unicorn Mining Co | [Search build](https://github.com/burntcustard/unicorn-mining-co/tree/ff08937991bb036a15b62ff2c6c7b0398f950486) outputs `dist/minified.js` and `dist/roadroller-wrapper.html`. Replace the packing script tag with the one above. The [competition parameters](https://github.com/burntcustard/unicorn-mining-co/blob/ff08937991bb036a15b62ff2c6c7b0398f950486/plugins/roadroller-args.js) are for Roadroller+. |
| Tiny Yurts | [Vite plugin](https://github.com/burntcustard/tiny-yurts/tree/ba6423b477e9d46699f032f16cf89487a98a3e20) writes `dist/minified.js`. Use the HTML before packing and replace the inline script with the external script tag. |
| 20461 Dioretsa | [Build](https://github.com/burntcustard/20461-dioretsa/tree/b6cac7b4fd55685eae3ed7bddd930c8ccb01fe07) outputs `dist/main.min.js`. Append the external script tag to `src/index.html`. |

### Js13kGames overall winners

These MIT-licensed examples use the competition repositories at the authors’ submission revisions. The cache includes each original license. We stopped the builds before Roadroller and omitted music. The benchmarks use the adapted inputs, so ZIP sizes can differ from the submitted games.

| Winner | Source and preparation |
|---|---|
| Dante ([2022](https://Js13kGames.com/2022/games/dante)) | [Salvatore Previti’s submission](https://github.com/Js13kGames/dante/tree/a3b10a9c3e2ac3950ae432f8f8e4c501b19b938e). Omit the music module and controls and skip intermediate dprint formatting. Use the minified script just before `new Packer` in `dev/builder/steps/js-roadroller.ts`. Keep the HTML shell and replace its inline script with the external script tag. |
| 13th Floor ([2024](https://Js13kGames.com/2024/games/13th-floor)) | [Robert Louie’s submission](https://github.com/Js13kGames/13th-floor/tree/55dd631334247cbd5e176ed9a314f6c5460832f3). Remove the song, its instruments and playback calls. Use the checked-in shaders and run Vite and Closure Compiler in advanced mode. Keep `dist/output.js` including the `document.write` prefix. |
| Spectral Horn ([2026](https://Js13kGames.com/2026/games/spectral-horn)) | [Filip Paulů’s submission](https://github.com/Js13kGames/spectral-horn/tree/dc14d414a576cf4e59c410b509b87771107cd3f2). Omit the audio module, calls and controls. Use `combinedJs` from `build.ts`, which writes the minified page and runs the esbuild and Terser bundle. |

## Browser compatibility

Run the compatibility suite with Chromium installed as described [above](#benchmark-options). It makes one fresh `-O1` build per input with automatic threading. To repeat individual checks, pass the names from their competition URLs.

```sh
npm run test:compatibility
npm run test:compatibility -- --fast-decode
npm run test:compatibility -- ghosted panzercorn
```

The suite extracts the single HTML file from each ZIP, verifies its CRC and compares it with the CLI output. In one Chromium page it captures the decoded JavaScript before execution and compares the syntax tree with the prepared input using Acorn. In another offline page it opens the exact extracted HTML and checks for a specific response to mouse or keyboard input. A missing resource, uncaught exception or failed interaction fails the run. The suite continues through the remaining inputs. It removes each temporary build directory and prints the results to the terminal.

### Selection

We took the first five eligible games in the overall top ten for [2022](https://js13kgames.com/2022/blog/winners-announced), [2023](https://js13kgames.com/2023/blog/winners-announced), [2024](https://js13kgames.com/2024/blog/winners-announced), [2025](https://js13kgames.com/2025/blog/winners-announced) and [2026](https://js13kgames.com/2026/blog/winners-announced). We checked the [submission repositories](https://github.com/Js13kGames) for license files, README terms and package metadata. We included games with open licenses and games where we found no explicit license. The suite uses the games locally and does not redistribute them.

We skipped [Dying Dreams](https://github.com/Js13kGames/dying-dreams/blob/613bc09040d2e8cfabbce6fbb0ecfa943d3c0def/README.md#license) (2022 #2), [Path to Glory](https://github.com/Js13kGames/path-to-glory/blob/ef7bfd8b0f249c2851a167ebc237189e51788fae/README.md#license) (2023 #1) and [CLAWSTRIKE](https://github.com/Js13kGames/clawstrike#license) (2025 #1) for noncommercial restrictions. [Triska the Ninja Cat](https://github.com/Js13kGames/triska-the-ninja-cat#copyright) (2025 #4) reserves all rights and [Black Cat Squadron](https://github.com/Js13kGames/black-cat-squadron/blob/8e11d27f638acff064fc8a8e732f00506bb98fa3/LICENSE) (2025 #5) has proprietary terms.

Dante, Tiny Yurts, 13th Floor and Spectral Horn reuse the [chart inputs](#examples). The other 21 use the competition pages from `play.js13kgames.com`. We move the inline script to `input.js` and embed the six required PNGs as data URLs. Castle Escape uses fallback fonts. We decode Panzercorn’s Roadroller payload in offline Chromium before building. For Gjallarhorn we wrap top-level `await` in an async function and omit the external MIDI track and its playback handler. These adaptations affect the ZIP sizes.

### One fresh build per game

All 25 games also passed with `--fast-decode`. All fit the 13,312-byte target with the fast decoder at 32 MB. Their ZIPs totaled 272,583 bytes, averaging 160 extra bytes per game compared with the defaults below. The increase ranged from 109 bytes for Non-Mewtonian Cat to 231 bytes for Tiny Yurts.

Compared with the previous search, 14 ZIPs were smaller and 9 were the same size. Charon Jr. was 1 byte larger and Non-Mewtonian Cat was 5 bytes larger. Castle Escape saved the most at 8 bytes. The combined ZIP size was 268,607 bytes with the previous search and 268,571 bytes with the new one.

All 25 passed in offline Chromium 160.0.8195.19 at 960 × 600 on Linux with an Intel Core Ultra X7 358H. Build time includes the parameter search and writing the ZIP. Decode time ends when Rustroller hands off the reconstructed script. These single runs check compatibility and are separate from the five-run chart medians. Chromium ran muted with autoplay allowed. The checks cover startup and the listed interaction on desktop.

| Year | Rank | Game | License | ZIP bytes | Build (ms) | Decode (ms) | Response to input |
| ---: | ---: | --- | --- | ---: | ---: | ---: | --- |
| 2022 | 1 | [Dante](https://js13kgames.com/2022/games/dante) | [MIT](https://github.com/Js13kGames/dante) | 10,532 | 768 | 327 | Play, then Escape restores the menu |
| 2022 | 3 | [Norman the Necromancer](https://js13kgames.com/2022/games/norman-the-necromancer) | [None found](https://github.com/Js13kGames/norman-the-necromancer) | 10,737 | 676 | 299 | Click starts combat and shows health |
| 2022 | 4 | [Soul Jumper](https://js13kgames.com/2022/games/soul-jumper) | [ISC](https://github.com/Js13kGames/soul-jumper) | 9,740 | 767 | 336 | T starts a level and shows the death counter |
| 2022 | 5 | [The Neatness](https://js13kgames.com/2022/games/the-neatness) | [GPL-3.0](https://github.com/Js13kGames/the-neatness) | 8,421 | 817 | 334 | Drag connects the dots and opens puzzle two |
| 2022 | 6 | [Charon Jr.](https://js13kgames.com/2022/games/charon-jr) | [None found](https://github.com/Js13kGames/charon-jr) | 11,167 | 766 | 326 | Enter starts the race timer |
| 2023 | 2 | [Merlin vs Alfonso](https://js13kgames.com/2023/games/merlin-vs-alfonso) | [None found](https://github.com/Js13kGames/merlin-vs-alfonso) | 9,917 | 801 | 342 | Continue opens the dragging tutorial |
| 2023 | 3 | [Casual Crusade](https://js13kgames.com/2023/games/casual-crusade) | [MIT](https://github.com/Js13kGames/casual-crusade) | 11,555 | 749 | 431 | Play reveals the board and life counter |
| 2023 | 4 | [Tiny Yurts](https://js13kgames.com/2023/games/tiny-yurts) | [MIT](https://github.com/Js13kGames/tiny-yurts) | 10,854 | 821 | 468 | Start shows January |
| 2023 | 5 | [Upyri](https://js13kgames.com/2023/games/upyri) | [None found](https://github.com/Js13kGames/upyri) | 11,169 | 821 | 386 | Two clicks enter first-person play |
| 2023 | 6 | [Castle Escape (2023)](https://js13kgames.com/2023/games/castle-escape-2023) | [None found](https://github.com/Js13kGames/castle-escape-2023) | 11,764 | 886 | 439 | New game opens the cell |
| 2024 | 1 | [13th Floor](https://js13kgames.com/2024/games/13th-floor) | [MIT](https://github.com/Js13kGames/13th-floor) | 11,144 | 826 | 409 | Start reveals the health bar |
| 2024 | 2 | [Coup Ahoo](https://js13kgames.com/2024/games/coup-ahoo) | [MIT](https://github.com/Js13kGames/coup-ahoo) | 11,216 | 831 | 439 | Roll reveals Keep |
| 2024 | 3 | [Ghosted](https://js13kgames.com/2024/games/ghosted) | [MIT](https://github.com/Js13kGames/ghosted) | 9,947 | 764 | 293 | Enter highlights Start Game |
| 2024 | 4 | [13 Steps to Escape](https://js13kgames.com/2024/games/13-steps-to-escape) | [MIT](https://github.com/Js13kGames/13-steps-to-escape) | 10,770 | 734 | 346 | Enter opens character customization |
| 2024 | 5 | [The Way of the Dodo](https://js13kgames.com/2024/games/the-way-of-the-dodo) | [None found](https://github.com/Js13kGames/the-way-of-the-dodo) | 11,417 | 890 | 458 | Space makes the bird jump |
| 2025 | 2 | [Cat Survivors](https://js13kgames.com/2025/games/cat-survivors) | [None found](https://github.com/Js13kGames/cat-survivors) | 11,369 | 816 | 382 | Click starts level one |
| 2025 | 3 | [Witchcat](https://js13kgames.com/2025/games/witchcat) | [MIT](https://github.com/Js13kGames/witchcat) | 11,852 | 790 | 342 | Right arrow scrolls past a checkpoint |
| 2025 | 6 | [Catculus](https://js13kgames.com/2025/games/catculus) | [MIT](https://github.com/Js13kGames/catculus) | 11,112 | 739 | 411 | Play reveals the lives counter |
| 2025 | 7 | [Non-Mewtonian Cat](https://js13kgames.com/2025/games/non-mewtonian-cat) | [GPL-3.0](https://github.com/Js13kGames/non-mewtonian-cat) | 7,619 | 606 | 261 | Click opens level selection |
| 2025 | 8 | [Whiskers Witch Adventure](https://js13kgames.com/2025/games/whiskers-witch-adventure) | [MIT](https://github.com/Js13kGames/whiskers-witch-adventure) | 11,466 | 927 | 434 | Start reveals the 0 / 13 counter |
| 2026 | 1 | [Spectral Horn](https://js13kgames.com/2026/games/spectral-horn) | [MIT](https://github.com/Js13kGames/spectral-horn) | 10,627 | 809 | 338 | Select level two and see Prismatic Party |
| 2026 | 2 | [Panzercorn](https://js13kgames.com/2026/games/panzercorn) | [MIT](https://github.com/Js13kGames/panzercorn) | 11,502 | 773 | 326 | Start in desktop mode and see health hearts |
| 2026 | 3 | [HueCorn](https://js13kgames.com/2026/games/huecorn) | [ISC](https://github.com/Js13kGames/huecorn) | 11,468 | 905 | 431 | Click starts level one |
| 2026 | 4 | [Gjallarhorn](https://js13kgames.com/2026/games/gjallarhorn) | [None found](https://github.com/Js13kGames/gjallarhorn) | 9,697 | 628 | 285 | Play opens the board and dialogue |
| 2026 | 5 | [PRISMHOOF](https://js13kgames.com/2026/games/prismhoof) | [CC0](https://github.com/Js13kGames/prismhoof) | 11,509 | 833 | 376 | Enter opens the story prompt |
| | | **Median across 25 games** | | **11,144** | **801** | **346** | |
