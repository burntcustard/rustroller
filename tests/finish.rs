use std::num::NonZeroU64;
use zopfli::{BlockPlan, PrefixCache, compress};

fn iterations(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}

// A high entropy body and a compressible suffix encourage a block split.
fn sample() -> Vec<u8> {
    let mut random = 773u32;
    let mut bytes: Vec<_> = (0..6800)
        .map(|_| {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            33 + ((random >> 24) & 63) as u8
        })
        .collect();

    for n in 0..65 {
        bytes.extend_from_slice(format!("function decode{n}(value){{return value*{n}}}").as_bytes());
    }
    bytes
}

#[test]
fn dynamic_block_keeps_its_own_parse_after_trying_fixed_codes() {
    // The two parses choose different matches. Pin the original stream.
    let input = b"eeaacdbbddaeadadbacddddaedaabeaecbbccdbbaeddaacd";
    assert_eq!(
        compress(iterations(1), input),
        [
            0x15, 0x89, 0x39, 0x01, 0x00, 0x40, 0x00, 0x82, 0xb2, 0xa2, 0xd8, 0x3f, 0xc2, 0x3d, 0x4e, 0x02, 0x1b, 0xd4,
            0x44, 0x19, 0x62, 0x1e, 0xbd, 0x31, 0x21, 0x63, 0x4d, 0xfa, 0x3b, 0x53, 0xa8, 0x17,
        ]
    );
}

#[test]
fn independent_blocks_preserve_original_stream() {
    let data = sample();
    let plan = BlockPlan::new(iterations(25), &data, &[]);
    let blocks = plan.lengths().count();
    assert!(blocks > 1);

    std::thread::scope(|scope| {
        for i in (0..blocks).rev() {
            let p = &plan;
            scope.spawn(move || p.solve(i));
        }
    });

    assert_eq!(plan.encode(), (compress(iterations(25), &data), 25));

    // The six-bit solver shares the decoder across pages, but each of its
    // eight searches needs independent state. This prefix gives different
    // parses for different seeds, including ties in the final byte count.
    let mut page: Vec<_> = (0..175).flat_map(|i| format!("let a{i}={};", i * 5).into_bytes()).collect();
    page.extend_from_slice(b"('");
    let prefix = page.len();
    page.extend(data[..6800].iter().map(|&b| b + 31));
    page.extend_from_slice(b"'))</script>");
    let mut other = page.clone();
    other[prefix] ^= 1;

    let levels = [100, 200, 500, 1000];
    let cache = PrefixCache::new(iterations(2000), &levels);
    let plans = [cache.plan(&page), cache.plan(&other)];
    assert!(plans.iter().all(|p| p.lengths().eq([prefix; 8])));
    std::thread::scope(|scope| {
        for i in (0..8).rev() {
            let p = &plans[i % 2];
            scope.spawn(move || p.solve(i));
        }
    });

    for (page, plan) in [&page, &other].into_iter().zip(plans) {
        let serial = BlockPlan::new(iterations(2000), page, &levels);
        let checkpoints = |p: &BlockPlan<'_>| p.checkpoints().map(|c| c.encode()).collect::<Vec<_>>();
        let streams = checkpoints(&plan);
        assert_eq!(streams, checkpoints(&serial));
        let restarts: Vec<_> = streams.iter().filter(|(_, level)| level % 250 == 0).collect();
        assert!(restarts.iter().map(|(_, level)| *level).eq((1..=8).map(|i| i * 250)));
        assert!(restarts.iter().any(|(stream, _)| *stream != restarts[0].0));

        let winner = streams.iter().min_by_key(|(s, n)| (s.len(), std::cmp::Reverse(*n))).unwrap();
        assert_eq!(&plan.encode(), winner);
        let screen = compress(iterations(100), page);
        assert!(winner.0.len() <= screen.len());
        for stream in streams.iter().map(|(s, _)| s).chain([&screen]) {
            assert_eq!(miniz_oxide::inflate::decompress_to_vec(stream).unwrap(), *page);
        }
    }
}

#[test]
fn checkpoints_match_independent_runs_including_ties() {
    for data in [Vec::new(), sample(), b"abcabc".repeat(140), vec![42; 1500]] {
        let levels = [2, 5, 12, 40, 77];
        let streams = levels.map(|n| (compress(iterations(n), &data), n));
        let expected = streams.into_iter().min_by_key(|(zip, n)| (zip.len(), std::cmp::Reverse(*n))).unwrap();

        let plan = BlockPlan::new(iterations(77), &data, &[40, 5, 12, 2, 0, 40, 78]);
        let result = plan.encode();
        assert_eq!(result, expected);
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(&result.0).unwrap(), data);
    }

    // A release pass also refines Huffman trees and can split the closing
    // HTML into a short fixed-code tail. It must retain the screen's size.
    let mut page = sample();
    page.truncate(6800);
    page.extend_from_slice(b"'))</script>");
    let screen = compress(iterations(100), &page);
    let (stream, _) = BlockPlan::new(iterations(2000), &page, &[100, 200, 500, 1000]).encode();
    assert!(stream.len() <= screen.len());
    assert_eq!(miniz_oxide::inflate::decompress_to_vec(&stream).unwrap(), page);
}
