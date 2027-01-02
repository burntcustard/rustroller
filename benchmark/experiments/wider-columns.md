# Widening predictor columns earlier

This experiment used decimal MB for prediction cells. The current `--memory` option targets the entire prediction array in MiB.

At 512 MB the [experimental patch](wider-columns.patch) reduced the six fast ZIPs by 43 bytes in total and the regular ZIPs by 39 bytes. Every game decoded more slowly and used more peak renderer memory with both decoders. We kept the existing 512 MB behaviour.

The patch tries 23 bits per column as soon as direct indexing and the successor column fit. At 512 MB a fresh search can drop one selector to make room. Prediction memory rose from 260 to 500 MB. The fast decoder at 768 and 896 MB produced the same six ZIP hashes as the existing 1,024 MB builds. The change shifts a threshold without adding a new result between those budgets.

## Measurements at 512 MB

Five fresh builds per game and configuration on a Ryzen 7 5800X3D with automatic threading. Chrome ran the interaction checks and five timed launches per game. Times and peak memory are means of per-game medians. ZIP sizes are totals for all six games.

| Decoder | Layout | ZIP bytes | Decode (ms) | Peak renderer (MB) |
| --- | --- | ---: | ---: | ---: |
| Fast | Current | 64,496 | 365.18 | 355.24 |
| Fast | Wider | 64,453 | 412.07 | 447.21 |
| Regular | Current | 64,171 | 497.23 | 355.95 |
| Regular | Wider | 64,132 | 540.88 | 447.69 |

Changes below are wider minus current. Negative ZIP values mean smaller files.

| Game | Fast ZIP (B) | Fast decode (ms) | Fast peak (MB) | Regular ZIP (B) | Regular decode (ms) | Regular peak (MB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | −6 | +39.8 | +85.7 | 0 | +29.4 | +84.8 |
| Tiny Yurts | −8 | +46.7 | +102 | −7 | +35.4 | +98.8 |
| 20461 Dioretsa | −6 | +51.7 | +95.4 | −7 | +64.7 | +98.6 |
| Dante | −8 | +31.3 | +80.5 | −10 | +34.1 | +81.2 |
| 13th Floor | −6 | +44.7 | +96.5 | −5 | +43.3 | +96.6 |
| Spectral Horn | −9 | +67.1 | +91.7 | −10 | +55 | +90.4 |

## Reproduction

Use a disposable copy checked out at `91699d8419d6f6e768c70e357b328a95a734d0a4`. Run both commands before and after applying the patch with `git apply benchmark/experiments/wider-columns.patch` from the root.

```sh
npm run benchmark -- --runs 5 --threads 0 --browser -f -m 512
npm run benchmark -- --runs 5 --threads 0 --browser -m 512
```

A separate experiment could widen only some columns while retaining all predictors. That requires accounting for the extra decoder instructions in the complete ZIP. This experiment only tested uniform widths.
