//! Rank changes to one sparse history using the current mixer's errors.
//! These estimates only choose trials. The actual encoder always runs mix().

use super::{Column, CompressionParams, Features, ODDS};
use crate::score::parallel;

impl Features<'_> {
    fn column(&self, column: Column) -> &[u16] {
        let pos = self.columns.iter().position(|&x| x == column).unwrap();
        let n = self.input.len() * 7;
        &self.values[pos * n..][..n]
    }

    pub(crate) fn substitutions(
        &self,
        p: &CompressionParams,
        masses: &[i32],
        from: &[Column],
        pool: &[Column],
        threads: usize,
    ) -> Result<Vec<(usize, usize)>, String> {
        let n = self.input.len() * 7;
        let odds = &*ODDS;
        debug_assert_eq!(masses.len(), n);
        let lr = p.recip_learning_rate as f32;
        let cols: Vec<_> = p.predictors().map(|c| self.column(c)).collect();
        // These are the six rows of the compact mixer. Accumulate the
        // effect of future bits on each weight in reverse update order.
        let word = cols.len() - 1;
        debug_assert!(word < 32 && p.precision == 14);
        let mut adj = vec![[0f32; 32]; 65536];
        let mut tape = vec![[0f32; 3]; n];
        for (t, &b) in self.input.iter().enumerate().rev() {
            let prev = if t >= 1 { self.input[t - 1] as usize } else { 0 };
            let prev2 = if t >= 2 { self.input[t - 2] as usize } else { 0 };
            let [pair, class, stack] = self.history_rows[t].map(usize::from);
            for bit in (0..7).rev() {
                let i = t * 7 + bit;
                let prefix = (128 | b as usize) >> (7 - bit);
                let keys = [
                    8192 + class,
                    4096 + stack,
                    128 + prev,
                    16384 + (prev * 128 + prev2),
                    prefix,
                    32768 + ((pair + prefix) & 32767),
                ];
                let mut x = [0f32; 32];
                for j in 0..cols.len() {
                    x[j] = odds[cols[j][i] as usize] as f32
                }
                let mut total = [0f32; 32];
                for &r in &keys {
                    for j in 0..32 {
                        total[j] += adj[r][j];
                    }
                }
                let mut sums = [0f32; 8];
                for j in 0..32 {
                    sums[j % 8] += x[j] * total[j];
                }
                let future = sums.iter().sum::<f32>() + 3. * x[word] * total[word];
                let m = masses[i] as f32;
                let q = m.abs() / 32768.;
                let e = m.signum() * (1. - q);
                let v = q * (1. - q);
                let g = -e - v / lr * future;
                tape[i] = [e / lr, g, v.sqrt()];
                for &r in &keys {
                    let k = match r {
                        128..256 => g * 0.5,
                        32768.. => g * 2.,
                        _ => g,
                    };
                    for j in 0..32 {
                        adj[r][j] += x[j] * k;
                    }
                }
            }
        }
        drop(adj);

        // Replay each single history using the original error trajectory.
        let run = |m: Column| {
            let mut w = vec![0f32; 65536];
            let col = self.column(m);
            let mut curve = Vec::with_capacity(n);
            let (mut prev, mut prev2) = (0usize, 0usize);
            let mut linear = 0f64;
            for (t, &b) in self.input.iter().enumerate() {
                let [pair, class, stack] = self.history_rows[t].map(usize::from);
                let a = 8192 + class;
                let c = 4096 + stack;
                let d = 128 + prev;
                let f = 16384 + (prev * 128 + prev2);
                let mut weight = w[a] + w[c] + 0.14 + w[d] + w[f];
                for bit in 0..7 {
                    let i = t * 7 + bit;
                    let prefix = (128 | b as usize) >> (7 - bit);
                    let tr = 32768 + ((pair + prefix) & 32767);
                    let x = odds[col[i] as usize] as f32;
                    let [e, g, stddev] = tape[i];
                    let z = (weight + w[prefix] + w[tr]) * x;
                    let u = e * x;
                    linear += (z * g) as f64;
                    curve.push(z * stddev);
                    w[a] += u;
                    w[c] += u;
                    w[d] += u / 2.;
                    w[f] += u;
                    w[prefix] += u;
                    w[tr] += u * 2.;
                    weight += u * 3.5;
                }
                prev2 = prev;
                prev = b as usize;
            }
            (linear, curve)
        };
        let old = parallel(from.len(), threads, |i| Ok(run(from[i])))?;
        let sets = parallel(pool.len(), threads, |i| {
            let m = pool[i];
            let (linear, curve) = run(m);
            let mut changes = Vec::new();
            for (k, (prev, existing)) in old.iter().enumerate() {
                if from[k].classes != m.classes {
                    continue;
                }
                // Penalize large changes to the logit. A full second-order
                // correction overprices them because the mixer can adapt.
                let mut sq = [0f32; 16];
                for (j, (a, b)) in curve.iter().zip(existing).enumerate() {
                    sq[j % 16] += (a - b) * (a - b);
                }
                let bits = (linear - prev) as f32 + 0.15 * sq.iter().sum::<f32>();
                let width = |v: Column| (v.properties.len() + v.lags().count()) as f32;
                let digits = width(m) - width(from[k]);
                let cost = bits * std::f32::consts::LOG2_E / 8. + 0.31 * digits;
                changes.push((cost, (k, i)));
            }
            Ok(changes)
        })?;
        let mut changes: Vec<_> = sets.into_iter().flatten().collect();
        changes.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(changes.into_iter().map(|(_, swap)| swap).collect())
    }
}
