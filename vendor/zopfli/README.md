# Rustroller’s Zopfli encoder

This is a compact fork of [zopfli-rs 0.8.4](https://github.com/zopfli-rs/zopfli), the Rust port of [Google’s Zopfli](https://github.com/google/zopfli). See the [contributors](CONTRIBUTORS), [license](COPYING) and [change notice](NOTICE).

Rustroller already has the complete HTML page in memory and writes its own ZIP container. This crate takes a byte slice and an iteration count and returns just the raw DEFLATE stream. It uses the Rust standard library and has no dependencies. The upstream CLI, streaming API, gzip and zlib wrappers, logging and optional build modes are omitted.

## How it works

- A greedy LZ77 parse suggests up to five blocks. Each block can look back 32 KiB, including across block boundaries. For ranges over 1,024 tokens, the splitter narrows the search around nine samples per round. On large pages, it also screens ranges of 257–1,024 tokens this way before trying every split point in promising ranges. The encoder still compares stored, fixed-Huffman and dynamic-Huffman blocks because any of them can win.
- For one iteration the parser records the winning distances directly. For repeated passes it reuses a graph of possible matches on sparse blocks and a bounded match cache on dense or large blocks. In sparse graphs, intervals containing only forced literals separate independent shortest-path problems. Skipping their common cost avoids repeated additions and reduces rounding error in later comparisons. On repetitive input, it reuses match costs and skips comparisons when even the cheapest match cannot improve the current parse.
- The splitter caches the last four Huffman header costs, checking both code-length tables for exact equality. It looks up the repeat counts for each run of zero code lengths. A two-queue Huffman builder falls back to package-merge when the code lengths exceed the DEFLATE limits. The writer emits the selected tree and its matching parse directly into a byte buffer.
- During a scoring pass, `PrefixCache` shares split decisions for identical token prefixes and solved first blocks for identical byte prefixes. Later blocks depend on the preceding dictionary, so each page solves them separately.
- When parsing stalls, Zopfli perturbs the token counts to explore a new parse. Each search has a fixed seed so scheduling does not change its results.
- Rustroller’s six-bit rANS payload often has a nearly uniform distribution. The encoder looks for the last `('` in the first 4,096 bytes and the last `'))` in the final 64 bytes. To qualify, the payload between those markers must be 4,096–65,535 bytes long and pass checks for alphabet, frequencies and repetition. Other inputs use the general splitter and parser.
- For qualifying pages, the encoder solves the decoder prefix with iterative LZ77 and the payload once with a dynamic Huffman tree. It compares short matches, distance alphabets and the cost of making one literal longer, including the exact tree header. The closing HTML uses a fixed-code block that can refer back to the preceding bytes.
- With a separate payload, the 2,000-iteration release pass runs eight independent 250-iteration searches on the decoder prefix. The first uses the same seed as the screen. The other seven explore different parses. Keeping every 250-iteration boundary as a checkpoint gives ties the same result regardless of scheduling.
- At 2,000 iterations the writer also refines Huffman lengths at each checkpoint. It balances the cost of encoding the tree against the cost of using it, then tries reparsing the decoder at those prices. For general blocks it can put up to 32 trailing tokens in a separate fixed-code block.
- Workers first solve independent blocks in a `BlockPlan`, then encode distinct checkpoints in parallel. Identical parses share work. The comparison uses complete streams, including any second split and final padding. Equal byte lengths favor the latest checkpoint.

## Scoring selector orders

For pages with a separate six-bit payload, Rustroller can try other orders for the decimal selectors in the decoder. `best_order` uses a byte range supplied by Rustroller. It estimates the price of literals and matches from one parse, then scores thousands of permutations by reparsing only those digits. It recompresses the whole decoder for the most promising orders and adds the estimated cost of the payload and closing HTML.

Changing predictor order can affect floating-point rounding and the payload itself. Rustroller rebuilds a candidate with the chosen compression parameters and compares complete ZIPs before accepting an improvement.

## Verification

Run `cargo test --release --locked` from the repository root for encoder and integration tests. Use the [local benchmarks](../../benchmark/README.md) to compare speed, ZIP size and output bytes on real games. Changes in tie-breaking can produce a different stream of exactly the same length.
