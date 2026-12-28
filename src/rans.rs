//! Roadroller's six-bit rANS payload, ready to put in a JS string.

const STATE_BITS: u32 = 28;
const DIGIT_BITS: u32 = 6;
const LOWER: u32 = 1 << (STATE_BITS - DIGIT_BITS);

fn digit(state: u32) -> u8 {
    // A contiguous alphabet lets DEFLATE describe all 64 literals in one
    // run. Start after CR. The decoder still reads the six low bits.
    (state as u8).wrapping_sub(14) % 64 + 14
}

/// A one-bit has mass +p, a zero-bit has p - 2^(precision+1), with p odd.
pub fn encode(masses: &[i32], precision: u8, offset: u32) -> String {
    let [payload] = encode_many(masses, precision, [offset]);
    payload
}

// Reading past the string gives NaN & 63 == 0. Drop trailing digits
// only if zero padding still decodes every following bit.
fn can_pad(mut state: u32, suffix: &[i32], scale: u32) -> bool {
    // Bound replay even if a long run keeps emitting removable digits.
    if suffix.len() >= 256 {
        return false;
    }
    debug_assert_ne!(state, 0);
    let mask = (1 << scale) - 1;
    for &mass in suffix {
        while state < LOWER {
            state <<= DIGIT_BITS;
        }
        let p = mass as u32 & mask;
        let r = state & mask;
        if (r < p) != (mass > 0) {
            return false;
        }
        state = (state >> scale) * mass.unsigned_abs() + r - if mass < 0 { p } else { 0 };
    }
    true
}

// Offsets share all predictions. Interleave independent states to hide
// the latency of each update, with just one division per prediction.
pub fn encode_many<const N: usize>(masses: &[i32], precision: u8, offsets: [u32; N]) -> [String; N] {
    debug_assert!((1..=21).contains(&precision) && offsets.iter().all(|&o| o < LOWER));
    let scale = u32::from(precision) + 1;
    let total = 1 << scale;
    let mut lanes = std::array::from_fn::<_, N, _>(|i| (LOWER + offsets[i], i));
    let mut digits: [Vec<u8>; N] = std::array::from_fn(|_| Vec::with_capacity(masses.len() / 12 + 5));
    let shift = STATE_BITS + scale;

    let mut live = N;
    let mut shared = Vec::new();
    for (bit, &mass) in masses.iter().enumerate().rev() {
        let size = mass.unsigned_abs();
        debug_assert!(size & 1 == 1 && size < total);
        let start = if mass < 0 { total - size } else { 0 };

        // Rounding the reciprocal up adds less than 2^-scale to the
        // quotient, too little to cross its next integer (at least 1/size
        // away). Renormalization bounds the product to at most 57 bits.
        let reciprocal = 1 + ((1u64 << shift) - 1) / u64::from(size);
        let limit = size << (STATE_BITS - scale);
        for lane in &mut lanes[..live] {
            let (mut state, i) = *lane;
            while state >= limit {
                if !digits[i].is_empty() || !can_pad(state >> DIGIT_BITS, &masses[bit + 1..], scale) {
                    digits[i].push(digit(state));
                }
                state >>= DIGIT_BITS;
            }
            let quotient = ((u64::from(state) * reciprocal) >> shift) as u32;
            lane.0 = state + quotient * (total - size) + start;
            debug_assert!((LOWER..(1 << STATE_BITS)).contains(&lane.0));
        }
        // Equal states emit identical digits from here on. Wait until
        // zero padding is no longer possible, then keep one lane per state.
        if N > 1 && (masses.len() - bit).is_multiple_of(2048) {
            for i in (1..live).rev() {
                if let Some(&(_, parent)) = lanes[..i].iter().find(|s| s.0 == lanes[i].0) {
                    shared.push((lanes[i].1, parent, digits[parent].len()));
                    live -= 1;
                    lanes.swap(i, live);
                }
            }
        }
    }

    for &(mut state, i) in &lanes[..live] {
        while state != 0 {
            digits[i].push(digit(state));
            state >>= DIGIT_BITS;
        }
    }
    // A surviving lane may itself have merged later.
    for (child, parent, start) in shared.into_iter().rev() {
        let [child, parent] = digits.get_disjoint_mut([child, parent]).unwrap();
        child.extend_from_slice(&parent[start..]);
    }
    digits.map(|mut d| {
        d.reverse();
        String::from_utf8(d).unwrap()
    })
}

#[test]
fn roadroller_plus_vectors() {
    // Captured with AnsEncoder.writeBit/finish from Roadroller+ at 85f46f2.
    let plain = [1, -1, -3, 3, 1, -1, 1, -1, -1, -1];
    let wide = [65535, -65535, 1, -1, -131071, 131071, 13, -19, 321, -901];
    // The last three digits of the wide vector can be omitted with zero padding.
    let low = |s: &str| s.bytes().map(|c| c & 63).collect::<Vec<_>>();
    assert_eq!(low(&encode(&plain, 1, 0)), low("GGGG\x1csO"));
    assert_eq!(low(&encode(&wide, 16, 917_503)), low("R@PvA_??AR_??D"));
    assert_eq!(low(&encode(&[], 1, 0)), low("P@@@"));
    assert_eq!(low(&encode(&[], 13, 1855)), low("P@\x1c?"));
    assert!((0..64).map(digit).all(|c| (14..78).contains(&c)));
}

#[test]
fn round_trip_all_precisions() {
    let mut seed = 13u32;
    for precision in 1..=21 {
        let total = 2u32 << precision;
        let mut masses = vec![];
        for i in 0..4096 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let p = match i % 8 {
                0 => 1,
                1 => total - 1,
                _ => seed & (total - 1) | 1,
            };
            masses.push(if seed >> 31 == 1 { p as i32 } else { p as i32 - total as i32 });
        }

        let offsets = [0, 1, 123, 1855, 917_503, LOWER / 2, LOWER - 2, LOWER - 1];
        let streams = encode_many(&masses, precision, offsets);
        for (offset, payload) in offsets.into_iter().zip(streams) {
            assert_eq!(payload, encode(&masses, precision, offset));
            let mut digits = payload.bytes().map(|c| u32::from(c & 63)).chain(std::iter::repeat(0));
            let mut state = 0;

            // The JS decoder recovers the bits using only the predictions.
            for &mass in &masses {
                while state < LOWER {
                    state = state * 64 + digits.next().unwrap();
                }
                let p = mass as u32 & (total - 1);
                let rem = state % total;
                assert_eq!(rem < p, mass > 0);
                let (size, start) = if rem < p { (p, 0) } else { (total - p, p) };
                state = size * (state / total) + rem - start;
            }
        }
    }
}
