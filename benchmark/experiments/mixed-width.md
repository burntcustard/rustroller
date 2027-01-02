# Mixed predictor widths at 384 MB

This experiment used decimal MB for prediction cells. The current `--memory` option targets the entire prediction array in MiB.

The [experimental patch](mixed-width.patch) made every ZIP larger in both modes. It remains separate from the compressor. At 384 MB the 30-column layout gives the first 14 predictors 23 bits and the remaining 16 predictors 22 bits, reserving a 22-bit column for successors. Prediction memory rose from 260 to 380 MB.

| Game | Fast change (B) | Regular change (B) |
| --- | ---: | ---: |
| Unicorn Mining Co | +24 | +29 |
| Tiny Yurts | +23 | +24 |
| 20461 Dioretsa | +20 | +22 |
| Dante | +22 | +27 |
| 13th Floor | +23 | +26 |
| Spectral Horn | +28 | +28 |
| Total | +140 | +156 |

Across six fresh builds the fast ZIPs grew from 64,560 to 64,700 bytes and the regular ZIPs from 64,230 to 64,386 bytes. Both modes passed decoded syntax tree comparisons and Chrome interaction checks. One run per configuration verifies output and gives no reliable timing comparison.

Two correctness details affected the results. The successor column offsets the wide cells by half a wide column, so the decoder must add the offset to the masked hash. A bitwise OR can alias cells. Reordering predictors must also preserve their width groups when reusing predictions. The patch constrains reordering, so the measured changes include its effect on ZIP size.

To reproduce, use a disposable copy checked out at `91699d8419d6f6e768c70e357b328a95a734d0a4`. Run these commands before and after applying the patch with `git apply benchmark/experiments/mixed-width.patch`. The experiment covers fresh builds at this budget only.

```sh
npm run benchmark -- --runs 1 --threads 0 --browser -f -m 384
npm run benchmark -- --runs 1 --threads 0 --browser -m 384
```
