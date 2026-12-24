# Working on Rustroller

Optimise for a working page in the smallest complete ZIP. A shorter rANS payload can compress worse. Preserve output bytes and speed during refactors. Report intentional trade-offs per game.

## Terminology

Use these terms consistently in the UI, CLI help, documentation and code comments.

- **Build options** (`PackOptions`) are controls the user sets for a build, such as the decoder memory limit or the number of compression threads.
- **Compression parameters** (`CompressionParams`) are values Rustroller tunes automatically, such as learning rates and context selectors. The CLI and npm API save them in `rustroller.json` for faster rebuilds.

Use **options** and **parameters** when the context is clear. Use `params` for compression parameters in code. Keep the per-build memory limit and derived context width out of `rustroller.json`.

## Design choices

- Prefer measured defaults over extra modes or flags. Search automatically when `rustroller.json` is missing, blank or `{}`. Reuse saved parameters otherwise.
- The CLI resolves scripts and parameters beside the HTML. Stdin and the npm API use the working directory. Even `pack()` can write parameters there. Experiment in temporary directories.
- Keep compression in Rust and tooling in TypeScript. Node.js 26+ runs the tools directly. Prefer low-level dependencies and keep npm runtime dependencies at zero.
- Separate functions with blank lines. Explain constraints, remove commented-out code and extend existing tests before adding new ones.

## Code that must stay in sync

- `npm/index.ts` expects HTML on stdout and a single JSON summary on stderr from `src/main.rs`. Extra logging breaks this contract. Keep CLI help and README options aligned.
- `lexer.rs` and `prepare.rs` must preserve token boundaries, significant newlines and raw tagged templates. Keep decoder temporaries scoped inside the generated function. `pack.rs` uses a fresh classic script for HTML handlers and deferred execution so global bindings and `document.currentScript` work.
- `model.rs` and `rans.rs` must match the generated decoder bit for bit. Preserve 32-bit wrapping, floating-point operation order and context rounding. `--memory` limits the two browser context arrays in decimal MB.
- `optimize.rs` tries predictor changes individually and in groups. Keep the selector order in `render.rs` aligned with `model.rs` for every combination of class, successor, sparse and word models. Update `CompressionParams::can_reuse` whenever a new parameter changes the prepared input or a column's predictions.
- `pack.rs` screens the four best distinct pages × 33 rANS offsets at 100 Zopfli iterations. Candidate zero and all tied winners advance to 2,000 iterations. Saved builds use one 2,000-iteration run with internal checkpoints, including 100.
- Keep candidate order deterministic across thread counts. Equal sizes favour the first candidate and the latest checkpoint within a candidate. [Vendored Zopfli](vendor/zopfli/README.md) emits raw DEFLATE. `archive.rs` verifies and wraps the winning stream without recompressing it.

## Checking changes

Run `npm ci` once, then `npm test`. See [Development](README.md#development) for Rust checks. The suite runs each game once and compares syntax trees with Acorn. For HTML or decoder changes, run `npm run benchmark -- --browser` and check affected interactions manually. A painted canvas cannot verify event handlers.

Compare on the same machine with identical inputs and options. Choose a fresh snapshot name.

```sh
npm run benchmark -- --save before
# Make the change
npm run benchmark -- --compare before
```

[Benchmarks](benchmark/README.md) use fresh directories and eight threads. Pass `--threads 0` for CLI defaults. Snapshots stay in ignored `target/benchmark/`. To time a saved rebuild, repeat the CLI command in the same directory.

## Distribution and charts

- Keep shared npm metadata in the root `package.json`. `npm/package.json` sets the CommonJS boundary and distribution files. `tools/package.ts` copies public fields, the Cargo version and the root README. Keep linked assets in the staging list.
- Verify with `npm run package` and `npm run test:package`. CI tests one tarball on x64 and ARM64 across macOS, Linux and Windows. npm checks OS and CPU independently, so include every combination.
- Publishing is manual. `publish.yml` uses npm trusted publishing and downloads the `npm-package` artifact from the successful `ci.yml` push for the exact `main` commit. Keep publishing permissions out of CI.
- For the first release, use `npm run release` locally with GitHub CLI and npm signed in. Add the `npm` GitHub environment restricted to `main`. Just before the next release, run `npm trust github --file=publish.yml --env=npm --allow-publish` from the root. [npm requires a first trusted publish within two days](https://docs.npmjs.com/trusted-publishers/).
- Use measured results. In both charts, package Roadroller and fork outputs with JSZip and 10 advzip iterations. Use 8,000 iterations for their Optimized points. Rustroller creates its own ZIP.
- Keep both SVGs 1,216 px wide with 18, 20, 24 and 38 px type. Use Rustroller `#D34516`, Roadroller `#415aa6` and Roadroller fork `#EECC33`.
