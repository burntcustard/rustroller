# Rustroller’s Zopfli encoder

This is a compact fork of [zopfli-rs 0.8.4](https://github.com/zopfli-rs/zopfli), the Rust port of [Google’s Zopfli](https://github.com/google/zopfli). See the [contributors](CONTRIBUTORS), [license](COPYING) and [change notice](NOTICE).

Rustroller already has the complete HTML page in memory and writes its own ZIP container. This crate scores byte slices and emits the winning raw DEFLATE stream. It uses the Rust standard library and has no dependencies. The upstream CLI, streaming API, gzip and zlib wrappers, logging and optional build modes are omitted.

## How it works

Rustroller knows where the decoder ends and the game data starts. For a typical game the encoder writes three DEFLATE blocks, with no padding between them.

**Decoder and opening HTML**

Rustroller emits matching loop headers and uses the same expressions to read and update predictor weights. DEFLATE can encode each repetition as a length and a distance back to the earlier text. A hash table links each three-byte sequence to earlier occurrences within DEFLATE’s 32 KiB window. A greedy parse gives initial prices for literals and matches. Zopfli then finds the cheapest path through the same matches at each iteration, updates the prices and varies them when the search stalls. The encoder compares stored, fixed-Huffman and dynamic-Huffman blocks and writes the cheapest one.

**Game data**

The rANS encoder writes six-bit digits as consecutive byte values 14 through 77 in a JavaScript template literal. This gives the Huffman header a long run of equal lengths. Most digits cost six bits. Splitting one leaf makes room for a seven-bit digit, a three-byte match code and the end marker.

The encoder compares several choices of the longer digit and distance codes, including the cost of sending the tree. For a given distance run, moving the seven-bit digit changes the header cost by at most seven bits. The encoder tests digits within seven occurrences of the rarest and caches header costs by digit and distance run. During scoring it prices each payload once and expands literal runs only for the winning page.

The decoder reads each digit with `charCodeAt` and masks it with 63, so missing digits read as zero. Rustroller omits a trailing digit only after verifying that the remaining bits decode correctly with zero padding. It limits the replay to the last 256 bits of the input.

Rustroller encodes the payload backwards. Once two offsets reach the same rANS state beyond the padding check, the rest of their work is identical. The encoder finishes that part once and copies the shared digits into both payloads.

**Closing HTML**

A fixed-Huffman block can reuse text from earlier in the page without paying for another tree.

The encoder locates the payload by its delimiters and checks the alphabet, repetition and whether positions fit the 16-bit match table. Pages without a suitable payload use one LZ77 parse for the whole page. A dense match graph falls back to the greedy parse to bound memory use.

## Search and scoring

`PrefixCache` shares checkpoint costs and the final decoder block across terminal states with the same prefix and tree fitting limit. Four searches of 24 iterations use different seeds and share the same match graph. On pages without a separate payload, the same searches cover the entire page. We chose the split and seeds by comparing ZIP sizes on the six benchmark games, including intermediate candidates.

For each distinct decoder parse, the writer refines Huffman lengths in two passes and tries parsing again at the resulting prices. The first pass uses typical decoder header costs. The second uses the winning header’s own prices and tries to avoid very short codes that make the header longer. Both passes compare the actual cost of the header and data.

The same function counts and emits runs of code lengths. It compares two ways of encoding short runs of zeros, with and without DEFLATE repeat code 17. Code 16 can repeat the previous length three to six times. When eight repeats remain, groups of five and three avoid two leftover literals.

The scorer adds the exact bit counts for the decoder, payload and closing HTML before rounding up to a byte. Ties between checkpoint scores favor the latest checkpoint. The final comparison uses the exact encoded size of each page, with ties going to the earliest page in input order.

Rustroller also asks `best_order` to find a compact spelling of the predictor list. For each new order it tries every pairwise swap within the folded, structured and sparse groups, keeping the cheapest distinct orders for the next round. Slots 0, 1 and 3 supply mixer histories, so they stay fixed along with the final word predictor.

A quick estimate prices the literals and short matches in the list. Swaps reuse the costs for the unchanged prefix, recomputing any match that could extend into the changed bytes. The deeper ordering search caches shortlists for up to 32 distinct selector strings.

Each trial prices the shortlisted orders against its own complete decoder. When more than three orders remain, three Zopfli iterations per order narrow the list to three. The encoder compares the remaining orders at eight iterations each. It refines the Huffman tree of the winning parse directly to estimate the decoder’s bit count.

Changing the order of predictions can affect floating-point rounding and the payload itself. The fast search uses one Zopfli iteration to compare dictionary and context choices. It selects the predictor order before mixing and reuses the reordered decoder’s bit count when ranking the resulting pages. Both fast and extended searches add the cost of the payload and closing HTML before rounding up to whole bytes. Finalists go through the exact mixer and ZIP scoring.

## Final ZIP pass

For pages with a separate payload, the encoder fits the dynamic decoder parse with the lowest bit count before comparing pages. Ties favor the first such parse, including integer-price reparses. Keeping those tokens fixed, it tries new Huffman lengths for up to three rounds. To bound the work, it skips these extra rounds for prefixes over 8,192 bytes or pages over 131,072 bytes. Assigning codes to unused symbols near the used ones can join runs of identical lengths. The header savings can outweigh the extra bits spent on the data. The encoder prices each proposed tree with the same run encoding the writer uses.

The search stores its cost table in 16 bits per cell. Every path to the same row covers the same symbols, so subtracting four bits per occurrence preserves the order of costs and all ties. The remaining cost fits because the search uses code lengths from four through eleven bits and the prefix length is bounded. The encoder uses the full bit counts when comparing trees.

The payload can also cost less without matches. The encoder tries each digit as the seven-bit literal, gives the end marker seven bits and describes a single zero-length distance code as allowed by [RFC 1951 §3.2.7](https://datatracker.ietf.org/doc/html/rfc1951#section-3.2.7). It keeps the original payload block unless this saves bits.

ZIP readers must support literal-only blocks with no distance codes. Some older readers reject these blocks. For example, [zlib fixed this in 1.2.1.1](https://github.com/madler/zlib/blob/develop/ChangeLog#L934-L940). The general encoder pads sparse distance trees for compatibility. Rustroller omits that padding in the literal-only payload to keep its header small.

The fixed tail shares the last partial byte of the payload. `Plan::encode` writes the same blocks that determined the winning size. Rustroller verifies the decompressed HTML and checks the finished ZIP length against the score.

## Verification

Run `cargo test --release --locked` from the repository root for encoder and integration tests. Use the [local benchmarks](../../benchmark/README.md) to compare speed, ZIP size and output bytes on real games. Changes in tie-breaking can produce a different stream of exactly the same length.
