# Rustroller’s Zopfli encoder

This is a compact fork of [zopfli-rs 0.8.4](https://github.com/zopfli-rs/zopfli), the Rust port of [Google’s Zopfli](https://github.com/google/zopfli). See the [contributors](CONTRIBUTORS), [license](COPYING) and [change notice](NOTICE).

Rustroller already has the complete HTML page in memory and writes its own ZIP container. This crate takes a byte slice and an iteration count and returns just the raw DEFLATE stream. It uses the Rust standard library and has no dependencies. The upstream CLI, streaming API, gzip and zlib wrappers, logging and optional build modes are omitted.

## How it works

- A greedy LZ77 parse suggests up to five blocks. Each block can look back 32 KiB, including across block boundaries. The encoder still compares stored, fixed-Huffman and dynamic-Huffman blocks because any of them can win.
- For one iteration the parser records the winning distances directly. For repeated passes it reuses a graph of possible matches on sparse blocks and a bounded match cache on dense or large blocks. On repetitive input, it reuses match costs and skips comparisons when even the cheapest match cannot improve the current parse.
- The splitter caches the last four Huffman header costs, checking both code-length tables for exact equality. A two-queue Huffman builder falls back to package-merge when the code lengths exceed the DEFLATE limits. The writer emits the selected tree and its matching parse directly into a byte buffer.
- During a scoring pass, `PrefixCache` shares split decisions for identical token prefixes and solved first blocks for identical byte prefixes. Later blocks depend on the preceding dictionary, so each page solves them separately.
- At 2,000 iterations the writer also tries new Huffman lengths at each checkpoint. It balances the cost of encoding the tree against the cost of using it and can put up to 32 trailing tokens in a separate fixed-code block.
- Workers first solve independent blocks in a `BlockPlan`, then encode distinct checkpoints in parallel. Identical parses share work. The comparison uses complete streams, including any second split and final padding. Equal byte lengths favor the latest checkpoint.

## Verification

Run `cargo test --release --locked` from the repository root for encoder and integration tests. Use the [local benchmarks](../../benchmark/README.md) to compare speed, ZIP size and output bytes on real games. Changes in tie-breaking can produce a different stream of exactly the same length.
