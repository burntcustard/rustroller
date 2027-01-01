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
| `-O1`, `-O2`, `-OO` | Select the quick (default), thorough or infinite search. The benchmark stops `-OO` after five minutes per input. The aliases `-01` and `-02` also work. |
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

The six ZIPs totaled **64,109 bytes** with the CLI defaults. We ran one build at a time on Linux with a Ryzen 7 5800X3D, 32 GB of RAM and the `balance_performance` power preference. Rustroller used the release `x86-64-v3` build and automatic threading (`--threads 0`). We averaged the six game medians before rounding. The memory chart uses the same Ryzen desktop. Earlier experiments used an Intel Core Ultra X7 358H laptop.

### CPU build times

We compared three CPU builds on the same desktop. The [original build](https://github.com/burntcustard/rustroller/commit/ca1c311011db74f0ef36373f4def7c6b6759bec9) is the baseline. The second build overlapped more work across threads. The current build also uses a more compact mixer on x86-64 and shares the dictionary and selector searches between both decoders. Each cell shows the median of five fresh `-O1` builds.

Compared with the second build, the current build gave **5% faster build times** by default and **8% faster build times** with `--fast-decode`. Compared with the original build, the gains were 22% and 30% respectively.

| Game | Original | Threading | Current | Original `-f` | Threading `-f` | Current `-f` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 1,010 ms | 889 ms | 825 ms | 973 ms | 813 ms | 745 ms |
| Tiny Yurts | 969 ms | 800 ms | 1,017 ms | 950 ms | 753 ms | 911 ms |
| 20461 Dioretsa | 921 ms | 798 ms | 750 ms | 893 ms | 757 ms | 674 ms |
| Dante | 962 ms | 800 ms | 782 ms | 921 ms | 782 ms | 680 ms |
| 13th Floor | 1,006 ms | 885 ms | 759 ms | 969 ms | 822 ms | 745 ms |
| Spectral Horn | 909 ms | 789 ms | 594 ms | 872 ms | 731 ms | 544 ms |
| **Mean per game** | **963 ms** | **827 ms** | **788 ms** | **930 ms** | **776 ms** | **717 ms** |

We replayed the saved compression parameters from all 60 fresh builds. Every HTML file and ZIP matched byte for byte. All six games passed startup and interaction checks in offline Chrome with both decoders.

The compact mixer plans which rows of weights each input byte will use and stores only the rows the input visits. It pads each row to 32 columns for vector operations. The mixer still updates the weights after each bit in decoder order.

#### Rebuilding with saved parameters

A separate test on the same Ryzen desktop compares fresh default builds with rebuilds that reuse `rustroller.json`. Each game starts in a fresh directory in each of five rounds. The CLI runs twice with identical input and options (`-O1 --threads 0`), first to search and then to reuse the saved compression parameters. All 30 rebuilds reproduce the corresponding ZIP byte for byte.

The table shows the median time per game and the mean of those medians. Both columns include ZIP creation.

| Game | Fresh search and build | Rebuild with saved parameters |
| --- | ---: | ---: |
| Unicorn Mining Co | 795 ms | 67 ms |
| Tiny Yurts | 966 ms | 81 ms |
| 20461 Dioretsa | 706 ms | 59 ms |
| Dante | 723 ms | 59 ms |
| 13th Floor | 725 ms | 70 ms |
| Spectral Horn | 589 ms | 57 ms |
| **Mean per game** | **751 ms** | **66 ms** |

#### Shared CPU search

Compared with the CPU search before we shared the dictionary and selector trials, default builds averaged 788 ms per game (previously 921 ms), with 2 bytes saved in total. With `-f`, builds averaged 717 ms (previously 668 ms), with 162 bytes saved in total. We calculated differences before rounding.

| Game | ZIP change | Build time change | ZIP change `-f` | Build time change `-f` |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 0 B | -129 ms | -85 B | +46 ms |
| Tiny Yurts | 0 B | -9 ms | -27 B | +232 ms |
| 20461 Dioretsa | +1 B | -159 ms | -44 B | +21 ms |
| Dante | 0 B | -144 ms | 0 B | +5 ms |
| 13th Floor | -1 B | -195 ms | -6 B | +51 ms |
| Spectral Horn | -2 B | -164 ms | 0 B | -64 ms |

We also isolated the [branch-and-bound search](#how-the-search-grows) in a development build. We ran each game once per decoder with four combined selector changes in the opening batch, then compared the output with four more single changes in those slots. The combinations saved 3 bytes on 20461 Dioretsa with `-f`. The other eleven ZIPs matched byte for byte. The overall gains above include the changes to the opening probes and dictionary search.

On Unicorn Mining Co, we kept those four opening combinations and varied the order of later `-O2` trials. Each row shows one development run per decoder. Every batch started with single changes.

| Order after single changes | Default | `-f` |
| --- | ---: | ---: |
| Combinations before pairs | 11,764 B | 11,923 B |
| Reserve four places for combinations | 11,763 B | 11,922 B |
| Pairs first, then combinations if space remains | 11,763 B | 11,919 B |

In the first regular run, branch-and-bound took 7.36 ms across 37 calls once the individual estimates were ready. It reached 17,469 complete combinations out of 20,703,084,544 possibilities before checking the shortlisted models with the mixer. The expensive part was testing those models. Giving pairs priority produced the smallest ZIPs in this comparison.

#### Grouping dictionary markers on the CPU

In an earlier test of dictionary markers, we compared five fresh `-O1` builds per game with the preceding CPU search. Both searches already grouped words and tried repeated punctuation pairs. The new search also ranks ways to reassign four dictionary markers. The table uses the ZIP from each median-time build. We calculated differences before rounding.

| Game | Before marker search | With marker search | ZIP change | Build time change |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,770 B  881 ms | 11,767 B  954 ms | -3 B | +73 ms |
| Tiny Yurts | 10,832 B  894 ms | 10,828 B  1,026 ms | -4 B | +132 ms |
| 20461 Dioretsa | 9,221 B  784 ms | 9,214 B  909 ms | -7 B | +125 ms |
| Dante | 10,532 B  812 ms | 10,531 B  925 ms | -1 B | +114 ms |
| 13th Floor | 11,144 B  866 ms | 11,144 B  953 ms | 0 B | +88 ms |
| Spectral Horn | 10,627 B  751 ms | 10,627 B  758 ms | 0 B | +7 ms |

Marker reassignment saved 15 bytes across the six games. Mean build time increased by 90 ms.

##### Earlier dictionary results

We compared five fresh `-O1` builds per game before and after adding dictionary trials to the regular CPU search. All previous finalists still compete on complete ZIP size. The changes below use unrounded median times.

| Game | Without grouping | With grouping | ZIP change | Build time change |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,847 B  736 ms | 11,770 B  881 ms | -77 B | +146 ms |
| Tiny Yurts | 10,854 B  717 ms | 10,832 B  894 ms | -22 B | +177 ms |
| 20461 Dioretsa | 9,260 B  687 ms | 9,221 B  784 ms | -39 B | +97 ms |
| Dante | 10,532 B  703 ms | 10,532 B  812 ms | 0 B | +109 ms |
| 13th Floor | 11,144 B  741 ms | 11,144 B  866 ms | 0 B | +124 ms |
| Spectral Horn | 10,627 B  651 ms | 10,627 B  751 ms | 0 B | +100 ms |

The extra trials saved 138 bytes across three games. Dante, 13th Floor and Spectral Horn kept byte-identical ZIPs. Mean build time increased by 125 ms.

We also measured the two changes separately. Grouping words by JavaScript usage alone saved 59 bytes on Unicorn Mining Co. Looking at the actual neighboring characters and trying repeated punctuation pairs saved another 18 bytes there, 22 bytes on Tiny Yurts and 39 bytes on 20461 Dioretsa. All three searches used the same inputs and options.

Unicorn Mining Co selected `=>`, `&&`, `||` and `==`. Tiny Yurts selected `=>` alongside a different word order. Dioretsa selected `==`. Frequently repeated pairs can already be cheap to predict. On 13th Floor, the best of the four original JavaScript grouping trials was 104 bytes larger than the winning ZIP. For Dante it was 131 bytes larger. These trials use a different predictor layout as well as a different dictionary.

#### Earlier threading and rebuild measurements

We also compared the original and second builds using the compression parameters from each game’s fresh search. We alternated the two binaries for five pairs per game. The second build gave **49% faster build times** for rebuilds by default and **63% faster build times** with `--fast-decode`. These measurements predate the compact mixer and use different parameters from the [Optimized builds](#unicorn-mining-co-optimized-builds).

| Game | Original | Threading | Original `-f` | Threading `-f` |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 101 ms | 67 ms | 70 ms | 42 ms |
| Tiny Yurts | 110 ms | 81 ms | 95 ms | 60 ms |
| 20461 Dioretsa | 87 ms | 59 ms | 73 ms | 45 ms |
| Dante | 89 ms | 59 ms | 61 ms | 37 ms |
| 13th Floor | 93 ms | 60 ms | 88 ms | 54 ms |
| Spectral Horn | 90 ms | 58 ms | 68 ms | 42 ms |
| **Mean per game** | **95 ms** | **64 ms** | **76 ms** | **47 ms** |

Single-threaded rebuilds reproduced the same ZIPs.

The Ryzen has eight physical cores, sixteen logical CPUs and 96 MiB of shared L3 cache. Automatic threading lets the opening layouts run alongside the first proposals. Workers take another prediction column as soon as they finish, and the pair trials can overlap the estimates for selector substitutions. For a saved build, a spare worker prepares the large mixer tables while the predictors run. Once the bit stream starts, decoder compression runs alongside it. Each bit still needs the updated weights from the previous bit.

We measured CPU time and peak resident memory for the original and second builds separately with five alternating pairs of Unicorn Mining Co builds. Dividing process CPU time by elapsed time gives the average number of logical CPUs in use during a run. Each cell below is a median.

| Unicorn Mining Co | CPUs before | CPUs after | Peak MiB before | Peak MiB after |
| --- | ---: | ---: | ---: | ---: |
| `-O1` | 10.18 | 11.58 | 586 | 539 |
| `-O1 -f` | 9.54 | 11.57 | 534 | 476 |
| Optimized | 1.29 | 2.46 | 49 | 77 |
| Optimized `-f` | 1.19 | 2.26 | 35 | 46 |

We tested four, eight and sixteen workers on a single prediction matrix during development. On Unicorn Mining Co, the corresponding fresh build medians were 884, 857 and 864 ms. With `--fast-decode` they were 829, 817 and 822 ms. We kept eight workers per matrix and allowed other independent work to use the rest of the thread budget. The `--memory` setting controls the browser decoder’s context budget. Raising it does not reserve more cache on the build machine.

On the second build, restricting the entire process to eight threads gave 1,001 ms by default and 946 ms with `--fast-decode`. Automatic threading gave 871 and 845 ms in the corresponding resource measurements. A 46 s sample of each five-minute search averaged 11.6 and 11.64 logical CPUs respectively. All 16 were available. A single mixer must sum its predictors in decoder order and apply each error before it can calculate the next probability.

We also alternated seven pairs of builds compiled for `x86-64-v3` and for this Ryzen with `-Ctarget-cpu=native`, using the same LLVM inlining threshold. For `-O1`, `-O1 -f`, Optimized and Optimized `-f`, the release medians were 864, 818, 56, 39 ms respectively. The native medians were 848, 807, 56, 41 ms. Every ZIP matched its release counterpart.

### Other games at `-O2`

We ran one fresh build with the regular decoder on each of the other five games. These single runs are separate from the five-run chart medians. All five builds replayed exactly.

| Game | ZIP size and build time |
| --- | ---: |
| Tiny Yurts | 10,804 B  19.71 s |
| 20461 Dioretsa | 9,182 B  19.75 s |
| Dante | 10,509 B  19.72 s |
| 13th Floor | 11,125 B  19.67 s |
| Spectral Horn | 10,618 B  19.67 s |

The [dictionary comparison](dictionaries.md) swaps dictionaries between models to isolate why the earlier experimental search helped two games and hurt two others. The regular CPU search now tests common following bytes. In this comparison four games saved a total of 10 bytes and two retained identical ZIPs.

#### When to revisit a dictionary

In a development run on Unicorn Mining Co, the main CPU search tried 2,506 distinct parameter sets after the opening. An interval of 512 trials gave it four opportunities to reconsider the dictionary. Scheduling these visits between batches lets all workers help with both kinds of search and keeps the trial order independent of worker speed.

To isolate the effect of those visits, we kept the opening identical and ran three CPU searches per game. Each stopped exploring after the first batch to reach 2,200 trials and allowed up to four final passes over predictor orders and learning rates. All three versions tried ordinary dictionary edits. On a revisit, the new marker assignments could take the place of one batch of those edits or join them in a larger batch. These are diagnostic builds with a fixed trial threshold, separate from the timed `-O2` results.

| Game | No revisits | Replace one batch | Combine both batches |
| --- | ---: | ---: | ---: |
| Unicorn Mining Co | 11,762 B | 11,763 B | 11,764 B |
| Dante | 10,513 B | 10,518 B | 10,506 B |
| 20461 Dioretsa | 9,190 B | 9,184 B | 9,184 B |

With the same opening, replacing a batch saved 6 bytes on Dioretsa and cost 1 byte on Unicorn Mining Co and 5 bytes on Dante. Adding both sets of trials gave the smallest total in this comparison. The difference came from Dante. A change to a batch can also change the parents chosen in later rounds.

We kept the smaller batches for the regular search. In separate diagnostic builds with the usual `-O2` time budget, combining the batches produced 11,764 bytes on Unicorn Mining Co, 10,506 on Dante and 9,184 on Dioretsa. Compared with the release build measured in that experiment, this cost 1 byte on Unicorn Mining Co and saved 7 on Dante.

### Fast decoding

With `--fast-decode`, all six games fit the 13,312-byte target at 32 MB. Their ZIPs totaled **65,176 bytes**. Compared with the regular decoder at 1,024 MB, decoding took **296 ms less** on average for **178 extra bytes** per ZIP, or **1.67 ms saved per extra byte**.

The fast decoder reads numeric history keys and calculates mixer row offsets once per bit. Both loops over the predictors reuse those offsets. At a fixed budget with the same compression parameters, both decoders reconstruct the same payload. Fresh searches can select different parameters because Rustroller scores the decoder as part of the complete ZIP.

For a tighter limit such as `--fast-decode 11000`, Rustroller tries distinct table layouts with both decoders. It ranks layouts using [Ryzen decode times at seven budgets](#automatic-selection), interpolating between them. It checks complete ZIPs with the same compression parameters. If none fit on a fresh build, it also tries parameters tuned for the regular decoder at 1,024 MB. Extra trials can increase build time. With saved parameters it skips both parameter searches.

We measured five launches per game in offline Chrome 151.0.7922.137 and calculated time saved from the unrounded medians.

| Game | Extra bytes | Regular (ms) | `-f` (ms) | Saved (ms) |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | +175 | 533.8 | 260.4 | 273.4 |
| Tiny Yurts | +230 | 715.8 | 342 | 373.8 |
| 20461 Dioretsa | +162 | 514.4 | 243 | 271.4 |
| Dante | +156 | 507.2 | 232.5 | 274.7 |
| 13th Floor | +189 | 625.6 | 304.2 | 321.4 |
| Spectral Horn | +155 | 503.8 | 240.6 | 263.2 |
| **Mean per game** | **+178** | **566.8** | **270.5** | **296.3** |

To isolate the decoder change, use `--fast-decode -m 1024`. In the earlier laptop study at this fixed budget, the fast decoder saved 89 ms for 54 extra bytes per game. At 64 MB, it saved 78 ms for 53 extra bytes compared with the regular decoder at 64 MB.

In the earlier decoder comparison, all six regular ZIPs and HTML files matched the [baseline](https://github.com/burntcustard/rustroller/commit/295c5479aa6158bfb599167da027bdf6dadf532b) byte for byte. You can change the decoder and memory budget while reusing the saved compression parameters.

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

In this earlier comparison on the Intel laptop, we used automatic threading and the default 1,024 MB context budget. At `-O1` we ran five fresh builds per game. At `-O2` we ran five for Unicorn Mining Co and one for each other game. We measured the `-O1` defaults alongside the fast decoder at all eight budgets. The `-O2` results come from earlier runs on the same machine. Build times include writing the ZIP and compression parameters. We checked the decoded syntax tree of every distinct output, replayed the saved parameters from each reported build and tested interactions on all 12 extracted pages.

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
| 20461 Dioretsa | 9,265 | 9,260 | -5 | 290.4 | 326 | +35.6 |
| Dante | 10,544 | 10,532 | -12 | 288.7 | 338.3 | +49.6 |
| 13th Floor | 11,152 | 11,144 | -8 | 343.2 | 395.8 | +52.6 |
| Spectral Horn | 10,634 | 10,627 | -7 | 284.9 | 328.3 | +43.4 |
| **Mean** | **10,719** | **10,711** | **-9** | **323.5** | **368.6** | **+45.1** |

Before adding the final ZIP pass we also tested a 24-bit table with direct indexing at 1,024 MB. In a separate five-round comparison, it saved another 51 bytes across the six ZIPs but increased average decode time from 390 to 453 ms. Unicorn Mining Co saved just 2 bytes for an extra 71 ms. Spectral Horn took 418 ms with 24 bits, 346 ms with 23 bits and 389 ms with Roadroller. We kept 23 bits so all six games stayed faster than Roadroller in these tests.

To evaluate a change, compare it with lowering the existing decoder’s memory budget. Run `npm run benchmark -- --runs 5 --threads 0 --browser --memory 1024` on both versions. Repeat with `2048`, `512`, `256`, `128`, `64` and `32`. Keep the browser tables separately. For ZIP size and build time at `4096`, omit `--browser`. Chrome 151 on the Ryzen desktop failed to allocate the tables at that budget.

Use the earlier decoder at 1,024 MB as the baseline. Divide the reduction in median decode time by the increase in complete ZIP bytes. For the six-input result, divide the mean time saved by the mean increase in ZIP size before rounding. Check Unicorn Mining Co separately. Report any size reductions directly.

#### How the search grows

Every level starts by measuring how much a ten-word dictionary shortens the normalized script. If it saves at least 15% and more words are available, Rustroller tries two long dictionaries. Below 6.25% it compares two layouts without a dictionary. Otherwise it tries three layouts with different dictionary and quote settings. We tuned the opening layouts and byte histories on the six chart inputs. Results on other scripts can differ.

All the opening layouts stay in contention. Rustroller compares dictionary sizes, quote handling and six sets of byte histories. A strong dictionary saving lets it skip the most expensive unabridged trials. When the leading opening layout has more than 40,000 prepared bytes, the search skips some dictionary permutations. Models with the same prediction rules can share predictions even when their mixer histories differ.

Both CPU searches group words in the normalized input by their surrounding JavaScript. If a word repeatedly precedes an opening parenthesis, the dictionary can assign it a distinct marker. If at least 16 ranked words are available, the search fills any remaining places with the most profitable unused words. The search tries the grouped order and three permutations. A marker is encoded high bit first, so related words can share a predictable prefix.

The predictor round starts with up to 45 models across nine layouts. When the payload compresses separately and the leading opening layout has at most 60,000 prepared bytes, Rustroller samples 16 context layouts and up to 16 predictor models from the different families. The search carries forward up to four distinct pages with the best estimates. When it can compress the decoder separately, the ordinary search also tests each of 16 additional mixer histories. It keeps the three most promising histories and all three pairs. Prediction errors guide the next trials, which replace individual byte histories, combine changes and try different predictor orders. The six lowest prediction losses from this step also reach ZIP scoring.

Both CPU modes use branch-and-bound to shortlist changes to several selectors at once. For up to ten positions, Rustroller keeps the current selector and up to seven alternatives. That gives up to 8¹⁰ (1,073,741,824) combinations. It adds the cheapest remaining estimates to each partial score. If even that optimistic score cannot enter the shortlist, it skips the entire branch. Two positions cannot use the same replacement.

The bound applies to the sum of the individual estimates. Selectors can interact when the mixer learns from them, so only complete ZIPs decide the winner. The opening batch usually tests ten individual changes, four combinations and two predictor orders. In later batches, Rustroller tries single changes and nearby pairs first. If it has already tested too many of those to fill the batch, it draws from up to 64 combinations to fill the remaining places.

For separate payloads, both decoder modes can test up to four more dictionaries. The search starts from the finalist with the lowest prediction loss. It counts the one or two characters on either side of each marker in the abbreviated program. It groups words with similar neighbors and tries keeping or dropping the last entry. It also tries adding the most frequent punctuation pair to the regrouped dictionary and up to four pairs to the original one. A pair must occur at least four times without overlap in the normalized input. Brackets and quotes stay visible to the predictors. Each change gets fresh predictions and a complete ZIP comparison.

Rustroller then ranks changes to four markers at once on the leading dictionary and a close alternative. Up to eight distinct assignments get fresh predictions and compete on complete ZIP size before the extended search starts. Saved parameters store ranks, so the same source and options reproduce the winning dictionary without a search.

After at least 512 additional parameter trials, the next dictionary round can revisit the current leader. Varying the length of the preceding byte sequences gives the search new groupings to try even when the same dictionary keeps winning. Neither worker speed nor the number of cheap marker scores determines when to look again.

Rustroller renders each finalist’s decoder once. Only the payload changes across terminal states. When the payload compresses separately, Rustroller scores the opening layouts and later finalists across 257 terminal states each. The six games at `-O1` have up to 8,995 candidates with either decoder. Scores include the decoder, payload, closing HTML and ZIP overhead. Whole-page compression uses up to eleven finalists and 33 states each.

Rustroller fits the best dynamic decoder parse once and compares it with fixed and stored blocks. It prices each payload with and without matches before choosing the winning page. At `-O2` and `-OO`, every entry in the `refine` round reports a verified ZIP size. A tie keeps the earlier winner.

In CPU searches at `-O2` and `-OO`, Rustroller retains the `-O1` winner and uses its underlying model and other promising estimates to start the next search. It keeps the quote mode fixed so dictionary entries refer to the same words. It explores changes to the dictionary, histories, observation counts and learning rates. Five terminal states per trial help to rank models before scoring all four Zopfli checkpoints.

When the tuned model still uses a dictionary, the regular CPU search can [extend a word or punctuation pair](dictionaries.md#choosing-what-to-extend) by one common following byte. It tries up to two rounds of extensions, checking the best candidates against the complete ZIP.

The `-O2` budget includes all earlier rounds. Rustroller measures batch times to reserve time for ties, mixer tuning, predictor orders and nearby learning rates. A longer search can keep the previous winner even when none of the new trials improve it.

`-OO` runs until stopped. The first CPU pass runs 160 batches and uses the same handling of ties, predictor orders and mixer settings as `-O2`. With a separate payload, it also runs four rounds of tuning the predictor order and learning rate. The two levels can find different ZIPs because the `-O2` time budget varies with machine load.

The wider search starts with simpler mixer histories and retains the previous population’s best dictionary as another parent. It keeps up to 20 models, tries nine terminal states per model and can change several dictionary entries at once. It can explore a larger ZIP without discarding the smallest verified ZIP.

When time allows, the longer searches try every other history, including the sparse histories and final word predictor, then try pairs from the best six. They compare the original choice and the six best candidates from each pass using 129 terminal states per candidate. Zopfli compresses the repeated lookup code along with the rest of the decoder.

During the second search, Rustroller tests 16 predictor orders for each new record or tied score. It keeps the best ZIP with the tuned mixer separately, so a larger initial ZIP can still lead to a smaller one after tuning. Every 4,096 new candidates, it tests new orders for both winners. For the tuned mixer, every other pass also tries nearby learning rates. Reordering can change floating-point rounding, so both longer searches mix the predictions again for each order. When they match exactly, all orders share one search over 2,048 terminal states. Otherwise each order gets 33 states.

Rustroller remembers the current and previous groups of 65,536 candidates. After the first group, if the local ZIP has gone 16,384 candidates without shrinking, it redirects half the structured history batches and some history combinations to tuning counts and learning rates. A local improvement restores the original mix.

Once the mixer has tried every single lag change, it can change two lags or switch history groups. In these extra mixer trials and the wider numerical searches, the chance of drawing a setting from the full range starts at 1 in 256 and doubles every 32,768 new candidates, up to 1 in 8. These decisions use the number of candidates tried in the second search, so faster machines reach them sooner.

For comparison with Roadroller and Roadroller+, the benchmark requests a stop after five minutes. Finishing the current batch can take the build slightly past that time.

#### Unicorn Mining Co optimized builds

For the [Unicorn Mining Co chart](unicorn-mining-co.svg), we ran five fresh builds at each of `-O1` and `-O2`, one five-minute `-OO` search and five Optimized rebuilds per decoder on the Ryzen.

The regular decoder uses the 11,760-byte ZIP’s compression parameters from a CPU five-minute `-OO` search. The fast decoder uses the 11,904-byte ZIP’s compression parameters from a CPU five-minute `-OO` search.

Each Optimized point is the median of five CPU rebuilds with saved compression parameters in the same directory. Each ZIP matched the build that supplied its parameters byte for byte, including in a separate single-threaded check.

| CPU build | `-O1` | `-O2` | `-OO` | Optimized | Saved parameters |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 11,767 B  0.83 s | 11,761 B  19.73 s | 11,760 B  300 s | 11,760 B  59 ms | [optimized.json](unicorn-mining-co/optimized.json) |
| `--fast-decode` | 11,942 B  0.74 s | 11,919 B  19.73 s | 11,904 B  300 s | 11,904 B  41 ms | [optimized-fast.json](unicorn-mining-co/optimized-fast.json) |

Each `-O2` point uses the ZIP from the median-time build. All five-minute searches started without saved parameters. The five-minute CPU searches produced 11,760 bytes in 300 s by default and 11,904 bytes in 300 s with `--fast-decode`.

Before adding dictionary extensions we tested the first CPU pass on Unicorn Mining Co after 96, 128, 144, 160, 192, 224 and 256 batches. After tuning, 160 was the first point to match both earlier `-O2` medians (11,762 and 11,919 bytes). Later checkpoints gave up 1 byte with the regular decoder. The wider CPU search starts after 160 batches on all inputs.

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

The [memory chart](memory.svg) compares ZIP size and decode time on the Ryzen 7 5800X3D. Use `-m MB` for the regular decoder or `-f -m MB` for the fast decoder at a fixed budget. In the JavaScript API, set `memory` and optionally `fastDecode`. Without a memory override, the regular decoder defaults to 1,024 MB and `-f` selects a decoder and budget for each input.

We calibrated both decoders at eight fixed budgets, then rebuilt the games and measured the fixed budgets and automatic targets together in a separate session. In each session we ran five fresh `-O1` builds per game and setting with `--threads 0`. We verified HTML and ZIP hashes, checked interactions and finished compression before timing. In offline Chrome 151.0.7922.137 on Linux, we shuffled the order of the games and settings in each of five rounds and launched each distinct page once per round. The [packer comparison](#roadroller-comparisons) used a separate session on the same machine.

Each decode estimate is the mean of six game medians from calibration, rounded to two decimal places. The other timings come from the second session. Each row averages the six game medians, except for total ZIP bytes. ZIP differences use the regular decoder at 1,024 MB as the baseline. Contexts measure prediction cells. Peak renderer memory includes the game.

| Budget (MB) | Decoder | Contexts (MB) | Total ZIP bytes | Bytes per ZIP vs default | Build (ms) | Estimate (ms) | Decode (ms) | First paint (ms) | Peak renderer (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4,096 | Regular | 4,040 | 64,055 | -9 | 846 | — | — | — | — |
| 4,096 | Fast | 4,040 | 64,377 | +45 | 836 | — | — | — | — |
| 2,048 | Regular | 1,020 | 64,067 | -7 | 796 | 656.82 | 655.18 | 872 | 611 |
| 2,048 | Fast | 1,020 | 64,398 | +48 | 790 | 523.53 | 521.97 | 741 | 609 |
| 1,024 | Regular | 520 | 64,109 | 0 | 759 | 572.37 | 566.45 | 785 | 465 |
| 1,024 | Fast | 520 | 64,440 | +55 | 751 | 431.18 | 429.6 | 650 | 463 |
| 512 | Regular | 260 | 64,171 | +10 | 750 | 494.8 | 498.85 | 717 | 356 |
| 512 | Fast | 260 | 64,496 | +65 | 742 | 366.02 | 364.85 | 584 | 355 |
| 256 | Regular | 252 | 64,232 | +21 | 751 | 501.52 | 496.87 | 714 | 356 |
| 256 | Fast | 252 | 64,561 | +75 | 747 | 359.67 | 358.53 | 579 | 355 |
| 128 | Regular | 126 | 64,327 | +36 | 738 | 452.25 | 450.63 | 665 | 291 |
| 128 | Fast | 126 | 64,670 | +94 | 735 | 317.57 | 319.05 | 535 | 290 |
| 64 | Regular | 64 | 64,528 | +70 | 721 | 416.43 | 418.15 | 633 | 256 |
| 64 | Fast | 64 | 64,852 | +124 | 719 | 285.78 | 286.23 | 506 | 254 |
| 32 | Regular | 32 | 64,866 | +126 | 724 | 400.88 | 400.47 | 615 | 249 |
| 32 | Fast | 32 | 65,176 | +178 | 718 | 266.98 | 270.23 | 484 | 247 |

At 4,096 MB, both decoders produced valid ZIPs for all six games. Chrome rejected the 4,161 MB array allocation before decoding on every launch. We excluded this budget from the graph and automatic selection. Dashes indicate unavailable estimates and browser measurements.

#### Automatic selection

With `-f` and no `-m` override, Rustroller ranks distinct table layouts for both decoders from 32 to 2,048 MB by estimated decode time, fastest first. It interpolates linearly between the measured budgets for each decoder. It checks complete ZIPs in that order and keeps the first one that fits. If none fits, it returns the smallest ZIP it found.

The shaded line connects seven discrete targets. We allowed each game its regular 1,024 MB ZIP size plus 0, 15, 50, 65, 100 or 150 bytes. The upper left point uses the standard 13,312-byte target for every game. All six games met all seven targets. The segments guide the eye between choices.

| ZIP target per game | Mean ZIP (bytes) | Build (ms) | Decode (ms) | Peak renderer (MB) | Fast decoder | Regular decoder |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Default size | 10,681 | 1,489 | 614.48 | 558 | 0 | 6 |
| Default + 15 B | 10,694 | 1,039 | 527.8 | 410 | 0 | 6 |
| Default + 50 B | 10,719 | 985 | 452.55 | 302 | 0 | 6 |
| Default + 65 B | 10,746 | 929 | 420.93 | 357 | 3 | 3 |
| Default + 100 B | 10,775 | 826 | 328.85 | 302 | 6 | 0 |
| Default + 150 B | 10,805 | 779 | 294.67 | 261 | 6 | 0 |
| 13,312 B | 10,863 | 718 | 270.23 | 247 | 6 | 0 |

With each game’s default ZIP size as the target, the search saved 21 bytes across six games. Decoding took 48 ms longer on average than with the regular decoder at 1,024 MB. With 65 extra bytes, the fast decoder at 1,024 MB ranked ahead of the regular decoder at 128 MB. Three games fit with the fast decoder at 1,024 MB and three used the regular decoder at 64 MB. With the 13,312-byte target, every ZIP and HTML file matched an explicit `-f -m 32` build byte for byte.

The table shows the decoder and memory budget for each game.

| Game | Default size | Default + 15 B | Default + 50 B | Default + 65 B | Default + 100 B | Default + 150 B | 13,312 B |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Unicorn Mining Co | Regular 2,048 MB | Regular 512 MB | Regular 128 MB | Fast 1,024 MB | Fast 128 MB | Fast 64 MB | Fast 32 MB |
| Tiny Yurts | Regular 1,024 MB | Regular 1,024 MB | Regular 512 MB | Fast 1,024 MB | Fast 256 MB | Fast 128 MB | Fast 32 MB |
| 20461 Dioretsa | Regular 1,024 MB | Regular 1,024 MB | Regular 128 MB | Regular 64 MB | Fast 128 MB | Fast 64 MB | Fast 32 MB |
| Dante | Regular 2,048 MB | Regular 1,024 MB | Regular 128 MB | Regular 64 MB | Fast 128 MB | Fast 64 MB | Fast 32 MB |
| 13th Floor | Regular 2,048 MB | Regular 512 MB | Regular 128 MB | Fast 1,024 MB | Fast 128 MB | Fast 64 MB | Fast 32 MB |
| Spectral Horn | Regular 2,048 MB | Regular 512 MB | Regular 128 MB | Regular 64 MB | Fast 128 MB | Fast 64 MB | Fast 32 MB |

To reproduce the 65-byte allowance for Unicorn Mining Co, add 65 bytes to its 11,767-byte default ZIP and run the benchmark with a target of 11,832 bytes.

```sh
npm run benchmark -- unicorn-mining-co --threads 0 --runs 5 --browser -f 11832
```

The number of contexts per predictor grows in powers of two. A fresh search can drop one predictor to double the available contexts for the remaining predictors. A rebuild keeps the saved predictors and adjusts the width of their tables. To tune for a new budget, start a fresh search by clearing `rustroller.json`.

#### ZIP bytes by game and memory budget

Regular decoder

| Game | 4,096 MB | 2,048 MB | 1,024 MB | 512 MB | 256 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,764 | 11,764 | 11,767 | 11,776 | 11,787 | 11,804 | 11,835 | 11,885 |
| Tiny Yurts | 10,818 | 10,826 | 10,828 | 10,842 | 10,853 | 10,879 | 10,926 | 11,003 |
| 20461 Dioretsa | 9,211 | 9,213 | 9,215 | 9,226 | 9,235 | 9,251 | 9,277 | 9,332 |
| Dante | 10,523 | 10,522 | 10,531 | 10,542 | 10,551 | 10,560 | 10,589 | 10,635 |
| 13th Floor | 11,123 | 11,127 | 11,143 | 11,151 | 11,161 | 11,178 | 11,215 | 11,279 |
| Spectral Horn | 10,616 | 10,615 | 10,625 | 10,634 | 10,645 | 10,655 | 10,686 | 10,732 |
| **Total** | **64,055** | **64,067** | **64,109** | **64,171** | **64,232** | **64,327** | **64,528** | **64,866** |

Fast decoder

| Game | 4,096 MB | 2,048 MB | 1,024 MB | 512 MB | 256 MB | 128 MB | 64 MB | 32 MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,820 | 11,822 | 11,825 | 11,834 | 11,844 | 11,860 | 11,891 | 11,942 |
| Tiny Yurts | 10,873 | 10,882 | 10,885 | 10,898 | 10,909 | 10,935 | 10,982 | 11,058 |
| 20461 Dioretsa | 9,262 | 9,270 | 9,271 | 9,280 | 9,293 | 9,319 | 9,328 | 9,377 |
| Dante | 10,575 | 10,572 | 10,582 | 10,592 | 10,603 | 10,615 | 10,640 | 10,687 |
| 13th Floor | 11,178 | 11,181 | 11,198 | 11,205 | 11,215 | 11,231 | 11,269 | 11,332 |
| Spectral Horn | 10,669 | 10,671 | 10,679 | 10,687 | 10,697 | 10,710 | 10,742 | 10,780 |
| **Total** | **64,377** | **64,398** | **64,440** | **64,496** | **64,561** | **64,670** | **64,852** | **65,176** |

#### Decode time at higher memory budgets

Median decode times in milliseconds. Each pair shows the regular decoder followed by the fast decoder at the same budget.

| Game | 1,024 MB | Fast 1,024 MB | 2,048 MB | Fast 2,048 MB |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 540 | 421.1 | 622.4 | 506.5 |
| Tiny Yurts | 695.3 | 529.4 | 815.1 | 627.1 |
| 20461 Dioretsa | 521.3 | 407.2 | 606.8 | 493.1 |
| Dante | 520.4 | 366.4 | 592.1 | 437.1 |
| 13th Floor | 613 | 463.7 | 703.2 | 568.1 |
| Spectral Horn | 508.7 | 389.8 | 591.5 | 499.9 |
| **Mean per game** | **566.45** | **429.6** | **655.18** | **521.97** |

#### Direct indexing and block mapping

For scripts up to 128 KiB, Rustroller can use direct indexing with 16-bit states, pair successors and surprise updates. On these six inputs the search chose 30 prediction columns. Each column had 22 address bits at 512 MB, 23 at 1,024 MB, 24 at 2,048 MB and 26 at 4,096 MB. Each extra bit doubles the slots available to that predictor. Fewer collisions can make the ZIP smaller, but writes spread across more memory pages.

In the earlier 30-column layout experiment, before the final ZIP pass, the smallest 25-bit variant totaled 64,226 bytes, one byte more than the 24-bit layout. At 26 bits the decoder uses `-1>>>6` to keep the low 26 bits of each hash. The array length must fit a signed 32-bit integer because the decoder uses a JavaScript left shift. With 30 prediction columns and one successor column, its array length is `31<<26`. One more column would set the sign bit.

A leading marker and three seven-bit characters give the successor keys 22 bits. The decoder reserves a full column for them so it can add one to the column index without a separate offset. In an earlier comparison, this saved 17 bytes across the default ZIPs and 13 bytes at 4,096 MB compared with the same layouts using an unpadded 22-bit offset.

The context budget covers predictions. Including successor storage and padding, the decoder reserves 280, 540, 1,060 and 4,161 MB respectively at the four budgets above. Only pages the decoder touches need physical memory. The earlier Intel laptop measurements at 4,096 MB averaged 855 MB of peak renderer memory for the regular decoder, including the game.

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
| Unicorn Mining Co | 11,876 | 11,861 | -15 | 349 | 342.8 | +150.5 |
| Tiny Yurts | 10,883 | 10,866 | -17 | 451.6 | 439.2 | +180.6 |
| 20461 Dioretsa | 9,291 | 9,280 | -11 | 302 | 322.1 | +168.8 |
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
| Unicorn Mining Co | -3 | -7.6 | +2 | -12.4 | +1 | -18.4 | -5 | -17 |
| Tiny Yurts | -1 | -12.7 | 0 | -17.5 | +1 | -22.5 | 0 | -20 |
| 20461 Dioretsa | +1 | -14.2 | +1 | -9.5 | +4 | -15.4 | +5 | +3.4 |
| Dante | -2 | -19.3 | -1 | -21.9 | +1 | -14.1 | -1 | -8.5 |
| 13th Floor | -2 | -24.9 | 0 | -20.1 | -1 | -24.2 | -1 | -29.5 |
| Spectral Horn | -2 | -9 | +1 | -19.4 | -1 | -10 | -9 | -14.3 |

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

The three Js13kGames charts and the tables below show medians from five fresh builds per tool and game. We used each packer’s defaults and measured Rustroller a second time with `--fast-decode`. All builds started without saved compression parameters. All timings in these charts come from the Ryzen desktop. Roadroller and Roadroller+ used Node.js seeds 1–5. Rustroller used automatic threading. We rotated the game order and averaged the six game medians before rounding times to the nearest millisecond.

The Unicorn Mining Co chart uses the same [CPU build times](#build-time-by-packer) as the six-game comparison at `-O1`. Each Rustroller `-O1` and `-O2` point uses the median of five fresh builds and the ZIP size from that run. We plot each time at the value shown on its label. To reproduce either Optimized point, copy the [corresponding saved parameters](#unicorn-mining-co-optimized-builds) to `rustroller.json` beside the game in a fresh directory and build with the same options.

At `-OO`, we sent Roadroller and Roadroller+ a stop signal at 300 seconds. Finalizing the search and creating the ZIP brought their times to 300 s and 301 s respectively. For Optimized, Roadroller reused its five-minute parameters. Roadroller+ used the saved competition parameters. Each rebuild reproduced the packed script that supplied its parameters. Rustroller keeps the smallest complete ZIP until stopped.

To repeat the Rustroller measurements, use the `x86-64-v3` build with automatic threading on the same machine. Repeat each command with `-f` for the fast decoder.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser
npm run benchmark -- unicorn-mining-co -O2 --runs 5 --threads 0
npm run benchmark -- unicorn-mining-co -OO --runs 1 --threads 0
```

### ZIP size by packer

| Game | Roadroller (bytes) | Roadroller+ (bytes) | Rustroller (bytes) | `-f` (bytes) |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 14,124 | 13,653 | 11,767 | 11,942 |
| Tiny Yurts | 13,360 | 12,841 | 10,828 | 11,058 |
| 20461 Dioretsa | 10,900 | 10,545 | 9,215 | 9,377 |
| Dante | 12,167 | 11,862 | 10,531 | 10,687 |
| 13th Floor | 13,161 | 12,762 | 11,143 | 11,332 |
| Spectral Horn | 12,295 | 11,959 | 10,625 | 10,780 |
| **Mean per game** | **12,668** | **12,270** | **10,685** | **10,863** |

### Build time by packer

Build times include ZIP creation and recompression. Across the six games, the default Rustroller build had 356% faster build times than Roadroller. The chart averages each game’s two Rustroller medians with and without `--fast-decode`. The absolute difference between those medians averaged 71 ms. Comparing the means of the Roadroller and combined Rustroller columns gives 378% faster build times.

| Game | Roadroller | Roadroller+ | Rustroller | Rustroller `-f` | Rustroller average |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 3,596 ms | 7,238 ms | 825 ms | 745 ms | 785 ms |
| Tiny Yurts | 4,890 ms | 10,052 ms | 1,017 ms | 911 ms | 964 ms |
| 20461 Dioretsa | 3,081 ms | 6,215 ms | 750 ms | 674 ms | 712 ms |
| Dante | 3,368 ms | 6,925 ms | 782 ms | 680 ms | 731 ms |
| 13th Floor | 3,573 ms | 7,232 ms | 759 ms | 745 ms | 752 ms |
| Spectral Horn | 3,048 ms | 6,252 ms | 594 ms | 544 ms | 569 ms |
| **Mean per game** | **3,593 ms** | **7,319 ms** | **788 ms** | **717 ms** | **752 ms** |

In an earlier laptop test we compared the refactor that reuses each decoder with the [previous build](https://github.com/burntcustard/rustroller/commit/53780d27975493bcbcc973285a355675c4799096). We alternated the two binaries for ten pairs of fresh builds per game in each mode. The mean of the 12 medians went from 928 ms to 922 ms. That 6 ms difference was smaller than the variation between runs. Every pair produced byte-identical HTML and ZIP files.

#### Parameter search speed

At `-O1`, Rustroller tests **11.3× as many distinct parameter combinations per second** as Roadroller. Across the six inputs, Rustroller tests 392 combinations in 4.34 s and Roadroller tests 162 in 20.29 s. Times are the sums of five-run medians per input on the Ryzen 7 5800X3D.

Each combination counts once per input when it reaches a packed-size estimate. Repeated combinations and variations of the rANS terminal state add no further trials. Rustroller’s time includes ZIP creation. Roadroller’s search ends before JSZip and advzip run.

#### Build times with saved parameters

With saved parameters, Rustroller has **582% faster build times** than Roadroller with 10 advzip iterations. Both timings cover a complete rebuild through ZIP creation.

Each of five rounds starts with a fresh default search per tool and input. The timed rebuild uses the resulting parameters. Roadroller 2.1.0 runs with `-O0` and the options reported by that search, then JSZip creates the archive at DEFLATE level 9 and `advzip -z -4 -i 10` recompresses it. Rustroller reads `rustroller.json` and creates the ZIP directly. Every rebuild matches its fresh ZIP byte for byte.

The table shows five-run medians on the same Ryzen desktop, with the input order rotated each round and Node.js seeds 1–5 for Roadroller. The percentage uses the two means before rounding.

| Game | Roadroller with advzip | Rustroller |
| --- | ---: | ---: |
| Unicorn Mining Co | 454 ms | 65 ms |
| Tiny Yurts | 529 ms | 83 ms |
| 20461 Dioretsa | 402 ms | 59 ms |
| Dante | 468 ms | 59 ms |
| 13th Floor | 455 ms | 71 ms |
| Spectral Horn | 392 ms | 58 ms |
| **Mean per game** | **450 ms** | **66 ms** |

On Unicorn Mining Co, Rustroller with `--fast-decode` has **1,050% faster build times** than Roadroller with 10 advzip iterations (41 ms vs 470 ms). Both figures are medians of five rebuilds using parameters from each tool’s five-minute search. The [Unicorn Mining Co chart](unicorn-mining-co.svg) uses 8,000 advzip iterations for Roadroller’s Optimized point.

### Decode time by packer

Rustroller used the default `-O1` search. We timed five launches per game and mode in fresh offline Chrome tabs. Timing starts when the decoder runs and stops when it passes the source to `eval`. ZIP extraction, execution of the reconstructed code and painting are excluded.

| Game | Roadroller | Roadroller+ | Rustroller | `-f` |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 688 ms | 875 ms | 534 ms | 260 ms |
| Tiny Yurts | 950 ms | 1,071 ms | 716 ms | 342 ms |
| 20461 Dioretsa | 605 ms | 723 ms | 514 ms | 243 ms |
| Dante | 690 ms | 822 ms | 507 ms | 233 ms |
| 13th Floor | 698 ms | 831 ms | 626 ms | 304 ms |
| Spectral Horn | 574 ms | 735 ms | 504 ms | 241 ms |
| **Mean per game** | **701 ms** | **843 ms** | **567 ms** | **270 ms** |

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

All 25 games passed with both decoders in offline Chrome 151.0.7922.137 at 960 × 600 on Linux with a Ryzen 7 5800X3D. Their ZIPs totaled 268,546 bytes with the defaults below and 272,554 bytes with `--fast-decode`. All 25 fit the 13,312-byte target at 32 MB with the fast decoder. The increase averaged 160 bytes per game and ranged from 109 bytes for Non-Mewtonian Cat to 230 bytes for Tiny Yurts.

Build time includes the parameter search and writing the ZIP. Decode time ends when Rustroller hands off the reconstructed script. These single runs check compatibility and are separate from the five-run chart medians. Chrome ran muted with autoplay allowed. The checks cover startup and the listed interaction on desktop.

| Year | Rank | Game | License | ZIP bytes | Build (ms) | Decode (ms) | Response to input |
| ---: | ---: | --- | --- | ---: | ---: | ---: | --- |
| 2022 | 1 | [Dante](https://js13kgames.com/2022/games/dante) | [MIT](https://github.com/Js13kGames/dante) | 10,531 | 737 | 507 | Play, then Escape restores the menu |
| 2022 | 3 | [Norman the Necromancer](https://js13kgames.com/2022/games/norman-the-necromancer) | [None found](https://github.com/Js13kGames/norman-the-necromancer) | 10,745 | 574 | 484 | Click starts combat and shows health |
| 2022 | 4 | [Soul Jumper](https://js13kgames.com/2022/games/soul-jumper) | [ISC](https://github.com/Js13kGames/soul-jumper) | 9,740 | 743 | 540 | T starts a level and shows the death counter |
| 2022 | 5 | [The Neatness](https://js13kgames.com/2022/games/the-neatness) | [GPL-3.0](https://github.com/Js13kGames/the-neatness) | 8,430 | 617 | 509 | Drag connects the dots and opens puzzle two |
| 2022 | 6 | [Charon Jr.](https://js13kgames.com/2022/games/charon-jr) | [None found](https://github.com/Js13kGames/charon-jr) | 11,149 | 861 | 527 | Enter starts the race timer |
| 2023 | 2 | [Merlin vs Alfonso](https://js13kgames.com/2023/games/merlin-vs-alfonso) | [None found](https://github.com/Js13kGames/merlin-vs-alfonso) | 9,921 | 679 | 539 | Continue opens the dragging tutorial |
| 2023 | 3 | [Casual Crusade](https://js13kgames.com/2023/games/casual-crusade) | [MIT](https://github.com/Js13kGames/casual-crusade) | 11,536 | 911 | 668 | Play reveals the board and life counter |
| 2023 | 4 | [Tiny Yurts](https://js13kgames.com/2023/games/tiny-yurts) | [MIT](https://github.com/Js13kGames/tiny-yurts) | 10,828 | 992 | 728 | Start shows January |
| 2023 | 5 | [Upyri](https://js13kgames.com/2023/games/upyri) | [None found](https://github.com/Js13kGames/upyri) | 11,169 | 810 | 593 | Two clicks enter first-person play |
| 2023 | 6 | [Castle Escape (2023)](https://js13kgames.com/2023/games/castle-escape-2023) | [None found](https://github.com/Js13kGames/castle-escape-2023) | 11,761 | 971 | 672 | New game opens the cell |
| 2024 | 1 | [13th Floor](https://js13kgames.com/2024/games/13th-floor) | [MIT](https://github.com/Js13kGames/13th-floor) | 11,143 | 707 | 649 | Start reveals the health bar |
| 2024 | 2 | [Coup Ahoo](https://js13kgames.com/2024/games/coup-ahoo) | [MIT](https://github.com/Js13kGames/coup-ahoo) | 11,209 | 869 | 667 | Roll reveals Keep |
| 2024 | 3 | [Ghosted](https://js13kgames.com/2024/games/ghosted) | [MIT](https://github.com/Js13kGames/ghosted) | 9,947 | 669 | 480 | Enter highlights Start Game |
| 2024 | 4 | [13 Steps to Escape](https://js13kgames.com/2024/games/13-steps-to-escape) | [MIT](https://github.com/Js13kGames/13-steps-to-escape) | 10,771 | 587 | 516 | Enter opens character customization |
| 2024 | 5 | [The Way of the Dodo](https://js13kgames.com/2024/games/the-way-of-the-dodo) | [None found](https://github.com/Js13kGames/the-way-of-the-dodo) | 11,420 | 938 | 699 | Space makes the bird jump |
| 2025 | 2 | [Cat Survivors](https://js13kgames.com/2025/games/cat-survivors) | [None found](https://github.com/Js13kGames/cat-survivors) | 11,369 | 679 | 579 | Click starts level one |
| 2025 | 3 | [Witchcat](https://js13kgames.com/2025/games/witchcat) | [MIT](https://github.com/Js13kGames/witchcat) | 11,853 | 631 | 520 | Right arrow scrolls past a checkpoint |
| 2025 | 6 | [Catculus](https://js13kgames.com/2025/games/catculus) | [MIT](https://github.com/Js13kGames/catculus) | 11,120 | 880 | 639 | Play reveals the lives counter |
| 2025 | 7 | [Non-Mewtonian Cat](https://js13kgames.com/2025/games/non-mewtonian-cat) | [GPL-3.0](https://github.com/Js13kGames/non-mewtonian-cat) | 7,620 | 478 | 392 | Click opens level selection |
| 2025 | 8 | [Whiskers Witch Adventure](https://js13kgames.com/2025/games/whiskers-witch-adventure) | [MIT](https://github.com/Js13kGames/whiskers-witch-adventure) | 11,466 | 878 | 650 | Start reveals the 0 / 13 counter |
| 2026 | 1 | [Spectral Horn](https://js13kgames.com/2026/games/spectral-horn) | [MIT](https://github.com/Js13kGames/spectral-horn) | 10,625 | 666 | 522 | Select level two and see Prismatic Party |
| 2026 | 2 | [Panzercorn](https://js13kgames.com/2026/games/panzercorn) | [MIT](https://github.com/Js13kGames/panzercorn) | 11,504 | 594 | 518 | Start in desktop mode and see health hearts |
| 2026 | 3 | [HueCorn](https://js13kgames.com/2026/games/huecorn) | [ISC](https://github.com/Js13kGames/huecorn) | 11,466 | 897 | 582 | Click starts level one |
| 2026 | 4 | [Gjallarhorn](https://js13kgames.com/2026/games/gjallarhorn) | [None found](https://github.com/Js13kGames/gjallarhorn) | 9,707 | 489 | 434 | Play opens the board and dialogue |
| 2026 | 5 | [PRISMHOOF](https://js13kgames.com/2026/games/prismhoof) | [CC0](https://github.com/Js13kGames/prismhoof) | 11,516 | 749 | 532 | Enter opens the story prompt |
| | | **Median across 25 games** | | **11,143** | **737** | **539** | |
