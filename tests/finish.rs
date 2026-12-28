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

    let cache = &PrefixCache::default();
    let pages = [&page, &other];
    let shared =
        std::thread::scope(|scope| pages.map(|p| scope.spawn(move || cache.plan(p))).map(|t| t.join().unwrap()));
    for (page, plan) in pages.into_iter().zip(shared) {
        let own = PrefixCache::default().plan(page);
        assert_eq!(plan.selected_iterations, own.selected_iterations);
        assert!(plan.size <= plan.first_size);
        let size = plan.size;
        let stream = plan.encode(page);
        assert_eq!(size, stream.len());
        assert_eq!(stream, own.encode(page));
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), *page);
    }
}

#[test]
fn stored_prefix_and_whole_page_fallback_round_trip() {
    // The stored prefix must leave BFINAL clear for the payload and tail.
    let mut stored: Vec<u8> = (0..=255).collect();
    stored.extend_from_slice(b"(`");
    stored.extend(sample());
    stored.extend_from_slice(b"`))</script>");
    let cache = PrefixCache::default();
    assert_eq!(cache.plan(&stored).encode(&stored)[0] & 7, 0);

    for data in [Vec::new(), stored, b"abcabc".repeat(140), vec![42; 1500]] {
        let plan = cache.plan(&data);
        let size = plan.size;
        let stream = plan.encode(&data);
        assert_eq!(stream.len(), size);
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), data);
    }
}
