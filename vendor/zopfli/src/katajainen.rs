// Modified for Rustroller to use two-queue Huffman and a flat package-merge fallback.
// Packages win weight ties. Equal-weight leaves keep their original order.
pub fn lengths<const N: usize>(freq: &[usize; N], max_bits: usize) -> [u32; N] {
    let mut leaves = [0; N];
    let mut counts = [0; 32];
    let mut n = 0;
    for (i, &f) in freq.iter().enumerate() {
        if f != 0 {
            // Reserve nine low bits for the original symbol index (up to 287).
            if f > (u32::MAX >> 9) as usize {
                return slow_lengths(freq, max_bits);
            }
            if N > 32 {
                counts[f.min(31)] += 1;
            }
            leaves[n] = ((f as u32) << 9) | i as u32;
            n += 1;
        }
    }
    if n <= 2 {
        return freq.map(|f| u32::from(f != 0));
    }
    let mut bits = [0; N];
    if N > 32 {
        // Most literal counts are small. Counting-sort these stably and
        // comparison-sort only the last bucket (weights of 31 and above).
        let mut sorted = [0; N];
        for i in 1..counts.len() {
            counts[i] += counts[i - 1];
        }
        for &leaf in leaves[..n].iter().rev() {
            let pos = &mut counts[((leaf >> 9) as usize).min(31)];
            *pos -= 1;
            sorted[*pos] = leaf;
        }
        sorted[counts[31]..n].sort_unstable();
        leaves = sorted;
    } else {
        leaves[..n].sort_unstable();
    }

    // Each prefix of k packages has 2k children. Record the leaf count
    // so we can unpack all packages at a depth together. Skip the root.
    let mut sums = [0usize; N];
    let mut leaves_taken = [0usize; N];
    let (mut li, mut pi) = (0usize, 0usize);
    for next in 0..n - 2 {
        let mut weight = 0;
        for _ in 0..2 {
            if pi < next && (li >= n || sums[pi] <= (leaves[li] >> 9) as usize) {
                weight += sums[pi];
                pi += 1;
            } else {
                weight += (leaves[li] >> 9) as usize;
                li += 1;
            }
        }
        sums[next] = weight;
        leaves_taken[next + 1] = li;
    }
    let (mut end, mut internal) = (n, n - 2);
    for depth in 1..=max_bits {
        let start = leaves_taken[internal];
        for &leaf in &leaves[start..end] {
            bits[(leaf & 511) as usize] = depth as u32;
        }
        if start == 0 {
            return bits;
        }
        internal = internal * 2 - start;
        end = start;
    }
    slow_lengths(freq, max_bits)
}

// At most 316 source lengths, so weight and height fit in one u16.
// For costs alone, break ties in favor of leaves to minimize height.
pub(crate) fn cl_cost(freq: &[usize; 19]) -> usize {
    let mut leaves = [u16::MAX; 20];
    let mut n = 0;
    for &f in freq {
        leaves[n] = (f as u16) << 5;
        n += usize::from(f != 0);
    }
    leaves[n] = u16::MAX;
    if n <= 2 {
        return freq.iter().sum();
    }
    leaves[..n].sort_unstable();
    let mut packages = [u16::MAX; 19];
    let (mut li, mut pi, mut cost) = (0, 0, 0usize);
    for next in 0..n - 1 {
        let mut pair = [0; 2];
        for value in &mut pair {
            if leaves[li] <= packages[pi] {
                *value = leaves[li];
                li += 1;
            } else {
                *value = packages[pi];
                pi += 1;
            }
        }
        let height = (pair[0] & 31).max(pair[1] & 31) + 1;
        if height > 7 {
            return slow_lengths(freq, 7).iter().zip(freq).map(|(&depth, &f)| depth as usize * f).sum();
        }
        let sum = (pair[0] & !31) + (pair[1] & !31);
        cost += (sum >> 5) as usize;
        packages[next] = sum | height;
    }
    cost
}

// Depth-limited package-merge. Each level merges the original sorted leaves
// with pairs of adjacent entries from the previous level. Remember only how
// many leaves each prefix contains, so the final selection can be unpacked.
#[cold]
fn slow_lengths<const N: usize>(freq: &[usize; N], max_bits: usize) -> [u32; N] {
    let mut leaves: Vec<_> = freq.iter().enumerate().filter_map(|(i, &f)| (f != 0).then_some((f, i))).collect();
    leaves.sort_unstable();
    let n = leaves.len();
    if n < 3 {
        return freq.map(|f| u32::from(f != 0));
    }
    let mut weights: Vec<_> = leaves.iter().map(|v| v.0).collect();
    let mut merged = Vec::with_capacity(2 * n);
    let mut prefixes = vec![0u16; 2 * n * (max_bits - 1)];
    for row in prefixes.chunks_exact_mut(2 * n) {
        let mut i = 0;
        for &[left, right] in weights.as_chunks::<2>().0 {
            let package = left + right;
            while i < n && leaves[i].0 < package {
                merged.push(leaves[i].0);
                i += 1;
                row[merged.len()] = i as u16;
            }
            merged.push(package);
            row[merged.len()] = i as u16;
        }
        while i < n {
            merged.push(leaves[i].0);
            i += 1;
            row[merged.len()] = i as u16;
        }
        std::mem::swap(&mut merged, &mut weights);
        merged.clear();
    }

    let mut bits = [0; N];
    // A full binary tree has n - 1 internal nodes, hence 2n - 2 children.
    let mut take = 2 * n - 2;
    for row in prefixes.rchunks_exact(2 * n) {
        let count = row[take] as usize;
        for &(_, symbol) in &leaves[..count] {
            bits[symbol] += 1;
        }
        take = 2 * (take - count);
    }
    for &(_, symbol) in &leaves[..take] {
        bits[symbol] += 1;
    }
    bits
}

#[test]
fn bounded_codes_and_ties() {
    let f = [1, 1, 5, 7, 10, 14];
    assert_eq!(lengths(&f, 3), [3, 3, 3, 3, 2, 2]);
    assert_eq!(lengths(&f, 4), [4, 4, 3, 2, 2, 2]);
    let deep = [1, 1, 2, 3, 5, 8, 13, 21, 34, 55, 89, 0, 0, 0, 0, 0, 0, 0, 0];
    let expected = [7, 7, 7, 7, 6, 6, 5, 5, 3, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(lengths(&deep, 7), expected);
    assert_eq!(cl_cost(&deep), 598);
}
