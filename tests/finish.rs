use zopfli::PrefixCache;

// Use the same six-bit alphabet as the decoder.
fn sample() -> Vec<u8> {
    let mut random = 773u32;
    (0..6800)
        .map(|_| {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            14 + ((random >> 24) & 63) as u8
        })
        .collect()
}

#[test]
fn dynamic_block_keeps_its_own_parse_after_trying_fixed_codes() {
    // These parses choose different matches. Verify the dynamic tree and its payload together.
    let input = b"eeaacdbbddaeadadbacddddaedaabeaecbbccdbbaeddaacd";
    let stream = PrefixCache::default().plan(input).encode(input);
    assert_eq!(stream[0] & 7, 5);
    assert_eq!(stream.len(), 31);
    assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), input);
}

#[test]
fn shared_decoder_searches_match_independent_runs() {
    // The pages share the decoder parses but need different payloads.
    let mut page: Vec<_> = (0..175).flat_map(|i| format!("let a{i}={};", i * 5).into_bytes()).collect();
    page.extend_from_slice(b"(`");
    let prefix = page.len();
    page.extend(sample());
    page.extend_from_slice(b"`))</script>");
    let mut other = page.clone();
    other[prefix] ^= 1;
    // A long suffix disables the extra tree fitting for the same prefix.
    // It must not matter which version populates the cache first.
    let mut large = page.clone();
    large.resize(131_073, b' ');

    let cache = &PrefixCache::default();
    let pages = [&page, &other, &large];
    let shared =
        std::thread::scope(|scope| pages.map(|p| scope.spawn(move || cache.plan(p))).map(|t| t.join().unwrap()));
    for (page, plan) in pages.into_iter().zip(shared) {
        let own = PrefixCache::default().plan(page);
        assert_eq!(plan.selected_iterations, own.selected_iterations);
        assert!(plan.size <= plan.first_size);
        assert_eq!(plan.size, own.size);
        let stream = plan.encode(page);
        assert_eq!(stream.len(), own.size);
        assert_eq!(stream, own.encode(page));
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), *page);
    }
}

#[test]
fn split_pages_write_the_cheapest_decoder() {
    // Force stored and fixed prefixes with a separate six-bit payload.
    let stored: Vec<u8> = (0..=255).collect();
    let fixed: Vec<_> = (0..8).flat_map(|i| format!("let a{i}={};", i * 5).into_bytes()).collect();
    let cache = PrefixCache::default();
    for (mut page, kind, size) in [(stored, 0, 5403), (fixed, 2, 5188)] {
        page.extend_from_slice(b"(`");
        page.extend(sample());
        page.extend_from_slice(b"`))</script>");
        let plan = cache.plan(&page);
        assert_eq!(plan.size, size);
        let stream = plan.encode(&page);
        assert_eq!(stream[0] & 7, kind);
        assert_eq!(stream.len(), size);
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), page);
    }

    // With no repeated digits the payload uses a literal-only block.
    // The inflater must still read the following fixed block.
    let mut page = b"<script>eval(fn(`".to_vec();
    page.extend(14..78);
    page.extend_from_slice(b"`))</script>");
    let stream = cache.plan(&page).encode(&page);
    assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), page);
}

#[test]
fn whole_page_scores_match_encoded_sizes() {
    let cache = PrefixCache::default();
    for data in [Vec::new(), (0..=255).collect(), b"abcabc".repeat(140), vec![42; 1500]] {
        let plan = cache.plan(&data);
        let size = plan.size;
        let stream = plan.encode(&data);
        assert_eq!(stream.len(), size);
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), data);
    }
}
