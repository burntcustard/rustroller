//! Roadroller's six-bit rANS payload, ready to put in a JS string.

const STATE_BITS: u32 = 28;
const DIGIT_BITS: u32 = 6;
const LOWER: u32 = 1 << (STATE_BITS - DIGIT_BITS);

fn digit(state: u32) -> u8 {
    // Keep 28 and 63 in the low half to avoid backslash and DEL.
    match (state & 63) as u8 {
        d @ (28 | 63) => d,
        d => d | 64,
    }
}

/// A one-bit has mass +p, a zero-bit has p - 2^(precision+1), with p odd.
pub fn encode(masses: &[i32], precision: u8, offset: u32) -> String {
    let [payload] = encode_many(masses, precision, [offset]);
    payload
}

// Offsets share all predictions. Interleave independent states to hide
// the latency of each update, with just one division per prediction.
pub fn encode_many<const N: usize>(masses: &[i32], precision: u8, offsets: [u32; N]) -> [String; N] {
    debug_assert!((1..=21).contains(&precision) && offsets.iter().all(|&o| o < LOWER));
    let scale = u32::from(precision) + 1;
    let total = 1 << scale;
    let mut states = offsets.map(|o| LOWER + o);
    let mut digits: [Vec<u8>; N] = std::array::from_fn(|_| Vec::with_capacity(masses.len() / 12 + 5));
    let shift = STATE_BITS + scale;

    for &mass in masses.iter().rev() {
        let size = mass.unsigned_abs();
        debug_assert!(size & 1 == 1 && size < total);
        let start = if mass < 0 { total - size } else { 0 };

        // Rounding the reciprocal up adds less than 2^-scale to the
        // quotient, too little to cross its next integer (at least 1/size
        // away). Renormalization bounds the product to at most 57 bits.
        let reciprocal = 1 + ((1u64 << shift) - 1) / u64::from(size);
        let limit = size << (STATE_BITS - scale);
        for i in 0..N {
            let mut state = states[i];
            while state >= limit {
                digits[i].push(digit(state));
                state >>= DIGIT_BITS;
            }
            let quotient = ((u64::from(state) * reciprocal) >> shift) as u32;
            states[i] = state + quotient * (total - size) + start;
            debug_assert!((LOWER..(1 << STATE_BITS)).contains(&states[i]));
        }
    }

    for i in 0..N {
        while states[i] != 0 {
            digits[i].push(digit(states[i]));
            states[i] >>= DIGIT_BITS;
        }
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
    assert_eq!(encode(&plain, 1, 0), "GGGG\x1csO");
    assert_eq!(encode(&wide, 16, 917_503), "R@PvA_??AR_??DDB?");
    assert_eq!(encode(&[], 1, 0), "P@@@");
    assert_eq!(encode(&[], 13, 1855), "P@\x1c?");
    assert!((0..64).map(digit).all(|c| c.is_ascii() && !b"\\'\n\r\x7f".contains(&c)));
}

#[test]
fn round_trip_all_precisions() {
    let mut seed = 13u32;
    for precision in 1..=21 {
        let total = 2u32 << precision;
        let mut masses = vec![];
        for i in 0..1024 {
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
            let mut digits = payload.bytes().map(|c| u32::from(c & 63));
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
            assert_eq!(digits.fold(state, |s, d| s * 64 + d), LOWER + offset);
        }
    }
}
