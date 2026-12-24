//! Rank byte-history selectors by their correlation with the prediction error.

use crate::model::Contexts;
use crate::score::parallel;

struct Store<'a> {
    data: &'a [u8],
    masks: Vec<u32>,
    matrix: Vec<Vec<i8>>,
}

const SCALE: f32 = 6.;
const MAX_SPARSE: usize = 15;
const MAX_COLUMNS: usize = 1 + MAX_SPARSE;

impl<'a> Store<'a> {
    fn new(data: &'a [u8], threads: usize) -> Result<Self, String> {
        let mut masks = vec![u32::MAX]; // Always start with the word model.
        masks.extend((0u32..512).filter(|m| m.count_ones() <= 4));

        // Compact stand-in for the online predictor. A slot holds the owner
        // tag, a three-bit count and a nine-bit probability. The LUT returns
        // two successor states and the corresponding quantized log odds.
        let mut table = [(0u32, 0u32, 0i8); 4096];
        for (i, r) in table.iter_mut().enumerate() {
            let count = i >> 9;
            let p = i & 511;
            let n = (count + 1).min(5);
            let q = if i == 0 { 0.5 } else { (p as f32 + 0.5) / 512. };
            let d = |bit: f32| (n << 9) as u32 + ((q + (bit - q) / (n as f32 + 0.05)) * 512.).clamp(0., 511.) as u32;
            *r = (d(0.), d(1.), ((q / (1. - q)).ln() * SCALE).round() as i8);
        }

        let contexts = Contexts::new(data, true);
        let workers = threads.min(16);
        let batches = parallel(workers, workers, |i| {
            let subset = &masks[i * masks.len() / workers..(i + 1) * masks.len() / workers];
            let mut columns = Vec::with_capacity(subset.len());
            let mut slots = vec![0u16; 1 << 22];
            for (k, &mask) in subset.iter().enumerate() {
                // Reset before reusing a four-bit tag. Zero is an empty cell.
                if k > 0 && k % 15 == 0 {
                    slots.fill(0);
                }

                let owner = (k as u16 % 15 + 1) << 12;
                let hashes = contexts.hashes((mask != u32::MAX).then_some(mask));
                let mut out = Vec::with_capacity(data.len() * 7);

                for (&b, h) in data.iter().zip(hashes) {
                    for shift in (0..7).rev() {
                        let prefix = (128 + b as u32) >> (shift + 1);
                        let bit = (b >> shift) & 1;
                        let o = &mut slots[(h.wrapping_add(prefix) & ((1 << 22) - 1)) as usize];
                        let id = if (*o & !4095) == owner { *o & 4095 } else { 0 };
                        let (f, t, x) = table[id as usize];
                        let (next, logit) = if bit == 0 { (f, -x) } else { (t, x) };
                        *o = owner | next as u16;
                        out.push(logit);
                    }
                }
                columns.push(out);
            }
            Ok(columns)
        })?;

        Ok(Self { data, masks, matrix: batches.into_iter().flatten().collect() })
    }

    // Signed log odds already point towards each observed bit. Simulate
    // the online mixer and return q = 1 - P(observed), q(1 - q), in Q100.
    fn residual(&self, cols: &[usize], lr: f32) -> (Vec<i8>, Vec<i8>) {
        let mut w = vec![[0f32; MAX_COLUMNS]; 1 + 128 + 128 * 128 + 128];
        w[0].fill(0.1);
        let mut older = 0;
        let mut prev = 0;
        let mut curvature = Vec::with_capacity(self.data.len() * 7);
        let mut result = Vec::with_capacity(self.data.len() * 7);

        let inputs: Vec<_> = cols.iter().map(|&c| self.matrix[c].as_slice()).collect();
        for (i, &b) in self.data.iter().enumerate() {
            let by = 1 + prev;
            let pair = 129 + prev * 128 + older;

            for t in 0..7 {
                let prefix = (128 + b as usize) >> (7 - t);
                let pr = 129 + 128 * 128 + prefix;
                let mut score = 0.;
                let mut xs = [0f32; MAX_COLUMNS];
                for (k, col) in inputs.iter().enumerate() {
                    let x = col[i * 7 + t] as f32 / SCALE;
                    xs[k] = x;
                    score += x * (w[0][k] + w[by][k] + w[pair][k] + w[pr][k]);
                }

                let q = 1. / (1. + score.exp());
                result.push((q * 100.).round() as i8);
                curvature.push((q * (1. - q) * 100.).round() as i8);

                let delta = q / lr;
                for (k, &x) in xs[..cols.len()].iter().enumerate() {
                    w[0][k] += x * delta;
                    w[by][k] += x * delta;
                    w[pair][k] += x * (q / 500.);
                    w[pr][k] += x * delta;
                }
            }
            older = prev;
            prev = b as usize;
        }

        (result, curvature)
    }

    fn propose(&self, alpha: f32, lr: f32) -> Vec<Vec<u32>> {
        let mut result = vec![];
        let mut cols = vec![0, 1, 2, 3, 4];

        while cols.len() < MAX_COLUMNS {
            let (residual, hess) = self.residual(&cols, lr);
            let mut best = (-1e30, 0);

            for (k, col) in self.matrix.iter().enumerate() {
                if cols.contains(&k) {
                    continue;
                }

                // Gradient and Hessian of the loss as a function of one
                // additional coefficient. Chunk sums fit i32 for SIMD.
                let mut g = 0i64;
                let mut h = 0i64;
                for ((x, q), a) in col.chunks(16384).zip(residual.chunks(16384)).zip(hess.chunks(16384)) {
                    let mut gradient = 0i32;
                    let mut curvature = 0i32;
                    for ((&x, &q), &h) in x.iter().zip(q).zip(a) {
                        // Squaring a signed byte fits i16, allowing packed multiply-adds.
                        let x = x as i16;
                        gradient += x as i32 * q as i32;
                        curvature += (x * x) as i32 * h as i32;
                    }
                    g += gradient as i64;
                    h += curvature as i64;
                }

                let g = g as f32 / SCALE;
                let h = h as f32 / (SCALE * SCALE) + 1.;
                // Positive alpha estimates gain at weight 2*alpha.
                // A negative coefficient ranks by normalized correlation.
                let value = if alpha > 0. { g - alpha * h } else { g / h.powf(-alpha) };
                if value > best.0 {
                    best = (value, k);
                }
            }

            cols.push(best.1);
            // Five class and two successor columns bring these to 20 and 23.
            if matches!(cols.len(), 13 | MAX_COLUMNS) {
                let mut out: Vec<_> = cols[1..].iter().map(|&k| self.masks[k]).collect();
                out.sort_unstable();
                result.push(out);
            }
        }

        result
    }
}

pub fn families(data: &[u8], rate: u32, threads: usize) -> Result<Vec<Vec<u32>>, String> {
    let store = Store::new(&data[..data.len().min(16384)], threads)?;
    let alpha = [-0.5, 0.025, 0.035, 0.045];
    let groups = parallel(alpha.len(), threads, |i| Ok(store.propose(alpha[i], rate as f32)))?;
    Ok(groups.into_iter().flatten().collect())
}

// Add consecutive byte histories that the sparse ranker can miss. It
// considers at most four set bits. Keep the decoder at the same maximum
// width, including when a longer history crosses a memory threshold.
pub fn neighbours(base: &[u32]) -> [Vec<u32>; 3] {
    let replace = |masks: &mut [u32], from, to| {
        if !masks.contains(&to)
            && let Some(i) = masks.iter().position(|&m| m == from)
        {
            masks[i] = to;
        }
    };

    let mut dense = base.to_vec();
    // Include the previous byte alongside the second and third bytes.
    replace(&mut dense, 0b110, 0b111);
    for mask in [7, 15, 63, 255] {
        if dense.len() < MAX_SPARSE && !dense.contains(&mask) {
            dense.push(mask);
        }
    }
    dense.sort_unstable();

    // In the alternating history, also try closing the gap at lag four.
    let mut linked = dense.clone();
    replace(&mut linked, 0b10101, 0b11101);
    linked.sort_unstable();
    [base.to_vec(), dense, linked]
}
